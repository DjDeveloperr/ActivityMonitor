//! Zero-dependency Linux `/proc` and `/sys` telemetry collector, history ring buffers,
//! process signaling, human-readable formatters, and deterministic `--mock` data.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

pub const HISTORY_LEN: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessKind {
    App,
    Terminal,
    Daemon,
    Kernel,
}

#[derive(Clone, Debug)]
pub struct ProcessInfo {
    pub pid: i32,
    pub ppid: i32,
    pub name: String,
    pub cmdline: String,
    pub user: String,
    pub uid: u32,
    pub state: char,
    pub cpu_pct: f32,
    pub cpu_time_secs: f64,
    pub threads: u32,
    pub rss_bytes: u64,
    pub shared_bytes: u64,
    pub virt_bytes: u64,
    pub disk_read_bytes: u64,
    pub disk_write_bytes: u64,
    pub disk_read_rate: f64,
    pub disk_write_rate: f64,
    pub open_fds: u32,
    pub open_sockets: u32,
    pub energy_impact: f32,
    pub kind: ProcessKind,
    pub detail: Option<String>,
    pub extra_info: Vec<(String, String)>,
}

impl ProcessInfo {
    pub fn state_label(&self) -> &'static str {
        match self.state {
            'R' => "Running",
            'S' => "Sleeping",
            'D' => "Disk Wait",
            'Z' => "Zombie",
            'T' | 't' => "Stopped",
            'I' => "Idle",
            _ => "Unknown",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SystemSnapshot {
    // CPU
    pub cpu_user_pct: f32,
    pub cpu_sys_pct: f32,
    pub cpu_idle_pct: f32,
    pub cpu_total_pct: f32,
    pub core_count: usize,
    pub freq_ghz: f32,
    pub load_avg: [f64; 3],
    pub uptime_secs: u64,
    pub total_threads: usize,
    pub process_count: usize,

    // Memory
    pub mem_total: u64,
    pub mem_used: u64,
    pub mem_available: u64,
    pub mem_cached: u64,
    pub mem_buffers: u64,
    pub mem_slab: u64,
    pub mem_app: u64,
    pub mem_zswap: u64,
    pub mem_zswapped: u64,
    pub swap_total: u64,
    pub swap_used: u64,
    pub mem_pressure_pct: f32,

    // Energy
    pub power_watts: Option<f32>,
    pub battery_pct: Option<f32>,
    pub on_ac: bool,
    pub temp_celsius: Option<f32>,
    pub energy_total_impact: f32,

    // Disk
    pub disk_read_rate: f64,
    pub disk_write_rate: f64,
    pub disk_read_total: u64,
    pub disk_write_total: u64,
    pub disk_reads_ps: f64,
    pub disk_writes_ps: f64,
    pub root_fs_total: u64,
    pub root_fs_used: u64,

    // Network
    pub net_rx_rate: f64,
    pub net_tx_rate: f64,
    pub net_rx_total: u64,
    pub net_tx_total: u64,
    pub net_rx_packets: u64,
    pub net_tx_packets: u64,
    pub primary_iface: String,
}

#[derive(Clone, Debug)]
pub struct HistoryBuffers {
    pub cpu_user: VecDeque<f32>,
    pub cpu_sys: VecDeque<f32>,
    pub mem_pressure: VecDeque<f32>,
    pub energy: VecDeque<f32>,
    pub disk_read: VecDeque<f32>,
    pub disk_write: VecDeque<f32>,
    pub net_rx: VecDeque<f32>,
    pub net_tx: VecDeque<f32>,
}

impl Default for HistoryBuffers {
    fn default() -> Self {
        let mut z = VecDeque::with_capacity(HISTORY_LEN);
        z.resize(HISTORY_LEN, 0.0);
        Self {
            cpu_user: z.clone(),
            cpu_sys: z.clone(),
            mem_pressure: z.clone(),
            energy: z.clone(),
            disk_read: z.clone(),
            disk_write: z.clone(),
            net_rx: z.clone(),
            net_tx: z,
        }
    }
}

impl HistoryBuffers {
    pub fn push_snapshot(&mut self, s: &SystemSnapshot) {
        push_ring(&mut self.cpu_user, s.cpu_user_pct.clamp(0.0, 100.0));
        push_ring(&mut self.cpu_sys, s.cpu_sys_pct.clamp(0.0, 100.0));
        push_ring(&mut self.mem_pressure, s.mem_pressure_pct.clamp(0.0, 100.0));
        push_ring(&mut self.energy, s.energy_total_impact.clamp(0.0, 100.0));
        push_ring(&mut self.disk_read, (s.disk_read_rate / 1_048_576.0) as f32);
        push_ring(&mut self.disk_write, (s.disk_write_rate / 1_048_576.0) as f32);
        push_ring(&mut self.net_rx, (s.net_rx_rate / 1_048_576.0) as f32);
        push_ring(&mut self.net_tx, (s.net_tx_rate / 1_048_576.0) as f32);
    }
}

fn push_ring(buf: &mut VecDeque<f32>, v: f32) {
    if buf.len() >= HISTORY_LEN {
        buf.pop_front();
    }
    buf.push_back(v);
}

#[derive(Clone, Debug)]
pub struct TelemetrySample {
    pub snapshot: SystemSnapshot,
    pub processes: Vec<ProcessInfo>,
}

#[derive(Clone, Copy, Default)]
struct CpuJiffies {
    user: u64,
    nice: u64,
    system: u64,
    idle: u64,
    iowait: u64,
    irq: u64,
    softirq: u64,
    steal: u64,
}

impl CpuJiffies {
    fn total(self) -> u64 {
        self.user
            + self.nice
            + self.system
            + self.idle
            + self.iowait
            + self.irq
            + self.softirq
            + self.steal
    }
    fn user_all(self) -> u64 {
        self.user + self.nice
    }
    fn sys_all(self) -> u64 {
        self.system + self.irq + self.softirq + self.steal
    }
    fn idle_all(self) -> u64 {
        self.idle + self.iowait
    }
}

#[derive(Clone, Copy, Default)]
struct DiskTotals {
    read_bytes: u64,
    write_bytes: u64,
    reads_completed: u64,
    writes_completed: u64,
}

#[derive(Clone, Copy, Default)]
struct NetTotals {
    rx_bytes: u64,
    tx_bytes: u64,
    rx_packets: u64,
    tx_packets: u64,
}

pub struct TelemetryCollector {
    ticks_per_sec: f64,
    page_size: u64,
    core_count: usize,
    uid_names: HashMap<u32, String>,
    prev_time: Option<Instant>,
    prev_cpu: Option<CpuJiffies>,
    prev_proc_ticks: HashMap<i32, u64>,
    prev_proc_io: HashMap<i32, (u64, u64)>,
    prev_disk: Option<DiskTotals>,
    prev_net: Option<NetTotals>,
    prev_rapl_uj: Option<u64>,
    tick_count: u64,
    cached_root_fs: (u64, u64),
}

impl TelemetryCollector {
    pub fn new() -> Self {
        let ticks_per_sec = unsafe {
            let v = sysconf(2); // _SC_CLK_TCK = 2 on Linux
            if v > 0 { v as f64 } else { 100.0 }
        };
        let page_size = unsafe {
            let v = sysconf(30); // _SC_PAGESIZE = 30 on Linux
            if v > 0 { v as u64 } else { 4096 }
        };
        let core_count = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1);

        Self {
            ticks_per_sec,
            page_size,
            core_count,
            uid_names: load_passwd_uids(),
            prev_time: None,
            prev_cpu: None,
            prev_proc_ticks: HashMap::new(),
            prev_proc_io: HashMap::new(),
            prev_disk: None,
            prev_net: None,
            prev_rapl_uj: None,
            tick_count: 0,
            cached_root_fs: read_root_fs_usage(),
        }
    }

    pub fn sample(&mut self) -> TelemetrySample {
        let now = Instant::now();
        let dt = self
            .prev_time
            .map(|t| now.duration_since(t).as_secs_f64().max(0.05))
            .unwrap_or(1.0);
        self.prev_time = Some(now);

        if self.tick_count % 15 == 14 {
            self.cached_root_fs = read_root_fs_usage();
        }
        self.tick_count = self.tick_count.wrapping_add(1);

        let mut snap = SystemSnapshot {
            core_count: self.core_count,
            root_fs_total: self.cached_root_fs.0,
            root_fs_used: self.cached_root_fs.1,
            ..SystemSnapshot::default()
        };

        // 1. CPU stats from /proc/stat
        if let Some(cpu) = read_proc_stat_cpu() {
            if let Some(prev) = self.prev_cpu {
                let d_total = cpu.total().saturating_sub(prev.total());
                if d_total > 0 {
                    let tf = d_total as f64;
                    snap.cpu_user_pct =
                        ((cpu.user_all().saturating_sub(prev.user_all()) as f64 / tf) * 100.0)
                            as f32;
                    snap.cpu_sys_pct =
                        ((cpu.sys_all().saturating_sub(prev.sys_all()) as f64 / tf) * 100.0) as f32;
                    snap.cpu_idle_pct =
                        ((cpu.idle_all().saturating_sub(prev.idle_all()) as f64 / tf) * 100.0)
                            as f32;
                    snap.cpu_total_pct = (snap.cpu_user_pct + snap.cpu_sys_pct).clamp(0.0, 100.0);
                }
            } else {
                snap.cpu_idle_pct = 100.0;
            }
            self.prev_cpu = Some(cpu);
        }

        snap.load_avg = read_loadavg();
        snap.uptime_secs = read_uptime();
        snap.freq_ghz = read_avg_cpu_freq_ghz();

        // 2. Memory from /proc/meminfo
        if let Ok(mem_txt) = fs::read_to_string("/proc/meminfo") {
            parse_meminfo(&mem_txt, &mut snap);
        }

        // 3. Disk from /proc/diskstats
        let disk = read_diskstats();
        snap.disk_read_total = disk.read_bytes;
        snap.disk_write_total = disk.write_bytes;
        if let Some(prev) = self.prev_disk {
            snap.disk_read_rate = disk.read_bytes.saturating_sub(prev.read_bytes) as f64 / dt;
            snap.disk_write_rate = disk.write_bytes.saturating_sub(prev.write_bytes) as f64 / dt;
            snap.disk_reads_ps =
                disk.reads_completed.saturating_sub(prev.reads_completed) as f64 / dt;
            snap.disk_writes_ps =
                disk.writes_completed.saturating_sub(prev.writes_completed) as f64 / dt;
        }
        self.prev_disk = Some(disk);

        // 4. Network from /proc/net/dev
        let (net, primary_iface) = read_net_dev();
        snap.primary_iface = primary_iface;
        snap.net_rx_total = net.rx_bytes;
        snap.net_tx_total = net.tx_bytes;
        snap.net_rx_packets = net.rx_packets;
        snap.net_tx_packets = net.tx_packets;
        if let Some(prev) = self.prev_net {
            snap.net_rx_rate = net.rx_bytes.saturating_sub(prev.rx_bytes) as f64 / dt;
            snap.net_tx_rate = net.tx_bytes.saturating_sub(prev.tx_bytes) as f64 / dt;
        }
        self.prev_net = Some(net);

        // 5. Energy & thermals from /sys/class/power_supply, RAPL, thermal/hwmon
        let (bat_pct, on_ac, bat_watts) = read_power_supply();
        snap.battery_pct = bat_pct;
        snap.on_ac = on_ac;
        snap.power_watts = bat_watts.or_else(|| self.sample_rapl_watts(dt));
        snap.temp_celsius = read_cpu_temp_celsius();

        // 6. Processes from /proc/<pid>
        let mut next_ticks = HashMap::new();
        let mut next_io = HashMap::new();
        let mut processes = Vec::with_capacity(256);
        let mut total_threads = 0usize;

        if let Ok(entries) = fs::read_dir("/proc") {
            for entry in entries.flatten() {
                let fname = entry.file_name();
                let Some(s) = fname.to_str() else { continue };
                let Ok(pid) = s.parse::<i32>() else { continue };
                if let Some((proc_info, raw_ticks, raw_io)) =
                    self.read_process(pid, dt, &self.prev_proc_ticks, &self.prev_proc_io)
                {
                    total_threads += proc_info.threads as usize;
                    next_ticks.insert(pid, raw_ticks);
                    if let Some(io) = raw_io {
                        next_io.insert(pid, io);
                    }
                    processes.push(proc_info);
                }
            }
        }

        self.prev_proc_ticks = next_ticks;
        self.prev_proc_io = next_io;

        apply_process_annotations(&mut processes);

        snap.process_count = processes.len();
        snap.total_threads = total_threads;

        let total_energy: f32 = processes.iter().map(|p| p.energy_impact).sum();
        snap.energy_total_impact = (total_energy * 0.45).clamp(0.0, 100.0);

        TelemetrySample {
            snapshot: snap,
            processes,
        }
    }

    fn read_process(
        &self,
        pid: i32,
        dt: f64,
        prev_ticks: &HashMap<i32, u64>,
        prev_io: &HashMap<i32, (u64, u64)>,
    ) -> Option<(ProcessInfo, u64, Option<(u64, u64)>)> {
        let base = format!("/proc/{pid}");
        let stat_txt = fs::read_to_string(format!("{base}/stat")).ok()?;
        let parsed = parse_proc_stat_line(&stat_txt)?;

        let total_ticks = parsed.utime.saturating_add(parsed.stime);
        let cpu_time_secs = total_ticks as f64 / self.ticks_per_sec;
        let cpu_pct = prev_ticks
            .get(&pid)
            .map(|&prev| {
                let delta_ticks = total_ticks.saturating_sub(prev) as f64;
                ((delta_ticks / self.ticks_per_sec) / dt * 100.0) as f32
            })
            .unwrap_or(0.0);

        let (virt_bytes, rss_bytes, shared_bytes) =
            if let Ok(statm) = fs::read_to_string(format!("{base}/statm")) {
                let mut it = statm.split_whitespace();
                let v = it.next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0) * self.page_size;
                let r = it.next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0) * self.page_size;
                let sh =
                    it.next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0) * self.page_size;
                (v, r, sh)
            } else {
                (0, parsed.rss_pages * self.page_size, 0)
            };

        let uid = read_proc_uid(&base).unwrap_or(0);
        let user = self
            .uid_names
            .get(&uid)
            .cloned()
            .unwrap_or_else(|| uid.to_string());

        let argv: Vec<String> = fs::read(format!("{base}/cmdline"))
            .ok()
            .map(|bytes| {
                bytes
                    .split(|&b| b == 0)
                    .filter(|s| !s.is_empty())
                    .map(|s| String::from_utf8_lossy(s).into_owned())
                    .collect()
            })
            .unwrap_or_default();
        let cmdline = argv.join(" ");
        let name = resolve_process_name(&parsed.comm, &argv);

        let (disk_read_bytes, disk_write_bytes, raw_io) =
            if let Ok(io_txt) = fs::read_to_string(format!("{base}/io")) {
                let (r, w) = parse_proc_io(&io_txt);
                (r, w, Some((r, w)))
            } else {
                (0, 0, None)
            };

        let (disk_read_rate, disk_write_rate) =
            if let (Some(&(pr, pw)), Some((cr, cw))) = (prev_io.get(&pid), raw_io) {
                (
                    cr.saturating_sub(pr) as f64 / dt,
                    cw.saturating_sub(pw) as f64 / dt,
                )
            } else {
                (0.0, 0.0)
            };

        let (open_fds, open_sockets) = count_proc_fds(&base);

        // Energy impact score: weighted combination of active CPU % and live disk I/O throughput
        let io_mb_s = ((disk_read_rate + disk_write_rate) / 1_048_576.0) as f32;
        let energy_impact = (cpu_pct * 0.85 + io_mb_s * 1.4).max(0.0);

        let kind = classify_process(&name, &cmdline, uid, parsed.ppid);

        Some((
            ProcessInfo {
                pid,
                ppid: parsed.ppid,
                name,
                cmdline,
                user,
                uid,
                state: parsed.state,
                cpu_pct,
                cpu_time_secs,
                threads: parsed.threads.max(1),
                rss_bytes,
                shared_bytes,
                virt_bytes,
                disk_read_bytes,
                disk_write_bytes,
                disk_read_rate,
                disk_write_rate,
                open_fds,
                open_sockets,
                energy_impact,
                kind,
                detail: None,
                extra_info: Vec::new(),
            },
            total_ticks,
            raw_io,
        ))
    }

    fn sample_rapl_watts(&mut self, dt: f64) -> Option<f32> {
        let txt = fs::read_to_string("/sys/class/powercap/intel-rapl:0/energy_uj").ok()?;
        let cur: u64 = txt.trim().parse().ok()?;
        let prev = self.prev_rapl_uj.replace(cur)?;
        let delta = cur.checked_sub(prev)?;
        let watts = (delta as f64 / 1_000_000.0) / dt;
        if watts.is_finite() && (0.0..500.0).contains(&watts) {
            Some(watts as f32)
        } else {
            None
        }
    }
}

pub fn current_uid() -> u32 {
    unsafe { geteuid() }
}

pub fn send_signal(pid: i32, force: bool) -> Result<(), String> {
    if pid <= 1 {
        return Err("Refusing to signal init/kernel process.".into());
    }
    let sig = if force { 9 } else { 15 }; // SIGKILL / SIGTERM
    let rc = unsafe { kill(pid, sig) };
    if rc == 0 {
        Ok(())
    } else {
        let err = std::io::Error::last_os_error();
        Err(format!("Failed to signal PID {pid}: {err}"))
    }
}

unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
    fn sysconf(name: i32) -> i64;
    fn geteuid() -> u32;
}

// ── Parsers ──────────────────────────────────────────────────────────────────

struct ParsedStat {
    comm: String,
    state: char,
    ppid: i32,
    utime: u64,
    stime: u64,
    threads: u32,
    rss_pages: u64,
}

/// Linux `/proc/<pid>/stat` truncates `comm` to `TASK_COMM_LEN - 1` (15 bytes),
/// cutting off names like `activity-monitor` -> `activity-monito` or
/// `gnome-keyring-daemon` -> `gnome-keyring-d`. Recover the full executable/script
/// basename from `argv` whenever `comm` hit the 15-byte cap and is a prefix of it.
fn resolve_process_name(comm: &str, argv: &[String]) -> String {
    if comm.len() == 15 {
        for arg in argv.iter().take(2) {
            if arg.starts_with("--") {
                continue;
            }
            let base = arg
                .rsplit('/')
                .next()
                .unwrap_or(arg.as_str())
                .trim_start_matches('-');
            if base.len() > 15 && base.starts_with(comm) {
                return base.to_owned();
            }
        }
    }
    comm.to_owned()
}

fn parse_proc_stat_line(line: &str) -> Option<ParsedStat> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    if close <= open {
        return None;
    }
    let comm = line[open + 1..close].to_owned();
    let rest: Vec<&str> = line[close + 2..].split_whitespace().collect();
    if rest.len() < 22 {
        return None;
    }
    let state = rest[0].chars().next().unwrap_or('?');
    let ppid = rest[1].parse::<i32>().unwrap_or(0);
    let utime = rest[11].parse::<u64>().unwrap_or(0);
    let stime = rest[12].parse::<u64>().unwrap_or(0);
    let threads = rest[17].parse::<u32>().unwrap_or(1);
    let rss_pages = rest[21].parse::<i64>().unwrap_or(0).max(0) as u64;
    Some(ParsedStat {
        comm,
        state,
        ppid,
        utime,
        stime,
        threads,
        rss_pages,
    })
}

fn read_proc_stat_cpu() -> Option<CpuJiffies> {
    let txt = fs::read_to_string("/proc/stat").ok()?;
    let first = txt.lines().next()?;
    let mut it = first.split_whitespace();
    if it.next()? != "cpu" {
        return None;
    }
    let mut next_u64 = || it.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    Some(CpuJiffies {
        user: next_u64(),
        nice: next_u64(),
        system: next_u64(),
        idle: next_u64(),
        iowait: next_u64(),
        irq: next_u64(),
        softirq: next_u64(),
        steal: next_u64(),
    })
}

fn parse_meminfo(txt: &str, snap: &mut SystemSnapshot) {
    let mut kv: HashMap<&str, u64> = HashMap::new();
    for line in txt.lines() {
        if let Some((k, rest)) = line.split_once(':') {
            let kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            kv.insert(k.trim(), kb * 1024);
        }
    }
    let total = *kv.get("MemTotal").unwrap_or(&0);
    let free = *kv.get("MemFree").unwrap_or(&0);
    let avail = *kv.get("MemAvailable").unwrap_or(&free);
    let buffers = *kv.get("Buffers").unwrap_or(&0);
    let cached = *kv.get("Cached").unwrap_or(&0) + *kv.get("SReclaimable").unwrap_or(&0);
    let slab = *kv.get("Slab").unwrap_or(&0);
    let zswap = *kv.get("Zswap").unwrap_or(&0);
    let zswapped = *kv.get("Zswapped").unwrap_or(&0);
    let swap_total = *kv.get("SwapTotal").unwrap_or(&0);
    let swap_free = *kv.get("SwapFree").unwrap_or(&0);
    let swap_used = swap_total.saturating_sub(swap_free);
    let used = total.saturating_sub(avail);
    let app = used.saturating_sub(slab);

    let base_pressure = if total > 0 {
        (used as f64 / total as f64) * 100.0
    } else {
        0.0
    };
    let swap_penalty = if swap_total > 0 {
        (swap_used as f64 / swap_total as f64) * 18.0
    } else {
        0.0
    };

    snap.mem_total = total;
    snap.mem_available = avail;
    snap.mem_used = used;
    snap.mem_cached = cached;
    snap.mem_buffers = buffers;
    snap.mem_slab = slab;
    snap.mem_app = app;
    snap.mem_zswap = zswap;
    snap.mem_zswapped = zswapped;
    snap.swap_total = swap_total;
    snap.swap_used = swap_used;
    snap.mem_pressure_pct = (base_pressure + swap_penalty).clamp(0.0, 100.0) as f32;
}

fn read_loadavg() -> [f64; 3] {
    let Ok(txt) = fs::read_to_string("/proc/loadavg") else {
        return [0.0; 3];
    };
    let mut it = txt.split_whitespace();
    let a = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let b = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let c = it.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
    [a, b, c]
}

fn read_uptime() -> u64 {
    fs::read_to_string("/proc/uptime")
        .ok()
        .and_then(|t| t.split_whitespace().next()?.parse::<f64>().ok())
        .map(|v| v.max(0.0) as u64)
        .unwrap_or(0)
}

fn read_avg_cpu_freq_ghz() -> f32 {
    let mut sum_khz = 0.0f64;
    let mut count = 0usize;
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for e in entries.flatten() {
            let name = e.file_name();
            let Some(s) = name.to_str() else { continue };
            if !s.starts_with("cpu") || !s[3..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let p = e.path().join("cpufreq/scaling_cur_freq");
            if let Ok(v) = fs::read_to_string(p)
                && let Ok(khz) = v.trim().parse::<f64>()
            {
                sum_khz += khz;
                count += 1;
            }
        }
    }
    if count > 0 {
        (sum_khz / count as f64 / 1_000_000.0) as f32
    } else {
        0.0
    }
}

fn read_diskstats() -> DiskTotals {
    let mut out = DiskTotals::default();
    let Ok(txt) = fs::read_to_string("/proc/diskstats") else {
        return out;
    };
    for line in txt.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 14 {
            continue;
        }
        let dev = cols[2];
        // Count whole physical block devices only (avoid double-counting partitions / loop / ram)
        let is_whole = (dev.starts_with("nvme") && !dev.contains('p'))
            || (dev.starts_with("sd") && dev.len() == 3)
            || (dev.starts_with("vd") && dev.len() == 3)
            || (dev.starts_with("mmcblk") && !dev.contains('p'));
        if !is_whole {
            continue;
        }
        let reads = cols[3].parse::<u64>().unwrap_or(0);
        let sectors_read = cols[5].parse::<u64>().unwrap_or(0);
        let writes = cols[7].parse::<u64>().unwrap_or(0);
        let sectors_written = cols[9].parse::<u64>().unwrap_or(0);
        out.reads_completed = out.reads_completed.saturating_add(reads);
        out.writes_completed = out.writes_completed.saturating_add(writes);
        out.read_bytes = out.read_bytes.saturating_add(sectors_read.saturating_mul(512));
        out.write_bytes = out
            .write_bytes
            .saturating_add(sectors_written.saturating_mul(512));
    }
    out
}

fn read_net_dev() -> (NetTotals, String) {
    let mut out = NetTotals::default();
    let mut best_iface = String::new();
    let mut best_bytes = 0u64;
    let Ok(txt) = fs::read_to_string("/proc/net/dev") else {
        return (out, best_iface);
    };
    for line in txt.lines().skip(2) {
        let Some((iface_raw, rest)) = line.split_once(':') else {
            continue;
        };
        let iface = iface_raw.trim();
        if iface == "lo"
            || iface.starts_with("docker")
            || iface.starts_with("veth")
            || iface.starts_with("br-")
        {
            continue;
        }
        let cols: Vec<&str> = rest.split_whitespace().collect();
        if cols.len() < 10 {
            continue;
        }
        let rx_bytes = cols[0].parse::<u64>().unwrap_or(0);
        let rx_pkts = cols[1].parse::<u64>().unwrap_or(0);
        let tx_bytes = cols[8].parse::<u64>().unwrap_or(0);
        let tx_pkts = cols[9].parse::<u64>().unwrap_or(0);

        out.rx_bytes = out.rx_bytes.saturating_add(rx_bytes);
        out.tx_bytes = out.tx_bytes.saturating_add(tx_bytes);
        out.rx_packets = out.rx_packets.saturating_add(rx_pkts);
        out.tx_packets = out.tx_packets.saturating_add(tx_pkts);

        let sum = rx_bytes.saturating_add(tx_bytes);
        if sum >= best_bytes {
            best_bytes = sum;
            best_iface = iface.to_owned();
        }
    }
    if best_iface.is_empty() {
        best_iface = "Offline".into();
    }
    (out, best_iface)
}

fn read_power_supply() -> (Option<f32>, bool, Option<f32>) {
    let mut bat_pct = None;
    let mut on_ac = true;
    let mut watts = None;
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return (bat_pct, on_ac, watts);
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("hid-") || name.starts_with("hidpp") {
            continue;
        }
        let kind = fs::read_to_string(p.join("type"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        let scope = fs::read_to_string(p.join("scope")).unwrap_or_default();
        if kind == "Battery" && !scope.trim().eq_ignore_ascii_case("Device") {
            if let Ok(cap) = fs::read_to_string(p.join("capacity"))
                && let Ok(v) = cap.trim().parse::<f32>()
            {
                bat_pct = Some(v);
            }
            if let Ok(status) = fs::read_to_string(p.join("status")) {
                on_ac = !status.trim().eq_ignore_ascii_case("Discharging");
            }
            if let Ok(pw) = fs::read_to_string(p.join("power_now"))
                && let Ok(uw) = pw.trim().parse::<f64>()
            {
                watts = Some((uw.abs() / 1_000_000.0) as f32);
            } else if let (Ok(cur), Ok(volt)) = (
                fs::read_to_string(p.join("current_now")),
                fs::read_to_string(p.join("voltage_now")),
            ) && let (Ok(ua), Ok(uv)) =
                (cur.trim().parse::<f64>(), volt.trim().parse::<f64>())
            {
                watts = Some(((ua.abs() * uv.abs()) / 1e12) as f32);
            }
        }
    }
    (bat_pct, on_ac, watts)
}

fn read_cpu_temp_celsius() -> Option<f32> {
    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        let mut fallback = None;
        for entry in entries.flatten() {
            let p = entry.path();
            let name = fs::read_to_string(p.join("name"))
                .unwrap_or_default()
                .trim()
                .to_lowercase();
            if name.contains("macsmc_hwmon") {
                let mut best: Option<f32> = None;
                for idx in 1..=12 {
                    let lbl = fs::read_to_string(p.join(format!("temp{idx}_label")))
                        .unwrap_or_default();
                    if lbl.contains("cluster")
                        && let Ok(t) = fs::read_to_string(p.join(format!("temp{idx}_input")))
                        && let Ok(mc) = t.trim().parse::<f32>()
                    {
                        let c = mc / 1000.0;
                        if (10.0..120.0).contains(&c) {
                            best = Some(best.map_or(c, |b| b.max(c)));
                        }
                    }
                }
                if best.is_some() {
                    return best;
                }
            }
            if let Ok(t) = fs::read_to_string(p.join("temp1_input"))
                && let Ok(mc) = t.trim().parse::<f32>()
            {
                let c = mc / 1000.0;
                if (10.0..120.0).contains(&c) {
                    if name.contains("k10temp")
                        || name.contains("coretemp")
                        || name.contains("zenpower")
                        || name.contains("apple_pmp")
                        || name.contains("apple")
                        || name.contains("soc")
                    {
                        return Some(c);
                    }
                    if fallback.is_none() {
                        fallback = Some(c);
                    }
                }
            }
        }
        if fallback.is_some() {
            return fallback;
        }
    }
    if let Ok(entries) = fs::read_dir("/sys/class/thermal") {
        for entry in entries.flatten() {
            let p = entry.path().join("temp");
            if let Ok(t) = fs::read_to_string(p)
                && let Ok(mc) = t.trim().parse::<f32>()
            {
                let c = mc / 1000.0;
                if (10.0..120.0).contains(&c) {
                    return Some(c);
                }
            }
        }
    }
    None
}

fn read_proc_uid(base: &str) -> Option<u32> {
    let txt = fs::read_to_string(format!("{base}/status")).ok()?;
    for line in txt.lines() {
        if let Some(rest) = line.strip_prefix("Uid:") {
            return rest.split_whitespace().next()?.parse().ok();
        }
    }
    None
}

fn parse_proc_io(txt: &str) -> (u64, u64) {
    let mut r = 0u64;
    let mut w = 0u64;
    for line in txt.lines() {
        if let Some(v) = line.strip_prefix("read_bytes:") {
            r = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("write_bytes:") {
            w = v.trim().parse().unwrap_or(0);
        }
    }
    (r, w)
}

fn count_proc_fds(base: &str) -> (u32, u32) {
    let fd_dir = Path::new(base).join("fd");
    let Ok(entries) = fs::read_dir(fd_dir) else {
        return (0, 0);
    };
    let mut fds = 0u32;
    let mut socks = 0u32;
    for entry in entries.flatten() {
        fds += 1;
        if let Ok(target) = fs::read_link(entry.path())
            && target
                .to_str()
                .is_some_and(|s| s.starts_with("socket:["))
        {
            socks += 1;
        }
    }
    (fds, socks)
}

fn load_passwd_uids() -> HashMap<u32, String> {
    let mut map = HashMap::new();
    if let Ok(txt) = fs::read_to_string("/etc/passwd") {
        for line in txt.lines() {
            let parts: Vec<&str> = line.split(':').collect();
            if parts.len() >= 3
                && let Ok(uid) = parts[2].parse::<u32>()
            {
                map.insert(uid, parts[0].to_owned());
            }
        }
    }
    map
}

fn read_root_fs_usage() -> (u64, u64) {
    let Ok(out) = Command::new("df")
        .args(["-B1", "--output=size,used", "/"])
        .output()
    else {
        return (0, 0);
    };
    let txt = String::from_utf8_lossy(&out.stdout);
    let Some(line) = txt.lines().nth(1) else {
        return (0, 0);
    };
    let mut it = line.split_whitespace();
    let total = it.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let used = it.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    (total, used)
}

fn classify_process(name: &str, cmdline: &str, uid: u32, ppid: i32) -> ProcessKind {
    if ppid == 2 || name.starts_with("kworker") || name.starts_with("ksoftirq") || cmdline.is_empty()
    {
        return ProcessKind::Kernel;
    }
    let lower = name.to_lowercase();
    if matches!(
        lower.as_str(),
        "bash" | "zsh" | "fish" | "sh" | "foot" | "alacritty" | "kitty" | "ghostty" | "tmux"
    ) {
        return ProcessKind::Terminal;
    }
    if matches!(
        lower.as_str(),
        "hyprland" | "discord" | "zed" | "passwords" | "cirrus" | "lyra" | "quickshell"
    ) {
        return ProcessKind::App;
    }
    if uid == 0
        || lower.ends_with('d')
        || lower.contains("daemon")
        || lower.contains("systemd")
        || lower.contains("dbus")
        || lower.contains("pipewire")
        || lower.contains("wireplumber")
    {
        return ProcessKind::Daemon;
    }
    ProcessKind::App
}

// ── Human-Readable Formatters ────────────────────────────────────────────────

pub fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    const TB: f64 = 1024.0 * 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= TB {
        format!("{:.2} TB", b / TB)
    } else if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

pub fn format_rate(bps: f64) -> String {
    if bps < 10.0 {
        return "0 B/s".into();
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    if bps >= GB {
        format!("{:.2} GB/s", bps / GB)
    } else if bps >= MB {
        format!("{:.1} MB/s", bps / MB)
    } else if bps >= KB {
        format!("{:.1} KB/s", bps / KB)
    } else {
        format!("{:.0} B/s", bps)
    }
}

pub fn format_cpu_time(secs: f64) -> String {
    let total = secs.max(0.0);
    let hours = (total / 3600.0) as u64;
    let mins = ((total % 3600.0) / 60.0) as u64;
    let s = total % 60.0;
    if hours > 0 {
        format!("{hours}:{mins:02}:{s:04.1}")
    } else {
        format!("{mins}:{s:05.2}")
    }
}

pub fn format_uptime(secs: u64) -> String {
    let days = secs / 86400;
    let hours = (secs % 86400) / 3600;
    let mins = (secs % 3600) / 60;
    if days > 0 {
        format!("{days}d {hours}h {mins}m")
    } else if hours > 0 {
        format!("{hours}h {mins}m")
    } else {
        format!("{mins}m")
    }
}

// ── Deterministic `--mock` Dataset ───────────────────────────────────────────

pub fn mock_sample_and_history() -> (TelemetrySample, HistoryBuffers) {
    let processes = vec![
        ProcessInfo {
            pid: 1842,
            ppid: 1,
            name: "cirrus".into(),
            cmdline: "/home/dj/.local/bin/cirrus --enable-features=LiquidGlass".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'R',
            cpu_pct: 18.4,
            cpu_time_secs: 492.34,
            threads: 42,
            rss_bytes: 1_180_000_000,
            shared_bytes: 142_000_000,
            virt_bytes: 18_400_000_000,
            disk_read_bytes: 418_000_000,
            disk_write_bytes: 194_000_000,
            disk_read_rate: 4_820_000.0,
            disk_write_rate: 1_940_000.0,
            open_fds: 214,
            open_sockets: 38,
            energy_impact: 22.8,
            kind: ProcessKind::App,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 9412,
            ppid: 8820,
            name: "rustc".into(),
            cmdline: "rustc --crate-name activity_monitor --edition=2024 src/main.rs -C opt-level=3".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'R',
            cpu_pct: 64.2,
            cpu_time_secs: 184.12,
            threads: 12,
            rss_bytes: 842_000_000,
            shared_bytes: 68_000_000,
            virt_bytes: 3_120_000_000,
            disk_read_bytes: 612_000_000,
            disk_write_bytes: 388_000_000,
            disk_read_rate: 18_400_000.0,
            disk_write_rate: 11_200_000.0,
            open_fds: 64,
            open_sockets: 0,
            energy_impact: 58.6,
            kind: ProcessKind::Terminal,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 612,
            ppid: 1,
            name: "Hyprland".into(),
            cmdline: "/usr/bin/Hyprland".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'S',
            cpu_pct: 7.8,
            cpu_time_secs: 1842.90,
            threads: 9,
            rss_bytes: 412_000_000,
            shared_bytes: 196_000_000,
            virt_bytes: 4_920_000_000,
            disk_read_bytes: 84_000_000,
            disk_write_bytes: 12_000_000,
            disk_read_rate: 120_000.0,
            disk_write_rate: 18_000.0,
            open_fds: 168,
            open_sockets: 52,
            energy_impact: 8.2,
            kind: ProcessKind::App,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 4218,
            ppid: 1,
            name: "lyra".into(),
            cmdline: "/home/dj/.local/lib/lyra/lyra".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'S',
            cpu_pct: 4.1,
            cpu_time_secs: 218.55,
            threads: 18,
            rss_bytes: 298_000_000,
            shared_bytes: 72_000_000,
            virt_bytes: 2_840_000_000,
            disk_read_bytes: 146_000_000,
            disk_write_bytes: 64_000_000,
            disk_read_rate: 640_000.0,
            disk_write_rate: 110_000.0,
            open_fds: 92,
            open_sockets: 14,
            energy_impact: 4.9,
            kind: ProcessKind::App,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 5109,
            ppid: 1,
            name: "passwords".into(),
            cmdline: "/home/dj/.local/bin/passwords".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'S',
            cpu_pct: 1.4,
            cpu_time_secs: 38.40,
            threads: 11,
            rss_bytes: 146_000_000,
            shared_bytes: 44_000_000,
            virt_bytes: 1_920_000_000,
            disk_read_bytes: 28_000_000,
            disk_write_bytes: 4_200_000,
            disk_read_rate: 0.0,
            disk_write_rate: 0.0,
            open_fds: 48,
            open_sockets: 4,
            energy_impact: 1.3,
            kind: ProcessKind::App,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 8820,
            ppid: 3102,
            name: "cargo".into(),
            cmdline: "cargo build --release".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'S',
            cpu_pct: 3.6,
            cpu_time_secs: 61.18,
            threads: 8,
            rss_bytes: 194_000_000,
            shared_bytes: 18_000_000,
            virt_bytes: 1_210_000_000,
            disk_read_bytes: 280_000_000,
            disk_write_bytes: 92_000_000,
            disk_read_rate: 2_100_000.0,
            disk_write_rate: 840_000.0,
            open_fds: 52,
            open_sockets: 6,
            energy_impact: 5.1,
            kind: ProcessKind::Terminal,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 2204,
            ppid: 1,
            name: "quickshell".into(),
            cmdline: "/usr/bin/quickshell -c omarchy".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'S',
            cpu_pct: 2.2,
            cpu_time_secs: 412.08,
            threads: 16,
            rss_bytes: 264_000_000,
            shared_bytes: 82_000_000,
            virt_bytes: 3_420_000_000,
            disk_read_bytes: 54_000_000,
            disk_write_bytes: 8_400_000,
            disk_read_rate: 24_000.0,
            disk_write_rate: 8_000.0,
            open_fds: 112,
            open_sockets: 19,
            energy_impact: 2.1,
            kind: ProcessKind::App,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 3102,
            ppid: 612,
            name: "foot".into(),
            cmdline: "/usr/bin/foot".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'S',
            cpu_pct: 1.9,
            cpu_time_secs: 94.62,
            threads: 6,
            rss_bytes: 98_000_000,
            shared_bytes: 32_000_000,
            virt_bytes: 840_000_000,
            disk_read_bytes: 19_000_000,
            disk_write_bytes: 1_200_000,
            disk_read_rate: 0.0,
            disk_write_rate: 0.0,
            open_fds: 34,
            open_sockets: 2,
            energy_impact: 1.6,
            kind: ProcessKind::Terminal,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 1184,
            ppid: 1,
            name: "pipewire".into(),
            cmdline: "/usr/bin/pipewire".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'S',
            cpu_pct: 1.1,
            cpu_time_secs: 288.45,
            threads: 4,
            rss_bytes: 42_000_000,
            shared_bytes: 18_000_000,
            virt_bytes: 390_000_000,
            disk_read_bytes: 6_400_000,
            disk_write_bytes: 120_000,
            disk_read_rate: 0.0,
            disk_write_rate: 0.0,
            open_fds: 68,
            open_sockets: 11,
            energy_impact: 0.9,
            kind: ProcessKind::Daemon,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 1490,
            ppid: 1,
            name: "icp-orion-daemon".into(),
            cmdline: "python3 icp_orion_daemon.py".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'S',
            cpu_pct: 0.3,
            cpu_time_secs: 14.20,
            threads: 3,
            rss_bytes: 84_000_000,
            shared_bytes: 14_000_000,
            virt_bytes: 510_000_000,
            disk_read_bytes: 18_000_000,
            disk_write_bytes: 6_100_000,
            disk_read_rate: 0.0,
            disk_write_rate: 0.0,
            open_fds: 26,
            open_sockets: 5,
            energy_impact: 0.3,
            kind: ProcessKind::Daemon,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 1482,
            ppid: 1,
            name: "anisette-rs".into(),
            cmdline: "/home/dj/.local/bin/anisette-rs serve --port 6970".into(),
            user: "dj".into(),
            uid: 1000,
            state: 'S',
            cpu_pct: 0.1,
            cpu_time_secs: 2.14,
            threads: 4,
            rss_bytes: 14_000_000,
            shared_bytes: 6_000_000,
            virt_bytes: 210_000_000,
            disk_read_bytes: 2_100_000,
            disk_write_bytes: 120_000,
            disk_read_rate: 0.0,
            disk_write_rate: 0.0,
            open_fds: 18,
            open_sockets: 2,
            energy_impact: 0.1,
            kind: ProcessKind::Daemon,
            detail: None,
            extra_info: Vec::new(),
        },
        ProcessInfo {
            pid: 412,
            ppid: 1,
            name: "systemd-journald".into(),
            cmdline: "/usr/lib/systemd/systemd-journald".into(),
            user: "root".into(),
            uid: 0,
            state: 'S',
            cpu_pct: 0.4,
            cpu_time_secs: 68.10,
            threads: 1,
            rss_bytes: 64_000_000,
            shared_bytes: 48_000_000,
            virt_bytes: 412_000_000,
            disk_read_bytes: 14_000_000,
            disk_write_bytes: 128_000_000,
            disk_read_rate: 0.0,
            disk_write_rate: 42_000.0,
            open_fds: 44,
            open_sockets: 8,
            energy_impact: 0.4,
            kind: ProcessKind::Daemon,
            detail: None,
            extra_info: Vec::new(),
        },
    ];

    let snapshot = SystemSnapshot {
        cpu_user_pct: 24.6,
        cpu_sys_pct: 6.8,
        cpu_idle_pct: 68.6,
        cpu_total_pct: 31.4,
        core_count: 24,
        freq_ghz: 4.45,
        load_avg: [2.14, 1.86, 1.42],
        uptime_secs: 86400 * 2 + 3600 * 7 + 60 * 24,
        total_threads: 1_482,
        process_count: 342,

        mem_total: 32 * 1024 * 1024 * 1024,
        mem_used: 14_820_000_000,
        mem_available: 19_540_000_000,
        mem_cached: 8_940_000_000,
        mem_buffers: 612_000_000,
        mem_slab: 1_420_000_000,
        mem_app: 13_400_000_000,
        mem_zswap: 0,
        mem_zswapped: 0,
        swap_total: 8 * 1024 * 1024 * 1024,
        swap_used: 248_000_000,
        mem_pressure_pct: 43.2,

        power_watts: Some(18.4),
        battery_pct: Some(86.0),
        on_ac: true,
        temp_celsius: Some(54.2),
        energy_total_impact: 42.5,

        disk_read_rate: 26_100_000.0,
        disk_write_rate: 14_150_000.0,
        disk_read_total: 42_800_000_000,
        disk_write_total: 18_900_000_000,
        disk_reads_ps: 642.0,
        disk_writes_ps: 318.0,
        root_fs_total: 1_000_000_000_000,
        root_fs_used: 412_000_000_000,

        net_rx_rate: 6_420_000.0,
        net_tx_rate: 1_280_000.0,
        net_rx_total: 14_200_000_000,
        net_tx_total: 3_840_000_000,
        net_rx_packets: 11_482_120,
        net_tx_packets: 5_912_440,
        primary_iface: "wlan0".into(),
    };

    let mut history = HistoryBuffers::default();
    history.cpu_user.clear();
    history.cpu_sys.clear();
    history.mem_pressure.clear();
    history.energy.clear();
    history.disk_read.clear();
    history.disk_write.clear();
    history.net_rx.clear();
    history.net_tx.clear();

    for i in 0..HISTORY_LEN {
        let t = i as f32 / HISTORY_LEN as f32;
        let wave = (t * 11.0).sin() * 6.5 + (t * 23.0).cos() * 3.2;
        let burst = if (36..48).contains(&i) { 14.0 } else { 0.0 };
        let u = (20.0 + wave + burst).clamp(6.0, 72.0);
        let s = (6.0 + (t * 17.0).sin() * 2.2 + burst * 0.25).clamp(2.5, 22.0);
        history.cpu_user.push_back(u);
        history.cpu_sys.push_back(s);
        history
            .mem_pressure
            .push_back((38.0 + t * 6.0 + (t * 7.0).sin() * 2.4).clamp(15.0, 90.0));
        history
            .energy
            .push_back((28.0 + wave * 1.1 + burst * 0.9).clamp(8.0, 88.0));
        history
            .disk_read
            .push_back((14.0 + (t * 13.0).sin().abs() * 18.0 + burst * 0.8).max(0.5));
        history
            .disk_write
            .push_back((6.0 + (t * 19.0).cos().abs() * 11.0 + burst * 0.5).max(0.2));
        history
            .net_rx
            .push_back((3.2 + (t * 15.0).sin().abs() * 5.8).max(0.1));
        history
            .net_tx
            .push_back((0.8 + (t * 21.0).cos().abs() * 2.1).max(0.05));
    }

    (
        TelemetrySample {
            snapshot,
            processes,
        },
        history,
    )
}

// ── Process Annotations (Cirrus Web Content & Open Runtime Protocol) ─────────

#[derive(Debug, Default)]
struct AnnotationEntry {
    pid: Option<i32>,
    webkit_process_id: Option<u64>,
    cmdline_contains: Option<String>,
    label: Option<String>,
    detail: Option<String>,
    url: Option<String>,
    title: Option<String>,
    tabs: Option<u32>,
    audible: bool,
    private: bool,
    extra: Vec<(String, String)>,
}

#[derive(Debug, Default)]
struct AnnotationBundle {
    owner_pid: Option<i32>,
    app: Option<String>,
    entries: Vec<AnnotationEntry>,
}

fn has_ancestor(pid: i32, ancestor: i32, ppid_map: &HashMap<i32, i32>) -> bool {
    let mut cur = pid;
    for _ in 0..16 {
        if cur == ancestor {
            return true;
        }
        let Some(&parent) = ppid_map.get(&cur) else {
            return false;
        };
        if parent <= 1 || parent == cur {
            return false;
        }
        cur = parent;
    }
    false
}

fn extract_webkit_process_id(cmdline: &str) -> Option<u64> {
    let mut tokens = cmdline.split_whitespace();
    while let Some(tok) = tokens.next() {
        if tok.ends_with("WebKitWebProcess") {
            return tokens.next().and_then(|s| s.parse::<u64>().ok());
        }
    }
    None
}

fn parse_annotation_bundle(txt: &str) -> Option<AnnotationBundle> {
    let val = serde_json::from_str::<serde_json::Value>(txt).ok()?;
    let owner_pid = val
        .get("owner_pid")
        .and_then(|v| v.as_i64())
        .map(|v| v as i32);
    let app = val
        .get("app")
        .and_then(|v| v.as_str())
        .map(|s| s.to_owned());
    let mut entries = Vec::new();
    if let Some(arr) = val.get("processes").and_then(|v| v.as_array()) {
        for item in arr {
            let mut extra = Vec::new();
            if let Some(obj) = item.get("extra").and_then(|v| v.as_object()) {
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        extra.push((k.clone(), s.to_owned()));
                    } else {
                        extra.push((k.clone(), v.to_string()));
                    }
                }
            }
            entries.push(AnnotationEntry {
                pid: item.get("pid").and_then(|v| v.as_i64()).map(|v| v as i32),
                webkit_process_id: item.get("webkit_process_id").and_then(|v| v.as_u64()),
                cmdline_contains: item
                    .get("cmdline_contains")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned()),
                label: item
                    .get("label")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned()),
                detail: item
                    .get("detail")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned()),
                url: item
                    .get("url")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned()),
                title: item
                    .get("title")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_owned()),
                tabs: item
                    .get("tabs")
                    .and_then(|v| v.as_u64())
                    .map(|v| v as u32),
                audible: item
                    .get("audible")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                private: item
                    .get("private")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
                extra,
            });
        }
    }
    Some(AnnotationBundle {
        owner_pid,
        app,
        entries,
    })
}

fn load_runtime_annotations() -> Vec<AnnotationBundle> {
    let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") else {
        return Vec::new();
    };
    let mut bundles = Vec::new();
    let dir = Path::new(&runtime_dir).join("activity-monitor/processes");
    if let Ok(entries) = fs::read_dir(&dir) {
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "json")
                && let Ok(txt) = fs::read_to_string(&p)
                && let Some(b) = parse_annotation_bundle(&txt)
            {
                bundles.push(b);
            }
        }
    }
    let cirrus_legacy = Path::new(&runtime_dir).join("cirrus/processes.json");
    if let Ok(txt) = fs::read_to_string(&cirrus_legacy)
        && let Some(b) = parse_annotation_bundle(&txt)
    {
        bundles.push(b);
    }
    bundles
}

fn apply_bundles(processes: &mut [ProcessInfo], bundles: &[AnnotationBundle]) {
    let ppid_map: HashMap<i32, i32> = processes.iter().map(|p| (p.pid, p.ppid)).collect();
    let live_pids: std::collections::HashSet<i32> = processes.iter().map(|p| p.pid).collect();

    // 1. Zero-config clean naming for Cirrus and its WebKit subprocesses.
    let mut cirrus_pids = Vec::new();
    for p in processes.iter_mut() {
        let exe_base = p
            .cmdline
            .split_whitespace()
            .next()
            .and_then(|s| s.rsplit('/').next())
            .unwrap_or("");
        if exe_base == "cirrus" {
            cirrus_pids.push(p.pid);
            p.name = "Cirrus".into();
            p.kind = ProcessKind::App;
        }
    }

    if !cirrus_pids.is_empty() {
        for p in processes.iter_mut() {
            let is_cirrus_child = cirrus_pids
                .iter()
                .any(|&cp| p.pid != cp && has_ancestor(p.pid, cp, &ppid_map));
            if !is_cirrus_child {
                continue;
            }
            if p.name.starts_with("WebKitWebProces")
                || (p.cmdline.contains("WebKitWebProcess") && p.name != "bwrap")
            {
                p.name = "Cirrus Web Content".into();
                p.kind = ProcessKind::App;
                if let Some(wpid) = extract_webkit_process_id(&p.cmdline) {
                    p.extra_info.push(("WebKit Process ID".into(), wpid.to_string()));
                }
            } else if p.name.starts_with("WebKitNetworkPr")
                || p.cmdline.contains("WebKitNetworkProcess")
            {
                p.name = "Cirrus Networking".into();
                p.kind = ProcessKind::App;
            } else if p.name.starts_with("WebKitGPUProces")
                || p.cmdline.contains("WebKitGPUProcess")
            {
                p.name = "Cirrus Graphics".into();
                p.kind = ProcessKind::App;
            }
        }
    }

    // 2. Apply external runtime JSON annotations (e.g., Cirrus reporting live tab URLs/titles).
    for bundle in bundles {
        if let Some(owner) = bundle.owner_pid
            && !live_pids.contains(&owner)
        {
            continue;
        }
        for entry in &bundle.entries {
            for p in processes.iter_mut() {
                // Skip bwrap wrapper shims when matching WebKitWebProcess so the real renderer gets the label.
                if p.name == "bwrap" && entry.pid.is_none() {
                    continue;
                }
                let matched = if let Some(target_pid) = entry.pid {
                    p.pid == target_pid
                } else {
                    let owner_ok = bundle
                        .owner_pid
                        .is_none_or(|o| has_ancestor(p.pid, o, &ppid_map));
                    if !owner_ok {
                        false
                    } else if let Some(wpid) = entry.webkit_process_id {
                        extract_webkit_process_id(&p.cmdline) == Some(wpid)
                    } else if let Some(needle) = entry.cmdline_contains.as_deref() {
                        !needle.is_empty() && p.cmdline.contains(needle)
                    } else {
                        false
                    }
                };
                if !matched {
                    continue;
                }

                let app_prefix = bundle.app.as_deref().unwrap_or("Cirrus");
                if entry.private {
                    p.name = format!("Private Browsing — {app_prefix}");
                    p.detail = Some("Private Tab".into());
                    p.extra_info.push(("Privacy".into(), "Private Browsing".into()));
                } else {
                    if let Some(lbl) = &entry.label
                        && !lbl.is_empty()
                    {
                        p.name = lbl.clone();
                    }
                    let mut detail_parts = Vec::new();
                    if let Some(d) = &entry.detail
                        && !d.is_empty()
                    {
                        detail_parts.push(d.clone());
                    } else if let Some(t) = &entry.title
                        && !t.is_empty()
                    {
                        detail_parts.push(t.clone());
                    }
                    if entry.audible {
                        detail_parts.push("Playing Audio".into());
                    }
                    if let Some(n) = entry.tabs
                        && n > 1
                    {
                        detail_parts.push(format!("{n} tabs"));
                    }
                    if !detail_parts.is_empty() {
                        p.detail = Some(detail_parts.join(" · "));
                    }
                    if let Some(title) = &entry.title
                        && !title.is_empty()
                    {
                        p.extra_info.push(("Page Title".into(), title.clone()));
                    }
                    if let Some(url) = &entry.url
                        && !url.is_empty()
                    {
                        p.extra_info.push(("URL".into(), url.clone()));
                    }
                    if let Some(tabs) = entry.tabs {
                        p.extra_info.push(("Open Tabs".into(), tabs.to_string()));
                    }
                    if entry.audible {
                        p.extra_info.push(("Audio".into(), "Playing".into()));
                    }
                }
                for (k, v) in &entry.extra {
                    p.extra_info.push((k.clone(), v.clone()));
                }
                p.kind = ProcessKind::App;
            }
        }
    }
}

fn apply_process_annotations(processes: &mut [ProcessInfo]) {
    let bundles = load_runtime_annotations();
    apply_bundles(processes, &bundles);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_bytes_scales_cleanly() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2 KB");
        assert_eq!(format_bytes(150 * 1024 * 1024), "150.0 MB");
        assert_eq!(format_bytes(16 * 1024 * 1024 * 1024), "16.00 GB");
    }

    #[test]
    fn format_cpu_time_formats_mins_and_hours() {
        assert_eq!(format_cpu_time(65.25), "1:05.25");
        assert_eq!(format_cpu_time(3661.4), "1:01:01.4");
    }

    #[test]
    fn parse_proc_stat_handles_spaces_and_parens_in_comm() {
        let line = "4242 (Web Content (1)) R 1000 4242 4242 0 -1 4194304 100 0 0 0 120 30 0 0 20 0 8 0 999 0 2500";
        let p = parse_proc_stat_line(line).expect("valid stat");
        assert_eq!(p.comm, "Web Content (1)");
        assert_eq!(p.state, 'R');
        assert_eq!(p.ppid, 1000);
        assert_eq!(p.utime, 120);
        assert_eq!(p.stime, 30);
        assert_eq!(p.threads, 8);
        assert_eq!(p.rss_pages, 2500);
    }

    #[test]
    fn parse_meminfo_computes_pressure() {
        let txt = "MemTotal:       16000000 kB\nMemFree:         2000000 kB\nMemAvailable:    8000000 kB\nBuffers:          500000 kB\nCached:          4000000 kB\nSReclaimable:    1000000 kB\nSlab:            1500000 kB\nSwapTotal:       4000000 kB\nSwapFree:        4000000 kB\n";
        let mut s = SystemSnapshot::default();
        parse_meminfo(txt, &mut s);
        assert_eq!(s.mem_total, 16_000_000 * 1024);
        assert_eq!(s.mem_used, 8_000_000 * 1024);
        assert!((s.mem_pressure_pct - 50.0).abs() < 0.1);
    }

    #[test]
    fn cirrus_annotations_match_through_bwrap_by_webkit_process_id() {
        let mut procs = vec![
            ProcessInfo {
                pid: 100,
                ppid: 1,
                name: "main".into(),
                cmdline: "/home/dj/.local/bin/cirrus".into(),
                user: "dj".into(),
                uid: 1000,
                state: 'S',
                cpu_pct: 1.0,
                cpu_time_secs: 1.0,
                threads: 8,
                rss_bytes: 100,
                shared_bytes: 0,
                virt_bytes: 0,
                disk_read_bytes: 0,
                disk_write_bytes: 0,
                disk_read_rate: 0.0,
                disk_write_rate: 0.0,
                open_fds: 10,
                open_sockets: 2,
                energy_impact: 1.0,
                kind: ProcessKind::Daemon,
                detail: None,
                extra_info: Vec::new(),
            },
            ProcessInfo {
                pid: 101,
                ppid: 100,
                name: "bwrap".into(),
                cmdline: "/usr/bin/bwrap --args 95 -- /usr/libexec/WebKitWebProcess 24 183".into(),
                user: "dj".into(),
                uid: 1000,
                state: 'S',
                cpu_pct: 0.0,
                cpu_time_secs: 0.0,
                threads: 1,
                rss_bytes: 10,
                shared_bytes: 0,
                virt_bytes: 0,
                disk_read_bytes: 0,
                disk_write_bytes: 0,
                disk_read_rate: 0.0,
                disk_write_rate: 0.0,
                open_fds: 2,
                open_sockets: 0,
                energy_impact: 0.0,
                kind: ProcessKind::Daemon,
                detail: None,
                extra_info: Vec::new(),
            },
            ProcessInfo {
                pid: 102,
                ppid: 101,
                name: "WebKitWebProces".into(),
                cmdline: "/usr/libexec/webkitgtk-6.0/WebKitWebProcess 24 183".into(),
                user: "dj".into(),
                uid: 1000,
                state: 'R',
                cpu_pct: 12.0,
                cpu_time_secs: 20.0,
                threads: 14,
                rss_bytes: 250_000_000,
                shared_bytes: 0,
                virt_bytes: 0,
                disk_read_bytes: 0,
                disk_write_bytes: 0,
                disk_read_rate: 0.0,
                disk_write_rate: 0.0,
                open_fds: 32,
                open_sockets: 4,
                energy_impact: 10.2,
                kind: ProcessKind::App,
                detail: None,
                extra_info: Vec::new(),
            },
        ];

        let bundle = parse_annotation_bundle(
            r#"{
                "owner_pid": 100,
                "app": "Cirrus",
                "processes": [
                    {
                        "webkit_process_id": 24,
                        "label": "github.com — Cirrus Web Content",
                        "title": "DjDeveloperr/ActivityMonitor",
                        "url": "https://github.com/DjDeveloperr/ActivityMonitor",
                        "tabs": 2,
                        "audible": true
                    }
                ]
            }"#,
        )
        .expect("valid annotation json");

        apply_bundles(&mut procs, &[bundle]);
        assert_eq!(procs[0].name, "Cirrus");
        assert_eq!(procs[1].name, "bwrap");
        assert_eq!(procs[2].name, "github.com — Cirrus Web Content");
        assert_eq!(
            procs[2].detail.as_deref(),
            Some("DjDeveloperr/ActivityMonitor · Playing Audio · 2 tabs")
        );
        assert!(procs[2]
            .extra_info
            .iter()
            .any(|(k, v)| k == "URL" && v == "https://github.com/DjDeveloperr/ActivityMonitor"));
    }

    #[test]
    fn resolve_process_name_recovers_truncated_linux_comm() {
        assert_eq!(
            resolve_process_name(
                "activity-monito",
                &["/home/dj/.local/bin/activity-monitor".into()]
            ),
            "activity-monitor"
        );
        assert_eq!(
            resolve_process_name(
                "gnome-keyring-d",
                &["/usr/bin/gnome-keyring-daemon".into(), "--start".into()]
            ),
            "gnome-keyring-daemon"
        );
        // Script executed via interpreter whose comm was set to the script name.
        assert_eq!(
            resolve_process_name(
                "aurora-sync-dae",
                &["/usr/bin/python3".into(), "/usr/local/bin/aurora-sync-daemon".into()]
            ),
            "aurora-sync-daemon"
        );
        // Custom prctl(PR_SET_NAME) or short names are never overwritten.
        assert_eq!(
            resolve_process_name(
                "Isolated Web Co",
                &["/usr/lib/firefox/firefox".into(), "-contentproc".into()]
            ),
            "Isolated Web Co"
        );
        assert_eq!(
            resolve_process_name("bash", &["/usr/bin/bash".into()]),
            "bash"
        );
    }

    #[test]
    fn live_collector_reads_linux_proc() {
        let mut c = TelemetryCollector::new();
        let s1 = c.sample();
        std::thread::sleep(std::time::Duration::from_millis(60));
        let s2 = c.sample();
        assert!(s2.snapshot.core_count >= 1);
        assert!(s2.snapshot.mem_total > 0);
        assert!(s2.snapshot.mem_used <= s2.snapshot.mem_total);
        assert!(!s2.processes.is_empty());
        assert!(!s2.snapshot.cpu_total_pct.is_nan());
        assert!(s1.processes.len() >= 1);
    }
}
