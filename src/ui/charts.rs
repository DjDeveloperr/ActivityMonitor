//! High-craft Apple-grade vector telemetry graphs and circular gauge rings built on `rune::Shape`.

use std::collections::VecDeque;
use std::f32::consts::{FRAC_PI_2, TAU};

use cupertino_kit::Theme;
use rune::{Color, El, LineCap, Shape, canvas_with};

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
        let pad_right = 5.0;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        let mut sys_pts = Vec::with_capacity(n);
        let mut total_pts = Vec::with_capacity(n);
        for i in 0..n {
            let x = (i as f32 / (n - 1) as f32) * usable_w;
            let b = (b_vals[i] / scale).clamp(0.0, 1.0);
            let sum = ((b_vals[i] + t_vals[i]) / scale).clamp(0.0, 1.0);
            sys_pts.push([x, h - pad_bot - b * usable_h]);
            total_pts.push([x, h - pad_bot - sum * usable_h]);
        }

        shape = fill_band_smooth(
            shape,
            &total_pts,
            &sys_pts,
            top_color,
            if t.dark { 0.24 } else { 0.20 },
            0.02,
            24,
        );
        shape = fill_area_smooth(
            shape,
            &sys_pts,
            h - pad_bot,
            bottom_color,
            if t.dark { 0.28 } else { 0.22 },
            0.03,
            20,
        );

        let last_top = *total_pts.last().unwrap();
        let last_sys = *sys_pts.last().unwrap();
        shape = shape.stroke(total_pts, 1.75, top_color);
        shape = shape.stroke(sys_pts, 1.4, bottom_color);
        shape = draw_endpoint_dot(shape, last_top, top_color);
        shape = draw_endpoint_dot(shape, last_sys, bottom_color);
        shape
    })
    .w_full()
    .h_full()
}

/// Renders a single-series fixed-scale smooth area chart (Memory Pressure, GPU Utilization).
pub fn pressure_area_chart(series: &VecDeque<f32>, max_val: f32, color: Color, t: Theme) -> El {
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
        let pad_right = 5.0;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        let mut pts = Vec::with_capacity(n);
        for (i, &v) in vals.iter().enumerate() {
            let x = (i as f32 / (n - 1) as f32) * usable_w;
            let norm = (v / scale).clamp(0.0, 1.0);
            pts.push([x, h - pad_bot - norm * usable_h]);
        }

        let last = *pts.last().unwrap();
        shape = fill_area_smooth(
            shape,
            &pts,
            h - pad_bot,
            color,
            if t.dark { 0.28 } else { 0.22 },
            0.015,
            24,
        );
        shape = shape.stroke(pts, 1.75, color);
        shape = draw_endpoint_dot(shape, last, color);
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
        let pad_right = 5.0;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        let mut pts_a = Vec::with_capacity(n);
        let mut pts_b = Vec::with_capacity(n);
        for i in 0..n {
            let x = (i as f32 / (n - 1) as f32) * usable_w;
            pts_a.push([x, h - pad_bot - (a_vals[i] / peak).clamp(0.0, 1.0) * usable_h]);
            pts_b.push([x, h - pad_bot - (b_vals[i] / peak).clamp(0.0, 1.0) * usable_h]);
        }

        let last_a = *pts_a.last().unwrap();
        let last_b = *pts_b.last().unwrap();
        shape = fill_area_smooth(
            shape,
            &pts_a,
            h - pad_bot,
            color_a,
            if t.dark { 0.22 } else { 0.17 },
            0.01,
            24,
        );
        shape = fill_area_smooth(
            shape,
            &pts_b,
            h - pad_bot,
            color_b,
            if t.dark { 0.20 } else { 0.15 },
            0.01,
            24,
        );
        shape = shape.stroke(pts_a, 1.65, color_a);
        shape = shape.stroke(pts_b, 1.55, color_b);
        shape = draw_endpoint_dot(shape, last_a, color_a);
        shape = draw_endpoint_dot(shape, last_b, color_b);
        shape
    })
    .w_full()
    .h_full()
}

/// Auto-scaled single-series smooth area chart (e.g., total system power draw in Watts).
pub fn auto_area_chart(series: &VecDeque<f32>, min_peak: f32, color: Color, t: Theme) -> El {
    let vals: Vec<f32> = series.iter().copied().collect();
    let grid_col = grid_color(t);

    canvas_with(move |[w, h], _dpr| {
        let mut shape = Shape::new().view_box(w, h);
        shape = draw_grid(shape, w, h, grid_col);

        let n = vals.len();
        if n < 2 || w <= 4.0 || h <= 4.0 {
            return shape;
        }
        let scale = (vals.iter().copied().fold(min_peak, f32::max) * 1.15).max(1.0);
        let pad_top = 6.0;
        let pad_bot = 2.0;
        let pad_right = 5.0;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        let mut pts = Vec::with_capacity(n);
        for (i, &v) in vals.iter().enumerate() {
            let x = (i as f32 / (n - 1) as f32) * usable_w;
            let norm = (v / scale).clamp(0.0, 1.0);
            pts.push([x, h - pad_bot - norm * usable_h]);
        }

        let last = *pts.last().unwrap();
        shape = fill_area_smooth(
            shape,
            &pts,
            h - pad_bot,
            color,
            if t.dark { 0.26 } else { 0.20 },
            0.015,
            24,
        );
        shape = shape.stroke(pts, 1.75, color);
        shape = draw_endpoint_dot(shape, last, color);
        shape
    })
    .w_full()
    .h_full()
}

/// Dual-curve thermal trend chart scaled cleanly between 20°C and 100°C.
pub fn dual_temp_chart(
    cpu: &VecDeque<f32>,
    gpu: &VecDeque<f32>,
    cpu_col: Color,
    gpu_col: Color,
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
        let pad_right = 5.0;
        let usable_w = (w - pad_right).max(1.0);
        let usable_h = (h - pad_top - pad_bot).max(1.0);

        let has_cpu = c_vals.iter().any(|&v| v > 1.0);
        let has_gpu = g_vals.iter().any(|&v| v > 1.0);

        if has_cpu {
            let mut pts = Vec::with_capacity(n);
            for (i, &v) in c_vals.iter().enumerate() {
                let x = (i as f32 / (n - 1) as f32) * usable_w;
                let norm = ((v - min_c) / span).clamp(0.0, 1.0);
                pts.push([x, h - pad_bot - norm * usable_h]);
            }
            let last = *pts.last().unwrap();
            shape = fill_area_smooth(shape, &pts, h - pad_bot, cpu_col, 0.20, 0.01, 24);
            shape = shape.stroke(pts, 1.65, cpu_col);
            shape = draw_endpoint_dot(shape, last, cpu_col);
        }
        if has_gpu {
            let mut pts = Vec::with_capacity(n);
            for (i, &v) in g_vals.iter().enumerate() {
                let x = (i as f32 / (n - 1) as f32) * usable_w;
                let norm = ((v - min_c) / span).clamp(0.0, 1.0);
                pts.push([x, h - pad_bot - norm * usable_h]);
            }
            let last = *pts.last().unwrap();
            shape = fill_area_smooth(shape, &pts, h - pad_bot, gpu_col, 0.18, 0.01, 24);
            shape = shape.stroke(pts, 1.65, gpu_col);
            shape = draw_endpoint_dot(shape, last, gpu_col);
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

fn draw_endpoint_dot(mut shape: Shape, pt: [f32; 2], col: Color) -> Shape {
    // Soft outer halo + crisp bright core dot at the latest live sample.
    shape = fill_circle(shape, pt[0], pt[1], 4.5, col.alpha(0.28), 16);
    shape = fill_circle(shape, pt[0], pt[1], 2.2, col, 14);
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
