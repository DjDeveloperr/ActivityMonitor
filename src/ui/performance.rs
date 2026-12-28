//! Instruments-grade Hardware Performance panes (devices live directly in the frosted sidebar).

use cupertino_kit::{Theme, inset_divider, label, label_trunc, pill_badge, theme};
use rune::{Color, Cursor, El, ScrollSpec, TextStyle, col, el, row};

use crate::hw::{DiskDevice, GpuDevice, NetDevice};
use crate::state::{ActivityApp, PerfDevice};
use crate::sys::{format_bytes, format_rate, format_uptime};
use crate::ui::charts;

pub fn view(s: &ActivityApp, t: Theme) -> El {
    let canvas_bg = if t.dark {
        Color::srgba(0x0E0E_10FF)
    } else {
        Color::WHITE
    };

    let body = match &s.perf_device {
        PerfDevice::Cpu => cpu_pane(s, t),
        PerfDevice::Memory => memory_pane(s, t),
        PerfDevice::Gpu(id) => {
            if let Some(g) = s.hw.gpus.iter().find(|g| &g.id == id) {
                gpu_pane(s, g, t)
            } else {
                cpu_pane(s, t)
            }
        }
        PerfDevice::Disk(name) => {
            if let Some(d) = s.hw.disks.iter().find(|d| &d.name == name) {
                disk_pane(s, d, t)
            } else {
                cpu_pane(s, t)
            }
        }
        PerfDevice::Net(name) => {
            if let Some(n) = s.hw.nets.iter().find(|n| &n.name == name) {
                net_pane(s, n, t)
            } else {
                cpu_pane(s, t)
            }
        }
    };

    col()
        .key("perf-canvas")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .fill(canvas_bg)
        .px(26.0)
        .py(22.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(body)
}

// ── CPU ──────────────────────────────────────────────────────────────────────

fn cpu_pane(s: &ActivityApp, t: Theme) -> El {
    let snap = &s.snapshot;
    let cpu = &s.hw.cpu;

    let toggle = mode_toggle(
        "Overall",
        "Logical Cores",
        !s.cpu_per_core,
        |s| {
            s.cpu_per_core = false;
            s.dirty = true;
        },
        |s| {
            s.cpu_per_core = true;
            s.dirty = true;
        },
        t,
    );

    let header = pane_header("CPU", &cpu.model, Some(toggle), t);

    let visual = if s.cpu_per_core && !s.hw_history.per_core.is_empty() {
        logical_cores_grid(s, t)
    } else {
        oscilloscope_panel(
            "CPU UTILIZATION",
            &format!(
                "User {:.1}%   System {:.1}%   Idle {:.1}%",
                snap.cpu_user_pct, snap.cpu_sys_pct, snap.cpu_idle_pct
            ),
            charts::stacked_area_chart(
                &s.history.cpu_sys,
                &s.history.cpu_user,
                t.red,
                t.blue,
                100.0,
                t,
            ),
            224.0,
            t,
        )
    };

    let speed_str = if cpu.cur_ghz > 0.1 {
        format!("{:.2} GHz", cpu.cur_ghz)
    } else if snap.freq_ghz > 0.1 {
        format!("{:.2} GHz", snap.freq_ghz)
    } else {
        "—".into()
    };

    let kpis = kpi_strip(
        vec![
            ("UTILIZATION", format!("{:.1}%", snap.cpu_total_pct), Some(t.blue)),
            ("CLOCK SPEED", speed_str, None),
            (
                "CORES / THREADS",
                format!("{}C / {}T", cpu.physical_cores, cpu.logical_cores),
                None,
            ),
            ("UPTIME", format_uptime(snap.uptime_secs), None),
        ],
        t,
    );

    let cache_str = if cpu.l3_cache_kb >= 1024 {
        format!("{} MB", cpu.l3_cache_kb / 1024)
    } else if cpu.l3_cache_kb > 0 {
        format!("{} KB", cpu.l3_cache_kb)
    } else {
        "—".into()
    };
    let max_str = if cpu.max_ghz > 0.1 {
        format!("{:.2} GHz", cpu.max_ghz)
    } else {
        "—".into()
    };

    let specs = spec_table(
        vec![
            ("Processes", format_commas(snap.process_count as u64)),
            ("Threads", format_commas(snap.total_threads as u64)),
            (
                "Load Average",
                format!(
                    "{:.2}  ·  {:.2}  ·  {:.2}",
                    snap.load_avg[0], snap.load_avg[1], snap.load_avg[2]
                ),
            ),
            ("Max Boost Clock", max_str),
            ("L3 Cache", cache_str),
            (
                "Context Switches",
                format!("{} / s", format_commas(cpu.context_switches_ps.round() as u64)),
            ),
            (
                "Interrupts",
                format!("{} / s", format_commas(cpu.interrupts_ps.round() as u64)),
            ),
        ],
        t,
    );

    col()
        .w_full()
        .gap(20.0)
        .child(header)
        .child(visual)
        .child(kpis)
        .child(specs)
}

fn logical_cores_grid(s: &ActivityApp, t: Theme) -> El {
    let n = s.hw_history.per_core.len();
    let cols_per_row = if n > 16 { 6 } else if n > 8 { 4 } else { 2 };
    let well_bg = if t.dark {
        Color::WHITE.alpha(0.025)
    } else {
        Color::srgba(0xF7F7_F9FF)
    };
    let well_border = if t.dark {
        Color::WHITE.alpha(0.065)
    } else {
        Color::BLACK.alpha(0.065)
    };

    let mut grid = col().w_full().gap(8.0);
    let mut i = 0;
    while i < n {
        let mut r = row().w_full().gap(8.0);
        for c in 0..cols_per_row {
            let idx = i + c;
            if idx < n {
                let pct = s.hw.cpu.per_core_pct.get(idx).copied().unwrap_or(0.0);
                let col_tint = if pct >= 85.0 {
                    t.red
                } else if pct >= 60.0 {
                    t.orange
                } else {
                    t.blue
                };
                r = r.child(
                    col()
                        .key(format!("core-tile-{idx}"))
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .h(60.0)
                        .radius(9.0)
                        .continuous_corners()
                        .fill(well_bg)
                        .border(t.hair, well_border)
                        .clip_rounded(9.0)
                        .child(
                            row()
                                .w_full()
                                .h(20.0)
                                .px(8.0)
                                .center_y()
                                .justify_between()
                                .child(label(
                                    format!("#{idx}"),
                                    TextStyle::new(10.0, 500.0).features("tnum"),
                                    t.text3,
                                ))
                                .child(label(
                                    format!("{pct:.0}%"),
                                    TextStyle::new(10.5, 600.0).features("tnum"),
                                    if pct >= 60.0 { col_tint } else { t.text2 },
                                )),
                        )
                        .child(
                            el().w_full()
                                .grow(1.0)
                                .shrink()
                                .min_h(0.0)
                                .px(1.5)
                                .pb(1.5)
                                .child(charts::sparkline_chart(
                                    &s.hw_history.per_core[idx],
                                    Some(100.0),
                                    col_tint,
                                )),
                        ),
                );
            } else {
                r = r.child(el().grow(1.0).shrink().min_w(0.0));
            }
        }
        grid = grid.child(r);
        i += cols_per_row;
    }

    grid
}

// ── Memory ───────────────────────────────────────────────────────────────────

fn memory_pane(s: &ActivityApp, t: Theme) -> El {
    let snap = &s.snapshot;
    let col_m = if snap.mem_pressure_pct >= 82.0 {
        t.red
    } else if snap.mem_pressure_pct >= 62.0 {
        t.orange
    } else {
        t.green
    };

    let header = pane_header(
        "Memory",
        &format!("{} Physical RAM", format_bytes(snap.mem_total)),
        None,
        t,
    );

    let chart = oscilloscope_panel(
        "MEMORY PRESSURE",
        &format!(
            "{} Used   {} Available",
            format_bytes(snap.mem_used),
            format_bytes(snap.mem_available)
        ),
        charts::pressure_area_chart(&s.history.mem_pressure, 100.0, col_m, t),
        214.0,
        t,
    );

    let kpis = kpi_strip(
        vec![
            ("IN USE", format_bytes(snap.mem_used), Some(col_m)),
            ("AVAILABLE", format_bytes(snap.mem_available), None),
            ("CACHED", format_bytes(snap.mem_cached), None),
            ("SWAP USED", format_bytes(snap.swap_used), None),
        ],
        t,
    );

    let total = snap.mem_total.max(1) as f32;
    let bar = stacked_composition_bar(
        "Memory Composition",
        vec![
            ("App Memory", snap.mem_app as f32 / total, t.blue, format_bytes(snap.mem_app)),
            ("Wired / Slab", snap.mem_slab as f32 / total, t.indigo, format_bytes(snap.mem_slab)),
            ("Page Cache", snap.mem_cached as f32 / total, t.teal, format_bytes(snap.mem_cached)),
            (
                "Free",
                snap.mem_available.saturating_sub(snap.mem_cached) as f32 / total,
                if t.dark {
                    Color::WHITE.alpha(0.14)
                } else {
                    Color::BLACK.alpha(0.10)
                },
                format_bytes(snap.mem_available),
            ),
        ],
        t,
    );

    let specs = spec_table(
        vec![
            ("Physical Memory", format_bytes(snap.mem_total)),
            ("App Memory", format_bytes(snap.mem_app)),
            ("Kernel Slab / Wired", format_bytes(snap.mem_slab)),
            ("Buffers", format_bytes(snap.mem_buffers)),
            ("Swap Total", format_bytes(snap.swap_total)),
        ],
        t,
    );

    col()
        .w_full()
        .gap(20.0)
        .child(header)
        .child(chart)
        .child(kpis)
        .child(bar)
        .child(specs)
}

// ── GPU ──────────────────────────────────────────────────────────────────────

fn gpu_pane(s: &ActivityApp, g: &GpuDevice, t: Theme) -> El {
    let hist = s.hw_history.gpu_util.get(&g.id).cloned().unwrap_or_default();

    let temp_pill = g.temp_c.map(|tc| {
        pill_badge(
            format!("{tc:.0} °C"),
            if tc >= 80.0 {
                t.red
            } else if tc >= 68.0 {
                t.orange
            } else {
                t.green
            },
            0.15,
        )
    });

    let header = pane_header(
        &g.name,
        &format!("{}  ·  Driver {}", g.vendor, g.driver),
        temp_pill,
        t,
    );

    let chart = oscilloscope_panel(
        "3D / COMPUTE UTILIZATION",
        &format!(
            "Core {:.0}%   VRAM {} / {}",
            g.util_pct,
            format_bytes(g.vram_used_bytes),
            format_bytes(g.vram_total_bytes)
        ),
        charts::pressure_area_chart(&hist, 100.0, t.indigo, t),
        214.0,
        t,
    );

    let kpis = kpi_strip(
        vec![
            ("UTILIZATION", format!("{:.0}%", g.util_pct), Some(t.indigo)),
            (
                "POWER DRAW",
                g.power_watts
                    .map(|w| format!("{w:.1} W"))
                    .unwrap_or_else(|| "—".into()),
                None,
            ),
            (
                "GRAPHICS CLOCK",
                g.core_clock_mhz
                    .map(|m| format!("{m} MHz"))
                    .unwrap_or_else(|| "—".into()),
                None,
            ),
            (
                "TEMPERATURE",
                g.temp_c
                    .map(|c| format!("{c:.1} °C"))
                    .unwrap_or_else(|| "—".into()),
                None,
            ),
        ],
        t,
    );

    let mut out = col().w_full().gap(20.0).child(header).child(chart).child(kpis);

    if g.vram_total_bytes > 0 {
        let frac = (g.vram_used_bytes as f32 / g.vram_total_bytes as f32).clamp(0.0, 1.0);
        let free = g.vram_total_bytes.saturating_sub(g.vram_used_bytes);
        out = out.child(stacked_composition_bar(
            "Dedicated Video Memory (VRAM)",
            vec![
                ("Allocated", frac, t.indigo, format_bytes(g.vram_used_bytes)),
                (
                    "Free",
                    (1.0 - frac).max(0.0),
                    if t.dark {
                        Color::WHITE.alpha(0.14)
                    } else {
                        Color::BLACK.alpha(0.10)
                    },
                    format_bytes(free),
                ),
            ],
            t,
        ));
    }

    let specs = spec_table(
        vec![
            ("Memory Controller", format!("{:.0}%", g.mem_util_pct)),
            (
                "Memory Clock",
                g.mem_clock_mhz
                    .map(|m| format!("{m} MHz"))
                    .unwrap_or_else(|| "—".into()),
            ),
            (
                "Power Limit",
                g.power_limit_watts
                    .map(|w| format!("{w:.0} W"))
                    .unwrap_or_else(|| "—".into()),
            ),
            (
                "Fan Speed",
                g.fan_pct
                    .map(|p| if p == 0 { "0% (Zero RPM)".into() } else { format!("{p}%") })
                    .unwrap_or_else(|| "—".into()),
            ),
            ("Driver", g.driver.clone()),
        ],
        t,
    );

    out.child(specs)
}

// ── Disk / NVMe ──────────────────────────────────────────────────────────────

fn disk_pane(s: &ActivityApp, d: &DiskDevice, t: Theme) -> El {
    let r = s.hw_history.disk_read.get(&d.name).cloned().unwrap_or_default();
    let w = s.hw_history.disk_write.get(&d.name).cloned().unwrap_or_default();

    let temp_pill = d.temp_c.map(|tc| {
        pill_badge(
            format!("{tc:.0} °C"),
            if tc >= 65.0 {
                t.red
            } else if tc >= 55.0 {
                t.orange
            } else {
                t.green
            },
            0.15,
        )
    });

    let header = pane_header(
        &d.model,
        &format!("{}  ·  /dev/{}  ·  {}", d.transport, d.name, format_bytes(d.capacity_bytes)),
        temp_pill,
        t,
    );

    let chart = oscilloscope_panel(
        "TRANSFER RATE",
        &format!("Read {}   Write {}", format_rate(d.read_rate), format_rate(d.write_rate)),
        charts::dual_rate_chart(&r, &w, t.blue, t.red, t),
        214.0,
        t,
    );

    let kpis = kpi_strip(
        vec![
            ("READ SPEED", format_rate(d.read_rate), Some(t.blue)),
            ("WRITE SPEED", format_rate(d.write_rate), Some(t.red)),
            ("ACTIVE TIME", format!("{:.1}%", d.active_pct), None),
            ("CAPACITY", format_bytes(d.capacity_bytes), None),
        ],
        t,
    );

    let specs = spec_table(
        vec![
            ("Read IOPS", format!("{} / s", format_commas(d.reads_ps.round() as u64))),
            ("Write IOPS", format!("{} / s", format_commas(d.writes_ps.round() as u64))),
            ("Total Data Read", format_bytes(d.read_total)),
            ("Total Data Written", format_bytes(d.write_total)),
        ],
        t,
    );

    col()
        .w_full()
        .gap(20.0)
        .child(header)
        .child(chart)
        .child(kpis)
        .child(specs)
}

// ── Network ──────────────────────────────────────────────────────────────────

fn net_pane(s: &ActivityApp, n: &NetDevice, t: Theme) -> El {
    let rx = s.hw_history.net_rx.get(&n.name).cloned().unwrap_or_default();
    let tx = s.hw_history.net_tx.get(&n.name).cloned().unwrap_or_default();

    let status_pill = pill_badge(
        if n.state == "up" { "Connected" } else { "Idle" },
        if n.state == "up" { t.green } else { t.text3 },
        0.15,
    );

    let header = pane_header(
        &format!("{} ({})", n.kind, n.name),
        &format!(
            "{}{}",
            n.ipv4.as_deref().unwrap_or("No IPv4"),
            n.speed_mbps
                .map(|sp| format!("  ·  {sp} Mbps Link"))
                .unwrap_or_default()
        ),
        Some(status_pill),
        t,
    );

    let chart = oscilloscope_panel(
        "THROUGHPUT",
        &format!("Receive {}   Send {}", format_rate(n.rx_rate), format_rate(n.tx_rate)),
        charts::dual_rate_chart(&rx, &tx, t.blue, t.red, t),
        214.0,
        t,
    );

    let kpis = kpi_strip(
        vec![
            ("RECEIVE", format_rate(n.rx_rate), Some(t.blue)),
            ("SEND", format_rate(n.tx_rate), Some(t.red)),
            ("TOTAL RECEIVED", format_bytes(n.rx_total), None),
            ("TOTAL SENT", format_bytes(n.tx_total), None),
        ],
        t,
    );

    let specs = spec_table(
        vec![
            ("IPv4 Address", n.ipv4.clone().unwrap_or_else(|| "—".into())),
            ("MAC Address", n.mac.clone().unwrap_or_else(|| "—".into())),
            ("Packets Received", format_commas(n.rx_packets)),
            ("Packets Sent", format_commas(n.tx_packets)),
        ],
        t,
    );

    col()
        .w_full()
        .gap(20.0)
        .child(header)
        .child(chart)
        .child(kpis)
        .child(specs)
}

// ── Shared Sculpted Primitives ───────────────────────────────────────────────

fn pane_header(title: &str, subtitle: &str, right: Option<El>, t: Theme) -> El {
    let mut r = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(12.0)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(label_trunc(title, TextStyle::new(22.0, 700.0), t.text))
                .child(label_trunc(subtitle, TextStyle::new(12.5, 400.0), t.text3)),
        );
    if let Some(el_r) = right {
        r = r.child(el_r);
    }
    r
}

fn oscilloscope_panel(title: &str, legend: &str, chart: El, height: f32, t: Theme) -> El {
    let bg = if t.dark {
        Color::srgba(0x1313_16FF)
    } else {
        Color::srgba(0xF7F7_FAFF)
    };
    let border = if t.dark {
        Color::WHITE.alpha(0.075)
    } else {
        Color::BLACK.alpha(0.065)
    };

    col()
        .w_full()
        .h(height)
        .radius(13.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .clip_rounded(13.0)
        .child(
            row()
                .w_full()
                .h(32.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .child(label(title, TextStyle::new(10.5, 600.0), t.text3))
                .child(label(
                    legend,
                    TextStyle::new(11.5, 500.0).features("tnum"),
                    t.text2,
                )),
        )
        .child(
            el().w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .px(2.0)
                .pb(2.0)
                .child(chart),
        )
}

fn kpi_strip(items: Vec<(&'static str, String, Option<Color>)>, t: Theme) -> El {
    let mut r = row().w_full().py(4.0).center_y();
    let total = items.len();
    for (i, (k, v, dot)) in items.into_iter().enumerate() {
        let mut lbl_row = row().center_y().gap(5.0);
        if let Some(c) = dot {
            lbl_row = lbl_row.child(el().size(6.0, 6.0).radius(3.0).fill(c));
        }
        lbl_row = lbl_row.child(label(k, TextStyle::new(10.0, 600.0), t.text3));

        r = r.child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .px(if i == 0 { 2.0 } else { 14.0 })
                .gap(4.0)
                .child(lbl_row)
                .child(label_trunc(
                    v,
                    TextStyle::new(20.0, 600.0).features("tnum"),
                    t.text,
                )),
        );
        if i + 1 < total {
            r = r.child(el().w(t.hair).h(32.0).fill(t.sep_subtle));
        }
    }
    r
}

fn stacked_composition_bar(
    title: &str,
    segments: Vec<(&'static str, f32, Color, String)>,
    t: Theme,
) -> El {
    let mut bar = row()
        .w_full()
        .h(10.0)
        .gap(2.0)
        .radius(5.0)
        .continuous_corners()
        .clip_rounded(5.0);
    for (_, frac, color, _) in &segments {
        bar = bar.child(el().grow((*frac).max(0.01)).h_full().fill(*color));
    }

    let mut legend = row().w_full().gap(18.0).center_y();
    for (name, _, color, val) in segments {
        legend = legend.child(
            row()
                .center_y()
                .gap(6.0)
                .child(el().size(7.0, 7.0).radius(3.5).fill(color))
                .child(label(name, theme::CAPTION, t.text3))
                .child(label(
                    val,
                    TextStyle::new(11.5, 600.0).features("tnum"),
                    t.text2,
                )),
        );
    }

    col()
        .w_full()
        .gap(9.0)
        .child(label(title, TextStyle::new(12.5, 600.0), t.text2))
        .child(bar)
        .child(legend)
}

fn spec_table(items: Vec<(&'static str, String)>, t: Theme) -> El {
    let bg = if t.dark {
        Color::WHITE.alpha(0.026)
    } else {
        Color::srgba(0xF7F7_F9FF)
    };
    let border = if t.dark {
        Color::WHITE.alpha(0.07)
    } else {
        Color::BLACK.alpha(0.06)
    };

    let mut c = col()
        .w_full()
        .radius(12.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .clip_rounded(12.0);

    let total = items.len();
    for (i, (k, v)) in items.into_iter().enumerate() {
        c = c.child(
            row()
                .w_full()
                .h(36.0)
                .px(16.0)
                .gap(12.0)
                .center_y()
                .child(
                    label_trunc(k, theme::SMALL, t.text2)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(label(
                    v,
                    TextStyle::new(12.5, 500.0).features("tnum"),
                    t.text,
                )),
        );
        if i + 1 < total {
            c = c.child(inset_divider(16.0, t));
        }
    }
    c
}

fn mode_toggle(
    a_lbl: &'static str,
    b_lbl: &'static str,
    a_active: bool,
    on_a: fn(&mut ActivityApp),
    on_b: fn(&mut ActivityApp),
    t: Theme,
) -> El {
    let track = if t.dark {
        Color::WHITE.alpha(0.065)
    } else {
        Color::BLACK.alpha(0.055)
    };
    let active_bg = if t.dark {
        Color::WHITE.alpha(0.15)
    } else {
        Color::WHITE
    };

    let make = |k: &'static str, lbl: &'static str, active: bool, cb: fn(&mut ActivityApp)| {
        let mut el_b = row()
            .key(k)
            .h_full()
            .px(11.0)
            .center()
            .radius(5.5)
            .continuous_corners()
            .cursor(Cursor::Pointer)
            .on_press(cb)
            .child(label(
                lbl,
                if active {
                    TextStyle::new(11.5, 600.0)
                } else {
                    TextStyle::new(11.5, 400.0)
                },
                if active { t.text } else { t.text2 },
            ));
        if active {
            el_b = el_b.fill(active_bg);
            if !t.dark {
                el_b = el_b.shadow(1.0, 2.0, Color::BLACK.alpha(0.08));
            }
        } else {
            el_b = el_b.hover(t.hover);
        }
        el_b
    };

    row()
        .h(28.0)
        .px(2.5)
        .py(2.5)
        .gap(2.0)
        .radius(7.5)
        .continuous_corners()
        .fill(track)
        .child(make("cpu-mode-overall", a_lbl, a_active, on_a))
        .child(make("cpu-mode-cores", b_lbl, !a_active, on_b))
}

fn format_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}
