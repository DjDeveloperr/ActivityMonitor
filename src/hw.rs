//! Rich Linux hardware telemetry: per-core CPU, GPUs (NVIDIA + DRM/AMD/Intel),
//! per-device NVMe/SATA storage, per-NIC networking, subsystem power rails,
//! thermal sensors, and PWM fan monitoring & control.

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use crate::sys::HISTORY_LEN;

// ── Data Types ───────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct CpuHardware {
    pub model: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub l3_cache_kb: u64,
    pub cur_ghz: f32,
    pub max_ghz: f32,
    pub per_core_pct: Vec<f32>,
    pub context_switches_ps: f64,
    pub interrupts_ps: f64,
}

#[derive(Clone, Debug)]
pub struct GpuDevice {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub driver: String,
    pub util_pct: f32,
    pub mem_util_pct: f32,
    pub vram_used_bytes: u64,
    pub vram_total_bytes: u64,
    pub temp_c: Option<f32>,
    pub power_watts: Option<f32>,
    pub power_limit_watts: Option<f32>,
    pub fan_pct: Option<u8>,
    pub core_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct DiskDevice {
    pub name: String,
    pub model: String,
    pub transport: String,
    pub capacity_bytes: u64,
    pub read_rate: f64,
    pub write_rate: f64,
    pub reads_ps: f64,
    pub writes_ps: f64,
    pub active_pct: f32,
    pub temp_c: Option<f32>,
    pub read_total: u64,
    pub write_total: u64,
}

#[derive(Clone, Debug)]
pub struct NetDevice {
    pub name: String,
    pub kind: String,
    pub state: String,
    pub speed_mbps: Option<u32>,
    pub ipv4: Option<String>,
    pub mac: Option<String>,
    pub rx_rate: f64,
    pub tx_rate: f64,
    pub rx_total: u64,
    pub tx_total: u64,
    pub rx_packets: u64,
    pub tx_packets: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerCategory {
    Cpu,
    Gpu,
    Memory,
    System,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct PowerRail {
    pub name: String,
    pub source: String,
    pub watts: f32,
    pub limit_watts: Option<f32>,
    pub category: PowerCategory,
}

#[derive(Clone, Debug)]
pub struct BatteryDetails {
    pub name: String,
    pub pct: f32,
    pub status: String,
    pub on_ac: bool,
    pub power_watts: Option<f32>,
    pub energy_now_wh: Option<f32>,
    pub energy_full_wh: Option<f32>,
    pub health_pct: Option<f32>,
    pub cycles: Option<u32>,
    pub voltage_v: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThermalCategory {
    Cpu,
    Gpu,
    Storage,
    System,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ThermalSensor {
    pub id: String,
    pub name: String,
    pub chip: String,
    pub category: ThermalCategory,
    pub temp_c: f32,
    pub high_c: Option<f32>,
    pub crit_c: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FanMode {
    Auto,
    Manual,
    ReadOnly,
}

#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct FanChannel {
    pub id: String,
    pub name: String,
    pub chip: String,
    pub rpm: Option<u32>,
    pub pwm_pct: Option<u8>,
    pub mode: FanMode,
    pub pwm_path: Option<PathBuf>,
    pub enable_path: Option<PathBuf>,
    pub writable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct HardwareSnapshot {
    pub cpu: CpuHardware,
    pub gpus: Vec<GpuDevice>,
    pub disks: Vec<DiskDevice>,
    pub nets: Vec<NetDevice>,
    pub power_rails: Vec<PowerRail>,
    pub total_power_watts: f32,
    pub rapl_restricted: bool,
    pub battery: Option<BatteryDetails>,
    pub thermals: Vec<ThermalSensor>,
    pub fans: Vec<FanChannel>,
}

/// Rolling 60-sample device histories for Performance & Power/Thermals charts.
#[derive(Clone, Debug)]
pub struct HardwareHistory {
    pub per_core: Vec<VecDeque<f32>>,
    pub gpu_util: HashMap<String, VecDeque<f32>>,
    pub disk_read: HashMap<String, VecDeque<f32>>,
    pub disk_write: HashMap<String, VecDeque<f32>>,
    pub net_rx: HashMap<String, VecDeque<f32>>,
    pub net_tx: HashMap<String, VecDeque<f32>>,
    pub total_power: VecDeque<f32>,
    pub cpu_temp: VecDeque<f32>,
    pub gpu_temp: VecDeque<f32>,
}

impl HardwareHistory {
    pub fn new() -> Self {
        Self {
            per_core: Vec::new(),
            gpu_util: HashMap::new(),
            disk_read: HashMap::new(),
            disk_write: HashMap::new(),
            net_rx: HashMap::new(),
            net_tx: HashMap::new(),
            total_power: VecDeque::from(vec![0.0; HISTORY_LEN]),
            cpu_temp: VecDeque::from(vec![0.0; HISTORY_LEN]),
            gpu_temp: VecDeque::from(vec![0.0; HISTORY_LEN]),
        }
    }

    /// Seed initial history buffers with the first real hardware sample so live charts start
    /// from a steady baseline rather than spiking vertically from zero on launch.
    pub fn seed_baseline(&mut self, hw: &HardwareSnapshot) {
        self.per_core = hw
            .cpu
            .per_core_pct
            .iter()
            .map(|&pct| VecDeque::from(vec![pct; HISTORY_LEN]))
            .collect();
        for g in &hw.gpus {
            self.gpu_util
                .insert(g.id.clone(), VecDeque::from(vec![g.util_pct; HISTORY_LEN]));
        }
        for d in &hw.disks {
            self.disk_read.insert(
                d.name.clone(),
                VecDeque::from(vec![(d.read_rate / 1_048_576.0) as f32; HISTORY_LEN]),
            );
            self.disk_write.insert(
                d.name.clone(),
                VecDeque::from(vec![(d.write_rate / 1_048_576.0) as f32; HISTORY_LEN]),
            );
        }
        for n in &hw.nets {
            self.net_rx.insert(
                n.name.clone(),
                VecDeque::from(vec![(n.rx_rate / 1_048_576.0) as f32; HISTORY_LEN]),
            );
            self.net_tx.insert(
                n.name.clone(),
                VecDeque::from(vec![(n.tx_rate / 1_048_576.0) as f32; HISTORY_LEN]),
            );
        }
        self.total_power = VecDeque::from(vec![hw.total_power_watts; HISTORY_LEN]);
        let cpu_t = hw
            .thermals
            .iter()
            .filter(|s| s.category == ThermalCategory::Cpu)
            .map(|s| s.temp_c)
            .fold(0.0f32, f32::max);
        let gpu_t = hw
            .thermals
            .iter()
            .filter(|s| s.category == ThermalCategory::Gpu)
            .map(|s| s.temp_c)
            .fold(0.0f32, f32::max);
        self.cpu_temp = VecDeque::from(vec![cpu_t; HISTORY_LEN]);
        self.gpu_temp = VecDeque::from(vec![gpu_t; HISTORY_LEN]);
    }

    pub fn push(&mut self, hw: &HardwareSnapshot) {
        if self.per_core.len() != hw.cpu.per_core_pct.len() {
            self.per_core = (0..hw.cpu.per_core_pct.len())
                .map(|_| VecDeque::from(vec![0.0; HISTORY_LEN]))
                .collect();
        }
        for (i, &pct) in hw.cpu.per_core_pct.iter().enumerate() {
            push_cap(&mut self.per_core[i], pct);
        }

        for g in &hw.gpus {
            let buf = self
                .gpu_util
                .entry(g.id.clone())
                .or_insert_with(|| VecDeque::from(vec![0.0; HISTORY_LEN]));
            push_cap(buf, g.util_pct);
        }

        for d in &hw.disks {
            let rbuf = self
                .disk_read
                .entry(d.name.clone())
                .or_insert_with(|| VecDeque::from(vec![0.0; HISTORY_LEN]));
            let wbuf = self
                .disk_write
                .entry(d.name.clone())
                .or_insert_with(|| VecDeque::from(vec![0.0; HISTORY_LEN]));
            push_cap(rbuf, (d.read_rate / 1_048_576.0) as f32);
            push_cap(wbuf, (d.write_rate / 1_048_576.0) as f32);
        }

        for n in &hw.nets {
            let rbuf = self
                .net_rx
                .entry(n.name.clone())
                .or_insert_with(|| VecDeque::from(vec![0.0; HISTORY_LEN]));
            let tbuf = self
                .net_tx
                .entry(n.name.clone())
                .or_insert_with(|| VecDeque::from(vec![0.0; HISTORY_LEN]));
            push_cap(rbuf, (n.rx_rate / 1_048_576.0) as f32);
            push_cap(tbuf, (n.tx_rate / 1_048_576.0) as f32);
        }

        push_cap(&mut self.total_power, hw.total_power_watts);

        let cpu_t = hw
            .thermals
            .iter()
            .filter(|s| s.category == ThermalCategory::Cpu)
            .map(|s| s.temp_c)
            .fold(0.0f32, f32::max);
        let gpu_t = hw
            .thermals
            .iter()
            .filter(|s| s.category == ThermalCategory::Gpu)
            .map(|s| s.temp_c)
            .fold(0.0f32, f32::max);
        push_cap(&mut self.cpu_temp, cpu_t);
        push_cap(&mut self.gpu_temp, gpu_t);
    }
}

fn push_cap(q: &mut VecDeque<f32>, v: f32) {
    if q.len() >= HISTORY_LEN {
        q.pop_front();
    }
    q.push_back(if v.is_finite() { v } else { 0.0 });
}

// ── Live Hardware Collector ──────────────────────────────────────────────────

#[derive(Clone, Copy, Default)]
struct CoreJiffies {
    active: u64,
    total: u64,
}

#[derive(Clone, Copy, Default)]
struct DiskPrev {
    read_bytes: u64,
    write_bytes: u64,
    reads: u64,
    writes: u64,
    io_ms: u64,
}

#[derive(Clone, Copy, Default)]
struct NetPrev {
    rx_bytes: u64,
    tx_bytes: u64,
}

pub struct HardwareCollector {
    last_time: Option<Instant>,
    prev_cores: Vec<CoreJiffies>,
    prev_ctxt: u64,
    prev_intr: u64,
    prev_disks: HashMap<String, DiskPrev>,
    prev_nets: HashMap<String, NetPrev>,
    prev_rapl: HashMap<PathBuf, (u64, Instant)>,
    has_nvidia_smi: bool,
    cpu_model: String,
    physical_cores: usize,
    l3_cache_kb: u64,
    max_ghz: f32,
    cached_ipv4: HashMap<String, String>,
    ipv4_tick: u32,
}

impl HardwareCollector {
    pub fn new() -> Self {
        let (cpu_model, physical_cores, l3_cache_kb) = read_static_cpu_info();
        let max_ghz = read_max_cpu_ghz();
        let has_nvidia_smi = Command::new("nvidia-smi")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success());

        Self {
            last_time: None,
            prev_cores: Vec::new(),
            prev_ctxt: 0,
            prev_intr: 0,
            prev_disks: HashMap::new(),
            prev_nets: HashMap::new(),
            prev_rapl: HashMap::new(),
            has_nvidia_smi,
            cpu_model,
            physical_cores,
            l3_cache_kb,
            max_ghz,
            cached_ipv4: HashMap::new(),
            ipv4_tick: 0,
        }
    }

    pub fn sample(&mut self) -> HardwareSnapshot {
        let now = Instant::now();
        let dt = self
            .last_time
            .map(|t| now.duration_since(t).as_secs_f64().max(0.05))
            .unwrap_or(1.0);
        self.last_time = Some(now);

        if self.ipv4_tick % 10 == 0 {
            self.cached_ipv4 = read_ipv4_map();
        }
        self.ipv4_tick = self.ipv4_tick.wrapping_add(1);

        let cpu = self.sample_cpu(dt);
        let gpus = self.sample_gpus();
        let disks = self.sample_disks(dt);
        let nets = self.sample_nets(dt);
        let battery = read_system_battery();
        let (power_rails, rapl_restricted) = self.sample_power_rails(now, &gpus, battery.as_ref());
        let total_power_watts = compute_total_power(&power_rails, battery.as_ref());
        let thermals = sample_thermals(&gpus);
        let fans = sample_fans(&gpus);

        HardwareSnapshot {
            cpu,
            gpus,
            disks,
            nets,
            power_rails,
            total_power_watts,
            rapl_restricted,
            battery,
            thermals,
            fans,
        }
    }

    fn sample_cpu(&mut self, dt: f64) -> CpuHardware {
        let mut cur_cores = Vec::new();
        let mut ctxt = 0u64;
        let mut intr = 0u64;

        if let Ok(stat) = fs::read_to_string("/proc/stat") {
            for line in stat.lines() {
                if line.starts_with("cpu") && !line.starts_with("cpu ") {
                    let mut it = line.split_whitespace();
                    let _name = it.next();
                    let vals: Vec<u64> = it.filter_map(|v| v.parse().ok()).collect();
                    if vals.len() >= 4 {
                        let user = vals[0] + vals[1];
                        let sys = vals[2] + vals.get(5).copied().unwrap_or(0) + vals.get(6).copied().unwrap_or(0);
                        let idle = vals[3] + vals.get(4).copied().unwrap_or(0);
                        let steal = vals.get(7).copied().unwrap_or(0);
                        let active = user + sys + steal;
                        cur_cores.push(CoreJiffies {
                            active,
                            total: active + idle,
                        });
                    }
                } else if let Some(rest) = line.strip_prefix("ctxt ") {
                    ctxt = rest.trim().parse().unwrap_or(0);
                } else if let Some(rest) = line.strip_prefix("intr ") {
                    intr = rest
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0);
                }
            }
        }

        let mut per_core_pct = Vec::with_capacity(cur_cores.len());
        for (i, cur) in cur_cores.iter().enumerate() {
            if let Some(prev) = self.prev_cores.get(i) {
                let d_tot = cur.total.saturating_sub(prev.total);
                let d_act = cur.active.saturating_sub(prev.active);
                if d_tot > 0 {
                    per_core_pct.push(((d_act as f64 / d_tot as f64) * 100.0).clamp(0.0, 100.0) as f32);
                } else {
                    per_core_pct.push(0.0);
                }
            } else {
                per_core_pct.push(0.0);
            }
        }

        let context_switches_ps = if self.prev_ctxt > 0 {
            ctxt.saturating_sub(self.prev_ctxt) as f64 / dt
        } else {
            0.0
        };
        let interrupts_ps = if self.prev_intr > 0 {
            intr.saturating_sub(self.prev_intr) as f64 / dt
        } else {
            0.0
        };

        self.prev_cores = cur_cores;
        self.prev_ctxt = ctxt;
        self.prev_intr = intr;

        let logical = per_core_pct.len().max(1);
        CpuHardware {
            model: self.cpu_model.clone(),
            physical_cores: self.physical_cores.max(1).min(logical),
            logical_cores: logical,
            l3_cache_kb: self.l3_cache_kb,
            cur_ghz: read_avg_cpu_ghz(),
            max_ghz: self.max_ghz,
            per_core_pct,
            context_switches_ps,
            interrupts_ps,
        }
    }

    fn sample_gpus(&self) -> Vec<GpuDevice> {
        let mut gpus = Vec::new();
        let mut has_nvidia = false;

        if self.has_nvidia_smi {
            for g in query_nvidia_gpus() {
                has_nvidia = true;
                gpus.push(g);
            }
        }

        if let Ok(entries) = fs::read_dir("/sys/class/drm") {
            let mut cards: Vec<String> = entries
                .flatten()
                .filter_map(|e| e.file_name().into_string().ok())
                .filter(|name| {
                    name.starts_with("card")
                        && !name.contains('-')
                        && name[4..].chars().all(|c| c.is_ascii_digit())
                })
                .collect();
            cards.sort();

            for card in cards {
                let dev_dir = Path::new("/sys/class/drm").join(&card).join("device");
                let uevent = fs::read_to_string(dev_dir.join("uevent")).unwrap_or_default();
                let driver = uevent
                    .lines()
                    .find_map(|l| l.strip_prefix("DRIVER="))
                    .unwrap_or("drm")
                    .to_owned();

                // Avoid duplicating NVIDIA GPUs already queried via nvidia-smi.
                if has_nvidia && driver.contains("nvidia") {
                    continue;
                }
                // Skip simpledrm / virtual dummy framebuffers if real GPUs exist.
                if driver == "simpledrm" {
                    continue;
                }

                let vendor_id = fs::read_to_string(dev_dir.join("vendor"))
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                let vendor = match vendor_id.as_str() {
                    "0x1002" => "AMD",
                    "0x10de" => "NVIDIA",
                    "0x8086" => "Intel",
                    "0x106b" => "Apple",
                    _ => "GPU",
                }
                .to_owned();

                let util_pct = fs::read_to_string(dev_dir.join("gpu_busy_percent"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .unwrap_or(0.0);

                let vram_used_bytes = fs::read_to_string(dev_dir.join("mem_info_vram_used"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let vram_total_bytes = fs::read_to_string(dev_dir.join("mem_info_vram_total"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let mem_util_pct = if vram_total_bytes > 0 {
                    (vram_used_bytes as f64 / vram_total_bytes as f64 * 100.0) as f32
                } else {
                    0.0
                };

                let (temp_c, power_watts, power_limit_watts, fan_pct) =
                    read_drm_hwmon(&dev_dir.join("hwmon"));

                let core_clock_mhz = read_amd_sclk_mhz(&dev_dir)
                    .or_else(|| read_intel_freq_mhz(&dev_dir));

                let name = if vendor == "AMD" {
                    if vram_total_bytes > 0 && vram_total_bytes <= 1024 * 1024 * 1024 {
                        "AMD Radeon Integrated Graphics".into()
                    } else {
                        "AMD Radeon Graphics".into()
                    }
                } else if vendor == "Intel" {
                    "Intel Graphics".into()
                } else {
                    format!("{vendor} ({driver})")
                };

                gpus.push(GpuDevice {
                    id: format!("drm-{card}"),
                    name,
                    vendor,
                    driver,
                    util_pct,
                    mem_util_pct,
                    vram_used_bytes,
                    vram_total_bytes,
                    temp_c,
                    power_watts,
                    power_limit_watts,
                    fan_pct,
                    core_clock_mhz,
                    mem_clock_mhz: None,
                });
            }
        }

        gpus
    }

    fn sample_disks(&mut self, dt: f64) -> Vec<DiskDevice> {
        let mut stats_map: HashMap<String, DiskPrev> = HashMap::new();
        if let Ok(txt) = fs::read_to_string("/proc/diskstats") {
            for line in txt.lines() {
                let p: Vec<&str> = line.split_whitespace().collect();
                if p.len() < 13 {
                    continue;
                }
                let name = p[2];
                let reads: u64 = p[3].parse().unwrap_or(0);
                let r_sec: u64 = p[5].parse().unwrap_or(0);
                let writes: u64 = p[7].parse().unwrap_or(0);
                let w_sec: u64 = p[9].parse().unwrap_or(0);
                let io_ms: u64 = p[12].parse().unwrap_or(0);
                stats_map.insert(
                    name.to_owned(),
                    DiskPrev {
                        read_bytes: r_sec * 512,
                        write_bytes: w_sec * 512,
                        reads,
                        writes,
                        io_ms,
                    },
                );
            }
        }

        let mut disks = Vec::new();
        let Ok(entries) = fs::read_dir("/sys/block") else {
            return disks;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| {
                n.starts_with("nvme")
                    || n.starts_with("sd")
                    || n.starts_with("vd")
                    || n.starts_with("mmcblk")
            })
            .collect();
        names.sort();

        for name in names {
            let base = Path::new("/sys/block").join(&name);
            let sectors: u64 = fs::read_to_string(base.join("size"))
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0);
            if sectors == 0 {
                continue;
            }
            let capacity_bytes = sectors * 512;
            let model = fs::read_to_string(base.join("device/model"))
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| name.clone());

            let rotational = fs::read_to_string(base.join("queue/rotational"))
                .ok()
                .and_then(|s| s.trim().parse::<u8>().ok())
                .unwrap_or(0);
            let transport = if name.starts_with("nvme") {
                "NVMe SSD"
            } else if name.starts_with("mmcblk") {
                "eMMC / SD"
            } else if name.starts_with("vd") {
                "VirtIO Disk"
            } else if rotational == 0 {
                "SATA SSD"
            } else {
                "HDD"
            }
            .to_owned();

            let temp_c = read_block_temp(&base);
            let cur = stats_map.get(&name).copied().unwrap_or_default();
            let (read_rate, write_rate, reads_ps, writes_ps, active_pct) =
                if let Some(prev) = self.prev_disks.get(&name) {
                    let dr = cur.read_bytes.saturating_sub(prev.read_bytes) as f64 / dt;
                    let dw = cur.write_bytes.saturating_sub(prev.write_bytes) as f64 / dt;
                    let dri = cur.reads.saturating_sub(prev.reads) as f64 / dt;
                    let dwi = cur.writes.saturating_sub(prev.writes) as f64 / dt;
                    let d_ms = cur.io_ms.saturating_sub(prev.io_ms) as f64;
                    let act = ((d_ms / (dt * 1000.0)) * 100.0).clamp(0.0, 100.0) as f32;
                    (dr, dw, dri, dwi, act)
                } else {
                    (0.0, 0.0, 0.0, 0.0, 0.0)
                };
            self.prev_disks.insert(name.clone(), cur);

            disks.push(DiskDevice {
                name,
                model,
                transport,
                capacity_bytes,
                read_rate,
                write_rate,
                reads_ps,
                writes_ps,
                active_pct,
                temp_c,
                read_total: cur.read_bytes,
                write_total: cur.write_bytes,
            });
        }

        disks
    }

    fn sample_nets(&mut self, dt: f64) -> Vec<NetDevice> {
        let mut proc_net: HashMap<String, (u64, u64, u64, u64)> = HashMap::new();
        if let Ok(txt) = fs::read_to_string("/proc/net/dev") {
            for line in txt.lines().skip(2) {
                let Some((iface, rest)) = line.split_once(':') else {
                    continue;
                };
                let p: Vec<u64> = rest
                    .split_whitespace()
                    .filter_map(|v| v.parse().ok())
                    .collect();
                if p.len() >= 10 {
                    proc_net.insert(iface.trim().to_owned(), (p[0], p[1], p[8], p[9]));
                }
            }
        }

        let mut nets = Vec::new();
        let Ok(entries) = fs::read_dir("/sys/class/net") else {
            return nets;
        };
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n != "lo" && !n.starts_with("veth"))
            .collect();
        names.sort();

        for name in names {
            let base = Path::new("/sys/class/net").join(&name);
            let state = fs::read_to_string(base.join("operstate"))
                .unwrap_or_else(|_| "unknown".into())
                .trim()
                .to_owned();
            let speed_mbps = fs::read_to_string(base.join("speed"))
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
                .filter(|&v| v > 0)
                .map(|v| v as u32);
            let mac = fs::read_to_string(base.join("address"))
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty() && s != "00:00:00:00:00:00");
            let ipv4 = self.cached_ipv4.get(&name).cloned();

            let kind = if base.join("wireless").exists() || name.starts_with("wl") {
                "Wi-Fi"
            } else if name.starts_with("tailscale")
                || name.starts_with("wg")
                || name.starts_with("tun")
                || name.starts_with("tap")
            {
                "VPN Tunnel"
            } else if name.starts_with("docker")
                || name.starts_with("br-")
                || name.starts_with("virbr")
            {
                "Bridge"
            } else {
                "Ethernet"
            }
            .to_owned();

            let (rx_total, rx_packets, tx_total, tx_packets) =
                proc_net.get(&name).copied().unwrap_or((0, 0, 0, 0));

            let (rx_rate, tx_rate) = if let Some(prev) = self.prev_nets.get(&name) {
                (
                    rx_total.saturating_sub(prev.rx_bytes) as f64 / dt,
                    tx_total.saturating_sub(prev.tx_bytes) as f64 / dt,
                )
            } else {
                (0.0, 0.0)
            };
            self.prev_nets.insert(
                name.clone(),
                NetPrev {
                    rx_bytes: rx_total,
                    tx_bytes: tx_total,
                },
            );

            // Include active interfaces or those with an IP / traffic.
            if state == "up" || ipv4.is_some() || rx_total > 0 || tx_total > 0 {
                nets.push(NetDevice {
                    name,
                    kind,
                    state,
                    speed_mbps,
                    ipv4,
                    mac,
                    rx_rate,
                    tx_rate,
                    rx_total,
                    tx_total,
                    rx_packets,
                    tx_packets,
                });
            }
        }

        // Put `up` interfaces with traffic or IP first.
        nets.sort_by(|a, b| {
            let a_up = a.state == "up" || a.ipv4.is_some();
            let b_up = b.state == "up" || b.ipv4.is_some();
            b_up.cmp(&a_up)
                .then_with(|| (b.rx_rate + b.tx_rate).total_cmp(&(a.rx_rate + a.tx_rate)))
                .then_with(|| a.name.cmp(&b.name))
        });

        nets
    }

    fn sample_power_rails(
        &mut self,
        now: Instant,
        gpus: &[GpuDevice],
        battery: Option<&BatteryDetails>,
    ) -> (Vec<PowerRail>, bool) {
        let mut rails = Vec::new();
        let mut rapl_restricted = false;

        // 1. Intel / AMD RAPL domains (/sys/class/powercap/intel-rapl:*)
        if let Ok(entries) = fs::read_dir("/sys/class/powercap") {
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("intel-rapl:"))
                })
                .collect();
            dirs.sort();

            for dir in dirs {
                let epath = dir.join("energy_uj");
                if !epath.exists() {
                    continue;
                }
                match fs::read_to_string(&epath) {
                    Ok(txt) => {
                        if let Ok(uj) = txt.trim().parse::<u64>() {
                            let label_raw = fs::read_to_string(dir.join("name"))
                                .unwrap_or_default()
                                .trim()
                                .to_owned();
                            let (friendly, cat) = match label_raw.as_str() {
                                s if s.starts_with("package") => ("CPU Package", PowerCategory::Cpu),
                                "core" => ("CPU Cores", PowerCategory::Cpu),
                                "uncore" => ("CPU Uncore / iGPU", PowerCategory::Gpu),
                                "dram" => ("System Memory (DRAM)", PowerCategory::Memory),
                                "psys" => ("Platform SoC", PowerCategory::System),
                                other if !other.is_empty() => (other, PowerCategory::Cpu),
                                _ => ("CPU Domain", PowerCategory::Cpu),
                            };
                            if let Some((prev_uj, prev_t)) = self.prev_rapl.get(&epath) {
                                let dt = now.duration_since(*prev_t).as_secs_f64();
                                if dt > 0.05 && uj >= *prev_uj {
                                    let watts = ((uj - prev_uj) as f64 / 1_000_000.0 / dt) as f32;
                                    if watts < 600.0 {
                                        rails.push(PowerRail {
                                            name: friendly.to_owned(),
                                            source: "RAPL".into(),
                                            watts,
                                            limit_watts: None,
                                            category: cat,
                                        });
                                    }
                                }
                            }
                            self.prev_rapl.insert(epath, (uj, now));
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                        rapl_restricted = true;
                    }
                    Err(_) => {}
                }
            }
        }

        // 2. GPU power rails (NVIDIA + AMD/Intel hwmon)
        for g in gpus {
            if let Some(w) = g.power_watts {
                rails.push(PowerRail {
                    name: g.name.clone(),
                    source: g.driver.clone(),
                    watts: w,
                    limit_watts: g.power_limit_watts,
                    category: PowerCategory::Gpu,
                });
            }
        }

        // 3. Additional hwmon CPU/Board power sensors (zenpower, zenergy, amd_energy, macsmc, etc.)
        if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
            for entry in entries.flatten() {
                let dir = entry.path();
                let chip = fs::read_to_string(dir.join("name"))
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();
                // Skip amdgpu since it is already attached to its GpuDevice above.
                if chip == "amdgpu" {
                    continue;
                }
                for idx in 1..=6 {
                    let p_avg = dir.join(format!("power{idx}_average"));
                    let p_in = dir.join(format!("power{idx}_input"));
                    let raw = fs::read_to_string(&p_avg)
                        .or_else(|_| fs::read_to_string(&p_in))
                        .ok()
                        .and_then(|s| s.trim().parse::<f64>().ok());
                    let Some(uw) = raw else {
                        continue;
                    };
                    let watts = (uw / 1_000_000.0) as f32;
                    if !(0.05..=800.0).contains(&watts) {
                        continue;
                    }
                    let lbl = fs::read_to_string(dir.join(format!("power{idx}_label")))
                        .ok()
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| format!("{chip} Power {idx}"));
                    let cat = if chip.contains("zen")
                        || chip.contains("k10")
                        || chip.contains("core")
                        || chip.contains("cpu")
                        || lbl.to_lowercase().contains("cpu")
                        || lbl.to_lowercase().contains("core")
                    {
                        PowerCategory::Cpu
                    } else {
                        PowerCategory::System
                    };
                    rails.push(PowerRail {
                        name: lbl,
                        source: chip.clone(),
                        watts,
                        limit_watts: None,
                        category: cat,
                    });
                }
            }
        }

        // 4. Laptop battery total discharge / charge power
        if let Some(bat) = battery
            && let Some(w) = bat.power_watts
            && w > 0.1
        {
            rails.push(PowerRail {
                name: if bat.on_ac {
                    "Battery / System Input".into()
                } else {
                    "System Total (Battery)".into()
                },
                source: bat.name.clone(),
                watts: w,
                limit_watts: None,
                category: PowerCategory::System,
            });
        }

        // Sort largest draw first for visual clarity.
        rails.sort_by(|a, b| b.watts.total_cmp(&a.watts));
        (rails, rapl_restricted)
    }
}

fn compute_total_power(rails: &[PowerRail], battery: Option<&BatteryDetails>) -> f32 {
    if let Some(bat) = battery
        && !bat.on_ac
        && let Some(w) = bat.power_watts
        && w > 0.2
    {
        return w;
    }
    // Avoid double-counting CPU Cores inside CPU Package when both exist.
    let has_pkg = rails.iter().any(|r| r.name == "CPU Package");
    rails
        .iter()
        .filter(|r| !(has_pkg && r.name == "CPU Cores"))
        .filter(|r| !r.name.starts_with("System Total") && !r.name.starts_with("Battery / System"))
        .map(|r| r.watts)
        .sum()
}

// ── Sysfs & Vendor Helpers ───────────────────────────────────────────────────

fn read_static_cpu_info() -> (String, usize, u64) {
    let mut model = String::new();
    let mut pairs = std::collections::HashSet::new();
    let mut cur_phys = 0u32;
    let mut cache_kb = 0u64;

    if let Ok(txt) = fs::read_to_string("/proc/cpuinfo") {
        for line in txt.lines() {
            if let Some((k, v)) = line.split_once(':') {
                let k = k.trim();
                let v = v.trim();
                match k {
                    "model name" | "Model" | "Hardware" if model.is_empty() => {
                        model = v.to_owned();
                    }
                    "physical id" => {
                        cur_phys = v.parse().unwrap_or(0);
                    }
                    "core id" => {
                        if let Ok(cid) = v.parse::<u32>() {
                            pairs.insert((cur_phys, cid));
                        }
                    }
                    "cache size" if cache_kb == 0 => {
                        if let Some(num) = v.split_whitespace().next() {
                            cache_kb = num.parse().unwrap_or(0);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    if model.is_empty()
        && let Ok(dt) = fs::read_to_string("/proc/device-tree/model")
    {
        model = dt.trim_end_matches('\0').trim().to_owned();
    }
    if model.is_empty() {
        model = "Linux Processor".into();
    }

    // Prefer actual L3 cache from sysfs if present.
    if let Ok(sz) = fs::read_to_string("/sys/devices/system/cpu/cpu0/cache/index3/size") {
        let s = sz.trim();
        if let Some(mb) = s.strip_suffix('M').and_then(|n| n.parse::<u64>().ok()) {
            cache_kb = mb * 1024;
        } else if let Some(kb) = s.strip_suffix('K').and_then(|n| n.parse::<u64>().ok()) {
            cache_kb = kb;
        }
    }

    (model, pairs.len(), cache_kb)
}

fn read_avg_cpu_ghz() -> f32 {
    let mut sum_khz = 0.0f64;
    let mut n = 0u32;
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for e in entries.flatten() {
            let name = e.file_name();
            let Some(s) = name.to_str() else { continue };
            if !s.starts_with("cpu") || !s[3..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            if let Ok(txt) = fs::read_to_string(e.path().join("cpufreq/scaling_cur_freq"))
                && let Ok(khz) = txt.trim().parse::<f64>()
            {
                sum_khz += khz;
                n += 1;
            }
        }
    }
    if n > 0 {
        (sum_khz / n as f64 / 1_000_000.0) as f32
    } else {
        0.0
    }
}

fn read_max_cpu_ghz() -> f32 {
    for rel in ["cpuinfo_max_freq", "scaling_max_freq"] {
        if let Ok(txt) = fs::read_to_string(format!("/sys/devices/system/cpu/cpu0/cpufreq/{rel}"))
            && let Ok(khz) = txt.trim().parse::<f64>()
        {
            return (khz / 1_000_000.0) as f32;
        }
    }
    0.0
}

fn query_nvidia_gpus() -> Vec<GpuDevice> {
    let Ok(out) = Command::new("nvidia-smi")
        .args([
            "--query-gpu=index,name,utilization.gpu,utilization.memory,memory.used,memory.total,temperature.gpu,power.draw,power.limit,fan.speed,clocks.gr,clocks.mem,driver_version",
            "--format=csv,noheader,nounits",
        ])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut list = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split(',').map(|s| s.trim()).collect();
        if cols.len() < 13 {
            continue;
        }
        let idx = cols[0];
        let name = cols[1].to_owned();
        let util_pct = cols[2].parse::<f32>().unwrap_or(0.0);
        let mem_util_pct = cols[3].parse::<f32>().unwrap_or(0.0);
        let vram_used_bytes = cols[4].parse::<u64>().unwrap_or(0) * 1024 * 1024;
        let vram_total_bytes = cols[5].parse::<u64>().unwrap_or(0) * 1024 * 1024;
        let temp_c = cols[6].parse::<f32>().ok();
        let power_watts = cols[7].parse::<f32>().ok();
        let power_limit_watts = cols[8].parse::<f32>().ok();
        let fan_pct = cols[9].parse::<f32>().ok().map(|v| v.clamp(0.0, 100.0) as u8);
        let core_clock_mhz = cols[10].parse::<u32>().ok();
        let mem_clock_mhz = cols[11].parse::<u32>().ok();
        let driver = format!("nvidia {}", cols[12]);

        list.push(GpuDevice {
            id: format!("nvidia-{idx}"),
            name,
            vendor: "NVIDIA".into(),
            driver,
            util_pct,
            mem_util_pct,
            vram_used_bytes,
            vram_total_bytes,
            temp_c,
            power_watts,
            power_limit_watts,
            fan_pct,
            core_clock_mhz,
            mem_clock_mhz,
        });
    }
    list
}

fn read_drm_hwmon(hwmon_root: &Path) -> (Option<f32>, Option<f32>, Option<f32>, Option<u8>) {
    let Ok(entries) = fs::read_dir(hwmon_root) else {
        return (None, None, None, None);
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let temp_c = fs::read_to_string(dir.join("temp1_input"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .map(|mc| mc / 1000.0)
            .filter(|t| (5.0..130.0).contains(t));
        let power_w = fs::read_to_string(dir.join("power1_average"))
            .or_else(|_| fs::read_to_string(dir.join("power1_input")))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uw| (uw / 1_000_000.0) as f32)
            .filter(|&w| w >= 0.0 && w < 800.0);
        let limit_w = fs::read_to_string(dir.join("power1_cap"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uw| (uw / 1_000_000.0) as f32);
        let fan_pct = fs::read_to_string(dir.join("pwm1"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())
            .map(|v| ((v / 255.0) * 100.0).round().clamp(0.0, 100.0) as u8);
        return (temp_c, power_w, limit_w, fan_pct);
    }
    (None, None, None, None)
}

fn read_amd_sclk_mhz(dev_dir: &Path) -> Option<u32> {
    let txt = fs::read_to_string(dev_dir.join("pp_dpm_sclk")).ok()?;
    for line in txt.lines() {
        if line.contains('*') {
            for tok in line.split_whitespace() {
                if let Some(mhz) = tok.strip_suffix("Mhz").or_else(|| tok.strip_suffix("MHz"))
                    && let Ok(v) = mhz.parse::<u32>()
                {
                    return Some(v);
                }
            }
        }
    }
    None
}

fn read_intel_freq_mhz(dev_dir: &Path) -> Option<u32> {
    fs::read_to_string(dev_dir.join("gt_cur_freq_mhz"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
}

fn read_block_temp(block_base: &Path) -> Option<f32> {
    // Check /sys/block/<dev>/device/hwmon/hwmon*/temp1_input (NVMe standard).
    let hw = block_base.join("device/hwmon");
    if let Ok(entries) = fs::read_dir(hw) {
        for e in entries.flatten() {
            if let Ok(txt) = fs::read_to_string(e.path().join("temp1_input"))
                && let Ok(mc) = txt.trim().parse::<f32>()
            {
                let c = mc / 1000.0;
                if (5.0..120.0).contains(&c) {
                    return Some(c);
                }
            }
        }
    }
    // Also check /sys/block/<dev>/device/hwmon*/temp1_input directly.
    if let Ok(entries) = fs::read_dir(block_base.join("device")) {
        for e in entries.flatten() {
            if e.file_name().to_str().is_some_and(|n| n.starts_with("hwmon"))
                && let Ok(txt) = fs::read_to_string(e.path().join("temp1_input"))
                && let Ok(mc) = txt.trim().parse::<f32>()
            {
                let c = mc / 1000.0;
                if (5.0..120.0).contains(&c) {
                    return Some(c);
                }
            }
        }
    }
    None
}

fn read_ipv4_map() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(out) = Command::new("ip").args(["-o", "-4", "addr", "show"]).output() else {
        return map;
    };
    if !out.status.success() {
        return map;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let p: Vec<&str> = line.split_whitespace().collect();
        if p.len() >= 4 && p[2] == "inet" {
            let iface = p[1].to_owned();
            let ip = p[3].split('/').next().unwrap_or(p[3]).to_owned();
            map.entry(iface).or_insert(ip);
        }
    }
    map
}

fn read_system_battery() -> Option<BatteryDetails> {
    let entries = fs::read_dir("/sys/class/power_supply").ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        // Exclude Bluetooth/USB HID peripheral batteries (mice, keyboards, controllers).
        if name.starts_with("hid-") || name.starts_with("hidpp") {
            continue;
        }
        let kind = fs::read_to_string(p.join("type")).unwrap_or_default();
        if !kind.trim().eq_ignore_ascii_case("Battery") {
            continue;
        }
        let scope = fs::read_to_string(p.join("scope")).unwrap_or_default();
        if scope.trim().eq_ignore_ascii_case("Device") {
            continue;
        }

        let pct = fs::read_to_string(p.join("capacity"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok())?;
        let status = fs::read_to_string(p.join("status"))
            .unwrap_or_else(|_| "Unknown".into())
            .trim()
            .to_owned();
        let on_ac = !status.eq_ignore_ascii_case("Discharging");

        let power_watts = fs::read_to_string(p.join("power_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uw| (uw.abs() / 1_000_000.0) as f32)
            .or_else(|| {
                let ua = fs::read_to_string(p.join("current_now"))
                    .ok()?
                    .trim()
                    .parse::<f64>()
                    .ok()?;
                let uv = fs::read_to_string(p.join("voltage_now"))
                    .ok()?
                    .trim()
                    .parse::<f64>()
                    .ok()?;
                Some(((ua.abs() * uv.abs()) / 1e12) as f32)
            });

        let energy_now_wh = fs::read_to_string(p.join("energy_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uwh| (uwh / 1_000_000.0) as f32);
        let energy_full_wh = fs::read_to_string(p.join("energy_full"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uwh| (uwh / 1_000_000.0) as f32);
        let energy_design_wh = fs::read_to_string(p.join("energy_full_design"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uwh| (uwh / 1_000_000.0) as f32);
        let health_pct = match (energy_full_wh, energy_design_wh) {
            (Some(f), Some(d)) if d > 0.1 => Some(((f / d) * 100.0).clamp(0.0, 100.0)),
            _ => None,
        };
        let cycles = fs::read_to_string(p.join("cycle_count"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&c| c > 0);
        let voltage_v = fs::read_to_string(p.join("voltage_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uv| (uv / 1_000_000.0) as f32);

        return Some(BatteryDetails {
            name,
            pct,
            status,
            on_ac,
            power_watts,
            energy_now_wh,
            energy_full_wh,
            health_pct,
            cycles,
            voltage_v,
        });
    }
    None
}

fn sample_thermals(gpus: &[GpuDevice]) -> Vec<ThermalSensor> {
    let mut sensors = Vec::new();

    // Include NVIDIA GPU temperatures first (not exposed via hwmon).
    for g in gpus {
        if g.vendor == "NVIDIA"
            && let Some(t) = g.temp_c
        {
            sensors.push(ThermalSensor {
                id: format!("gpu-{}", g.id),
                name: format!("{} Core", g.name),
                chip: g.driver.clone(),
                category: ThermalCategory::Gpu,
                temp_c: t,
                high_c: Some(83.0),
                crit_c: Some(93.0),
            });
        }
    }

    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();

        for dir in dirs {
            let chip = fs::read_to_string(dir.join("name"))
                .unwrap_or_default()
                .trim()
                .to_owned();
            if chip.is_empty() || chip.starts_with("hid_") {
                continue;
            }
            let chip_low = chip.to_lowercase();

            for idx in 1..=12 {
                let inp = dir.join(format!("temp{idx}_input"));
                let Ok(txt) = fs::read_to_string(&inp) else {
                    continue;
                };
                let Ok(mc) = txt.trim().parse::<f32>() else {
                    continue;
                };
                let temp_c = mc / 1000.0;
                if !(5.0..130.0).contains(&temp_c) {
                    continue;
                }

                let raw_label = fs::read_to_string(dir.join(format!("temp{idx}_label")))
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty());

                let high_c = fs::read_to_string(dir.join(format!("temp{idx}_max")))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .map(|v| v / 1000.0)
                    .filter(|v| (30.0..130.0).contains(v));
                let crit_c = fs::read_to_string(dir.join(format!("temp{idx}_crit")))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .map(|v| v / 1000.0)
                    .filter(|v| (40.0..140.0).contains(v));

                let (category, name) = classify_thermal(&chip_low, raw_label.as_deref(), idx);
                let hw_id = dir
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("hw");

                sensors.push(ThermalSensor {
                    id: format!("{hw_id}-t{idx}"),
                    name,
                    chip: chip.clone(),
                    category,
                    temp_c,
                    high_c,
                    crit_c,
                });
            }
        }
    }

    // Order cleanly: CPU → GPU → Storage → System, highest temp first within category.
    sensors.sort_by(|a, b| {
        let ord = |c: ThermalCategory| match c {
            ThermalCategory::Cpu => 0,
            ThermalCategory::Gpu => 1,
            ThermalCategory::Storage => 2,
            ThermalCategory::System => 3,
        };
        ord(a.category)
            .cmp(&ord(b.category))
            .then_with(|| b.temp_c.total_cmp(&a.temp_c))
    });

    // Cap motherboard generic unnamed sensors if there are tons, keeping the top 16 total.
    sensors.truncate(16);
    sensors
}

fn classify_thermal(chip_low: &str, raw_label: Option<&str>, idx: usize) -> (ThermalCategory, String) {
    if chip_low.contains("k10temp") || chip_low.contains("coretemp") || chip_low.contains("zenpower")
    {
        let label = match raw_label {
            Some("Tctl") => "CPU Package (Tctl)".into(),
            Some("Tdie") => "CPU Die (Tdie)".into(),
            Some(l) if l.starts_with("Tccd") => format!("CPU Chiplet ({l})"),
            Some(l) => format!("CPU {l}"),
            None => format!("CPU Sensor {idx}"),
        };
        return (ThermalCategory::Cpu, label);
    }
    if chip_low.contains("amdgpu") || chip_low.contains("nouveau") || chip_low.contains("i915") {
        let label = match raw_label {
            Some("edge") => "AMD GPU Edge".into(),
            Some("junction") => "AMD GPU Junction".into(),
            Some("mem") => "AMD GPU Memory".into(),
            Some(l) => format!("GPU ({l})"),
            None => "Integrated GPU".into(),
        };
        return (ThermalCategory::Gpu, label);
    }
    if chip_low.contains("nvme") || chip_low.contains("drivetemp") {
        let label = match raw_label {
            Some("Composite") => "NVMe SSD Composite".into(),
            Some(l) => format!("NVMe SSD {l}"),
            None => format!("Storage Sensor {idx}"),
        };
        return (ThermalCategory::Storage, label);
    }
    if chip_low.starts_with("r8169") || chip_low.contains("iwlwifi") || chip_low.contains("mt79") {
        return (ThermalCategory::System, "Network Adapter".into());
    }
    if chip_low == "acpitz" {
        return (ThermalCategory::System, format!("ACPI Thermal Zone {idx}"));
    }
    if chip_low.contains("gigabyte") || chip_low.contains("asus") || chip_low.contains("nct") || chip_low.contains("it87") {
        let label = raw_label
            .map(|l| format!("Board {l}"))
            .unwrap_or_else(|| format!("Motherboard Sensor {idx}"));
        return (ThermalCategory::System, label);
    }
    if chip_low.contains("xhci") || chip_low.contains("prom") {
        return (ThermalCategory::System, "Chipset / USB Controller".into());
    }
    let label = raw_label
        .map(|l| l.to_owned())
        .unwrap_or_else(|| format!("{chip_low} Temp {idx}"));
    (ThermalCategory::System, label)
}

fn sample_fans(gpus: &[GpuDevice]) -> Vec<FanChannel> {
    let mut fans = Vec::new();

    if let Ok(entries) = fs::read_dir("/sys/class/hwmon") {
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();

        for dir in dirs {
            let chip = fs::read_to_string(dir.join("name"))
                .unwrap_or_default()
                .trim()
                .to_owned();
            let hw_id = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("hw")
                .to_owned();

            for idx in 1..=8 {
                let fan_in = dir.join(format!("fan{idx}_input"));
                let pwm = dir.join(format!("pwm{idx}"));
                let has_fan = fan_in.exists();
                let has_pwm = pwm.exists();
                if !has_fan && !has_pwm {
                    continue;
                }

                let rpm = fs::read_to_string(&fan_in)
                    .ok()
                    .and_then(|s| s.trim().parse::<u32>().ok());
                let pwm_pct = fs::read_to_string(&pwm)
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .map(|v| ((v / 255.0) * 100.0).round().clamp(0.0, 100.0) as u8);

                let enable_path = dir.join(format!("pwm{idx}_enable"));
                let has_enable = enable_path.exists();
                let enable_val = fs::read_to_string(&enable_path)
                    .ok()
                    .and_then(|s| s.trim().parse::<u8>().ok());

                let mode = if !has_pwm {
                    FanMode::ReadOnly
                } else if enable_val == Some(1) {
                    FanMode::Manual
                } else {
                    FanMode::Auto
                };

                let writable = has_pwm
                    && fs::OpenOptions::new().write(true).open(&pwm).is_ok()
                    && (!has_enable
                        || fs::OpenOptions::new().write(true).open(&enable_path).is_ok());

                let label = fs::read_to_string(dir.join(format!("fan{idx}_label")))
                    .ok()
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        if chip.contains("amdgpu") {
                            "GPU Fan".into()
                        } else if idx == 1 {
                            "System / CPU Fan 1".into()
                        } else {
                            format!("Chassis Fan {idx}")
                        }
                    });

                fans.push(FanChannel {
                    id: format!("{hw_id}-fan{idx}"),
                    name: label,
                    chip: chip.clone(),
                    rpm,
                    pwm_pct,
                    mode,
                    pwm_path: if has_pwm { Some(pwm) } else { None },
                    enable_path: if has_enable { Some(enable_path) } else { None },
                    writable,
                });
            }
        }
    }

    // Add NVIDIA GPU fan telemetry (reported as duty % by nvidia-smi).
    for g in gpus {
        if g.vendor == "NVIDIA"
            && let Some(pct) = g.fan_pct
        {
            fans.push(FanChannel {
                id: format!("{}-fan", g.id),
                name: format!("{} Fan", g.name),
                chip: g.driver.clone(),
                rpm: None,
                pwm_pct: Some(pct),
                mode: FanMode::ReadOnly,
                pwm_path: None,
                enable_path: None,
                writable: false,
            });
        }
    }

    fans
}

/// Applies PWM fan control to a Linux hwmon channel.
/// Uses direct sysfs write when writable; falls back to `pkexec` on explicit user action.
pub fn apply_fan_control(
    enable_path: Option<&Path>,
    pwm_path: Option<&Path>,
    manual: bool,
    duty_pct: u8,
) -> Result<String, String> {
    let pwm_path = pwm_path.ok_or_else(|| "This fan does not expose PWM control.".to_owned())?;
    let clamped = duty_pct.clamp(15, 100);
    let pwm_val = ((clamped as f32 / 100.0) * 255.0).round() as u8;
    let mode_val = if manual { "1" } else { "2" };

    // Try direct write first.
    let direct_ok = (|| -> std::io::Result<()> {
        if let Some(ep) = enable_path {
            fs::write(ep, mode_val)?;
        }
        if manual {
            fs::write(pwm_path, pwm_val.to_string())?;
        }
        Ok(())
    })();

    if direct_ok.is_ok() {
        return Ok(if manual {
            format!("Fan set to Manual {clamped}%")
        } else {
            "Fan restored to Automatic control".into()
        });
    }

    // Build a safe root write via pkexec (only invoked on explicit user button press).
    let script = if manual {
        if let Some(ep) = enable_path {
            format!(
                "printf '%s' '{mode_val}' > '{}' && printf '%s' '{pwm_val}' > '{}'",
                ep.display(),
                pwm_path.display()
            )
        } else {
            format!("printf '%s' '{pwm_val}' > '{}'", pwm_path.display())
        }
    } else if let Some(ep) = enable_path {
        format!("printf '%s' '2' > '{}'", ep.display())
    } else {
        return Err("Cannot restore Auto mode without pwm_enable sysfs node.".into());
    };

    let status = Command::new("pkexec")
        .args(["sh", "-c", &script])
        .status()
        .map_err(|e| format!("Failed to launch pkexec: {e}"))?;

    if status.success() {
        Ok(if manual {
            format!("Fan set to Manual {clamped}%")
        } else {
            "Fan restored to Automatic control".into()
        })
    } else {
        Err("Fan control requires administrator permission (cancelled or denied).".into())
    }
}

// ── Deterministic Mock Hardware Dataset (--mock) ─────────────────────────────

pub fn mock_hardware_snapshot() -> (HardwareSnapshot, HardwareHistory) {
    let per_core_pct = vec![
        62.0, 48.0, 22.0, 14.0, 74.0, 56.0, 19.0, 11.0,
        38.0, 29.0, 15.0, 9.0,  51.0, 42.0, 16.0, 12.0,
        28.0, 24.0, 10.0, 8.0,  34.0, 21.0, 13.0, 7.0,
    ];

    let cpu = CpuHardware {
        model: "AMD Ryzen 9 9900X 12-Core Processor".into(),
        physical_cores: 12,
        logical_cores: 24,
        l3_cache_kb: 65536,
        cur_ghz: 4.82,
        max_ghz: 5.65,
        per_core_pct: per_core_pct.clone(),
        context_switches_ps: 148_420.0,
        interrupts_ps: 36_210.0,
    };

    let gpus = vec![
        GpuDevice {
            id: "nvidia-0".into(),
            name: "NVIDIA GeForce RTX 5070".into(),
            vendor: "NVIDIA".into(),
            driver: "nvidia 620.85.02".into(),
            util_pct: 38.0,
            mem_util_pct: 29.0,
            vram_used_bytes: 3_680_000_000,
            vram_total_bytes: 12_820_000_000,
            temp_c: Some(54.0),
            power_watts: Some(68.4),
            power_limit_watts: Some(250.0),
            fan_pct: Some(36),
            core_clock_mhz: Some(2415),
            mem_clock_mhz: Some(7001),
        },
        GpuDevice {
            id: "drm-card0".into(),
            name: "AMD Radeon Integrated Graphics".into(),
            vendor: "AMD".into(),
            driver: "amdgpu".into(),
            util_pct: 6.0,
            mem_util_pct: 22.0,
            vram_used_bytes: 118_000_000,
            vram_total_bytes: 536_870_912,
            temp_c: Some(44.0),
            power_watts: Some(4.2),
            power_limit_watts: None,
            fan_pct: None,
            core_clock_mhz: Some(600),
            mem_clock_mhz: None,
        },
    ];

    let disks = vec![DiskDevice {
        name: "nvme0n1".into(),
        model: "Samsung SSD 990 PRO 4TB".into(),
        transport: "NVMe SSD".into(),
        capacity_bytes: 4_000_787_030_016,
        read_rate: 24.9 * 1024.0 * 1024.0,
        write_rate: 13.5 * 1024.0 * 1024.0,
        reads_ps: 642.0,
        writes_ps: 318.0,
        active_pct: 14.2,
        temp_c: Some(41.0),
        read_total: 42_800_000_000,
        write_total: 18_900_000_000,
    }];

    let nets = vec![
        NetDevice {
            name: "enp7s0".into(),
            kind: "Ethernet".into(),
            state: "up".into(),
            speed_mbps: Some(2500),
            ipv4: Some("192.168.1.42".into()),
            mac: Some("a8:a1:59:e4:12:0c".into()),
            rx_rate: 6.1 * 1024.0 * 1024.0,
            tx_rate: 1.2 * 1024.0 * 1024.0,
            rx_total: 14_200_000_000,
            tx_total: 3_840_000_000,
            rx_packets: 11_482_120,
            tx_packets: 5_912_440,
        },
        NetDevice {
            name: "wlp8s0".into(),
            kind: "Wi-Fi".into(),
            state: "up".into(),
            speed_mbps: Some(1200),
            ipv4: Some("192.168.1.88".into()),
            mac: Some("7c:21:4a:90:f1:33".into()),
            rx_rate: 420.0 * 1024.0,
            tx_rate: 85.0 * 1024.0,
            rx_total: 1_240_000_000,
            tx_total: 310_000_000,
            rx_packets: 984_200,
            tx_packets: 412_110,
        },
    ];

    let power_rails = vec![
        PowerRail {
            name: "NVIDIA GeForce RTX 5070".into(),
            source: "nvidia".into(),
            watts: 68.4,
            limit_watts: Some(250.0),
            category: PowerCategory::Gpu,
        },
        PowerRail {
            name: "CPU Package".into(),
            source: "RAPL".into(),
            watts: 46.8,
            limit_watts: Some(120.0),
            category: PowerCategory::Cpu,
        },
        PowerRail {
            name: "System Memory (DRAM)".into(),
            source: "RAPL".into(),
            watts: 8.4,
            limit_watts: None,
            category: PowerCategory::Memory,
        },
        PowerRail {
            name: "AMD Radeon Integrated Graphics".into(),
            source: "amdgpu".into(),
            watts: 4.2,
            limit_watts: None,
            category: PowerCategory::Gpu,
        },
    ];

    let thermals = vec![
        ThermalSensor {
            id: "k10-t1".into(),
            name: "CPU Package (Tctl)".into(),
            chip: "k10temp".into(),
            category: ThermalCategory::Cpu,
            temp_c: 62.5,
            high_c: Some(85.0),
            crit_c: Some(95.0),
        },
        ThermalSensor {
            id: "k10-t3".into(),
            name: "CPU Chiplet (Tccd1)".into(),
            chip: "k10temp".into(),
            category: ThermalCategory::Cpu,
            temp_c: 58.2,
            high_c: Some(85.0),
            crit_c: Some(95.0),
        },
        ThermalSensor {
            id: "k10-t4".into(),
            name: "CPU Chiplet (Tccd2)".into(),
            chip: "k10temp".into(),
            category: ThermalCategory::Cpu,
            temp_c: 54.0,
            high_c: Some(85.0),
            crit_c: Some(95.0),
        },
        ThermalSensor {
            id: "nv-t0".into(),
            name: "NVIDIA GeForce RTX 5070 Core".into(),
            chip: "nvidia".into(),
            category: ThermalCategory::Gpu,
            temp_c: 54.0,
            high_c: Some(83.0),
            crit_c: Some(93.0),
        },
        ThermalSensor {
            id: "amd-t1".into(),
            name: "AMD GPU Edge".into(),
            chip: "amdgpu".into(),
            category: ThermalCategory::Gpu,
            temp_c: 44.0,
            high_c: Some(90.0),
            crit_c: Some(100.0),
        },
        ThermalSensor {
            id: "nvme-t1".into(),
            name: "NVMe SSD Composite".into(),
            chip: "nvme".into(),
            category: ThermalCategory::Storage,
            temp_c: 41.0,
            high_c: Some(70.0),
            crit_c: Some(84.0),
        },
        ThermalSensor {
            id: "mb-t1".into(),
            name: "Motherboard VRM".into(),
            chip: "gigabyte_wmi".into(),
            category: ThermalCategory::System,
            temp_c: 39.5,
            high_c: Some(80.0),
            crit_c: Some(105.0),
        },
        ThermalSensor {
            id: "nic-t1".into(),
            name: "Network Adapter".into(),
            chip: "r8169".into(),
            category: ThermalCategory::System,
            temp_c: 36.0,
            high_c: Some(85.0),
            crit_c: None,
        },
    ];

    let fans = vec![
        FanChannel {
            id: "hw5-fan1".into(),
            name: "CPU Cooler Fan".into(),
            chip: "nct6798".into(),
            rpm: Some(1420),
            pwm_pct: Some(52),
            mode: FanMode::Auto,
            pwm_path: Some(PathBuf::from("/sys/class/hwmon/hwmon5/pwm1")),
            enable_path: Some(PathBuf::from("/sys/class/hwmon/hwmon5/pwm1_enable")),
            writable: true,
        },
        FanChannel {
            id: "hw5-fan2".into(),
            name: "Chassis Intake Fan".into(),
            chip: "nct6798".into(),
            rpm: Some(980),
            pwm_pct: Some(40),
            mode: FanMode::Auto,
            pwm_path: Some(PathBuf::from("/sys/class/hwmon/hwmon5/pwm2")),
            enable_path: Some(PathBuf::from("/sys/class/hwmon/hwmon5/pwm2_enable")),
            writable: true,
        },
        FanChannel {
            id: "nvidia-0-fan".into(),
            name: "NVIDIA GeForce RTX 5070 Fan".into(),
            chip: "nvidia 620.85.02".into(),
            rpm: None,
            pwm_pct: Some(36),
            mode: FanMode::ReadOnly,
            pwm_path: None,
            enable_path: None,
            writable: false,
        },
    ];

    let total_power_watts = 127.8;

    let mut history = HardwareHistory::new();
    history.per_core = (0..per_core_pct.len())
        .map(|c| {
            let base = per_core_pct[c];
            (0..HISTORY_LEN)
                .map(|i| {
                    let t = i as f32 / HISTORY_LEN as f32;
                    (base + ((t * 11.0 + c as f32 * 0.7).sin() * 14.0)).clamp(2.0, 98.0)
                })
                .collect()
        })
        .collect();

    history.gpu_util.insert(
        "nvidia-0".into(),
        (0..HISTORY_LEN)
            .map(|i| {
                let t = i as f32 / HISTORY_LEN as f32;
                (32.0 + (t * 9.0).sin() * 14.0 + if (36..49).contains(&i) { 22.0 } else { 0.0 })
                    .clamp(4.0, 96.0)
            })
            .collect(),
    );
    history.gpu_util.insert(
        "drm-card0".into(),
        (0..HISTORY_LEN)
            .map(|i| 5.0 + ((i as f32 * 0.25).sin().abs() * 6.0))
            .collect(),
    );

    history.disk_read.insert(
        "nvme0n1".into(),
        (0..HISTORY_LEN)
            .map(|i| {
                let t = i as f32 / HISTORY_LEN as f32;
                let wave = 0.5 + 0.5 * (t * 14.0).sin() + 0.25 * (t * 27.0 + 0.8).cos();
                let burst = if (34..48).contains(&i) {
                    let b = ((i - 34) as f32 / 14.0 * std::f32::consts::PI).sin();
                    20.0 * b
                } else {
                    0.0
                };
                (10.0 + wave * 20.0 + burst).max(2.0)
            })
            .collect(),
    );
    history.disk_write.insert(
        "nvme0n1".into(),
        (0..HISTORY_LEN)
            .map(|i| {
                let t = i as f32 / HISTORY_LEN as f32;
                let wave = 0.5 + 0.5 * (t * 11.0 + 1.2).cos() + 0.2 * (t * 23.0).sin();
                (5.0 + wave * 10.0).max(1.5)
            })
            .collect(),
    );

    history.net_rx.insert(
        "enp7s0".into(),
        (0..HISTORY_LEN)
            .map(|i| {
                let t = i as f32 / HISTORY_LEN as f32;
                3.0 + (0.5 + 0.5 * (t * 13.0).sin()) * 5.6
            })
            .collect(),
    );
    history.net_tx.insert(
        "enp7s0".into(),
        (0..HISTORY_LEN)
            .map(|i| {
                let t = i as f32 / HISTORY_LEN as f32;
                0.7 + (0.5 + 0.5 * (t * 17.0 + 0.5).cos()) * 2.0
            })
            .collect(),
    );
    history.net_rx.insert(
        "wlp8s0".into(),
        (0..HISTORY_LEN)
            .map(|i| 0.3 + ((i as f32 * 0.3).sin().abs() * 0.6))
            .collect(),
    );
    history.net_tx.insert(
        "wlp8s0".into(),
        (0..HISTORY_LEN)
            .map(|i| 0.08 + ((i as f32 * 0.2).cos().abs() * 0.15))
            .collect(),
    );

    history.total_power = (0..HISTORY_LEN)
        .map(|i| {
            let t = i as f32 / HISTORY_LEN as f32;
            (112.0 + (t * 8.0).sin() * 16.0 + if (36..49).contains(&i) { 28.0 } else { 0.0 })
                .clamp(45.0, 260.0)
        })
        .collect();
    history.cpu_temp = (0..HISTORY_LEN)
        .map(|i| {
            let t = i as f32 / HISTORY_LEN as f32;
            58.0 + (t * 6.0).sin() * 4.5 + if (36..49).contains(&i) { 7.0 } else { 0.0 }
        })
        .collect();
    history.gpu_temp = (0..HISTORY_LEN)
        .map(|i| {
            let t = i as f32 / HISTORY_LEN as f32;
            50.0 + (t * 5.0).cos() * 3.5 + if (36..49).contains(&i) { 6.0 } else { 0.0 }
        })
        .collect();

    (
        HardwareSnapshot {
            cpu,
            gpus,
            disks,
            nets,
            power_rails,
            total_power_watts,
            rapl_restricted: false,
            battery: None,
            thermals,
            fans,
        },
        history,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_hardware_collector_reads_real_devices() {
        let mut c = HardwareCollector::new();
        let _s1 = c.sample();
        std::thread::sleep(std::time::Duration::from_millis(60));
        let s2 = c.sample();
        assert!(!s2.cpu.model.is_empty());
        assert!(s2.cpu.logical_cores >= 1);
        assert_eq!(s2.cpu.per_core_pct.len(), s2.cpu.logical_cores);
        assert!(!s2.total_power_watts.is_nan());
    }
}
