//! Process Inspector (`⌘I`) sheet and Quit / Force Quit confirmation dialog.

use cupertino_kit::{
    Theme, ToastKind, destructive_btn, divider_subtle, ic, icon_btn, icons, inset_divider, label,
    label_trunc, label_wrap, modal_sheet_dismiss, pill_badge, secondary_btn, theme,
};
use rune::{Color, Cursor, El, ScrollSpec, TextStyle, Tx, col, el, row};

use crate::state::ActivityApp;
use crate::sys::{ProcessInfo, format_bytes, format_cpu_time, format_rate};

pub fn inspector_sheet(p: &ProcessInfo, win_h: f32, t: Theme) -> El {
    let pid = p.pid;
    let name_q = p.name.clone();
    let name_fq = p.name.clone();
    let cmd_copy = if p.cmdline.is_empty() {
        p.name.clone()
    } else {
        p.cmdline.clone()
    };

    let header = row()
        .w_full()
        .center_y()
        .justify_between()
        .gap(12.0)
        .child(
            row()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .center_y()
                .gap(10.0)
                .child(
                    el().size(32.0, 32.0)
                        .radius(8.0)
                        .continuous_corners()
                        .center()
                        .fill(t.accent.alpha(if t.dark { 0.22 } else { 0.14 }))
                        .child(ic(&icons::ACTIVITY, 16.0, t.accent_text)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(1.0)
                        .child(label_trunc(&p.name, theme::TITLE2, t.text))
                        .child(label(
                            format!("PID {} · {}", p.pid, p.user),
                            theme::CAPTION,
                            t.text3,
                        )),
                ),
        )
        .child(
            row()
                .center_y()
                .gap(8.0)
                .child(pill_badge(
                    p.state_label(),
                    if p.state == 'R' { t.green } else { t.text2 },
                    0.15,
                ))
                .child(
                    icon_btn("insp-close", &icons::CLOSE, 14.0, t.text2, "Close Inspector", t)
                        .on_press(|s: &mut ActivityApp| {
                            s.inspector_open = false;
                            s.dirty = true;
                        }),
                ),
        );

    let metrics_card = grouped_card(
        "insp-metrics",
        vec![
            kv("CPU Usage", format!("{:.1}%", p.cpu_pct), t),
            kv("CPU Time", format_cpu_time(p.cpu_time_secs), t),
            kv("Threads", p.threads.to_string(), t),
            kv("Parent PID", p.ppid.to_string(), t),
        ],
        t,
    );

    let mem_io_card = grouped_card(
        "insp-mem-io",
        vec![
            kv("Real Memory (RSS)", format_bytes(p.rss_bytes), t),
            kv("Shared Memory", format_bytes(p.shared_bytes), t),
            kv("Virtual Memory", format_bytes(p.virt_bytes), t),
            kv(
                "Disk Read",
                if p.disk_read_rate > 10.0 {
                    format!(
                        "{}  ·  {}",
                        format_bytes(p.disk_read_bytes),
                        format_rate(p.disk_read_rate)
                    )
                } else {
                    format_bytes(p.disk_read_bytes)
                },
                t,
            ),
            kv(
                "Disk Written",
                if p.disk_write_rate > 10.0 {
                    format!(
                        "{}  ·  {}",
                        format_bytes(p.disk_write_bytes),
                        format_rate(p.disk_write_rate)
                    )
                } else {
                    format_bytes(p.disk_write_bytes)
                },
                t,
            ),
            kv(
                "Descriptors",
                format!("{} open files · {} sockets", p.open_fds, p.open_sockets),
                t,
            ),
        ],
        t,
    );

    let cmd_display = if p.cmdline.is_empty() {
        format!("[{}]", p.name)
    } else {
        p.cmdline.clone()
    };
    let cmd_card = grouped_card(
        "insp-cmd",
        vec![
            row()
                .w_full()
                .px(14.0)
                .py(10.0)
                .gap(10.0)
                .center_y()
                .hover(t.hover)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut ActivityApp, tx: &mut Tx| {
                    tx.copy(cmd_copy.clone());
                    s.show_toast("Copied Command Line", ToastKind::Success);
                })
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(3.0)
                        .child(label("Command Line", theme::CAPTION, t.text3))
                        .child(label_wrap(cmd_display, theme::MONO, t.text)),
                )
                .child(ic(&icons::COPY, 13.5, t.text3)),
        ],
        t,
    );

    let actions = row()
        .w_full()
        .pt(4.0)
        .justify_between()
        .center_y()
        .child(
            secondary_btn("insp-done", None, "Close", t).on_press(|s: &mut ActivityApp| {
                s.inspector_open = false;
                s.dirty = true;
            }),
        )
        .child(
            row()
                .gap(8.0)
                .child(
                    secondary_btn("insp-quit", None, "Quit", t).on_press(
                        move |s: &mut ActivityApp| {
                            s.execute_quit(pid, &name_q, false);
                        },
                    ),
                )
                .child(
                    destructive_btn("insp-force-quit", Some(&icons::STOP_OCTAGON), "Force Quit", t)
                        .on_press(move |s: &mut ActivityApp| {
                            s.execute_quit(pid, &name_fq, true);
                        }),
                ),
        );

    let body_max_h = (win_h - 196.0).clamp(180.0, 520.0);
    let mut body = col()
        .key("insp-body-scroll")
        .w_full()
        .max_h(body_max_h)
        .gap(12.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });

    if !p.extra_info.is_empty() {
        let extra_rows: Vec<El> = p
            .extra_info
            .iter()
            .map(|(k, v)| kv(k, v.clone(), t))
            .collect();
        body = body.child(grouped_card("insp-extra", extra_rows, t));
    }

    body = body
        .child(metrics_card)
        .child(mem_io_card)
        .child(cmd_card);

    let content = col()
        .w_full()
        .gap(12.0)
        .child(header)
        .child(divider_subtle(t))
        .child(body)
        .child(divider_subtle(t))
        .child(actions);

    modal_sheet_dismiss("inspector-modal", 490.0, content, t, |s: &mut ActivityApp| {
        s.inspector_open = false;
        s.dirty = true;
    })
}

pub fn quit_confirm_sheet(pid: i32, name: &str, t: Theme) -> El {
    let n1 = name.to_owned();
    let n2 = name.to_owned();

    let content = col()
        .w_full()
        .gap(14.0)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(12.0)
                .child(
                    el().size(38.0, 38.0)
                        .radius(10.0)
                        .continuous_corners()
                        .center()
                        .fill(t.red.alpha(0.16))
                        .child(ic(&icons::STOP_OCTAGON, 20.0, t.red)),
                )
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(2.0)
                        .child(label_trunc(
                            format!("Quit “{name}”?"),
                            theme::HEADLINE,
                            t.text,
                        ))
                        .child(label(format!("Process ID {pid}"), theme::CAPTION, t.text3)),
                ),
        )
        .child(label_wrap(
            "Quit sends SIGTERM so the process can exit cleanly. Force Quit sends SIGKILL immediately and may lose unsaved changes.",
            theme::SMALL,
            t.text2,
        ))
        .child(
            row()
                .w_full()
                .pt(4.0)
                .justify_end()
                .gap(8.0)
                .child(
                    secondary_btn("q-cancel", None, "Cancel", t).on_press(|s: &mut ActivityApp| {
                        s.confirm_quit = None;
                        s.dirty = true;
                    }),
                )
                .child(
                    secondary_btn("q-term", None, "Quit", t).on_press(move |s: &mut ActivityApp| {
                        s.execute_quit(pid, &n1, false);
                    }),
                )
                .child(
                    destructive_btn("q-kill", None, "Force Quit", t).on_press(
                        move |s: &mut ActivityApp| {
                            s.execute_quit(pid, &n2, true);
                        },
                    ),
                ),
        );

    modal_sheet_dismiss("quit-modal", 400.0, content, t, |s: &mut ActivityApp| {
        s.confirm_quit = None;
        s.dirty = true;
    })
}

fn grouped_card(key: &str, rows: Vec<El>, t: Theme) -> El {
    let bg = if t.dark {
        Color::WHITE.alpha(0.045)
    } else {
        Color::BLACK.alpha(0.03)
    };
    let border = if t.dark {
        Color::WHITE.alpha(0.075)
    } else {
        Color::BLACK.alpha(0.065)
    };
    let mut c = col()
        .key(key)
        .w_full()
        .radius(10.0)
        .continuous_corners()
        .fill(bg)
        .border(t.hair, border)
        .clip_rounded(10.0);
    let total = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        c = c.child(r);
        if i + 1 < total {
            c = c.child(inset_divider(14.0, t));
        }
    }
    c
}

fn kv(field: &str, value: String, t: Theme) -> El {
    row()
        .w_full()
        .min_h(34.0)
        .px(14.0)
        .py(7.0)
        .gap(12.0)
        .center_y()
        .child(el().w(128.0).child(label(field, theme::SMALL, t.text2)))
        .child(
            label_trunc(value, TextStyle::new(12.5, 500.0).features("tnum"), t.text)
                .grow(1.0)
                .shrink()
                .min_w(0.0),
        )
}

#[cfg(test)]
mod tests {
    use rune::{Env, Runtime};

    use crate::state::{ActivityApp, Page, PerfDevice, SavedPrefs, Tab};
    use crate::ui;

    #[test]
    fn inspector_modal_blocks_background_hover_and_dismisses_on_outside_click() {
        let app = ActivityApp::new(
            true,
            SavedPrefs::default(),
            Page::Power,
            Tab::Cpu,
            PerfDevice::Cpu,
            false,
            true, // inspector open
        );
        let mut rt = Runtime::new(app, ui::view, (980.0, 760.0), Env::new(true, 1.0));
        rt.frame(0.0);
        assert!(rt.state.inspector_open);

        // Moving pointer over background (both over the dimmed sidebar and over the power chart
        // behind the modal) must NOT trigger background hover or chart scrubbing.
        rt.pointer_move(60.0, 120.0);
        rt.frame(0.0);
        assert_eq!(rt.state.chart_hover, None);

        rt.pointer_move(820.0, 220.0);
        rt.frame(0.0);
        assert_eq!(rt.state.chart_hover, None);

        // Clicking outside the modal card (left dimmed backdrop) must dismiss the inspector.
        rt.pointer_down(40.0, 40.0);
        rt.pointer_up(40.0, 40.0);
        rt.frame(0.0);
        assert!(!rt.state.inspector_open, "outside click must dismiss inspector modal");
    }
}
