//! Full-height macOS Sequoia/Tahoe Liquid Glass navigation sidebar with live inline telemetry.

use cupertino_kit::{Theme, docked_pane, ic, icon_btn, icons, label, label_trunc, theme};
use rune::{Color, Cursor, El, Icon, ScrollSpec, Side, TextStyle, col, el, row};

use crate::hw::ThermalCategory;
use crate::state::{ActivityApp, Page, PerfDevice};
use crate::sys::{format_rate, format_uptime};

pub const SIDEBAR_W: f32 = 228.0;

static APP_PULSE_ICON: Icon = Icon {
    name: "am-app-pulse",
    view: 24.0,
    body: concat!(
        r##"<line x1="2" y1="7" x2="22" y2="7" stroke="#2AD480" stroke-opacity="0.16" stroke-width="0.7"/>"##,
        r##"<line x1="2" y1="12" x2="22" y2="12" stroke="#2AD480" stroke-opacity="0.16" stroke-width="0.7"/>"##,
        r##"<line x1="2" y1="17" x2="22" y2="17" stroke="#2AD480" stroke-opacity="0.16" stroke-width="0.7"/>"##,
        r##"<line x1="7" y1="2" x2="7" y2="22" stroke="#2AD480" stroke-opacity="0.16" stroke-width="0.7"/>"##,
        r##"<line x1="12" y1="2" x2="12" y2="22" stroke="#2AD480" stroke-opacity="0.16" stroke-width="0.7"/>"##,
        r##"<line x1="17" y1="2" x2="17" y2="22" stroke="#2AD480" stroke-opacity="0.16" stroke-width="0.7"/>"##,
        r##"<path d="M 1.5 12.8 L 6.2 12.8 L 8.0 10.4 L 9.8 14.8 L 11.8 5.6 L 14.1 18.2 L 15.8 11.2 L 17.4 12.8 L 22.5 12.8" fill="none" stroke="#32D74B" stroke-opacity="0.45" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round"/>"##,
        r##"<path d="M 1.5 12.8 L 6.2 12.8 L 8.0 10.4 L 9.8 14.8 L 11.8 5.6 L 14.1 18.2 L 15.8 11.2 L 17.4 12.8 L 22.5 12.8" fill="none" stroke="#32D74B" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"##,
        r##"<path d="M 1.5 12.8 L 6.2 12.8 L 8.0 10.4 L 9.8 14.8 L 11.8 5.6 L 14.1 18.2 L 15.8 11.2 L 17.4 12.8 L 22.5 12.8" fill="none" stroke="#96FFD3" stroke-width="0.75" stroke-linecap="round" stroke-linejoin="round"/>"##
    ),
};

pub fn view(s: &ActivityApp, controls: El, t: Theme) -> El {
    let snap = &s.snapshot;
    let hw = &s.hw;

    // ── App Identity Header (compact drag-friendly row under traffic lights) ─
    let header = row()
        .w_full()
        .h(36.0)
        .px(14.0)
        .center_y()
        .window_drag()
        .gap(9.0)
        .child(
            el().size(24.0, 24.0)
                .radius(6.0)
                .continuous_corners()
                .center()
                .fill(Color::srgb(0x282B33))
                .border(1.0, Color::srgb(0x4C505C))
                .child(
                    el().size(20.0, 20.0)
                        .radius(4.5)
                        .continuous_corners()
                        .center()
                        .fill(Color::srgb(0x0B1211))
                        .border(0.75, Color::srgb(0x1F352E))
                        .child(ic(&APP_PULSE_ICON, 18.0, Color::srgb(0x32D74B))),
                ),
        )
        .child(label(
            "Activity Monitor",
            TextStyle::new(13.5, 600.0),
            t.text,
        ));

    // ── Scrollable Navigation Rail ───────────────────────────────────────────
    let mut nav = col()
        .key("am-sidebar-nav")
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .px(10.0)
        .py(4.0)
        .gap(2.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });

    let max_temp = hw
        .thermals
        .iter()
        .filter(|x| matches!(x.category, ThermalCategory::Cpu | ThermalCategory::Gpu))
        .map(|x| x.temp_c)
        .fold(0.0f32, f32::max);
    let power_badge = if hw.total_power_watts >= 1.0 {
        format!("{:.0} W", hw.total_power_watts)
    } else if max_temp > 1.0 {
        format!("{max_temp:.0}°")
    } else {
        String::new()
    };

    nav = nav
        .child(section_hdr("MONITOR", t))
        .child(
            nav_row(
                "nav-overview",
                &icons::ACTIVITY,
                t.blue,
                "Overview",
                format!("{:.0}%", snap.cpu_total_pct),
                s.page == Page::Overview,
                t,
            )
            .on_press(|s: &mut ActivityApp| s.select_page(Page::Overview)),
        )
        .child(
            nav_row(
                "nav-processes",
                &icons::APP_WINDOW,
                t.teal,
                "Processes",
                snap.process_count.to_string(),
                s.page == Page::Processes,
                t,
            )
            .on_press(|s: &mut ActivityApp| s.select_page(Page::Processes)),
        )
        .child(
            nav_row(
                "nav-power",
                &icons::BOLT,
                t.orange,
                "Power & Thermals",
                power_badge,
                s.page == Page::Power,
                t,
            )
            .on_press(|s: &mut ActivityApp| s.select_page(Page::Power)),
        );

    // Hardware Devices Section
    nav = nav.child(el().h(10.0)).child(section_hdr("PERFORMANCE", t));

    // CPU
    nav = nav.child(
        nav_row(
            "nav-dev-cpu",
            &icons::CPU,
            t.blue,
            "CPU",
            format!("{:.1}%", snap.cpu_total_pct),
            s.page == Page::Performance && s.perf_device == PerfDevice::Cpu,
            t,
        )
        .on_press(|s: &mut ActivityApp| s.open_perf_device(PerfDevice::Cpu)),
    );

    // Memory
    let mem_col = if snap.mem_pressure_pct >= 82.0 {
        t.red
    } else if snap.mem_pressure_pct >= 62.0 {
        t.orange
    } else {
        t.green
    };
    nav = nav.child(
        nav_row(
            "nav-dev-mem",
            &icons::MEMORY,
            mem_col,
            "Memory",
            format!("{:.0}%", snap.mem_pressure_pct),
            s.page == Page::Performance && s.perf_device == PerfDevice::Memory,
            t,
        )
        .on_press(|s: &mut ActivityApp| s.open_perf_device(PerfDevice::Memory)),
    );

    // GPUs
    for (idx, g) in hw.gpus.iter().enumerate() {
        let dev = PerfDevice::Gpu(g.id.clone());
        let active = s.page == Page::Performance && s.perf_device == dev;
        let short = short_gpu(&g.name);
        let util_badge = if g.util_pct > 0.0 && g.util_pct < 10.0 {
            format!("{:.1}%", g.util_pct)
        } else {
            format!("{:.0}%", g.util_pct)
        };
        nav = nav.child(
            nav_row(
                &format!("nav-dev-gpu-{idx}"),
                &icons::ACTIVITY,
                t.indigo,
                short,
                util_badge,
                active,
                t,
            )
            .on_press(move |s: &mut ActivityApp| s.open_perf_device(dev.clone())),
        );
    }

    // Storage
    for (idx, d) in hw.disks.iter().enumerate() {
        let dev = PerfDevice::Disk(d.name.clone());
        let active = s.page == Page::Performance && s.perf_device == dev;
        let rate = d.read_rate + d.write_rate;
        let badge = if rate >= 1024.0 {
            format_rate(rate)
        } else {
            format!("{:.0}%", d.active_pct)
        };
        nav = nav.child(
            nav_row(
                &format!("nav-dev-disk-{idx}"),
                &icons::DISK,
                t.teal,
                &d.display_name,
                badge,
                active,
                t,
            )
            .on_press(move |s: &mut ActivityApp| s.open_perf_device(dev.clone())),
        );
    }

    // Network
    for (idx, n) in hw.nets.iter().take(3).enumerate() {
        let dev = PerfDevice::Net(n.name.clone());
        let active = s.page == Page::Performance && s.perf_device == dev;
        let rate = n.rx_rate + n.tx_rate;
        let badge = if rate >= 1024.0 {
            format_rate(rate)
        } else if n.state == "unknown" && (n.ipv4.is_some() || n.rx_total > 0) {
            "active".into()
        } else {
            n.state.clone()
        };
        let net_title = short_net_label(&n.kind, &n.name);
        nav = nav.child(
            nav_row(
                &format!("nav-dev-net-{idx}"),
                &icons::NETWORK,
                t.blue,
                &net_title,
                badge,
                active,
                t,
            )
            .on_press(move |s: &mut ActivityApp| s.open_perf_device(dev.clone())),
        );
    }

    // ── Bottom Status & Theme Footer ─────────────────────────────────────────
    let is_dark = t.dark;
    let footer = row()
        .w_full()
        .h(44.0)
        .px(12.0)
        .center_y()
        .justify_between()
        .border_sides([t.hair, 0.0, 0.0, 0.0], t.sep_subtle)
        .child(
            row()
                .center_y()
                .gap(7.0)
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .child(el().size(6.5, 6.5).radius(3.25).fill(t.green))
                .child(label_trunc(
                    format!("Up {}", format_uptime(snap.uptime_secs)),
                    TextStyle::new(11.5, 500.0).features("tnum"),
                    t.text3,
                )),
        )
        .child(
            icon_btn(
                "sb-theme",
                if is_dark { &icons::SUN } else { &icons::MOON },
                14.0,
                t.text2,
                if is_dark {
                    "Switch to Light Appearance"
                } else {
                    "Switch to Dark Appearance"
                },
                t,
            )
            .on_press(move |s: &mut ActivityApp| s.toggle_appearance(is_dark)),
        );

    let pane = col()
        .key("am-sidebar")
        .w(SIDEBAR_W)
        .h_full()
        .child(controls)
        .child(header)
        .child(nav)
        .child(footer);

    docked_pane(pane, Side::Right, false, t)
}

fn section_hdr(text: &str, t: Theme) -> El {
    row()
        .w_full()
        .px(8.0)
        .pt(4.0)
        .pb(4.0)
        .child(label(
            text,
            TextStyle::new(10.5, 600.0),
            t.text3.alpha(if t.dark { 0.85 } else { 0.9 }),
        ))
}

fn nav_row(
    key: &str,
    sym: &'static Icon,
    tint: Color,
    title: &str,
    metric: String,
    active: bool,
    t: Theme,
) -> El {
    let bg = if active {
        t.accent
    } else {
        Color::TRANSPARENT
    };
    let ink = if active { Color::WHITE } else { t.text };
    let metric_ink = if active {
        Color::WHITE.alpha(0.84)
    } else {
        t.text3
    };
    let icon_col = if active { Color::WHITE } else { tint };

    let mut r = row()
        .key(key)
        .w_full()
        .h(30.0)
        .px(8.0)
        .gap(8.0)
        .center_y()
        .radius(7.0)
        .continuous_corners()
        .fill(bg)
        .hover(if active { bg } else { t.hover })
        .cursor(Cursor::Pointer)
        .role("tab")
        .a11y_selected(active)
        .focusable(true)
        .motion(theme::SNAP)
        .child(ic(sym, 14.5, icon_col))
        .child(
            label_trunc(
                title,
                TextStyle::new(13.0, if active { 600.0 } else { 400.0 }),
                ink,
            )
            .grow(1.0)
            .shrink()
            .min_w(0.0),
        );

    if !metric.is_empty() {
        r = r.child(label(
            metric,
            TextStyle::new(11.0, 500.0).features("tnum"),
            metric_ink,
        ));
    }

    r
}

fn short_gpu(name: &str) -> &str {
    name.strip_prefix("NVIDIA GeForce ")
        .or_else(|| name.strip_prefix("AMD Radeon "))
        .unwrap_or(name)
}

fn short_net_label(kind: &str, iface: &str) -> String {
    if iface.starts_with("tailscale") {
        "Tailscale".into()
    } else if iface.starts_with("wg") {
        format!("WireGuard ({iface})")
    } else if kind == "VPN Tunnel" {
        format!("VPN ({iface})")
    } else {
        format!("{kind} ({iface})")
    }
}
