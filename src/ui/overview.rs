//! Sculpted macOS System Overview: Hero circular gauge rings, unified live telemetry strip,
//! and clean borderless Active Applications list.

use cupertino_kit::{Theme, ic, icon_btn, icons, inset_divider, label, label_trunc, pin_fill, theme};
use rune::{Color, Cursor, El, ScrollSpec, TextStyle, col, el, row};

use crate::hw::ThermalCategory;
use crate::state::{ActivityApp, Page, PerfDevice};
use crate::sys::{ProcessInfo, ProcessKind, format_bytes, format_rate};
use crate::ui::charts;

pub fn view(s: &ActivityApp, t: Theme) -> El {
    let canvas_bg = if t.dark {
        Color::srgba(0x0E0E_10FF)
    } else {
        Color::srgba(0xF5F5_F7FF)
    };

    let snap = &s.snapshot;
    let hw = &s.hw;

    // ── Editorial Title Header ───────────────────────────────────────────────
    let has_sel = s.selected_pid.is_some();
    let header = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(
            col()
                .gap(3.0)
                .child(label("Overview", TextStyle::new(22.0, 700.0), t.text))
                .child(label_trunc(
                    format!(
                        "{}  ·  {} Memory  ·  {} Processes",
                        hw.cpu.model,
                        short_gb(snap.mem_total),
                        snap.process_count,
                    ),
                    TextStyle::new(12.5, 400.0).features("tnum"),
                    t.text3,
                )),
        )
        .child(
            row()
                .center_y()
                .gap(4.0)
                .child(
                    icon_btn(
                        "ov-info",
                        &icons::INFO,
                        15.0,
                        if has_sel { t.text2 } else { t.text3 },
                        "Inspect Selected Process (Ctrl+I)",
                        t,
                    )
                    .on_press(|s: &mut ActivityApp| {
                        if s.selected_pid.is_some() {
                            s.inspector_open = true;
                            s.dirty = true;
                        }
                    }),
                )
                .child(
                    icon_btn(
                        "ov-quit",
                        &icons::STOP_OCTAGON,
                        15.0,
                        if has_sel { t.text2 } else { t.text3 },
                        "Quit Selected Process",
                        t,
                    )
                    .on_press(|s: &mut ActivityApp| s.ask_quit_selected()),
                ),
        );

    // ── Hero Circular Gauge Ring Trio (CPU · Memory · GPU) ───────────────────
    let cpu_ghz = if hw.cpu.cur_ghz > 0.1 {
        hw.cpu.cur_ghz
    } else {
        snap.freq_ghz
    };
    let cpu_primary = if hw.cpu.perf_cores > 0 && hw.cpu.eff_cores > 0 {
        format!(
            "{cpu_ghz:.2} GHz · {}P/{}E",
            hw.cpu.perf_cores, hw.cpu.eff_cores
        )
    } else {
        format!("{cpu_ghz:.2} GHz · {:.2}", snap.load_avg[0])
    };
    let cpu_ring = hero_gauge_cell(
        "ov-ring-cpu",
        "Processor",
        "TOTAL",
        format!("{:.0}%", snap.cpu_total_pct),
        cpu_primary,
        format!("User {:.0}% · Sys {:.0}%", snap.cpu_user_pct, snap.cpu_sys_pct),
        charts::gauge_ring(snap.cpu_user_pct, snap.cpu_sys_pct, t.blue, t.red, 7.5, t),
        t,
    )
    .on_press(|s: &mut ActivityApp| s.open_perf_device(PerfDevice::Cpu));

    let mem_col = if snap.mem_pressure_pct >= 82.0 {
        t.red
    } else if snap.mem_pressure_pct >= 62.0 {
        t.orange
    } else {
        t.green
    };
    let mc = &hw.mem_compression;
    let mem_secondary = if mc.compressed_pool_bytes > 0 {
        format!(
            "Comp {} · Swap {}",
            format_bytes(mc.compressed_pool_bytes),
            format_bytes(snap.swap_used)
        )
    } else if mc.pagerd_active && snap.swap_used == 0 {
        "zswap · Dynamic".into()
    } else {
        format!("Swap {}", format_bytes(snap.swap_used))
    };

    let mem_ring = hero_gauge_cell(
        "ov-ring-mem",
        "Memory",
        "USED",
        format!("{:.0}%", snap.mem_pressure_pct),
        short_gb_pair(snap.mem_used, snap.mem_total),
        mem_secondary,
        charts::gauge_ring(snap.mem_pressure_pct, 0.0, mem_col, mem_col, 7.5, t),
        t,
    )
    .on_press(|s: &mut ActivityApp| s.open_perf_device(PerfDevice::Memory));

    let gpu_ring = if let Some(g) = hw.gpus.first() {
        let gid = g.id.clone();
        let detail_1 = if g.vram_total_bytes > 0 {
            short_gb_pair(g.vram_used_bytes, g.vram_total_bytes)
        } else {
            g.driver.clone()
        };
        let gpu_label = short_gpu_compact(&g.name);
        let detail_2 = match g.temp_c {
            Some(tc) => format!("{gpu_label} · {tc:.0}°C"),
            None => gpu_label.to_owned(),
        };
        let util_label = if g.util_pct > 0.05 && g.util_pct < 10.0 {
            format!("{:.1}%", g.util_pct)
        } else {
            format!("{:.0}%", g.util_pct)
        };
        hero_gauge_cell(
            "ov-ring-gpu",
            "Graphics",
            "UTIL",
            util_label,
            detail_1,
            detail_2,
            charts::gauge_ring(g.util_pct, 0.0, t.indigo, t.indigo, 7.5, t),
            t,
        )
        .on_press(move |s: &mut ActivityApp| s.open_perf_device(PerfDevice::Gpu(gid.clone())))
    } else {
        hero_gauge_cell(
            "ov-ring-gpu",
            "Graphics",
            "UTIL",
            "—".into(),
            "Unavailable".into(),
            "No GPU telemetry".into(),
            charts::gauge_ring(0.0, 0.0, t.indigo, t.indigo, 7.5, t),
            t,
        )
    };

    let rings_surface_bg = if t.dark {
        Color::srgba(0x1717_1AFF)
    } else {
        Color::WHITE
    };
    let rings_border = if t.dark {
        Color::WHITE.alpha(0.08)
    } else {
        Color::BLACK.alpha(0.07)
    };

    let hero_panel = col()
        .w_full()
        .radius(14.0)
        .continuous_corners()
        .fill(rings_surface_bg)
        .border(t.hair, rings_border)
        .clip_rounded(14.0)
        .child(
            row()
                .w_full()
                .px(8.0)
                .py(18.0)
                .center_y()
                .child(cpu_ring)
                .child(v_hair(t))
                .child(mem_ring)
                .child(v_hair(t))
                .child(gpu_ring),
        )
        .child(inset_divider(0.0, t))
        .child(unified_telemetry_strip(s, t));

    // ── Active Applications Section (Clean Borderless macOS Table) ───────────
    let fg_section = active_apps_section(s, t);

    let inner = col()
        .w_full()
        .px(26.0)
        .pt(22.0)
        .pb(26.0)
        .gap(22.0)
        .child(header)
        .child(hero_panel)
        .child(fg_section);

    col()
        .key("overview-scroll")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .fill(canvas_bg)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(inner)
}

#[allow(clippy::too_many_arguments)]
fn hero_gauge_cell(
    key: &str,
    title: &str,
    center_sub: &str,
    center_val: String,
    primary_sub: String,
    secondary_sub: String,
    ring_el: El,
    t: Theme,
) -> El {
    let ring_box = el()
        .size(78.0, 78.0)
        .child(ring_el)
        .child(
            pin_fill(col())
                .center()
                .gap(1.0)
                .child(label(
                    center_val,
                    TextStyle::new(18.5, 700.0).features("tnum"),
                    t.text,
                ))
                .child(label(center_sub, TextStyle::new(8.5, 600.0), t.text3)),
        );

    row()
        .key(key)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(10.0)
        .py(4.0)
        .gap(11.0)
        .center_y()
        .radius(10.0)
        .continuous_corners()
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .motion(theme::SNAP)
        .child(ring_box)
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.5)
                .child(label(title, TextStyle::new(14.0, 600.0), t.text))
                .child(label_trunc(
                    primary_sub,
                    TextStyle::new(12.0, 500.0).features("tnum"),
                    t.text2,
                ))
                .child(label_trunc(
                    secondary_sub,
                    TextStyle::new(11.0, 400.0).features("tnum"),
                    t.text3,
                )),
        )
}

fn unified_telemetry_strip(s: &ActivityApp, t: Theme) -> El {
    let snap = &s.snapshot;
    let hw = &s.hw;

    let disk_dev = hw
        .disks
        .first()
        .map(|d| PerfDevice::Disk(d.name.clone()))
        .unwrap_or(PerfDevice::Cpu);
    let net_dev = hw
        .nets
        .first()
        .map(|n| PerfDevice::Net(n.name.clone()))
        .unwrap_or(PerfDevice::Cpu);

    let cpu_temp = hw
        .thermals
        .iter()
        .filter(|x| x.category == ThermalCategory::Cpu)
        .map(|x| x.temp_c)
        .fold(0.0f32, f32::max);
    let gpu_temp = hw
        .thermals
        .iter()
        .filter(|x| x.category == ThermalCategory::Gpu)
        .map(|x| x.temp_c)
        .fold(0.0f32, f32::max);

    let temp_col = if cpu_temp >= 85.0 {
        t.red
    } else if cpu_temp >= 70.0 {
        t.orange
    } else {
        t.green
    };

    let strip_bg = if t.dark {
        Color::BLACK.alpha(0.18)
    } else {
        Color::WHITE.alpha(0.65)
    };

    row()
        .w_full()
        .h(56.0)
        .fill(strip_bg)
        .center_y()
        .child(
            strip_cell(
                "ov-strip-disk",
                t.teal,
                "STORAGE I/O",
                format_rate(snap.disk_read_rate + snap.disk_write_rate),
                format!(
                    "R {} · W {}",
                    format_rate(snap.disk_read_rate),
                    format_rate(snap.disk_write_rate)
                ),
                t,
            )
            .on_press(move |s: &mut ActivityApp| s.open_perf_device(disk_dev.clone())),
        )
        .child(v_hair(t))
        .child(
            strip_cell(
                "ov-strip-net",
                t.blue,
                "NETWORK",
                format_rate(snap.net_rx_rate + snap.net_tx_rate),
                format!(
                    "↓ {} · ↑ {}",
                    format_rate(snap.net_rx_rate),
                    format_rate(snap.net_tx_rate)
                ),
                t,
            )
            .on_press(move |s: &mut ActivityApp| s.open_perf_device(net_dev.clone())),
        )
        .child(v_hair(t))
        .child(
            strip_cell(
                "ov-strip-power",
                t.orange,
                "POWER DRAW",
                if hw.total_power_watts >= 0.2 {
                    format!("{:.1} W", hw.total_power_watts)
                } else {
                    "AC Power".into()
                },
                if let Some(bat) = &hw.battery {
                    if bat.on_ac {
                        format!("AC · {:.0}% {}", bat.pct, bat.status)
                    } else if let Some(mins) = bat.time_to_empty_mins {
                        let h = mins / 60;
                        let m = mins % 60;
                        format!("Battery · {h}h {m:02}m left")
                    } else {
                        format!("Battery · {:.0}%", bat.pct)
                    }
                } else {
                    let doms = hw
                        .power_rails
                        .iter()
                        .filter(|r| {
                            r.name != "Total System Power"
                                && r.name != "AC Input Power"
                                && !r.name.starts_with("Battery ")
                        })
                        .count();
                    if doms == 1 {
                        "1 domain measured".into()
                    } else {
                        format!("{doms} domains measured")
                    }
                },
                t,
            )
            .on_press(|s: &mut ActivityApp| s.select_page(Page::Power)),
        )
        .child(v_hair(t))
        .child(
            strip_cell(
                "ov-strip-therm",
                temp_col,
                "THERMALS",
                if cpu_temp > 1.0 {
                    format!("{cpu_temp:.0} °C")
                } else {
                    "—".into()
                },
                if gpu_temp > 1.0 {
                    format!("CPU · GPU {gpu_temp:.0}°C")
                } else {
                    format!("{} sensors", hw.thermals.len())
                },
                t,
            )
            .on_press(|s: &mut ActivityApp| s.select_page(Page::Power)),
        )
}

fn strip_cell(
    key: &str,
    dot: Color,
    kicker: &str,
    val: String,
    sub: String,
    t: Theme,
) -> El {
    col()
        .key(key)
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h_full()
        .px(13.0)
        .justify_center()
        .gap(2.0)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(4.0)
                .child(
                    row()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .center_y()
                        .gap(5.0)
                        .child(el().size(5.5, 5.5).radius(2.75).fill(dot))
                        .child(
                            label_trunc(kicker, TextStyle::new(9.5, 600.0), t.text3)
                                .grow(1.0)
                                .shrink()
                                .min_w(0.0),
                        ),
                )
                .child(label(
                    val,
                    TextStyle::new(13.0, 600.0).features("tnum"),
                    t.text,
                )),
        )
        .child(label_trunc(
            sub,
            TextStyle::new(11.0, 400.0).features("tnum"),
            t.text3,
        ))
}

fn active_apps_section(s: &ActivityApp, t: Theme) -> El {
    let fg = s.foreground_indices();

    let hdr = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(label(
            "Active Applications",
            TextStyle::new(14.5, 600.0),
            t.text,
        ))
        .child(
            row()
                .key("ov-all-procs")
                .px(8.0)
                .py(4.0)
                .radius(6.0)
                .continuous_corners()
                .center_y()
                .gap(4.0)
                .hover(t.hover)
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut ActivityApp| s.select_page(Page::Processes))
                .child(label(
                    "All Processes",
                    TextStyle::new(12.0, 500.0),
                    t.accent_text,
                ))
                .child(ic(&icons::CHEVRON_RIGHT, 11.5, t.accent_text)),
        );

    let col_hdr = row()
        .w_full()
        .h(26.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .child(
            row()
                .grow(1.0)
                .shrink()
                .min_w(140.0)
                .child(label("Application", theme::CAPTION, t.text3)),
        )
        .child(
            row()
                .w(78.0)
                .justify_end()
                .child(label("% CPU", theme::CAPTION, t.text3)),
        )
        .child(
            row()
                .w(92.0)
                .justify_end()
                .child(label("Memory", theme::CAPTION, t.text3)),
        )
        .child(
            row()
                .w(82.0)
                .child(label("State", theme::CAPTION, t.text3)),
        )
        .child(
            row()
                .w(64.0)
                .justify_end()
                .child(label("PID", theme::CAPTION, t.text3)),
        );

    let card_bg = if t.dark {
        Color::srgba(0x1717_1AFF)
    } else {
        Color::WHITE
    };
    let card_border = if t.dark {
        Color::WHITE.alpha(0.08)
    } else {
        Color::BLACK.alpha(0.07)
    };

    let mut list = col()
        .w_full()
        .px(6.0)
        .py(6.0)
        .gap(2.0)
        .radius(14.0)
        .continuous_corners()
        .fill(card_bg)
        .border(t.hair, card_border)
        .child(col_hdr)
        .child(inset_divider(6.0, t));

    for (i, &idx) in fg.iter().enumerate() {
        let p = &s.processes[idx];
        let selected = s.selected_pid == Some(p.pid);
        list = list.child(app_row(p, i, selected, t));
    }

    col().w_full().gap(10.0).child(hdr).child(list)
}

fn app_row(p: &ProcessInfo, idx: usize, selected: bool, t: Theme) -> El {
    let zebra = if idx % 2 == 1 {
        if t.dark {
            Color::WHITE.alpha(0.022)
        } else {
            Color::BLACK.alpha(0.022)
        }
    } else {
        Color::TRANSPARENT
    };
    let bg = if selected { t.accent } else { zebra };
    let primary = if selected { Color::WHITE } else { t.text };
    let muted = if selected {
        Color::WHITE.alpha(0.84)
    } else {
        t.text2
    };
    let subtle = if selected {
        Color::WHITE.alpha(0.74)
    } else {
        t.text3
    };

    let (sym, tint) = match p.kind {
        ProcessKind::App => (&icons::APP_WINDOW, t.blue),
        ProcessKind::Terminal => (&icons::TERMINAL, t.indigo),
        ProcessKind::Daemon => (&icons::GEAR_MINI, t.text2),
        ProcessKind::Kernel => (&icons::CPU, t.text3),
    };

    let num = TextStyle::new(12.5, 400.0).features("tnum");
    let num_strong = TextStyle::new(12.5, 600.0).features("tnum");
    let pid = p.pid;

    row()
        .key(format!("ov-app-{pid}"))
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(10.0)
        .center_y()
        .radius(7.5)
        .continuous_corners()
        .fill(bg)
        .hover(if selected { bg } else { t.hover })
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut ActivityApp| {
            if s.selected_pid == Some(pid) {
                s.inspector_open = true;
            } else {
                s.selected_pid = Some(pid);
            }
            s.dirty = true;
        })
        .child(
            row()
                .grow(1.0)
                .shrink()
                .min_w(140.0)
                .gap(9.0)
                .center_y()
                .child(
                    el().size(20.0, 20.0)
                        .radius(5.0)
                        .continuous_corners()
                        .center()
                        .fill(if selected {
                            Color::WHITE.alpha(0.20)
                        } else {
                            tint.alpha(if t.dark { 0.16 } else { 0.11 })
                        })
                        .child(ic(sym, 12.0, if selected { Color::WHITE } else { tint })),
                )
                .child({
                    let mut name_col = row()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(7.0)
                        .center_y()
                        .child(label_trunc(
                            &p.name,
                            if selected {
                                theme::BODY_STRONG
                            } else {
                                theme::BODY
                            },
                            primary,
                        ));
                    if let Some(detail) = &p.detail {
                        name_col = name_col.child(
                            label_trunc(detail, theme::CAPTION, subtle)
                                .grow(1.0)
                                .shrink()
                                .min_w(0.0),
                        );
                    }
                    name_col
                }),
        )
        .child(
            row().w(78.0).justify_end().child(label(
                format!("{:.1}", p.cpu_pct),
                if p.cpu_pct >= 15.0 { num_strong } else { num },
                if !selected && p.cpu_pct >= 45.0 {
                    t.orange
                } else if p.cpu_pct >= 1.0 {
                    primary
                } else {
                    muted
                },
            )),
        )
        .child(
            row().w(92.0).justify_end().child(label(
                format_bytes(p.rss_bytes),
                if p.rss_bytes >= 1_000_000_000 {
                    num_strong
                } else {
                    num
                },
                muted,
            )),
        )
        .child(row().w(82.0).child(label(
            p.state_label(),
            theme::SMALL,
            if !selected && p.state == 'R' {
                t.green
            } else {
                muted
            },
        )))
        .child(
            row()
                .w(64.0)
                .justify_end()
                .child(label(pid.to_string(), num, subtle)),
        )
}

fn v_hair(t: Theme) -> El {
    el().w(t.hair).h(34.0).fill(t.sep_subtle)
}

fn short_gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1_073_741_824.0)
}

fn short_gb_pair(used: u64, total: u64) -> String {
    format!(
        "{:.1} / {:.1} GB",
        used as f64 / 1_073_741_824.0,
        total as f64 / 1_073_741_824.0
    )
}

fn short_gpu_compact(name: &str) -> &str {
    let s = name
        .strip_prefix("NVIDIA GeForce ")
        .or_else(|| name.strip_prefix("AMD Radeon "))
        .or_else(|| name.strip_prefix("Apple "))
        .unwrap_or(name);
    s.strip_suffix(" GPU").unwrap_or(s)
}
