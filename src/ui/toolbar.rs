//! Single serene 48pt macOS Activity Monitor top bar for the Processes view.

use cupertino_kit::{Theme, ic, icon_btn, icons, label, label_trunc, search_field, theme};
use rune::{Color, Cursor, El, TextStyle, el, row};

use crate::state::{ActivityApp, Tab};

pub const TOOLBAR_H: f32 = 48.0;

pub fn processes_bar(s: &ActivityApp, t: Theme) -> El {
    let has_sel = s.selected_pid.is_some();
    let bar_bg = if t.dark {
        Color::srgba(0x1111_13FF)
    } else {
        Color::WHITE
    };

    let quit_btn = icon_btn(
        "tb-quit",
        &icons::STOP_OCTAGON,
        15.0,
        if has_sel { t.text } else { t.text3 },
        "Quit Process",
        t,
    )
    .on_press(|s: &mut ActivityApp| s.ask_quit_selected());

    let info_btn = icon_btn(
        "tb-info",
        &icons::INFO,
        15.0,
        if has_sel { t.text } else { t.text3 },
        "Inspect Process (Ctrl+I)",
        t,
    )
    .on_press(|s: &mut ActivityApp| {
        if s.selected_pid.is_some() {
            s.inspector_open = true;
            s.dirty = true;
        }
    });

    let left = row()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .center_y()
        .gap(4.0)
        .child(quit_btn)
        .child(info_btn)
        .child(el().w(t.hair).h(15.0).mx(4.0).fill(t.sep))
        .child(scope_pill(s, t));

    let tabs = tab_segmented_control(s.tab, t);

    let search = row()
        .grow(1.0)
        .shrink()
        .min_w(0.0)
        .justify_end()
        .center_y()
        .child(
            el().w_full().max_w(182.0).min_w(110.0).child(search_field(
                "am-search",
                "am-search-input",
                "am-search-clear",
                "Filter processes",
                &s.search,
                |s: &mut ActivityApp| {
                    s.dirty = true;
                    &mut s.search
                },
                |s: &mut ActivityApp| {
                    s.search.clear();
                    s.ensure_valid_selection();
                    s.dirty = true;
                },
                t,
            )),
        );

    row()
        .key("processes-toolbar")
        .w_full()
        .h(TOOLBAR_H)
        .px(14.0)
        .gap(10.0)
        .center_y()
        .justify_between()
        .fill(bar_bg)
        .border_sides([0.0, 0.0, t.hair, 0.0], t.sep_subtle)
        .child(left)
        .child(tabs)
        .child(search)
}

fn scope_pill(s: &ActivityApp, t: Theme) -> El {
    row()
        .key("tb-scope")
        .shrink()
        .min_w(0.0)
        .h(26.0)
        .px(7.0)
        .gap(4.0)
        .center_y()
        .radius(6.5)
        .continuous_corners()
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label("Toggle process scope")
        .focusable(true)
        .motion(theme::SNAP)
        .on_press(|s: &mut ActivityApp| s.toggle_scope())
        .child(
            label_trunc(s.prefs.scope.label(), theme::SMALL, t.text2)
                .shrink()
                .min_w(0.0),
        )
        .child(ic(&icons::CHEVRON_DOWN, 11.0, t.text3))
}

fn tab_segmented_control(active_tab: Tab, t: Theme) -> El {
    let track_bg = if t.dark {
        Color::WHITE.alpha(0.065)
    } else {
        Color::BLACK.alpha(0.055)
    };
    let active_bg = if t.dark {
        Color::WHITE.alpha(0.15)
    } else {
        Color::WHITE
    };

    let mut seg = row()
        .key("proc-tabs")
        .h(28.0)
        .px(2.5)
        .py(2.5)
        .gap(2.0)
        .radius(7.5)
        .continuous_corners()
        .fill(track_bg)
        .role("tablist");

    for tab in Tab::ALL {
        let active = tab == active_tab;
        let mut btn = row()
            .key(format!("tab-{}", tab.label()))
            .h_full()
            .px(10.0)
            .center()
            .radius(5.5)
            .continuous_corners()
            .cursor(Cursor::Pointer)
            .role("tab")
            .a11y_selected(active)
            .focusable(true)
            .motion(theme::SNAP)
            .on_press(move |s: &mut ActivityApp| s.select_tab(tab))
            .child(label(
                tab.label(),
                if active {
                    TextStyle::new(12.0, 600.0)
                } else {
                    TextStyle::new(12.0, 400.0)
                },
                if active { t.text } else { t.text2 },
            ));
        if active {
            btn = btn.fill(active_bg);
            if !t.dark {
                btn = btn.shadow(1.0, 2.0, Color::BLACK.alpha(0.08));
            }
        } else {
            btn = btn.hover(t.hover);
        }
        seg = seg.child(btn);
    }

    seg
}
