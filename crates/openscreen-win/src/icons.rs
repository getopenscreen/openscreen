//! Exact Lucide SVG vector path parser & Direct2D (`ID2D1DeviceContext`) renderer.
//!
//! Renders all UI icons from `lucide_data::icon_shapes` rather than hand-approximated geometry.

use crate::lucide_data::{icon_shapes, SvgShape, VectorIcon};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PathCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        x: f32,
        y: f32,
    },
    QuadTo {
        qx: f32,
        qy: f32,
        x: f32,
        y: f32,
    },
    ArcTo {
        rx: f32,
        ry: f32,
        x_rot: f32,
        large_arc: bool,
        sweep: bool,
        x: f32,
        y: f32,
    },
    Close,
}

/// Parse an SVG path `d` attribute into absolute drawing commands (`MoveTo`, `LineTo`,
/// `CubicTo`, `QuadTo`, `ArcTo`, `Close`).
pub fn parse_svg_path(d: &str) -> Result<Vec<PathCmd>, String> {
    let bytes = d.as_bytes();
    let len = bytes.len();
    let mut i = 0_usize;

    let skip_ws_comma = |idx: &mut usize| {
        while *idx < len && (bytes[*idx].is_ascii_whitespace() || bytes[*idx] == b',') {
            *idx += 1;
        }
    };

    let parse_flag = |idx: &mut usize| -> Result<bool, String> {
        skip_ws_comma(idx);
        if *idx >= len {
            return Err("unexpected EOF reading SVG arc flag".into());
        }
        match bytes[*idx] {
            b'0' => {
                *idx += 1;
                Ok(false)
            }
            b'1' => {
                *idx += 1;
                Ok(true)
            }
            other => Err(format!("invalid SVG arc flag `{}`", other as char)),
        }
    };

    let parse_num = |idx: &mut usize| -> Result<f32, String> {
        skip_ws_comma(idx);
        if *idx >= len {
            return Err("unexpected EOF reading number".into());
        }
        let start = *idx;
        if bytes[*idx] == b'+' || bytes[*idx] == b'-' {
            *idx += 1;
        }
        let mut seen_digit = false;
        while *idx < len && bytes[*idx].is_ascii_digit() {
            seen_digit = true;
            *idx += 1;
        }
        if *idx < len && bytes[*idx] == b'.' {
            *idx += 1;
            while *idx < len && bytes[*idx].is_ascii_digit() {
                seen_digit = true;
                *idx += 1;
            }
        }
        if !seen_digit {
            return Err(format!("expected number at byte {start} in `{d}`"));
        }
        if *idx < len && (bytes[*idx] == b'e' || bytes[*idx] == b'E') {
            let exp_start = *idx;
            *idx += 1;
            if *idx < len && (bytes[*idx] == b'+' || bytes[*idx] == b'-') {
                *idx += 1;
            }
            let mut exp_digits = false;
            while *idx < len && bytes[*idx].is_ascii_digit() {
                exp_digits = true;
                *idx += 1;
            }
            if !exp_digits {
                *idx = exp_start;
            }
        }
        let s = &d[start..*idx];
        let v: f32 = s.parse().map_err(|e| format!("bad float `{s}`: {e}"))?;
        if !v.is_finite() {
            return Err(format!("non-finite float `{s}`"));
        }
        Ok(v)
    };

    let has_number_ahead = |idx: usize| -> bool {
        let mut j = idx;
        while j < len && (bytes[j].is_ascii_whitespace() || bytes[j] == b',') {
            j += 1;
        }
        if j >= len {
            return false;
        }
        matches!(bytes[j], b'0'..=b'9' | b'+' | b'-' | b'.')
    };

    let mut cmds = Vec::new();
    let mut cx = 0.0_f32;
    let mut cy = 0.0_f32;
    let mut sx = 0.0_f32;
    let mut sy = 0.0_f32;
    let mut prev_cubic_ctrl: Option<(f32, f32)> = None;
    let mut prev_quad_ctrl: Option<(f32, f32)> = None;
    let mut active_cmd: Option<u8> = None;

    while i < len {
        skip_ws_comma(&mut i);
        if i >= len {
            break;
        }
        let ch = bytes[i];
        let cmd = if ch.is_ascii_alphabetic() {
            i += 1;
            active_cmd = Some(ch);
            ch
        } else if let Some(prev) = active_cmd {
            match prev {
                b'M' => b'L',
                b'm' => b'l',
                other => other,
            }
        } else {
            return Err(format!("expected SVG path command at byte {i} in `{d}`"));
        };

        let rel = cmd.is_ascii_lowercase();
        let abs = cmd.to_ascii_uppercase();

        match abs {
            b'Z' => {
                cmds.push(PathCmd::Close);
                cx = sx;
                cy = sy;
                prev_cubic_ctrl = None;
                prev_quad_ctrl = None;
                active_cmd = None;
            }
            b'M' => {
                let mut first = true;
                loop {
                    let x = parse_num(&mut i)? + if rel { cx } else { 0.0 };
                    let y = parse_num(&mut i)? + if rel { cy } else { 0.0 };
                    if first {
                        cmds.push(PathCmd::MoveTo(x, y));
                        sx = x;
                        sy = y;
                        first = false;
                    } else {
                        cmds.push(PathCmd::LineTo(x, y));
                    }
                    cx = x;
                    cy = y;
                    prev_cubic_ctrl = None;
                    prev_quad_ctrl = None;
                    if !has_number_ahead(i) {
                        break;
                    }
                }
            }
            b'L' => loop {
                let x = parse_num(&mut i)? + if rel { cx } else { 0.0 };
                let y = parse_num(&mut i)? + if rel { cy } else { 0.0 };
                cmds.push(PathCmd::LineTo(x, y));
                cx = x;
                cy = y;
                prev_cubic_ctrl = None;
                prev_quad_ctrl = None;
                if !has_number_ahead(i) {
                    break;
                }
            },
            b'H' => loop {
                let x = parse_num(&mut i)? + if rel { cx } else { 0.0 };
                cmds.push(PathCmd::LineTo(x, cy));
                cx = x;
                prev_cubic_ctrl = None;
                prev_quad_ctrl = None;
                if !has_number_ahead(i) {
                    break;
                }
            },
            b'V' => loop {
                let y = parse_num(&mut i)? + if rel { cy } else { 0.0 };
                cmds.push(PathCmd::LineTo(cx, y));
                cy = y;
                prev_cubic_ctrl = None;
                prev_quad_ctrl = None;
                if !has_number_ahead(i) {
                    break;
                }
            },
            b'C' => loop {
                let bx = if rel { cx } else { 0.0 };
                let by = if rel { cy } else { 0.0 };
                let x1 = parse_num(&mut i)? + bx;
                let y1 = parse_num(&mut i)? + by;
                let x2 = parse_num(&mut i)? + bx;
                let y2 = parse_num(&mut i)? + by;
                let x = parse_num(&mut i)? + bx;
                let y = parse_num(&mut i)? + by;
                cmds.push(PathCmd::CubicTo { x1, y1, x2, y2, x, y });
                prev_cubic_ctrl = Some((x2, y2));
                prev_quad_ctrl = None;
                cx = x;
                cy = y;
                if !has_number_ahead(i) {
                    break;
                }
            },
            b'S' => loop {
                let bx = if rel { cx } else { 0.0 };
                let by = if rel { cy } else { 0.0 };
                let (x1, y1) = match prev_cubic_ctrl {
                    Some((px, py)) => (2.0 * cx - px, 2.0 * cy - py),
                    None => (cx, cy),
                };
                let x2 = parse_num(&mut i)? + bx;
                let y2 = parse_num(&mut i)? + by;
                let x = parse_num(&mut i)? + bx;
                let y = parse_num(&mut i)? + by;
                cmds.push(PathCmd::CubicTo { x1, y1, x2, y2, x, y });
                prev_cubic_ctrl = Some((x2, y2));
                prev_quad_ctrl = None;
                cx = x;
                cy = y;
                if !has_number_ahead(i) {
                    break;
                }
            },
            b'Q' => loop {
                let bx = if rel { cx } else { 0.0 };
                let by = if rel { cy } else { 0.0 };
                let qx = parse_num(&mut i)? + bx;
                let qy = parse_num(&mut i)? + by;
                let x = parse_num(&mut i)? + bx;
                let y = parse_num(&mut i)? + by;
                cmds.push(PathCmd::QuadTo { qx, qy, x, y });
                prev_quad_ctrl = Some((qx, qy));
                prev_cubic_ctrl = None;
                cx = x;
                cy = y;
                if !has_number_ahead(i) {
                    break;
                }
            },
            b'T' => loop {
                let bx = if rel { cx } else { 0.0 };
                let by = if rel { cy } else { 0.0 };
                let (qx, qy) = match prev_quad_ctrl {
                    Some((px, py)) => (2.0 * cx - px, 2.0 * cy - py),
                    None => (cx, cy),
                };
                let x = parse_num(&mut i)? + bx;
                let y = parse_num(&mut i)? + by;
                cmds.push(PathCmd::QuadTo { qx, qy, x, y });
                prev_quad_ctrl = Some((qx, qy));
                prev_cubic_ctrl = None;
                cx = x;
                cy = y;
                if !has_number_ahead(i) {
                    break;
                }
            },
            b'A' => loop {
                let rx = parse_num(&mut i)?.abs();
                let ry = parse_num(&mut i)?.abs();
                let x_rot = parse_num(&mut i)?;
                let large_arc = parse_flag(&mut i)?;
                let sweep = parse_flag(&mut i)?;
                let x = parse_num(&mut i)? + if rel { cx } else { 0.0 };
                let y = parse_num(&mut i)? + if rel { cy } else { 0.0 };
                cmds.push(PathCmd::ArcTo {
                    rx,
                    ry,
                    x_rot,
                    large_arc,
                    sweep,
                    x,
                    y,
                });
                cx = x;
                cy = y;
                prev_cubic_ctrl = None;
                prev_quad_ctrl = None;
                if !has_number_ahead(i) {
                    break;
                }
            },
            other => return Err(format!("unsupported SVG path command `{}`", other as char)),
        }
    }

    Ok(cmds)
}

#[cfg(windows)]
mod win_d2d {
    use std::collections::HashMap;
    use windows::Foundation::Numerics::Matrix3x2;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_BEGIN_HOLLOW,
        D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D_POINT_2F, D2D_RECT_F, D2D_SIZE_F,
    };
    use windows::Win32::Graphics::Direct2D::{
        ID2D1DeviceContext, ID2D1Factory1, ID2D1GeometrySink, ID2D1PathGeometry1,
        ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE,
        D2D1_ARC_SIZE_SMALL, D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE, D2D1_LINE_JOIN_ROUND,
        D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES1, D2D1_SWEEP_DIRECTION_CLOCKWISE,
        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
    };

    use super::{icon_shapes, parse_svg_path, PathCmd, SvgShape, VectorIcon};

    enum CachedIconShape {
        Line { x1: f32, y1: f32, x2: f32, y2: f32 },
        Circle { cx: f32, cy: f32, r: f32 },
        Rect { x: f32, y: f32, width: f32, height: f32, rx: f32 },
        Geometry(ID2D1PathGeometry1),
    }

    /// Pre-parsed canonical `24×24` Lucide `ID2D1PathGeometry` cache — eliminates per-frame
    /// `parse_svg_path`, `CreatePathGeometry`, and `CreateSolidColorBrush` allocations.
    #[derive(Default)]
    pub struct IconGeometryCache {
        entries: HashMap<(u16, bool), Vec<CachedIconShape>>,
    }

    impl IconGeometryCache {
        fn build_shapes(
            factory: &ID2D1Factory1,
            icon: VectorIcon,
            filled: bool,
        ) -> Vec<CachedIconShape> {
            let mut out = Vec::new();
            let begin = if filled {
                D2D1_FIGURE_BEGIN_FILLED
            } else {
                D2D1_FIGURE_BEGIN_HOLLOW
            };
            for &shape in icon_shapes(icon) {
                match shape {
                    SvgShape::Line { x1, y1, x2, y2 } => {
                        out.push(CachedIconShape::Line { x1, y1, x2, y2 });
                    }
                    SvgShape::Circle { cx, cy, r } => {
                        out.push(CachedIconShape::Circle { cx, cy, r });
                    }
                    SvgShape::Rect { x, y, width, height, rx } => {
                        out.push(CachedIconShape::Rect { x, y, width, height, rx });
                    }
                    SvgShape::Polyline(pts) | SvgShape::Polygon(pts) => {
                        if pts.len() < 2 {
                            continue;
                        }
                        let closed = matches!(shape, SvgShape::Polygon(_));
                        let Ok(geom) = (unsafe { factory.CreatePathGeometry() }) else {
                            continue;
                        };
                        let Ok(sink): windows_core::Result<ID2D1GeometrySink> =
                            (unsafe { geom.Open() })
                        else {
                            continue;
                        };
                        unsafe {
                            sink.BeginFigure(D2D_POINT_2F { x: pts[0].0, y: pts[0].1 }, begin);
                            for &(px, py) in &pts[1..] {
                                sink.AddLine(D2D_POINT_2F { x: px, y: py });
                            }
                            sink.EndFigure(if closed {
                                D2D1_FIGURE_END_CLOSED
                            } else {
                                D2D1_FIGURE_END_OPEN
                            });
                            if sink.Close().is_ok() {
                                out.push(CachedIconShape::Geometry(geom));
                            }
                        }
                    }
                    SvgShape::Path(d) => {
                        let Ok(cmds) = parse_svg_path(d) else {
                            continue;
                        };
                        let Ok(geom) = (unsafe { factory.CreatePathGeometry() }) else {
                            continue;
                        };
                        let Ok(sink): windows_core::Result<ID2D1GeometrySink> =
                            (unsafe { geom.Open() })
                        else {
                            continue;
                        };
                        let mut in_figure = false;
                        let mut cur_x = 0.0_f32;
                        let mut cur_y = 0.0_f32;
                        unsafe {
                            for cmd in cmds {
                                match cmd {
                                    PathCmd::MoveTo(x, y) => {
                                        if in_figure {
                                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                                        }
                                        sink.BeginFigure(D2D_POINT_2F { x, y }, begin);
                                        in_figure = true;
                                        cur_x = x;
                                        cur_y = y;
                                    }
                                    PathCmd::LineTo(x, y) => {
                                        if !in_figure {
                                            sink.BeginFigure(
                                                D2D_POINT_2F { x: cur_x, y: cur_y },
                                                begin,
                                            );
                                            in_figure = true;
                                        }
                                        sink.AddLine(D2D_POINT_2F { x, y });
                                        cur_x = x;
                                        cur_y = y;
                                    }
                                    PathCmd::CubicTo { x1, y1, x2, y2, x, y } => {
                                        if !in_figure {
                                            sink.BeginFigure(
                                                D2D_POINT_2F { x: cur_x, y: cur_y },
                                                begin,
                                            );
                                            in_figure = true;
                                        }
                                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                                            point1: D2D_POINT_2F { x: x1, y: y1 },
                                            point2: D2D_POINT_2F { x: x2, y: y2 },
                                            point3: D2D_POINT_2F { x, y },
                                        });
                                        cur_x = x;
                                        cur_y = y;
                                    }
                                    PathCmd::QuadTo { qx, qy, x, y } => {
                                        if !in_figure {
                                            sink.BeginFigure(
                                                D2D_POINT_2F { x: cur_x, y: cur_y },
                                                begin,
                                            );
                                            in_figure = true;
                                        }
                                        let c1x = cur_x + (2.0 / 3.0) * (qx - cur_x);
                                        let c1y = cur_y + (2.0 / 3.0) * (qy - cur_y);
                                        let c2x = x + (2.0 / 3.0) * (qx - x);
                                        let c2y = y + (2.0 / 3.0) * (qy - y);
                                        sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                                            point1: D2D_POINT_2F { x: c1x, y: c1y },
                                            point2: D2D_POINT_2F { x: c2x, y: c2y },
                                            point3: D2D_POINT_2F { x, y },
                                        });
                                        cur_x = x;
                                        cur_y = y;
                                    }
                                    PathCmd::ArcTo {
                                        rx,
                                        ry,
                                        x_rot,
                                        large_arc,
                                        sweep,
                                        x,
                                        y,
                                    } => {
                                        if !in_figure {
                                            sink.BeginFigure(
                                                D2D_POINT_2F { x: cur_x, y: cur_y },
                                                begin,
                                            );
                                            in_figure = true;
                                        }
                                        if rx <= 0.0 || ry <= 0.0 {
                                            sink.AddLine(D2D_POINT_2F { x, y });
                                        } else {
                                            sink.AddArc(&D2D1_ARC_SEGMENT {
                                                point: D2D_POINT_2F { x, y },
                                                size: D2D_SIZE_F { width: rx, height: ry },
                                                rotationAngle: x_rot,
                                                sweepDirection: if sweep {
                                                    D2D1_SWEEP_DIRECTION_CLOCKWISE
                                                } else {
                                                    D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                                                },
                                                arcSize: if large_arc {
                                                    D2D1_ARC_SIZE_LARGE
                                                } else {
                                                    D2D1_ARC_SIZE_SMALL
                                                },
                                            });
                                        }
                                        cur_x = x;
                                        cur_y = y;
                                    }
                                    PathCmd::Close => {
                                        if in_figure {
                                            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                                            in_figure = false;
                                        }
                                    }
                                }
                            }
                            if in_figure {
                                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                            }
                            if sink.Close().is_ok() {
                                out.push(CachedIconShape::Geometry(geom));
                            }
                        }
                    }
                }
            }
            out
        }

        /// Draw a pre-cached 24×24 icon geometry transformed into `(cx, cy, size)`.
        ///
        /// # Safety
        /// `d2d` must be inside an active `BeginDraw` / `EndDraw` pair on the matching device.
        #[allow(clippy::too_many_arguments)]
        pub unsafe fn draw_cached(
            &mut self,
            d2d: &ID2D1DeviceContext,
            factory: &ID2D1Factory1,
            stroke_style: Option<&ID2D1StrokeStyle>,
            icon: VectorIcon,
            cx: f32,
            cy: f32,
            size: f32,
            brush: &ID2D1SolidColorBrush,
            filled: bool,
        ) {
            if size <= 0.5 {
                return;
            }
            let key = (icon as u16, filled);
            let shapes = self
                .entries
                .entry(key)
                .or_insert_with(|| Self::build_shapes(factory, icon, filled));
            let s = size / 24.0;
            let sw_local = (1.9 * s).clamp(1.2, 2.35) / s;
            let x0 = cx - size * 0.5;
            let y0 = cy - size * 0.5;
            let mut prev_xf = Matrix3x2::identity();
            d2d.GetTransform(&mut prev_xf);
            let local_xf = Matrix3x2 {
                M11: s,
                M12: 0.0,
                M21: 0.0,
                M22: s,
                M31: x0,
                M32: y0,
            };
            let combined = Matrix3x2 {
                M11: local_xf.M11 * prev_xf.M11 + local_xf.M12 * prev_xf.M21,
                M12: local_xf.M11 * prev_xf.M12 + local_xf.M12 * prev_xf.M22,
                M21: local_xf.M21 * prev_xf.M11 + local_xf.M22 * prev_xf.M21,
                M22: local_xf.M21 * prev_xf.M12 + local_xf.M22 * prev_xf.M22,
                M31: local_xf.M31 * prev_xf.M11 + local_xf.M32 * prev_xf.M21 + prev_xf.M31,
                M32: local_xf.M31 * prev_xf.M12 + local_xf.M32 * prev_xf.M22 + prev_xf.M32,
            };
            d2d.SetTransform(&combined);
            for shape in shapes.iter() {
                match shape {
                    CachedIconShape::Line { x1, y1, x2, y2 } => {
                        d2d.DrawLine(
                            D2D_POINT_2F { x: *x1, y: *y1 },
                            D2D_POINT_2F { x: *x2, y: *y2 },
                            brush,
                            sw_local,
                            stroke_style,
                        );
                    }
                    CachedIconShape::Circle { cx: ccx, cy: ccy, r } => {
                        let ell = D2D1_ELLIPSE {
                            point: D2D_POINT_2F { x: *ccx, y: *ccy },
                            radiusX: *r,
                            radiusY: *r,
                        };
                        if filled {
                            d2d.FillEllipse(&ell, brush);
                        } else {
                            d2d.DrawEllipse(&ell, brush, sw_local, stroke_style);
                        }
                    }
                    CachedIconShape::Rect { x, y, width, height, rx } => {
                        let rr = D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: *x,
                                top: *y,
                                right: *x + *width,
                                bottom: *y + *height,
                            },
                            radiusX: *rx,
                            radiusY: *rx,
                        };
                        if filled {
                            d2d.FillRoundedRectangle(&rr, brush);
                        } else {
                            d2d.DrawRoundedRectangle(&rr, brush, sw_local, stroke_style);
                        }
                    }
                    CachedIconShape::Geometry(geom) => {
                        if filled {
                            d2d.FillGeometry(geom, brush, None);
                        }
                        d2d.DrawGeometry(geom, brush, sw_local, stroke_style);
                    }
                }
            }
            d2d.SetTransform(&prev_xf);
        }
    }

    pub fn round_stroke_style(factory: &ID2D1Factory1) -> Option<ID2D1StrokeStyle> {
        let props = D2D1_STROKE_STYLE_PROPERTIES1 {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            dashCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 2.0,
            ..Default::default()
        };
        unsafe { factory.CreateStrokeStyle(&props, None) }
            .ok()
            .map(Into::into)
    }

    #[derive(Clone, Copy)]
    pub struct IconPlacement {
        pub cx: f32,
        pub cy: f32,
        pub size: f32,
        pub color: crate::theme::RgbaColor,
    }

    pub fn draw_icon_at(
        d2d: &ID2D1DeviceContext,
        factory: &ID2D1Factory1,
        stroke_style: Option<&ID2D1StrokeStyle>,
        icon: VectorIcon,
        place: IconPlacement,
    ) {
        draw_icon_styled(d2d, factory, stroke_style, icon, place, false);
    }

    pub fn draw_icon_filled_at(
        d2d: &ID2D1DeviceContext,
        factory: &ID2D1Factory1,
        stroke_style: Option<&ID2D1StrokeStyle>,
        icon: VectorIcon,
        place: IconPlacement,
    ) {
        draw_icon_styled(d2d, factory, stroke_style, icon, place, true);
    }

    fn draw_icon_styled(
        d2d: &ID2D1DeviceContext,
        factory: &ID2D1Factory1,
        stroke_style: Option<&ID2D1StrokeStyle>,
        icon: VectorIcon,
        place: IconPlacement,
        filled: bool,
    ) {
        let IconPlacement {
            cx,
            cy,
            size,
            color,
        } = place;
        let Ok(brush) = (unsafe {
            d2d.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: color.r,
                    g: color.g,
                    b: color.b,
                    a: color.a,
                },
                None,
            )
        }) else {
            return;
        };
        let s = size / 24.0;
        let sw = (1.9 * s).clamp(1.2, 2.35);
        let x0 = cx - size * 0.5;
        let y0 = cy - size * 0.5;
        let pt = |nx: f32, ny: f32| D2D_POINT_2F {
            x: x0 + nx * s,
            y: y0 + ny * s,
        };

        for &shape in icon_shapes(icon) {
            match shape {
                SvgShape::Line { x1, y1, x2, y2 } => unsafe {
                    d2d.DrawLine(pt(x1, y1), pt(x2, y2), &brush, sw, stroke_style);
                },
                SvgShape::Circle { cx: ccx, cy: ccy, r } => unsafe {
                    let ell = D2D1_ELLIPSE {
                        point: pt(ccx, ccy),
                        radiusX: r * s,
                        radiusY: r * s,
                    };
                    if filled {
                        d2d.FillEllipse(&ell, &brush);
                    } else {
                        d2d.DrawEllipse(&ell, &brush, sw, stroke_style);
                    }
                },
                SvgShape::Rect {
                    x,
                    y,
                    width,
                    height,
                    rx,
                } => unsafe {
                    let rr = D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x0 + x * s,
                            top: y0 + y * s,
                            right: x0 + (x + width) * s,
                            bottom: y0 + (y + height) * s,
                        },
                        radiusX: rx * s,
                        radiusY: rx * s,
                    };
                    if filled {
                        d2d.FillRoundedRectangle(&rr, &brush);
                    } else {
                        d2d.DrawRoundedRectangle(&rr, &brush, sw, stroke_style);
                    }
                },
                SvgShape::Polyline(pts) | SvgShape::Polygon(pts) => {
                    if pts.len() < 2 {
                        continue;
                    }
                    let closed = matches!(shape, SvgShape::Polygon(_));
                    let Ok(geom) = (unsafe { factory.CreatePathGeometry() }) else {
                        continue;
                    };
                    let Ok(sink): windows_core::Result<ID2D1GeometrySink> =
                        (unsafe { geom.Open() })
                    else {
                        continue;
                    };
                    unsafe {
                        let begin = if filled {
                            D2D1_FIGURE_BEGIN_FILLED
                        } else {
                            D2D1_FIGURE_BEGIN_HOLLOW
                        };
                        sink.BeginFigure(pt(pts[0].0, pts[0].1), begin);
                        for &(px, py) in &pts[1..] {
                            sink.AddLine(pt(px, py));
                        }
                        sink.EndFigure(if closed {
                            D2D1_FIGURE_END_CLOSED
                        } else {
                            D2D1_FIGURE_END_OPEN
                        });
                        let _ = sink.Close();
                        if filled {
                            d2d.FillGeometry(&geom, &brush, None);
                        }
                        d2d.DrawGeometry(&geom, &brush, sw, stroke_style);
                    }
                }
                SvgShape::Path(d) => {
                    let Ok(cmds) = parse_svg_path(d) else {
                        continue;
                    };
                    let Ok(geom) = (unsafe { factory.CreatePathGeometry() }) else {
                        continue;
                    };
                    let Ok(sink): windows_core::Result<ID2D1GeometrySink> =
                        (unsafe { geom.Open() })
                    else {
                        continue;
                    };
                    let mut in_figure = false;
                    let mut cur_x = 0.0_f32;
                    let mut cur_y = 0.0_f32;
                    unsafe {
                        let begin = if filled {
                            D2D1_FIGURE_BEGIN_FILLED
                        } else {
                            D2D1_FIGURE_BEGIN_HOLLOW
                        };
                        for cmd in cmds {
                            match cmd {
                                PathCmd::MoveTo(x, y) => {
                                    if in_figure {
                                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                                    }
                                    sink.BeginFigure(pt(x, y), begin);
                                    in_figure = true;
                                    cur_x = x;
                                    cur_y = y;
                                }
                                PathCmd::LineTo(x, y) => {
                                    if !in_figure {
                                        sink.BeginFigure(pt(cur_x, cur_y), begin);
                                        in_figure = true;
                                    }
                                    sink.AddLine(pt(x, y));
                                    cur_x = x;
                                    cur_y = y;
                                }
                                PathCmd::CubicTo { x1, y1, x2, y2, x, y } => {
                                    if !in_figure {
                                        sink.BeginFigure(pt(cur_x, cur_y), begin);
                                        in_figure = true;
                                    }
                                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                                        point1: pt(x1, y1),
                                        point2: pt(x2, y2),
                                        point3: pt(x, y),
                                    });
                                    cur_x = x;
                                    cur_y = y;
                                }
                                PathCmd::QuadTo { qx, qy, x, y } => {
                                    if !in_figure {
                                        sink.BeginFigure(pt(cur_x, cur_y), begin);
                                        in_figure = true;
                                    }
                                    // Exact quadratic -> cubic Bezier degree elevation
                                    let c1x = cur_x + (2.0 / 3.0) * (qx - cur_x);
                                    let c1y = cur_y + (2.0 / 3.0) * (qy - cur_y);
                                    let c2x = x + (2.0 / 3.0) * (qx - x);
                                    let c2y = y + (2.0 / 3.0) * (qy - y);
                                    sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                                        point1: pt(c1x, c1y),
                                        point2: pt(c2x, c2y),
                                        point3: pt(x, y),
                                    });
                                    cur_x = x;
                                    cur_y = y;
                                }
                                PathCmd::ArcTo {
                                    rx,
                                    ry,
                                    x_rot,
                                    large_arc,
                                    sweep,
                                    x,
                                    y,
                                } => {
                                    if !in_figure {
                                        sink.BeginFigure(pt(cur_x, cur_y), begin);
                                        in_figure = true;
                                    }
                                    if rx <= 0.0 || ry <= 0.0 {
                                        sink.AddLine(pt(x, y));
                                    } else {
                                        sink.AddArc(&D2D1_ARC_SEGMENT {
                                            point: pt(x, y),
                                            size: D2D_SIZE_F {
                                                width: rx * s,
                                                height: ry * s,
                                            },
                                            rotationAngle: x_rot,
                                            sweepDirection: if sweep {
                                                D2D1_SWEEP_DIRECTION_CLOCKWISE
                                            } else {
                                                D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                                            },
                                            arcSize: if large_arc {
                                                D2D1_ARC_SIZE_LARGE
                                            } else {
                                                D2D1_ARC_SIZE_SMALL
                                            },
                                        });
                                    }
                                    cur_x = x;
                                    cur_y = y;
                                }
                                PathCmd::Close => {
                                    if in_figure {
                                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                                        in_figure = false;
                                    }
                                }
                            }
                        }
                        if in_figure {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        let _ = sink.Close();
                        if filled {
                            d2d.FillGeometry(&geom, &brush, None);
                        }
                        d2d.DrawGeometry(&geom, &brush, sw, stroke_style);
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
pub use win_d2d::{
    draw_icon_at, draw_icon_filled_at, round_stroke_style, IconGeometryCache, IconPlacement,
};
pub use crate::lucide_data::VectorIcon as LucideVectorIcon;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lucide_data::{icon_shapes, SvgShape, ALL_VECTOR_ICONS};

    #[test]
    fn all_lucide_icon_paths_parse_cleanly() {
        assert!(ALL_VECTOR_ICONS.len() >= 60);
        for &icon in ALL_VECTOR_ICONS {
            let shapes = icon_shapes(icon);
            assert!(!shapes.is_empty(), "{icon:?} has no shapes");
            for &shape in shapes {
                if let SvgShape::Path(d) = shape {
                    let cmds = parse_svg_path(d)
                        .unwrap_or_else(|e| panic!("Failed to parse SVG path for {icon:?}: {d} -> {e}"));
                    assert!(!cmds.is_empty(), "{icon:?} parsed empty commands for {d}");
                }
            }
        }
    }
}
