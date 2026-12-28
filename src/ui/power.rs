//! Sculpted Power & Thermals page: Editorial power/thermal KPIs, Apple stacked subsystem power bar,
//! silky live trend graphs, tactile PWM fan control, and inset-grouped thermal sensor table.

use cupertino_kit::{Theme, ic, icons, inset_divider, label, label_trunc, pill_badge, theme};
use rune::{Color, Cursor, El, ScrollSpec, TextStyle, col, el, row};

use crate::hw::{FanChannel, FanMode, PowerCategory, PowerRail, ThermalCategory, ThermalSensor};
use crate::state::ActivityApp;
use crate::ui::charts;

pub fn view(s: &ActivityApp, t: Theme) -> El {
    let canvas_bg = if t.dark {
        Color::srgba(0x0E0E_10FF)
    } else {
        Color::WHITE
    };
    let hw = &s.hw;

    let max_temp = hw
        .thermals
        .iter()
        .map(|x| x.temp_c)
        .fold(0.0f32, f32::max);
    let (thermal_state, thermal_col) = if max_temp >= 85.0 {
        ("Elevated", t.red)
    } else if max_temp >= 70.0 {
        ("Warm", t.orange)
    } else {
        ("Nominal", t.green)
    };

    // ── Header ───────────────────────────────────────────────────────────────
    let header = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(
            col()
                .gap(3.0)
                .child(label("Power & Thermals", TextStyle::new(22.0, 700.0), t.text))
                .child(label(
                    format!(
                        "{} power domains  ·  {} sensors  ·  {} cooling {}",
                        hw.power_rails.len(),
                        hw.thermals.len(),
                        hw.fans.len(),
                        if hw.fans.len() == 1 { "channel" } else { "channels" }
                    ),
                    TextStyle::new(12.5, 400.0),
                    t.text3,
                )),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(if let Some(bat) = &hw.battery {
                    pill_badge(
                        format!(
                            "{:.0}% · {}{}",
                            bat.pct,
                            bat.status,
                            bat.health_pct
                                .map(|h| format!(" · Health {h:.0}%"))
                                .unwrap_or_default()
                        ),
                        if bat.on_ac { t.green } else { t.blue },
                        0.15,
                    )
                } else {
                    pill_badge("Desktop AC", t.text2, 0.12)
                })
                .child(pill_badge(thermal_state, thermal_col, 0.15)),
        );

    // ── Unified Subsystem Power Split Panel ──────────────────────────────────
    let power_panel = subsystem_power_panel(s, t);

    // ── Dual Live Oscilloscopes (Power Draw + Thermal Trend) ─────────────────
    let total_w = hw.total_power_watts;
    let power_col = if total_w >= 220.0 {
        t.red
    } else if total_w >= 120.0 {
        t.orange
    } else {
        t.green
    };
    let cpu_peak = hw
        .thermals
        .iter()
        .filter(|x| x.category == ThermalCategory::Cpu)
        .map(|x| x.temp_c)
        .fold(0.0f32, f32::max);
    let gpu_peak = hw
        .thermals
        .iter()
        .filter(|x| x.category == ThermalCategory::Gpu)
        .map(|x| x.temp_c)
        .fold(0.0f32, f32::max);

    let graphs_row = row()
        .w_full()
        .gap(14.0)
        .child(compact_graph_well(
            "POWER DRAW",
            &if total_w >= 0.2 {
                format!("{total_w:.1} W")
            } else {
                "—".into()
            },
            charts::auto_area_chart(&s.hw_history.total_power, 40.0, power_col, t),
            t,
        ))
        .child(compact_graph_well(
            "THERMAL PROFILE",
            &match (cpu_peak > 1.0, gpu_peak > 1.0) {
                (true, true) => format!("CPU {cpu_peak:.0}°C  ·  GPU {gpu_peak:.0}°C"),
                (true, false) => format!("CPU {cpu_peak:.0}°C"),
                _ => "—".into(),
            },
            charts::dual_temp_chart(
                &s.hw_history.cpu_temp,
                &s.hw_history.gpu_temp,
                t.orange,
                t.indigo,
                t,
            ),
            t,
        ));

    // ── Cooling & Fan Control ────────────────────────────────────────────────
    let fans_section = fans_section(&hw.fans, t);

    // ── Thermal Sensors (Clean Inset-Grouped Table) ──────────────────────────
    let thermals_section = thermal_table(&hw.thermals, t);

    col()
        .key("power-scroll")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .fill(canvas_bg)
        .px(26.0)
        .py(22.0)
        .gap(20.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .child(header)
        .child(power_panel)
        .child(graphs_row)
        .child(fans_section)
        .child(thermals_section)
}

// ── Unified Apple-Style Stacked Subsystem Power Bar ──────────────────────────

fn subsystem_power_panel(s: &ActivityApp, t: Theme) -> El {
    let hw = &s.hw;
    let total = hw.total_power_watts;
    let max_temp = hw.thermals.iter().map(|x| x.temp_c).fold(0.0f32, f32::max);

    let bg = if t.dark {
        Color::WHITE.alpha(0.028)
    } else {
        Color::srgba(0xF7F7_F9FF)
    };
    let border = if t.dark {
        Color::WHITE.alpha(0.075)
    } else {
        Color::BLACK.alpha(0.065)
    };

    let kpi_row = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(
            row()
                .center_y()
                .gap(28.0)
                .child(
                    col()
                        .gap(2.0)
                        .child(label("TOTAL SYSTEM POWER", TextStyle::new(10.0, 600.0), t.text3))
                        .child(label(
                            if total >= 0.2 {
                                format!("{total:.1} W")
                            } else {
                                "—".into()
                            },
                            TextStyle::new(26.0, 700.0).features("tnum"),
                            t.text,
                        )),
                )
                .child(el().w(t.hair).h(34.0).fill(t.sep_subtle))
                .child(
                    col()
                        .gap(2.0)
                        .child(label("PEAK TEMPERATURE", TextStyle::new(10.0, 600.0), t.text3))
                        .child(label(
                            if max_temp > 1.0 {
                                format!("{max_temp:.1} °C")
                            } else {
                                "—".into()
                            },
                            TextStyle::new(26.0, 700.0).features("tnum"),
                            temp_color(max_temp, t),
                        )),
                ),
        )
        .child(if let Some(bat) = &hw.battery {
            let mut parts = Vec::new();
            if let (Some(now), Some(full)) = (bat.energy_now_wh, bat.energy_full_wh) {
                parts.push(format!("{now:.1} / {full:.1} Wh"));
            }
            if let Some(c) = bat.cycles {
                parts.push(format!("{c} cycles"));
            }
            if let Some(v) = bat.voltage_v {
                parts.push(format!("{v:.2} V"));
            }
            col()
                .gap(2.0)
                .child(label("BATTERY PACK", TextStyle::new(10.0, 600.0), t.text3))
                .child(label(
                    if parts.is_empty() {
                        format!("{:.0}% {}", bat.pct, bat.status)
                    } else {
                        parts.join(" · ")
                    },
                    TextStyle::new(12.5, 500.0).features("tnum"),
                    t.text2,
                ))
        } else {
            col()
                .gap(2.0)
                .child(label("COOLING", TextStyle::new(10.0, 600.0), t.text3))
                .child(label(
                    if let Some(rpm) = hw.fans.iter().filter_map(|f| f.rpm).max() {
                        format!("{rpm} RPM peak")
                    } else if let Some(pct) = hw.fans.iter().filter_map(|f| f.pwm_pct).max() {
                        format!("{pct}% fan duty")
                    } else {
                        "Passive / Auto".into()
                    },
                    TextStyle::new(13.0, 500.0).features("tnum"),
                    t.text2,
                ))
        });

    let mut panel = col()
        .w_full()
        .px(18.0)
        .py(16.0)
        .gap(14.0)
        .radius(14.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .child(kpi_row);

    if !hw.power_rails.is_empty() {
        let sum: f32 = hw.power_rails.iter().map(|r| r.watts).sum::<f32>().max(0.1);
        let mut bar = row()
            .w_full()
            .h(10.0)
            .gap(2.0)
            .radius(5.0)
            .continuous_corners()
            .clip_rounded(5.0);

        let mut legend = row().w_full().gap(16.0).center_y();
        let mut gpu_seen = 0usize;
        for rail in hw.power_rails.iter().take(4) {
            let color = rail_color(rail, gpu_seen, t);
            if rail.category == PowerCategory::Gpu {
                gpu_seen += 1;
            }
            let w = (rail.watts / sum).max(0.02);
            bar = bar.child(el().grow(w).h_full().fill(color));
            legend = legend.child(
                row()
                    .center_y()
                    .gap(6.0)
                    .child(el().size(7.0, 7.0).radius(3.5).fill(color))
                    .child(label_trunc(
                        short_rail_name(&rail.name),
                        TextStyle::new(11.5, 500.0),
                        t.text2,
                    ))
                    .child(label(
                        format!("{:.1} W", rail.watts),
                        TextStyle::new(11.5, 600.0).features("tnum"),
                        t.text,
                    )),
            );
        }

        panel = panel.child(bar).child(legend);
    }

    if hw.rapl_restricted {
        panel = panel.child(label_trunc(
            "CPU RAPL counters require read access on /sys/class/powercap/intel-rapl:0/energy_uj.",
            theme::CAPTION,
            t.text3,
        ));
    }

    panel
}

fn compact_graph_well(title: &str, headline: &str, chart: El, t: Theme) -> El {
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
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .h(136.0)
        .radius(13.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .clip_rounded(13.0)
        .child(
            row()
                .w_full()
                .h(30.0)
                .px(14.0)
                .center_y()
                .justify_between()
                .child(label(title, TextStyle::new(10.0, 600.0), t.text3))
                .child(label(
                    headline,
                    TextStyle::new(11.5, 600.0).features("tnum"),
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

// ── Cooling & Fan Control ────────────────────────────────────────────────────

fn fans_section(fans: &[FanChannel], t: Theme) -> El {
    let bg = if t.dark {
        Color::WHITE.alpha(0.028)
    } else {
        Color::srgba(0xF7F7_F9FF)
    };
    let border = if t.dark {
        Color::WHITE.alpha(0.075)
    } else {
        Color::BLACK.alpha(0.065)
    };

    let hdr = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(label("Cooling & Fan Control", TextStyle::new(14.5, 600.0), t.text))
        .child(label("PWM duty & automatic curves", theme::CAPTION, t.text3));

    if fans.is_empty() {
        return col()
            .w_full()
            .gap(10.0)
            .child(hdr)
            .child(
                row()
                    .w_full()
                    .px(16.0)
                    .py(14.0)
                    .radius(12.0)
                    .continuous_corners()
                    .fill(bg)
                    .border(t.hair, border)
                    .child(label(
                        "No hardware fan controllers exposed by kernel hwmon drivers.",
                        theme::SMALL,
                        t.text3,
                    )),
            );
    }

    let mut card = col()
        .key("fans-table")
        .w_full()
        .radius(12.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .clip_rounded(12.0);

    let total = fans.len();
    for (i, fan) in fans.iter().enumerate() {
        card = card.child(fan_row(fan, t));
        if i + 1 < total {
            card = card.child(inset_divider(16.0, t));
        }
    }

    col().w_full().gap(10.0).child(hdr).child(card)
}

fn fan_row(fan: &FanChannel, t: Theme) -> El {
    let controllable = fan.pwm_path.is_some();
    let cur_pct = fan.pwm_pct.unwrap_or(50);
    let is_manual = fan.mode == FanMode::Manual;

    let readout = match (fan.rpm, fan.pwm_pct) {
        (Some(rpm), Some(pct)) => format!("{rpm} RPM  ·  {pct}%"),
        (Some(rpm), None) => format!("{rpm} RPM"),
        (None, Some(0)) => "0% (Zero RPM)".into(),
        (None, Some(pct)) => format!("{pct}%"),
        (None, None) => "—".into(),
    };

    let top = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(12.0)
        .child(
            row()
                .center_y()
                .gap(9.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(ic(&icons::GEAR_MINI, 14.5, t.blue))
                .child(label_trunc(&fan.name, TextStyle::new(13.0, 500.0), t.text))
                .child(label(&fan.chip, theme::CAPTION, t.text3)),
        )
        .child(
            row()
                .center_y()
                .gap(10.0)
                .child(if !controllable {
                    pill_badge("Auto", t.text2, 0.12)
                } else if is_manual {
                    pill_badge("Manual", t.orange, 0.16)
                } else {
                    pill_badge("Auto", t.green, 0.16)
                })
                .child(label(
                    readout,
                    TextStyle::new(13.0, 600.0).features("tnum"),
                    t.text,
                )),
        );

    if !controllable {
        return row().w_full().px(16.0).py(11.0).child(top);
    }

    let id_auto = fan.id.clone();
    let id_dec = fan.id.clone();
    let id_inc = fan.id.clone();
    let dec_pct = cur_pct.saturating_sub(10).max(20);
    let inc_pct = (cur_pct + 10).min(100);

    let track_bg = if t.dark {
        Color::WHITE.alpha(0.08)
    } else {
        Color::BLACK.alpha(0.07)
    };
    let bar_frac = (cur_pct as f32 / 100.0).clamp(0.04, 1.0);
    let bar_col = if is_manual { t.orange } else { t.blue };

    let mut controls = row()
        .w_full()
        .center_y()
        .gap(6.0)
        .child(
            row()
                .grow(1.0)
                .shrink()
                .min_w(80.0)
                .h(5.0)
                .radius(2.5)
                .fill(track_bg)
                .clip_rounded(2.5)
                .child(el().grow(bar_frac).h_full().radius(2.5).fill(bar_col))
                .child(el().grow((1.0 - bar_frac).max(0.001)).h_full()),
        )
        .child(
            fan_pill(&format!("fan-auto-{}", fan.id), "Auto", !is_manual, t)
                .on_press(move |s: &mut ActivityApp| s.set_fan(&id_auto, false, cur_pct)),
        )
        .child(
            fan_pill(&format!("fan-dec-{}", fan.id), "−10%", false, t)
                .on_press(move |s: &mut ActivityApp| s.set_fan(&id_dec, true, dec_pct)),
        );

    for (lbl, pct) in [("35%", 35u8), ("55%", 55u8), ("80%", 80u8), ("Max", 100u8)] {
        let id_p = fan.id.clone();
        let active = is_manual && (cur_pct as i32 - pct as i32).abs() <= 4;
        controls = controls.child(
            fan_pill(&format!("fan-p-{}-{pct}", fan.id), lbl, active, t)
                .on_press(move |s: &mut ActivityApp| s.set_fan(&id_p, true, pct)),
        );
    }

    controls = controls.child(
        fan_pill(&format!("fan-inc-{}", fan.id), "+10%", false, t)
            .on_press(move |s: &mut ActivityApp| s.set_fan(&id_inc, true, inc_pct)),
    );

    col()
        .w_full()
        .px(16.0)
        .py(11.0)
        .gap(9.0)
        .child(top)
        .child(controls)
}

fn fan_pill(key: &str, text: &str, active: bool, t: Theme) -> El {
    let bg = if active {
        t.accent
    } else if t.dark {
        Color::WHITE.alpha(0.065)
    } else {
        Color::BLACK.alpha(0.055)
    };
    let ink = if active { Color::WHITE } else { t.text2 };

    row()
        .key(key)
        .h(23.0)
        .px(8.5)
        .center()
        .radius(6.0)
        .continuous_corners()
        .fill(bg)
        .hover(if active { bg } else { t.hover })
        .cursor(Cursor::Pointer)
        .motion(theme::SNAP)
        .child(label(
            text,
            TextStyle::new(11.0, if active { 600.0 } else { 500.0 }).features("tnum"),
            ink,
        ))
}

// ── Inset-Grouped Thermal Sensors Table ──────────────────────────────────────

fn thermal_table(sensors: &[ThermalSensor], t: Theme) -> El {
    let bg = if t.dark {
        Color::WHITE.alpha(0.028)
    } else {
        Color::srgba(0xF7F7_F9FF)
    };
    let border = if t.dark {
        Color::WHITE.alpha(0.075)
    } else {
        Color::BLACK.alpha(0.065)
    };
    let track_bg = if t.dark {
        Color::WHITE.alpha(0.08)
    } else {
        Color::BLACK.alpha(0.07)
    };

    let hdr = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(label("Thermal Sensors", TextStyle::new(14.5, 600.0), t.text))
        .child(label("Hardware die & board zones", theme::CAPTION, t.text3));

    if sensors.is_empty() {
        return col().w_full().gap(10.0).child(hdr).child(
            row()
                .w_full()
                .px(16.0)
                .py(14.0)
                .radius(12.0)
                .fill(bg)
                .border(t.hair, border)
                .child(label("No thermal sensors exposed.", theme::SMALL, t.text3)),
        );
    }

    let mut card = col()
        .key("thermal-table")
        .w_full()
        .radius(12.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .clip_rounded(12.0);

    let total = sensors.len();
    for (i, s) in sensors.iter().enumerate() {
        let col_t = temp_color(s.temp_c, t);
        let max_scale = s.crit_c.unwrap_or(100.0).max(80.0);
        let frac = ((s.temp_c - 15.0) / (max_scale - 15.0)).clamp(0.04, 1.0);
        let meta = match (s.high_c, s.crit_c) {
            (_, Some(c)) => format!("{} · Crit {c:.0}°", s.chip),
            (Some(h), None) => format!("{} · High {h:.0}°", s.chip),
            (None, None) => s.chip.clone(),
        };

        card = card.child(
            row()
                .w_full()
                .h(38.0)
                .px(16.0)
                .gap(14.0)
                .center_y()
                .child(
                    label_trunc(&s.name, TextStyle::new(13.0, 500.0), t.text)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(label(meta, theme::CAPTION, t.text3))
                .child(
                    row()
                        .w(92.0)
                        .h(5.0)
                        .radius(2.5)
                        .fill(track_bg)
                        .clip_rounded(2.5)
                        .child(el().grow(frac).h_full().radius(2.5).fill(col_t))
                        .child(el().grow((1.0 - frac).max(0.001)).h_full()),
                )
                .child(
                    row().w(58.0).justify_end().child(label(
                        format!("{:.1} °C", s.temp_c),
                        TextStyle::new(13.0, 600.0).features("tnum"),
                        col_t,
                    )),
                ),
        );
        if i + 1 < total {
            card = card.child(inset_divider(16.0, t));
        }
    }

    col().w_full().gap(10.0).child(hdr).child(card)
}

fn rail_color(r: &PowerRail, gpu_seen: usize, t: Theme) -> Color {
    match r.category {
        PowerCategory::Cpu => t.blue,
        PowerCategory::Gpu => match gpu_seen {
            0 => t.indigo,
            1 => if t.dark {
                Color::srgba(0xBF5A_F2FF)
            } else {
                Color::srgba(0xAF52_DEFF)
            },
            _ => t.orange,
        },
        PowerCategory::Memory => t.teal,
        PowerCategory::System => t.orange,
    }
}

fn short_rail_name(name: &str) -> &str {
    name.strip_prefix("NVIDIA GeForce ")
        .or_else(|| name.strip_prefix("AMD Radeon "))
        .unwrap_or(name)
}

fn temp_color(temp_c: f32, t: Theme) -> Color {
    if temp_c >= 85.0 {
        t.red
    } else if temp_c >= 70.0 {
        t.orange
    } else {
        t.green
    }
}
