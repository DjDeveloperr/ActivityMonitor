//! Iconic 152pt macOS Activity Monitor 3-panel bottom telemetry dock with live vector graphs.

use cupertino_kit::{Theme, docked_pane, label, label_trunc, theme};
use rune::{Color, El, Side, TextStyle, col, el, row};

use crate::state::{ActivityApp, ChartId, Tab};
use crate::sys::{format_bytes, format_rate, format_uptime};
use crate::ui::charts;

pub const DOCK_H: f32 = 152.0;

pub fn view(s: &ActivityApp, t: Theme) -> El {
    let (left, center, right) = match s.tab {
        Tab::Cpu => cpu_dock(s, t),
        Tab::Memory => memory_dock(s, t),
        Tab::Energy => energy_dock(s, t),
        Tab::Disk => disk_dock(s, t),
        Tab::Network => network_dock(s, t),
    };

    let body = row()
        .key("telemetry-dock")
        .w_full()
        .h(DOCK_H)
        .px(16.0)
        .py(14.0)
        .gap(14.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .h_full()
                .justify_center()
                .child(left),
        )
        .child(v_divider(t))
        .child(el().grow(1.1).shrink().min_w(130.0).h_full().child(center))
        .child(v_divider(t))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .h_full()
                .justify_center()
                .child(right),
        );

    docked_pane(body, Side::Top, false, t.solid_chrome())
}

fn cpu_dock(s: &ActivityApp, t: Theme) -> (El, El, El) {
    let snap = &s.snapshot;
    let left = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_dot(
            "System",
            format!("{:.1}%", snap.cpu_sys_pct),
            t.red,
            t,
        ))
        .child(stat_row_dot(
            "User",
            format!("{:.1}%", snap.cpu_user_pct),
            t.blue,
            t,
        ))
        .child(stat_row_dot(
            "Idle",
            format!("{:.1}%", snap.cpu_idle_pct),
            t.text3,
            t,
        ))
        .child(stat_row_plain(
            "Cores",
            {
                let cpu = &s.hw.cpu;
                let core_str = if cpu.perf_cores > 0 && cpu.eff_cores > 0 {
                    format!("{}P/{}E", cpu.perf_cores, cpu.eff_cores)
                } else {
                    format!("{}", snap.core_count)
                };
                if snap.freq_ghz > 0.1 {
                    format!("{core_str} · {:.2} GHz", snap.freq_ghz)
                } else {
                    core_str
                }
            },
            t,
        ));

    let sample_len = s.history.cpu_sys.len().min(s.history.cpu_user.len());
    let hover_idx = s.hover_index(ChartId::Dock, sample_len);
    let headline = if let Some(hi) = hover_idx {
        let sys_v = s.history.cpu_sys.get(hi).copied().unwrap_or(0.0);
        let user_v = s.history.cpu_user.get(hi).copied().unwrap_or(0.0);
        format!(
            "{} · {:.1}%",
            charts::format_time_ago(hi, sample_len),
            (sys_v + user_v).min(100.0)
        )
    } else {
        format!("{:.1}%", snap.cpu_total_pct)
    };

    let chart = chart_well(
        "CPU LOAD",
        &headline,
        charts::scrub_wrap(
            "dock-cpu-chart",
            ChartId::Dock,
            sample_len,
            charts::stacked_area_chart(
                &s.history.cpu_sys,
                &s.history.cpu_user,
                t.red,
                t.blue,
                100.0,
                hover_idx,
                t,
            ),
        ),
        t,
    );

    let right = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_plain("Threads", format_count(snap.total_threads), t))
        .child(stat_row_plain("Processes", format_count(snap.process_count), t))
        .child(stat_row_plain(
            "Load Avg",
            format!(
                "{:.2} {:.2} {:.2}",
                snap.load_avg[0], snap.load_avg[1], snap.load_avg[2]
            ),
            t,
        ))
        .child(stat_row_plain("Uptime", format_uptime(snap.uptime_secs), t));

    (left, chart, right)
}

fn memory_dock(s: &ActivityApp, t: Theme) -> (El, El, El) {
    let snap = &s.snapshot;
    let pressure_col = if snap.mem_pressure_pct >= 82.0 {
        t.red
    } else if snap.mem_pressure_pct >= 62.0 {
        t.orange
    } else {
        t.green
    };

    let mc = &s.hw.mem_compression;
    let compressed_bytes = mc.compressed_pool_bytes.max(snap.mem_zswap);
    let swap_line = if mc.pagerd_active && snap.swap_total == 0 && mc.dynamic_swap_total_bytes == 0
    {
        "Dynamic".into()
    } else {
        format_bytes(snap.swap_used)
    };

    let left = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_plain("Physical Memory", format_bytes(snap.mem_total), t))
        .child(stat_row_dot("Memory Used", format_bytes(snap.mem_used), pressure_col, t))
        .child(if mc.zswap_enabled || compressed_bytes > 0 {
            stat_row_plain(
                "Compressed",
                if compressed_bytes > 0 {
                    format_bytes(compressed_bytes)
                } else if !mc.compressor.is_empty() {
                    format!("0 B ({})", mc.compressor)
                } else {
                    "0 B".into()
                },
                t,
            )
        } else {
            stat_row_plain("Cached Files", format_bytes(snap.mem_cached), t)
        })
        .child(stat_row_plain("Swap Used", swap_line, t));

    let sample_len = s.history.mem_pressure.len();
    let hover_idx = s.hover_index(ChartId::Dock, sample_len);
    let headline = if let Some(hi) = hover_idx {
        let pct = s.history.mem_pressure.get(hi).copied().unwrap_or(0.0);
        format!("{} · {:.0}%", charts::format_time_ago(hi, sample_len), pct)
    } else {
        format!("{:.0}%", snap.mem_pressure_pct)
    };

    let chart = chart_well(
        "MEMORY PRESSURE",
        &headline,
        charts::scrub_wrap(
            "dock-mem-chart",
            ChartId::Dock,
            sample_len,
            charts::pressure_area_chart(&s.history.mem_pressure, 100.0, pressure_col, hover_idx, t),
        ),
        t,
    );

    let right = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_plain("App Memory", format_bytes(snap.mem_app), t))
        .child(stat_row_plain("Wired / Slab", format_bytes(snap.mem_slab), t))
        .child(stat_row_plain("Buffers", format_bytes(snap.mem_buffers), t))
        .child(stat_row_plain("Available", format_bytes(snap.mem_available), t));

    (left, chart, right)
}

fn energy_dock(s: &ActivityApp, t: Theme) -> (El, El, El) {
    let snap = &s.snapshot;
    let col_energy = if snap.energy_total_impact >= 75.0 {
        t.red
    } else if snap.energy_total_impact >= 48.0 {
        t.orange
    } else {
        t.green
    };

    let total_w = if s.hw.total_power_watts >= 0.1 {
        Some(s.hw.total_power_watts)
    } else {
        snap.power_watts.filter(|&w| w >= 0.1)
    };
    let power_str = total_w
        .map(|w| format!("{w:.1} W"))
        .unwrap_or_else(|| "AC Power".into());
    let bat_str = if let Some(bat) = &s.hw.battery {
        format!("{:.0}% · {}", bat.pct, bat.status)
    } else if let Some(b) = snap.battery_pct {
        format!("{:.0}%{}", b, if snap.on_ac { " · AC" } else { "" })
    } else {
        "Desktop AC".into()
    };
    let temp_str = snap
        .temp_celsius
        .map(|c| format!("{c:.1} °C"))
        .unwrap_or_else(|| "—".into());

    let top_consumer = s
        .processes
        .iter()
        .max_by(|a, b| a.energy_impact.total_cmp(&b.energy_impact))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| "—".into());

    let left = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_dot("Power Draw", power_str, col_energy, t))
        .child(stat_row_plain("Power Source", bat_str, t))
        .child(stat_row_plain("Thermal", temp_str, t))
        .child(stat_row_plain(
            "CPU Clock",
            if snap.freq_ghz > 0.1 {
                format!("{:.2} GHz", snap.freq_ghz)
            } else {
                "—".into()
            },
            t,
        ));

    let chart = if let Some(w) = total_w {
        let sample_len = s.hw_history.total_power.len();
        let hover_idx = s.hover_index(ChartId::Dock, sample_len);
        let headline = if let Some(hi) = hover_idx {
            let hw_w = s.hw_history.total_power.get(hi).copied().unwrap_or(w);
            format!("{} · {hw_w:.1} W", charts::format_time_ago(hi, sample_len))
        } else {
            format!("{w:.1} W")
        };
        let ceil = charts::nice_power_ceiling(&s.hw_history.total_power);
        chart_well(
            "POWER DRAW",
            &headline,
            charts::scrub_wrap(
                "dock-power-chart",
                ChartId::Dock,
                sample_len,
                charts::power_area_chart(
                    &s.hw_history.total_power,
                    ceil,
                    None,
                    col_energy,
                    hover_idx,
                    t,
                ),
            ),
            t,
        )
    } else {
        let sample_len = s.history.energy.len();
        let hover_idx = s.hover_index(ChartId::Dock, sample_len);
        let headline = if let Some(hi) = hover_idx {
            let v = s.history.energy.get(hi).copied().unwrap_or(0.0);
            format!("{} · {v:.0}", charts::format_time_ago(hi, sample_len))
        } else {
            format!("{:.0}", snap.energy_total_impact)
        };
        chart_well(
            "ENERGY IMPACT",
            &headline,
            charts::scrub_wrap(
                "dock-energy-chart",
                ChartId::Dock,
                sample_len,
                charts::pressure_area_chart(&s.history.energy, 100.0, col_energy, hover_idx, t),
            ),
            t,
        )
    };

    let right = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_plain("Top Consumer", top_consumer, t))
        .child(stat_row_plain(
            "Active CPU",
            format!("{:.1}%", snap.cpu_total_pct),
            t,
        ))
        .child(stat_row_plain("Processes", format_count(snap.process_count), t))
        .child(stat_row_plain("Uptime", format_uptime(snap.uptime_secs), t));

    (left, chart, right)
}

fn disk_dock(s: &ActivityApp, t: Theme) -> (El, El, El) {
    let snap = &s.snapshot;
    let left = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_dot("Read / s", format_rate(snap.disk_read_rate), t.blue, t))
        .child(stat_row_dot("Write / s", format_rate(snap.disk_write_rate), t.red, t))
        .child(stat_row_plain("Data Read", format_bytes(snap.disk_read_total), t))
        .child(stat_row_plain("Data Written", format_bytes(snap.disk_write_total), t));

    let sample_len = s.history.disk_read.len().min(s.history.disk_write.len());
    let hover_idx = s.hover_index(ChartId::Dock, sample_len);
    let headline = if let Some(hi) = hover_idx {
        let r_bps = s.history.disk_read.get(hi).copied().unwrap_or(0.0).max(0.0) as f64 * 1_048_576.0;
        let w_bps = s.history.disk_write.get(hi).copied().unwrap_or(0.0).max(0.0) as f64 * 1_048_576.0;
        format!(
            "{} · {}",
            charts::format_time_ago(hi, sample_len),
            format_rate(r_bps + w_bps)
        )
    } else {
        format_rate(snap.disk_read_rate + snap.disk_write_rate)
    };

    let chart = chart_well(
        "DISK ACTIVITY",
        &headline,
        charts::scrub_wrap(
            "dock-disk-chart",
            ChartId::Dock,
            sample_len,
            charts::dual_rate_chart(
                &s.history.disk_read,
                &s.history.disk_write,
                t.blue,
                t.red,
                hover_idx,
                t,
            ),
        ),
        t,
    );

    let free = snap.root_fs_total.saturating_sub(snap.root_fs_used);
    let right = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_plain("Reads / s", format!("{:.0}", snap.disk_reads_ps), t))
        .child(stat_row_plain("Writes / s", format!("{:.0}", snap.disk_writes_ps), t))
        .child(stat_row_plain("Volume Used", format_bytes(snap.root_fs_used), t))
        .child(stat_row_plain("Volume Free", format_bytes(free), t));

    (left, chart, right)
}

fn network_dock(s: &ActivityApp, t: Theme) -> (El, El, El) {
    let snap = &s.snapshot;
    let left = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_dot("Received / s", format_rate(snap.net_rx_rate), t.blue, t))
        .child(stat_row_dot("Sent / s", format_rate(snap.net_tx_rate), t.red, t))
        .child(stat_row_plain("Data Received", format_bytes(snap.net_rx_total), t))
        .child(stat_row_plain("Data Sent", format_bytes(snap.net_tx_total), t));

    let sample_len = s.history.net_rx.len().min(s.history.net_tx.len());
    let hover_idx = s.hover_index(ChartId::Dock, sample_len);
    let headline = if let Some(hi) = hover_idx {
        let rx_bps = s.history.net_rx.get(hi).copied().unwrap_or(0.0).max(0.0) as f64 * 1_048_576.0;
        let tx_bps = s.history.net_tx.get(hi).copied().unwrap_or(0.0).max(0.0) as f64 * 1_048_576.0;
        format!(
            "{} · {}",
            charts::format_time_ago(hi, sample_len),
            format_rate(rx_bps + tx_bps)
        )
    } else {
        format_rate(snap.net_rx_rate + snap.net_tx_rate)
    };

    let chart = chart_well(
        "NETWORK",
        &headline,
        charts::scrub_wrap(
            "dock-net-chart",
            ChartId::Dock,
            sample_len,
            charts::dual_rate_chart(
                &s.history.net_rx,
                &s.history.net_tx,
                t.blue,
                t.red,
                hover_idx,
                t,
            ),
        ),
        t,
    );

    let right = col()
        .w_full()
        .gap(8.0)
        .child(stat_row_plain("Interface", snap.primary_iface.clone(), t))
        .child(stat_row_plain("Packets In", format_count(snap.net_rx_packets as usize), t))
        .child(stat_row_plain("Packets Out", format_count(snap.net_tx_packets as usize), t))
        .child(stat_row_plain(
            "Open Sockets",
            format_count(
                s.processes
                    .iter()
                    .map(|p| p.open_sockets as usize)
                    .sum(),
            ),
            t,
        ));

    (left, chart, right)
}

fn chart_well(title: &str, headline: &str, chart: El, t: Theme) -> El {
    let well_bg = if t.dark {
        Color::BLACK.alpha(0.32)
    } else {
        Color::WHITE.alpha(0.75)
    };
    let well_border = if t.dark {
        Color::WHITE.alpha(0.08)
    } else {
        Color::BLACK.alpha(0.07)
    };

    col()
        .w_full()
        .h_full()
        .radius(10.0)
        .continuous_corners()
        .fill(well_bg)
        .border(t.hair, well_border)
        .clip_rounded(10.0)
        .child(
            row()
                .w_full()
                .h(26.0)
                .px(11.0)
                .center_y()
                .justify_between()
                .child(label(title, theme::SECTION_LABEL, t.text3))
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
                .px(4.0)
                .pb(4.0)
                .child(chart),
        )
}

fn stat_row_dot(name: &str, value: String, dot: Color, t: Theme) -> El {
    row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(el().size(7.0, 7.0).radius(3.5).fill(dot))
        .child(
            label_trunc(name, theme::SMALL, t.text2)
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(label(
            value,
            TextStyle::new(12.0, 600.0).features("tnum"),
            t.text,
        ))
}

fn stat_row_plain(name: &str, value: String, t: Theme) -> El {
    row()
        .w_full()
        .center_y()
        .gap(8.0)
        .child(
            label_trunc(name, theme::SMALL, t.text2)
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
        .child(label(
            value,
            TextStyle::new(12.0, 500.0).features("tnum"),
            t.text,
        ))
}

fn v_divider(t: Theme) -> El {
    el().w(t.hair).h_full().fill(t.sep_subtle)
}

fn format_count(n: usize) -> String {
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
