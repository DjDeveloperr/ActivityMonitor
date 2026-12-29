//! High-craft Apple-grade vector telemetry graphs and circular gauge rings built on `rune::Shape`.

use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, TAU};

use cupertino_kit::Theme;
use rune::{Color, Cursor, El, LineCap, PointerEvent, Shape, Tx, canvas_with, el};

use crate::state::{ActivityApp, ChartId};

/// Right inset shared between all oscilloscope charts and hover pointer-to-sample mapping.
pub const CHART_PAD_RIGHT: f32 = 6.0;

/// Formats a sample index within a 1 Hz rolling window as `"Now"` or `"14s ago"`.
pub fn format_time_ago(idx: usize, len: usize) -> String {
    let ago = len.saturating_sub(1).saturating_sub(idx);
    if ago == 0 {
        "Now".to_owned()
    } else {
        format!("{ago}s ago")
    }
}

/// Wraps an oscilloscope chart in a non-blocking pointer-scrub surface that updates
/// `ActivityApp::chart_hover` only when the hovered sample changes and clears cleanly on leave.
pub fn scrub_wrap(key: impl Into<String>, chart: ChartId, len: usize, child: El) -> El {
    el().key(key.into())
        .w_full()
        .h_full()
        .cursor(Cursor::Crosshair)
        .on_pointer_move_local(move |s: &mut ActivityApp, p: PointerEvent, tx: &mut Tx| {
            s.set_chart_hover(chart, p.x, p.w, CHART_PAD_RIGHT, len, tx);
        })
        .on_hover_change(move |s: &mut ActivityApp, inside: bool, tx: &mut Tx| {
            if !inside {
                s.clear_chart_hover(chart, tx);
            } else {
                tx.live_only();
            }
        })
        .child(child)
}

/// Crisp Apple Watch / macOS circular gauge ring (supports optional stacked secondary arc, e.g. CPU Sys + User).
pub fn gauge_ring(
    primary_pct: f32,
    secondary_pct: f32,
    primary_col: Color,
    secondary_col: Color,
    stroke_w: f32,
    t: Theme,
) -> El {
    let p_frac = (primary_pct / 100.0).clamp(0.0, 1.0);
    let s_frac = (secondary_pct / 100.0).clamp(0.0, (1.0 - p_frac).max(0.0));
    let track_col = if t.dark {
        Color::WHITE.alpha(0.085)
    } else {
        Color::BLACK.alpha(0.075)
    };

    canvas_with(move |[w, h], _dpr| {
        let mut shape = Shape::new().view_box(w, h);
        let size = w.min(h);
        if size <= stroke_w * 2.5 {
            return shape;
        }
        let cx = w * 0.5;
        let cy = h * 0.5;
        let r = (size - stroke_w) * 0.5 - 1.0;

        // Full recessed circular track
        shape = stroke_arc(shape, cx, cy, r, -FRAC_PI_2, TAU, stroke_w, LineCap::Butt, track_col, 72);

        // Soft ambient glow behind primary arc
        if p_frac + s_frac > 0.005 {
            let total_sweep = (p_frac + s_frac) * TAU;
            shape = stroke_arc(
                shape,
                cx,
                cy,
                r,
                -FRAC_PI_2,
                total_sweep,
                stroke_w + 3.0,
                LineCap::Round,
                primary_col.alpha(if t.dark { 0.16 } else { 0.10 }),
                64,
            );
        }

        // Primary arc (e.g. User CPU, Memory, GPU)
        if p_frac > 0.004 {
            let sweep = p_frac * TAU;
            shape = stroke_arc(
                shape,
                cx,
                cy,
                r,
                -FRAC_PI_2,
                sweep,
                stroke_w,
                LineCap::Round,
                primary_col,
                64,
            );
        }

        // Optional stacked secondary arc (e.g. System CPU in red)
        if s_frac > 0.004 {
            let start = -FRAC_PI_2 + p_frac * TAU;
            let sweep = s_frac * TAU;
            shape = stroke_arc(
                shape,
                cx,
                cy,
                r,
                start,
                sweep,
                stroke_w,
                LineCap::Round,
                secondary_col,
                48,
            );
        }

        shape
    })
    .w_full()
    .h_full()
}

/// Renders a stacked dual-series oscilloscope chart (System red + User blue) with zero banding.
pub fn stacked_area_chart(
    bottom: &VecDeque<f32>,
    top: &VecDeque<f32>,
    bottom_color: Color,
    top_color: Color,
    max_val: f32,
    hover_idx: Option<usize>,
    t: Theme,
) -> El {
    let b_vals: Vec<f32> = bottom.iter().copied().collect();
    let t_vals: Vec<f32> = top.iter().copied().collect();
    let grid_col = grid_color(t);

    canvas_with(move |[w, h], _dpr| {
        let mut shape = Shape::new().view_box(w, h);
        shape = draw_grid(shape, w, h, grid_col);

        let n = b_vals.len().min(t_vals.len());
        if n < 2 || w <= 4.0 || h <= 4.0 {
            return shape;
        }
        let scale = max_val.max(1.0);
        let pad_top = 6.0;
        let pad_bot = 2.0;
        let pad_right = CHART_PAD_RIGHT;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        let mut sys_raw = Vec::with_capacity(n);
        let mut total_raw = Vec::with_capacity(n);
        for i in 0..n {
            let x = (i as f32 / (n - 1) as f32) * usable_w;
            let b = (b_vals[i] / scale).clamp(0.0, 1.0);
            let sum = ((b_vals[i] + t_vals[i]) / scale).clamp(0.0, 1.0);
            sys_raw.push([x, h - pad_bot - b * usable_h]);
            total_raw.push([x, h - pad_bot - sum * usable_h]);
        }

        let sys_pts = smooth_curve(&sys_raw, pad_top, h - pad_bot, 3);
        let total_pts = smooth_curve(&total_raw, pad_top, h - pad_bot, 3);

        shape = fill_band_smooth(
            shape,
            &total_pts,
            &sys_pts,
            top_color,
            if t.dark { 0.24 } else { 0.19 },
            0.015,
            20,
        );
        shape = fill_area_smooth(
            shape,
            &sys_pts,
            h - pad_bot,
            bottom_color,
            if t.dark { 0.28 } else { 0.21 },
            0.025,
            18,
        );

        let last_top = *total_pts.last().unwrap();
        let last_sys = *sys_pts.last().unwrap();
        shape = shape.stroke(total_pts, 1.85, top_color);
        shape = shape.stroke(sys_pts, 1.45, bottom_color);

        let hi = hover_idx.map(|i| i.min(n - 1));
        if hi != Some(n - 1) {
            shape = draw_endpoint_dot(shape, last_top, top_color);
            shape = draw_endpoint_dot(shape, last_sys, bottom_color);
        }
        if let Some(i) = hi {
            shape = draw_crosshair(shape, total_raw[i][0], pad_top, h - pad_bot, t);
            shape = draw_scrub_dot(shape, sys_raw[i], bottom_color, t);
            shape = draw_scrub_dot(shape, total_raw[i], top_color, t);
        }
        shape
    })
    .w_full()
    .h_full()
}

/// Renders a single-series fixed-scale smooth area chart (Memory Pressure, GPU Utilization).
pub fn pressure_area_chart(
    series: &VecDeque<f32>,
    max_val: f32,
    color: Color,
    hover_idx: Option<usize>,
    t: Theme,
) -> El {
    let vals: Vec<f32> = series.iter().copied().collect();
    let grid_col = grid_color(t);

    canvas_with(move |[w, h], _dpr| {
        let mut shape = Shape::new().view_box(w, h);
        shape = draw_grid(shape, w, h, grid_col);

        let n = vals.len();
        if n < 2 || w <= 4.0 || h <= 4.0 {
            return shape;
        }
        let scale = max_val.max(1.0);
        let pad_top = 6.0;
        let pad_bot = 2.0;
        let pad_right = CHART_PAD_RIGHT;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        let mut raw = Vec::with_capacity(n);
        for (i, &v) in vals.iter().enumerate() {
            let x = (i as f32 / (n - 1) as f32) * usable_w;
            let norm = (v / scale).clamp(0.0, 1.0);
            raw.push([x, h - pad_bot - norm * usable_h]);
        }
        let pts = smooth_curve(&raw, pad_top, h - pad_bot, 3);

        let last = *pts.last().unwrap();
        shape = fill_area_smooth(
            shape,
            &pts,
            h - pad_bot,
            color,
            if t.dark { 0.28 } else { 0.21 },
            0.012,
            20,
        );
        shape = shape.stroke(pts, 1.85, color);

        let hi = hover_idx.map(|i| i.min(n - 1));
        if hi != Some(n - 1) {
            shape = draw_endpoint_dot(shape, last, color);
        }
        if let Some(i) = hi {
            shape = draw_crosshair(shape, raw[i][0], pad_top, h - pad_bot, t);
            shape = draw_scrub_dot(shape, raw[i], color, t);
        }
        shape
    })
    .w_full()
    .h_full()
}

/// Renders an auto-scaled dual throughput chart (Disk Read/Write or Network Recv/Sent).
pub fn dual_rate_chart(
    series_a: &VecDeque<f32>,
    series_b: &VecDeque<f32>,
    color_a: Color,
    color_b: Color,
    hover_idx: Option<usize>,
    t: Theme,
) -> El {
    let a_vals: Vec<f32> = series_a.iter().copied().collect();
    let b_vals: Vec<f32> = series_b.iter().copied().collect();
    let grid_col = grid_color(t);

    canvas_with(move |[w, h], _dpr| {
        let mut shape = Shape::new().view_box(w, h);
        shape = draw_grid(shape, w, h, grid_col);

        let n = a_vals.len().min(b_vals.len());
        if n < 2 || w <= 4.0 || h <= 4.0 {
            return shape;
        }
        let peak = a_vals
            .iter()
            .chain(b_vals.iter())
            .copied()
            .fold(1.0f32, f32::max)
            * 1.15;
        let pad_top = 6.0;
        let pad_bot = 2.0;
        let pad_right = CHART_PAD_RIGHT;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        let mut raw_a = Vec::with_capacity(n);
        let mut raw_b = Vec::with_capacity(n);
        for i in 0..n {
            let x = (i as f32 / (n - 1) as f32) * usable_w;
            raw_a.push([x, h - pad_bot - (a_vals[i] / peak).clamp(0.0, 1.0) * usable_h]);
            raw_b.push([x, h - pad_bot - (b_vals[i] / peak).clamp(0.0, 1.0) * usable_h]);
        }
        let pts_a = smooth_curve(&raw_a, pad_top, h - pad_bot, 3);
        let pts_b = smooth_curve(&raw_b, pad_top, h - pad_bot, 3);

        let last_a = *pts_a.last().unwrap();
        let last_b = *pts_b.last().unwrap();
        shape = fill_area_smooth(
            shape,
            &pts_a,
            h - pad_bot,
            color_a,
            if t.dark { 0.22 } else { 0.16 },
            0.01,
            20,
        );
        shape = fill_area_smooth(
            shape,
            &pts_b,
            h - pad_bot,
            color_b,
            if t.dark { 0.20 } else { 0.14 },
            0.01,
            20,
        );
        shape = shape.stroke(pts_a, 1.75, color_a);
        shape = shape.stroke(pts_b, 1.6, color_b);

        let hi = hover_idx.map(|i| i.min(n - 1));
        if hi != Some(n - 1) {
            shape = draw_endpoint_dot(shape, last_a, color_a);
            shape = draw_endpoint_dot(shape, last_b, color_b);
        }
        if let Some(i) = hi {
            shape = draw_crosshair(shape, raw_a[i][0], pad_top, h - pad_bot, t);
            shape = draw_scrub_dot(shape, raw_b[i], color_b, t);
            shape = draw_scrub_dot(shape, raw_a[i], color_a, t);
        }
        shape
    })
    .w_full()
    .h_full()
}

/// Computes a clean Apple-style rounded Watt ceiling so low-power Apple Silicon (~2-6 W)
/// and high-wattage desktops (~150-350 W) both use the chart height expressively.
pub fn nice_power_ceiling(series: &VecDeque<f32>) -> f32 {
    let peak = series.iter().copied().fold(0.0f32, f32::max);
    let target = (peak * 1.25).max(1.0);
    for step in [5.0, 10.0, 15.0, 25.0, 40.0, 65.0, 100.0, 150.0, 250.0, 400.0, 600.0] {
        if target <= step {
            return step;
        }
    }
    ((target / 100.0).ceil() * 100.0).max(600.0)
}

/// Featured Apple-grade Power Draw oscilloscope with smooth monotone curves, subtle gridlines,
/// and an optional dashed rolling-average reference line.
pub fn power_area_chart(
    series: &VecDeque<f32>,
    ceiling: f32,
    avg_watts: Option<f32>,
    color: Color,
    hover_idx: Option<usize>,
    t: Theme,
) -> El {
    let vals: Vec<f32> = series.iter().copied().collect();
    let grid_col = grid_color(t);
    let avg_col = if t.dark {
        Color::WHITE.alpha(0.24)
    } else {
        Color::BLACK.alpha(0.22)
    };

    canvas_with(move |[w, h], _dpr| {
        let mut shape = Shape::new().view_box(w, h);
        shape = draw_grid(shape, w, h, grid_col);

        let n = vals.len();
        if n < 2 || w <= 4.0 || h <= 4.0 {
            return shape;
        }
        let scale = ceiling.max(1.0);
        let pad_top = 8.0;
        let pad_bot = 3.0;
        let pad_right = CHART_PAD_RIGHT;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        if let Some(avg) = avg_watts
            && avg > 0.1
        {
            let y_avg = (h - pad_bot - (avg / scale).clamp(0.0, 1.0) * usable_h).round();
            shape = draw_dashed_hline(shape, 0.0, usable_w, y_avg, 4.0, 4.0, avg_col);
        }

        let mut raw = Vec::with_capacity(n);
        for (i, &v) in vals.iter().enumerate() {
            let x = (i as f32 / (n - 1) as f32) * usable_w;
            let norm = (v / scale).clamp(0.0, 1.0);
            raw.push([x, h - pad_bot - norm * usable_h]);
        }
        let pts = smooth_curve(&raw, pad_top, h - pad_bot, 3);

        let last = *pts.last().unwrap();
        shape = fill_area_smooth(
            shape,
            &pts,
            h - pad_bot,
            color,
            if t.dark { 0.30 } else { 0.22 },
            0.01,
            16,
        );
        shape = shape.stroke(pts, 2.0, color);

        let hi = hover_idx.map(|i| i.min(n - 1));
        if hi != Some(n - 1) {
            shape = draw_endpoint_dot(shape, last, color);
        }
        if let Some(i) = hi {
            shape = draw_crosshair(shape, raw[i][0], pad_top, h - pad_bot, t);
            shape = draw_scrub_dot(shape, raw[i], color, t);
        }
        shape
    })
    .w_full()
    .h_full()
}

/// Multi-layer Apple-style stacked component Power Draw oscilloscope.
/// Each layer is ordered bottom-to-top so users can see exactly which hardware subsystem
/// (e.g. Apple SoC, Display Backlight, Display Panel, System & I/O — or CPU, GPU, DRAM)
/// contributes to every spike and idle valley across the 60s window.
pub fn stacked_power_chart(
    layers: Vec<(Vec<f32>, Color)>,
    ceiling: f32,
    avg_watts: Option<f32>,
    hover_idx: Option<usize>,
    highlight_layer: Option<usize>,
    t: Theme,
) -> El {
    let grid_col = grid_color(t);
    let avg_col = if t.dark {
        Color::WHITE.alpha(0.28)
    } else {
        Color::BLACK.alpha(0.24)
    };

    canvas_with(move |[w, h], _dpr| {
        let mut shape = Shape::new().view_box(w, h);
        shape = draw_grid(shape, w, h, grid_col);

        if layers.is_empty() || w <= 4.0 || h <= 4.0 {
            return shape;
        }
        let n = layers.iter().map(|(v, _)| v.len()).min().unwrap_or(0);
        if n < 2 {
            return shape;
        }
        let scale = ceiling.max(1.0);
        let pad_top = 8.0;
        let pad_bot = 3.0;
        let pad_right = CHART_PAD_RIGHT;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);
        let baseline_y = h - pad_bot;

        // Build cumulative curves bottom-to-top and clamp each smoothed curve so upper bands
        // never dip below the band underneath them.
        let mut cum_vals = vec![0.0f32; n];
        let mut cum_curves: Vec<(Vec<[f32; 2]>, Color)> = Vec::with_capacity(layers.len());

        for (vals, color) in &layers {
            let mut raw = Vec::with_capacity(n);
            for i in 0..n {
                cum_vals[i] += vals[i].max(0.0);
                let x = (i as f32 / (n - 1) as f32) * usable_w;
                let norm = (cum_vals[i] / scale).clamp(0.0, 1.0);
                raw.push([x, baseline_y - norm * usable_h]);
            }
            let mut pts = smooth_curve(&raw, pad_top, baseline_y, 3);
            if let Some((prev, _)) = cum_curves.last() {
                for (p, lower) in pts.iter_mut().zip(prev.iter()) {
                    if p[1] > lower[1] {
                        p[1] = lower[1];
                    }
                }
            }
            cum_curves.push((pts, *color));
        }

        let base_pts: Vec<[f32; 2]> = cum_curves[0]
            .0
            .iter()
            .map(|p| [p[0], baseline_y])
            .collect();

        let base_top_alpha = if t.dark { 0.42 } else { 0.30 };
        let base_bot_alpha = if t.dark { 0.16 } else { 0.10 };

        for (idx, (upper, color)) in cum_curves.iter().enumerate() {
            let lower = if idx == 0 {
                &base_pts
            } else {
                &cum_curves[idx - 1].0
            };
            let is_top = idx + 1 == cum_curves.len();
            let (top_a, bot_a, stroke_w, stroke_col) = match highlight_layer {
                Some(hl) if hl == idx => (
                    if t.dark { 0.56 } else { 0.42 },
                    if t.dark { 0.24 } else { 0.16 },
                    2.15,
                    *color,
                ),
                Some(_) => (
                    base_top_alpha * 0.24,
                    base_bot_alpha * 0.24,
                    1.0,
                    color.alpha(0.32),
                ),
                None => (
                    base_top_alpha,
                    base_bot_alpha,
                    if is_top { 1.85 } else { 1.25 },
                    if is_top { *color } else { color.alpha(0.88) },
                ),
            };
            shape = fill_band_smooth(shape, upper, lower, *color, top_a, bot_a, 8);
            shape = shape.stroke(upper.clone(), stroke_w, stroke_col);
        }

        if let Some(avg) = avg_watts
            && avg > 0.1
        {
            let y_avg = (baseline_y - (avg / scale).clamp(0.0, 1.0) * usable_h).round();
            shape = draw_dashed_hline(shape, 0.0, usable_w, y_avg, 4.0, 4.0, avg_col);
        }

        let hi = hover_idx.map(|i| i.min(n - 1));
        if hi != Some(n - 1)
            && let Some((top_pts, top_col)) = cum_curves.last()
            && let Some(&last) = top_pts.last()
        {
            shape = draw_endpoint_dot(shape, last, *top_col);
        }

        if let Some(i) = hi {
            let subdiv_idx = (i * 3).min(cum_curves[0].0.len().saturating_sub(1));
            let cx = cum_curves[0].0[subdiv_idx][0];
            shape = draw_crosshair(shape, cx, pad_top, baseline_y, t);
            for (pts, color) in &cum_curves {
                let pt = pts[subdiv_idx.min(pts.len() - 1)];
                shape = draw_scrub_dot(shape, pt, *color, t);
            }
        }
        shape
    })
    .w_full()
    .h_full()
}

/// Auto-scaled single-series smooth area chart (e.g., total system power draw in Watts).
#[allow(dead_code)]
pub fn auto_area_chart(series: &VecDeque<f32>, min_peak: f32, color: Color, t: Theme) -> El {
    let ceiling = (series.iter().copied().fold(min_peak, f32::max) * 1.15).max(1.0);
    power_area_chart(series, ceiling, None, color, None, t)
}

/// Dual-curve thermal trend chart scaled cleanly between 20°C and 100°C.
pub fn dual_temp_chart(
    cpu: &VecDeque<f32>,
    gpu: &VecDeque<f32>,
    cpu_col: Color,
    gpu_col: Color,
    hover_idx: Option<usize>,
    t: Theme,
) -> El {
    let c_vals: Vec<f32> = cpu.iter().copied().collect();
    let g_vals: Vec<f32> = gpu.iter().copied().collect();
    let grid_col = grid_color(t);

    canvas_with(move |[w, h], _dpr| {
        let mut shape = Shape::new().view_box(w, h);
        shape = draw_grid(shape, w, h, grid_col);

        let n = c_vals.len().min(g_vals.len());
        if n < 2 || w <= 4.0 || h <= 4.0 {
            return shape;
        }
        let min_c = 20.0f32;
        let max_c = 100.0f32;
        let span = max_c - min_c;
        let pad_top = 6.0;
        let pad_bot = 2.0;
        let pad_right = CHART_PAD_RIGHT;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        let has_cpu = c_vals.iter().any(|&v| v > 1.0);
        let has_gpu = g_vals.iter().any(|&v| v > 1.0);
        let hi = hover_idx.map(|i| i.min(n - 1));

        let mut cpu_pt_hi = None;
        let mut gpu_pt_hi = None;

        if has_cpu {
            let mut raw = Vec::with_capacity(n);
            for (i, &v) in c_vals.iter().enumerate() {
                let x = (i as f32 / (n - 1) as f32) * usable_w;
                let norm = ((v - min_c) / span).clamp(0.0, 1.0);
                raw.push([x, h - pad_bot - norm * usable_h]);
            }
            if let Some(i) = hi {
                cpu_pt_hi = Some(raw[i]);
            }
            let pts = smooth_curve(&raw, pad_top, h - pad_bot, 3);
            let last = *pts.last().unwrap();
            shape = fill_area_smooth(shape, &pts, h - pad_bot, cpu_col, 0.22, 0.01, 20);
            shape = shape.stroke(pts, 1.8, cpu_col);
            if hi != Some(n - 1) {
                shape = draw_endpoint_dot(shape, last, cpu_col);
            }
        }
        if has_gpu {
            let mut raw = Vec::with_capacity(n);
            for (i, &v) in g_vals.iter().enumerate() {
                let x = (i as f32 / (n - 1) as f32) * usable_w;
                let norm = ((v - min_c) / span).clamp(0.0, 1.0);
                raw.push([x, h - pad_bot - norm * usable_h]);
            }
            if let Some(i) = hi {
                gpu_pt_hi = Some(raw[i]);
            }
            let pts = smooth_curve(&raw, pad_top, h - pad_bot, 3);
            let last = *pts.last().unwrap();
            shape = fill_area_smooth(shape, &pts, h - pad_bot, gpu_col, 0.18, 0.01, 20);
            shape = shape.stroke(pts, 1.75, gpu_col);
            if hi != Some(n - 1) {
                shape = draw_endpoint_dot(shape, last, gpu_col);
            }
        }
        if let Some(i) = hi {
            let cx = (i as f32 / (n - 1) as f32) * usable_w;
            shape = draw_crosshair(shape, cx, pad_top, h - pad_bot, t);
            if let Some(pt) = gpu_pt_hi {
                shape = draw_scrub_dot(shape, pt, gpu_col, t);
            }
            if let Some(pt) = cpu_pt_hi {
                shape = draw_scrub_dot(shape, pt, cpu_col, t);
            }
        }
        shape
    })
    .w_full()
    .h_full()
}

/// Clean zero-banding mini sparkline using single antialiased polygon fill + crisp stroke.
pub fn sparkline_chart(series: &VecDeque<f32>, max_val: Option<f32>, color: Color) -> El {
    let vals: Vec<f32> = series.iter().copied().collect();

    canvas_with(move |[w, h], _dpr| {
        let mut shape = Shape::new().view_box(w, h);
        let n = vals.len();
        if n < 2 || w <= 2.0 || h <= 2.0 {
            return shape;
        }
        let scale = max_val
            .unwrap_or_else(|| vals.iter().copied().fold(1.0f32, f32::max) * 1.15)
            .max(1.0);
        let pad_y = 2.5;
        let usable_h = (h - pad_y * 2.0).max(1.0);

        let mut pts = Vec::with_capacity(n);
        for (i, &v) in vals.iter().enumerate() {
            let x = (i as f32 / (n - 1) as f32) * w;
            let norm = (v / scale).clamp(0.0, 1.0);
            pts.push([x, h - pad_y - norm * usable_h]);
        }

        // Single smooth antialiased polygon (zero banding, ultra-fast for 24-core grids).
        let mut poly = Vec::with_capacity(n + 2);
        poly.extend_from_slice(&pts);
        poly.push([w, h]);
        poly.push([0.0, h]);
        shape = shape.fill(poly, color.alpha(0.16));
        shape = shape.stroke(pts, 1.35, color);
        shape
    })
    .w_full()
    .h_full()
}

// ── Internal Vector Primitives ───────────────────────────────────────────────

fn grid_color(t: Theme) -> Color {
    if t.dark {
        Color::WHITE.alpha(0.055)
    } else {
        Color::BLACK.alpha(0.055)
    }
}

fn draw_grid(mut shape: Shape, w: f32, h: f32, col: Color) -> Shape {
    for frac in [0.25f32, 0.50, 0.75] {
        let y = (h * frac).round();
        shape = shape.line([0.0, y], [w, y], 1.0, LineCap::Butt, col);
    }
    shape
}

fn draw_dashed_hline(
    mut shape: Shape,
    x0: f32,
    x1: f32,
    y: f32,
    dash: f32,
    gap: f32,
    col: Color,
) -> Shape {
    let mut x = x0;
    while x < x1 {
        let end = (x + dash).min(x1);
        shape = shape.line([x, y], [end, y], 1.0, LineCap::Butt, col);
        x += dash + gap;
    }
    shape
}

/// Smooth Catmull-Rom curve subdivision clamped cleanly inside `[min_y, max_y]` so telemetry
/// lines flow like macOS Instruments / Apple Battery graphs with zero ringing or overshoot.
fn smooth_curve(pts: &[[f32; 2]], min_y: f32, max_y: f32, subdiv: usize) -> Vec<[f32; 2]> {
    let n = pts.len();
    if n < 3 || subdiv <= 1 {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity((n - 1) * subdiv + 1);
    for i in 0..n - 1 {
        let p0 = pts[i.saturating_sub(1)];
        let p1 = pts[i];
        let p2 = pts[i + 1];
        let p3 = pts[(i + 2).min(n - 1)];
        let lo = p1[1].min(p2[1]).max(min_y);
        let hi = p1[1].max(p2[1]).min(max_y);

        out.push(p1);
        for s in 1..subdiv {
            let t = s as f32 / subdiv as f32;
            let t2 = t * t;
            let t3 = t2 * t;
            let x = p1[0] + (p2[0] - p1[0]) * t;
            let y = 0.5
                * ((2.0 * p1[1])
                    + (-p0[1] + p2[1]) * t
                    + (2.0 * p0[1] - 5.0 * p1[1] + 4.0 * p2[1] - p3[1]) * t2
                    + (-p0[1] + 3.0 * p1[1] - 3.0 * p2[1] + p3[1]) * t3);
            out.push([x, y.clamp(lo, hi)]);
        }
    }
    out.push(*pts.last().unwrap());
    out
}

fn draw_endpoint_dot(mut shape: Shape, pt: [f32; 2], col: Color) -> Shape {
    // Soft outer halo + crisp bright core dot at the latest live sample.
    shape = fill_circle(shape, pt[0], pt[1], 4.5, col.alpha(0.28), 16);
    shape = fill_circle(shape, pt[0], pt[1], 2.2, col, 14);
    shape
}

fn draw_crosshair(shape: Shape, x: f32, y_top: f32, y_bot: f32, t: Theme) -> Shape {
    let col = if t.dark {
        Color::WHITE.alpha(0.36)
    } else {
        Color::BLACK.alpha(0.28)
    };
    let rx = x.round();
    shape.line([rx, (y_top - 4.0).max(0.0)], [rx, y_bot], 1.0, LineCap::Butt, col)
}

fn draw_scrub_dot(mut shape: Shape, pt: [f32; 2], col: Color, t: Theme) -> Shape {
    let ring = if t.dark {
        Color::srgba(0x1616_19FF)
    } else {
        Color::WHITE
    };
    shape = fill_circle(shape, pt[0], pt[1], 6.0, col.alpha(0.28), 18);
    shape = fill_circle(shape, pt[0], pt[1], 3.7, ring, 16);
    shape = fill_circle(shape, pt[0], pt[1], 2.5, col, 14);
    shape
}

fn fill_circle(shape: Shape, cx: f32, cy: f32, r: f32, col: Color, segs: usize) -> Shape {
    let mut pts = Vec::with_capacity(segs);
    for i in 0..segs {
        let a = (i as f32 / segs as f32) * TAU;
        pts.push([cx + a.cos() * r, cy + a.sin() * r]);
    }
    shape.fill(pts, col)
}

#[allow(clippy::too_many_arguments)]
fn stroke_arc(
    shape: Shape,
    cx: f32,
    cy: f32,
    r: f32,
    start_angle: f32,
    sweep: f32,
    width: f32,
    cap: LineCap,
    col: Color,
    steps: usize,
) -> Shape {
    let n = ((sweep.abs() / TAU) * steps as f32).ceil().max(4.0) as usize;
    let mut pts = Vec::with_capacity(n + 1);
    for i in 0..=n {
        let a = start_angle + (i as f32 / n as f32) * sweep;
        pts.push([cx + a.cos() * r, cy + a.sin() * r]);
    }
    if (sweep.abs() - TAU).abs() < 0.01 {
        pts.pop();
        shape.stroke_with(pts, true, width, LineCap::Butt, col)
    } else {
        shape.stroke_with(pts, false, width, cap, col)
    }
}

fn fill_area_smooth(
    shape: Shape,
    pts: &[[f32; 2]],
    bottom_y: f32,
    base: Color,
    top_alpha: f32,
    bot_alpha: f32,
    steps: usize,
) -> Shape {
    if pts.len() < 2 {
        return shape;
    }
    let lower: Vec<[f32; 2]> = pts.iter().map(|p| [p[0], bottom_y]).collect();
    fill_band_smooth(shape, pts, &lower, base, top_alpha, bot_alpha, steps)
}

fn fill_band_smooth(
    shape: Shape,
    upper: &[[f32; 2]],
    lower: &[[f32; 2]],
    base: Color,
    top_alpha: f32,
    bot_alpha: f32,
    steps: usize,
) -> Shape {
    let n = upper.len().min(lower.len());
    if n < 2 {
        return shape;
    }
    let steps = steps.max(1);
    let quads = (n - 1) * steps;
    let mut verts = Vec::with_capacity(quads * 6);
    let mut cols = Vec::with_capacity(quads * 2);

    for i in 0..n - 1 {
        let u0 = upper[i];
        let u1 = upper[i + 1];
        let l0 = lower[i];
        let l1 = lower[i + 1];

        for s in 0..steps {
            let t0 = s as f32 / steps as f32;
            let t1 = (s + 1) as f32 / steps as f32;
            // Ease-out alpha curve so the glow hugs the stroke smoothly without stair-stepping.
            let tm = (t0 + t1) * 0.5;
            let eased = 1.0 - (1.0 - tm) * (1.0 - tm);
            let alpha = top_alpha + (bot_alpha - top_alpha) * eased;
            let c = base.alpha(alpha);

            let a = [u0[0], u0[1] + (l0[1] - u0[1]) * t0];
            let b = [u1[0], u1[1] + (l1[1] - u1[1]) * t0];
            let a1 = [u0[0], u0[1] + (l0[1] - u0[1]) * t1];
            let b1 = [u1[0], u1[1] + (l1[1] - u1[1]) * t1];

            verts.extend_from_slice(&[a, b, b1, a, b1, a1]);
            cols.push(c);
            cols.push(c);
        }
    }
    shape.triangles(verts, cols)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Page, PerfDevice, SavedPrefs, Tab};
    use rune::{Env, Runtime};

    #[test]
    fn format_time_ago_handles_edges() {
        assert_eq!(format_time_ago(59, 60), "Now");
        assert_eq!(format_time_ago(58, 60), "1s ago");
        assert_eq!(format_time_ago(45, 60), "14s ago");
        assert_eq!(format_time_ago(0, 60), "59s ago");
    }

    #[test]
    fn chart_hover_scrubs_and_clears_without_idle_redraws() {
        let app = ActivityApp::new(
            true,
            SavedPrefs::default(),
            Page::Power,
            Tab::Cpu,
            PerfDevice::Cpu,
            false,
            false,
        );
        let mut rt = Runtime::new(app, crate::ui::view, (960.0, 720.0), Env::new(true, 1.0));
        rt.set_system_reduced_motion(true);
        assert!(!rt.frame(0.0));
        assert_eq!(rt.state.chart_hover, None);

        // Move into the Power Hero chart and verify hover sample updates.
        rt.pointer_move(720.0, 280.0);
        assert!(!rt.frame(1.0 / 60.0));
        let first = rt.state.chart_hover.expect("expected active PowerHero hover");
        assert_eq!(first.chart, ChartId::PowerHero);
        assert!(first.idx > 0 && first.idx < 60);

        // Tiny sub-sample move stays on the same index and leaves app clean (live_only).
        rt.state.dirty = false;
        rt.pointer_move(720.5, 280.0);
        assert!(!rt.frame(2.0 / 60.0));
        assert_eq!(rt.state.chart_hover, Some(first));
        assert!(!rt.state.dirty);

        // Leaving the chart clears hover cleanly.
        rt.pointer_move(300.0, 40.0);
        assert!(!rt.frame(3.0 / 60.0));
        assert_eq!(rt.state.chart_hover, None);

        // Idle frames after leaving stay completely at rest.
        rt.state.dirty = false;
        assert!(!rt.frame(4.0 / 60.0));
        assert!(!rt.state.dirty);
    }

    #[test]
    fn performance_cpu_chart_hover_scrubs_and_leaves() {
        let app = ActivityApp::new(
            true,
            SavedPrefs::default(),
            Page::Performance,
            Tab::Cpu,
            PerfDevice::Cpu,
            false,
            false,
        );
        let mut rt = Runtime::new(app, crate::ui::view, (960.0, 720.0), Env::new(true, 1.0));
        rt.set_system_reduced_motion(true);
        assert!(!rt.frame(0.0));

        rt.pointer_move(640.0, 210.0);
        assert!(!rt.frame(1.0 / 60.0));
        let h = rt.state.chart_hover.expect("expected PerfCpu hover");
        assert_eq!(h.chart, ChartId::PerfCpu);

        rt.pointer_leave();
        assert!(!rt.frame(2.0 / 60.0));
        assert_eq!(rt.state.chart_hover, None);
    }
}
