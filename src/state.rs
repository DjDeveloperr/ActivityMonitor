//! Application state, background 1 Hz Linux telemetry & hardware sampler, sorting/filtering, and persistence.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cupertino_kit::{Accent, Appearance, LibGlassBridge, ToastKind};
use rune::{TextEdit, Tx, Waker};
use serde::{Deserialize, Serialize};

use crate::hw::{
    self, FanMode, HardwareCollector, HardwareHistory, HardwareSnapshot, mock_hardware_snapshot,
};
use crate::sys::{
    self, HistoryBuffers, ProcessInfo, ProcessKind, SystemSnapshot, TelemetryCollector,
    TelemetrySample, current_uid, mock_sample_and_history,
};

const REFRESH_INTERVAL: Duration = Duration::from_millis(1000);
const TOAST_TTL: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Page {
    #[default]
    Overview,
    Processes,
    Performance,
    Power,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PerfDevice {
    #[default]
    Cpu,
    Memory,
    Gpu(String),
    Disk(String),
    Net(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartId {
    PowerHero,
    ThermalProfile,
    PerfCpu,
    PerfMemory,
    PerfGpu,
    PerfDisk,
    PerfNet,
    Dock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChartHover {
    pub chart: ChartId,
    pub idx: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Cpu,
    Memory,
    Energy,
    Disk,
    Network,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::Cpu,
        Tab::Memory,
        Tab::Energy,
        Tab::Disk,
        Tab::Network,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Memory => "Memory",
            Self::Energy => "Energy",
            Self::Disk => "Disk",
            Self::Network => "Network",
        }
    }

    pub fn default_sort(self) -> (SortCol, bool) {
        match self {
            Self::Cpu => (SortCol::Cpu, false),
            Self::Memory => (SortCol::Memory, false),
            Self::Energy => (SortCol::Energy, false),
            Self::Disk => (SortCol::DiskWrite, false),
            Self::Network => (SortCol::Sockets, false),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortCol {
    Name,
    Cpu,
    CpuTime,
    Threads,
    Memory,
    Shared,
    Energy,
    DiskWrite,
    DiskRead,
    DiskWriteRate,
    DiskReadRate,
    Sockets,
    State,
    User,
    Pid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProcessScope {
    #[default]
    MyProcesses,
    AllProcesses,
}

impl ProcessScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::MyProcesses => "My Processes",
            Self::AllProcesses => "All Processes",
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::MyProcesses => Self::AllProcesses,
            Self::AllProcesses => Self::MyProcesses,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SavedPrefs {
    #[serde(default)]
    pub appearance: Appearance,
    #[serde(default)]
    pub accent: Accent,
    #[serde(default)]
    pub scope: ProcessScope,
    #[serde(default)]
    pub window: Option<(i32, i32, u32, u32, bool)>,
}

impl Default for SavedPrefs {
    fn default() -> Self {
        Self {
            appearance: Appearance::System,
            accent: Accent::Blue,
            scope: ProcessScope::MyProcesses,
            window: None,
        }
    }
}

impl SavedPrefs {
    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("activity-monitor").join("prefs.json"))
    }

    pub fn load() -> Self {
        let Some(p) = Self::path() else {
            return Self::default();
        };
        std::fs::read_to_string(p)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = Self::path() else { return };
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(p, json);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub message: String,
    pub kind: ToastKind,
    pub expires_at: Instant,
}

struct CombinedSample {
    sys: TelemetrySample,
    hw: HardwareSnapshot,
}

struct FanResult {
    ok: bool,
    msg: String,
}

pub struct ActivityApp {
    pub mock: bool,
    pub my_uid: u32,
    pub prefs: SavedPrefs,
    pub prefs_dirty: bool,

    pub page: Page,
    pub tab: Tab,
    pub perf_device: PerfDevice,
    pub cpu_per_core: bool,
    pub power_breakdown_graph: bool,
    pub selected_power_rail: Option<String>,

    pub sort_col: SortCol,
    pub sort_asc: bool,
    pub search: TextEdit,

    pub snapshot: SystemSnapshot,
    pub processes: Vec<ProcessInfo>,
    pub history: HistoryBuffers,

    pub hw: HardwareSnapshot,
    pub hw_history: HardwareHistory,

    pub selected_pid: Option<i32>,
    pub inspector_open: bool,
    pub confirm_quit: Option<(i32, String)>,
    pub chart_hover: Option<ChartHover>,

    pub toast: Option<Toast>,
    pub dirty: bool,
    pub window_visible: bool,
    pub window_focused: bool,

    // Hyprland libglass multi-region bridges (top toolbar + bottom telemetry dock)
    pub glass_top: LibGlassBridge,
    pub glass_bottom: LibGlassBridge,

    // Background telemetry sampler
    collector: Arc<Mutex<TelemetryCollector>>,
    hw_collector: Arc<Mutex<HardwareCollector>>,
    sample_in_flight: bool,
    next_sample_at: Instant,
    tx_sample: Sender<CombinedSample>,
    rx_sample: Receiver<CombinedSample>,
    tx_fan: Sender<FanResult>,
    rx_fan: Receiver<FanResult>,
    waker: Option<Waker>,
}

impl ActivityApp {
    pub fn new(
        mock: bool,
        prefs: SavedPrefs,
        initial_page: Page,
        initial_tab: Tab,
        initial_device: PerfDevice,
        cpu_per_core: bool,
        open_inspector: bool,
    ) -> Self {
        let (tx_sample, rx_sample) = mpsc::channel();
        let (tx_fan, rx_fan) = mpsc::channel();
        let (sort_col, sort_asc) = initial_tab.default_sort();

        let (snapshot, processes, history, hw_snap, hw_hist) = if mock {
            let (sample, hist) = mock_sample_and_history();
            let (hw_s, hw_h) = mock_hardware_snapshot();
            (sample.snapshot, sample.processes, hist, hw_s, hw_h)
        } else {
            (
                SystemSnapshot::default(),
                Vec::new(),
                HistoryBuffers::default(),
                HardwareSnapshot::default(),
                HardwareHistory::new(),
            )
        };

        let mut app = Self {
            mock,
            my_uid: if mock { 1000 } else { current_uid() },
            prefs,
            prefs_dirty: false,
            page: initial_page,
            tab: initial_tab,
            perf_device: initial_device,
            cpu_per_core,
            power_breakdown_graph: true,
            selected_power_rail: None,
            sort_col,
            sort_asc,
            search: TextEdit::default(),
            snapshot,
            processes,
            history,
            hw: hw_snap,
            hw_history: hw_hist,
            selected_pid: None,
            inspector_open: open_inspector,
            confirm_quit: None,
            chart_hover: None,
            toast: None,
            dirty: true,
            window_visible: true,
            window_focused: true,
            glass_top: LibGlassBridge::open(1),
            glass_bottom: LibGlassBridge::open(2),
            collector: Arc::new(Mutex::new(TelemetryCollector::new())),
            hw_collector: Arc::new(Mutex::new(HardwareCollector::new())),
            sample_in_flight: false,
            next_sample_at: Instant::now(),
            tx_sample,
            rx_sample,
            tx_fan,
            rx_fan,
            waker: None,
        };

        app.ensure_valid_selection();
        app
    }

    pub fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    pub fn boot(&mut self) {
        if self.mock {
            return;
        }
        let sys_initial = self.collector.lock().ok().map(|mut c| c.sample());
        let hw_initial = self.hw_collector.lock().ok().map(|mut c| c.sample());
        if let Some(initial) = sys_initial {
            self.snapshot = initial.snapshot;
            self.processes = initial.processes;
            self.history.push_snapshot(&self.snapshot);
            self.ensure_valid_selection();
        }
        if let Some(hw_s) = hw_initial {
            self.hw_history.seed_baseline(&hw_s);
            self.hw = hw_s;
            self.ensure_valid_perf_device();
        }
        self.next_sample_at = Instant::now() + Duration::from_millis(350);
        self.dirty = true;
    }

    pub fn request_sample_now(&mut self) {
        if self.mock {
            self.show_toast("Refreshed Telemetry", ToastKind::Info);
            return;
        }
        if self.sample_in_flight {
            return;
        }
        self.sample_in_flight = true;
        let collector = Arc::clone(&self.collector);
        let hw_collector = Arc::clone(&self.hw_collector);
        let tx = self.tx_sample.clone();
        let waker = self.waker.clone();
        let _ = rune::task::spawn("activity-sample", move || {
            let sys = collector.lock().ok().map(|mut c| c.sample());
            let hw = hw_collector.lock().ok().map(|mut c| c.sample());
            if let (Some(sys), Some(hw)) = (sys, hw) {
                let _ = tx.send(CombinedSample { sys, hw });
            }
            if let Some(w) = waker {
                w();
            }
        });
    }

    pub fn show_toast(&mut self, msg: impl Into<String>, kind: ToastKind) {
        self.toast = Some(Toast {
            message: msg.into(),
            kind,
            expires_at: Instant::now() + TOAST_TTL,
        });
        self.dirty = true;
    }

    pub fn select_page(&mut self, page: Page) {
        if self.page != page {
            self.page = page;
            self.chart_hover = None;
            self.dirty = true;
        }
    }

    pub fn select_tab(&mut self, tab: Tab) {
        if self.tab != tab {
            self.tab = tab;
            let (col, asc) = tab.default_sort();
            self.sort_col = col;
            self.sort_asc = asc;
            self.chart_hover = None;
            self.dirty = true;
        }
    }

    pub fn open_perf_device(&mut self, dev: PerfDevice) {
        self.perf_device = dev;
        self.page = Page::Performance;
        self.chart_hover = None;
        self.dirty = true;
    }

    pub fn hover_index(&self, chart: ChartId, len: usize) -> Option<usize> {
        if len < 2 {
            return None;
        }
        match self.chart_hover {
            Some(h) if h.chart == chart => Some(h.idx.min(len - 1)),
            _ => None,
        }
    }

    pub fn set_chart_hover(
        &mut self,
        chart: ChartId,
        x: f32,
        w: f32,
        pad_right: f32,
        len: usize,
        tx: &mut Tx,
    ) {
        if len < 2 || !x.is_finite() || !w.is_finite() || w <= 1.0 {
            tx.live_only();
            return;
        }
        let usable_w = (w - pad_right).max(1.0);
        let frac = (x / usable_w).clamp(0.0, 1.0);
        let idx = ((frac * (len - 1) as f32).round() as usize).min(len - 1);
        let next = Some(ChartHover { chart, idx });
        if self.chart_hover != next {
            self.chart_hover = next;
            self.dirty = true;
            tx.instant();
        } else {
            tx.live_only();
        }
    }

    pub fn clear_chart_hover(&mut self, chart: ChartId, tx: &mut Tx) {
        if matches!(self.chart_hover, Some(h) if h.chart == chart) {
            self.chart_hover = None;
            self.dirty = true;
            tx.instant();
        } else {
            tx.live_only();
        }
    }

    pub fn ensure_valid_perf_device(&mut self) {
        let valid = match &self.perf_device {
            PerfDevice::Cpu | PerfDevice::Memory => true,
            PerfDevice::Gpu(id) => self.hw.gpus.iter().any(|g| &g.id == id),
            PerfDevice::Disk(name) => self.hw.disks.iter().any(|d| &d.name == name),
            PerfDevice::Net(name) => self.hw.nets.iter().any(|n| &n.name == name),
        };
        if !valid {
            self.perf_device = PerfDevice::Cpu;
        }
    }

    pub fn click_sort(&mut self, col: SortCol) {
        if self.sort_col == col {
            self.sort_asc = !self.sort_asc;
        } else {
            self.sort_col = col;
            self.sort_asc = matches!(col, SortCol::Name | SortCol::User | SortCol::Pid);
        }
        self.dirty = true;
    }

    pub fn toggle_scope(&mut self) {
        self.prefs.scope = self.prefs.scope.toggle();
        self.prefs_dirty = true;
        self.ensure_valid_selection();
        self.dirty = true;
    }

    pub fn toggle_appearance(&mut self, currently_dark: bool) {
        self.prefs.appearance = if currently_dark {
            Appearance::Light
        } else {
            Appearance::Dark
        };
        self.prefs_dirty = true;
        self.dirty = true;
    }

    /// Returns top active foreground/user applications for the Overview page.
    pub fn foreground_indices(&self) -> Vec<usize> {
        let q = self.search.text.trim().to_lowercase();
        let mut idx: Vec<usize> = self
            .processes
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                if p.uid != self.my_uid {
                    return false;
                }
                if !matches!(p.kind, ProcessKind::App | ProcessKind::Terminal) {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                p.name.to_lowercase().contains(&q)
                    || p.cmdline.to_lowercase().contains(&q)
                    || p.detail
                        .as_deref()
                        .is_some_and(|d| d.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();

        // Fallback to any user process if the filter returned nothing.
        if idx.is_empty() && q.is_empty() {
            idx = self
                .processes
                .iter()
                .enumerate()
                .filter(|(_, p)| p.uid == self.my_uid)
                .map(|(i, _)| i)
                .collect();
        }

        // Rank foreground apps by live activity (CPU + memory footprint).
        idx.sort_by(|&a, &b| {
            let pa = &self.processes[a];
            let pb = &self.processes[b];
            let score_a = pa.cpu_pct as f64 * 4.0 + (pa.rss_bytes as f64 / 50_000_000.0);
            let score_b = pb.cpu_pct as f64 * 4.0 + (pb.rss_bytes as f64 / 50_000_000.0);
            score_b.total_cmp(&score_a).then_with(|| pa.pid.cmp(&pb.pid))
        });

        idx.truncate(12);
        idx
    }

    pub fn visible_indices(&self) -> Vec<usize> {
        let q = self.search.text.trim().to_lowercase();
        let mut idx: Vec<usize> = self
            .processes
            .iter()
            .enumerate()
            .filter(|(_, p)| {
                if self.prefs.scope == ProcessScope::MyProcesses && p.uid != self.my_uid {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                p.name.to_lowercase().contains(&q)
                    || p.user.to_lowercase().contains(&q)
                    || p.cmdline.to_lowercase().contains(&q)
                    || p.detail
                        .as_deref()
                        .is_some_and(|d| d.to_lowercase().contains(&q))
                    || p.pid.to_string().contains(&q)
            })
            .map(|(i, _)| i)
            .collect();

        let asc = self.sort_asc;
        let col = self.sort_col;
        idx.sort_by(|&a, &b| {
            let pa = &self.processes[a];
            let pb = &self.processes[b];
            let ord = match col {
                SortCol::Name => pa.name.to_lowercase().cmp(&pb.name.to_lowercase()),
                SortCol::Cpu => pa.cpu_pct.total_cmp(&pb.cpu_pct),
                SortCol::CpuTime => pa.cpu_time_secs.total_cmp(&pb.cpu_time_secs),
                SortCol::Threads => pa.threads.cmp(&pb.threads),
                SortCol::Memory => pa.rss_bytes.cmp(&pb.rss_bytes),
                SortCol::Shared => pa.shared_bytes.cmp(&pb.shared_bytes),
                SortCol::Energy => pa.energy_impact.total_cmp(&pb.energy_impact),
                SortCol::DiskWrite => pa.disk_write_bytes.cmp(&pb.disk_write_bytes),
                SortCol::DiskRead => pa.disk_read_bytes.cmp(&pb.disk_read_bytes),
                SortCol::DiskWriteRate => pa.disk_write_rate.total_cmp(&pb.disk_write_rate),
                SortCol::DiskReadRate => pa.disk_read_rate.total_cmp(&pb.disk_read_rate),
                SortCol::Sockets => pa
                    .open_sockets
                    .cmp(&pb.open_sockets)
                    .then_with(|| pa.open_fds.cmp(&pb.open_fds)),
                SortCol::State => pa.state_label().cmp(pb.state_label()),
                SortCol::User => pa.user.to_lowercase().cmp(&pb.user.to_lowercase()),
                SortCol::Pid => pa.pid.cmp(&pb.pid),
            };
            let primary = if asc { ord } else { ord.reverse() };
            primary.then_with(|| pa.pid.cmp(&pb.pid))
        });

        idx
    }

    pub fn selected_process(&self) -> Option<&ProcessInfo> {
        let pid = self.selected_pid?;
        self.processes.iter().find(|p| p.pid == pid)
    }

    pub fn ensure_valid_selection(&mut self) {
        let vis = self.visible_indices();
        if let Some(pid) = self.selected_pid
            && vis.iter().any(|&i| self.processes[i].pid == pid)
        {
            return;
        }
        self.selected_pid = vis.first().map(|&i| self.processes[i].pid);
    }

    pub fn step_selection(&mut self, delta: isize) {
        let vis = if self.page == Page::Overview {
            self.foreground_indices()
        } else {
            self.visible_indices()
        };
        if vis.is_empty() {
            self.selected_pid = None;
            return;
        }
        let cur = self
            .selected_pid
            .and_then(|pid| vis.iter().position(|&i| self.processes[i].pid == pid));
        let next = match cur {
            Some(i) => (i as isize + delta).clamp(0, vis.len() as isize - 1) as usize,
            None => 0,
        };
        self.selected_pid = Some(self.processes[vis[next]].pid);
        self.dirty = true;
    }

    pub fn ask_quit_selected(&mut self) {
        if let Some(p) = self.selected_process() {
            self.confirm_quit = Some((p.pid, p.name.clone()));
            self.dirty = true;
        }
    }

    pub fn execute_quit(&mut self, pid: i32, name: &str, force: bool) {
        self.confirm_quit = None;
        if self.mock {
            self.processes.retain(|p| p.pid != pid);
            if self.selected_pid == Some(pid) {
                self.inspector_open = false;
                self.selected_pid = None;
                self.ensure_valid_selection();
            }
            self.show_toast(
                if force {
                    format!("Force Quit {name}")
                } else {
                    format!("Sent Quit to {name}")
                },
                ToastKind::Success,
            );
            return;
        }
        match sys::send_signal(pid, force) {
            Ok(()) => {
                if self.selected_pid == Some(pid) && force {
                    self.inspector_open = false;
                }
                self.show_toast(
                    if force {
                        format!("Force Quit {name} ({pid})")
                    } else {
                        format!("Sent Quit to {name} ({pid})")
                    },
                    ToastKind::Success,
                );
                self.next_sample_at = Instant::now() + Duration::from_millis(200);
            }
            Err(err) => {
                self.show_toast(err, ToastKind::Error);
            }
        }
    }

    /// Sets a hardware fan channel to Automatic or Manual duty cycle (15–100%).
    pub fn set_fan(&mut self, fan_id: &str, manual: bool, duty_pct: u8) {
        let clamped = duty_pct.clamp(15, 100);
        if self.mock {
            if let Some(f) = self.hw.fans.iter_mut().find(|f| f.id == fan_id) {
                f.mode = if manual {
                    FanMode::Manual
                } else {
                    FanMode::Auto
                };
                if manual {
                    f.pwm_pct = Some(clamped);
                    if f.rpm.is_some() {
                        f.rpm = Some(400 + (clamped as u32) * 22);
                    }
                } else {
                    f.pwm_pct = Some(48);
                    if f.rpm.is_some() {
                        f.rpm = Some(1280);
                    }
                }
                let name = f.name.clone();
                self.show_toast(
                    if manual {
                        format!("{name} → Manual {clamped}%")
                    } else {
                        format!("{name} → Automatic")
                    },
                    ToastKind::Success,
                );
            }
            return;
        }

        let Some(fan) = self.hw.fans.iter().find(|f| f.id == fan_id) else {
            return;
        };
        let enable_path = fan.enable_path.clone();
        let pwm_path = fan.pwm_path.clone();
        let tx = self.tx_fan.clone();
        let waker = self.waker.clone();

        self.show_toast(
            if manual {
                format!("Applying {}% fan speed…", clamped)
            } else {
                "Restoring automatic fan control…".into()
            },
            ToastKind::Info,
        );

        let _ = rune::task::spawn("activity-fan-ctl", move || {
            let res = hw::apply_fan_control(
                enable_path.as_deref(),
                pwm_path.as_deref(),
                manual,
                clamped,
            );
            let out = match res {
                Ok(msg) => FanResult { ok: true, msg },
                Err(msg) => FanResult { ok: false, msg },
            };
            let _ = tx.send(out);
            if let Some(w) = waker {
                w();
            }
        });
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = std::mem::take(&mut self.dirty);

        while let Ok(sample) = self.rx_sample.try_recv() {
            self.sample_in_flight = false;
            self.snapshot = sample.sys.snapshot;
            self.processes = sample.sys.processes;
            self.history.push_snapshot(&self.snapshot);
            self.hw_history.push(&sample.hw);
            self.hw = sample.hw;
            self.ensure_valid_perf_device();
            if self.selected_pid.is_none() {
                self.ensure_valid_selection();
            }
            self.next_sample_at = Instant::now() + REFRESH_INTERVAL;
            changed = true;
        }

        while let Ok(res) = self.rx_fan.try_recv() {
            self.show_toast(
                res.msg,
                if res.ok {
                    ToastKind::Success
                } else {
                    ToastKind::Error
                },
            );
            self.next_sample_at = Instant::now() + Duration::from_millis(150);
            changed = true;
        }

        if !self.mock && self.window_visible {
            let now = Instant::now();
            if now >= self.next_sample_at && !self.sample_in_flight {
                self.request_sample_now();
            }
            let wait = self
                .next_sample_at
                .saturating_duration_since(now)
                .clamp(Duration::from_millis(120), REFRESH_INTERVAL);
            tx.wake_after(wait);
        }

        if let Some(t) = &self.toast {
            if Instant::now() >= t.expires_at {
                self.toast = None;
                changed = true;
            } else if self.window_visible {
                tx.wake_after(cupertino_kit::toast_wait(t.expires_at));
            }
        }

        if self.prefs_dirty {
            self.prefs_dirty = false;
            self.prefs.save();
        }

        changed
    }

    pub fn set_visible(&mut self, visible: bool, tx: &mut Tx) {
        if self.window_visible == visible {
            return;
        }
        self.window_visible = visible;
        if visible {
            self.next_sample_at = Instant::now();
            self.dirty = true;
            tx.wake_after(Duration::from_millis(16));
        }
    }
}
