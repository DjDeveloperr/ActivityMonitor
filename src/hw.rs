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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CoreKind {
    Performance,
    Efficiency,
    Standard,
}

#[derive(Clone, Debug, Default)]
pub struct CpuHardware {
    pub model: String,
    pub physical_cores: usize,
    pub logical_cores: usize,
    pub perf_cores: usize,
    pub eff_cores: usize,
    pub core_kinds: Vec<CoreKind>,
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
    pub unified_memory: bool,
    pub util_pct: f32,
    pub tiler_pct: Option<f32>,
    pub renderer_pct: Option<f32>,
    pub mem_util_pct: f32,
    pub vram_used_bytes: u64,
    pub vram_total_bytes: u64,
    pub temp_c: Option<f32>,
    pub power_watts: Option<f32>,
    pub power_limit_watts: Option<f32>,
    pub fan_pct: Option<u8>,
    pub core_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
    pub pstate: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct DiskDevice {
    pub name: String,
    pub display_name: String,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PowerCategory {
    Cpu,
    Gpu,
    Memory,
    Display,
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
    pub ac_input_watts: Option<f32>,
    pub ac_limit_watts: Option<f32>,
    pub time_to_empty_mins: Option<u32>,
    pub time_to_full_mins: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThermalCategory {
    Cpu,
    Gpu,
    Storage,
    Power,
    System,
}

/// Memory compression (`zswap` / WKdm) and dynamic swap (`aurora-pagerd`) telemetry.
#[derive(Clone, Debug, Default)]
pub struct MemoryCompressionInfo {
    pub pagerd_active: bool,
    pub pressure_level: String,
    pub zswap_enabled: bool,
    pub compressor: String,
    pub max_pool_percent: u32,
    pub compressed_pool_bytes: u64,
    pub uncompressed_bytes: u64,
    pub written_back_bytes: u64,
    pub psi_some_avg10: Option<f32>,
    pub psi_full_avg10: Option<f32>,
    pub dynamic_swap_count: u32,
    pub dynamic_swap_total_bytes: u64,
    pub dynamic_swap_used_bytes: u64,
    pub dynamic_swap_cap_bytes: u64,
    pub dynamic_swap_encrypted: bool,
    pub total_grows: u64,
    pub total_shrinks: u64,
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
    pub thermal_pressure: Option<u32>,
    pub fans: Vec<FanChannel>,
    pub mem_compression: MemoryCompressionInfo,
    pub display_brightness_pct: Option<f32>,
    pub usb_c_power_watts: f32,
    pub audio_active: bool,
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
    pub power_rails: HashMap<String, VecDeque<f32>>,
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
            power_rails: HashMap::new(),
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
        self.power_rails.clear();
        for (name, watts) in normalized_additive_power(hw) {
            self.power_rails
                .insert(name, VecDeque::from(vec![watts; HISTORY_LEN]));
        }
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
        let cur_rails: HashMap<String, f32> = normalized_additive_power(hw).into_iter().collect();
        for (name, &watts) in &cur_rails {
            let buf = self
                .power_rails
                .entry(name.clone())
                .or_insert_with(|| VecDeque::from(vec![0.0; HISTORY_LEN]));
            push_cap(buf, watts);
        }
        for (name, buf) in &mut self.power_rails {
            if !cur_rails.contains_key(name) {
                push_cap(buf, 0.0);
            }
        }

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
    prev_gpu_busy: HashMap<String, u64>,
    prev_fdinfo_ns: HashMap<String, u64>,
    has_nvidia_smi: bool,
    cpu_model: String,
    physical_cores: usize,
    perf_cores: usize,
    eff_cores: usize,
    core_kinds: Vec<CoreKind>,
    l3_cache_kb: u64,
    max_ghz: f32,
    cached_ipv4: HashMap<String, String>,
    ipv4_tick: u32,
}

impl HardwareCollector {
    pub fn new() -> Self {
        let (cpu_model, physical_cores, perf_cores, eff_cores, core_kinds, l3_cache_kb) =
            read_static_cpu_info();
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
            prev_gpu_busy: HashMap::new(),
            prev_fdinfo_ns: HashMap::new(),
            has_nvidia_smi,
            cpu_model,
            physical_cores,
            perf_cores,
            eff_cores,
            core_kinds,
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
        let gpus = self.sample_gpus(dt);
        let disks = self.sample_disks(dt);
        let nets = self.sample_nets(dt);
        let mut battery = read_system_battery();
        let display_brightness_pct = read_display_brightness_pct();
        let usb_c_power_watts = read_usb_c_port_power_watts();
        let audio_active = read_audio_playback_active();
        let (power_rails, rapl_restricted) =
            self.sample_power_rails(now, &gpus, battery.as_ref(), usb_c_power_watts);
        let total_power_watts = compute_total_power(&power_rails, battery.as_ref());
        if let Some(bat) = battery.as_mut() {
            if bat.ac_input_watts.is_none()
                && let Some(ac) = power_rails.iter().find(|r| r.name == "AC Input Power")
            {
                bat.ac_input_watts = Some(ac.watts);
            }
            if !bat.on_ac
                && bat.time_to_empty_mins.is_none()
                && let Some(now_wh) = bat.energy_now_wh
            {
                let draw = bat
                    .power_watts
                    .filter(|&w| w > 0.3)
                    .unwrap_or(total_power_watts);
                if draw > 0.3 {
                    let mins = ((now_wh / draw) * 60.0).round().clamp(1.0, 6000.0) as u32;
                    bat.time_to_empty_mins = Some(mins);
                }
            }
        }
        let (thermals, thermal_pressure) = sample_thermals(&gpus);
        let fans = sample_fans(&gpus);
        let mem_compression = sample_memory_compression();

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
            thermal_pressure,
            fans,
            mem_compression,
            display_brightness_pct,
            usb_c_power_watts,
            audio_active,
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
            perf_cores: self.perf_cores,
            eff_cores: self.eff_cores,
            core_kinds: self.core_kinds.clone(),
            l3_cache_kb: self.l3_cache_kb,
            cur_ghz: read_avg_cpu_ghz(),
            max_ghz: self.max_ghz,
            per_core_pct,
            context_switches_ps,
            interrupts_ps,
        }
    }

    fn sample_gpus(&mut self, dt: f64) -> Vec<GpuDevice> {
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
                // Skip simpledrm and display-only KMS controllers (e.g. Apple DCP `apple-drm`
                // display-subsystem on Aurora Silicon, which has no 3D/compute render node).
                if driver == "simpledrm"
                    || driver == "apple-drm"
                    || uevent.contains("OF_NAME=display-subsystem")
                    || uevent.contains("display-subsystem")
                {
                    continue;
                }

                let vendor_id = fs::read_to_string(dev_dir.join("vendor"))
                    .unwrap_or_default()
                    .trim()
                    .to_lowercase();

                let is_apple_agx = driver == "drm_aurora"
                    || driver == "asahi"
                    || driver.contains("agx")
                    || uevent.contains("apple,agx");

                let has_render_node = fs::read_dir(dev_dir.join("drm"))
                    .ok()
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|e| {
                        e.file_name()
                            .to_str()
                            .is_some_and(|n| n.starts_with("renderD"))
                    });

                // Skip non-PCI display-only KMS devices that expose neither a render node nor
                // GPU telemetry attributes.
                if vendor_id.is_empty()
                    && !is_apple_agx
                    && !has_render_node
                    && !dev_dir.join("gpu_busy_percent").exists()
                    && !dev_dir.join("agx_stats").exists()
                {
                    continue;
                }

                let vendor = if is_apple_agx {
                    "Apple"
                } else {
                    match vendor_id.as_str() {
                        "0x1002" => "AMD",
                        "0x10de" => "NVIDIA",
                        "0x8086" => "Intel",
                        "0x106b" => "Apple",
                        _ => "GPU",
                    }
                }
                .to_owned();

                let mut util_pct = fs::read_to_string(dev_dir.join("gpu_busy_percent"))
                    .ok()
                    .and_then(|s| s.trim().parse::<f32>().ok())
                    .unwrap_or(0.0);
                let mut tiler_pct = None;
                let mut renderer_pct = None;
                let mut pstate = None;

                let mut vram_used_bytes = fs::read_to_string(dev_dir.join("mem_info_vram_used"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let mut vram_total_bytes = fs::read_to_string(dev_dir.join("mem_info_vram_total"))
                    .ok()
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(0);
                let (mut temp_c, mut power_watts, power_limit_watts, fan_pct) =
                    read_drm_hwmon(&dev_dir.join("hwmon"));
                let mut core_clock_mhz = read_amd_sclk_mhz(&dev_dir)
                    .or_else(|| read_intel_freq_mhz(&dev_dir));

                if is_apple_agx {
                    if let Some(agx) = read_agx_stats(&dev_dir) {
                        let busy_delta_pct = if let Some(busy_ns) = agx.busy_ns {
                            let pct = self
                                .prev_gpu_busy
                                .get(&card)
                                .map(|&prev| {
                                    let dns = busy_ns.saturating_sub(prev) as f64;
                                    ((dns / (dt * 1_000_000_000.0)) * 100.0).clamp(0.0, 100.0)
                                        as f32
                                })
                                .unwrap_or(0.0);
                            self.prev_gpu_busy.insert(card.clone(), busy_ns);
                            pct
                        } else {
                            0.0
                        };
                        let fw_util = agx
                            .util_device_pct
                            .unwrap_or(0.0)
                            .max(agx.util_renderer_pct.unwrap_or(0.0));
                        util_pct = fw_util.max(busy_delta_pct).clamp(0.0, 100.0);
                        tiler_pct = agx.util_tiler_pct;
                        renderer_pct = agx.util_renderer_pct;
                        pstate = agx.pstate;
                        if let Some(hz) = agx.achieved_freq_hz
                            && hz > 0
                        {
                            core_clock_mhz = Some((hz / 1_000_000) as u32);
                        }
                        if let Some(mw) = agx.power_mw {
                            power_watts = Some(mw / 1000.0);
                        }
                        if let Some(tc) = agx.temp_c {
                            temp_c = Some(tc);
                        }
                    } else if let Some(fd_pct) =
                        sample_drm_fdinfo_util(&mut self.prev_fdinfo_ns, "aurora-agx", dt)
                    {
                        util_pct = fd_pct;
                    }

                    if let Some((used, limit)) = read_agx_gpu_memory(&dev_dir) {
                        vram_used_bytes = used;
                        vram_total_bytes = limit;
                    }
                    if temp_c.is_none() {
                        temp_c = read_macsmc_gpu_temp();
                    }
                }

                let mem_util_pct = if vram_total_bytes > 0 {
                    (vram_used_bytes as f64 / vram_total_bytes as f64 * 100.0) as f32
                } else {
                    0.0
                };

                let name = if is_apple_agx {
                    detect_apple_gpu_name(&uevent, &self.cpu_model)
                } else if vendor == "AMD" {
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
                    unified_memory: is_apple_agx,
                    util_pct,
                    tiler_pct,
                    renderer_pct,
                    mem_util_pct,
                    vram_used_bytes,
                    vram_total_bytes,
                    temp_c,
                    power_watts,
                    power_limit_watts,
                    fan_pct,
                    core_clock_mhz,
                    mem_clock_mhz: None,
                    pstate,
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

        let mounted_sources = read_mounted_block_sources();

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
            // Filter out tiny unpartitioned, unmounted internal secondary NVMe namespaces
            // (e.g., Apple ANS2 firmware/NVRAM/sysconfig namespaces nvme0n2..nvme0n4).
            if is_auxiliary_nvme_namespace(&name, &base, capacity_bytes, &mounted_sources) {
                continue;
            }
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

            let display_name = short_disk_label(&model, &name);
            disks.push(DiskDevice {
                name,
                display_name,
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

        // Disambiguate if two physical drives share the same friendly label.
        let mut counts: HashMap<String, usize> = HashMap::new();
        for d in &disks {
            *counts.entry(d.display_name.clone()).or_insert(0) += 1;
        }
        for d in &mut disks {
            if counts.get(&d.display_name).copied().unwrap_or(0) > 1 {
                d.display_name = format!("{} ({})", d.display_name, d.name);
            }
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
        usb_c_power_watts: f32,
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
                // Skip amdgpu (attached to GpuDevice) and battery/ac duplicates when BatteryDetails exists.
                if chip == "amdgpu"
                    || ((chip == "macsmc_battery" || chip == "macsmc_ac") && battery.is_some())
                {
                    continue;
                }
                let indices = hwmon_channel_indices(&dir, "power");
                let is_macsmc = chip.contains("macsmc");
                let mut smc = AppleSmcPowerReadings::default();

                for idx in indices {
                    let lbl_raw = fs::read_to_string(dir.join(format!("power{idx}_label")))
                        .ok()
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty());
                    let p_avg = dir.join(format!("power{idx}_average"));
                    let p_in = dir.join(format!("power{idx}_input"));
                    let raw = fs::read_to_string(&p_avg)
                        .or_else(|_| fs::read_to_string(&p_in))
                        .ok()
                        .and_then(|s| s.trim().parse::<f64>().ok());
                    let Some(uw) = raw else {
                        continue;
                    };
                    let watts = (uw.abs() / 1_000_000.0) as f32;

                    // On Apple SMC hwmon, collect verified subsystem rails + synchronized PPBUS
                    // total (`SMC PPBR`) so instantaneous SoC/Display spikes never outrun the
                    // multi-second smoothed `Total System Power` (`PSTR`) register.
                    if is_macsmc {
                        match lbl_raw.as_deref() {
                            Some("Total System Power") if watts <= 800.0 => {
                                smc.pstr_watts = Some(watts);
                            }
                            Some("SMC PPBR") if watts <= 800.0 => {
                                smc.ppbr_watts = Some(watts);
                            }
                            Some("SMC PBat") if watts <= 800.0 => {
                                smc.pbat_watts = Some(watts);
                            }
                            Some("AC Input Power") if watts <= 800.0 => {
                                smc.ac_input_watts = Some(watts);
                            }
                            Some("SMC PPMC") if watts <= 250.0 => {
                                smc.ppmc_watts = Some(watts);
                            }
                            Some("SMC PBwo") if watts <= 100.0 => {
                                smc.pbwo_watts = Some(watts);
                            }
                            Some("SMC PDCP") if watts <= 100.0 => {
                                smc.pdcp_watts = Some(watts);
                            }
                            Some("SMC PDTP") if watts <= 100.0 => {
                                smc.pdtp_watts = Some(watts);
                            }
                            _ => {}
                        }
                        continue;
                    }

                    if !(0.05..=800.0).contains(&watts) {
                        continue;
                    }
                    let lbl = lbl_raw.unwrap_or_else(|| format!("{chip} Power {idx}"));
                    let lbl_low = lbl.to_lowercase();
                    let cat = if chip.contains("zen")
                        || chip.contains("k10")
                        || chip.contains("core")
                        || chip.contains("cpu")
                        || lbl_low.contains("cpu")
                        || lbl_low.contains("core")
                    {
                        PowerCategory::Cpu
                    } else if lbl_low.contains("gpu") {
                        PowerCategory::Gpu
                    } else if lbl_low.contains("dram") || lbl_low.contains("mem") {
                        PowerCategory::Memory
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

                if is_macsmc {
                    let on_ac = battery.is_some_and(|b| b.on_ac);
                    let charging = battery.is_some_and(|b| {
                        b.on_ac && b.status.eq_ignore_ascii_case("Charging")
                    });
                    rails.extend(build_apple_smc_rails(
                        &chip,
                        &smc,
                        usb_c_power_watts,
                        on_ac,
                        charging,
                    ));
                }
            }
        }

        // 4. Laptop battery discharge / charge power
        let has_total_sys_rail = rails.iter().any(|r| r.name == "Total System Power");
        if let Some(bat) = battery
            && let Some(w) = bat.power_watts
            && w > 0.1
            && !(has_total_sys_rail && !bat.on_ac)
        {
            rails.push(PowerRail {
                name: if bat.on_ac {
                    "Battery Charge / AC".into()
                } else {
                    "Battery Discharge".into()
                },
                source: bat.name.clone(),
                watts: w,
                limit_watts: None,
                category: PowerCategory::System,
            });
        }

        // Keep stable semantic stacking order (CPU/SoC -> GPU -> Memory -> Display -> System)
        // so stacked power bands never jump vertically when subsystem loads cross each other.
        rails.sort_by(|a, b| {
            a.category
                .cmp(&b.category)
                .then_with(|| a.name.cmp(&b.name))
        });
        (rails, rapl_restricted)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct AppleSmcPowerReadings {
    /// `Total System Power` (`PSTR`): multi-second smoothed whole-system power.
    pstr_watts: Option<f32>,
    /// `SMC PPBR`: main `PPBUS` system rail, time-synchronized with `PPMC` & `PDTP`.
    ppbr_watts: Option<f32>,
    /// `SMC PBat`: fast battery discharge/charge rail.
    pbat_watts: Option<f32>,
    /// `AC Input Power`.
    ac_input_watts: Option<f32>,
    /// `SMC PPMC`: Apple SoC master PMIC input (CPU + GPU + Unified DRAM + media).
    ppmc_watts: Option<f32>,
    /// `SMC PBwo`: Display LED backlight rail.
    pbwo_watts: Option<f32>,
    /// `SMC PDCP`: Display panel / TCON rail.
    pdcp_watts: Option<f32>,
    /// `SMC PDTP`: Combined display rail fallback (`PBwo + PDCP`).
    pdtp_watts: Option<f32>,
}

/// Converts raw `macsmc_hwmon` power readings into a stable, time-synchronized set of rails.
///
/// On Apple Silicon (e.g. MacBook Neo A18 Pro), `Total System Power` (`PSTR`) is a heavily
/// smoothed multi-second average whereas `SMC PPMC` and `SMC PBwo`/`PDCP` are fast (~1s)
/// rails. Subtracting fast sub-rails from lagging `PSTR` caused `System & I/O` to dip negative
/// during CPU spikes and randomly vanish. Using the synchronized `SMC PPBR` bus rail (when
/// discharging or not actively charging) and keeping every present SMC subsystem rail in the
/// output list guarantees zero flicker or disappearing series.
fn build_apple_smc_rails(
    chip: &str,
    smc: &AppleSmcPowerReadings,
    usb_c_power_watts: f32,
    on_ac: bool,
    charging: bool,
) -> Vec<PowerRail> {
    let mut out = Vec::new();
    let mut sub_sum = 0.0f32;
    let mut has_sub = false;

    if let Some(w) = smc.ppmc_watts {
        let w = w.max(0.0);
        sub_sum += w;
        has_sub = true;
        out.push(PowerRail {
            name: "Apple SoC".into(),
            source: chip.to_owned(),
            watts: w,
            limit_watts: None,
            category: PowerCategory::Cpu,
        });
    }

    let has_split_display = smc.pbwo_watts.is_some() || smc.pdcp_watts.is_some();
    if has_split_display {
        if let Some(w) = smc.pbwo_watts {
            let w = w.max(0.0);
            sub_sum += w;
            has_sub = true;
            out.push(PowerRail {
                name: "Display Backlight".into(),
                source: chip.to_owned(),
                watts: w,
                limit_watts: None,
                category: PowerCategory::Display,
            });
        }
        if let Some(w) = smc.pdcp_watts {
            let w = w.max(0.0);
            sub_sum += w;
            has_sub = true;
            out.push(PowerRail {
                name: "Display Panel".into(),
                source: chip.to_owned(),
                watts: w,
                limit_watts: None,
                category: PowerCategory::Display,
            });
        }
    } else if let Some(w) = smc.pdtp_watts {
        let w = w.max(0.0);
        sub_sum += w;
        has_sub = true;
        out.push(PowerRail {
            name: "Display".into(),
            source: chip.to_owned(),
            watts: w,
            limit_watts: None,
            category: PowerCategory::Display,
        });
    }

    let usb_w = if usb_c_power_watts.is_finite() && usb_c_power_watts >= 0.05 {
        usb_c_power_watts.min(140.0)
    } else {
        0.0
    };
    if usb_w >= 0.05 {
        out.push(PowerRail {
            name: "USB-C Ports".into(),
            source: "tps6598x".into(),
            watts: usb_w,
            limit_watts: None,
            category: PowerCategory::System,
        });
    }

    // Pick the best time-synchronized whole-system power rail:
    // - On battery or AC-full (not actively charging): `SMC PPBR` (PPBUS) tracks `PPMC` & `PDTP`
    //   without `PSTR`'s multi-second lag.
    // - While actively charging on AC: `PSTR` excludes battery charging power, clamped up to at
    //   least `sub_sum + usb_w` if `PSTR` lags a sudden burst.
    let raw_total = if !on_ac {
        smc.ppbr_watts
            .filter(|&w| w >= 0.2)
            .or_else(|| smc.pbat_watts.filter(|&w| w >= 0.2))
            .or_else(|| smc.pstr_watts.filter(|&w| w >= 0.05))
    } else if !charging {
        smc.ppbr_watts
            .filter(|&w| w >= 0.2)
            .or_else(|| smc.pstr_watts.filter(|&w| w >= 0.05))
    } else {
        smc.pstr_watts
            .filter(|&w| w >= 0.05)
            .or_else(|| smc.ppbr_watts.filter(|&w| w >= 0.2))
    };

    if let Some(raw_sys) = raw_total {
        let accounted = sub_sum + usb_w;
        let total_sys = raw_sys.max(accounted);
        out.push(PowerRail {
            name: "Total System Power".into(),
            source: chip.to_owned(),
            watts: total_sys,
            limit_watts: None,
            category: PowerCategory::System,
        });
        if has_sub {
            let io_w = (total_sys - accounted).max(0.0);
            out.push(PowerRail {
                name: "System & I/O".into(),
                source: chip.to_owned(),
                watts: io_w,
                limit_watts: None,
                category: PowerCategory::System,
            });
        }
    }

    if let Some(w) = smc.ac_input_watts
        && w >= 0.05
    {
        out.push(PowerRail {
            name: "AC Input Power".into(),
            source: chip.to_owned(),
            watts: w,
            limit_watts: None,
            category: PowerCategory::System,
        });
    }

    out
}

fn read_display_brightness_pct() -> Option<f32> {
    let entries = fs::read_dir("/sys/class/backlight").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let cur = fs::read_to_string(dir.join("brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok());
        let max = fs::read_to_string(dir.join("max_brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<f32>().ok());
        if let (Some(c), Some(m)) = (cur, max)
            && m > 0.0
        {
            return Some(((c / m) * 100.0).clamp(0.0, 100.0));
        }
    }
    None
}

/// Reads active USB-C port power (e.g. bus-powered SSDs, hubs, or accessories) from
/// Type-C PD controllers such as `tps6598x-source-psy-*` when sourcing power.
fn read_usb_c_port_power_watts() -> f32 {
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return 0.0;
    };
    let mut sum_w = 0.0f32;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.contains("tps6598x") && !name_str.contains("ucsi-source-psy") {
            continue;
        }
        let dir = entry.path();
        let online = fs::read_to_string(dir.join("online"))
            .ok()
            .and_then(|s| s.trim().parse::<i32>().ok())
            .unwrap_or(0);
        // Only count bus-powered USB-C devices when not acting as the main AC charger input.
        if online == 1 {
            continue;
        }
        let uv = fs::read_to_string(dir.join("voltage_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
            .abs();
        let ua = fs::read_to_string(dir.join("current_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .unwrap_or(0.0)
            .abs();
        let w = (uv * ua / 1_000_000_000_000.0) as f32;
        if w.is_finite() && (0.01..=100.0).contains(&w) {
            sum_w += w;
        }
    }
    sum_w
}

fn read_audio_playback_active() -> bool {
    let Ok(cards) = fs::read_dir("/proc/asound") else {
        return false;
    };
    for card in cards.flatten() {
        let cname = card.file_name();
        if !cname.to_string_lossy().starts_with("card") {
            continue;
        }
        let Ok(pcms) = fs::read_dir(card.path()) else {
            continue;
        };
        for pcm in pcms.flatten() {
            if !pcm.file_name().to_string_lossy().starts_with("pcm") {
                continue;
            }
            let Ok(subs) = fs::read_dir(pcm.path()) else {
                continue;
            };
            for sub in subs.flatten() {
                if !sub.file_name().to_string_lossy().starts_with("sub") {
                    continue;
                }
                if let Ok(st) = fs::read_to_string(sub.path().join("status"))
                    && st.contains("state: RUNNING")
                {
                    return true;
                }
            }
        }
    }
    false
}

/// Additive component power rails in stable bottom-to-top stacking order (excluding whole-system
/// aggregates like `Total System Power`, `AC Input Power`, and `Battery *`).
pub fn additive_power_rails(rails: &[PowerRail]) -> Vec<&PowerRail> {
    let has_pkg = rails.iter().any(|r| r.name == "CPU Package");
    let mut out: Vec<&PowerRail> = rails
        .iter()
        .filter(|r| !(has_pkg && r.name == "CPU Cores"))
        .filter(|r| {
            r.name != "Total System Power"
                && r.name != "AC Input Power"
                && !r.name.starts_with("System Total")
                && !r.name.starts_with("Battery ")
        })
        .collect();
    out.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// Returns additive component power readings normalized into `hw.total_power_watts` whenever an
/// authoritative whole-system rail (`Total System Power`) is present and instantaneous sub-rails
/// momentarily overshoot the smoothed system total.
pub fn normalized_additive_power(hw: &HardwareSnapshot) -> Vec<(String, f32)> {
    let additive = additive_power_rails(&hw.power_rails);
    if additive.is_empty() {
        return Vec::new();
    }
    let sum: f32 = additive.iter().map(|r| r.watts).sum();
    let has_sys_total = hw.power_rails.iter().any(|r| r.name == "Total System Power");
    let scale = if has_sys_total && hw.total_power_watts > 0.1 && sum > hw.total_power_watts {
        hw.total_power_watts / sum
    } else {
        1.0
    };
    additive
        .into_iter()
        .map(|r| (r.name.clone(), (r.watts * scale).max(0.0)))
        .collect()
}

fn compute_total_power(rails: &[PowerRail], battery: Option<&BatteryDetails>) -> f32 {
    // Prefer whole-system SMC power rail when available (accurate on AC and battery).
    if let Some(sys_total) = rails.iter().find(|r| r.name == "Total System Power")
        && sys_total.watts >= 0.2
    {
        return sys_total.watts;
    }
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
        .filter(|r| {
            !r.name.starts_with("System Total")
                && !r.name.starts_with("Battery ")
                && r.name != "AC Input Power"
        })
        .map(|r| r.watts)
        .sum()
}

// ── Sysfs & Vendor Helpers ───────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
struct SysfsCpuEntry {
    pkg: i32,
    cluster: i32,
    core_id: i32,
    capacity: Option<u32>,
    max_freq_khz: Option<u64>,
}

fn classify_core_topology(entries: &[SysfsCpuEntry]) -> (usize, usize, usize, Vec<CoreKind>) {
    if entries.is_empty() {
        return (0, 0, 0, Vec::new());
    }

    let mut unique_all = std::collections::HashSet::new();
    for (idx, e) in entries.iter().enumerate() {
        let key = if e.core_id >= 0 {
            (e.pkg, e.cluster, e.core_id)
        } else {
            (e.pkg, e.cluster, idx as i32)
        };
        unique_all.insert(key);
    }

    // Detect heterogeneous Performance / Efficiency tiers via EAS cpu_capacity first,
    // then fall back to distinct cpuinfo_max_freq tiers (>= 15% spread).
    let mut kinds = vec![CoreKind::Standard; entries.len()];
    let caps: Vec<u32> = entries.iter().filter_map(|e| e.capacity).collect();
    if caps.len() == entries.len() {
        let min_c = caps.iter().copied().min().unwrap_or(0);
        let max_c = caps.iter().copied().max().unwrap_or(0);
        if max_c > min_c && (max_c - min_c) * 100 >= max_c * 15 {
            let mid = (min_c + max_c) / 2;
            for (i, e) in entries.iter().enumerate() {
                kinds[i] = if e.capacity.unwrap_or(0) >= mid {
                    CoreKind::Performance
                } else {
                    CoreKind::Efficiency
                };
            }
        }
    } else {
        let freqs: Vec<u64> = entries
            .iter()
            .filter_map(|e| e.max_freq_khz.filter(|&f| f > 0))
            .collect();
        if freqs.len() == entries.len() {
            let min_f = freqs.iter().copied().min().unwrap_or(0);
            let max_f = freqs.iter().copied().max().unwrap_or(0);
            if max_f > min_f && (max_f - min_f) * 100 >= max_f * 15 {
                let mid = (min_f + max_f) / 2;
                for (i, e) in entries.iter().enumerate() {
                    kinds[i] = if e.max_freq_khz.unwrap_or(0) >= mid {
                        CoreKind::Performance
                    } else {
                        CoreKind::Efficiency
                    };
                }
            }
        }
    }

    let mut perf_keys = std::collections::HashSet::new();
    let mut eff_keys = std::collections::HashSet::new();
    for (idx, (e, &k)) in entries.iter().zip(kinds.iter()).enumerate() {
        let key = if e.core_id >= 0 {
            (e.pkg, e.cluster, e.core_id)
        } else {
            (e.pkg, e.cluster, idx as i32)
        };
        match k {
            CoreKind::Performance => {
                perf_keys.insert(key);
            }
            CoreKind::Efficiency => {
                eff_keys.insert(key);
            }
            CoreKind::Standard => {}
        }
    }

    let (perf_cores, eff_cores) = if !perf_keys.is_empty() && !eff_keys.is_empty() {
        (perf_keys.len(), eff_keys.len())
    } else {
        kinds.fill(CoreKind::Standard);
        (0, 0)
    };

    (unique_all.len(), perf_cores, eff_cores, kinds)
}

fn read_sysfs_cpu_topology() -> (usize, usize, usize, Vec<CoreKind>) {
    let Ok(dir) = fs::read_dir("/sys/devices/system/cpu") else {
        return (0, 0, 0, Vec::new());
    };
    let mut numbered: Vec<(usize, PathBuf)> = dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let s = name.to_str()?;
            let rest = s.strip_prefix("cpu")?;
            if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            let idx = rest.parse::<usize>().ok()?;
            Some((idx, e.path()))
        })
        .collect();
    numbered.sort_by_key(|(idx, _)| *idx);

    let mut entries = Vec::with_capacity(numbered.len());
    for (_, path) in numbered {
        // Skip explicitly offline CPUs so core indices stay aligned with `/proc/stat`.
        if let Ok(on) = fs::read_to_string(path.join("online"))
            && on.trim() == "0"
        {
            continue;
        }
        let topo = path.join("topology");
        let pkg = fs::read_to_string(topo.join("physical_package_id"))
            .ok()
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(0);
        let cluster = fs::read_to_string(topo.join("cluster_id"))
            .ok()
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(-1);
        let core_id = fs::read_to_string(topo.join("core_id"))
            .ok()
            .and_then(|v| v.trim().parse::<i32>().ok())
            .unwrap_or(-1);
        let capacity = fs::read_to_string(path.join("cpu_capacity"))
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok());
        let max_freq_khz = fs::read_to_string(path.join("cpufreq/cpuinfo_max_freq"))
            .or_else(|_| fs::read_to_string(path.join("cpufreq/scaling_max_freq")))
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok());
        entries.push(SysfsCpuEntry {
            pkg,
            cluster,
            core_id,
            capacity,
            max_freq_khz,
        });
    }

    classify_core_topology(&entries)
}

pub fn short_disk_label(model: &str, name: &str) -> String {
    let clean = model.split_whitespace().collect::<Vec<_>>().join(" ");
    if clean.is_empty() || clean == name {
        return name.to_owned();
    }
    let low = clean.to_lowercase();
    if low.starts_with("apple ssd") || low.starts_with("apple fabric") {
        return "Apple SSD".into();
    }

    let mut s = clean.replace("WD_BLACK", "WD Black");
    // Collapse redundant brand + "SSD" prefix when a specific model follows (e.g. "Samsung SSD 990 PRO").
    for brand in ["Samsung", "SAMSUNG", "Crucial", "Kingston", "SanDisk", "Intel", "SK hynix"] {
        let prefix = format!("{brand} SSD ");
        if let Some(rest) = s.strip_prefix(&prefix)
            && !rest.is_empty()
        {
            let pretty_brand = if brand == "SAMSUNG" { "Samsung" } else { brand };
            s = format!("{pretty_brand} {rest}");
            break;
        }
    }

    // Drop trailing bare capacity token like "4TB", "2000GB", "512GB" when preceded by a model name.
    let parts: Vec<&str> = s.split_whitespace().collect();
    if parts.len() >= 3
        && let Some(&last) = parts.last()
        && is_capacity_token(last)
    {
        s = parts[..parts.len() - 1].join(" ");
    }

    s
}

fn is_capacity_token(tok: &str) -> bool {
    let up = tok.to_ascii_uppercase();
    let Some(num) = up.strip_suffix("TB").or_else(|| up.strip_suffix("GB")) else {
        return false;
    };
    !num.is_empty() && num.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn read_static_cpu_info() -> (String, usize, usize, usize, Vec<CoreKind>, u64) {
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

    // Always inspect sysfs topology: fixes per-cluster core_id overlap on Apple Silicon/ARM64
    // and detects Performance / Efficiency core tiers on both Apple Silicon and hybrid x86.
    let (sysfs_phys, perf_cores, eff_cores, core_kinds) = read_sysfs_cpu_topology();
    let physical_cores = if sysfs_phys > 0 {
        sysfs_phys
    } else {
        pairs.len()
    };

    (model, physical_cores, perf_cores, eff_cores, core_kinds, cache_kb)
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
    let mut max_khz = 0.0f64;
    if let Ok(entries) = fs::read_dir("/sys/devices/system/cpu") {
        for e in entries.flatten() {
            let name = e.file_name();
            let Some(s) = name.to_str() else { continue };
            if !s.starts_with("cpu") || !s[3..].chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            for rel in ["cpufreq/cpuinfo_max_freq", "cpufreq/scaling_max_freq"] {
                if let Ok(txt) = fs::read_to_string(e.path().join(rel))
                    && let Ok(khz) = txt.trim().parse::<f64>()
                {
                    if khz > max_khz {
                        max_khz = khz;
                    }
                    break;
                }
            }
        }
    }
    (max_khz / 1_000_000.0) as f32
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
            unified_memory: false,
            util_pct,
            tiler_pct: None,
            renderer_pct: None,
            mem_util_pct,
            vram_used_bytes,
            vram_total_bytes,
            temp_c,
            power_watts,
            power_limit_watts,
            fan_pct,
            core_clock_mhz,
            mem_clock_mhz,
            pstate: None,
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
        let time_to_empty_mins = fs::read_to_string(p.join("time_to_empty_now"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&s| s > 0 && s < 360_000)
            .map(|s| (s / 60).max(1));
        let time_to_full_mins = fs::read_to_string(p.join("time_to_full_now"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|&s| s > 0 && s < 360_000)
            .map(|s| (s / 60).max(1));

        let (ac_input_watts, ac_limit_watts) = read_ac_adapter_power();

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
            ac_input_watts,
            ac_limit_watts,
            time_to_empty_mins,
            time_to_full_mins,
        });
    }
    None
}

fn read_ac_adapter_power() -> (Option<f32>, Option<f32>) {
    let Ok(entries) = fs::read_dir("/sys/class/power_supply") else {
        return (None, None);
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let kind = fs::read_to_string(p.join("type")).unwrap_or_default();
        if !matches!(
            kind.trim(),
            "Mains" | "USB" | "USB_PD" | "USB_C" | "USB_DCP" | "USB_CDP"
        ) {
            continue;
        }
        let online = fs::read_to_string(p.join("online"))
            .unwrap_or_default()
            .trim()
            == "1";
        if !online {
            continue;
        }
        let input_w = fs::read_to_string(p.join("power_now"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uw| (uw.abs() / 1_000_000.0) as f32)
            .filter(|&w| w > 0.05 && w < 400.0);
        let limit_w = fs::read_to_string(p.join("input_power_limit"))
            .ok()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .map(|uw| (uw.abs() / 1_000_000.0) as f32)
            .filter(|&w| w >= 1.0 && w < 400.0);
        if input_w.is_some() || limit_w.is_some() {
            return (input_w, limit_w);
        }
    }
    (None, None)
}

fn sample_thermals(gpus: &[GpuDevice]) -> (Vec<ThermalSensor>, Option<u32>) {
    let mut sensors = Vec::new();
    let mut thermal_pressure: Option<u32> = None;
    let mut has_smc_battery_temp = false;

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

        for dir in &dirs {
            let chip = fs::read_to_string(dir.join("name"))
                .unwrap_or_default()
                .trim()
                .to_owned();
            if chip.is_empty() || chip.starts_with("hid_") {
                continue;
            }
            let chip_low = chip.to_lowercase();
            let hw_id = dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("hw");

            if chip_low.contains("macsmc_hwmon")
                && let Ok(lvl) = fs::read_to_string(dir.join("thermal_pressure_level"))
                && let Ok(v) = lvl.trim().parse::<u32>()
            {
                thermal_pressure = Some(v);
            }

            let indices = hwmon_channel_indices(dir, "temp");
            let mut smc_gpu_temps: Vec<f32> = Vec::new();

            for idx in indices {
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

                if chip_low.contains("macsmc_hwmon") {
                    if let Some(lbl) = raw_label.as_deref() {
                        // Skip 70+ low-level raw SMC 4-char debug registers.
                        if lbl.starts_with("SMC ") {
                            continue;
                        }
                        // Aggregate live GPU diode readings into a single clean GPU Die sensor.
                        if lbl.starts_with("GPU Tg") {
                            smc_gpu_temps.push(temp_c);
                            continue;
                        }
                        if lbl == "Battery Hotspot" {
                            has_smc_battery_temp = true;
                        }
                    } else {
                        continue;
                    }
                } else if chip_low.contains("apple_pmp") {
                    // Keep only the aggregate PMP die hotspot; skip raw internal Ta/Te/Tp keys.
                    if let Some(lbl) = raw_label.as_deref()
                        && !lbl.to_lowercase().contains("hotspot")
                    {
                        continue;
                    }
                }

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

            if !smc_gpu_temps.is_empty() {
                let peak = smc_gpu_temps.iter().copied().fold(0.0f32, f32::max);
                sensors.push(ThermalSensor {
                    id: format!("{hw_id}-gpu-peak"),
                    name: "Apple GPU Die".into(),
                    chip: chip.clone(),
                    category: ThermalCategory::Gpu,
                    temp_c: peak,
                    high_c: Some(85.0),
                    crit_c: Some(100.0),
                });
            }
        }
    }

    // Deduplicate redundant macsmc_battery sensor if macsmc_hwmon already provides Battery Hotspot.
    if has_smc_battery_temp {
        sensors.retain(|s| !s.chip.eq_ignore_ascii_case("macsmc_battery"));
    }

    // Order cleanly: CPU → GPU → Storage → Power → System.
    sensors.sort_by(|a, b| {
        let ord = |c: ThermalCategory| match c {
            ThermalCategory::Cpu => 0,
            ThermalCategory::Gpu => 1,
            ThermalCategory::Storage => 2,
            ThermalCategory::Power => 3,
            ThermalCategory::System => 4,
        };
        ord(a.category)
            .cmp(&ord(b.category))
            .then_with(|| {
                // Keep numbered clusters/chassis in natural order; otherwise hottest first.
                let a_hotspot = a.name.contains("Hotspot") || a.name.contains("Package");
                let b_hotspot = b.name.contains("Hotspot") || b.name.contains("Package");
                b_hotspot
                    .cmp(&a_hotspot)
                    .then_with(|| b.temp_c.total_cmp(&a.temp_c))
            })
    });

    sensors.truncate(24);
    (sensors, thermal_pressure)
}

fn classify_thermal(chip_low: &str, raw_label: Option<&str>, idx: usize) -> (ThermalCategory, String) {
    if chip_low.contains("macsmc_hwmon") {
        let lbl = raw_label.unwrap_or("");
        if let Some(rest) = lbl.strip_prefix("P-cluster Temperature ") {
            return (ThermalCategory::Cpu, format!("CPU P-Cluster {rest}"));
        }
        if let Some(rest) = lbl.strip_prefix("E-cluster Temperature ") {
            return (ThermalCategory::Cpu, format!("CPU E-Cluster {rest}"));
        }
        if lbl.contains("cluster") || lbl.contains("CPU") {
            return (ThermalCategory::Cpu, lbl.to_owned());
        }
        if lbl.starts_with("GPU") {
            return (ThermalCategory::Gpu, lbl.to_owned());
        }
        if lbl.contains("Storage") || lbl.contains("NAND") {
            return (ThermalCategory::Storage, "NAND Flash Storage".into());
        }
        if lbl == "Battery Hotspot" {
            return (ThermalCategory::Power, "Battery".into());
        }
        if lbl == "Charger" {
            return (ThermalCategory::Power, "Charger IC".into());
        }
        if lbl.contains("USB-C") || lbl.contains("Power") || lbl.contains("PMU") {
            return (ThermalCategory::Power, lbl.to_owned());
        }
        return (
            ThermalCategory::System,
            if lbl.is_empty() {
                format!("SMC Sensor {idx}")
            } else {
                lbl.to_owned()
            },
        );
    }
    if chip_low.contains("apple_pmp") {
        return (ThermalCategory::Cpu, "SoC Die Hotspot".into());
    }
    if chip_low.contains("macsmc_battery") {
        return (ThermalCategory::Power, "Battery".into());
    }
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
    if chip_low.contains("gigabyte")
        || chip_low.contains("asus")
        || chip_low.contains("nct")
        || chip_low.contains("it87")
    {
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

// ── Aurora Silicon AGX, NVMe Filtering, Hwmon & Memory Compression Helpers ───

struct AgxStats {
    util_device_pct: Option<f32>,
    util_renderer_pct: Option<f32>,
    util_tiler_pct: Option<f32>,
    busy_ns: Option<u64>,
    achieved_freq_hz: Option<u64>,
    pstate: Option<u32>,
    power_mw: Option<f32>,
    temp_c: Option<f32>,
}

fn read_agx_stats(dev_dir: &Path) -> Option<AgxStats> {
    let txt = fs::read_to_string(dev_dir.join("agx_stats")).ok()?;
    Some(parse_agx_stats_str(&txt))
}

fn parse_agx_stats_str(txt: &str) -> AgxStats {
    let mut stats = AgxStats {
        util_device_pct: None,
        util_renderer_pct: None,
        util_tiler_pct: None,
        busy_ns: None,
        achieved_freq_hz: None,
        pstate: None,
        power_mw: None,
        temp_c: None,
    };
    for line in txt.lines() {
        let mut it = line.split_whitespace();
        let Some(k) = it.next() else { continue };
        let Some(v) = it.next() else { continue };
        match k {
            "util_device_percent" => stats.util_device_pct = v.parse::<f32>().ok(),
            "util_renderer_percent" => stats.util_renderer_pct = v.parse::<f32>().ok(),
            "util_tiler_percent" => stats.util_tiler_pct = v.parse::<f32>().ok(),
            "busy_ns" => stats.busy_ns = v.parse::<u64>().ok(),
            "achieved_frequency_hz" => stats.achieved_freq_hz = v.parse::<u64>().ok(),
            "pstate" => stats.pstate = v.parse::<u32>().ok(),
            "power_mw" => stats.power_mw = v.parse::<f32>().ok().filter(|&w| w >= 0.0),
            "temperature_raw" => {
                stats.temp_c = v.parse::<f32>().ok().filter(|t| (5.0..130.0).contains(t));
            }
            _ => {}
        }
    }
    stats
}

fn read_agx_gpu_memory(dev_dir: &Path) -> Option<(u64, u64)> {
    let txt = fs::read_to_string(dev_dir.join("gpu_memory")).ok()?;
    parse_agx_gpu_memory_str(&txt)
}

fn parse_agx_gpu_memory_str(txt: &str) -> Option<(u64, u64)> {
    let mut limit = 0u64;
    let mut user_committed = 0u64;
    let mut kernel_resident = 0u64;
    for line in txt.lines() {
        let mut it = line.split_whitespace();
        let Some(k) = it.next() else { continue };
        let Some(v) = it.next().and_then(|s| s.parse::<u64>().ok()) else {
            continue;
        };
        match k {
            "limit" => limit = v,
            "user_committed" => user_committed = v,
            "kernel_resident" => kernel_resident = v,
            _ => {}
        }
    }
    if limit > 0 {
        Some((user_committed.saturating_add(kernel_resident), limit))
    } else {
        None
    }
}

fn sample_drm_fdinfo_util(
    prev_ns: &mut HashMap<String, u64>,
    driver_match: &str,
    dt: f64,
) -> Option<f32> {
    let mut seen_clients = std::collections::HashSet::new();
    let mut total_render_ns = 0u64;
    let mut found = false;

    let Ok(procs) = fs::read_dir("/proc") else {
        return None;
    };
    for p in procs.flatten() {
        let fname = p.file_name();
        let Some(pid_s) = fname.to_str() else { continue };
        if !pid_s.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        let Ok(fds) = fs::read_dir(p.path().join("fdinfo")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(txt) = fs::read_to_string(fd.path()) else {
                continue;
            };
            if !txt.contains("drm-driver:") || !txt.contains(driver_match) {
                continue;
            }
            let mut client_id = String::new();
            let mut render_ns = 0u64;
            for line in txt.lines() {
                if let Some(v) = line.strip_prefix("drm-client-id:") {
                    client_id = v.trim().to_owned();
                } else if let Some(v) = line.strip_prefix("drm-engine-render:") {
                    render_ns = v
                        .trim()
                        .split_whitespace()
                        .next()
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                }
            }
            if !client_id.is_empty() && !seen_clients.insert(client_id) {
                continue;
            }
            total_render_ns = total_render_ns.saturating_add(render_ns);
            found = true;
        }
    }

    if !found {
        return None;
    }
    let key = driver_match.to_owned();
    let pct = prev_ns
        .get(&key)
        .map(|&prev| {
            let d = total_render_ns.saturating_sub(prev) as f64;
            ((d / (dt * 1_000_000_000.0)) * 100.0).clamp(0.0, 100.0) as f32
        })
        .unwrap_or(0.0);
    prev_ns.insert(key, total_render_ns);
    Some(pct)
}

fn read_macsmc_gpu_temp() -> Option<f32> {
    let entries = fs::read_dir("/sys/class/hwmon").ok()?;
    for entry in entries.flatten() {
        let dir = entry.path();
        let chip = fs::read_to_string(dir.join("name"))
            .unwrap_or_default()
            .trim()
            .to_lowercase();
        if !chip.contains("macsmc_hwmon") {
            continue;
        }
        let mut peak: Option<f32> = None;
        for idx in hwmon_channel_indices(&dir, "temp") {
            let Ok(lbl) = fs::read_to_string(dir.join(format!("temp{idx}_label"))) else {
                continue;
            };
            if !lbl.trim().starts_with("GPU Tg") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(dir.join(format!("temp{idx}_input")))
                && let Ok(mc) = raw.trim().parse::<f32>()
            {
                let c = mc / 1000.0;
                if (5.0..130.0).contains(&c) {
                    peak = Some(peak.map_or(c, |p| p.max(c)));
                }
            }
        }
        if peak.is_some() {
            return peak;
        }
    }
    None
}

fn detect_apple_gpu_name(uevent: &str, cpu_model: &str) -> String {
    for line in uevent.lines() {
        if let Some(compat) = line.strip_prefix("OF_COMPATIBLE_0=") {
            if let Some(soc) = compat.strip_prefix("apple,agx-") {
                let chip = match soc {
                    "t8103" => Some("Apple M1 GPU"),
                    "t6000" => Some("Apple M1 Pro GPU"),
                    "t6001" => Some("Apple M1 Max GPU"),
                    "t6002" => Some("Apple M1 Ultra GPU"),
                    "t8112" => Some("Apple M2 GPU"),
                    "t6020" => Some("Apple M2 Pro GPU"),
                    "t6021" => Some("Apple M2 Max GPU"),
                    "t6022" => Some("Apple M2 Ultra GPU"),
                    "t8122" => Some("Apple M3 GPU"),
                    "t6030" => Some("Apple M3 Pro GPU"),
                    "t6031" => Some("Apple M3 Max GPU"),
                    "t8132" => Some("Apple M4 GPU"),
                    "t6040" => Some("Apple M4 Pro GPU"),
                    "t6041" => Some("Apple M4 Max GPU"),
                    "t8140" => Some("Apple A18 Pro GPU"),
                    _ => None,
                };
                if let Some(name) = chip {
                    return name.to_owned();
                }
            }
        }
    }
    if cpu_model.starts_with("Apple ") {
        format!("{cpu_model} GPU")
    } else {
        "Apple Silicon GPU".into()
    }
}

fn hwmon_channel_indices(dir: &Path, prefix: &str) -> Vec<usize> {
    let mut set = std::collections::BTreeSet::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let fname = e.file_name();
            let Some(s) = fname.to_str() else { continue };
            if let Some(rest) = s.strip_prefix(prefix)
                && let Some((num_s, suffix)) = rest.split_once('_')
                && matches!(suffix, "input" | "average")
                && let Ok(idx) = num_s.parse::<usize>()
            {
                set.insert(idx);
            }
        }
    }
    set.into_iter().collect()
}

fn read_mounted_block_sources() -> std::collections::HashSet<String> {
    let mut set = std::collections::HashSet::new();
    for path in ["/proc/mounts", "/proc/swaps"] {
        if let Ok(txt) = fs::read_to_string(path) {
            for line in txt.lines() {
                if let Some(dev) = line.split_whitespace().next()
                    && let Some(short) = dev.strip_prefix("/dev/")
                {
                    set.insert(short.to_owned());
                }
            }
        }
    }
    set
}

fn is_auxiliary_nvme_namespace(
    name: &str,
    block_base: &Path,
    capacity_bytes: u64,
    mounted_sources: &std::collections::HashSet<String>,
) -> bool {
    // Only filter secondary NVMe namespaces (nvmeXnY with Y > 1) that are tiny (<= 512 MiB),
    // have no partitions, and are not mounted or used as swap (e.g., Apple ANS2 internal
    // firmware/NVRAM/sysconfig namespaces nvme0n2..nvme0n4).
    let Some((_, ns_part)) = name.strip_prefix("nvme").and_then(|s| s.split_once('n')) else {
        return false;
    };
    let Ok(nsid) = ns_part.parse::<u32>() else {
        return false;
    };
    if nsid <= 1 || capacity_bytes > 512 * 1024 * 1024 {
        return false;
    }
    if mounted_sources.contains(name) {
        return false;
    }
    let part_prefix = format!("{name}p");
    let has_partitions = fs::read_dir(block_base)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.starts_with(&part_prefix))
        });
    !has_partitions
}

fn parse_aurora_pagerd_json(txt: &str, info: &mut MemoryCompressionInfo) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(txt) else {
        return false;
    };
    info.pagerd_active = true;
    info.pressure_level = val
        .get("pressure")
        .and_then(|v| v.as_str())
        .unwrap_or("normal")
        .to_owned();
    let page_size = val
        .get("page_size")
        .and_then(|v| v.as_u64())
        .unwrap_or(16384);

    if let Some(d) = val.get("daemon") {
        info.total_grows = d.get("total_grows").and_then(|v| v.as_u64()).unwrap_or(0);
        info.total_shrinks = d.get("total_shrinks").and_then(|v| v.as_u64()).unwrap_or(0);
    }
    if let Some(psi) = val.get("psi")
        && psi.get("available").and_then(|v| v.as_bool()).unwrap_or(false)
    {
        info.psi_some_avg10 = psi
            .get("some_avg10")
            .and_then(|v| v.as_f64())
            .map(|x| x as f32);
        info.psi_full_avg10 = psi
            .get("full_avg10")
            .and_then(|v| v.as_f64())
            .map(|x| x as f32);
    }
    if let Some(zs) = val.get("zswap") {
        info.zswap_enabled = zs.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false);
        info.compressor = zs
            .get("compressor")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_owned();
        info.max_pool_percent = zs
            .get("max_pool_percent")
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u32;
        info.compressed_pool_bytes = zs
            .get("pool_total_size")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let stored_pages = zs.get("stored_pages").and_then(|v| v.as_u64()).unwrap_or(0);
        info.uncompressed_bytes = stored_pages.saturating_mul(page_size);
        let wb_pages = zs
            .get("written_back_pages")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        info.written_back_bytes = wb_pages.saturating_mul(page_size);
    }
    if let Some(disk) = val.get("disk") {
        info.dynamic_swap_cap_bytes =
            disk.get("cap_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
        info.dynamic_swap_encrypted = disk
            .get("encrypted")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    }
    if let Some(ms) = val.get("managed_swap") {
        info.dynamic_swap_count = ms.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        info.dynamic_swap_total_bytes =
            ms.get("total_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
        info.dynamic_swap_used_bytes =
            ms.get("used_bytes").and_then(|v| v.as_u64()).unwrap_or(0);
    }
    true
}

fn sample_memory_compression() -> MemoryCompressionInfo {
    let mut info = MemoryCompressionInfo::default();

    // 1. Primary source on Aurora Silicon: `/run/aurora-pagerd/status.json`
    if let Ok(txt) = fs::read_to_string("/run/aurora-pagerd/status.json") {
        parse_aurora_pagerd_json(&txt, &mut info);
    }

    // 2. Universal Linux fallback / supplement from sysfs zswap, /proc/meminfo, and PSI.
    if !info.pagerd_active {
        let enabled = fs::read_to_string("/sys/module/zswap/parameters/enabled")
            .unwrap_or_default()
            .trim()
            .eq_ignore_ascii_case("Y");
        info.zswap_enabled = enabled;
        if enabled {
            info.compressor = fs::read_to_string("/sys/module/zswap/parameters/compressor")
                .unwrap_or_default()
                .trim()
                .to_owned();
            info.max_pool_percent =
                fs::read_to_string("/sys/module/zswap/parameters/max_pool_percent")
                    .ok()
                    .and_then(|s| s.trim().parse().ok())
                    .unwrap_or(0);
        }
        if let Ok(psi) = fs::read_to_string("/proc/pressure/memory") {
            for line in psi.lines() {
                let avg10 = line.split_whitespace().find_map(|tok| {
                    tok.strip_prefix("avg10=").and_then(|v| v.parse::<f32>().ok())
                });
                if line.starts_with("some ") {
                    info.psi_some_avg10 = avg10;
                } else if line.starts_with("full ") {
                    info.psi_full_avg10 = avg10;
                }
            }
        }
    }

    if let Ok(mem) = fs::read_to_string("/proc/meminfo") {
        for line in mem.lines() {
            if let Some(rest) = line.strip_prefix("Zswap:")
                && let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok())
            {
                let bytes = kb * 1024;
                if bytes > info.compressed_pool_bytes {
                    info.compressed_pool_bytes = bytes;
                }
            } else if let Some(rest) = line.strip_prefix("Zswapped:")
                && let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok())
            {
                let bytes = kb * 1024;
                if bytes > info.uncompressed_bytes {
                    info.uncompressed_bytes = bytes;
                }
            }
        }
    }

    info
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
        perf_cores: 0,
        eff_cores: 0,
        core_kinds: vec![CoreKind::Standard; 24],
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
            unified_memory: false,
            util_pct: 38.0,
            tiler_pct: None,
            renderer_pct: None,
            mem_util_pct: 29.0,
            vram_used_bytes: 3_680_000_000,
            vram_total_bytes: 12_820_000_000,
            temp_c: Some(54.0),
            power_watts: Some(68.4),
            power_limit_watts: Some(250.0),
            fan_pct: Some(36),
            core_clock_mhz: Some(2415),
            mem_clock_mhz: Some(7001),
            pstate: None,
        },
        GpuDevice {
            id: "drm-card0".into(),
            name: "AMD Radeon Integrated Graphics".into(),
            vendor: "AMD".into(),
            driver: "amdgpu".into(),
            unified_memory: false,
            util_pct: 6.0,
            tiler_pct: None,
            renderer_pct: None,
            mem_util_pct: 22.0,
            vram_used_bytes: 118_000_000,
            vram_total_bytes: 536_870_912,
            temp_c: Some(44.0),
            power_watts: Some(4.2),
            power_limit_watts: None,
            fan_pct: None,
            core_clock_mhz: Some(600),
            mem_clock_mhz: None,
            pstate: None,
        },
    ];

    let disks = vec![DiskDevice {
        name: "nvme0n1".into(),
        display_name: "Samsung 990 PRO".into(),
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

    let mut gpu_hist = VecDeque::with_capacity(HISTORY_LEN);
    let mut cpu_hist = VecDeque::with_capacity(HISTORY_LEN);
    let mut mem_hist = VecDeque::with_capacity(HISTORY_LEN);
    let mut igpu_hist = VecDeque::with_capacity(HISTORY_LEN);
    let mut total_hist = VecDeque::with_capacity(HISTORY_LEN);
    for i in 0..HISTORY_LEN {
        let t = i as f32 / HISTORY_LEN as f32;
        let burst = if (36..49).contains(&i) { 1.0 } else { 0.0 };
        let gpu_w = (58.0 + (t * 8.0).sin() * 11.0 + burst * 18.0).clamp(24.0, 140.0);
        let cpu_w = (40.0 + (t * 6.0 + 0.8).sin() * 7.0 + burst * 11.0).clamp(16.0, 95.0);
        let mem_w = (8.0 + (t * 4.0).cos() * 0.9 + burst * 1.2).clamp(5.0, 14.0);
        let igpu_w = (4.0 + (t * 5.0).sin().abs() * 0.6).clamp(2.5, 8.0);
        gpu_hist.push_back(gpu_w);
        cpu_hist.push_back(cpu_w);
        mem_hist.push_back(mem_w);
        igpu_hist.push_back(igpu_w);
        total_hist.push_back(gpu_w + cpu_w + mem_w + igpu_w);
    }
    history.total_power = total_hist;
    history
        .power_rails
        .insert("CPU Package".into(), cpu_hist);
    history
        .power_rails
        .insert("NVIDIA GeForce RTX 5070".into(), gpu_hist);
    history
        .power_rails
        .insert("System Memory (DRAM)".into(), mem_hist);
    history
        .power_rails
        .insert("AMD Radeon Integrated Graphics".into(), igpu_hist);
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
            thermal_pressure: None,
            fans,
            mem_compression: MemoryCompressionInfo::default(),
            display_brightness_pct: None,
            usb_c_power_watts: 0.0,
            audio_active: false,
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

    #[test]
    fn apple_agx_name_and_stats_parse() {
        let uevent = "DRIVER=drm_aurora\nOF_NAME=gpu\nOF_COMPATIBLE_0=apple,agx-t8140\n";
        assert_eq!(
            detect_apple_gpu_name(uevent, "Apple MacBook Neo"),
            "Apple A18 Pro GPU"
        );
        assert_eq!(
            detect_apple_gpu_name("OF_COMPATIBLE_0=apple,agx-t6041\n", ""),
            "Apple M4 Max GPU"
        );

        let stats = parse_agx_stats_str(
            "util_device_percent 42\nutil_renderer_percent 38\nutil_tiler_percent 11\nbusy_ns 1234567890\nachieved_frequency_hz 1100000000\npstate 4\npower_mw 1850\ntemperature_raw 0\n",
        );
        assert_eq!(stats.util_device_pct, Some(42.0));
        assert_eq!(stats.util_renderer_pct, Some(38.0));
        assert_eq!(stats.util_tiler_pct, Some(11.0));
        assert_eq!(stats.busy_ns, Some(1_234_567_890));
        assert_eq!(stats.achieved_freq_hz, Some(1_100_000_000));
        assert_eq!(stats.pstate, Some(4));
        assert_eq!(stats.power_mw, Some(1850.0));
        assert_eq!(stats.temp_c, None);

        let mem = parse_agx_gpu_memory_str(
            "limit 6860607488\nuser_committed 1167425536\nkernel_resident 464961536\n",
        );
        assert_eq!(mem, Some((1_167_425_536 + 464_961_536, 6_860_607_488)));
    }

    #[test]
    fn auxiliary_nvme_namespace_filtering() {
        let mounted = std::collections::HashSet::new();
        let nonexistent = Path::new("/nonexistent/sys/block/nvme0n2");
        assert!(!is_auxiliary_nvme_namespace(
            "nvme0n1",
            nonexistent,
            250_000_000_000,
            &mounted
        ));
        assert!(is_auxiliary_nvme_namespace(
            "nvme0n2",
            nonexistent,
            8 * 1024 * 1024,
            &mounted
        ));
        assert!(is_auxiliary_nvme_namespace(
            "nvme0n4",
            nonexistent,
            128 * 1024 * 1024,
            &mounted
        ));
        assert!(!is_auxiliary_nvme_namespace(
            "nvme0n2",
            nonexistent,
            4 * 1024 * 1024 * 1024,
            &mounted
        ));
        let mut mounted_ns = std::collections::HashSet::new();
        mounted_ns.insert("nvme0n2".into());
        assert!(!is_auxiliary_nvme_namespace(
            "nvme0n2",
            nonexistent,
            8 * 1024 * 1024,
            &mounted_ns
        ));
    }

    #[test]
    fn thermal_classification_organizes_apple_and_pc_sensors() {
        assert_eq!(
            classify_thermal("macsmc_hwmon", Some("P-cluster Temperature 1"), 1),
            (ThermalCategory::Cpu, "CPU P-Cluster 1".into())
        );
        assert_eq!(
            classify_thermal("macsmc_hwmon", Some("E-cluster Temperature 2"), 2),
            (ThermalCategory::Cpu, "CPU E-Cluster 2".into())
        );
        assert_eq!(
            classify_thermal("apple_pmp", Some("PMP aggregate die hotspot"), 1),
            (ThermalCategory::Cpu, "SoC Die Hotspot".into())
        );
        assert_eq!(
            classify_thermal("macsmc_hwmon", Some("Storage (NAND)"), 3),
            (ThermalCategory::Storage, "NAND Flash Storage".into())
        );
        assert_eq!(
            classify_thermal("macsmc_hwmon", Some("Battery Hotspot"), 4),
            (ThermalCategory::Power, "Battery".into())
        );
        assert_eq!(
            classify_thermal("macsmc_hwmon", Some("Charger"), 5),
            (ThermalCategory::Power, "Charger IC".into())
        );
        assert_eq!(
            classify_thermal("macsmc_hwmon", Some("Wi-Fi Module"), 6),
            (ThermalCategory::System, "Wi-Fi Module".into())
        );
    }

    #[test]
    fn aurora_pagerd_json_parses_zswap_and_dynamic_swap() {
        let json = r#"{
            "pressure": "elevated",
            "page_size": 16384,
            "daemon": { "total_grows": 2, "total_shrinks": 1 },
            "psi": { "available": true, "some_avg10": 1.25, "full_avg10": 0.15 },
            "zswap": {
                "enabled": true,
                "compressor": "wkdm",
                "max_pool_percent": 50,
                "pool_total_size": 524288000,
                "stored_pages": 96000,
                "written_back_pages": 256
            },
            "disk": { "cap_bytes": 10178968576, "encrypted": true },
            "managed_swap": { "count": 1, "total_bytes": 1073741824, "used_bytes": 268435456 }
        }"#;
        let mut info = MemoryCompressionInfo::default();
        assert!(parse_aurora_pagerd_json(json, &mut info));
        assert!(info.pagerd_active);
        assert_eq!(info.pressure_level, "elevated");
        assert!(info.zswap_enabled);
        assert_eq!(info.compressor, "wkdm");
        assert_eq!(info.max_pool_percent, 50);
        assert_eq!(info.compressed_pool_bytes, 524_288_000);
        assert_eq!(info.uncompressed_bytes, 96_000 * 16_384);
        assert_eq!(info.written_back_bytes, 256 * 16_384);
        assert_eq!(info.dynamic_swap_cap_bytes, 10_178_968_576);
        assert!(info.dynamic_swap_encrypted);
        assert_eq!(info.dynamic_swap_count, 1);
        assert_eq!(info.dynamic_swap_total_bytes, 1_073_741_824);
        assert_eq!(info.dynamic_swap_used_bytes, 268_435_456);
        assert_eq!(info.total_grows, 2);
        assert_eq!(info.total_shrinks, 1);
        assert_eq!(info.psi_some_avg10, Some(1.25));
        assert_eq!(info.psi_full_avg10, Some(0.15));
    }

    #[test]
    fn apple_silicon_topology_counts_clusters_and_pe_cores() {
        // Matches Apple MacBook Neo (A18 Pro): cluster 1 has 2 P-cores (core_id 0..1),
        // cluster 0 has 4 E-cores (core_id 0..3). Overlapping core_ids must not collapse!
        let a18_pro = vec![
            SysfsCpuEntry { pkg: 0, cluster: 1, core_id: 0, capacity: Some(1024), max_freq_khz: Some(4_044_000) },
            SysfsCpuEntry { pkg: 0, cluster: 0, core_id: 0, capacity: Some(426),  max_freq_khz: Some(2_424_000) },
            SysfsCpuEntry { pkg: 0, cluster: 0, core_id: 1, capacity: Some(426),  max_freq_khz: Some(2_424_000) },
            SysfsCpuEntry { pkg: 0, cluster: 0, core_id: 2, capacity: Some(426),  max_freq_khz: Some(2_424_000) },
            SysfsCpuEntry { pkg: 0, cluster: 0, core_id: 3, capacity: Some(426),  max_freq_khz: Some(2_424_000) },
            SysfsCpuEntry { pkg: 0, cluster: 1, core_id: 1, capacity: Some(1024), max_freq_khz: Some(4_044_000) },
        ];
        let (phys, perf, eff, kinds) = classify_core_topology(&a18_pro);
        assert_eq!(phys, 6);
        assert_eq!(perf, 2);
        assert_eq!(eff, 4);
        assert_eq!(
            kinds,
            vec![
                CoreKind::Performance,
                CoreKind::Efficiency,
                CoreKind::Efficiency,
                CoreKind::Efficiency,
                CoreKind::Efficiency,
                CoreKind::Performance,
            ]
        );

        // Homogeneous SMT desktop (2C / 4T) should stay Standard (perf=0, eff=0).
        let smt = vec![
            SysfsCpuEntry { pkg: 0, cluster: 0, core_id: 0, capacity: None, max_freq_khz: Some(5_650_000) },
            SysfsCpuEntry { pkg: 0, cluster: 0, core_id: 1, capacity: None, max_freq_khz: Some(5_650_000) },
            SysfsCpuEntry { pkg: 0, cluster: 0, core_id: 0, capacity: None, max_freq_khz: Some(5_650_000) },
            SysfsCpuEntry { pkg: 0, cluster: 0, core_id: 1, capacity: None, max_freq_khz: Some(5_650_000) },
        ];
        let (phys2, perf2, eff2, kinds2) = classify_core_topology(&smt);
        assert_eq!(phys2, 2);
        assert_eq!(perf2, 0);
        assert_eq!(eff2, 0);
        assert!(kinds2.iter().all(|&k| k == CoreKind::Standard));
    }

    #[test]
    fn short_disk_label_formats_apple_and_nvme_models() {
        assert_eq!(short_disk_label("APPLE SSD AP0256Z ", "nvme0n1"), "Apple SSD");
        assert_eq!(
            short_disk_label("Samsung SSD 990 PRO 4TB", "nvme0n1"),
            "Samsung 990 PRO"
        );
        assert_eq!(
            short_disk_label("WD_BLACK SN850X 2000GB", "nvme0n1"),
            "WD Black SN850X"
        );
        assert_eq!(short_disk_label("", "nvme0n1"), "nvme0n1");
    }

    #[test]
    fn apple_power_breakdown_orders_stably_and_normalizes_overshoot() {
        let mut snap = HardwareSnapshot::default();
        snap.total_power_watts = 6.0;
        snap.power_rails = vec![
            PowerRail {
                name: "Total System Power".into(),
                source: "macsmc_hwmon".into(),
                watts: 6.0,
                limit_watts: None,
                category: PowerCategory::System,
            },
            PowerRail {
                name: "System & I/O".into(),
                source: "macsmc_hwmon".into(),
                watts: 1.2,
                limit_watts: None,
                category: PowerCategory::System,
            },
            PowerRail {
                name: "Display Panel".into(),
                source: "macsmc_hwmon".into(),
                watts: 0.6,
                limit_watts: None,
                category: PowerCategory::Display,
            },
            PowerRail {
                name: "Display Backlight".into(),
                source: "macsmc_hwmon".into(),
                watts: 2.2,
                limit_watts: None,
                category: PowerCategory::Display,
            },
            PowerRail {
                name: "Apple SoC".into(),
                source: "macsmc_hwmon".into(),
                watts: 2.0,
                limit_watts: None,
                category: PowerCategory::Cpu,
            },
        ];

        let ordered: Vec<&str> = additive_power_rails(&snap.power_rails)
            .iter()
            .map(|r| r.name.as_str())
            .collect();
        assert_eq!(
            ordered,
            vec!["Apple SoC", "Display Backlight", "Display Panel", "System & I/O"]
        );

        // When instantaneous rails overshoot smoothed Total System Power, normalize cleanly.
        snap.power_rails[4].watts = 5.0; // sum becomes 9.0 vs total 6.0
        let norm = normalized_additive_power(&snap);
        let norm_sum: f32 = norm.iter().map(|(_, w)| *w).sum();
        assert!((norm_sum - 6.0).abs() < 0.01);
    }

    #[test]
    fn apple_smc_uses_ppbr_and_never_drops_system_io() {
        // Replays live MacBook Neo E-core burst: lagging PSTR (2.26 W) < PPMC+Display (7.98 W),
        // while synchronized PPBR (8.30 W) matches the actual battery draw cleanly.
        let burst = AppleSmcPowerReadings {
            pstr_watts: Some(2.262),
            ppbr_watts: Some(8.297),
            pbat_watts: Some(8.297),
            ac_input_watts: Some(0.0),
            ppmc_watts: Some(6.862),
            pbwo_watts: Some(0.516),
            pdcp_watts: Some(0.605),
            pdtp_watts: Some(1.121),
        };
        let rails = build_apple_smc_rails("macsmc_hwmon", &burst, 0.0, false, false);
        let find = |n: &str| rails.iter().find(|r| r.name == n).map(|r| r.watts);
        assert!((find("Total System Power").unwrap() - 8.297).abs() < 0.01);
        assert!((find("Apple SoC").unwrap() - 6.862).abs() < 0.01);
        assert!((find("Display Backlight").unwrap() - 0.516).abs() < 0.01);
        assert!((find("Display Panel").unwrap() - 0.605).abs() < 0.01);
        let sys_io = find("System & I/O").expect("System & I/O must stay present");
        assert!((sys_io - 0.314).abs() < 0.01);

        // Even when total momentarily equals sub-rails (0.0 W residual) and backlight is 0%,
        // neither System & I/O nor Display Backlight may disappear.
        let zero_edge = AppleSmcPowerReadings {
            pstr_watts: Some(2.0),
            ppbr_watts: None,
            pbat_watts: None,
            ac_input_watts: None,
            ppmc_watts: Some(1.5),
            pbwo_watts: Some(0.0),
            pdcp_watts: Some(0.6),
            pdtp_watts: Some(0.6),
        };
        let rails2 = build_apple_smc_rails("macsmc_hwmon", &zero_edge, 0.0, true, true);
        assert_eq!(
            rails2.iter().find(|r| r.name == "Display Backlight").map(|r| r.watts),
            Some(0.0)
        );
        assert_eq!(
            rails2.iter().find(|r| r.name == "System & I/O").map(|r| r.watts),
            Some(0.0)
        );

        // Bus-powered USB-C accessory breaks out cleanly from System & I/O.
        let with_usb = build_apple_smc_rails("macsmc_hwmon", &burst, 0.20, false, false);
        assert!((with_usb.iter().find(|r| r.name == "USB-C Ports").unwrap().watts - 0.20).abs() < 0.01);
        assert!((with_usb.iter().find(|r| r.name == "System & I/O").unwrap().watts - 0.114).abs() < 0.01);
    }
}
