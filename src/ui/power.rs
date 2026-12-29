//! Apple-crafted Power & Thermals page: Hero Power Draw oscilloscope with rolling avg/peak &
//! power delivery, Thermal Profile + Top Energy Consumers, conditional PWM fan control, and
//! subsystem-grouped Thermal Sensors.

use cupertino_kit::{
    Theme, ic, icons, inset_divider, label, label_trunc, label_wrap, pill_badge, theme,
};
use rune::{Color, Cursor, El, ScrollSpec, TextStyle, col, el, row};

use crate::hw::{
    BatteryDetails, FanChannel, FanMode, HardwareSnapshot, PowerCategory, PowerRail,
    ThermalCategory, ThermalSensor, additive_power_rails, normalized_additive_power,
};
use crate::state::{ActivityApp, ChartId};
use crate::sys::{ProcessInfo, ProcessKind, format_rate};
use crate::ui::charts;

pub fn view(s: &ActivityApp, t: Theme) -> El {
    let canvas_bg = if t.dark {
        Color::srgba(0x0E0E_10FF)
    } else {
        Color::srgba(0xF5F5_F7FF)
    };
    let hw = &s.hw;

    let soc_peak = hw
        .thermals
        .iter()
        .filter(|x| matches!(x.category, ThermalCategory::Cpu | ThermalCategory::Gpu))
        .map(|x| x.temp_c)
        .fold(0.0f32, f32::max);
    let max_temp = if soc_peak > 1.0 {
        soc_peak
    } else {
        hw.thermals
            .iter()
            .map(|x| x.temp_c)
            .fold(0.0f32, f32::max)
    };
    let (thermal_state, thermal_col) = match hw.thermal_pressure {
        Some(0) => ("Thermal: Nominal", t.green),
        Some(1) => ("Thermal: Moderate", t.orange),
        Some(2) => ("Thermal: Heavy", t.orange),
        Some(_) => ("Thermal: Critical", t.red),
        None if max_temp >= 85.0 => ("Thermal: Elevated", t.red),
        None if max_temp >= 70.0 => ("Thermal: Warm", t.orange),
        None => ("Thermal: Nominal", t.green),
    };

    // ── Editorial Header ─────────────────────────────────────────────────────
    let mut subtitle_parts = Vec::new();
    if let Some(bat) = &hw.battery {
        if bat.on_ac {
            if let Some(lim) = bat.ac_limit_watts {
                subtitle_parts.push(format!("{lim:.0} W Power Adapter"));
            } else {
                subtitle_parts.push("Power Adapter".into());
            }
        } else {
            subtitle_parts.push("Battery Power".into());
        }
    } else {
        let additive = additive_power_rails(&hw.power_rails).len();
        if additive > 0 {
            subtitle_parts.push(format!(
                "{additive} power {}",
                if additive == 1 { "domain" } else { "domains" }
            ));
        }
    }
    if !hw.thermals.is_empty() {
        subtitle_parts.push(format!(
            "{} thermal {}",
            hw.thermals.len(),
            if hw.thermals.len() == 1 {
                "sensor"
            } else {
                "sensors"
            }
        ));
    }
    if !hw.fans.is_empty() {
        subtitle_parts.push(format!(
            "{} cooling {}",
            hw.fans.len(),
            if hw.fans.len() == 1 {
                "channel"
            } else {
                "channels"
            }
        ));
    } else {
        subtitle_parts.push("Passive cooling".into());
    }

    let source_pill = if let Some(bat) = &hw.battery {
        let text = if bat.on_ac {
            format!("{:.0}% · {}", bat.pct, bat.status)
        } else if let Some(mins) = bat.time_to_empty_mins {
            format!("{:.0}% · {} left", bat.pct, format_duration_mins(mins))
        } else {
            format!("{:.0}% · On Battery", bat.pct)
        };
        pill_badge(text, if bat.on_ac { t.green } else { t.blue }, 0.15)
    } else {
        pill_badge("Desktop AC", t.text2, 0.12)
    };

    let header = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(
            col()
                .gap(3.0)
                .child(label("Power & Thermals", TextStyle::new(22.0, 700.0), t.text))
                .child(label(
                    subtitle_parts.join("  ·  "),
                    TextStyle::new(12.5, 400.0),
                    t.text3,
                )),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(source_pill)
                .child(pill_badge(thermal_state, thermal_col, 0.15)),
        );

    let mut inner = col()
        .w_full()
        .px(26.0)
        .pt(22.0)
        .pb(26.0)
        .gap(18.0)
        .child(header)
        .child(power_draw_hero(s, max_temp, t));

    // ── Second Row: Thermal Profile + Top Energy Consumers ───────────────────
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

    let has_thermal_graph = cpu_peak > 1.0
        || gpu_peak > 1.0
        || s.hw_history.cpu_temp.iter().any(|&v| v > 1.0)
        || s.hw_history.gpu_temp.iter().any(|&v| v > 1.0);

    let top_energy = top_energy_processes(&s.processes, 5);

    if has_thermal_graph || !top_energy.is_empty() {
        let mut mid = row().w_full().gap(16.0);
        if has_thermal_graph {
            mid = mid.child(thermal_profile_card(s, cpu_peak, gpu_peak, t));
        }
        if !top_energy.is_empty() {
            mid = mid.child(top_energy_card(s, &top_energy, t));
        }
        inner = inner.child(mid);
    }

    // ── Cooling & Fan Control (omitted cleanly on fanless Macs) ──────────────
    if !hw.fans.is_empty() {
        inner = inner.child(fans_section(&hw.fans, t));
    }

    // ── Organized Grouped Thermal Sensors ────────────────────────────────────
    if !hw.thermals.is_empty() {
        inner = inner.child(thermal_groups_grid(&hw.thermals, t));
    }

    col()
        .key("power-scroll")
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

// ── Featured Apple-Grade Power Draw Hero Card ────────────────────────────────

fn power_draw_hero(s: &ActivityApp, max_temp: f32, t: Theme) -> El {
    let hw = &s.hw;
    let total_w = hw.total_power_watts;
    let is_laptop = hw.battery.is_some();

    let (power_col, load_label) = if is_laptop {
        if total_w >= 18.0 {
            (t.red, "Peak Load")
        } else if total_w >= 9.0 {
            (t.orange, "Active Load")
        } else if total_w >= 4.0 {
            (t.blue, "Balanced")
        } else {
            (t.green, "Low Power")
        }
    } else if total_w >= 240.0 {
        (t.red, "Peak Load")
    } else if total_w >= 130.0 {
        (t.orange, "Active Load")
    } else {
        (t.green, "Efficient")
    };

    // Rolling window stats from live history (ignoring initial zero samples).
    let valid: Vec<f32> = s
        .hw_history
        .total_power
        .iter()
        .copied()
        .filter(|&v| v >= 0.05)
        .collect();
    let avg_w = if !valid.is_empty() {
        valid.iter().sum::<f32>() / valid.len() as f32
    } else {
        total_w
    };
    let peak_w = valid
        .iter()
        .copied()
        .fold(total_w, f32::max);
    let min_w = valid
        .iter()
        .copied()
        .fold(if total_w > 0.0 { total_w } else { 0.0 }, f32::min);

    let (bg, border) = card_surface(t);

    // Left hero watt readout
    let power_kicker = if hw.rapl_restricted && hw.battery.is_none() {
        "MEASURED POWER DRAW"
    } else {
        "SYSTEM POWER DRAW"
    };
    let hero_left = col()
        .gap(5.0)
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(label(
                    power_kicker,
                    TextStyle::new(10.5, 600.0),
                    t.text3,
                ))
                .child(if total_w >= 0.2 {
                    pill_badge(load_label, power_col, 0.14)
                } else {
                    el()
                }),
        )
        .child(
            row()
                .center_y()
                .gap(6.0)
                .child(label(
                    if total_w >= 0.1 {
                        format!("{total_w:.1}")
                    } else {
                        "—".into()
                    },
                    TextStyle::new(36.0, 700.0).features("tnum"),
                    t.text,
                ))
                .child(
                    el().pt(10.0).child(label(
                        if total_w >= 0.1 { "W" } else { "" },
                        TextStyle::new(16.0, 500.0),
                        t.text2,
                    )),
                ),
        );

    // Right compact live stats (Avg, Peak, Context stat — all 3-line aligned)
    let ceiling = charts::nice_power_ceiling(&s.hw_history.total_power);
    let context_stat = if let Some(bat) = &hw.battery {
        if bat.on_ac {
            if let Some(ac_w) = bat.ac_input_watts {
                let sub = bat
                    .ac_limit_watts
                    .map(|lim| format!("of {lim:.0} W adapter"))
                    .unwrap_or_else(|| "USB-C / AC".into());
                mini_hero_stat("AC INPUT", format!("{ac_w:.1} W"), Some(sub), t.text, t)
            } else {
                mini_hero_stat(
                    "SOC TEMP",
                    format!("{max_temp:.1} °C"),
                    Some(short_thermal_label(hw.thermal_pressure, max_temp).into()),
                    temp_color(max_temp, t),
                    t,
                )
            }
        } else if let Some(mins) = bat.time_to_empty_mins {
            mini_hero_stat(
                "EST. RUNTIME",
                format_duration_mins(mins),
                Some(format!("{:.0}% remaining", bat.pct)),
                t.blue,
                t,
            )
        } else {
            mini_hero_stat(
                "BATTERY",
                format!("{:.0}%", bat.pct),
                Some(bat.status.clone()),
                t.blue,
                t,
            )
        }
    } else {
        mini_hero_stat(
            "SOC TEMP",
            if max_temp > 1.0 {
                format!("{max_temp:.1} °C")
            } else {
                "—".into()
            },
            Some(short_thermal_label(hw.thermal_pressure, max_temp).into()),
            temp_color(max_temp, t),
            t,
        )
    };

    let peak_sub = if peak_w >= 0.1 {
        Some(format!("Scale {ceiling:.0} W"))
    } else {
        Some("Live window".into())
    };
    let avg_sub = if min_w >= 0.1 {
        Some(format!("Min {min_w:.1} W"))
    } else {
        Some("Live window".into())
    };

    let hero_right = row()
        .center_y()
        .gap(22.0)
        .child(mini_hero_stat(
            "60S AVERAGE",
            if avg_w >= 0.1 {
                format!("{avg_w:.1} W")
            } else {
                "—".into()
            },
            avg_sub,
            t.text,
            t,
        ))
        .child(el().w(t.hair).h(36.0).fill(t.sep_subtle))
        .child(mini_hero_stat(
            "60S PEAK",
            if peak_w >= 0.1 {
                format!("{peak_w:.1} W")
            } else {
                "—".into()
            },
            peak_sub,
            power_col,
            t,
        ))
        .child(el().w(t.hair).h(36.0).fill(t.sep_subtle))
        .child(context_stat);

    let top_row = row()
        .w_full()
        .px(20.0)
        .pt(18.0)
        .pb(14.0)
        .center_y()
        .justify_between()
        .child(hero_left)
        .child(hero_right);

    let mut card = col()
        .key("power-hero-card")
        .w_full()
        .radius(16.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .clip_rounded(16.0)
        .child(top_row);

    let additive = additive_power_rails(&hw.power_rails);
    let can_stack = additive.len() >= 2
        && additive
            .iter()
            .filter(|r| s.hw_history.power_rails.contains_key(&r.name))
            .count()
            >= 2;
    let show_stacked = can_stack && s.power_breakdown_graph;

    // Smooth Edge-to-Edge Power Draw Oscilloscope (stacked per-component breakdown or total)
    let has_power_graph =
        total_w >= 0.1 || s.hw_history.total_power.iter().any(|&v| v >= 0.1);

    let mut gpu_seen = 0usize;
    let mut stacked_meta: Vec<(&PowerRail, Color, Vec<f32>)> = Vec::new();
    if can_stack {
        for rail in additive.iter().take(5) {
            let col = rail_color(rail, gpu_seen, t);
            if rail.category == PowerCategory::Gpu {
                gpu_seen += 1;
            }
            if let Some(series) = s.hw_history.power_rails.get(&rail.name) {
                stacked_meta.push((rail, col, series.iter().copied().collect()));
            }
        }
    }

    let sample_len = if show_stacked && !stacked_meta.is_empty() {
        stacked_meta
            .iter()
            .map(|(_, _, v)| v.len())
            .min()
            .unwrap_or(0)
    } else {
        s.hw_history.total_power.len()
    };
    let hover_idx = if has_power_graph {
        s.hover_index(ChartId::PowerHero, sample_len)
    } else {
        None
    };

    if has_power_graph {
        let half = ceiling * 0.5;
        let well_bg = if t.dark {
            Color::BLACK.alpha(0.22)
        } else {
            Color::srgba(0xF8F8_FAFF)
        };

        let y_axis_overlay = col()
            .pin(None, Some(6.0), Some(14.0), Some(6.0))
            .justify_between()
            .child(
                row().justify_end().child(label(
                    format!("{ceiling:.0} W"),
                    TextStyle::new(9.5, 500.0).features("tnum"),
                    t.text3,
                )),
            )
            .child(
                row().justify_end().child(label(
                    if half.fract() > 0.05 {
                        format!("{half:.1} W")
                    } else {
                        format!("{half:.0} W")
                    },
                    TextStyle::new(9.5, 500.0).features("tnum"),
                    t.text3,
                )),
            )
            .child(
                row().justify_end().child(label(
                    "0 W",
                    TextStyle::new(9.5, 500.0).features("tnum"),
                    t.text3,
                )),
            );

        let highlight_layer = s.selected_power_rail.as_deref().and_then(|sel| {
            stacked_meta
                .iter()
                .position(|(rail, _, _)| rail.name == sel)
        });

        let chart_el = if show_stacked {
            let layers: Vec<(Vec<f32>, Color)> = stacked_meta
                .iter()
                .map(|(_, col, vals)| (vals.clone(), *col))
                .collect();
            charts::stacked_power_chart(
                layers,
                ceiling,
                if avg_w >= 0.1 { Some(avg_w) } else { None },
                hover_idx,
                highlight_layer,
                t,
            )
        } else {
            charts::power_area_chart(
                &s.hw_history.total_power,
                ceiling,
                if avg_w >= 0.1 { Some(avg_w) } else { None },
                power_col,
                hover_idx,
                t,
            )
        };

        let mut graph_band = el()
            .w_full()
            .h(176.0)
            .fill(well_bg)
            .child(charts::scrub_wrap(
                "power-hero-chart",
                ChartId::PowerHero,
                sample_len,
                chart_el,
            ))
            .child(y_axis_overlay);

        if let Some(hi) = hover_idx {
            let ago_str = charts::format_time_ago(hi, sample_len);
            let stack_sum: f32 = stacked_meta
                .iter()
                .map(|(_, _, vals)| vals.get(hi).copied().unwrap_or(0.0).max(0.0))
                .sum();
            let total_at_hi = s
                .hw_history
                .total_power
                .get(hi)
                .copied()
                .filter(|&w| w >= 0.05)
                .unwrap_or(stack_sum);

            let badge_bg = if t.dark {
                Color::srgba(0x1A1A_1FF2)
            } else {
                Color::srgba(0xFFFF_FFF6)
            };
            let badge_border = if t.dark {
                Color::WHITE.alpha(0.13)
            } else {
                Color::BLACK.alpha(0.11)
            };

            let on_left = hi * 2 >= sample_len;
            let mut scrub_card = col()
                .key(if on_left {
                    "pw-scrub-card-l"
                } else {
                    "pw-scrub-card-r"
                })
                .px(10.0)
                .py(6.0)
                .gap(3.5)
                .radius(9.0)
                .continuous_corners()
                .fill(badge_bg)
                .border(t.hair, badge_border);

            if show_stacked && !stacked_meta.is_empty() {
                scrub_card = scrub_card.child(
                    row()
                        .center_y()
                        .justify_between()
                        .gap(14.0)
                        .child(label(
                            ago_str,
                            TextStyle::new(10.5, 600.0).features("tnum"),
                            t.text3,
                        ))
                        .child(label(
                            format!("{total_at_hi:.1} W"),
                            TextStyle::new(12.5, 700.0).features("tnum"),
                            t.text,
                        )),
                );
                let mut rows_col = col().gap(2.5);
                for (rail, col_r, vals) in &stacked_meta {
                    let w = vals.get(hi).copied().unwrap_or(0.0).max(0.0);
                    rows_col = rows_col.child(
                        row()
                            .center_y()
                            .justify_between()
                            .gap(12.0)
                            .child(
                                row()
                                    .center_y()
                                    .gap(5.5)
                                    .child(el().size(6.0, 6.0).radius(3.0).fill(*col_r))
                                    .child(label(
                                        short_rail_name(&rail.name),
                                        TextStyle::new(10.5, 500.0),
                                        t.text2,
                                    )),
                            )
                            .child(label(
                                format!("{w:.1} W"),
                                TextStyle::new(10.5, 600.0).features("tnum"),
                                t.text,
                            )),
                    );
                }
                scrub_card = scrub_card.child(rows_col);
            } else {
                scrub_card = scrub_card.child(
                    row()
                        .center_y()
                        .gap(7.0)
                        .child(el().size(6.5, 6.5).radius(3.25).fill(power_col))
                        .child(label(
                            format!("{total_at_hi:.1} W"),
                            TextStyle::new(12.0, 700.0).features("tnum"),
                            t.text,
                        ))
                        .child(label("·", TextStyle::new(11.0, 500.0), t.text3))
                        .child(label(
                            ago_str,
                            TextStyle::new(10.5, 500.0).features("tnum"),
                            t.text2,
                        )),
                );
            }

            // Place the floating scrub readout on the side opposite the crosshair and clear of Y-axis.
            let pinned_card = if on_left {
                scrub_card.pin(Some(16.0), Some(10.0), None, None)
            } else {
                scrub_card.pin(None, Some(10.0), Some(56.0), None)
            };
            graph_band = graph_band.child(pinned_card);
        }

        let graph_footer = row()
            .w_full()
            .px(20.0)
            .py(10.0)
            .center_y()
            .justify_between()
            .child(label(
                "60s ago",
                TextStyle::new(10.0, 400.0).features("tnum"),
                t.text3,
            ))
            .child(label(
                format!("— —  Avg {avg_w:.1} W"),
                TextStyle::new(10.0, 500.0).features("tnum"),
                t.text3,
            ))
            .child(if can_stack {
                row()
                    .center_y()
                    .gap(10.0)
                    .child(power_graph_mode_toggle(s.power_breakdown_graph, t))
                    .child(label("Now", TextStyle::new(10.0, 500.0), t.text2))
            } else {
                row().child(label("Now", TextStyle::new(10.0, 500.0), t.text2))
            });

        card = card
            .child(inset_divider(0.0, t))
            .child(graph_band)
            .child(inset_divider(0.0, t))
            .child(graph_footer);
    }

    // Component Breakdown bar & legend (shown whenever >= 2 component rails exist, on BOTH laptops and desktops)
    if additive.len() >= 2 {
        let (norm_map, scrub_time) = if let Some(hi) = hover_idx
            && !stacked_meta.is_empty()
        {
            let mut m = std::collections::HashMap::with_capacity(stacked_meta.len());
            for (rail, _, vals) in &stacked_meta {
                if let Some(&v) = vals.get(hi) {
                    m.insert(rail.name.clone(), v.max(0.0));
                }
            }
            (m, Some(charts::format_time_ago(hi, sample_len)))
        } else {
            (
                normalized_additive_power(hw).into_iter().collect(),
                None,
            )
        };
        card = card
            .child(inset_divider(0.0, t))
            .child(subsystem_breakdown_footer(
                s,
                &additive,
                &norm_map,
                scrub_time.as_deref(),
                t,
            ));
    }
    if let Some(bat) = &hw.battery {
        card = card
            .child(inset_divider(0.0, t))
            .child(battery_delivery_footer(bat, total_w, t));
    }

    if hw.rapl_restricted {
        card = card
            .child(inset_divider(0.0, t))
            .child(row().w_full().px(20.0).py(10.0).child(label_trunc(
                "CPU RAPL counters require read access on /sys/class/powercap/intel-rapl:0/energy_uj.",
                theme::CAPTION,
                t.text3,
            )));
    }

    card
}

fn mini_hero_stat(
    kicker: &str,
    value: String,
    sub: Option<String>,
    val_col: Color,
    t: Theme,
) -> El {
    let mut c = col()
        .gap(2.0)
        .child(label(kicker, TextStyle::new(9.5, 600.0), t.text3))
        .child(label(
            value,
            TextStyle::new(17.5, 600.0).features("tnum"),
            val_col,
        ));
    if let Some(s) = sub {
        c = c.child(label(
            s,
            TextStyle::new(10.5, 400.0).features("tnum"),
            t.text3,
        ));
    }
    c
}

fn power_graph_mode_toggle(breakdown: bool, t: Theme) -> El {
    let seg = |key: &str, text: &str, active: bool| {
        el().key(key)
            .px(7.0)
            .py(2.0)
            .radius(5.0)
            .continuous_corners()
            .fill(if active {
                if t.dark {
                    Color::WHITE.alpha(0.14)
                } else {
                    Color::WHITE
                }
            } else {
                Color::TRANSPARENT
            })
            .cursor(Cursor::Pointer)
            .motion(theme::SNAP)
            .child(label(
                text,
                TextStyle::new(10.0, if active { 600.0 } else { 500.0 }),
                if active { t.text } else { t.text3 },
            ))
    };

    row()
        .p_seg_bg(t)
        .child(
            seg("pw-mode-stack", "Breakdown", breakdown).on_press(|s: &mut ActivityApp| {
                s.power_breakdown_graph = true;
                s.dirty = true;
            }),
        )
        .child(
            seg("pw-mode-total", "Total", !breakdown).on_press(|s: &mut ActivityApp| {
                s.power_breakdown_graph = false;
                s.dirty = true;
            }),
        )
}

trait SegBgExt {
    fn p_seg_bg(self, t: Theme) -> Self;
}

impl SegBgExt for El {
    fn p_seg_bg(self, t: Theme) -> Self {
        self.px(2.0)
            .py(2.0)
            .gap(1.0)
            .radius(6.5)
            .continuous_corners()
            .fill(if t.dark {
                Color::WHITE.alpha(0.06)
            } else {
                Color::BLACK.alpha(0.06)
            })
    }
}

fn subsystem_breakdown_footer(
    s: &ActivityApp,
    rails: &[&PowerRail],
    norm_watts: &std::collections::HashMap<String, f32>,
    scrub_time: Option<&str>,
    t: Theme,
) -> El {
    let hw = &s.hw;
    let watts_of = |r: &PowerRail| norm_watts.get(&r.name).copied().unwrap_or(r.watts);
    let shown: Vec<&PowerRail> = rails.iter().copied().take(5).collect();
    let sum: f32 = shown.iter().map(|r| watts_of(r)).sum::<f32>().max(0.1);
    let selected = s.selected_power_rail.as_deref();

    let mut bar = row()
        .w_full()
        .h(9.0)
        .gap(2.0)
        .radius(4.5)
        .continuous_corners()
        .clip_rounded(4.5);

    let mut items: Vec<(&PowerRail, Color, f32, f32)> = Vec::with_capacity(shown.len());
    let mut gpu_seen = 0usize;
    for rail in shown {
        let color = rail_color(rail, gpu_seen, t);
        if rail.category == PowerCategory::Gpu {
            gpu_seen += 1;
        }
        let w = watts_of(rail);
        let share = w / sum;
        let dimmed = selected.is_some_and(|sel| sel != rail.name);
        if w > 0.005 || items.is_empty() {
            bar = bar.child(
                el().grow(share.max(0.02))
                    .h_full()
                    .fill(if dimmed { color.alpha(0.28) } else { color }),
            );
        }
        items.push((rail, color, w, share));
    }

    // Balanced 2-column interactive legend grid: click any rail to highlight its band on the
    // stacked Power Draw graph and inspect its live hardware contributors.
    let mut legend_grid = col().w_full().gap(6.0);
    for pair in items.chunks(2) {
        let mut r = row().w_full().gap(16.0).center_y();
        for &(rail, color, w, share) in pair {
            let is_sel = selected == Some(rail.name.as_str());
            let dimmed = selected.is_some() && !is_sel;
            let rail_name = rail.name.clone();
            let sub_hint = rail_live_hint(rail, s);
            let row_bg = if is_sel {
                color.alpha(if t.dark { 0.14 } else { 0.10 })
            } else {
                Color::TRANSPARENT
            };
            let row_border = if is_sel {
                color.alpha(if t.dark { 0.42 } else { 0.34 })
            } else {
                Color::TRANSPARENT
            };

            let name_block = if let Some(hint) = sub_hint {
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(1.0)
                    .child(label_trunc(
                        short_rail_name(&rail.name),
                        TextStyle::new(11.5, if is_sel { 600.0 } else { 500.0 }),
                        if dimmed { t.text3 } else { t.text },
                    ))
                    .child(label_trunc(
                        hint,
                        TextStyle::new(10.0, 400.0).features("tnum"),
                        t.text3,
                    ))
            } else {
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .child(label_trunc(
                        short_rail_name(&rail.name),
                        TextStyle::new(11.5, if is_sel { 600.0 } else { 500.0 }),
                        if dimmed { t.text3 } else { t.text },
                    ))
            };

            r = r.child(
                row()
                    .key(format!("pw-rail-{}", rail.name))
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .px(8.0)
                    .py(5.0)
                    .radius(8.0)
                    .continuous_corners()
                    .fill(row_bg)
                    .border(t.hair, row_border)
                    .hover(if is_sel { row_bg } else { t.hover })
                    .cursor(Cursor::Pointer)
                    .motion(theme::SNAP)
                    .on_press(move |app: &mut ActivityApp| {
                        if app.selected_power_rail.as_deref() == Some(rail_name.as_str()) {
                            app.selected_power_rail = None;
                        } else {
                            app.selected_power_rail = Some(rail_name.clone());
                            app.power_breakdown_graph = true;
                        }
                        app.dirty = true;
                    })
                    .center_y()
                    .justify_between()
                    .gap(10.0)
                    .child(
                        row()
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .center_y()
                            .gap(7.0)
                            .child(
                                el().size(7.0, 7.0)
                                    .radius(3.5)
                                    .fill(if dimmed { color.alpha(0.35) } else { color }),
                            )
                            .child(name_block),
                    )
                    .child(
                        row()
                            .center_y()
                            .gap(6.0)
                            .child(label(
                                format!("{w:.1} W"),
                                TextStyle::new(11.5, 600.0).features("tnum"),
                                if dimmed { t.text3 } else { t.text },
                            ))
                            .child(label(
                                format!("{:.0}%", share * 100.0),
                                TextStyle::new(11.0, 500.0).features("tnum"),
                                t.text3,
                            )),
                    ),
            );
        }
        if pair.len() == 1 {
            r = r.child(el().grow(1.0).shrink().min_w(0.0));
        }
        legend_grid = legend_grid.child(r);
    }

    let detail_panel = selected.and_then(|sel| {
        items
            .iter()
            .find(|(rail, _, _, _)| rail.name == sel)
            .map(|&(rail, color, w, share)| rail_contributor_drawer(rail, color, w, share, s, hw, t))
    });

    let footer_bg = if t.dark {
        Color::BLACK.alpha(0.14)
    } else {
        Color::srgba(0xFAFA_FCFF)
    };

    let mut out = col()
        .w_full()
        .px(20.0)
        .py(14.0)
        .gap(10.0)
        .fill(footer_bg)
        .child({
            let mut title_row = row().center_y().gap(8.0).child(label(
                "SUBSYSTEM BREAKDOWN",
                TextStyle::new(10.0, 600.0),
                t.text3,
            ));
            if let Some(ago) = scrub_time {
                title_row = title_row.child(pill_badge(ago, t.accent, 0.16).key("pw-brk-ago"));
            } else if selected.is_none() {
                title_row = title_row.child(label(
                    "Click a rail to highlight",
                    TextStyle::new(10.0, 400.0),
                    t.text3,
                ));
            }
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(title_row)
                .child(label(
                    format!("{sum:.1} W combined load"),
                    TextStyle::new(11.0, 500.0).features("tnum"),
                    t.text3,
                ))
        })
        .child(bar)
        .child(legend_grid);

    if let Some(drawer) = detail_panel {
        out = out.child(drawer);
    }
    out
}

fn rail_live_hint(rail: &PowerRail, s: &ActivityApp) -> Option<String> {
    let hw = &s.hw;
    match rail.name.as_str() {
        "Apple SoC" => {
            let mut parts = vec![format!("CPU {:.0}%", s.snapshot.cpu_total_pct)];
            if let Some(gpu) = hw.gpus.first() {
                parts.push(format!("GPU {:.0}%", gpu.util_pct));
            }
            parts.push("Unified Memory".into());
            Some(parts.join(" · "))
        }
        "Display Backlight" => Some(match hw.display_brightness_pct {
            Some(pct) => format!("Panel brightness {:.0}%", pct),
            None => "LED backlight rail".into(),
        }),
        "Display Panel" => Some("TCON & panel controller".into()),
        "USB-C Ports" => Some("Bus-powered Type-C devices".into()),
        "System & I/O" => Some(system_io_summary_line(hw)),
        _ => None,
    }
}

fn system_io_summary_line(hw: &HardwareSnapshot) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(wifi) = hw.nets.iter().find(|n| n.kind == "Wi-Fi" && n.state == "up") {
        let rate = wifi.rx_rate + wifi.tx_rate;
        if rate >= 1024.0 {
            parts.push(format!("Wi-Fi {}", format_rate(rate)));
        } else {
            parts.push("Wi-Fi Idle".into());
        }
    }
    let disk_rate: f64 = hw.disks.iter().map(|d| d.read_rate + d.write_rate).sum();
    if disk_rate >= 1024.0 {
        parts.push(format!("SSD {}", format_rate(disk_rate)));
    } else if !hw.disks.is_empty() {
        parts.push("SSD Idle".into());
    }
    if hw.audio_active {
        parts.push("Audio Active".into());
    }
    parts.push("Board VR & HID".into());
    parts.join(" · ")
}

fn rail_contributor_drawer(
    rail: &PowerRail,
    color: Color,
    watts: f32,
    share: f32,
    s: &ActivityApp,
    hw: &HardwareSnapshot,
    t: Theme,
) -> El {
    let drawer_bg = if t.dark {
        Color::WHITE.alpha(0.035)
    } else {
        Color::BLACK.alpha(0.025)
    };
    let drawer_border = color.alpha(if t.dark { 0.28 } else { 0.22 });

    let mut chips: Vec<(&str, String)> = Vec::new();
    let note: String;

    match rail.name.as_str() {
        "System & I/O" => {
            if let Some(wifi) = hw.nets.iter().find(|n| n.kind == "Wi-Fi") {
                let rate = wifi.rx_rate + wifi.tx_rate;
                let st = if wifi.state != "up" {
                    "Off".into()
                } else if rate >= 1024.0 {
                    format!("Active · {}", format_rate(rate))
                } else {
                    "Connected · Idle".into()
                };
                chips.push(("Wi-Fi / Radio", st));
            }
            if let Some(disk) = hw.disks.first() {
                let rate = disk.read_rate + disk.write_rate;
                let temp = disk
                    .temp_c
                    .map(|c| format!(" · {c:.0}°C"))
                    .unwrap_or_default();
                let st = if rate >= 1024.0 {
                    format!("{}{}", format_rate(rate), temp)
                } else {
                    format!("Idle{temp}")
                };
                chips.push(("NVMe Storage", st));
            }
            chips.push((
                "USB-C Ports",
                if hw.usb_c_power_watts >= 0.05 {
                    format!("{:.2} W active", hw.usb_c_power_watts)
                } else {
                    "0.0 W (no bus draw)".into()
                },
            ));
            chips.push((
                "Audio & HID",
                if hw.audio_active {
                    "Audio playing · Trackpad/KB".into()
                } else {
                    "Audio idle · Trackpad/KB".into()
                },
            ));
            note = "Apple SMC meters non-SoC/display board rails as one combined PPBUS residual (Wi-Fi/BT, NVMe, USB-C controllers, audio amps, HID, and regulator losses).".into();
        }
        "Apple SoC" => {
            chips.push((
                "CPU Load",
                format!("{:.1}% · {:.2} GHz", s.snapshot.cpu_total_pct, hw.cpu.cur_ghz),
            ));
            if let Some(gpu) = hw.gpus.first() {
                let clk = gpu
                    .core_clock_mhz
                    .map(|m| format!(" · {m} MHz"))
                    .unwrap_or_default();
                chips.push(("GPU Load", format!("{:.0}%{clk}", gpu.util_pct)));
            }
            let used_gb = s.snapshot.mem_used as f64 / 1_073_741_824.0;
            let total_gb = s.snapshot.mem_total as f64 / 1_073_741_824.0;
            chips.push(("Unified Memory", format!("{used_gb:.1} / {total_gb:.1} GB")));
            note = "Master PMIC rail (SMC PPMC) powering CPU P/E clusters, integrated GPU, unified LPDDR memory, and media engines.".into();
        }
        "Display Backlight" => {
            if let Some(pct) = hw.display_brightness_pct {
                chips.push(("Brightness", format!("{pct:.0}%")));
            }
            chips.push(("Share of Draw", format!("{:.0}% ({watts:.1} W)", share * 100.0)));
            note = "Panel LED backlight rail (SMC PBwo). Reducing display brightness directly lowers this band.".into();
        }
        "Display Panel" => {
            chips.push(("Panel Draw", format!("{watts:.2} W")));
            chips.push(("Share of Draw", format!("{:.0}%", share * 100.0)));
            note = "Display timing controller (TCON) and active pixel driver electronics (SMC PDCP).".into();
        }
        _ => {
            chips.push(("Live Draw", format!("{watts:.2} W")));
            chips.push(("Share", format!("{:.0}%", share * 100.0)));
            chips.push(("Sensor", rail.source.clone()));
            note = "Highlighted on the Power Draw oscilloscope. Click again to show all bands equally.".into();
        }
    }

    let mut chip_row = row().w_full().gap(10.0);
    for (k, v) in chips {
        chip_row = chip_row.child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(label(k, TextStyle::new(9.5, 600.0), t.text3))
                .child(label_trunc(
                    v,
                    TextStyle::new(11.0, 500.0).features("tnum"),
                    t.text,
                )),
        );
    }

    col()
        .key(format!("pw-rail-detail-{}", rail.name))
        .w_full()
        .px(12.0)
        .py(10.0)
        .gap(8.0)
        .radius(10.0)
        .continuous_corners()
        .fill(drawer_bg)
        .border(t.hair, drawer_border)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    row()
                        .center_y()
                        .gap(6.0)
                        .child(el().size(7.0, 7.0).radius(3.5).fill(color))
                        .child(label(
                            format!(
                                "{} · {:.2} W ({:.0}%)",
                                short_rail_name(&rail.name),
                                watts,
                                share * 100.0
                            ),
                            TextStyle::new(11.0, 600.0).features("tnum"),
                            t.text,
                        )),
                )
                .child(
                    el().key("pw-rail-clear")
                        .px(6.0)
                        .py(2.0)
                        .radius(5.0)
                        .hover(t.hover)
                        .cursor(Cursor::Pointer)
                        .on_press(|app: &mut ActivityApp| {
                            app.selected_power_rail = None;
                            app.dirty = true;
                        })
                        .child(label("Clear", TextStyle::new(10.0, 500.0), t.text3)),
                ),
        )
        .child(chip_row)
        .child(label_wrap(note, TextStyle::new(10.0, 400.0), t.text3))
}

fn battery_delivery_footer(bat: &BatteryDetails, total_w: f32, t: Theme) -> El {
    let footer_bg = if t.dark {
        Color::BLACK.alpha(0.14)
    } else {
        Color::srgba(0xFAFA_FCFF)
    };
    let track_bg = if t.dark {
        Color::WHITE.alpha(0.09)
    } else {
        Color::BLACK.alpha(0.08)
    };

    let bat_col = if bat.pct <= 15.0 {
        t.red
    } else if bat.pct <= 30.0 {
        t.orange
    } else {
        t.green
    };
    let bat_frac = (bat.pct / 100.0).clamp(0.04, 1.0);

    // Col 1: Battery Charge & Energy
    let capacity_sub = match (bat.energy_now_wh, bat.energy_full_wh) {
        (Some(now), Some(full)) => format!("{now:.1} / {full:.1} Wh · {}", bat.status),
        _ => bat.status.clone(),
    };
    let col_bat = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(5.0)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(label("BATTERY CHARGE", TextStyle::new(9.5, 600.0), t.text3))
                .child(label(
                    format!("{:.0}%", bat.pct),
                    TextStyle::new(12.5, 600.0).features("tnum"),
                    t.text,
                )),
        )
        .child(
            row()
                .w_full()
                .h(6.0)
                .radius(3.0)
                .fill(track_bg)
                .clip_rounded(3.0)
                .child(el().grow(bat_frac).h_full().radius(3.0).fill(bat_col))
                .child(el().grow((1.0 - bat_frac).max(0.001)).h_full()),
        )
        .child(label_trunc(
            capacity_sub,
            TextStyle::new(11.0, 400.0).features("tnum"),
            t.text3,
        ));

    // Col 2: Power Delivery / Flow
    let (pd_title, pd_val, pd_sub) = if bat.on_ac {
        let val = match (bat.ac_input_watts, bat.ac_limit_watts) {
            (Some(in_w), Some(lim)) => format!("{in_w:.1} W / {lim:.0} W"),
            (Some(in_w), None) => format!("{in_w:.1} W"),
            (None, Some(lim)) => format!("{lim:.0} W Adapter"),
            (None, None) => "AC Connected".into(),
        };
        let sub = if bat.status.eq_ignore_ascii_case("Charging") {
            match (bat.power_watts, bat.time_to_full_mins) {
                (Some(cw), Some(m)) if cw > 0.2 => {
                    format!("Charging +{cw:.1} W · {} to full", format_duration_mins(m))
                }
                (Some(cw), None) if cw > 0.2 => format!("Charging +{cw:.1} W"),
                (_, Some(m)) => format!("{} until full", format_duration_mins(m)),
                _ => "Charging battery".into(),
            }
        } else if total_w > 0.1 {
            format!("System drawing {total_w:.1} W on AC")
        } else {
            "Battery maintained on AC".into()
        };
        ("POWER DELIVERY", val, sub)
    } else {
        let draw = bat.power_watts.filter(|&w| w > 0.1).unwrap_or(total_w);
        let val = if draw > 0.1 {
            format!("−{draw:.1} W")
        } else {
            "Discharging".into()
        };
        let sub = bat
            .time_to_empty_mins
            .map(|m| format!("Est. {} remaining at current draw", format_duration_mins(m)))
            .unwrap_or_else(|| "Running on battery power".into());
        ("BATTERY DRAIN", val, sub)
    };
    let col_pd = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(3.0)
        .child(label(pd_title, TextStyle::new(9.5, 600.0), t.text3))
        .child(label(
            pd_val,
            TextStyle::new(13.5, 600.0).features("tnum"),
            t.text,
        ))
        .child(label_trunc(
            pd_sub,
            TextStyle::new(11.0, 400.0).features("tnum"),
            t.text3,
        ));

    // Col 3: Pack Health & Diagnostics
    let health_val = bat
        .health_pct
        .map(|h| format!("{h:.0}% Capacity"))
        .unwrap_or_else(|| "Normal".into());
    let mut diag = Vec::new();
    if let Some(c) = bat.cycles {
        diag.push(format!("{c} cycles"));
    }
    if let Some(v) = bat.voltage_v {
        diag.push(format!("{v:.2} V"));
    }
    let col_health = col()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .gap(3.0)
        .child(label("BATTERY HEALTH", TextStyle::new(9.5, 600.0), t.text3))
        .child(label(
            health_val,
            TextStyle::new(13.5, 600.0).features("tnum"),
            t.text,
        ))
        .child(label_trunc(
            if diag.is_empty() {
                bat.name.clone()
            } else {
                diag.join(" · ")
            },
            TextStyle::new(11.0, 400.0).features("tnum"),
            t.text3,
        ));

    row()
        .w_full()
        .px(20.0)
        .py(14.0)
        .gap(20.0)
        .center_y()
        .fill(footer_bg)
        .child(col_bat)
        .child(el().w(t.hair).h(36.0).fill(t.sep_subtle))
        .child(col_pd)
        .child(el().w(t.hair).h(36.0).fill(t.sep_subtle))
        .child(col_health)
}

// ── Thermal Profile + Top Energy Consumers ───────────────────────────────────

fn thermal_profile_card(s: &ActivityApp, cpu_peak: f32, gpu_peak: f32, t: Theme) -> El {
    let (bg, border) = card_surface(t);
    let well_bg = if t.dark {
        Color::BLACK.alpha(0.22)
    } else {
        Color::srgba(0xF8F8_FAFF)
    };

    let sample_len = s.hw_history.cpu_temp.len().min(s.hw_history.gpu_temp.len());
    let hover_idx = s.hover_index(ChartId::ThermalProfile, sample_len);

    let (disp_cpu, disp_gpu) = if let Some(hi) = hover_idx {
        (
            s.hw_history.cpu_temp.get(hi).copied().unwrap_or(cpu_peak),
            s.hw_history.gpu_temp.get(hi).copied().unwrap_or(gpu_peak),
        )
    } else {
        (cpu_peak, gpu_peak)
    };

    let mut legend = row()
        .key(if hover_idx.is_some() {
            "therm-legend-scrub"
        } else {
            "therm-legend-live"
        })
        .center_y()
        .gap(10.0);
    if let Some(hi) = hover_idx {
        legend = legend.child(
            pill_badge(charts::format_time_ago(hi, sample_len), t.accent, 0.16)
                .key("therm-scrub-ago"),
        );
    }
    if disp_cpu > 1.0 {
        legend = legend.child(
            row()
                .center_y()
                .gap(5.0)
                .child(el().size(6.5, 6.5).radius(3.25).fill(t.orange))
                .child(label(
                    format!("CPU {disp_cpu:.0}°C"),
                    TextStyle::new(11.5, 600.0).features("tnum"),
                    if hover_idx.is_some() { t.text } else { t.text2 },
                )),
        );
    }
    if disp_gpu > 1.0 {
        legend = legend.child(
            row()
                .center_y()
                .gap(5.0)
                .child(el().size(6.5, 6.5).radius(3.25).fill(t.indigo))
                .child(label(
                    format!("GPU {disp_gpu:.0}°C"),
                    TextStyle::new(11.5, 600.0).features("tnum"),
                    if hover_idx.is_some() { t.text } else { t.text2 },
                )),
        );
    }

    let y_axis = col()
        .w(30.0)
        .h_full()
        .py(4.0)
        .justify_between()
        .child(row().w_full().justify_end().child(label(
            "100°",
            TextStyle::new(9.5, 500.0).features("tnum"),
            t.text3,
        )))
        .child(row().w_full().justify_end().child(label(
            "60°",
            TextStyle::new(9.5, 500.0).features("tnum"),
            t.text3,
        )))
        .child(row().w_full().justify_end().child(label(
            "20°",
            TextStyle::new(9.5, 500.0).features("tnum"),
            t.text3,
        )));

    col()
        .key("thermal-profile-card")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(16.0)
        .py(16.0)
        .gap(12.0)
        .radius(14.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(label("THERMAL PROFILE", TextStyle::new(10.5, 600.0), t.text3))
                .child(legend),
        )
        .child(
            row()
                .w_full()
                .h(184.0)
                .px(8.0)
                .py(6.0)
                .gap(6.0)
                .radius(10.0)
                .continuous_corners()
                .fill(well_bg)
                .border(t.hair, t.sep_subtle)
                .child(
                    el().grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .h_full()
                        .child(charts::scrub_wrap(
                            "thermal-profile-chart",
                            ChartId::ThermalProfile,
                            sample_len,
                            charts::dual_temp_chart(
                                &s.hw_history.cpu_temp,
                                &s.hw_history.gpu_temp,
                                t.orange,
                                t.indigo,
                                hover_idx,
                                t,
                            ),
                        )),
                )
                .child(y_axis),
        )
}

fn top_energy_processes(procs: &[ProcessInfo], limit: usize) -> Vec<&ProcessInfo> {
    let mut ranked: Vec<&ProcessInfo> = procs
        .iter()
        .filter(|p| p.energy_impact > 0.05 || p.cpu_pct > 0.1)
        .collect();
    ranked.sort_by(|a, b| b.energy_impact.total_cmp(&a.energy_impact));
    ranked.truncate(limit);
    ranked
}

fn top_energy_card(s: &ActivityApp, procs: &[&ProcessInfo], t: Theme) -> El {
    let (bg, border) = card_surface(t);
    let track_bg = if t.dark {
        Color::WHITE.alpha(0.075)
    } else {
        Color::BLACK.alpha(0.065)
    };
    let max_impact = procs
        .first()
        .map(|p| p.energy_impact.max(10.0))
        .unwrap_or(10.0);
    let total_impact: f32 = s.processes.iter().map(|p| p.energy_impact).sum();

    // Compute rail wattage (Apple SoC / CPU Package) for proportional ~W attribution hints.
    let compute_watts: Option<f32> = normalized_additive_power(&s.hw)
        .into_iter()
        .find(|(name, _)| name == "Apple SoC" || name == "CPU Package")
        .map(|(_, w)| w)
        .filter(|&w| w >= 0.2);

    // Dominant hardware power consumer pill (e.g. "Top: Display Backlight · 47%").
    let top_hw_pill = {
        let norm = normalized_additive_power(&s.hw);
        let sum: f32 = norm.iter().map(|(_, w)| *w).sum();
        if sum >= 0.2 {
            norm.into_iter()
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(name, w)| {
                    let pct = (w / sum * 100.0).round();
                    pill_badge(
                        format!("Top: {} · {pct:.0}%", short_rail_name(&name)),
                        t.orange,
                        0.14,
                    )
                })
        } else {
            None
        }
    };

    let mut list = col().w_full().gap(3.0);
    for (rank, p) in procs.iter().enumerate() {
        let pid = p.pid;
        let frac = (p.energy_impact / max_impact).clamp(0.04, 1.0);
        let bar_col = if p.energy_impact >= 35.0 {
            t.red
        } else if p.energy_impact >= 12.0 {
            t.orange
        } else {
            t.green
        };
        let (sym, tint) = match p.kind {
            ProcessKind::App => (&icons::APP_WINDOW, t.blue),
            ProcessKind::Terminal => (&icons::TERMINAL, t.indigo),
            ProcessKind::Daemon => (&icons::GEAR_MINI, t.text2),
            ProcessKind::Kernel => (&icons::CPU, t.text3),
        };

        // Honest live reason showing WHY this process is drawing energy.
        let mut drivers: Vec<String> = Vec::new();
        if p.cpu_pct >= 0.2 {
            drivers.push(format!("CPU {:.1}%", p.cpu_pct));
        }
        let io_rate = p.disk_read_rate + p.disk_write_rate;
        if io_rate >= 10_240.0 {
            drivers.push(format!("Disk {}", format_rate(io_rate)));
        }
        if let Some(cw) = compute_watts
            && total_impact >= 1.0
        {
            let est_w = cw * (p.energy_impact / total_impact);
            if est_w >= 0.05 {
                drivers.push(format!("~{est_w:.1} W"));
            }
        }
        if drivers.is_empty() {
            drivers.push(format!("{} threads", p.threads));
        }
        let driver_str = drivers.join(" · ");
        let is_top = rank == 0 && p.energy_impact >= 4.0;
        let row_fill = if is_top {
            bar_col.alpha(if t.dark { 0.08 } else { 0.06 })
        } else {
            Color::TRANSPARENT
        };

        list = list.child(
            row()
                .key(format!("pwr-energy-proc-{pid}"))
                .w_full()
                .py(5.0)
                .px(8.0)
                .gap(9.0)
                .center_y()
                .radius(7.0)
                .continuous_corners()
                .fill(row_fill)
                .hover(t.hover)
                .cursor(Cursor::Pointer)
                .on_press(move |app: &mut ActivityApp| {
                    app.selected_pid = Some(pid);
                    app.inspector_open = true;
                    app.dirty = true;
                })
                .child(
                    el().size(18.0, 18.0)
                        .radius(4.5)
                        .continuous_corners()
                        .center()
                        .fill(tint.alpha(if t.dark { 0.16 } else { 0.11 }))
                        .child(ic(sym, 10.5, tint)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(1.0)
                        .child(label_trunc(
                            &p.name,
                            TextStyle::new(12.0, if is_top { 600.0 } else { 500.0 }),
                            t.text,
                        ))
                        .child(label_trunc(
                            driver_str,
                            TextStyle::new(10.0, 400.0).features("tnum"),
                            t.text3,
                        )),
                )
                .child(
                    row()
                        .w(62.0)
                        .h(5.0)
                        .radius(2.5)
                        .fill(track_bg)
                        .clip_rounded(2.5)
                        .child(el().grow(frac).h_full().radius(2.5).fill(bar_col))
                        .child(el().grow((1.0 - frac).max(0.001)).h_full()),
                )
                .child(
                    row().w(38.0).justify_end().child(label(
                        format!("{:.1}", p.energy_impact),
                        TextStyle::new(11.5, 600.0).features("tnum"),
                        if is_top { bar_col } else { t.text2 },
                    )),
                ),
        );
    }

    col()
        .key("top-energy-card")
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .px(16.0)
        .py(16.0)
        .gap(10.0)
        .radius(14.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .gap(8.0)
                .child(label(
                    "ENERGY CONSUMERS",
                    TextStyle::new(10.5, 600.0),
                    t.text3,
                ))
                .child(match top_hw_pill {
                    Some(p) => p,
                    None => label("Top active processes", theme::CAPTION, t.text3),
                }),
        )
        .child(list)
}

// ── Cooling & Fan Control ────────────────────────────────────────────────────

fn fans_section(fans: &[FanChannel], t: Theme) -> El {
    let (bg, border) = card_surface(t);

    let hdr = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(label(
            "Cooling & Fan Control",
            TextStyle::new(14.5, 600.0),
            t.text,
        ))
        .child(label("PWM duty & automatic curves", theme::CAPTION, t.text3));

    let mut card = col()
        .key("fans-table")
        .w_full()
        .radius(14.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .clip_rounded(14.0);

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

// ── Organized 2-Column Subsystem Thermal Sensor Grid ─────────────────────────

fn thermal_groups_grid(sensors: &[ThermalSensor], t: Theme) -> El {
    let hdr = row()
        .w_full()
        .center_y()
        .justify_between()
        .child(label("Thermal Sensors", TextStyle::new(14.5, 600.0), t.text))
        .child(label(
            format!("{} active zones by subsystem", sensors.len()),
            theme::CAPTION,
            t.text3,
        ));

    let specs: [(ThermalCategory, &str, Color); 5] = [
        (ThermalCategory::Cpu, "PROCESSOR", t.orange),
        (ThermalCategory::Gpu, "GRAPHICS", t.indigo),
        (ThermalCategory::Storage, "STORAGE", t.teal),
        (ThermalCategory::Power, "POWER & BATTERY", t.blue),
        (ThermalCategory::System, "ENCLOSURE & WIRELESS", t.text2),
    ];

    let mut non_empty: Vec<(ThermalCategory, &str, Color, Vec<&ThermalSensor>)> = Vec::new();
    for (cat, title, accent) in specs {
        let items: Vec<&ThermalSensor> = sensors.iter().filter(|s| s.category == cat).collect();
        if !items.is_empty() {
            non_empty.push((cat, title, accent, items));
        }
    }

    if non_empty.len() <= 1 {
        let mut single = col().w_full().gap(10.0).child(hdr);
        for (cat, title, accent, items) in non_empty {
            single = single.child(thermal_group_card(cat, title, accent, &items, t));
        }
        return single;
    }

    // Balance subsystem cards cleanly into two masonry columns by sensor row count.
    let mut left_col = col().grow(1.0).shrink().min_w(0.0).gap(14.0);
    let mut right_col = col().grow(1.0).shrink().min_w(0.0).gap(14.0);
    let mut left_weight = 0usize;
    let mut right_weight = 0usize;

    for (cat, title, accent, items) in non_empty {
        let weight = items.len() + 2;
        let card = thermal_group_card(cat, title, accent, &items, t);
        if left_weight <= right_weight {
            left_col = left_col.child(card);
            left_weight += weight;
        } else {
            right_col = right_col.child(card);
            right_weight += weight;
        }
    }

    col()
        .w_full()
        .gap(12.0)
        .child(hdr)
        .child(row().w_full().gap(16.0).child(left_col).child(right_col))
}

fn thermal_group_card(
    cat: ThermalCategory,
    title: &str,
    accent: Color,
    items: &[&ThermalSensor],
    t: Theme,
) -> El {
    let (bg, border) = card_surface(t);
    let track_bg = if t.dark {
        Color::WHITE.alpha(0.08)
    } else {
        Color::BLACK.alpha(0.07)
    };

    let peak = items.iter().map(|s| s.temp_c).fold(0.0f32, f32::max);
    let peak_col = if cat == ThermalCategory::Power {
        if peak >= 90.0 {
            t.red
        } else if peak >= 80.0 {
            t.orange
        } else {
            t.green
        }
    } else {
        temp_color(peak, t)
    };

    let group_hdr = row()
        .w_full()
        .h(36.0)
        .px(14.0)
        .center_y()
        .justify_between()
        .child(
            row()
                .center_y()
                .gap(7.0)
                .child(el().size(6.5, 6.5).radius(3.25).fill(accent))
                .child(label(title, TextStyle::new(10.5, 600.0), t.text2)),
        )
        .child(label(
            format!("Peak {peak:.1} °C"),
            TextStyle::new(11.0, 600.0).features("tnum"),
            peak_col,
        ));

    let mut card = col()
        .key(format!("thermal-group-{title}"))
        .w_full()
        .radius(14.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .clip_rounded(14.0)
        .child(group_hdr)
        .child(inset_divider(0.0, t));

    let total = items.len();
    for (i, s) in items.iter().enumerate() {
        let col_t = if cat == ThermalCategory::Power && s.name.contains("Charger") {
            if s.temp_c >= 95.0 {
                t.red
            } else if s.temp_c >= 82.0 {
                t.orange
            } else {
                t.green
            }
        } else {
            temp_color(s.temp_c, t)
        };
        let max_scale = s.crit_c.unwrap_or(100.0).max(80.0);
        let frac = ((s.temp_c - 15.0) / (max_scale - 15.0)).clamp(0.04, 1.0);
        let source = friendly_chip_name(&s.chip);

        card = card.child(
            row()
                .w_full()
                .h(34.0)
                .px(14.0)
                .gap(10.0)
                .center_y()
                .child(
                    label_trunc(&s.name, TextStyle::new(12.5, 500.0), t.text)
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0),
                )
                .child(label(source, TextStyle::new(10.5, 400.0), t.text3))
                .child(
                    row()
                        .w(60.0)
                        .h(4.5)
                        .radius(2.25)
                        .fill(track_bg)
                        .clip_rounded(2.25)
                        .child(el().grow(frac).h_full().radius(2.25).fill(col_t))
                        .child(el().grow((1.0 - frac).max(0.001)).h_full()),
                )
                .child(
                    row().w(52.0).justify_end().child(label(
                        format!("{:.1}°", s.temp_c),
                        TextStyle::new(12.5, 600.0).features("tnum"),
                        col_t,
                    )),
                ),
        );
        if i + 1 < total {
            card = card.child(inset_divider(14.0, t));
        }
    }

    card
}

// ── Helpers ──────────────────────────────────────────────────────────────────

fn card_surface(t: Theme) -> (Color, Color) {
    if t.dark {
        (Color::srgba(0x1717_1AFF), Color::WHITE.alpha(0.08))
    } else {
        (Color::WHITE, Color::BLACK.alpha(0.07))
    }
}

fn friendly_chip_name(chip: &str) -> &str {
    match chip {
        "macsmc_hwmon" => "SMC",
        "macsmc_battery" => "Battery",
        "apple_pmp" => "SoC PMP",
        "nvme" => "NVMe",
        "k10temp" | "zenpower" => "AMD CPU",
        "coretemp" => "Intel CPU",
        "amdgpu" => "AMD GPU",
        other => other,
    }
}

fn format_duration_mins(mins: u32) -> String {
    let h = mins / 60;
    let m = mins % 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

fn rail_color(r: &PowerRail, gpu_seen: usize, t: Theme) -> Color {
    match r.category {
        PowerCategory::Cpu => t.blue,
        PowerCategory::Gpu => match gpu_seen {
            0 => t.indigo,
            1 => {
                if t.dark {
                    Color::srgba(0xBF5A_F2FF)
                } else {
                    Color::srgba(0xAF52_DEFF)
                }
            }
            _ => t.teal,
        },
        PowerCategory::Memory => t.teal,
        PowerCategory::Display => {
            if r.name.contains("Backlight") {
                t.orange
            } else {
                t.teal
            }
        }
        PowerCategory::System => {
            if r.name.contains("USB-C") {
                if t.dark {
                    Color::srgba(0xBF5A_F2FF)
                } else {
                    Color::srgba(0xAF52_DEFF)
                }
            } else {
                t.green
            }
        }
    }
}

fn short_rail_name(name: &str) -> &str {
    name.strip_prefix("NVIDIA GeForce ")
        .or_else(|| name.strip_prefix("AMD Radeon "))
        .unwrap_or(name)
}

fn short_thermal_label(pressure: Option<u32>, max_temp: f32) -> &'static str {
    match pressure {
        Some(0) => "Nominal",
        Some(1) => "Moderate",
        Some(2) => "Heavy",
        Some(_) => "Critical",
        None if max_temp >= 85.0 => "Elevated",
        None if max_temp >= 70.0 => "Warm",
        None => "Nominal",
    }
}

fn temp_color(c: f32, t: Theme) -> Color {
    if c >= 85.0 {
        t.red
    } else if c >= 70.0 {
        t.orange
    } else if c >= 52.0 {
        t.blue
    } else {
        t.green
    }
}
