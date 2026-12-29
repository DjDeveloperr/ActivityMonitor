//! Top-level Activity Monitor shell: Full-height Liquid Glass sidebar + clean right content canvas.

pub mod charts;
pub mod dock;
pub mod overview;
pub mod performance;
pub mod power;
pub mod sheets;
pub mod sidebar;
pub mod table;
pub mod toolbar;

use cupertino_kit::{CupertinoCxExt, Theme, full_size_window, toast_capsule, window_controls_bar};
use rune::{Color, Cx, El, col, el, row};

use crate::state::{ActivityApp, Page};

pub fn view(s: &ActivityApp, cx: &mut Cx<ActivityApp>) -> El {
    let zoom = cx.apply_system_scale();
    let dark = s.prefs.appearance.is_dark(cx.system_dark());
    let glass_live = s.glass_top.plugin_alive() && !cx.system_reduced_transparency();
    let mut t = Theme::resolve_with_glass(dark, cx.env().scale, s.prefs.accent, glass_live);
    t.reduced_motion = cx.is_reduced_motion();
    cx.focus_ring(2.0, 2.0, t.accent.alpha(0.55));

    // Full-height left Liquid Glass sidebar via libglass_hypr.so (zero double-blur overlap).
    let (win_w, win_h) = cx.window_size();
    let is_light = !dark;
    if !glass_live {
        s.glass_top.clear();
        s.glass_bottom.clear();
    } else {
        s.glass_top
            .sync_sidebar_zoomed(win_w, win_h, sidebar::SIDEBAR_W, zoom, is_light);
        s.glass_bottom.clear();
    }

    let root_bg = if t.glass.solid {
        t.bg
    } else {
        Color::TRANSPARENT
    };

    let content = match s.page {
        Page::Overview => overview::view(s, t),
        Page::Processes => col()
            .w_full()
            .grow(1.0)
            .shrink()
            .min_h(0.0)
            .child(toolbar::processes_bar(s, t))
            .child(table::view(s, t))
            .child(dock::view(s, t)),
        Page::Performance => performance::view(s, t),
        Page::Power => power::view(s, t),
    };

    let shell = row()
        .key("activity-shell")
        .w_full()
        .h_full()
        .child(sidebar::view(
            s,
            window_controls_bar(cx, s.window_focused, t),
            t,
        ))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .h_full()
                .fill(t.bg)
                .child(content),
        );

    let mut root = el()
        .key("activity-root")
        .w_full()
        .h_full()
        .fill(root_bg)
        .clip_soft(0.0)
        .child(shell);

    if s.inspector_open
        && let Some(p) = s.selected_process()
    {
        root = root.child(sheets::inspector_sheet(p, win_h, t));
    }

    if let Some((pid, name)) = &s.confirm_quit {
        root = root.child(sheets::quit_confirm_sheet(*pid, name, t));
    }

    if let Some(toast) = &s.toast {
        root = root.child(toast_capsule(&toast.message, toast.kind, t));
    }

    full_size_window(cx, root, t)
}
