//! Crisp macOS `NSTableView`-style sortable process table with zebra rows & tabular numerals.

use cupertino_kit::{Theme, divider_subtle, empty_state, flex_col, ic, icons, label, label_trunc, theme};
use rune::{Color, Cursor, El, ScrollSpec, TextStyle, col, el, row};

use crate::state::{ActivityApp, SortCol, Tab};
use crate::sys::{ProcessInfo, ProcessKind, format_bytes, format_cpu_time, format_rate};

struct ColSpec {
    title: &'static str,
    sort: SortCol,
    width: Option<f32>, // None = grow(1.0)
    right: bool,
}

fn columns_for(tab: Tab) -> &'static [ColSpec] {
    match tab {
        Tab::Cpu => &[
            ColSpec { title: "Process Name", sort: SortCol::Name, width: None, right: false },
            ColSpec { title: "% CPU", sort: SortCol::Cpu, width: Some(86.0), right: true },
            ColSpec { title: "CPU Time", sort: SortCol::CpuTime, width: Some(96.0), right: true },
            ColSpec { title: "Threads", sort: SortCol::Threads, width: Some(74.0), right: true },
            ColSpec { title: "User", sort: SortCol::User, width: Some(92.0), right: false },
            ColSpec { title: "PID", sort: SortCol::Pid, width: Some(72.0), right: true },
        ],
        Tab::Memory => &[
            ColSpec { title: "Process Name", sort: SortCol::Name, width: None, right: false },
            ColSpec { title: "Memory", sort: SortCol::Memory, width: Some(96.0), right: true },
            ColSpec { title: "Shared", sort: SortCol::Shared, width: Some(90.0), right: true },
            ColSpec { title: "Threads", sort: SortCol::Threads, width: Some(74.0), right: true },
            ColSpec { title: "User", sort: SortCol::User, width: Some(92.0), right: false },
            ColSpec { title: "PID", sort: SortCol::Pid, width: Some(72.0), right: true },
        ],
        Tab::Energy => &[
            ColSpec { title: "Process Name", sort: SortCol::Name, width: None, right: false },
            ColSpec { title: "Energy Impact", sort: SortCol::Energy, width: Some(112.0), right: true },
            ColSpec { title: "% CPU", sort: SortCol::Cpu, width: Some(84.0), right: true },
            ColSpec { title: "State", sort: SortCol::State, width: Some(88.0), right: false },
            ColSpec { title: "User", sort: SortCol::User, width: Some(92.0), right: false },
            ColSpec { title: "PID", sort: SortCol::Pid, width: Some(72.0), right: true },
        ],
        Tab::Disk => &[
            ColSpec { title: "Process Name", sort: SortCol::Name, width: None, right: false },
            ColSpec { title: "Bytes Written", sort: SortCol::DiskWrite, width: Some(106.0), right: true },
            ColSpec { title: "Bytes Read", sort: SortCol::DiskRead, width: Some(106.0), right: true },
            ColSpec { title: "Write / s", sort: SortCol::DiskWriteRate, width: Some(92.0), right: true },
            ColSpec { title: "Read / s", sort: SortCol::DiskReadRate, width: Some(92.0), right: true },
            ColSpec { title: "PID", sort: SortCol::Pid, width: Some(72.0), right: true },
        ],
        Tab::Network => &[
            ColSpec { title: "Process Name", sort: SortCol::Name, width: None, right: false },
            ColSpec { title: "Sockets", sort: SortCol::Sockets, width: Some(84.0), right: true },
            ColSpec { title: "Threads", sort: SortCol::Threads, width: Some(76.0), right: true },
            ColSpec { title: "State", sort: SortCol::State, width: Some(88.0), right: false },
            ColSpec { title: "User", sort: SortCol::User, width: Some(92.0), right: false },
            ColSpec { title: "PID", sort: SortCol::Pid, width: Some(72.0), right: true },
        ],
    }
}

pub fn view(s: &ActivityApp, t: Theme) -> El {
    let table_bg = if t.dark {
        Color::srgb(0x111113)
    } else {
        Color::srgb(0xFFFFFF)
    };
    let header_bg = if t.dark {
        Color::srgb(0x161618)
    } else {
        Color::srgb(0xF8F8FA)
    };

    let cols = columns_for(s.tab);
    let mut header_row = row()
        .w_full()
        .h(28.0)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .fill(header_bg);

    for c in cols {
        let active = s.sort_col == c.sort;
        let sort_col = c.sort;
        let mut cell = row()
            .key(format!("col-hdr-{}", c.title))
            .h(24.0)
            .px(4.0)
            .gap(4.0)
            .center_y()
            .radius(5.0)
            .hover(t.hover)
            .cursor(Cursor::Pointer)
            .role("columnheader")
            .on_press(move |s: &mut ActivityApp| s.click_sort(sort_col));

        if c.right {
            cell = cell.justify_end();
        }
        if let Some(w) = c.width {
            cell = cell.w(w);
        } else {
            cell = cell.grow(1.0).shrink().min_w(140.0);
        }

        let lbl = label(
            c.title,
            if active {
                TextStyle::new(11.0, 600.0)
            } else {
                theme::CAPTION
            },
            if active { t.text } else { t.text2 },
        );
        if active {
            let chev = ic(
                if s.sort_asc {
                    &icons::CHEVRON_UP
                } else {
                    &icons::CHEVRON_DOWN
                },
                10.0,
                t.text2,
            );
            cell = if c.right {
                cell.child(chev).child(lbl)
            } else {
                cell.child(lbl).child(chev)
            };
        } else {
            cell = cell.child(lbl);
        }
        header_row = header_row.child(cell);
    }

    let indices = s.visible_indices();
    let body = if indices.is_empty() {
        empty_state(
            &icons::SEARCH,
            "No Matching Processes",
            "Try clearing your search query or switching to All Processes.",
            None,
            t,
        )
    } else {
        let mut sc = col()
            .key("process-scroll")
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .px(6.0)
            .py(4.0)
            .scroll(ScrollSpec {
                stick_bottom: false,
            });

        // Render top 160 sorted processes so the table stays 120–240 FPS even on huge systems.
        for (row_idx, &proc_idx) in indices.iter().take(160).enumerate() {
            let p = &s.processes[proc_idx];
            let selected = s.selected_pid == Some(p.pid);
            sc = sc.child(process_row(p, cols, row_idx, selected, t));
        }
        sc
    };

    flex_col()
        .key("process-table")
        .fill(table_bg)
        .child(header_row)
        .child(divider_subtle(t))
        .child(body)
}

fn process_row(
    p: &ProcessInfo,
    cols: &[ColSpec],
    row_idx: usize,
    selected: bool,
    t: Theme,
) -> El {
    let zebra = if row_idx % 2 == 1 {
        if t.dark {
            Color::WHITE.alpha(0.024)
        } else {
            Color::BLACK.alpha(0.024)
        }
    } else {
        Color::TRANSPARENT
    };

    let bg = if selected { t.accent } else { zebra };
    let primary_ink = if selected { Color::WHITE } else { t.text };
    let muted_ink = if selected {
        Color::WHITE.alpha(0.84)
    } else {
        t.text2
    };
    let subtle_ink = if selected {
        Color::WHITE.alpha(0.76)
    } else {
        t.text3
    };

    let num_style = TextStyle::new(12.5, 400.0).features("tnum");
    let num_strong = TextStyle::new(12.5, 600.0).features("tnum");

    let pid = p.pid;
    let mut r = row()
        .key(format!("proc-row-{pid}"))
        .w_full()
        .h(30.0)
        .px(8.0)
        .gap(10.0)
        .center_y()
        .radius(6.5)
        .continuous_corners()
        .fill(bg)
        .hover(if selected { bg } else { t.hover })
        .cursor(Cursor::Pointer)
        .role("row")
        .a11y_selected(selected)
        .focusable(true)
        .on_press(move |s: &mut ActivityApp| {
            if s.selected_pid == Some(pid) {
                s.inspector_open = true;
            } else {
                s.selected_pid = Some(pid);
            }
            s.dirty = true;
        });

    for c in cols {
        let cell = match c.sort {
            SortCol::Name => {
                let (sym, badge_tint) = match p.kind {
                    ProcessKind::App => (&icons::APP_WINDOW, t.blue),
                    ProcessKind::Terminal => (&icons::TERMINAL, t.indigo),
                    ProcessKind::Daemon => (&icons::GEAR_MINI, t.text2),
                    ProcessKind::Kernel => (&icons::CPU, t.text3),
                };
                row()
                    .grow(1.0)
                    .shrink()
                    .min_w(140.0)
                    .px(4.0)
                    .gap(8.0)
                    .center_y()
                    .child(
                        el().size(18.0, 18.0)
                            .radius(4.5)
                            .continuous_corners()
                            .center()
                            .fill(if selected {
                                Color::WHITE.alpha(0.20)
                            } else {
                                badge_tint.alpha(if t.dark { 0.16 } else { 0.11 })
                            })
                            .child(ic(
                                sym,
                                11.5,
                                if selected { Color::WHITE } else { badge_tint },
                            )),
                    )
                    .child({
                        let mut name_row = row()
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
                                primary_ink,
                            ));
                        if let Some(detail) = &p.detail {
                            name_row = name_row.child(
                                label_trunc(detail, theme::CAPTION, subtle_ink)
                                    .grow(1.0)
                                    .shrink()
                                    .min_w(0.0),
                            );
                        }
                        name_row
                    })
            }
            SortCol::Cpu => {
                let hot = !selected && p.cpu_pct >= 45.0;
                let ink = if hot {
                    t.orange
                } else if p.cpu_pct >= 1.0 {
                    primary_ink
                } else {
                    muted_ink
                };
                aligned_cell(
                    format!("{:.1}", p.cpu_pct),
                    if hot || p.cpu_pct >= 15.0 {
                        num_strong
                    } else {
                        num_style
                    },
                    ink,
                    c.width.unwrap_or(84.0),
                    true,
                )
            }
            SortCol::CpuTime => aligned_cell(
                format_cpu_time(p.cpu_time_secs),
                num_style,
                muted_ink,
                c.width.unwrap_or(96.0),
                true,
            ),
            SortCol::Threads => aligned_cell(
                p.threads.to_string(),
                num_style,
                muted_ink,
                c.width.unwrap_or(74.0),
                true,
            ),
            SortCol::Memory => {
                let hot = !selected && p.rss_bytes >= 1_000_000_000;
                aligned_cell(
                    format_bytes(p.rss_bytes),
                    if hot { num_strong } else { num_style },
                    if hot { primary_ink } else { muted_ink },
                    c.width.unwrap_or(96.0),
                    true,
                )
            }
            SortCol::Shared => aligned_cell(
                format_bytes(p.shared_bytes),
                num_style,
                muted_ink,
                c.width.unwrap_or(90.0),
                true,
            ),
            SortCol::Energy => {
                let hot = !selected && p.energy_impact >= 35.0;
                aligned_cell(
                    format!("{:.1}", p.energy_impact),
                    if hot || p.energy_impact >= 15.0 {
                        num_strong
                    } else {
                        num_style
                    },
                    if hot { t.orange } else { primary_ink },
                    c.width.unwrap_or(112.0),
                    true,
                )
            }
            SortCol::DiskWrite => aligned_cell(
                format_bytes(p.disk_write_bytes),
                num_style,
                primary_ink,
                c.width.unwrap_or(106.0),
                true,
            ),
            SortCol::DiskRead => aligned_cell(
                format_bytes(p.disk_read_bytes),
                num_style,
                muted_ink,
                c.width.unwrap_or(106.0),
                true,
            ),
            SortCol::DiskWriteRate => aligned_cell(
                format_rate(p.disk_write_rate),
                num_style,
                if !selected && p.disk_write_rate > 1_000_000.0 {
                    t.red
                } else {
                    muted_ink
                },
                c.width.unwrap_or(92.0),
                true,
            ),
            SortCol::DiskReadRate => aligned_cell(
                format_rate(p.disk_read_rate),
                num_style,
                if !selected && p.disk_read_rate > 1_000_000.0 {
                    t.blue
                } else {
                    muted_ink
                },
                c.width.unwrap_or(92.0),
                true,
            ),
            SortCol::Sockets => aligned_cell(
                p.open_sockets.to_string(),
                if p.open_sockets >= 10 {
                    num_strong
                } else {
                    num_style
                },
                if p.open_sockets > 0 {
                    primary_ink
                } else {
                    subtle_ink
                },
                c.width.unwrap_or(84.0),
                true,
            ),
            SortCol::State => aligned_cell(
                p.state_label().to_owned(),
                theme::SMALL,
                if !selected && p.state == 'R' {
                    t.green
                } else {
                    muted_ink
                },
                c.width.unwrap_or(88.0),
                false,
            ),
            SortCol::User => aligned_cell(
                p.user.clone(),
                theme::SMALL,
                muted_ink,
                c.width.unwrap_or(92.0),
                false,
            ),
            SortCol::Pid => aligned_cell(
                p.pid.to_string(),
                num_style,
                subtle_ink,
                c.width.unwrap_or(72.0),
                true,
            ),
        };
        r = r.child(cell);
    }

    r
}

fn aligned_cell(text: String, style: TextStyle, ink: Color, width: f32, right: bool) -> El {
    let mut cell = row().w(width).px(4.0).center_y();
    if right {
        cell = cell.justify_end().child(label(text, style, ink));
    } else {
        cell = cell.child(label_trunc(text, style, ink));
    }
    cell
}
