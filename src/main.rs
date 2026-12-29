//! Activity Monitor — native macOS-style system & process monitor for Linux.

mod hw;
mod state;
mod sys;
mod ui;

use std::time::Duration;

use cupertino_kit::{Appearance, CupertinoAppExt, full_size_titlebar, theme};
use rune::{App, AppSpec, Key, KeyEvent, Tx, WindowPlacement};

use state::{ActivityApp, Page, PerfDevice, SavedPrefs, Tab};

const DESKTOP_ID: &str = "com.djdeveloperr.ActivityMonitor";

fn main() {
    rune::set_app_id(DESKTOP_ID);
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let headless = rune::is_headless();
    let extra = rune::extra_args();
    let mock =
        extra.iter().any(|a| a == "--mock") || (headless && !extra.iter().any(|a| a == "--real"));
    let start_light = extra.iter().any(|a| a == "--light");
    let open_inspector = extra.iter().any(|a| a == "--inspector");
    let cpu_per_core = extra.iter().any(|a| a == "--cores");

    let initial_tab = parse_tab_arg(&extra).unwrap_or(Tab::Cpu);
    let initial_device = parse_device_arg(&extra).unwrap_or(PerfDevice::Cpu);
    let initial_page = parse_page_arg(&extra).unwrap_or_else(|| {
        if parse_tab_arg(&extra).is_some() {
            Page::Processes
        } else if parse_device_arg(&extra).is_some() || cpu_per_core {
            Page::Performance
        } else {
            Page::Overview
        }
    });

    let mut prefs = if headless {
        SavedPrefs {
            appearance: if start_light {
                Appearance::Light
            } else {
                Appearance::Dark
            },
            ..SavedPrefs::default()
        }
    } else {
        SavedPrefs::load()
    };
    if start_light {
        prefs.appearance = Appearance::Light;
    }

    let placement = if headless {
        None
    } else {
        prefs.window.map(|(x, y, w, h, maximized)| WindowPlacement {
            position: (x, y),
            content_position: (x, y),
            content_size: (w, h),
            maximized,
            ..Default::default()
        })
    };

    let initial_scheme = prefs.appearance.to_color_scheme();

    let spec = AppSpec {
        families: (theme::DEFAULT_SANS, theme::DEFAULT_MONO),
        min_size: Some((820.0, 540.0)),
        setup: Some(setup),
        poll: Some(poll),
        on_key: Some(on_key),
        ..AppSpec::without_init("Activity Monitor", (1140.0, 760.0), ui::view)
    };

    let mut app = App::new(spec)
        .cupertino_low_power()
        .transparent(true)
        .titlebar(full_size_titlebar(ui::toolbar::TOOLBAR_H))
        .color_scheme(initial_scheme)
        .on_placement(on_placement)
        .on_focus(on_focus)
        .on_visibility(on_visibility);

    if let Some(p) = placement {
        app = app.window_placement(p);
    }

    app.init(move || {
        ActivityApp::new(
            mock,
            prefs,
            initial_page,
            initial_tab,
            initial_device,
            cpu_per_core,
            open_inspector,
        )
    })
    .run();
}

fn parse_page_arg(args: &[String]) -> Option<Page> {
    let pos = args.iter().position(|a| a == "--page")?;
    let val = args.get(pos + 1)?.to_lowercase();
    match val.as_str() {
        "overview" | "home" => Some(Page::Overview),
        "processes" | "procs" => Some(Page::Processes),
        "performance" | "perf" => Some(Page::Performance),
        "power" | "thermals" | "fans" => Some(Page::Power),
        _ => None,
    }
}

fn parse_tab_arg(args: &[String]) -> Option<Tab> {
    let pos = args.iter().position(|a| a == "--tab")?;
    let val = args.get(pos + 1)?.to_lowercase();
    match val.as_str() {
        "cpu" => Some(Tab::Cpu),
        "memory" | "mem" => Some(Tab::Memory),
        "energy" | "power" => Some(Tab::Energy),
        "disk" | "io" => Some(Tab::Disk),
        "network" | "net" => Some(Tab::Network),
        _ => None,
    }
}

fn parse_device_arg(args: &[String]) -> Option<PerfDevice> {
    let pos = args.iter().position(|a| a == "--device")?;
    let val = args.get(pos + 1)?.to_lowercase();
    match val.as_str() {
        "cpu" => Some(PerfDevice::Cpu),
        "memory" | "mem" => Some(PerfDevice::Memory),
        "gpu" | "nvidia" => Some(PerfDevice::Gpu("nvidia-0".into())),
        "disk" | "nvme" => Some(PerfDevice::Disk("nvme0n1".into())),
        "net" | "network" => Some(PerfDevice::Net("enp7s0".into())),
        _ => None,
    }
}

fn setup(s: &mut ActivityApp, waker: rune::Waker) {
    s.set_waker(waker);
    s.boot();
}

fn poll(s: &mut ActivityApp, _t: f64, tx: &mut Tx) -> bool {
    let changed = s.poll(tx);
    if changed {
        tx.set_color_scheme(s.prefs.appearance.to_color_scheme());
    }
    changed
}

fn on_focus(s: &mut ActivityApp, focused: bool, _tx: &mut Tx) {
    s.window_focused = focused;
}

fn on_visibility(s: &mut ActivityApp, visible: bool, tx: &mut Tx) {
    s.set_visible(visible, tx);
}

fn on_placement(s: &mut ActivityApp, p: WindowPlacement, tx: &mut Tx) -> bool {
    if p.minimized || p.full_screen {
        return false;
    }
    let next = Some((
        p.content_position.0,
        p.content_position.1,
        p.content_size.0,
        p.content_size.1,
        p.maximized,
    ));
    if s.prefs.window != next {
        s.prefs.window = next;
        s.prefs_dirty = true;
        tx.wake_after(Duration::from_millis(500));
    }
    false
}

fn on_key(s: &mut ActivityApp, e: &KeyEvent, tx: &mut Tx) -> bool {
    if e.is_command('1') {
        s.select_page(Page::Overview);
        return true;
    }
    if e.is_command('2') {
        s.select_page(Page::Processes);
        return true;
    }
    if e.is_command('3') {
        s.select_page(Page::Performance);
        return true;
    }
    if e.is_command('4') {
        s.select_page(Page::Power);
        return true;
    }
    if e.is_command('f') {
        if !matches!(s.page, Page::Overview | Page::Processes) {
            s.select_page(Page::Processes);
        }
        tx.focus("am-search-input", true);
        return true;
    }
    if e.is_command('i') && s.selected_pid.is_some() {
        s.inspector_open = !s.inspector_open;
        s.dirty = true;
        return true;
    }
    if e.is_command('r') {
        s.request_sample_now();
        return true;
    }

    if matches!(e.key, Key::Escape) {
        if s.confirm_quit.is_some() {
            s.confirm_quit = None;
            s.dirty = true;
            return true;
        }
        if s.inspector_open {
            s.inspector_open = false;
            s.dirty = true;
            return true;
        }
        if !s.search.text.is_empty() {
            s.search.clear();
            s.ensure_valid_selection();
            s.dirty = true;
            return true;
        }
        return false;
    }

    if tx.text_focused() {
        return false;
    }

    if e.mods.alt && s.page == Page::Processes {
        if let Key::Text(txt) = &e.key {
            match txt.as_str() {
                "1" => {
                    s.select_tab(Tab::Cpu);
                    return true;
                }
                "2" => {
                    s.select_tab(Tab::Memory);
                    return true;
                }
                "3" => {
                    s.select_tab(Tab::Energy);
                    return true;
                }
                "4" => {
                    s.select_tab(Tab::Disk);
                    return true;
                }
                "5" => {
                    s.select_tab(Tab::Network);
                    return true;
                }
                _ => {}
            }
        }
    }

    if matches!(&e.key, Key::Text(txt) if txt == "/")
        && matches!(s.page, Page::Overview | Page::Processes)
    {
        tx.focus("am-search-input", true);
        return true;
    }

    if !s.inspector_open && s.confirm_quit.is_none() {
        if matches!(e.key, Key::Up) && matches!(s.page, Page::Overview | Page::Processes) {
            s.step_selection(-1);
            return true;
        }
        if matches!(e.key, Key::Down) && matches!(s.page, Page::Overview | Page::Processes) {
            s.step_selection(1);
            return true;
        }
        if matches!(e.key, Key::Enter)
            && matches!(s.page, Page::Overview | Page::Processes)
            && s.selected_pid.is_some()
        {
            s.inspector_open = true;
            s.dirty = true;
            return true;
        }
        if matches!(e.key, Key::Delete | Key::Backspace) && (e.mods.ctrl || e.mods.cmd) {
            s.ask_quit_selected();
            return true;
        }
    }

    false
}
