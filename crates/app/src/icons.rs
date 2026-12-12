//! Icons for the command bar, tree and view tools, drawn in code on a 24-unit grid. No
//! downloaded or third-party pictures.
use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    // Files and editing.
    New,
    Open,
    Save,
    Undo,
    Redo,
    Rebuild,
    Home,
    // Features.
    Sketch,
    Extrude,
    Cut,
    Revolve,
    RevolvedCut,
    Sweep,
    Loft,
    Fillet,
    Chamfer,
    Shell,
    Hole,
    LinearPattern,
    CircularPattern,
    Mirror,
    Plane,
    ImportPart,
    Material,
    // Sketch tools.
    Line,
    CentreLine,
    Rectangle,
    CentreRectangle,
    Circle,
    Arc,
    Polygon,
    Slot,
    Spline,
    Point,
    Trim,
    Offset,
    Dimension,
    Relations,
    Ok,
    Cancel,
    // Simulation.
    Fixture,
    Force,
    Pressure,
    Torque,
    Gravity,
    PointMass,
    Spin,
    LoadCase,
    Analyze,
    Verify,
    Pause,
    Stop,
    Deformed,
    Section,
    // Optimization and the design space.
    Optimize,
    DesignSpace,
    Select,
    Brush,
    RoleSolid,
    RoleKeep,
    RoleHole,
    Snap,
    // Tests, drawings and reports.
    RunTest,
    Table,
    Drawing,
    Dxf,
    Stl,
    Obj,
    Pdf,
    Html,
    // View and tree.
    Fit,
    Views,
    Display,
    Results,
    Marks,
    Part,
    Origin,
}

/// Paints `icon` centred in `rect` in `color`.
pub fn paint(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    match icon {
        Icon::Redo => draw(p, rect, Icon::Undo, color, true),
        _ => draw(p, rect, icon, color, false),
    }
}

/// The blue-to-red results colours, for the few icons that show a plot.
const FRINGE: [Color32; 5] = [
    Color32::from_rgb(0, 0, 255),
    Color32::from_rgb(0, 200, 255),
    Color32::from_rgb(0, 200, 0),
    Color32::from_rgb(240, 210, 0),
    Color32::from_rgb(230, 0, 0),
];

fn draw(p: &Painter, rect: Rect, icon: Icon, color: Color32, flip: bool) {
    let s = rect.width().min(rect.height());
    let o = rect.center() - Vec2::splat(s / 2.0);
    let k = s / 24.0;
    let at = |x: f32, y: f32| -> Pos2 {
        let x = if flip { 24.0 - x } else { x };
        o + Vec2::new(x, y) * k
    };
    let w = (1.6 * k).max(1.0);
    let line = Stroke::new(w, color);
    let thin = Stroke::new((w * 0.6).max(0.8), color);
    let soft = color.gamma_multiply(0.22);
    let none = Stroke::NONE;
    let fade = color.a() as f32 / 255.0;
    let seg = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([at(a.0, a.1), at(b.0, b.1)], line);
    };
    let thin_seg = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([at(a.0, a.1), at(b.0, b.1)], thin);
    };
    let dashed = |a: (f32, f32), b: (f32, f32)| {
        let (pa, pb) = (at(a.0, a.1), at(b.0, b.1));
        let n = ((pb - pa).length() / (3.0 * k)).max(1.0) as usize;
        for i in (0..n).step_by(2) {
            let t0 = i as f32 / n as f32;
            let t1 = ((i + 1) as f32 / n as f32).min(1.0);
            p.line_segment([pa.lerp(pb, t0), pa.lerp(pb, t1)], thin);
        }
    };
    let pts = |q: &[(f32, f32)]| -> Vec<Pos2> { q.iter().map(|v| at(v.0, v.1)).collect() };
    let path = |q: &[(f32, f32)]| {
        p.add(Shape::line(pts(q), line));
    };
    let closed = |q: &[(f32, f32)]| {
        p.add(Shape::closed_line(pts(q), line));
    };
    // Convex shapes only.
    let fill = |q: &[(f32, f32)], c: Color32| {
        p.add(Shape::convex_polygon(pts(q), c, none));
    };
    let shape = |q: &[(f32, f32)], c: Color32| {
        p.add(Shape::convex_polygon(pts(q), c, line));
    };
    let rect_at =
        |x0: f32, y0: f32, x1: f32, y1: f32| -> Rect { Rect::from_two_pos(at(x0, y0), at(x1, y1)) };
    let frame = |x0: f32, y0: f32, x1: f32, y1: f32| {
        p.rect_stroke(
            rect_at(x0, y0, x1, y1),
            0.0,
            line,
            eframe::egui::StrokeKind::Middle,
        );
    };
    let block = |x0: f32, y0: f32, x1: f32, y1: f32, c: Color32| {
        p.rect_filled(rect_at(x0, y0, x1, y1), 0.0, c);
    };
    let circle = |x: f32, y: f32, r: f32| {
        p.circle_stroke(at(x, y), r * k, line);
    };
    let dot = |x: f32, y: f32, r: f32| {
        p.circle_filled(at(x, y), r * k, color);
    };
    // Points along an ellipse, angles in degrees, y down.
    let arc_pts = |cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32| -> Vec<(f32, f32)> {
        let n = 18;
        (0..=n)
            .map(|i| {
                let a = (a0 + (a1 - a0) * i as f32 / n as f32).to_radians();
                (cx + rx * a.cos(), cy + ry * a.sin())
            })
            .collect()
    };
    let arc = |cx: f32, cy: f32, rx: f32, ry: f32, a0: f32, a1: f32| {
        path(&arc_pts(cx, cy, rx, ry, a0, a1));
    };
    let head = |from: (f32, f32), tip: (f32, f32)| {
        let d = Vec2::new(tip.0 - from.0, tip.1 - from.1).normalized() * 4.0;
        let side = Vec2::new(-d.y, d.x) * 0.75;
        let back = (tip.0 - d.x, tip.1 - d.y);
        fill(
            &[
                tip,
                (back.0 + side.x, back.1 + side.y),
                (back.0 - side.x, back.1 - side.y),
            ],
            color,
        );
    };
    let arrow = |from: (f32, f32), tip: (f32, f32)| {
        let d = Vec2::new(tip.0 - from.0, tip.1 - from.1).normalized() * 3.0;
        seg(from, (tip.0 - d.x, tip.1 - d.y));
        head(from, tip);
    };
    // A box seen from above and to the right: front square, top and side.
    let cube = |x: f32, y: f32, size: f32, depth: f32, filled: bool| {
        let (x1, y1) = (x + size, y + size);
        let top = [
            (x, y),
            (x + depth, y - depth),
            (x1 + depth, y - depth),
            (x1, y),
        ];
        let side = [
            (x1, y),
            (x1 + depth, y - depth),
            (x1 + depth, y1 - depth),
            (x1, y1),
        ];
        let front = [(x, y), (x1, y), (x1, y1), (x, y1)];
        if filled {
            fill(&top, color.gamma_multiply(0.35));
            fill(&side, color.gamma_multiply(0.55));
            fill(&front, soft);
        }
        closed(&top);
        closed(&side);
        closed(&front);
    };
    let page = |lines: usize| {
        closed(&[
            (6.0, 3.0),
            (14.0, 3.0),
            (18.0, 7.0),
            (18.0, 21.0),
            (6.0, 21.0),
        ]);
        path(&[(14.0, 3.0), (14.0, 7.0), (18.0, 7.0)]);
        for i in 0..lines {
            let y = 11.0 + 3.0 * i as f32;
            thin_seg((9.0, y), (15.0, y));
        }
    };
    let fringe = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let h = (y1 - y0) / 5.0;
        for (i, c) in FRINGE.iter().rev().enumerate() {
            let y = y0 + h * i as f32;
            block(x0, y, x1, y + h, c.gamma_multiply(fade));
        }
        frame(x0, y0, x1, y1);
    };
    match icon {
        Icon::New => page(0),
        Icon::Open => {
            closed(&[
                (3.0, 6.0),
                (9.0, 6.0),
                (11.0, 8.0),
                (20.0, 8.0),
                (20.0, 19.0),
                (3.0, 19.0),
            ]);
            shape(
                &[(6.0, 12.0), (22.0, 12.0), (20.0, 19.0), (3.0, 19.0)],
                soft,
            );
        }
        Icon::Save => {
            closed(&[
                (4.0, 4.0),
                (17.0, 4.0),
                (20.0, 7.0),
                (20.0, 20.0),
                (4.0, 20.0),
            ]);
            frame(8.0, 4.0, 15.0, 9.0);
            block(7.0, 13.0, 17.0, 20.0, soft);
            frame(7.0, 13.0, 17.0, 20.0);
        }
        Icon::Undo | Icon::Redo => {
            let mut q = vec![(5.0, 9.0), (14.0, 9.0)];
            q.extend(arc_pts(14.0, 14.0, 5.0, 5.0, -90.0, 90.0));
            q.push((8.0, 19.0));
            path(&q);
            head((9.0, 9.0), (4.0, 9.0));
        }
        Icon::Rebuild => {
            arc(12.0, 12.0, 7.0, 7.0, 200.0, 340.0);
            head((16.5, 6.0), (19.5, 10.5));
            arc(12.0, 12.0, 7.0, 7.0, 20.0, 160.0);
            head((7.5, 18.0), (4.5, 13.5));
        }
        Icon::Home => {
            closed(&[
                (4.0, 11.0),
                (12.0, 4.0),
                (20.0, 11.0),
                (18.0, 11.0),
                (18.0, 20.0),
                (6.0, 20.0),
                (6.0, 11.0),
            ]);
            block(10.0, 14.0, 14.0, 20.0, soft);
            frame(10.0, 14.0, 14.0, 20.0);
        }
        Icon::Sketch => {
            dashed((3.0, 21.0), (21.0, 21.0));
            closed(&[
                (5.0, 19.0),
                (6.0, 15.0),
                (16.0, 5.0),
                (19.0, 8.0),
                (9.0, 18.0),
            ]);
            seg((14.0, 7.0), (17.0, 10.0));
            fill(&[(5.0, 19.0), (6.0, 15.0), (9.0, 18.0)], color);
        }
        Icon::Extrude => {
            fill(
                &[(3.0, 21.0), (7.0, 17.0), (15.0, 17.0), (11.0, 21.0)],
                soft,
            );
            cube(3.0, 11.0, 8.0, 4.0, true);
            arrow((19.0, 21.0), (19.0, 3.0));
        }
        Icon::Cut => {
            cube(3.0, 9.0, 11.0, 5.0, true);
            p.rect_filled(
                rect_at(6.0, 13.0, 11.0, 17.0),
                0.0,
                color.gamma_multiply(0.6),
            );
            arrow((20.0, 3.0), (20.0, 19.0));
        }
        Icon::Revolve | Icon::RevolvedCut => {
            dashed((8.0, 2.0), (8.0, 22.0));
            if icon == Icon::Revolve {
                shape(&[(8.0, 6.0), (14.0, 6.0), (14.0, 15.0), (8.0, 15.0)], soft);
            } else {
                closed(&[(8.0, 6.0), (14.0, 10.0), (8.0, 15.0)]);
            }
            let q = arc_pts(8.0, 18.0, 12.0, 3.5, 200.0, 520.0);
            path(&q[..q.len() - 2]);
            head(q[q.len() - 3], q[q.len() - 1]);
        }
        Icon::Sweep => {
            circle(5.0, 18.0, 3.0);
            let q: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0;
                    (
                        5.0 + 16.0 * t,
                        18.0 - 14.0 * t + 6.0 * (t * std::f32::consts::PI).sin(),
                    )
                })
                .collect();
            for w in q.windows(2).step_by(2) {
                thin_seg(w[0], w[1]);
            }
            fill(&[(17.0, 3.0), (22.0, 5.0), (20.0, 8.0), (15.0, 6.0)], soft);
            closed(&[(17.0, 3.0), (22.0, 5.0), (20.0, 8.0), (15.0, 6.0)]);
        }
        Icon::Loft => {
            closed(&[(9.0, 4.0), (16.0, 4.0), (14.0, 8.0), (7.0, 8.0)]);
            shape(
                &[(5.0, 16.0), (21.0, 16.0), (18.0, 21.0), (3.0, 21.0)],
                soft,
            );
            thin_seg((7.0, 8.0), (3.0, 21.0));
            thin_seg((16.0, 4.0), (21.0, 16.0));
            thin_seg((14.0, 8.0), (18.0, 21.0));
        }
        Icon::Fillet => {
            let mut q = vec![(4.0, 21.0), (4.0, 13.0)];
            q.extend(arc_pts(13.0, 13.0, 9.0, 9.0, 180.0, 270.0));
            q.push((21.0, 4.0));
            path(&q);
            dashed((4.0, 13.0), (4.0, 4.0));
            dashed((4.0, 4.0), (13.0, 4.0));
        }
        Icon::Chamfer => {
            path(&[(4.0, 21.0), (4.0, 12.0), (12.0, 4.0), (21.0, 4.0)]);
            dashed((4.0, 12.0), (4.0, 4.0));
            dashed((4.0, 4.0), (12.0, 4.0));
        }
        Icon::Shell => {
            cube(3.0, 9.0, 12.0, 6.0, true);
            fill(
                &[(6.5, 7.5), (9.0, 5.0), (19.0, 5.0), (16.5, 7.5)],
                color.gamma_multiply(0.7),
            );
        }
        Icon::Hole => {
            shape(&[(2.0, 17.0), (8.0, 9.0), (22.0, 9.0), (16.0, 17.0)], soft);
            p.add(Shape::ellipse_filled(
                at(12.0, 13.0),
                Vec2::new(4.0, 2.0) * k,
                color,
            ));
            dashed((8.0, 13.0), (8.0, 22.0));
            dashed((16.0, 13.0), (16.0, 22.0));
        }
        Icon::LinearPattern => {
            block(3.0, 9.0, 8.0, 14.0, color);
            for x in [10.0, 17.0] {
                frame(x, 9.0, x + 5.0, 14.0);
            }
            thin_seg((3.0, 18.0), (21.0, 18.0));
            head((16.0, 18.0), (22.0, 18.0));
        }
        Icon::CircularPattern => {
            for i in 0..12 {
                if i % 2 == 0 {
                    let a0 = 30.0 * i as f32;
                    p.add(Shape::line(
                        pts(&arc_pts(12.0, 12.0, 7.0, 7.0, a0, a0 + 30.0)),
                        thin,
                    ));
                }
            }
            for i in 0..6 {
                let a = (60.0 * i as f32 - 90.0).to_radians();
                let (x, y) = (12.0 + 7.0 * a.cos(), 12.0 + 7.0 * a.sin());
                if i == 0 {
                    dot(x, y, 2.6);
                } else {
                    circle(x, y, 2.0);
                }
            }
        }
        Icon::Mirror => {
            dashed((12.0, 2.0), (12.0, 22.0));
            shape(&[(3.0, 19.0), (10.0, 19.0), (10.0, 6.0)], soft);
            closed(&[(21.0, 19.0), (14.0, 19.0), (14.0, 6.0)]);
        }
        Icon::Plane => {
            shape(&[(2.0, 18.0), (8.0, 6.0), (22.0, 6.0), (16.0, 18.0)], soft);
        }
        Icon::ImportPart => {
            path(&[(4.0, 12.0), (4.0, 20.0), (20.0, 20.0), (20.0, 12.0)]);
            arrow((12.0, 2.0), (12.0, 16.0));
        }
        Icon::Material => {
            // An I-beam's section.
            closed(&[
                (5.0, 4.0),
                (19.0, 4.0),
                (19.0, 8.0),
                (14.0, 8.0),
                (14.0, 16.0),
                (19.0, 16.0),
                (19.0, 20.0),
                (5.0, 20.0),
                (5.0, 16.0),
                (10.0, 16.0),
                (10.0, 8.0),
                (5.0, 8.0),
            ]);
            block(10.0, 8.0, 14.0, 16.0, soft);
        }
        Icon::Line => {
            seg((5.0, 19.0), (19.0, 5.0));
            block(3.0, 17.0, 7.0, 21.0, color);
            block(17.0, 3.0, 21.0, 7.0, color);
        }
        Icon::CentreLine => {
            for (a, b) in [(2.0, 6.0), (8.0, 10.0), (12.0, 16.0), (18.0, 20.0)] {
                seg((a, 24.0 - a), (b, 24.0 - b));
            }
        }
        Icon::Rectangle | Icon::CentreRectangle => {
            frame(4.0, 6.0, 20.0, 18.0);
            if icon == Icon::CentreRectangle {
                dashed((4.0, 6.0), (20.0, 18.0));
                dot(12.0, 12.0, 1.8);
            } else {
                for (x, y) in [(4.0, 6.0), (20.0, 18.0)] {
                    dot(x, y, 1.8);
                }
            }
        }
        Icon::Circle => {
            circle(12.0, 12.0, 8.0);
            dot(12.0, 12.0, 1.6);
        }
        Icon::Arc => {
            arc(12.0, 17.0, 8.0, 8.0, 180.0, 360.0);
            for (x, y) in [(4.0, 17.0), (12.0, 9.0), (20.0, 17.0)] {
                dot(x, y, 1.8);
            }
        }
        Icon::Polygon => {
            let q: Vec<(f32, f32)> = (0..6)
                .map(|i| {
                    let a = (60.0 * i as f32).to_radians();
                    (12.0 + 8.5 * a.cos(), 12.0 + 8.5 * a.sin())
                })
                .collect();
            closed(&q);
        }
        Icon::Slot => {
            let mut q = arc_pts(8.0, 12.0, 4.5, 4.5, 90.0, 270.0);
            q.extend(arc_pts(16.0, 12.0, 4.5, 4.5, -90.0, 90.0));
            closed(&q);
            dot(8.0, 12.0, 1.4);
            dot(16.0, 12.0, 1.4);
        }
        Icon::Spline => {
            let b = |t: f32| {
                let u = 1.0 - t;
                let (a, c1, c2, d) = ((3.0, 18.0), (8.0, 0.0), (16.0, 26.0), (21.0, 6.0));
                (
                    u * u * u * a.0
                        + 3.0 * u * u * t * c1.0
                        + 3.0 * u * t * t * c2.0
                        + t * t * t * d.0,
                    u * u * u * a.1
                        + 3.0 * u * u * t * c1.1
                        + 3.0 * u * t * t * c2.1
                        + t * t * t * d.1,
                )
            };
            path(&(0..=20).map(|i| b(i as f32 / 20.0)).collect::<Vec<_>>());
            for (x, y) in [(3.0, 18.0), (21.0, 6.0)] {
                dot(x, y, 1.8);
            }
        }
        Icon::Point => {
            dot(12.0, 12.0, 3.0);
            thin_seg((12.0, 3.0), (12.0, 8.0));
            thin_seg((12.0, 16.0), (12.0, 21.0));
            thin_seg((3.0, 12.0), (8.0, 12.0));
            thin_seg((16.0, 12.0), (21.0, 12.0));
        }
        Icon::Trim => {
            seg((3.0, 20.0), (21.0, 4.0));
            seg((4.0, 4.0), (11.0, 11.0));
            dashed((13.0, 13.0), (20.0, 20.0));
        }
        Icon::Offset => {
            arc(20.0, 20.0, 9.0, 9.0, 180.0, 270.0);
            arc(20.0, 20.0, 15.0, 15.0, 180.0, 270.0);
            path(&[(11.0, 20.0), (11.0, 22.0)]);
            path(&[(5.0, 20.0), (5.0, 22.0)]);
        }
        Icon::Dimension => {
            thin_seg((4.0, 8.0), (4.0, 20.0));
            thin_seg((20.0, 8.0), (20.0, 20.0));
            seg((7.0, 14.0), (17.0, 14.0));
            head((12.0, 14.0), (4.5, 14.0));
            head((12.0, 14.0), (19.5, 14.0));
            block(9.0, 7.0, 15.0, 10.0, soft);
        }
        Icon::Relations => {
            seg((4.0, 16.0), (14.0, 6.0));
            seg((10.0, 20.0), (20.0, 10.0));
            frame(15.0, 15.0, 21.0, 21.0);
        }
        Icon::Ok => path(&[(4.0, 13.0), (9.5, 18.5), (20.0, 6.0)]),
        Icon::Cancel => {
            seg((6.0, 6.0), (18.0, 18.0));
            seg((18.0, 6.0), (6.0, 18.0));
        }
        Icon::Fixture => {
            shape(&[(12.0, 3.0), (19.0, 14.0), (5.0, 14.0)], soft);
            seg((3.0, 17.0), (21.0, 17.0));
            for x in [6.0, 10.0, 14.0, 18.0, 22.0] {
                thin_seg((x, 17.0), (x - 3.0, 21.0));
            }
        }
        Icon::Force => {
            arrow((6.0, 3.0), (13.0, 16.0));
            block(3.0, 18.0, 21.0, 21.0, soft);
            seg((3.0, 18.0), (21.0, 18.0));
        }
        Icon::Pressure => {
            for x in [5.0, 12.0, 19.0] {
                arrow((x, 3.0), (x, 15.0));
            }
            block(3.0, 17.0, 21.0, 21.0, soft);
            seg((3.0, 17.0), (21.0, 17.0));
        }
        Icon::Torque => {
            let q = arc_pts(12.0, 12.0, 8.0, 8.0, 150.0, 420.0);
            path(&q[..q.len() - 2]);
            head(q[q.len() - 4], q[q.len() - 1]);
            dot(12.0, 12.0, 2.0);
        }
        Icon::Gravity => {
            arrow((12.0, 2.0), (12.0, 15.0));
            seg((5.0, 18.0), (19.0, 18.0));
            seg((8.0, 20.5), (16.0, 20.5));
            seg((10.5, 23.0), (13.5, 23.0));
        }
        Icon::PointMass => {
            dot(12.0, 8.0, 5.0);
            arrow((12.0, 13.0), (12.0, 22.0));
        }
        Icon::Spin => {
            dashed((12.0, 2.0), (12.0, 22.0));
            let q = arc_pts(12.0, 12.0, 9.0, 3.5, 160.0, 470.0);
            path(&q[..q.len() - 2]);
            head(q[q.len() - 4], q[q.len() - 1]);
        }
        Icon::LoadCase => {
            frame(8.0, 3.0, 20.0, 16.0);
            block(4.0, 8.0, 16.0, 21.0, color.gamma_multiply(0.35));
            frame(4.0, 8.0, 16.0, 21.0);
        }
        Icon::Analyze => {
            fringe(3.0, 4.0, 9.0, 20.0);
            fill(&[(12.0, 5.0), (21.0, 12.0), (12.0, 19.0)], color);
        }
        Icon::Verify => {
            closed(&[(3.0, 19.0), (9.0, 5.0), (15.0, 19.0)]);
            thin_seg((6.0, 12.0), (12.0, 12.0));
            thin_seg((6.0, 12.0), (9.0, 19.0));
            thin_seg((12.0, 12.0), (9.0, 19.0));
            path(&[(13.0, 14.0), (16.5, 18.0), (22.0, 9.0)]);
        }
        Icon::Pause => {
            block(6.0, 5.0, 10.0, 19.0, color);
            block(14.0, 5.0, 18.0, 19.0, color);
        }
        Icon::Stop => block(6.0, 6.0, 18.0, 18.0, color),
        Icon::Deformed => {
            dashed((3.0, 8.0), (21.0, 8.0));
            let q: Vec<(f32, f32)> = (0..=12)
                .map(|i| {
                    let t = i as f32 / 12.0;
                    (3.0 + 18.0 * t, 9.0 + 9.0 * t * t)
                })
                .collect();
            path(&q);
            block(1.0, 5.0, 3.0, 13.0, color);
        }
        Icon::Section => {
            cube(3.0, 9.0, 11.0, 6.0, false);
            fill(&[(3.0, 15.0), (9.0, 9.0), (20.0, 9.0), (14.0, 15.0)], soft);
            closed(&[(1.0, 15.0), (9.0, 7.0), (23.0, 7.0), (15.0, 15.0)]);
        }
        Icon::Optimize => {
            seg((12.0, 21.0), (12.0, 13.0));
            seg((12.0, 13.0), (5.0, 4.0));
            seg((12.0, 13.0), (19.0, 4.0));
            seg((8.5, 8.5), (4.0, 11.0));
            seg((15.5, 8.5), (20.0, 11.0));
            seg((4.0, 21.0), (20.0, 21.0));
        }
        Icon::DesignSpace => {
            dashed((3.0, 3.0), (21.0, 3.0));
            dashed((21.0, 3.0), (21.0, 21.0));
            dashed((21.0, 21.0), (3.0, 21.0));
            dashed((3.0, 21.0), (3.0, 3.0));
            block(7.0, 9.0, 17.0, 17.0, soft);
            frame(7.0, 9.0, 17.0, 17.0);
        }
        Icon::Select => closed(&[
            (6.0, 3.0),
            (6.0, 19.0),
            (10.0, 15.0),
            (13.0, 21.0),
            (15.5, 20.0),
            (12.5, 14.0),
            (18.0, 14.0),
        ]),
        Icon::Brush => {
            let q: Vec<(f32, f32)> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0;
                    (3.0 + 15.0 * t, 16.0 + 3.0 * (t * 9.0).sin())
                })
                .collect();
            p.add(Shape::line(pts(&q), Stroke::new(3.0 * k, color)));
            seg((15.0, 12.0), (21.0, 3.0));
        }
        Icon::RoleSolid => {
            block(4.0, 4.0, 20.0, 20.0, color.gamma_multiply(0.55));
            frame(4.0, 4.0, 20.0, 20.0);
        }
        Icon::RoleKeep => {
            block(4.0, 4.0, 20.0, 20.0, soft);
            frame(4.0, 4.0, 20.0, 20.0);
            frame(8.0, 8.0, 16.0, 16.0);
            dot(12.0, 12.0, 2.0);
        }
        Icon::RoleHole => {
            for (a, b) in [
                ((4.0, 4.0), (20.0, 4.0)),
                ((20.0, 4.0), (20.0, 20.0)),
                ((20.0, 20.0), (4.0, 20.0)),
                ((4.0, 20.0), (4.0, 4.0)),
            ] {
                dashed(a, b);
            }
            circle(12.0, 12.0, 4.5);
        }
        Icon::Snap => {
            for y in [5.0, 12.0, 19.0] {
                for x in [5.0, 12.0, 19.0] {
                    dot(x, y, 1.3);
                }
            }
            circle(12.0, 12.0, 4.0);
        }
        Icon::RunTest => {
            closed(&[
                (6.0, 2.0),
                (18.0, 2.0),
                (18.0, 7.0),
                (14.5, 9.0),
                (14.5, 15.0),
                (18.0, 17.0),
                (18.0, 22.0),
                (6.0, 22.0),
                (6.0, 17.0),
                (9.5, 15.0),
                (9.5, 9.0),
                (6.0, 7.0),
            ]);
            block(9.5, 9.0, 14.5, 15.0, soft);
        }
        Icon::Table => {
            frame(3.0, 5.0, 21.0, 19.0);
            block(3.0, 5.0, 21.0, 9.0, soft);
            thin_seg((3.0, 9.0), (21.0, 9.0));
            thin_seg((3.0, 14.0), (21.0, 14.0));
            thin_seg((9.0, 5.0), (9.0, 19.0));
            thin_seg((15.0, 5.0), (15.0, 19.0));
        }
        Icon::Drawing => {
            frame(2.0, 4.0, 22.0, 20.0);
            frame(5.0, 7.0, 10.0, 11.0);
            frame(13.0, 7.0, 18.0, 11.0);
            frame(5.0, 13.0, 10.0, 17.0);
            block(14.0, 15.0, 22.0, 20.0, soft);
            thin_seg((14.0, 15.0), (22.0, 15.0));
            thin_seg((14.0, 15.0), (14.0, 20.0));
        }
        Icon::Dxf => {
            closed(&[
                (4.0, 4.0),
                (10.0, 4.0),
                (10.0, 14.0),
                (20.0, 14.0),
                (20.0, 20.0),
                (4.0, 20.0),
            ]);
            circle(7.0, 17.0, 1.5);
        }
        Icon::Stl => {
            closed(&[(12.0, 3.0), (3.0, 20.0), (21.0, 20.0)]);
            thin_seg((7.5, 11.5), (16.5, 11.5));
            thin_seg((7.5, 11.5), (12.0, 20.0));
            thin_seg((16.5, 11.5), (12.0, 20.0));
        }
        Icon::Obj => {
            cube(4.0, 9.0, 11.0, 5.0, false);
            thin_seg((4.0, 9.0), (15.0, 20.0));
            thin_seg((15.0, 9.0), (20.0, 4.0));
        }
        Icon::Pdf => page(3),
        Icon::Html => {
            page(0);
            path(&[(11.0, 11.0), (8.5, 14.0), (11.0, 17.0)]);
            path(&[(13.0, 11.0), (15.5, 14.0), (13.0, 17.0)]);
        }
        Icon::Fit => {
            for (x, y, dx, dy) in [
                (3.0, 3.0, 1.0, 1.0),
                (21.0, 3.0, -1.0, 1.0),
                (3.0, 21.0, 1.0, -1.0),
                (21.0, 21.0, -1.0, -1.0),
            ] {
                path(&[(x + 5.0 * dx, y), (x, y), (x, y + 5.0 * dy)]);
            }
            cube(8.0, 10.0, 6.0, 3.0, true);
        }
        Icon::Views => {
            cube(4.0, 9.0, 11.0, 5.0, false);
            block(4.0, 9.0, 15.0, 20.0, color.gamma_multiply(0.5));
        }
        Icon::Display => {
            p.circle_filled(at(12.0, 12.0), 8.5 * k, soft);
            circle(12.0, 12.0, 8.5);
            arc(12.0, 12.0, 5.5, 5.5, 200.0, 260.0);
            p.add(Shape::line(
                pts(&arc_pts(12.0, 12.0, 8.5, 3.0, 0.0, 180.0)),
                thin,
            ));
        }
        Icon::Results => {
            fringe(5.0, 3.0, 11.0, 21.0);
            for y in [3.0, 9.0, 15.0, 21.0] {
                thin_seg((12.0, y), (15.0, y));
            }
            thin_seg((17.0, 4.0), (21.0, 4.0));
            thin_seg((17.0, 20.0), (21.0, 20.0));
        }
        Icon::Marks => {
            cube(4.0, 9.0, 11.0, 5.0, false);
            arrow((12.0, 1.0), (12.0, 8.0));
        }
        Icon::Part => cube(4.0, 9.0, 11.0, 5.0, true),
        Icon::Origin => {
            arrow((5.0, 19.0), (21.0, 19.0));
            arrow((5.0, 19.0), (5.0, 3.0));
            thin_seg((5.0, 19.0), (12.0, 12.0));
            dot(5.0, 19.0, 2.0);
        }
    }
}
