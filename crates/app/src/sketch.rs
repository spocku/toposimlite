//! The drawing pad: shapes, supports and loads on the front face.
use crate::theme::{color, Theme};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use topo_core::design::*;
use topo_core::{Design, Quantity};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Rect,
    Circle,
    Polygon,
    Brush,
    Support,
    Load,
}

impl Tool {
    pub const ALL: [(Tool, &'static str, &'static str); 7] = [
        (Tool::Select, "Select", "Click to select, drag to move"),
        (
            Tool::Rect,
            "Rectangle",
            "Drag a corner to the opposite corner",
        ),
        (Tool::Circle, "Circle", "Drag from the middle outwards"),
        (
            Tool::Polygon,
            "Polygon",
            "Click the corners; click the first one or press Enter to close",
        ),
        (Tool::Brush, "Brush", "Drag to paint"),
        (
            Tool::Support,
            "Support",
            "Click a point, or drag along an edge or over an area",
        ),
        (
            Tool::Load,
            "Load",
            "Click a point, or drag along an edge or over an area",
        ),
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Shape(usize),
    /// An imported part: chosen from the list, not on the drawing.
    Solid(usize),
    Support(usize),
    Load(usize),
}

pub struct Sketch {
    pub tool: Tool,
    pub role: Role,
    pub snap: bool,
    pub brush: f64,
    pub selected: Option<Pick>,
    start: Option<[f64; 2]>,
    points: Vec<[f64; 2]>,
    /// Where a dragged item was last moved to.
    grab: Option<[f64; 2]>,
    /// A support or load waiting for a click on an imported part's face.
    pub face_pick: Option<Pick>,
}

impl Default for Sketch {
    fn default() -> Self {
        Self {
            tool: Tool::Select,
            role: Role::Design,
            snap: true,
            brush: 0.01,
            selected: None,
            start: None,
            points: vec![],
            grab: None,
            face_pick: None,
        }
    }
}

/// A round step that gives 20 to 50 divisions across the part.
pub fn snap_step(size: f64) -> f64 {
    if !(size.is_finite() && size > 0.0) {
        return 0.001;
    }
    let raw = size / 40.0;
    let p = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * p)
        .min_by(|a, b| (a / raw).ln().abs().total_cmp(&(b / raw).ln().abs()))
        .unwrap_or(p)
}

pub fn role_color(t: &Theme, r: Role) -> Color32 {
    color(match r {
        Role::Design => &t.accent,
        Role::Keep => &t.success,
        Role::Hole => &t.danger,
    })
}

struct Frame {
    rect: Rect,
    scale: f64,
    origin: Pos2,
}

impl Frame {
    fn new(rect: Rect, d: &Design) -> Self {
        let room = rect.shrink(48.0);
        let w = d.size[0].max(1e-6);
        let h = d.size[1].max(1e-6);
        let scale = (room.width() as f64 / w)
            .min(room.height() as f64 / h)
            .max(1e-3);
        let origin = Pos2::new(
            rect.center().x - (w * scale / 2.0) as f32,
            rect.center().y + (h * scale / 2.0) as f32,
        );
        Self {
            rect,
            scale,
            origin,
        }
    }
    fn to(&self, p: [f64; 2]) -> Pos2 {
        self.origin + Vec2::new((p[0] * self.scale) as f32, -(p[1] * self.scale) as f32)
    }
    fn from(&self, p: Pos2) -> [f64; 2] {
        let v = p - self.origin;
        [v.x as f64 / self.scale, -v.y as f64 / self.scale]
    }
}

impl Sketch {
    pub fn cancel(&mut self) {
        self.start = None;
        self.points.clear();
        self.grab = None;
    }

    pub fn delete(&mut self, d: &mut Design) {
        match self.selected.take() {
            Some(Pick::Shape(i)) if i < d.shapes.len() => {
                d.shapes.remove(i);
            }
            Some(Pick::Solid(i)) if i < d.solids.len() => {
                d.solids.remove(i);
            }
            Some(Pick::Support(i)) if i < d.supports.len() => {
                d.supports.remove(i);
            }
            Some(Pick::Load(i)) if i < d.loads.len() => {
                d.loads.remove(i);
            }
            _ => {}
        }
    }

    /// Drops a selection that no longer exists, for example after undo.
    pub fn tidy(&mut self, d: &Design) {
        let ok = match self.selected {
            Some(Pick::Shape(i)) => i < d.shapes.len(),
            Some(Pick::Solid(i)) => i < d.solids.len(),
            Some(Pick::Support(i)) => i < d.supports.len(),
            Some(Pick::Load(i)) => i < d.loads.len(),
            None => true,
        };
        if !ok {
            self.selected = None;
            self.grab = None;
        }
    }

    fn hit(&self, d: &Design, p: [f64; 2], slack: f64) -> Option<Pick> {
        let in_region = |r: &Region| {
            (0..2).all(|a| {
                let (lo, hi) = (r.min[a].min(r.max[a]), r.min[a].max(r.max[a]));
                p[a] >= lo - slack && p[a] <= hi + slack
            })
        };
        for (i, l) in d.loads.iter().enumerate().rev() {
            if !matches!(l.kind, LoadKind::Gravity(_)) && in_region(&l.region) {
                return Some(Pick::Load(i));
            }
        }
        if let Some(i) = d.supports.iter().rposition(|s| in_region(&s.region)) {
            return Some(Pick::Support(i));
        }
        d.shapes
            .iter()
            .rposition(|s| s.geometry.contains(p))
            .map(Pick::Shape)
    }

    fn close_polygon(&mut self, d: &mut Design) {
        if self.points.len() >= 3 {
            let points = std::mem::take(&mut self.points);
            self.add(d, Geometry::Polygon { points });
        }
        self.points.clear();
    }

    fn add(&mut self, d: &mut Design, geometry: Geometry) {
        d.shapes.push(Shape {
            geometry,
            role: self.role,
            z: None,
        });
        self.selected = Some(Pick::Shape(d.shapes.len() - 1));
    }

    fn add_region(&mut self, d: &mut Design, a: [f64; 2], b: [f64; 2]) {
        let region = Region {
            min: [a[0].min(b[0]), a[1].min(b[1]), 0.0],
            max: [a[0].max(b[0]), a[1].max(b[1]), d.size[2]],
        };
        if self.tool == Tool::Support {
            d.supports.push(Support {
                name: format!("Support {}", d.supports.len() + 1),
                region,
                fix: [true; 3],
                kind: topo_core::design::SupportKind::Fixed,
                faces: None,
            });
            self.selected = Some(Pick::Support(d.supports.len() - 1));
        } else {
            d.loads.push(Load {
                name: format!("Load {}", d.loads.len() + 1),
                region,
                kind: LoadKind::Force([0.0, -1000.0, 0.0]),
                case: 0,
                faces: None,
            });
            self.selected = Some(Pick::Load(d.loads.len() - 1));
        }
    }

    pub fn show(&mut self, ui: &mut Ui, d: &mut Design, t: &Theme) {
        self.tidy(d);
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        let f = Frame::new(rect, d);
        let step = snap_step(d.size[0].max(d.size[1]));
        let snap = self.snap;
        let fix = |p: [f64; 2]| {
            if snap {
                p.map(|v| (v / step).round() * step)
            } else {
                p
            }
        };
        let raw = resp
            .interact_pointer_pos()
            .or(resp.hover_pos())
            .map(|p| f.from(p));
        let at = raw.map(fix);
        // A drag is only reported after some movement; it began where the button went down.
        let pressed = ui.input(|i| i.pointer.press_origin()).map(|p| f.from(p));
        let from = pressed.map(fix);
        let slack = 6.0 / f.scale;

        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.cancel();
            self.face_pick = None;
        }
        // Picking a face: the first part surface met looking from the front (largest z).
        if let (Some(target), true, Some(p)) = (self.face_pick, resp.clicked(), raw) {
            let mut best: Option<(usize, f64)> = None;
            for (k, s) in d.solids.iter().enumerate() {
                let lines = topo_core::mesh::Lines::new(s.part.triangles());
                if let Some(z) = lines.hits(2, p[0], p[1]).last() {
                    if best.is_none_or(|b| *z > b.1) {
                        best = Some((k, *z));
                    }
                }
            }
            if let Some((k, z)) = best {
                let faces = match target {
                    Pick::Support(i) => d.supports.get_mut(i).map(|s| &mut s.faces),
                    Pick::Load(i) => d.loads.get_mut(i).map(|l| &mut l.faces),
                    _ => None,
                };
                if let Some(slot) = faces {
                    let (angle, spread) = slot.map_or((30.0, 180.0), |f| (f.angle, f.spread));
                    *slot = Some(topo_core::design::Faces {
                        solid: k,
                        seed: [p[0], p[1], z],
                        angle,
                        spread,
                    });
                }
                self.face_pick = None;
                self.selected = Some(target);
                return;
            }
        }
        match self.tool {
            Tool::Select => {
                if resp.drag_started() || resp.clicked() {
                    let spot = if resp.drag_started() { pressed } else { raw };
                    self.selected = spot.and_then(|p| self.hit(d, p, slack));
                    self.grab = spot.map(fix);
                }
                if resp.dragged() {
                    if let (Some(was), Some(now), Some(pick)) = (self.grab, at, self.selected) {
                        let m = [now[0] - was[0], now[1] - was[1]];
                        let shift = |r: &mut Region| {
                            for a in 0..2 {
                                r.min[a] += m[a];
                                r.max[a] += m[a];
                            }
                        };
                        match pick {
                            Pick::Shape(i) => d.shapes[i].geometry.translate(m),
                            Pick::Solid(_) => {}
                            Pick::Support(i) => shift(&mut d.supports[i].region),
                            Pick::Load(i) => shift(&mut d.loads[i].region),
                        }
                        self.grab = Some(now);
                    }
                }
                if resp.drag_stopped() {
                    self.grab = None;
                }
            }
            Tool::Rect | Tool::Circle => {
                if resp.drag_started() {
                    self.start = from;
                }
                if resp.drag_stopped() {
                    if let (Some(a), Some(b)) = (self.start.take(), at) {
                        let r = (b[0] - a[0]).hypot(b[1] - a[1]);
                        let thin = (b[0] - a[0]).abs().min((b[1] - a[1]).abs());
                        if self.tool == Tool::Circle && r > 1e-9 {
                            self.add(
                                d,
                                Geometry::Circle {
                                    center: a,
                                    radius: r,
                                },
                            );
                        } else if self.tool == Tool::Rect && thin > 1e-9 {
                            let min = [a[0].min(b[0]), a[1].min(b[1])];
                            let max = [a[0].max(b[0]), a[1].max(b[1])];
                            self.add(d, Geometry::Rect { min, max });
                        }
                    }
                }
            }
            Tool::Polygon => {
                if resp.clicked() {
                    if let Some(p) = at {
                        let home = self
                            .points
                            .first()
                            .is_some_and(|q| (p[0] - q[0]).hypot(p[1] - q[1]) < slack * 1.5);
                        if home && self.points.len() >= 3 {
                            self.close_polygon(d);
                        } else if self.points.last() != Some(&p) {
                            self.points.push(p);
                        }
                    }
                }
                if resp.double_clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.close_polygon(d);
                }
            }
            Tool::Brush => {
                if resp.drag_started() || resp.clicked() {
                    self.points.clear();
                    if resp.drag_started() {
                        self.points.extend(pressed);
                    }
                }
                if let (true, Some(p)) = (resp.dragged() || resp.clicked(), raw) {
                    let far = self
                        .points
                        .last()
                        .is_none_or(|q| (p[0] - q[0]).hypot(p[1] - q[1]) > self.brush / 6.0);
                    if far {
                        self.points.push(p);
                    }
                }
                if (resp.drag_stopped() || resp.clicked()) && !self.points.is_empty() {
                    let points = std::mem::take(&mut self.points);
                    let width = self.brush;
                    self.add(d, Geometry::Stroke { points, width });
                }
            }
            Tool::Support | Tool::Load => {
                if resp.clicked() {
                    if let Some(p) = at {
                        self.add_region(d, p, p);
                    }
                }
                if resp.drag_started() {
                    self.start = from;
                }
                if resp.drag_stopped() {
                    if let (Some(a), Some(b)) = (self.start.take(), at) {
                        self.add_region(d, a, b);
                    }
                }
            }
        }
        self.paint(ui, d, t, &f, step, at);
    }

    fn paint(&self, ui: &Ui, d: &Design, t: &Theme, f: &Frame, step: f64, at: Option<[f64; 2]>) {
        let p = ui.painter_at(f.rect);
        let dim = color(&t.text_dim);
        let faint = dim.gamma_multiply(0.18);
        let (w, h) = (d.size[0], d.size[1]);
        let count = |v: f64| ((v / step).floor() as usize).min(400);
        for i in 0..=count(w) {
            let x = i as f64 * step;
            let c = if i % 5 == 0 {
                faint.gamma_multiply(2.0)
            } else {
                faint
            };
            p.line_segment([f.to([x, 0.0]), f.to([x, h])], Stroke::new(1.0, c));
        }
        for j in 0..=count(h) {
            let y = j as f64 * step;
            let c = if j % 5 == 0 {
                faint.gamma_multiply(2.0)
            } else {
                faint
            };
            p.line_segment([f.to([0.0, y]), f.to([w, y])], Stroke::new(1.0, c));
        }
        let frame = Rect::from_two_pos(f.to([0.0, 0.0]), f.to([w, h]));
        p.rect_stroke(frame, 0.0, Stroke::new(1.0, dim), egui::StrokeKind::Outside);
        let font = FontId::proportional(t.text_size);
        let len = |v: f64| d.units.text(Quantity::Length, v);
        p.text(
            frame.center_bottom() + Vec2::new(0.0, 8.0),
            Align2::CENTER_TOP,
            len(w),
            font.clone(),
            dim,
        );
        p.text(
            frame.right_center() + Vec2::new(8.0, 0.0),
            Align2::LEFT_CENTER,
            len(h),
            font.clone(),
            dim,
        );

        for (i, s) in d.shapes.iter().enumerate() {
            let c = role_color(t, s.role);
            let on = self.selected == Some(Pick::Shape(i));
            let fill = if s.role == Role::Hole {
                color(&t.background).gamma_multiply(0.85)
            } else {
                c.gamma_multiply(0.22)
            };
            draw_geometry(
                &p,
                f,
                &s.geometry,
                fill,
                Stroke::new(if on { 3.0 } else { 1.5 }, c),
            );
        }
        // Imported parts, seen from the front: every triangle filled in one flat colour.
        for (i, s) in d.solids.iter().enumerate() {
            let c = role_color(t, s.role);
            let on = self.selected == Some(Pick::Solid(i));
            let fill = if s.role == Role::Hole {
                color(&t.background)
            } else {
                blend(color(&t.background), c, if on { 0.45 } else { 0.28 })
            };
            let mut mesh = egui::Mesh::default();
            for tri in s.part.triangles() {
                let q = tri.map(|v| f.to([v[0], v[1]]));
                let twice = (q[1] - q[0]).x * (q[2] - q[0]).y - (q[1] - q[0]).y * (q[2] - q[0]).x;
                if twice.abs() < 0.02 {
                    continue; // edge-on from the front
                }
                let k = mesh.vertices.len() as u32;
                for v in q {
                    mesh.colored_vertex(v, fill);
                }
                mesh.add_triangle(k, k + 1, k + 2);
            }
            p.add(mesh);
        }
        for (i, s) in d.supports.iter().enumerate() {
            let on = self.selected == Some(Pick::Support(i));
            let c = color(&t.info);
            let r = region_rect(f, &s.region);
            p.rect_filled(r, 0.0, c.gamma_multiply(0.35));
            p.rect_stroke(
                r,
                0.0,
                Stroke::new(if on { 3.0 } else { 1.5 }, c),
                egui::StrokeKind::Outside,
            );
        }
        for (i, l) in d.loads.iter().enumerate() {
            let on = self.selected == Some(Pick::Load(i));
            let c = color(&t.warning);
            let width = if on { 3.0 } else { 2.0 };
            let r = region_rect(f, &l.region);
            if !matches!(l.kind, LoadKind::Gravity(_) | LoadKind::Spin { .. }) {
                p.rect_stroke(r, 0.0, Stroke::new(width, c), egui::StrokeKind::Outside);
            }
            let m = r.center();
            match &l.kind {
                LoadKind::Force(v) => {
                    let len = (v[0] * v[0] + v[1] * v[1]).sqrt();
                    if len > 0.0 {
                        let dir = Vec2::new((v[0] / len) as f32, -(v[1] / len) as f32);
                        arrow(&p, m, dir * 44.0, Stroke::new(width, c));
                    } else {
                        p.circle_stroke(m, 8.0, Stroke::new(width, c));
                    }
                }
                LoadKind::Pressure(_) => {
                    p.text(m, Align2::CENTER_CENTER, "P", font.clone(), c);
                }
                LoadKind::Torque(_) => {
                    p.circle_stroke(m, 14.0, Stroke::new(width, c));
                    p.text(m, Align2::CENTER_CENTER, "T", font.clone(), c);
                }
                LoadKind::Mass { .. } => {
                    p.circle_filled(m, 6.0, c);
                    p.text(m, Align2::LEFT_BOTTOM, " kg", font.clone(), c);
                }
                LoadKind::Spin { point, axis, .. } => {
                    let m = f.to([point[0], point[1]]);
                    let r = if axis[2] != 0.0 { 18.0 } else { 10.0 };
                    p.circle_stroke(m, r, Stroke::new(width, c));
                    p.circle_filled(m, 2.5, c);
                    p.text(m, Align2::LEFT_BOTTOM, " rpm", font.clone(), c);
                }
                LoadKind::Gravity(_) => {
                    let top = f.rect.left_top() + Vec2::new(30.0, 24.0);
                    arrow(&p, top, Vec2::new(0.0, 34.0), Stroke::new(width, c));
                    p.text(
                        top + Vec2::new(10.0, 10.0),
                        Align2::LEFT_CENTER,
                        "g",
                        font.clone(),
                        c,
                    );
                }
            }
        }

        // The shape being drawn.
        let c = role_color(t, self.role);
        let live = Stroke::new(1.5, c);
        if let (Some(a), Some(b)) = (self.start, at) {
            match self.tool {
                Tool::Circle => {
                    let r = (b[0] - a[0]).hypot(b[1] - a[1]);
                    p.circle_stroke(f.to(a), (r * f.scale) as f32, live);
                }
                _ => {
                    let r = Rect::from_two_pos(f.to(a), f.to(b));
                    p.rect_stroke(r, 0.0, live, egui::StrokeKind::Middle);
                }
            }
            let note = match self.tool {
                Tool::Circle => format!("R {}", len((b[0] - a[0]).hypot(b[1] - a[1]))),
                _ => format!(
                    "{} x {}",
                    len((b[0] - a[0]).abs()),
                    len((b[1] - a[1]).abs())
                ),
            };
            p.text(
                f.to(b) + Vec2::new(12.0, 12.0),
                Align2::LEFT_TOP,
                note,
                font.clone(),
                color(&t.text),
            );
        }
        if !self.points.is_empty() {
            let mut q: Vec<Pos2> = self.points.iter().map(|v| f.to(*v)).collect();
            if self.tool == Tool::Brush {
                let wide = Stroke::new((self.brush * f.scale) as f32, c.gamma_multiply(0.5));
                p.line(q, wide);
            } else {
                p.circle_filled(q[0], 5.0, c);
                q.extend(at.map(|v| f.to(v)));
                p.line(q, live);
            }
        }
        if let Some(v) = at {
            let text = format!("{}, {}", len(v[0]), len(v[1]));
            p.text(
                f.rect.right_bottom() - Vec2::new(10.0, 8.0),
                Align2::RIGHT_BOTTOM,
                text,
                font,
                dim,
            );
        }
    }
}

fn region_rect(f: &Frame, r: &Region) -> Rect {
    Rect::from_two_pos(f.to([r.min[0], r.min[1]]), f.to([r.max[0], r.max[1]])).expand(4.0)
}

fn arrow(p: &egui::Painter, from: Pos2, v: Vec2, s: Stroke) {
    let (tip, dir) = (from + v, v.normalized());
    let side = Vec2::new(-dir.y, dir.x);
    p.line_segment([from, tip], s);
    p.line_segment([tip, tip - dir * 11.0 + side * 6.0], s);
    p.line_segment([tip, tip - dir * 11.0 - side * 6.0], s);
}

fn draw_geometry(p: &egui::Painter, f: &Frame, g: &Geometry, fill: Color32, edge: Stroke) {
    match g {
        Geometry::Rect { min, max } => {
            let r = Rect::from_two_pos(f.to(*min), f.to(*max));
            p.rect(r, 0.0, fill, edge, egui::StrokeKind::Inside);
        }
        Geometry::Circle { center, radius } => {
            p.circle(f.to(*center), (radius * f.scale) as f32, fill, edge);
        }
        Geometry::Polygon { points } => {
            let q: Vec<Pos2> = points.iter().map(|v| f.to(*v)).collect();
            fill_polygon(p, g, &q, f, fill);
            p.add(egui::Shape::closed_line(q, edge));
        }
        Geometry::Stroke { points, width } => {
            let w = (width * f.scale) as f32;
            let q: Vec<Pos2> = points.iter().map(|v| f.to(*v)).collect();
            if q.len() == 1 {
                p.circle(q[0], w / 2.0, fill, edge);
            } else {
                p.line(q.clone(), Stroke::new(w, fill));
                p.line(q, Stroke::new(edge.width, edge.color));
            }
        }
    }
}

/// Fills any polygon, hollow corners included, with thin horizontal strips.
fn fill_polygon(p: &egui::Painter, g: &Geometry, q: &[Pos2], f: &Frame, fill: Color32) {
    let Geometry::Polygon { points } = g else {
        return;
    };
    let top = q.iter().fold(f32::MAX, |m, v| m.min(v.y)).max(f.rect.top());
    let foot = q
        .iter()
        .fold(f32::MIN, |m, v| m.max(v.y))
        .min(f.rect.bottom());
    let mut mesh = egui::Mesh::default();
    let strip = 2.0;
    let mut y = top;
    while y < foot {
        let v = f.from(Pos2::new(0.0, y + strip / 2.0))[1];
        let mut xs: Vec<f64> = vec![];
        for (i, a) in points.iter().enumerate() {
            let b = points[(i + 1) % points.len()];
            if (a[1] > v) != (b[1] > v) {
                xs.push((b[0] - a[0]) * (v - a[1]) / (b[1] - a[1]) + a[0]);
            }
        }
        xs.sort_by(f64::total_cmp);
        for pair in xs.as_chunks::<2>().0 {
            let (l, r) = (f.to([pair[0], 0.0]).x, f.to([pair[1], 0.0]).x);
            let bottom = (y + strip).min(foot);
            mesh.add_colored_rect(
                Rect::from_min_max(Pos2::new(l, y), Pos2::new(r, bottom)),
                fill,
            );
        }
        y += strip;
    }
    p.add(mesh);
}

/// `a` moved toward `b` by `k` (0 to 1), opaque.
fn blend(a: Color32, b: Color32, k: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_steps_are_round_and_useful() {
        assert!((snap_step(0.2) - 0.005).abs() < 1e-12);
        for size in [0.003, 0.05, 0.2, 1.0, 7.0] {
            let n = size / snap_step(size);
            assert!((18.0..=62.0).contains(&n), "{size}: {n}");
        }
        assert!(snap_step(f64::NAN) > 0.0);
    }

    #[test]
    fn pad_coordinates_round_trip() {
        let r = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(800.0, 600.0));
        let f = Frame::new(r, &Design::empty());
        let p = f.from(f.to([0.07, 0.03]));
        assert!((p[0] - 0.07).abs() < 1e-5 && (p[1] - 0.03).abs() < 1e-5);
        assert!(f.to([0.0, 0.1]).y < f.to([0.0, 0.0]).y, "up is up");
    }

    #[test]
    fn top_item_is_picked_and_deleting_is_safe() {
        let mut d = Design::examples().remove(1);
        let mut s = Sketch::default();
        assert_eq!(s.hit(&d, [0.05, 0.005], 1e-4), Some(Pick::Shape(0)));
        assert_eq!(s.hit(&d, [0.02, 0.1], 1e-4), Some(Pick::Support(0)));
        assert_eq!(s.hit(&d, [0.095, 0.04], 1e-4), Some(Pick::Load(0)));
        s.selected = Some(Pick::Load(0));
        s.delete(&mut d);
        assert!(d.loads.is_empty() && s.selected.is_none());
        s.selected = Some(Pick::Load(5));
        s.tidy(&d);
        assert!(s.selected.is_none());
    }

    #[test]
    fn drawn_regions_span_the_depth() {
        let mut d = Design::empty();
        let mut s = Sketch {
            tool: Tool::Support,
            ..Default::default()
        };
        s.add_region(&mut d, [0.1, 0.05], [0.0, 0.0]);
        let r = d.supports[0].region;
        assert_eq!((r.min, r.max), ([0.0; 3], [0.1, 0.05, d.size[2]]));
    }

    /// Feeds real pointer events through the pad, one per frame.
    struct Hand {
        ctx: egui::Context,
        sketch: Sketch,
        design: Design,
        theme: Theme,
        time: f64,
    }

    impl Hand {
        fn new(tool: Tool) -> Self {
            let mut design = Design::empty();
            design.size = [0.2, 0.1, 0.05];
            Self {
                ctx: egui::Context::default(),
                sketch: Sketch {
                    tool,
                    ..Default::default()
                },
                design,
                theme: crate::theme::load().0.remove(0),
                time: 0.0,
            }
        }
        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let (s, d, t) = (&mut self.sketch, &mut self.design, &self.theme);
            let mut out = self.ctx.clone().run_ui(input, |ui| {
                egui::CentralPanel::no_frame().show(ui, |ui| s.show(ui, d, t));
            });
            out.textures_delta.clear();
        }
        fn at(&self, p: [f64; 2]) -> Pos2 {
            let r = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 600.0));
            Frame::new(r, &self.design).to(p)
        }
        fn button(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
        }
        fn drag(&mut self, a: [f64; 2], b: [f64; 2]) {
            let (a, b) = (self.at(a), self.at(b));
            self.frame(vec![egui::Event::PointerMoved(a)]);
            self.button(a, true);
            for i in 1..=6 {
                self.frame(vec![egui::Event::PointerMoved(
                    a + (b - a) * (i as f32 / 6.0),
                )]);
            }
            self.button(b, false);
            self.frame(vec![]);
        }
        fn click(&mut self, p: [f64; 2]) {
            let p = self.at(p);
            self.frame(vec![egui::Event::PointerMoved(p)]);
            self.button(p, true);
            self.button(p, false);
            self.time += 1.0; // never a double click
            self.frame(vec![]);
        }
    }

    fn near(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn dragging_draws_a_snapped_rectangle() {
        let mut h = Hand::new(Tool::Rect);
        h.drag([0.0203, 0.0101], [0.1198, 0.0702]);
        assert_eq!(h.design.shapes.len(), 1);
        let Geometry::Rect { min, max } = h.design.shapes[0].geometry else {
            panic!("not a rectangle")
        };
        assert!(
            near(min, [0.02, 0.01]) && near(max, [0.12, 0.07]),
            "{min:?} {max:?}"
        );
        assert_eq!(h.sketch.selected, Some(Pick::Shape(0)));
    }

    #[test]
    fn dragging_draws_a_circle_and_a_stroke() {
        let mut h = Hand::new(Tool::Circle);
        h.drag([0.1, 0.05], [0.13, 0.05]);
        let Geometry::Circle { center, radius } = h.design.shapes[0].geometry else {
            panic!("not a circle")
        };
        assert!(near(center, [0.1, 0.05]) && (radius - 0.03).abs() < 1e-6);
        let mut h = Hand::new(Tool::Brush);
        h.drag([0.02, 0.05], [0.18, 0.05]);
        assert!(h.design.shapes[0].geometry.contains([0.1, 0.05]));
    }

    #[test]
    fn clicking_corners_closes_a_polygon() {
        let mut h = Hand::new(Tool::Polygon);
        for p in [[0.0, 0.0], [0.1, 0.0], [0.1, 0.06], [0.0, 0.0]] {
            h.click(p);
        }
        let Geometry::Polygon { points } = &h.design.shapes[0].geometry else {
            panic!("not a polygon")
        };
        assert_eq!(points.len(), 3);
    }

    #[test]
    fn supports_and_loads_are_placed_and_shapes_move() {
        let mut h = Hand::new(Tool::Support);
        h.drag([0.0, 0.0], [0.0, 0.1]);
        assert_eq!(h.design.supports.len(), 1);
        assert!((h.design.supports[0].region.max[1] - 0.1).abs() < 1e-6);
        h.sketch.tool = Tool::Load;
        h.click([0.2, 0.05]);
        assert_eq!(h.design.loads.len(), 1);
        h.sketch.tool = Tool::Rect;
        h.drag([0.05, 0.02], [0.1, 0.06]);
        h.sketch.tool = Tool::Select;
        h.drag([0.07, 0.04], [0.09, 0.05]);
        let Geometry::Rect { min, .. } = h.design.shapes[0].geometry else {
            panic!("not a rectangle")
        };
        assert!(near(min, [0.07, 0.03]), "{min:?}");
    }

    #[test]
    fn a_drawn_part_can_be_built() {
        let mut h = Hand::new(Tool::Rect);
        h.drag([0.0, 0.0], [0.2, 0.1]);
        h.sketch.tool = Tool::Support;
        h.drag([0.0, 0.0], [0.0, 0.1]);
        h.sketch.tool = Tool::Load;
        h.click([0.2, 0.05]);
        h.design.cells = 16;
        h.design.build(100_000).unwrap();
    }
}
