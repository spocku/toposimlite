//! The 2D sketch editor of the 3D model: the sketch plane seen face-on, drawing tools with
//! snapping and inferred relations, smart dimensions typed in a popup, relations on the
//! selection, and the colours that say how well the sketch is defined.
use crate::theme::{color, Theme};
use eframe::egui::{self, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};
use topo_cad::Status;
use topo_cad::{
    drag, mirror, offset, pattern_circular, pattern_linear, sketch_fillet, solve, trim,
};
use topo_core::cad::{Constraint, Entity, Plane, Sketch};
use topo_core::{Quantity, Units};

/// Under-defined geometry.
pub const UNDER: Color32 = Color32::from_rgb(0x1F, 0x6F, 0xEB);
/// Fully defined geometry (on light backgrounds).
pub const FULL: Color32 = Color32::from_rgb(0x1E, 0x22, 0x28);
/// Over-defined geometry and conflicting relations.
pub const OVER: Color32 = Color32::from_rgb(0xD7, 0x3A, 0x49);

/// Pixels within which the pointer is on something.
const NEAR: f32 = 8.0;
/// Pixels within which a line counts as horizontal or vertical while drawing.
const INFER: f32 = 7.0;

type P2 = [f64; 2];

fn sub(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: P2, b: P2) -> P2 {
    [a[0] + b[0], a[1] + b[1]]
}
fn scale(a: P2, k: f64) -> P2 {
    [a[0] * k, a[1] * k]
}
fn dot(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn len(a: P2) -> f64 {
    a[0].hypot(a[1])
}
fn unit(a: P2) -> P2 {
    let l = len(a);
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        [1.0, 0.0]
    }
}
fn angle(a: P2) -> f64 {
    a[1].atan2(a[0])
}

/// A new, empty sketch on a plane.
pub fn new_sketch(plane: Plane, on: &str) -> Sketch {
    Sketch {
        plane,
        on: on.into(),
        points: vec![],
        entities: vec![],
        constraints: vec![],
    }
}

/// The sketch tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Select,
    Line,
    CentreLine,
    Rect,
    CentreRect,
    Circle,
    Arc,
    Polygon,
    Slot,
    Spline,
    Point,
    Trim,
    Offset,
    Mirror,
    Fillet,
    LinearPattern,
    CircularPattern,
    Dimension,
    Relations,
}

impl Tool {
    /// What to do next, for the hint over the canvas.
    fn hint(self, clicks: usize, chain: bool) -> &'static str {
        use Tool::*;
        match (self, clicks) {
            (Select, _) => "Click to select, drag a point to move it, double-click a dimension to change it. Right-click for relations.",
            (Relations, _) => "Select items, then pick a relation in Properties or with a right-click.",
            (Line, _) if chain => "Click the next point. Esc or a right-click ends the chain.",
            (Line | CentreLine, _) => "Click the start point.",
            (Rect, 0) => "Click the first corner.",
            (Rect, _) => "Click the opposite corner.",
            (CentreRect, 0) => "Click the middle of the rectangle.",
            (CentreRect, _) => "Click a corner.",
            (Circle, 0) => "Click the centre.",
            (Circle, _) => "Click a point on the circle.",
            (Arc, 0) => "Click where the arc starts.",
            (Arc, 1) => "Click where the arc ends.",
            (Arc, _) => "Click a point on the arc.",
            (Polygon, 0) => "Click the centre of the polygon.",
            (Polygon, _) => "Click a corner.",
            (Slot, 0) => "Click the centre of one end.",
            (Slot, 1) => "Click the centre of the other end.",
            (Slot, _) => "Click to set the width.",
            (Spline, 0) => "Click points along the curve.",
            (Spline, _) => "Click more points; Enter, a double-click or a right-click ends it.",
            (Point, _) => "Click to place a point.",
            (Trim, _) => "Click the piece of a curve to remove.",
            (Offset, _) => "Click curves to offset, set the distance in Properties, then Apply.",
            (Mirror, _) => "Click curves to mirror, then click the centre line to mirror about.",
            (Fillet, _) => "Click a corner where two lines meet.",
            (LinearPattern, _) => "Click curves to repeat, set the direction and count, then Apply.",
            (CircularPattern, _) => "Click curves to repeat, set the count and angle, then Apply.",
            (Dimension, 0) => "Click a line, circle or arc, or two points, or two lines for an angle.",
            (Dimension, _) => "Click a second item, or click empty space to place the dimension.",
        }
    }
}

/// Something in the sketch that can be selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Point(usize),
    Entity(usize),
    Constraint(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SnapKind {
    Point(usize),
    Origin,
    Mid(usize),
    On(usize),
    Free,
}

/// Where a click lands once snapped, and the relation it implies with the point before.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Snap {
    at: P2,
    kind: SnapKind,
    horizontal: bool,
    vertical: bool,
}

/// Settings of the tools that need numbers.
#[derive(Clone, Debug)]
pub struct Options {
    pub sides: usize,
    pub offset: f64,
    pub fillet: f64,
    pub dir_deg: f64,
    pub count: usize,
    pub spacing: f64,
    pub turn_count: usize,
    pub turn_deg: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            sides: 6,
            offset: 0.002,
            fillet: 0.002,
            dir_deg: 0.0,
            count: 3,
            spacing: 0.01,
            turn_count: 6,
            turn_deg: 360.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct View {
    rect: Rect,
    centre: P2,
    /// Pixels per metre.
    scale: f64,
}

impl View {
    fn to(&self, p: P2) -> Pos2 {
        let c = self.rect.center();
        Pos2::new(
            c.x + ((p[0] - self.centre[0]) * self.scale) as f32,
            c.y - ((p[1] - self.centre[1]) * self.scale) as f32,
        )
    }
    fn from(&self, q: Pos2) -> P2 {
        let c = self.rect.center();
        [
            self.centre[0] + (q.x - c.x) as f64 / self.scale,
            self.centre[1] - (q.y - c.y) as f64 / self.scale,
        ]
    }
}

/// The dimension being typed.
#[derive(Clone, Debug)]
struct Popup {
    constraint: usize,
    text: String,
    focus: bool,
    at: Pos2,
}

/// What the first pick of the dimension tool was.
#[derive(Clone, Copy, Debug, PartialEq)]
enum DimPick {
    Line(usize),
    Point(usize),
}

/// What the editor asks of its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Out {
    Stay,
    Exit,
    Cancel,
}

/// What the editor needs from around it.
pub struct Cx<'a> {
    pub theme: &'a Theme,
    pub units: Units,
    /// Sharp edges of the part, in model coordinates, shown faintly.
    pub edges: &'a [[[f64; 3]; 2]],
    pub name: &'a str,
}

pub struct Editor {
    /// Index of the sketch in the model.
    pub feature: usize,
    pub tool: Tool,
    pub selection: Vec<Item>,
    pub options: Options,
    pub status: Status,
    /// Something to tell the user, shown over the canvas.
    pub message: Option<String>,
    clicks: Vec<Snap>,
    /// The line chain being drawn: its first and last point.
    chain: Option<(usize, usize)>,
    dim: Option<DimPick>,
    view: Option<View>,
    popup: Option<Popup>,
    dragging: Option<Drag>,
    /// Points that cannot move, for the colours; with the sketch they were worked out for.
    defined: Option<(Sketch, Vec<bool>)>,
    hover: Option<Snap>,
}

#[derive(Clone, Copy, Debug)]
enum Drag {
    Point(usize),
    Radius(usize),
}

impl Editor {
    pub fn new(feature: usize, s: &mut Sketch) -> Self {
        let status = solve(s);
        Self {
            feature,
            tool: Tool::Select,
            selection: vec![],
            options: Options::default(),
            status,
            message: None,
            clicks: vec![],
            chain: None,
            dim: None,
            view: None,
            popup: None,
            dragging: None,
            defined: None,
            hover: None,
        }
    }

    /// Picks a tool; whatever was half drawn is dropped.
    pub fn set_tool(&mut self, t: Tool) {
        self.cancel();
        if !matches!(
            t,
            Tool::Select
                | Tool::Relations
                | Tool::Offset
                | Tool::Mirror
                | Tool::LinearPattern
                | Tool::CircularPattern
        ) {
            self.selection.clear();
        }
        self.tool = t;
        self.message = None;
    }

    /// Drops everything that refers to points or items of the sketch as it was (after undo
    /// or redo) and solves it again.
    pub fn reset(&mut self, s: &mut Sketch) {
        self.cancel();
        self.selection.clear();
        self.dragging = None;
        self.popup = None;
        self.hover = None;
        self.message = None;
        self.changed(s);
    }

    fn cancel(&mut self) {
        self.clicks.clear();
        self.chain = None;
        self.dim = None;
    }

    /// Where a sketch point is drawn (after the first frame).
    #[cfg(test)]
    pub fn screen(&self, p: P2) -> Pos2 {
        self.view.expect("shown once").to(p)
    }

    #[cfg(test)]
    pub fn popup_open(&self) -> bool {
        self.popup.is_some()
    }

    /// Solves after a change and forgets what was worked out for the old sketch.
    fn changed(&mut self, s: &mut Sketch) {
        self.status = solve(s);
        self.defined = None;
        self.selection.retain(|i| match *i {
            Item::Point(p) => p < s.points.len(),
            Item::Entity(e) => e < s.entities.len(),
            Item::Constraint(c) => c < s.constraints.len(),
        });
    }

    fn free(st: &Status) -> Option<usize> {
        match st {
            Status::Under { free } => Some(*free),
            Status::Full => Some(0),
            Status::Over { .. } => None,
        }
    }

    /// Adds constraints if they solve and take away freedom; otherwise leaves the sketch as
    /// it was and says why.
    fn add_constraints(&mut self, s: &mut Sketch, add: Vec<Constraint>, what: &str) -> bool {
        let before = Self::free(&self.status);
        let keep = s.clone();
        s.constraints.extend(add);
        let st = solve(s);
        let after = Self::free(&st);
        match (before, after) {
            (_, None) => {
                *s = keep;
                self.message = Some(format!("That {what} conflicts with the sketch."));
                false
            }
            (Some(b), Some(a)) if a >= b => {
                *s = keep;
                self.message = Some(format!(
                    "That {what} would over-define the sketch: it is already set."
                ));
                false
            }
            _ => {
                self.message = None;
                self.changed(s);
                true
            }
        }
    }

    // ------------------------------------------------------------ finding things

    fn used(s: &Sketch, p: usize) -> bool {
        s.entities.iter().any(|e| entity_points(e).contains(&p))
    }

    fn point_at(&self, s: &Sketch, v: &View, q: Pos2, skip: Option<usize>) -> Option<usize> {
        (0..s.points.len())
            .filter(|&i| Some(i) != skip && Self::used(s, i))
            .map(|i| (v.to(s.points[i]).distance(q), i))
            .filter(|(d, _)| *d <= NEAR)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i)| i)
    }

    fn entity_at(&self, s: &Sketch, v: &View, q: Pos2) -> Option<usize> {
        let mut best: Option<(f32, usize)> = None;
        for (i, e) in s.entities.iter().enumerate() {
            let pts = samples(s, e);
            let d = if pts.len() == 1 {
                v.to(pts[0]).distance(q)
            } else {
                pts.windows(2)
                    .map(|w| seg_dist(q, v.to(w[0]), v.to(w[1])))
                    .fold(f32::INFINITY, f32::min)
            };
            if d <= NEAR && best.is_none_or(|b| d < b.0) {
                best = Some((d, i));
            }
        }
        best.map(|b| b.1)
    }

    fn item_at(&self, s: &Sketch, v: &View, q: Pos2, ui: &Ui, cx: &Cx) -> Option<Item> {
        if let Some((c, _)) = self
            .dimension_spots(s, v, ui, cx)
            .into_iter()
            .find(|(_, r)| r.expand(3.0).contains(q))
        {
            return Some(Item::Constraint(c));
        }
        if let Some(p) = self.point_at(s, v, q, None) {
            return Some(Item::Point(p));
        }
        self.entity_at(s, v, q).map(Item::Entity)
    }

    /// Snaps a pointer position to points, the origin, midpoints and curves; with `from`, a
    /// nearly level or upright line snaps level or upright.
    fn snap(&self, s: &Sketch, v: &View, q: Pos2, from: Option<P2>, skip: Option<usize>) -> Snap {
        let free = |at: P2, kind: SnapKind| Snap {
            at,
            kind,
            horizontal: false,
            vertical: false,
        };
        if let Some(i) = self.point_at(s, v, q, skip) {
            return free(s.points[i], SnapKind::Point(i));
        }
        if v.to([0.0, 0.0]).distance(q) <= NEAR {
            return free([0.0, 0.0], SnapKind::Origin);
        }
        for (i, e) in s.entities.iter().enumerate() {
            if let Entity::Line { a, b, .. } = *e {
                let m = scale(add(s.points[a], s.points[b]), 0.5);
                if v.to(m).distance(q) <= NEAR {
                    return free(m, SnapKind::Mid(i));
                }
            }
        }
        let mut at = v.from(q);
        let mut kind = SnapKind::Free;
        if let Some(e) = self.entity_at(s, v, q) {
            if let Some(p) = nearest_on(s, &s.entities[e], at) {
                at = p;
                kind = SnapKind::On(e);
            }
        }
        let mut sn = free(at, kind);
        if let Some(f) = from {
            let (a, b) = (v.to(f), v.to(at));
            if (a.y - b.y).abs() < INFER && (a.x - b.x).abs() > INFER {
                sn.at[1] = f[1];
                sn.horizontal = true;
            } else if (a.x - b.x).abs() < INFER && (a.y - b.y).abs() > INFER {
                sn.at[0] = f[0];
                sn.vertical = true;
            }
            // A level line pulled off a curve would no longer be on it.
            if (sn.horizontal || sn.vertical) && matches!(kind, SnapKind::On(_)) {
                sn.kind = SnapKind::Free;
            }
        }
        sn
    }

    /// Makes the sketch point a snap stands for.
    fn place(s: &mut Sketch, sn: &Snap) -> usize {
        match sn.kind {
            SnapKind::Point(i) => i,
            SnapKind::Origin => origin_point(s),
            SnapKind::Mid(e) => {
                s.points.push(sn.at);
                let p = s.points.len() - 1;
                s.constraints.push(Constraint::Midpoint(p, e));
                p
            }
            SnapKind::On(e) => {
                s.points.push(sn.at);
                let p = s.points.len() - 1;
                s.constraints.push(Constraint::OnEntity(p, e));
                p
            }
            SnapKind::Free => {
                s.points.push(sn.at);
                s.points.len() - 1
            }
        }
    }

    fn add_line(s: &mut Sketch, a: usize, b: usize, construction: bool, sn: &Snap) -> usize {
        s.entities.push(Entity::Line { a, b, construction });
        let e = s.entities.len() - 1;
        if sn.horizontal {
            s.constraints.push(Constraint::Horizontal(e));
        } else if sn.vertical {
            s.constraints.push(Constraint::Vertical(e));
        }
        e
    }

    // ------------------------------------------------------------ the canvas

    pub fn show(&mut self, ui: &mut Ui, s: &mut Sketch, cx: &Cx) -> Out {
        let (rect, resp) = ui.allocate_exact_size(ui.available_size(), Sense::click_and_drag());
        if rect.width() < 4.0 || rect.height() < 4.0 {
            return Out::Stay;
        }
        let mut v = match self.view {
            Some(mut v) => {
                // The window may have changed size; keep the middle and the zoom.
                v.rect = rect;
                v
            }
            None => fit(s, cx, rect),
        };
        // Zoom about the pointer; pan with the middle or right button.
        let pointer = ui.input(|i| i.pointer.hover_pos());
        if resp.hovered() {
            let z = ui.input(|i| i.smooth_scroll_delta().y);
            if z != 0.0 {
                if let Some(q) = pointer {
                    let before = v.from(q);
                    v.scale = (v.scale * (z as f64 * 0.002).exp()).clamp(1.0, 1e7);
                    let after = v.from(q);
                    v.centre = add(v.centre, sub(before, after));
                }
            }
        }
        if resp.dragged_by(egui::PointerButton::Middle)
            || resp.dragged_by(egui::PointerButton::Secondary)
        {
            let d = resp.drag_delta();
            v.centre = add(v.centre, [-d.x as f64 / v.scale, d.y as f64 / v.scale]);
        }
        self.view = Some(v);
        let mut out = Out::Stay;

        // Keys, unless the dimension popup is being typed in.
        let typing = ui.ctx().egui_wants_keyboard_input();
        if !typing && self.popup.is_none() {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                if !self.clicks.is_empty() || self.chain.is_some() || self.dim.is_some() {
                    if self.tool == Tool::Spline && self.clicks.len() >= 2 {
                        self.finish_spline(s);
                    }
                    self.cancel();
                } else if self.tool != Tool::Select {
                    self.set_tool(Tool::Select);
                } else {
                    self.selection.clear();
                }
            }
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                if self.tool == Tool::Spline && self.clicks.len() >= 2 {
                    self.finish_spline(s);
                } else if !self.selection.is_empty()
                    && matches!(
                        self.tool,
                        Tool::Offset | Tool::LinearPattern | Tool::CircularPattern
                    )
                {
                    self.apply_tool(s);
                } else if self.clicks.is_empty() && self.chain.is_none() {
                    out = Out::Exit;
                }
            }
            if ui.input(|i| i.key_pressed(egui::Key::Delete)) && !self.selection.is_empty() {
                let items = std::mem::take(&mut self.selection);
                delete_items(s, &items);
                self.changed(s);
            }
        }

        // The pointer, snapped for the drawing tools.
        let from = self.start_point(s);
        let skip = None;
        self.hover = pointer
            .filter(|q| rect.contains(*q))
            .map(|q| self.snap(s, &v, q, from, skip));
        let shift = ui.input(|i| i.modifiers.shift || i.modifiers.command);
        let drawing = matches!(
            self.tool,
            Tool::Line
                | Tool::CentreLine
                | Tool::Rect
                | Tool::CentreRect
                | Tool::Circle
                | Tool::Arc
                | Tool::Polygon
                | Tool::Slot
                | Tool::Spline
        );
        if drawing {
            // Press-drag-release draws too: the press and the release are the two clicks.
            if resp.drag_started_by(egui::PointerButton::Primary) {
                if let Some(q) = ui.input(|i| i.pointer.press_origin()) {
                    let sn = self.snap(s, &v, q, from, skip);
                    self.click(s, &v, q, sn, ui, cx, shift);
                }
            }
            if resp.drag_stopped_by(egui::PointerButton::Primary) {
                if let Some(q) = resp.interact_pointer_pos().or(pointer) {
                    let from = self.start_point(s);
                    let sn = self.snap(s, &v, q, from, skip);
                    self.click(s, &v, q, sn, ui, cx, shift);
                }
            }
        } else if self.tool == Tool::Select || self.tool == Tool::Relations {
            if resp.drag_started_by(egui::PointerButton::Primary) {
                if let Some(q) = ui.input(|i| i.pointer.press_origin()) {
                    self.dragging = match self.point_at(s, &v, q, None) {
                        Some(p) => Some(Drag::Point(p)),
                        None => match self.entity_at(s, &v, q) {
                            Some(e) if matches!(s.entities[e], Entity::Circle { .. }) => {
                                Some(Drag::Radius(e))
                            }
                            _ => None,
                        },
                    };
                }
            }
            if let (Some(d), Some(q)) = (self.dragging, pointer) {
                if resp.dragged_by(egui::PointerButton::Primary) {
                    let to = v.from(q);
                    match d {
                        Drag::Point(p) => {
                            self.status = drag(s, p, to);
                        }
                        Drag::Radius(e) => {
                            if let Entity::Circle { c, .. } = s.entities[e] {
                                let keep = s.clone();
                                let r = len(sub(to, s.points[c])).max(1e-6);
                                if let Entity::Circle { r: old, .. } = &mut s.entities[e] {
                                    *old = r;
                                }
                                let st = solve(s);
                                if matches!(st, Status::Over { .. }) {
                                    *s = keep;
                                } else {
                                    self.status = st;
                                }
                            }
                        }
                    }
                }
            }
            if resp.drag_stopped() {
                self.dragging = None;
                self.changed(s);
            }
        }
        if resp.clicked() {
            if let Some(q) = resp.interact_pointer_pos() {
                let sn = self.snap(s, &v, q, from, skip);
                self.click(s, &v, q, sn, ui, cx, shift);
            }
        }
        if resp.double_clicked() {
            if let Some(q) = resp.interact_pointer_pos() {
                match self.tool {
                    Tool::Line => self.cancel(),
                    Tool::Spline if self.clicks.len() >= 2 => {
                        self.finish_spline(s);
                        self.cancel();
                    }
                    Tool::Select | Tool::Relations | Tool::Dimension => {
                        if let Some(Item::Constraint(c)) = self.item_at(s, &v, q, ui, cx) {
                            self.open_popup(s, c, q);
                        }
                    }
                    _ => {}
                }
            }
        }
        if resp.secondary_clicked() {
            let busy = !self.clicks.is_empty() || self.chain.is_some();
            if busy {
                if self.tool == Tool::Spline && self.clicks.len() >= 2 {
                    self.finish_spline(s);
                }
                self.cancel();
            } else if let Some(q) = resp.interact_pointer_pos() {
                if let Some(it) = self.item_at(s, &v, q, ui, cx) {
                    if !self.selection.contains(&it) {
                        self.selection = vec![it];
                    }
                }
            }
        }

        self.paint(ui, s, &v, cx);
        if let Some(o) = self.overlay_buttons(ui, rect, cx) {
            out = o;
        }
        self.popup_ui(ui, s, cx);
        if matches!(self.tool, Tool::Select | Tool::Relations) && self.clicks.is_empty() {
            resp.context_menu(|ui| self.context_menu(ui, s));
        }
        out
    }

    /// The point a line being drawn starts from, for level and upright snapping.
    fn start_point(&self, s: &Sketch) -> Option<P2> {
        match self.tool {
            Tool::Line => self.chain.and_then(|(_, last)| s.points.get(last).copied()),
            Tool::CentreLine => self.clicks.first().map(|c| c.at),
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn click(
        &mut self,
        s: &mut Sketch,
        v: &View,
        q: Pos2,
        sn: Snap,
        ui: &Ui,
        cx: &Cx,
        add_to: bool,
    ) {
        self.message = None;
        match self.tool {
            Tool::Select | Tool::Relations => {
                let it = self.item_at(s, v, q, ui, cx);
                match it {
                    Some(it) if add_to => {
                        if let Some(k) = self.selection.iter().position(|x| *x == it) {
                            self.selection.remove(k);
                        } else {
                            self.selection.push(it);
                        }
                    }
                    Some(it) => self.selection = vec![it],
                    None => self.selection.clear(),
                }
            }
            Tool::Line => match self
                .chain
                .filter(|(a, b)| *a < s.points.len() && *b < s.points.len())
            {
                None => {
                    let p = Self::place(s, &sn);
                    self.chain = Some((p, p));
                    self.changed(s);
                }
                Some((first, last)) => {
                    if sn.kind == SnapKind::Point(last) {
                        return;
                    }
                    let p = Self::place(s, &sn);
                    Self::add_line(s, last, p, false, &sn);
                    self.chain = if p == first { None } else { Some((first, p)) };
                    self.changed(s);
                }
            },
            Tool::CentreLine => {
                if let Some(a) = self.clicks.first().copied() {
                    if len(sub(sn.at, a.at)) * v.scale < 2.0 {
                        return;
                    }
                    let pa = Self::place(s, &a);
                    let pb = Self::place(s, &sn);
                    Self::add_line(s, pa, pb, true, &sn);
                    self.clicks.clear();
                    self.changed(s);
                } else {
                    self.clicks.push(sn);
                }
            }
            Tool::Rect | Tool::CentreRect | Tool::Circle | Tool::Polygon => {
                if let Some(a) = self.clicks.first().copied() {
                    if len(sub(sn.at, a.at)) * v.scale < 3.0 {
                        return;
                    }
                    match self.tool {
                        Tool::Rect => rectangle(s, &a, &sn, None),
                        Tool::CentreRect => {
                            let far = Snap {
                                at: sub(scale(a.at, 2.0), sn.at),
                                kind: SnapKind::Free,
                                horizontal: false,
                                vertical: false,
                            };
                            rectangle(s, &far, &sn, Some(&a));
                        }
                        Tool::Circle => {
                            let c = Self::place(s, &a);
                            s.entities.push(Entity::Circle {
                                c,
                                r: len(sub(sn.at, a.at)),
                                construction: false,
                            });
                        }
                        _ => polygon(s, &a, sn.at, self.options.sides.clamp(3, 64)),
                    }
                    self.clicks.clear();
                    self.changed(s);
                } else {
                    self.clicks.push(sn);
                }
            }
            Tool::Arc | Tool::Slot => {
                self.clicks.push(sn);
                if self.clicks.len() == 3 {
                    let [a, b, m] = [self.clicks[0], self.clicks[1], self.clicks[2]];
                    self.clicks.clear();
                    let ok = if self.tool == Tool::Arc {
                        three_point_arc(s, &a, &b, m.at)
                    } else {
                        slot(s, &a, &b, m.at)
                    };
                    match ok {
                        Ok(()) => self.changed(s),
                        Err(e) => self.message = Some(e),
                    }
                }
            }
            Tool::Spline => self.clicks.push(sn),
            Tool::Point => {
                let p = Self::place(s, &sn);
                let has = s
                    .entities
                    .iter()
                    .any(|e| matches!(e, Entity::Point { p: x } if *x == p));
                if !has {
                    s.entities.push(Entity::Point { p });
                }
                self.changed(s);
            }
            Tool::Trim => {
                if let Some(e) = self.entity_at(s, v, q) {
                    trim(s, e, v.from(q));
                    compact(s);
                    self.changed(s);
                }
            }
            Tool::Fillet => match self.point_at(s, v, q, None) {
                Some(p) => match sketch_fillet(s, p, self.options.fillet) {
                    Ok(()) => self.changed(s),
                    Err(e) => self.message = Some(e),
                },
                None => self.message = Some("Click the corner point where two lines meet.".into()),
            },
            Tool::Offset | Tool::LinearPattern | Tool::CircularPattern | Tool::Mirror => {
                let Some(e) = self.entity_at(s, v, q) else {
                    return;
                };
                let is_axis = matches!(
                    s.entities[e],
                    Entity::Line {
                        construction: true,
                        ..
                    }
                );
                let any = self.selection.iter().any(|i| matches!(i, Item::Entity(_)));
                if self.tool == Tool::Mirror && is_axis && any {
                    let list = self.selected_entities();
                    mirror(s, &list, e);
                    self.selection.clear();
                    self.changed(s);
                } else if let Some(k) = self.selection.iter().position(|x| *x == Item::Entity(e)) {
                    self.selection.remove(k);
                } else {
                    self.selection.push(Item::Entity(e));
                }
            }
            Tool::Dimension => self.dimension_click(s, v, q),
        }
    }

    fn dim_valid(&self, s: &Sketch) -> bool {
        match self.dim {
            Some(DimPick::Line(e)) => {
                matches!(s.entities.get(e), Some(Entity::Line { a, b, .. }) if *a < s.points.len() && *b < s.points.len())
            }
            Some(DimPick::Point(p)) => p < s.points.len(),
            None => true,
        }
    }

    fn finish_spline(&mut self, s: &mut Sketch) {
        let clicks = std::mem::take(&mut self.clicks);
        if clicks.len() >= 2 {
            let pts = clicks.iter().map(|c| Self::place(s, c)).collect();
            s.entities.push(Entity::Spline {
                pts,
                construction: false,
            });
            self.changed(s);
        }
    }

    fn selected_entities(&self) -> Vec<usize> {
        self.selection
            .iter()
            .filter_map(|i| match i {
                Item::Entity(e) => Some(*e),
                _ => None,
            })
            .collect()
    }

    fn selected_points(&self) -> Vec<usize> {
        self.selection
            .iter()
            .filter_map(|i| match i {
                Item::Point(p) => Some(*p),
                _ => None,
            })
            .collect()
    }

    /// Offset, linear or circular pattern of the selection, with the tool's settings.
    pub fn apply_tool(&mut self, s: &mut Sketch) {
        let list = self.selected_entities();
        if list.is_empty() {
            self.message = Some("Click the curves to use first.".into());
            return;
        }
        let o = self.options.clone();
        match self.tool {
            Tool::Offset => {
                let new = offset(s, &list, o.offset);
                s.entities.extend(new);
            }
            Tool::LinearPattern => {
                let a = o.dir_deg.to_radians();
                pattern_linear(s, &list, [a.cos(), a.sin()], o.count.max(1), o.spacing);
            }
            Tool::CircularPattern => {
                let centre = self
                    .selected_points()
                    .first()
                    .map_or([0.0, 0.0], |&p| s.points[p]);
                pattern_circular(s, &list, centre, o.turn_count.max(1), o.turn_deg);
            }
            _ => return,
        }
        self.selection.clear();
        self.changed(s);
    }

    // ------------------------------------------------------------ dimensions

    fn dimension_click(&mut self, s: &mut Sketch, v: &View, q: Pos2) {
        let point = self.point_at(s, v, q, None);
        let entity = if point.is_none() {
            self.entity_at(s, v, q)
        } else {
            None
        };
        let new = match (self.dim, point, entity.map(|e| &s.entities[e])) {
            (None, _, Some(Entity::Circle { .. })) => {
                let e = entity.unwrap();
                Some(Constraint::Diameter {
                    e,
                    value: measure_round(s, e) * 2.0,
                })
            }
            (None, _, Some(Entity::Arc { .. })) => {
                let e = entity.unwrap();
                Some(Constraint::Radius {
                    e,
                    value: measure_round(s, e),
                })
            }
            (None, _, Some(Entity::Line { .. })) => {
                self.dim = Some(DimPick::Line(entity.unwrap()));
                None
            }
            (None, Some(p), _) => {
                self.dim = Some(DimPick::Point(p));
                None
            }
            (Some(DimPick::Line(a)), _, Some(Entity::Line { .. })) if entity != Some(a) => {
                let b = entity.unwrap();
                Some(Constraint::Angle {
                    a,
                    b,
                    degrees: line_angle(s, a, b),
                })
            }
            (Some(DimPick::Line(e)), None, _) => {
                let (a, b) = line_ends(s, e);
                Some(Constraint::Length {
                    e,
                    value: len(sub(s.points[b], s.points[a])),
                })
            }
            (Some(DimPick::Point(a)), Some(b), _) if a != b => {
                // Points nearly level or upright get a horizontal or vertical distance.
                let d = sub(s.points[b], s.points[a]);
                let (pa, pb) = (v.to(s.points[a]), v.to(s.points[b]));
                Some(if (pa.y - pb.y).abs() < INFER {
                    Constraint::HDistance {
                        a,
                        b,
                        value: d[0].abs(),
                    }
                } else if (pa.x - pb.x).abs() < INFER {
                    Constraint::VDistance {
                        a,
                        b,
                        value: d[1].abs(),
                    }
                } else {
                    Constraint::Distance {
                        a,
                        b,
                        value: len(d),
                    }
                })
            }
            _ => {
                self.dim = None;
                self.message =
                    Some("Pick a line, a circle or arc, two points, or two lines.".into());
                None
            }
        };
        if let Some(c) = new {
            self.dim = None;
            if self.add_constraints(s, vec![c], "dimension") {
                let at = q + Vec2::new(10.0, -10.0);
                self.open_popup(s, s.constraints.len() - 1, at);
            }
        }
    }

    fn open_popup(&mut self, s: &Sketch, c: usize, at: Pos2) {
        if dimension_value(&s.constraints[c]).is_some() {
            self.popup = Some(Popup {
                constraint: c,
                text: String::new(),
                focus: true,
                at,
            });
        }
    }

    /// Sets a dimension's value and solves; a value the sketch cannot take is refused.
    pub fn set_dimension(&mut self, s: &mut Sketch, c: usize, si: f64) -> bool {
        if !(si.is_finite() && si > 0.0)
            && !matches!(s.constraints.get(c), Some(Constraint::Angle { .. }))
        {
            self.message = Some("A dimension must be more than zero.".into());
            return false;
        }
        let keep = s.clone();
        if let Some(con) = s.constraints.get_mut(c) {
            set_value(con, si);
        }
        let st = solve(s);
        if matches!(st, Status::Over { .. }) {
            *s = keep;
            self.message = Some("The sketch cannot take that value.".into());
            false
        } else {
            self.changed(s);
            true
        }
    }

    fn popup_ui(&mut self, ui: &mut Ui, s: &mut Sketch, cx: &Cx) {
        let Some(mut p) = self.popup.take() else {
            return;
        };
        let Some(con) = s.constraints.get(p.constraint).cloned() else {
            return;
        };
        let Some((value, q)) = dimension_value(&con) else {
            return;
        };
        let (unit, k) = match q {
            Quantity::Number => ("deg", 1.0),
            _ => cx.units.unit(q),
        };
        let mut keep_open = true;
        let mut apply = None;
        egui::Area::new(egui::Id::unique("dimension popup"))
            .fixed_pos(p.at)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let hint = trim_number(value / k);
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut p.text)
                                .id(egui::Id::unique("dimension popup text"))
                                .hint_text(hint)
                                .desired_width(80.0),
                        );
                        if p.focus {
                            r.request_focus();
                            p.focus = false;
                        }
                        ui.label(unit);
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        let ok = ui.button("OK").on_hover_text("Set the value (Enter)");
                        if enter || ok.clicked() {
                            keep_open = false;
                            if !p.text.trim().is_empty() {
                                apply = Some(parse_value(&p.text, q, cx.units));
                            }
                        }
                        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            keep_open = false;
                        }
                    });
                });
            });
        match apply {
            Some(Some(si)) => {
                self.set_dimension(s, p.constraint, si);
            }
            Some(None) => {
                self.message = Some(format!("\"{}\" is not a number.", p.text.trim()));
                keep_open = true;
                p.text.clear();
                p.focus = true;
            }
            None => {}
        }
        if keep_open {
            self.popup = Some(p);
        }
    }

    /// Where each dimension's text sits, and the text.
    fn dimension_layout(&self, s: &Sketch, v: &View, cx: &Cx) -> Vec<(usize, Pos2, String)> {
        let mut out = vec![];
        for (ci, c) in s.constraints.iter().enumerate() {
            let Some((value, q)) = dimension_value(c) else {
                continue;
            };
            let text = match c {
                Constraint::Angle { .. } => format!("{}°", trim_number(value)),
                Constraint::Radius { .. } => format!("R{}", trim_number(cx.units.show(q, value))),
                Constraint::Diameter { .. } => {
                    format!("Ø{}", trim_number(cx.units.show(q, value)))
                }
                _ => trim_number(cx.units.show(q, value)),
            };
            let Some(at) = dimension_anchor(s, v, c) else {
                continue;
            };
            out.push((ci, at, text));
        }
        out
    }

    fn dimension_spots(&self, s: &Sketch, v: &View, ui: &Ui, cx: &Cx) -> Vec<(usize, Rect)> {
        let font = FontId::proportional(cx.theme.text_size);
        self.dimension_layout(s, v, cx)
            .into_iter()
            .map(|(c, at, text)| {
                let g = ui
                    .painter()
                    .layout_no_wrap(text, font.clone(), Color32::BLACK);
                (
                    c,
                    Rect::from_center_size(at, g.size() + Vec2::new(8.0, 4.0)),
                )
            })
            .collect()
    }

    // ------------------------------------------------------------ relations

    /// Relations that fit the selection: a label and the constraints it adds.
    pub fn relations(&self, s: &Sketch) -> Vec<(&'static str, Vec<Constraint>)> {
        use Constraint::*;
        let ents = self.selected_entities();
        let pts = self.selected_points();
        let lines: Vec<usize> = ents
            .iter()
            .copied()
            .filter(|&e| matches!(s.entities.get(e), Some(Entity::Line { .. })))
            .collect();
        let rounds: Vec<usize> = ents
            .iter()
            .copied()
            .filter(|&e| {
                matches!(
                    s.entities.get(e),
                    Some(Entity::Circle { .. } | Entity::Arc { .. })
                )
            })
            .collect();
        let mut out: Vec<(&'static str, Vec<Constraint>)> = vec![];
        let only = |n: usize| ents.len() == n && pts.is_empty();
        if !lines.is_empty() && lines.len() == ents.len() && pts.is_empty() {
            out.push(("Horizontal", lines.iter().map(|&e| Horizontal(e)).collect()));
            out.push(("Vertical", lines.iter().map(|&e| Vertical(e)).collect()));
        }
        if lines.len() >= 2 && lines.len() == ents.len() && pts.is_empty() {
            let l0 = lines[0];
            out.push((
                "Parallel",
                lines[1..].iter().map(|&e| Parallel(l0, e)).collect(),
            ));
            if lines.len() == 2 {
                out.push(("Perpendicular", vec![Perpendicular(l0, lines[1])]));
            }
            out.push(("Equal", lines[1..].iter().map(|&e| Equal(l0, e)).collect()));
        }
        if only(2) && lines.len() == 1 && rounds.len() == 1 {
            out.push(("Tangent", vec![Tangent(lines[0], rounds[0])]));
        }
        if rounds.len() >= 2 && rounds.len() == ents.len() && pts.is_empty() {
            let r0 = rounds[0];
            out.push(("Equal", rounds[1..].iter().map(|&e| Equal(r0, e)).collect()));
            out.push((
                "Concentric",
                rounds[1..].iter().map(|&e| Concentric(r0, e)).collect(),
            ));
            if rounds.len() == 2 {
                out.push(("Tangent", vec![Tangent(r0, rounds[1])]));
            }
        }
        if pts.len() == 2 && ents.is_empty() {
            out.push(("Coincident", vec![Coincident(pts[0], pts[1])]));
        }
        if pts.len() == 1 && ents.len() == 1 {
            let e = ents[0];
            out.push(("On the curve", vec![OnEntity(pts[0], e)]));
            if lines.len() == 1 {
                out.push(("Midpoint", vec![Midpoint(pts[0], e)]));
            }
        }
        if !pts.is_empty() && ents.is_empty() {
            out.push(("Fixed", pts.iter().map(|&p| Fixed(p)).collect()));
        }
        out
    }

    pub fn add_relation(&mut self, s: &mut Sketch, add: Vec<Constraint>) {
        self.add_constraints(s, add, "relation");
    }

    pub fn toggle_construction(&mut self, s: &mut Sketch) {
        for e in self.selected_entities() {
            if let Some(
                Entity::Line { construction, .. }
                | Entity::Circle { construction, .. }
                | Entity::Arc { construction, .. }
                | Entity::Spline { construction, .. },
            ) = s.entities.get_mut(e)
            {
                *construction = !*construction;
            }
        }
        self.changed(s);
    }

    pub fn delete_selection(&mut self, s: &mut Sketch) {
        let items = std::mem::take(&mut self.selection);
        delete_items(s, &items);
        self.changed(s);
    }

    fn context_menu(&mut self, ui: &mut Ui, s: &mut Sketch) {
        if self.selection.is_empty() {
            ui.label("Select items for relations.");
            return;
        }
        for (label, add) in self.relations(s) {
            if ui.button(label).clicked() {
                self.add_relation(s, add);
                ui.close();
            }
        }
        if !self.selected_entities().is_empty() && ui.button("Construction on/off").clicked() {
            self.toggle_construction(s);
            ui.close();
        }
        ui.separator();
        if ui.button("Delete").clicked() {
            self.delete_selection(s);
            ui.close();
        }
    }

    // ------------------------------------------------------------ painting

    fn ink(&self, cx: &Cx, light: bool) -> (Color32, Color32, Color32) {
        let full = if light { FULL } else { color(&cx.theme.text) };
        (UNDER, full, OVER)
    }

    /// Points that cannot be dragged: each is pulled a little each way and must stay put.
    fn defined_points(&mut self, s: &Sketch) -> Vec<bool> {
        if let Some((k, d)) = &self.defined {
            if k == s {
                return d.clone();
            }
        }
        let n = s.points.len();
        // While a point is dragged, the colours from before the drag stand; they are worked
        // out again when it is let go.
        if self.dragging.is_some() {
            if let Some((_, d)) = &self.defined {
                if d.len() == n {
                    return d.clone();
                }
            }
        }
        let d = match &self.status {
            Status::Full => vec![true; n],
            Status::Over { .. } => vec![false; n],
            Status::Under { .. } if n > 80 => vec![false; n],
            Status::Under { .. } => {
                let size = sketch_extent(s).max(1e-4);
                let step = 0.05 * size;
                (0..n)
                    .map(|i| {
                        [[step, 0.0], [0.0, step]].iter().all(|dv| {
                            let mut t = s.clone();
                            let p0 = t.points[i];
                            drag(&mut t, i, add(p0, *dv));
                            len(sub(t.points[i], p0)) < 1e-6 * size
                        })
                    })
                    .collect()
            }
        };
        self.defined = Some((s.clone(), d.clone()));
        d
    }

    fn paint(&mut self, ui: &Ui, s: &Sketch, v: &View, cx: &Cx) {
        let t = cx.theme;
        let p = ui.painter_at(v.rect);
        // The canvas: the view's own background.
        let (top, foot) = match &t.viewport {
            Some([a, b]) => (color(a), color(b)),
            None => (color(&t.background), color(&t.background)),
        };
        let mut mesh = egui::Mesh::default();
        let r = v.rect;
        for (q, c) in [
            (r.left_top(), top),
            (r.right_top(), top),
            (r.left_bottom(), foot),
            (r.right_bottom(), foot),
        ] {
            mesh.colored_vertex(q, c);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        p.add(mesh);
        let bg = top.lerp_to_gamma(foot, 0.5);
        let light = (bg.r() as u32 + bg.g() as u32 + bg.b() as u32) > 3 * 128;
        let text = if light { FULL } else { color(&t.text) };
        let faint = text.gamma_multiply(0.08);
        let faint2 = text.gamma_multiply(0.16);
        // Grid.
        let step = grid_step(v.scale);
        let lo = v.from(r.left_bottom());
        let hi = v.from(r.right_top());
        let mut i0 = (lo[0] / step).floor() as i64;
        while (i0 as f64) * step <= hi[0] {
            let x = v.to([i0 as f64 * step, 0.0]).x;
            let c = if i0 % 5 == 0 { faint2 } else { faint };
            p.vline(x, r.y_range(), Stroke::new(1.0, c));
            i0 += 1;
        }
        let mut j0 = (lo[1] / step).floor() as i64;
        while (j0 as f64) * step <= hi[1] {
            let y = v.to([0.0, j0 as f64 * step]).y;
            let c = if j0 % 5 == 0 { faint2 } else { faint };
            p.hline(r.x_range(), y, Stroke::new(1.0, c));
            j0 += 1;
        }
        // The plane's axes through the origin.
        let o = v.to([0.0, 0.0]);
        p.hline(
            r.x_range(),
            o.y,
            Stroke::new(1.0, Color32::from_rgb(200, 70, 70).gamma_multiply(0.5)),
        );
        p.vline(
            o.x,
            r.y_range(),
            Stroke::new(1.0, Color32::from_rgb(60, 160, 80).gamma_multiply(0.5)),
        );
        // The part's edges, flattened onto the plane.
        let edge = text.gamma_multiply(0.28);
        let near = text.gamma_multiply(0.55);
        for e in cx.edges {
            let a = s.plane.to_local(e[0]);
            let b = s.plane.to_local(e[1]);
            let on = a[2].abs() < 1e-5 && b[2].abs() < 1e-5;
            p.line_segment(
                [v.to([a[0], a[1]]), v.to([b[0], b[1]])],
                Stroke::new(1.0, if on { near } else { edge }),
            );
        }
        // Origin mark.
        let red = Color32::from_rgb(200, 70, 70);
        p.arrow(o, Vec2::new(22.0, 0.0), Stroke::new(1.5, red));
        p.arrow(
            o,
            Vec2::new(0.0, -22.0),
            Stroke::new(1.5, Color32::from_rgb(60, 160, 80)),
        );
        p.circle_stroke(o, 3.0, Stroke::new(1.5, text));

        // Geometry, coloured by how well it is defined.
        let (under, full, over) = self.ink(cx, light);
        let defined = self.defined_points(s);
        let conflicts: Vec<usize> = match &self.status {
            Status::Over { conflicts } => conflicts.clone(),
            _ => vec![],
        };
        let mut red_entities = vec![];
        for &c in &conflicts {
            if let Some(con) = s.constraints.get(c) {
                red_entities.extend(constraint_entities(s, con));
            }
        }
        let accent = color(&t.accent);
        let select = Color32::from_rgb(0xF0, 0x8C, 0x00);
        for (i, e) in s.entities.iter().enumerate() {
            let pts = samples(s, e);
            let fully = entity_points(e)
                .iter()
                .all(|&k| defined.get(k).copied().unwrap_or(false))
                && match e {
                    Entity::Circle { .. } => round_defined(s, i, &defined),
                    _ => true,
                };
            let mut c = if red_entities.contains(&i) {
                over
            } else if fully {
                full
            } else {
                under
            };
            if self.selection.contains(&Item::Entity(i)) {
                c = select;
            }
            let construction = matches!(
                e,
                Entity::Line {
                    construction: true,
                    ..
                } | Entity::Circle {
                    construction: true,
                    ..
                } | Entity::Arc {
                    construction: true,
                    ..
                } | Entity::Spline {
                    construction: true,
                    ..
                }
            );
            let hovered = self.hover.is_some_and(|h| h.kind == SnapKind::On(i));
            let w = if hovered { 2.6 } else { 1.8 };
            if let [only] = pts[..] {
                let q = v.to(only);
                p.circle_filled(q, 3.5, c);
                continue;
            }
            let q: Vec<Pos2> = pts.iter().map(|&x| v.to(x)).collect();
            if construction {
                dashed(&p, &q, Stroke::new(1.2, c.gamma_multiply(0.85)));
            } else {
                p.add(egui::Shape::line(q, Stroke::new(w, c)));
            }
        }
        for (i, pt) in s.points.iter().enumerate() {
            if !Self::used(s, i) {
                continue;
            }
            let mut c = if defined.get(i).copied().unwrap_or(false) {
                full
            } else {
                under
            };
            if self.selection.contains(&Item::Point(i)) {
                c = select;
            }
            p.circle_filled(v.to(*pt), 2.6, c);
        }
        // Relations as small marks beside their geometry.
        self.paint_relations(&p, s, v, text, &conflicts, over);
        // Dimensions.
        let font = FontId::proportional(t.text_size);
        for (ci, at, label) in self.dimension_layout(s, v, cx) {
            let c = if conflicts.contains(&ci) {
                over
            } else if self.selection.contains(&Item::Constraint(ci)) {
                select
            } else {
                text
            };
            dimension_lines(&p, s, v, &s.constraints[ci], at, c.gamma_multiply(0.7));
            let g = p.layout_no_wrap(label, font.clone(), c);
            let box_ = Rect::from_center_size(at, g.size() + Vec2::new(8.0, 4.0));
            p.rect_filled(box_, CornerRadius::same(3), bg.gamma_multiply(0.92));
            p.galley(box_.min + Vec2::new(4.0, 2.0), g, c);
        }
        // What the current tool would make.
        self.paint_preview(&p, s, v, accent);
        if let Some(h) = self.hover {
            let q = v.to(h.at);
            match h.kind {
                SnapKind::Point(_) | SnapKind::Origin => {
                    p.circle_stroke(q, 6.0, Stroke::new(1.5, accent));
                }
                SnapKind::Mid(_) => {
                    let d = 6.0;
                    p.add(egui::Shape::closed_line(
                        vec![
                            q + Vec2::new(0.0, -d),
                            q + Vec2::new(d, 0.0),
                            q + Vec2::new(0.0, d),
                            q + Vec2::new(-d, 0.0),
                        ],
                        Stroke::new(1.5, accent),
                    ));
                }
                _ => {}
            }
            if h.horizontal || h.vertical {
                let tag = if h.horizontal { "H" } else { "V" };
                p.text(
                    q + Vec2::new(10.0, 10.0),
                    egui::Align2::LEFT_TOP,
                    tag,
                    FontId::proportional(t.text_size * 0.85),
                    accent,
                );
            }
        }
        // Words: what this is, how defined it is, what to do next, where the pointer is.
        let (status, sc) = status_text(&self.status, light, cx.theme);
        let title = format!("{}  ·  {}", cx.name, s.on);
        let small = FontId::proportional(t.text_size * 0.9);
        p.text(
            r.left_top() + Vec2::new(12.0, 10.0),
            egui::Align2::LEFT_TOP,
            title,
            FontId::proportional(t.text_size),
            text,
        );
        p.text(
            r.left_top() + Vec2::new(12.0, 14.0 + t.text_size),
            egui::Align2::LEFT_TOP,
            status,
            small.clone(),
            sc,
        );
        let hint = self.message.clone().unwrap_or_else(|| {
            self.tool
                .hint(
                    self.clicks.len() + self.dim.is_some() as usize,
                    self.chain.is_some(),
                )
                .to_string()
        });
        let hc = if self.message.is_some() {
            color(&t.warning)
        } else {
            text.gamma_multiply(0.8)
        };
        let g = p.layout(hint, small.clone(), hc, (r.width() - 40.0).max(100.0));
        let at = Pos2::new(
            r.center().x - g.size().x / 2.0,
            r.bottom() - g.size().y - 30.0,
        );
        p.rect_filled(
            Rect::from_min_size(at - Vec2::new(8.0, 4.0), g.size() + Vec2::new(16.0, 8.0)),
            CornerRadius::same(4),
            bg.gamma_multiply(0.9),
        );
        p.galley(at, g, hc);
        if let Some(h) = self.hover {
            let u = cx.units;
            let txt = format!(
                "x {}   y {}",
                u.text(Quantity::Length, h.at[0]),
                u.text(Quantity::Length, h.at[1])
            );
            p.text(
                r.left_bottom() + Vec2::new(12.0, -10.0),
                egui::Align2::LEFT_BOTTOM,
                txt,
                small,
                text.gamma_multiply(0.7),
            );
        }
    }

    fn paint_relations(
        &self,
        p: &egui::Painter,
        s: &Sketch,
        v: &View,
        ink: Color32,
        conflicts: &[usize],
        over: Color32,
    ) {
        use Constraint::*;
        let centre = middle(s, v);
        // How many marks each entity carries already, so they stack instead of overlapping.
        let mut count = vec![0usize; s.entities.len()];
        for (ci, c) in s.constraints.iter().enumerate() {
            let col = if conflicts.contains(&ci) {
                over
            } else if self.selection.contains(&Item::Constraint(ci)) {
                Color32::from_rgb(0xF0, 0x8C, 0x00)
            } else {
                ink.gamma_multiply(0.75)
            };
            let (e, mark) = match *c {
                Horizontal(e) => (e, Mark::H),
                Vertical(e) => (e, Mark::V),
                Parallel(_, e) => (e, Mark::Parallel),
                Perpendicular(_, e) => (e, Mark::Perpendicular),
                Equal(_, e) => (e, Mark::Equal),
                Tangent(_, e) => (e, Mark::Tangent),
                Concentric(_, e) => (e, Mark::Concentric),
                Fixed(pt) if pt < s.points.len() => {
                    mark_box(
                        p,
                        v.to(s.points[pt]) + Vec2::new(10.0, 10.0),
                        Mark::Fixed,
                        col,
                    );
                    continue;
                }
                Midpoint(pt, _) if pt < s.points.len() => {
                    mark_box(
                        p,
                        v.to(s.points[pt]) + Vec2::new(10.0, -10.0),
                        Mark::Mid,
                        col,
                    );
                    continue;
                }
                _ => continue,
            };
            let Some(ent) = s.entities.get(e) else {
                continue;
            };
            let pts = samples(s, ent);
            if pts.is_empty() {
                continue;
            }
            let k = count[e];
            count[e] += 1;
            // A third of the way along a line (its dimension sits in the middle), inside the
            // shape; beside the middle of a curve.
            let (at, dir) = if pts.len() == 2 {
                (
                    add(pts[0], scale(sub(pts[1], pts[0]), 0.3)),
                    unit(sub(pts[1], pts[0])),
                )
            } else {
                let m = pts.len() / 2;
                (
                    pts[m],
                    unit(sub(
                        pts[(m + 1).min(pts.len() - 1)],
                        pts[m.saturating_sub(1)],
                    )),
                )
            };
            let q = v.to(at);
            let mut side = Vec2::new(-dir[1] as f32, -dir[0] as f32);
            if (centre - q).dot(side) < 0.0 {
                side = -side;
            }
            let along = Vec2::new(dir[0] as f32, -dir[1] as f32) * (16.0 * k as f32);
            mark_box(p, q + side * 13.0 + along, mark, col);
        }
    }

    fn paint_preview(&self, p: &egui::Painter, s: &Sketch, v: &View, accent: Color32) {
        let Some(h) = self.hover else {
            return;
        };
        let st = Stroke::new(1.5, accent);
        let line = |a: P2, b: P2| {
            p.line_segment([v.to(a), v.to(b)], st);
        };
        let at = h.at;
        match (self.tool, &self.clicks[..]) {
            (Tool::Line, _) => {
                if let Some(&from) = self.chain.and_then(|(_, last)| s.points.get(last)) {
                    line(from, at);
                    let l = len(sub(at, from));
                    if l > 0.0 {
                        p.text(
                            v.to(at) + Vec2::new(12.0, -18.0),
                            egui::Align2::LEFT_BOTTOM,
                            trim_number(l * 1000.0),
                            FontId::proportional(12.0),
                            accent,
                        );
                    }
                }
            }
            (Tool::CentreLine, [a]) => dashed(p, &[v.to(a.at), v.to(at)], st),
            (Tool::Rect, [a]) => {
                let (x0, y0, x1, y1) = (a.at[0], a.at[1], at[0], at[1]);
                for (u, w) in [
                    ([x0, y0], [x1, y0]),
                    ([x1, y0], [x1, y1]),
                    ([x1, y1], [x0, y1]),
                    ([x0, y1], [x0, y0]),
                ] {
                    line(u, w);
                }
            }
            (Tool::CentreRect, [m]) => {
                let c = sub(scale(m.at, 2.0), at);
                let (x0, y0, x1, y1) = (c[0], c[1], at[0], at[1]);
                for (u, w) in [
                    ([x0, y0], [x1, y0]),
                    ([x1, y0], [x1, y1]),
                    ([x1, y1], [x0, y1]),
                    ([x0, y1], [x0, y0]),
                ] {
                    line(u, w);
                }
            }
            (Tool::Circle, [c]) => {
                p.circle_stroke(v.to(c.at), (len(sub(at, c.at)) * v.scale) as f32, st);
            }
            (Tool::Polygon, [c]) => {
                let n = self.options.sides.clamp(3, 64);
                let r0 = sub(at, c.at);
                let pts: Vec<Pos2> = (0..n)
                    .map(|k| {
                        let a = std::f64::consts::TAU * k as f64 / n as f64;
                        let (sn, cs) = a.sin_cos();
                        v.to(add(
                            c.at,
                            [r0[0] * cs - r0[1] * sn, r0[0] * sn + r0[1] * cs],
                        ))
                    })
                    .collect();
                p.add(egui::Shape::closed_line(pts, st));
            }
            (Tool::Arc, [a]) => line(a.at, at),
            (Tool::Arc, [a, b]) => {
                if let Some((c, _)) = circle_through(a.at, b.at, at) {
                    let pts = arc_samples(c, a.at, b.at, at);
                    p.add(egui::Shape::line(
                        pts.iter().map(|&x| v.to(x)).collect(),
                        st,
                    ));
                }
            }
            (Tool::Slot, [a]) => line(a.at, at),
            (Tool::Slot, [a, b]) => {
                let mut t = s.clone();
                if slot(&mut t, a, b, at).is_ok() {
                    for e in &t.entities[s.entities.len()..] {
                        let q: Vec<Pos2> = samples(&t, e).iter().map(|&x| v.to(x)).collect();
                        p.add(egui::Shape::line(q, st));
                    }
                }
            }
            (Tool::Spline, cl) if !cl.is_empty() => {
                let mut pts: Vec<P2> = cl.iter().map(|c| c.at).collect();
                pts.push(at);
                let q: Vec<Pos2> = catmull(&pts).iter().map(|&x| v.to(x)).collect();
                p.add(egui::Shape::line(q, st));
            }
            (Tool::Dimension, _) => {
                if let Some(DimPick::Line(e)) = self.dim.filter(|_| self.dim_valid(s)) {
                    let (a, b) = line_ends(s, e);
                    p.line_segment(
                        [v.to(s.points[a]), v.to(s.points[b])],
                        Stroke::new(3.0, accent.gamma_multiply(0.5)),
                    );
                }
                if let Some(DimPick::Point(a)) = self.dim.filter(|_| self.dim_valid(s)) {
                    p.circle_stroke(v.to(s.points[a]), 7.0, st);
                }
            }
            _ => {}
        }
    }

    /// The ✓ and ✗ in the canvas corner.
    fn overlay_buttons(&self, ui: &mut Ui, rect: Rect, cx: &Cx) -> Option<Out> {
        let ink = crate::shell::Ink::of(cx.theme);
        let size = Vec2::new(40.0, 32.0);
        let ok_rect = Rect::from_min_size(rect.right_top() + Vec2::new(-96.0, 10.0), size);
        let no_rect = Rect::from_min_size(rect.right_top() + Vec2::new(-52.0, 10.0), size);
        let mut out = None;
        let fill = color(&cx.theme.card[1]);
        for (r, icon, tip, o) in [
            (
                ok_rect,
                crate::icons::Icon::Ok,
                "Exit the sketch and keep it (Enter)",
                Out::Exit,
            ),
            (
                no_rect,
                crate::icons::Icon::Cancel,
                "Leave the sketch without its changes",
                Out::Cancel,
            ),
        ] {
            let resp = ui
                .interact(r, egui::Id::unique(("sketch corner", tip)), Sense::click())
                .on_hover_text(tip);
            let p = ui.painter();
            p.rect_filled(
                r,
                CornerRadius::same(ink.radius),
                if resp.hovered() { ink.hover } else { fill },
            );
            p.rect_stroke(
                r,
                CornerRadius::same(ink.radius),
                Stroke::new(1.0, ink.edge),
                egui::StrokeKind::Inside,
            );
            let c = if o == Out::Exit { ink.accent } else { OVER };
            crate::icons::paint(
                p,
                Rect::from_center_size(r.center(), Vec2::splat(20.0)),
                icon,
                c,
            );
            if resp.clicked() {
                out = Some(o);
            }
        }
        out
    }
}

// ---------------------------------------------------------------- shapes

/// A rectangle from `lo` to `hi` with its width and height dimensioned, as the tool and the
/// dimension tool would make it (for scripted walks through the app).
pub fn scripted_rectangle(s: &mut Sketch, lo: P2, hi: P2) {
    let snap = |at: P2| Snap {
        at,
        kind: if at == [0.0, 0.0] {
            SnapKind::Origin
        } else {
            SnapKind::Free
        },
        horizontal: false,
        vertical: false,
    };
    let n = s.entities.len();
    rectangle(s, &snap(lo), &snap(hi), None);
    s.constraints.push(Constraint::Length {
        e: n,
        value: (hi[0] - lo[0]).abs(),
    });
    s.constraints.push(Constraint::Length {
        e: n + 1,
        value: (hi[1] - lo[1]).abs(),
    });
}

/// A circle with its diameter dimensioned (for scripted walks).
pub fn scripted_circle(s: &mut Sketch, c: P2, d: f64) {
    s.points.push(c);
    let p = s.points.len() - 1;
    s.entities.push(Entity::Circle {
        c: p,
        r: d / 2.0,
        construction: false,
    });
    let e = s.entities.len() - 1;
    s.constraints.push(Constraint::Diameter { e, value: d });
}

/// The sketch's origin point, made fixed at (0, 0) the first time something snaps to it.
fn origin_point(s: &mut Sketch) -> usize {
    let found = s.constraints.iter().find_map(|c| match c {
        Constraint::Fixed(p) if s.points.get(*p).is_some_and(|q| q[0] == 0.0 && q[1] == 0.0) => {
            Some(*p)
        }
        _ => None,
    });
    found.unwrap_or_else(|| {
        s.points.push([0.0, 0.0]);
        let p = s.points.len() - 1;
        s.constraints.push(Constraint::Fixed(p));
        p
    })
}

/// A rectangle from corner `a` to corner `c`: four lines, two level and two upright. With a
/// centre snap, a construction diagonal has its midpoint there.
fn rectangle(s: &mut Sketch, a: &Snap, c: &Snap, centre: Option<&Snap>) {
    let pa = Editor::place(s, a);
    let pc = Editor::place(s, c);
    let (qa, qc) = (s.points[pa], s.points[pc]);
    s.points.push([qc[0], qa[1]]);
    let pb = s.points.len() - 1;
    s.points.push([qa[0], qc[1]]);
    let pd = s.points.len() - 1;
    let n = s.entities.len();
    for (x, y) in [(pa, pb), (pb, pc), (pc, pd), (pd, pa)] {
        s.entities.push(Entity::Line {
            a: x,
            b: y,
            construction: false,
        });
    }
    s.constraints.extend([
        Constraint::Horizontal(n),
        Constraint::Vertical(n + 1),
        Constraint::Horizontal(n + 2),
        Constraint::Vertical(n + 3),
    ]);
    if let Some(m) = centre {
        s.entities.push(Entity::Line {
            a: pa,
            b: pc,
            construction: true,
        });
        let diag = s.entities.len() - 1;
        let pm = Editor::place(s, m);
        s.entities.push(Entity::Point { p: pm });
        s.constraints.push(Constraint::Midpoint(pm, diag));
    }
}

/// A regular polygon: equal sides with their corners on a construction circle.
fn polygon(s: &mut Sketch, c: &Snap, corner: P2, n: usize) {
    let pc = Editor::place(s, c);
    let centre = s.points[pc];
    let r0 = sub(corner, centre);
    let r = len(r0);
    let first = s.points.len();
    for k in 0..n {
        let a = std::f64::consts::TAU * k as f64 / n as f64;
        let (sn, cs) = a.sin_cos();
        s.points.push(add(
            centre,
            [r0[0] * cs - r0[1] * sn, r0[0] * sn + r0[1] * cs],
        ));
    }
    s.entities.push(Entity::Circle {
        c: pc,
        r,
        construction: true,
    });
    let circle = s.entities.len() - 1;
    let l0 = s.entities.len();
    for k in 0..n {
        s.entities.push(Entity::Line {
            a: first + k,
            b: first + (k + 1) % n,
            construction: false,
        });
        s.constraints.push(Constraint::OnEntity(first + k, circle));
    }
    for k in 1..n {
        s.constraints.push(Constraint::Equal(l0, l0 + k));
    }
}

/// The circle through three points: centre and radius.
fn circle_through(a: P2, b: P2, m: P2) -> Option<(P2, f64)> {
    let d = 2.0 * (a[0] * (b[1] - m[1]) + b[0] * (m[1] - a[1]) + m[0] * (a[1] - b[1]));
    if d.abs() < 1e-18 {
        return None;
    }
    let a2 = dot(a, a);
    let b2 = dot(b, b);
    let m2 = dot(m, m);
    let x = (a2 * (b[1] - m[1]) + b2 * (m[1] - a[1]) + m2 * (a[1] - b[1])) / d;
    let y = (a2 * (m[0] - b[0]) + b2 * (a[0] - m[0]) + m2 * (b[0] - a[0])) / d;
    let c = [x, y];
    Some((c, len(sub(a, c))))
}

/// Whether going counter-clockwise from `a` to `b` about `c` passes `m`.
fn ccw_passes(c: P2, a: P2, b: P2, m: P2) -> bool {
    let tau = std::f64::consts::TAU;
    let t = |p: P2| angle(sub(p, c));
    let ab = (t(b) - t(a)).rem_euclid(tau);
    let am = (t(m) - t(a)).rem_euclid(tau);
    am < ab
}

fn arc_samples(c: P2, a: P2, b: P2, m: P2) -> Vec<P2> {
    let (from, to) = if ccw_passes(c, a, b, m) {
        (a, b)
    } else {
        (b, a)
    };
    let r = len(sub(from, c));
    let a0 = angle(sub(from, c));
    let sweep = (angle(sub(to, c)) - a0).rem_euclid(std::f64::consts::TAU);
    (0..=48)
        .map(|k| {
            let t = a0 + sweep * k as f64 / 48.0;
            add(c, [r * t.cos(), r * t.sin()])
        })
        .collect()
}

fn three_point_arc(s: &mut Sketch, a: &Snap, b: &Snap, m: P2) -> Result<(), String> {
    let (c, _) = circle_through(a.at, b.at, m)
        .ok_or("The three points are in a line; click a point off the line.")?;
    let pa = Editor::place(s, a);
    let pb = Editor::place(s, b);
    s.points.push(c);
    let pc = s.points.len() - 1;
    let (from, to) = if ccw_passes(c, a.at, b.at, m) {
        (pa, pb)
    } else {
        (pb, pa)
    };
    s.entities.push(Entity::Arc {
        c: pc,
        a: from,
        b: to,
        construction: false,
    });
    Ok(())
}

/// A straight slot: two half circles joined by two lines, with a construction centre line.
fn slot(s: &mut Sketch, c1: &Snap, c2: &Snap, rim: P2) -> Result<(), String> {
    let d = sub(c2.at, c1.at);
    if len(d) < 1e-9 {
        return Err("The two ends of a slot must be apart.".into());
    }
    let u = unit(d);
    let n = [-u[1], u[0]];
    let r = cross(u, sub(rim, c1.at)).abs();
    if r < 1e-9 {
        return Err("Click away from the centre line to set the width.".into());
    }
    let p1 = Editor::place(s, c1);
    let p2 = Editor::place(s, c2);
    let (q1, q2) = (s.points[p1], s.points[p2]);
    let mut pt = |x: P2| {
        s.points.push(x);
        s.points.len() - 1
    };
    let a1 = pt(add(q1, scale(n, r)));
    let a2 = pt(add(q2, scale(n, r)));
    let b1 = pt(sub(q1, scale(n, r)));
    let b2 = pt(sub(q2, scale(n, r)));
    let e0 = s.entities.len();
    s.entities.extend([
        Entity::Line {
            a: a1,
            b: a2,
            construction: false,
        },
        Entity::Arc {
            c: p2,
            a: b2,
            b: a2,
            construction: false,
        },
        Entity::Line {
            a: b2,
            b: b1,
            construction: false,
        },
        Entity::Arc {
            c: p1,
            a: a1,
            b: b1,
            construction: false,
        },
        Entity::Line {
            a: p1,
            b: p2,
            construction: true,
        },
    ]);
    s.constraints.extend([
        Constraint::Tangent(e0, e0 + 1),
        Constraint::Tangent(e0 + 2, e0 + 1),
        Constraint::Tangent(e0 + 2, e0 + 3),
        Constraint::Tangent(e0, e0 + 3),
        Constraint::Equal(e0 + 1, e0 + 3),
    ]);
    Ok(())
}

// ---------------------------------------------------------------- geometry of entities

pub fn entity_points(e: &Entity) -> Vec<usize> {
    match e {
        Entity::Line { a, b, .. } => vec![*a, *b],
        Entity::Circle { c, .. } => vec![*c],
        Entity::Arc { c, a, b, .. } => vec![*c, *a, *b],
        Entity::Spline { pts, .. } => pts.clone(),
        Entity::Point { p } => vec![*p],
    }
}

fn line_ends(s: &Sketch, e: usize) -> (usize, usize) {
    match s.entities.get(e) {
        Some(Entity::Line { a, b, .. }) => (*a, *b),
        _ => (0, 0),
    }
}

fn line_angle(s: &Sketch, a: usize, b: usize) -> f64 {
    let (a1, b1) = line_ends(s, a);
    let (a2, b2) = line_ends(s, b);
    let u1 = sub(s.points[b1], s.points[a1]);
    let u2 = sub(s.points[b2], s.points[a2]);
    cross(u1, u2).atan2(dot(u1, u2)).abs().to_degrees()
}

fn measure_round(s: &Sketch, e: usize) -> f64 {
    match s.entities.get(e) {
        Some(Entity::Circle { r, .. }) => *r,
        Some(Entity::Arc { c, a, .. }) => len(sub(s.points[*a], s.points[*c])),
        _ => 0.0,
    }
}

fn catmull(pts: &[P2]) -> Vec<P2> {
    if pts.len() < 2 {
        return pts.to_vec();
    }
    let n = pts.len();
    let get = |i: isize| pts[i.clamp(0, n as isize - 1) as usize];
    let mut out = vec![pts[0]];
    for i in 0..n - 1 {
        let (p0, p1, p2, p3) = (
            get(i as isize - 1),
            get(i as isize),
            get(i as isize + 1),
            get(i as isize + 2),
        );
        for k in 1..=16 {
            let t = k as f64 / 16.0;
            let (t2, t3) = (t * t, t * t * t);
            let f = |a: usize| {
                0.5 * (2.0 * p1[a]
                    + (-p0[a] + p2[a]) * t
                    + (2.0 * p0[a] - 5.0 * p1[a] + 4.0 * p2[a] - p3[a]) * t2
                    + (-p0[a] + 3.0 * p1[a] - 3.0 * p2[a] + p3[a]) * t3)
            };
            out.push([f(0), f(1)]);
        }
    }
    out
}

/// Points along an entity, for drawing and for finding it under the pointer.
fn samples(s: &Sketch, e: &Entity) -> Vec<P2> {
    let ok = entity_points(e).iter().all(|&i| i < s.points.len());
    if !ok {
        return vec![];
    }
    let q = |i: usize| s.points[i];
    match *e {
        Entity::Line { a, b, .. } => vec![q(a), q(b)],
        Entity::Circle { c, r, .. } => (0..=64)
            .map(|k| {
                let t = std::f64::consts::TAU * k as f64 / 64.0;
                add(q(c), [r * t.cos(), r * t.sin()])
            })
            .collect(),
        Entity::Arc { c, a, b, .. } => {
            let (cc, pa, pb) = (q(c), q(a), q(b));
            let r = len(sub(pa, cc));
            let a0 = angle(sub(pa, cc));
            let mut sweep = (angle(sub(pb, cc)) - a0).rem_euclid(std::f64::consts::TAU);
            if sweep < 1e-12 {
                sweep = std::f64::consts::TAU;
            }
            (0..=48)
                .map(|k| {
                    let t = a0 + sweep * k as f64 / 48.0;
                    add(cc, [r * t.cos(), r * t.sin()])
                })
                .collect()
        }
        Entity::Spline { ref pts, .. } => {
            let p: Vec<P2> = pts.iter().map(|&i| q(i)).collect();
            catmull(&p)
        }
        Entity::Point { p } => vec![q(p)],
    }
}

/// The point on an entity nearest `at`.
fn nearest_on(s: &Sketch, e: &Entity, at: P2) -> Option<P2> {
    match *e {
        Entity::Line { a, b, .. } => {
            let (pa, pb) = (s.points[a], s.points[b]);
            let ab = sub(pb, pa);
            let l2 = dot(ab, ab);
            if l2 <= 0.0 {
                return None;
            }
            let t = (dot(sub(at, pa), ab) / l2).clamp(0.0, 1.0);
            Some(add(pa, scale(ab, t)))
        }
        Entity::Circle { c, r, .. } => Some(add(s.points[c], scale(unit(sub(at, s.points[c])), r))),
        Entity::Arc { c, a, .. } => {
            let r = len(sub(s.points[a], s.points[c]));
            Some(add(s.points[c], scale(unit(sub(at, s.points[c])), r)))
        }
        _ => None,
    }
}

fn seg_dist(q: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_sq();
    let t = if l2 > 0.0 {
        ((q - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (a + ab * t).distance(q)
}

fn sketch_extent(s: &Sketch) -> f64 {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    for e in &s.entities {
        for p in samples(s, e) {
            for a in 0..2 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
    }
    let d = len(sub(hi, lo));
    if d.is_finite() {
        d
    } else {
        0.0
    }
}

/// A circle's radius is set when something holds it.
fn round_defined(s: &Sketch, e: usize, defined: &[bool]) -> bool {
    s.constraints.iter().any(|c| match *c {
        Constraint::Radius { e: x, .. }
        | Constraint::Diameter { e: x, .. }
        | Constraint::Length { e: x, .. } => x == e,
        Constraint::Equal(a, b) | Constraint::Tangent(a, b) => a == e || b == e,
        Constraint::OnEntity(p, x) => x == e && defined.get(p).copied().unwrap_or(false),
        _ => false,
    })
}

fn constraint_entities(s: &Sketch, c: &Constraint) -> Vec<usize> {
    use Constraint::*;
    let of_point = |p: usize| -> Vec<usize> {
        s.entities
            .iter()
            .enumerate()
            .filter(|(_, e)| entity_points(e).contains(&p))
            .map(|(i, _)| i)
            .collect()
    };
    match *c {
        Horizontal(e) | Vertical(e) | Length { e, .. } | Radius { e, .. } | Diameter { e, .. } => {
            vec![e]
        }
        Parallel(a, b) | Perpendicular(a, b) | Tangent(a, b) | Equal(a, b) | Concentric(a, b) => {
            vec![a, b]
        }
        Angle { a, b, .. } => vec![a, b],
        OnEntity(p, e) | Midpoint(p, e) => {
            let mut v = of_point(p);
            v.push(e);
            v
        }
        Coincident(a, b)
        | Distance { a, b, .. }
        | HDistance { a, b, .. }
        | VDistance { a, b, .. } => {
            let mut v = of_point(a);
            v.extend(of_point(b));
            v
        }
        Fixed(p) => of_point(p),
    }
}

// ---------------------------------------------------------------- dimensions

/// A dimension's value (SI, or degrees for an angle) and what it measures.
pub fn dimension_value(c: &Constraint) -> Option<(f64, Quantity)> {
    match *c {
        Constraint::Distance { value, .. }
        | Constraint::HDistance { value, .. }
        | Constraint::VDistance { value, .. }
        | Constraint::Length { value, .. }
        | Constraint::Radius { value, .. }
        | Constraint::Diameter { value, .. } => Some((value, Quantity::Length)),
        Constraint::Angle { degrees, .. } => Some((degrees, Quantity::Number)),
        _ => None,
    }
}

fn set_value(c: &mut Constraint, v: f64) {
    match c {
        Constraint::Distance { value, .. }
        | Constraint::HDistance { value, .. }
        | Constraint::VDistance { value, .. }
        | Constraint::Length { value, .. }
        | Constraint::Radius { value, .. }
        | Constraint::Diameter { value, .. } => *value = v,
        Constraint::Angle { degrees, .. } => *degrees = v,
        _ => {}
    }
}

/// A typed value: a number, with an optional unit (mm, cm, m, in, ft; deg for angles).
/// Without a unit it is in the units shown.
pub fn parse_value(text: &str, q: Quantity, units: Units) -> Option<f64> {
    let t = text.trim().replace(',', ".");
    let split = t
        .find(|c: char| {
            !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E')
        })
        .unwrap_or(t.len());
    // "1e" would take a unit's "e"; only treat e as an exponent when a digit follows.
    let (num, unit) = t.split_at(split);
    let v: f64 = num.trim().parse().ok()?;
    if !v.is_finite() {
        return None;
    }
    let unit = unit.trim().to_lowercase();
    if q == Quantity::Number {
        return match unit.as_str() {
            "" | "deg" | "°" | "degrees" => Some(v),
            "rad" => Some(v.to_degrees()),
            _ => None,
        };
    }
    let k = match unit.as_str() {
        "" => units.unit(q).1,
        "mm" => 1e-3,
        "cm" => 1e-2,
        "m" => 1.0,
        "in" | "\"" => 0.0254,
        "ft" | "'" => 0.3048,
        _ => return None,
    };
    Some(v * k)
}

/// A number with at most three decimals and no trailing zeros.
pub fn trim_number(v: f64) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".into()
    } else {
        s.into()
    }
}

/// Where a dimension's value is written.
/// The middle of a sketch's points on screen, so dimensions can sit outside the shape.
fn middle(s: &Sketch, v: &View) -> Pos2 {
    let used: Vec<P2> = (0..s.points.len())
        .filter(|&i| s.entities.iter().any(|e| entity_points(e).contains(&i)))
        .map(|i| s.points[i])
        .collect();
    if used.is_empty() {
        return v.to([0.0, 0.0]);
    }
    let n = used.len() as f64;
    let c = used.iter().fold([0.0, 0.0], |m, p| add(m, *p));
    v.to(scale(c, 1.0 / n))
}

fn dimension_anchor(s: &Sketch, v: &View, c: &Constraint) -> Option<Pos2> {
    let pt = |i: usize| s.points.get(i).copied();
    let centre = middle(s, v);
    let beside = |a: P2, b: P2| {
        let (qa, qb) = (v.to(a), v.to(b));
        let d = (qb - qa).normalized();
        let mut n = Vec2::new(d.y, -d.x);
        let mid = qa + (qb - qa) * 0.5;
        // Away from the middle of the sketch; up or left when that does not decide it.
        let away = (mid - centre).dot(n);
        if away < -1.0 || (away.abs() <= 1.0 && (n.y > 0.0 || (n.y == 0.0 && n.x > 0.0))) {
            n = -n;
        }
        mid + n * 24.0
    };
    match *c {
        Constraint::Length { e, .. } => {
            let (a, b) = line_ends(s, e);
            Some(beside(pt(a)?, pt(b)?))
        }
        Constraint::Distance { a, b, .. } => Some(beside(pt(a)?, pt(b)?)),
        Constraint::HDistance { a, b, .. } => {
            let (pa, pb) = (pt(a)?, pt(b)?);
            let y = pa[1].max(pb[1]);
            Some(v.to([(pa[0] + pb[0]) / 2.0, y]) + Vec2::new(0.0, -22.0))
        }
        Constraint::VDistance { a, b, .. } => {
            let (pa, pb) = (pt(a)?, pt(b)?);
            let x = pa[0].max(pb[0]);
            Some(v.to([x, (pa[1] + pb[1]) / 2.0]) + Vec2::new(26.0, 0.0))
        }
        Constraint::Radius { e, .. } | Constraint::Diameter { e, .. } => {
            let ent = s.entities.get(e)?;
            let (c0, r) = match *ent {
                Entity::Circle { c, r, .. } => (pt(c)?, r),
                Entity::Arc { c, a, b, .. } => {
                    // Over the middle of the arc.
                    let (cc, pa, pb) = (pt(c)?, pt(a)?, pt(b)?);
                    let a0 = angle(sub(pa, cc));
                    let sweep = (angle(sub(pb, cc)) - a0).rem_euclid(std::f64::consts::TAU);
                    let t = a0 + sweep / 2.0;
                    let r = len(sub(pa, cc));
                    let q = v.to(add(cc, [r * t.cos(), r * t.sin()]));
                    let out = Vec2::new(t.cos() as f32, -t.sin() as f32);
                    return Some(q + out * 20.0);
                }
                _ => return None,
            };
            let k = std::f64::consts::FRAC_1_SQRT_2;
            Some(v.to(add(c0, [r * k, r * k])) + Vec2::new(18.0, -18.0))
        }
        Constraint::Angle { a, b, .. } => {
            let (a1, b1) = line_ends(s, a);
            let (a2, b2) = line_ends(s, b);
            let m1 = scale(add(pt(a1)?, pt(b1)?), 0.5);
            let m2 = scale(add(pt(a2)?, pt(b2)?), 0.5);
            Some(v.to(scale(add(m1, m2), 0.5)) + Vec2::new(0.0, -14.0))
        }
        _ => None,
    }
}

/// Thin extension and leader lines from a dimension's text to what it measures.
fn dimension_lines(
    p: &egui::Painter,
    s: &Sketch,
    v: &View,
    c: &Constraint,
    at: Pos2,
    ink: Color32,
) {
    let st = Stroke::new(1.0, ink);
    let pt = |i: usize| s.points.get(i).map(|q| v.to(*q));
    let pair = match *c {
        Constraint::Length { e, .. } => {
            let (a, b) = line_ends(s, e);
            pt(a).zip(pt(b))
        }
        Constraint::Distance { a, b, .. }
        | Constraint::HDistance { a, b, .. }
        | Constraint::VDistance { a, b, .. } => pt(a).zip(pt(b)),
        Constraint::Radius { e, .. } | Constraint::Diameter { e, .. } => {
            if let Some(Entity::Circle { c, .. } | Entity::Arc { c, .. }) = s.entities.get(e) {
                if let Some(cc) = pt(*c) {
                    p.line_segment([cc, at], st);
                }
            }
            None
        }
        _ => None,
    };
    if let Some((a, b)) = pair {
        // A dimension line through the text, parallel to what it measures, with ticks.
        let (a2, b2) = match *c {
            Constraint::HDistance { .. } => (Pos2::new(a.x, at.y), Pos2::new(b.x, at.y)),
            Constraint::VDistance { .. } => (Pos2::new(at.x, a.y), Pos2::new(at.x, b.y)),
            _ => {
                let off = at - (a + (b - a) * 0.5);
                (a + off, b + off)
            }
        };
        p.line_segment([a, a2], st);
        p.line_segment([b, b2], st);
        p.line_segment([a2, b2], st);
        let d = (b2 - a2).normalized() * 5.0;
        p.line_segment([a2, a2 + d], Stroke::new(2.0, ink));
        p.line_segment([b2, b2 - d], Stroke::new(2.0, ink));
    }
}

fn grid_step(scale: f64) -> f64 {
    // The smallest 1, 2 or 5 times a power of ten that is at least 14 pixels.
    let want = 14.0 / scale;
    let k = 10f64.powf(want.log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if m * k >= want {
            return m * k;
        }
    }
    10.0 * k
}

/// The first view of a sketch: its geometry and the part around it, or 100 mm about the
/// origin when both are empty.
fn fit(s: &Sketch, cx: &Cx, rect: Rect) -> View {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut grow = |p: P2| {
        for a in 0..2 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    };
    for e in &s.entities {
        for p in samples(s, e) {
            grow(p);
        }
    }
    for e in cx.edges {
        for q in e {
            let l = s.plane.to_local(*q);
            grow([l[0], l[1]]);
        }
    }
    grow([0.0, 0.0]);
    if !(hi[0] - lo[0] > 1e-6 || hi[1] - lo[1] > 1e-6) {
        lo = [-0.05, -0.05];
        hi = [0.05, 0.05];
    }
    let w = (hi[0] - lo[0]).max(0.01);
    let h = (hi[1] - lo[1]).max(0.01);
    let room = rect.shrink2(Vec2::new(rect.width() * 0.2, rect.height() * 0.2));
    let scale = (room.width() as f64 / w)
        .min(room.height() as f64 / h)
        .max(1.0);
    View {
        rect,
        centre: [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0],
        scale,
    }
}

pub fn status_text(st: &Status, light: bool, t: &Theme) -> (String, Color32) {
    let full = if light { FULL } else { color(&t.text) };
    match st {
        Status::Full => ("Fully defined".into(), full),
        Status::Under { free } => (
            format!(
                "Under defined: {free} way{} left to move",
                if *free == 1 { "" } else { "s" }
            ),
            UNDER,
        ),
        Status::Over { conflicts } => (
            format!(
                "Over defined: {} conflicting relation{} or dimension{}",
                conflicts.len(),
                if conflicts.len() == 1 { "" } else { "s" },
                if conflicts.len() == 1 { "" } else { "s" }
            ),
            OVER,
        ),
    }
}

fn dashed(p: &egui::Painter, pts: &[Pos2], st: Stroke) {
    for w in pts.windows(2) {
        p.extend(egui::Shape::dashed_line(&[w[0], w[1]], st, 6.0, 4.0));
    }
}

#[derive(Clone, Copy)]
enum Mark {
    H,
    V,
    Parallel,
    Perpendicular,
    Equal,
    Tangent,
    Concentric,
    Fixed,
    Mid,
}

/// A small relation symbol in a box, drawn with lines.
fn mark_box(p: &egui::Painter, at: Pos2, m: Mark, c: Color32) {
    let r = Rect::from_center_size(at, Vec2::splat(13.0));
    p.rect_stroke(
        r,
        CornerRadius::same(2),
        Stroke::new(1.0, c.gamma_multiply(0.6)),
        egui::StrokeKind::Inside,
    );
    let st = Stroke::new(1.2, c);
    let q = |x: f32, y: f32| r.min + Vec2::new(x, y);
    match m {
        Mark::H => {
            p.line_segment([q(3.0, 6.5), q(10.0, 6.5)], st);
        }
        Mark::V => {
            p.line_segment([q(6.5, 3.0), q(6.5, 10.0)], st);
        }
        Mark::Parallel => {
            p.line_segment([q(3.5, 10.0), q(6.5, 3.0)], st);
            p.line_segment([q(6.5, 10.0), q(9.5, 3.0)], st);
        }
        Mark::Perpendicular => {
            p.line_segment([q(3.0, 10.0), q(10.0, 10.0)], st);
            p.line_segment([q(6.5, 10.0), q(6.5, 3.0)], st);
        }
        Mark::Equal => {
            p.line_segment([q(3.0, 5.0), q(10.0, 5.0)], st);
            p.line_segment([q(3.0, 8.0), q(10.0, 8.0)], st);
        }
        Mark::Tangent => {
            p.circle_stroke(q(6.5, 7.5), 2.8, st);
            p.line_segment([q(2.5, 4.5), q(10.5, 4.5)], st);
        }
        Mark::Concentric => {
            p.circle_stroke(r.center(), 4.5, st);
            p.circle_stroke(r.center(), 2.0, st);
        }
        Mark::Fixed => {
            p.line_segment([q(3.0, 9.0), q(10.0, 9.0)], st);
            for x in [4.0, 6.5, 9.0] {
                p.line_segment([q(x, 9.0), q(x - 1.5, 11.0)], st);
            }
            p.line_segment([q(6.5, 3.0), q(6.5, 9.0)], st);
        }
        Mark::Mid => {
            p.add(egui::Shape::closed_line(
                vec![q(6.5, 3.0), q(10.0, 6.5), q(6.5, 10.0), q(3.0, 6.5)],
                st,
            ));
        }
    }
}

// ---------------------------------------------------------------- deleting

/// The constraint with point and entity indices passed through the maps; `None` when
/// anything it refers to is gone.
fn remap(
    c: &Constraint,
    p: &dyn Fn(usize) -> Option<usize>,
    e: &dyn Fn(usize) -> Option<usize>,
) -> Option<Constraint> {
    use Constraint::*;
    Some(match *c {
        Coincident(a, b) => Coincident(p(a)?, p(b)?),
        OnEntity(a, b) => OnEntity(p(a)?, e(b)?),
        Horizontal(x) => Horizontal(e(x)?),
        Vertical(x) => Vertical(e(x)?),
        Parallel(a, b) => Parallel(e(a)?, e(b)?),
        Perpendicular(a, b) => Perpendicular(e(a)?, e(b)?),
        Tangent(a, b) => Tangent(e(a)?, e(b)?),
        Equal(a, b) => Equal(e(a)?, e(b)?),
        Concentric(a, b) => Concentric(e(a)?, e(b)?),
        Fixed(a) => Fixed(p(a)?),
        Midpoint(a, b) => Midpoint(p(a)?, e(b)?),
        Distance { a, b, value } => Distance {
            a: p(a)?,
            b: p(b)?,
            value,
        },
        HDistance { a, b, value } => HDistance {
            a: p(a)?,
            b: p(b)?,
            value,
        },
        VDistance { a, b, value } => VDistance {
            a: p(a)?,
            b: p(b)?,
            value,
        },
        Length { e: x, value } => Length { e: e(x)?, value },
        Radius { e: x, value } => Radius { e: e(x)?, value },
        Diameter { e: x, value } => Diameter { e: e(x)?, value },
        Angle { a, b, degrees } => Angle {
            a: e(a)?,
            b: e(b)?,
            degrees,
        },
    })
}

fn point_refs(c: &Constraint) -> Vec<usize> {
    use Constraint::*;
    match *c {
        Coincident(a, b)
        | Distance { a, b, .. }
        | HDistance { a, b, .. }
        | VDistance { a, b, .. } => {
            vec![a, b]
        }
        OnEntity(a, _) | Midpoint(a, _) | Fixed(a) => vec![a],
        _ => vec![],
    }
}

/// Removes points no entity or relation uses, keeping the indices of the rest in step.
pub fn compact(s: &mut Sketch) {
    let n = s.points.len();
    let mut used = vec![false; n];
    for e in &s.entities {
        for p in entity_points(e) {
            if p < n {
                used[p] = true;
            }
        }
    }
    // A point held only by "Fixed" is not worth keeping; other relations keep it.
    for c in &s.constraints {
        if !matches!(c, Constraint::Fixed(_)) {
            for p in point_refs(c) {
                if p < n {
                    used[p] = true;
                }
            }
        }
    }
    let mut map = vec![None; n];
    let mut k = 0;
    for i in 0..n {
        if used[i] {
            map[i] = Some(k);
            k += 1;
        }
    }
    if k == n {
        return;
    }
    let pm = |i: usize| map.get(i).copied().flatten();
    let em = Some;
    s.points = (0..n).filter(|&i| used[i]).map(|i| s.points[i]).collect();
    for e in &mut s.entities {
        match e {
            Entity::Line { a, b, .. } => {
                *a = pm(*a).unwrap_or(0);
                *b = pm(*b).unwrap_or(0);
            }
            Entity::Circle { c, .. } => *c = pm(*c).unwrap_or(0),
            Entity::Arc { c, a, b, .. } => {
                *c = pm(*c).unwrap_or(0);
                *a = pm(*a).unwrap_or(0);
                *b = pm(*b).unwrap_or(0);
            }
            Entity::Spline { pts, .. } => {
                for p in pts {
                    *p = pm(*p).unwrap_or(0);
                }
            }
            Entity::Point { p } => *p = pm(*p).unwrap_or(0),
        }
    }
    s.constraints = s
        .constraints
        .iter()
        .filter_map(|c| remap(c, &pm, &em))
        .collect();
}

/// Deletes selected relations, dimensions, entities and points (with what uses them).
pub fn delete_items(s: &mut Sketch, items: &[Item]) {
    let mut gone_e: Vec<usize> = vec![];
    let mut gone_c: Vec<usize> = vec![];
    for it in items {
        match *it {
            Item::Entity(e) => gone_e.push(e),
            Item::Constraint(c) => gone_c.push(c),
            Item::Point(p) => {
                for (i, e) in s.entities.iter().enumerate() {
                    if entity_points(e).contains(&p) {
                        gone_e.push(i);
                    }
                }
                for (i, c) in s.constraints.iter().enumerate() {
                    if point_refs(c).contains(&p) {
                        gone_c.push(i);
                    }
                }
            }
        }
    }
    let keep_c: Vec<Constraint> = s
        .constraints
        .iter()
        .enumerate()
        .filter(|(i, _)| !gone_c.contains(i))
        .map(|(_, c)| c.clone())
        .collect();
    s.constraints = keep_c;
    let ne = s.entities.len();
    let mut emap = vec![None; ne];
    let mut k = 0;
    for (i, m) in emap.iter_mut().enumerate() {
        if !gone_e.contains(&i) {
            *m = Some(k);
            k += 1;
        }
    }
    s.entities = s
        .entities
        .iter()
        .enumerate()
        .filter(|(i, _)| !gone_e.contains(i))
        .map(|(_, e)| e.clone())
        .collect();
    let em = |i: usize| emap.get(i).copied().flatten();
    let pm = Some;
    s.constraints = s
        .constraints
        .iter()
        .filter_map(|c| remap(c, &pm, &em))
        .collect();
    compact(s);
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Event;

    /// Feeds real pointer and key events through the editor, one per frame.
    struct Hand {
        ctx: egui::Context,
        ed: Editor,
        sketch: Sketch,
        theme: Theme,
        time: f64,
    }

    impl Hand {
        fn new(tool: Tool) -> Self {
            let mut sketch = new_sketch(Plane::front(), "Front plane");
            let mut ed = Editor::new(0, &mut sketch);
            ed.tool = tool;
            let mut h = Self {
                ctx: egui::Context::default(),
                ed,
                sketch,
                theme: crate::theme::load().0.remove(0),
                time: 0.0,
            };
            h.frame(vec![]);
            h
        }
        fn frame(&mut self, events: Vec<Event>) -> Out {
            self.time += 0.05;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let (ed, s, t) = (&mut self.ed, &mut self.sketch, &self.theme);
            let mut out = Out::Stay;
            let mut o = self.ctx.clone().run_ui(input, |ui| {
                egui::CentralPanel::no_frame().show(ui, |ui| {
                    let cx = Cx {
                        theme: t,
                        units: Units::SiMm,
                        edges: &[],
                        name: "Sketch 1",
                    };
                    out = ed.show(ui, s, &cx);
                });
            });
            o.textures_delta.clear();
            out
        }
        fn button(&mut self, pos: Pos2, pressed: bool) {
            self.frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]);
        }
        fn click_screen(&mut self, q: Pos2) {
            self.frame(vec![Event::PointerMoved(q)]);
            self.button(q, true);
            self.button(q, false);
            self.time += 1.0; // never a double click
            self.frame(vec![]);
        }
        fn click(&mut self, p: P2) {
            let q = self.ed.screen(p);
            self.click_screen(q);
        }
        fn key(&mut self, key: egui::Key) -> Out {
            self.frame(vec![Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }])
        }
        fn count(&self, f: impl Fn(&Constraint) -> bool) -> usize {
            self.sketch.constraints.iter().filter(|c| f(c)).count()
        }
    }

    #[test]
    fn drawing_a_rectangle_adds_four_lines_with_relations() {
        let mut h = Hand::new(Tool::Rect);
        h.click([-0.021, -0.012]);
        h.click([0.019, 0.011]);
        let lines = h
            .sketch
            .entities
            .iter()
            .filter(|e| {
                matches!(
                    e,
                    Entity::Line {
                        construction: false,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(lines, 4);
        assert_eq!(h.count(|c| matches!(c, Constraint::Horizontal(_))), 2);
        assert_eq!(h.count(|c| matches!(c, Constraint::Vertical(_))), 2);
        // Corners are shared, so the four lines close.
        assert_eq!(h.sketch.points.len(), 4);
        assert!(topo_cad::profile(&h.sketch).is_ok());
        assert!(
            matches!(h.ed.status, Status::Under { free: 4 }),
            "{:?}",
            h.ed.status
        );
    }

    #[test]
    fn a_rectangle_from_the_origin_with_two_dimensions_is_fully_defined() {
        let mut h = Hand::new(Tool::Rect);
        h.click([0.0, 0.0]);
        h.click([0.03, 0.02]);
        assert!(
            matches!(h.ed.status, Status::Under { free: 2 }),
            "{:?}",
            h.ed.status
        );
        h.ed.set_tool(Tool::Dimension);
        // Bottom line, then empty space below it.
        h.click([0.015, 0.0]);
        h.click([0.015, -0.01]);
        assert!(h.ed.popup_open());
        h.frame(vec![Event::Text("40".into())]);
        h.key(egui::Key::Enter);
        // Right line.
        h.click([0.04, 0.01]);
        h.click([0.05, 0.01]);
        h.frame(vec![Event::Text("20".into())]);
        h.key(egui::Key::Enter);
        assert_eq!(h.ed.status, Status::Full);
        let far = h
            .sketch
            .points
            .iter()
            .fold([0.0f64; 2], |m, p| [m[0].max(p[0]), m[1].max(p[1])]);
        assert!(
            (far[0] - 0.04).abs() < 1e-9 && (far[1] - 0.02).abs() < 1e-9,
            "{far:?}"
        );
        // Everything is black now.
        let d = h.ed.defined_points(&h.sketch.clone());
        assert!(d.iter().all(|x| *x));
    }

    #[test]
    fn dimension_popup_sets_length() {
        let mut h = Hand::new(Tool::Line);
        h.click([0.0, 0.0]);
        h.click([0.03, 0.0]);
        h.key(egui::Key::Escape);
        assert_eq!(h.sketch.entities.len(), 1);
        assert_eq!(
            h.count(|c| matches!(c, Constraint::Horizontal(_))),
            1,
            "level line inferred"
        );
        h.ed.set_tool(Tool::Dimension);
        h.click([0.015, 0.0]);
        h.click([0.015, 0.012]);
        assert!(h.ed.popup_open(), "typing box is open");
        h.frame(vec![Event::Text("40".into())]);
        h.key(egui::Key::Enter);
        assert!(!h.ed.popup_open());
        let has = h.sketch.constraints.iter().any(
            |c| matches!(c, Constraint::Length { e: 0, value } if (*value - 0.04).abs() < 1e-12),
        );
        assert!(has, "{:?}", h.sketch.constraints);
        let (a, b) = line_ends(&h.sketch, 0);
        let l = len(sub(h.sketch.points[b], h.sketch.points[a]));
        assert!((l - 0.04).abs() < 1e-9, "{l}");
        // A unit typed with the value wins over the units shown.
        let c = h.sketch.constraints.len() - 1;
        h.ed.open_popup(&h.sketch, c, Pos2::new(500.0, 300.0));
        h.frame(vec![]);
        h.frame(vec![Event::Text("1 in".into())]);
        h.key(egui::Key::Enter);
        let (a, b) = line_ends(&h.sketch, 0);
        let l = len(sub(h.sketch.points[b], h.sketch.points[a]));
        assert!((l - 0.0254).abs() < 1e-9, "{l}");
    }

    #[test]
    fn a_second_dimension_on_the_same_line_is_refused() {
        let mut h = Hand::new(Tool::Line);
        h.click([0.0, 0.0]);
        h.click([0.03, 0.01]);
        h.key(egui::Key::Escape);
        h.ed.set_tool(Tool::Dimension);
        h.click([0.015, 0.005]);
        h.click([0.0, 0.03]);
        // Esc closes the typing box and keeps the measured value.
        h.key(egui::Key::Escape);
        assert!(!h.ed.popup_open());
        h.click([0.015, 0.005]);
        h.click([0.0, 0.03]);
        assert_eq!(h.count(|c| matches!(c, Constraint::Length { .. })), 1);
        assert!(h
            .ed
            .message
            .as_deref()
            .unwrap_or("")
            .contains("over-define"));
    }

    #[test]
    fn undo_under_an_open_line_does_not_panic() {
        let mut h = Hand::new(Tool::Line);
        let empty = h.sketch.clone();
        h.click([0.01, 0.01]);
        assert_eq!(h.sketch.points.len(), 1);
        // Undo takes the point away while the editor still holds it as the chain's start.
        h.sketch = empty.clone();
        h.frame(vec![egui::Event::PointerMoved(Pos2::new(600.0, 300.0))]);
        h.click([0.03, 0.02]);
        // And with the reset the app does after undo: nothing half drawn is left.
        h.ed.selection = vec![Item::Point(7), Item::Entity(3)];
        h.sketch = empty;
        h.ed.reset(&mut h.sketch);
        assert!(h.ed.selection.is_empty() && h.ed.chain.is_none());
        h.frame(vec![egui::Event::PointerMoved(Pos2::new(500.0, 300.0))]);
        h.click([0.0, 0.02]);
        h.click([0.02, 0.02]);
        assert_eq!(h.sketch.entities.len(), 1);
    }

    #[test]
    fn enter_exits_and_esc_ends_the_tool() {
        let mut h = Hand::new(Tool::Circle);
        assert_eq!(h.key(egui::Key::Escape), Out::Stay);
        assert_eq!(h.ed.tool, Tool::Select);
        assert_eq!(h.key(egui::Key::Enter), Out::Exit);
    }

    #[test]
    fn tools_make_closed_shapes() {
        for tool in [
            Tool::Circle,
            Tool::Polygon,
            Tool::Slot,
            Tool::CentreRect,
            Tool::Arc,
        ] {
            let mut h = Hand::new(tool);
            match tool {
                Tool::Slot => {
                    h.click([-0.02, 0.0]);
                    h.click([0.02, 0.003]);
                    h.click([0.0, 0.01]);
                }
                Tool::Arc => {
                    h.click([-0.02, 0.0]);
                    h.click([0.02, 0.0]);
                    h.click([0.0, 0.02]);
                }
                _ => {
                    h.click([0.0, 0.0]);
                    h.click([0.02, 0.015]);
                }
            }
            assert!(
                !matches!(h.ed.status, Status::Over { .. }),
                "{tool:?}: {:?}",
                h.ed.status
            );
            if tool != Tool::Arc {
                let p = topo_cad::profile(&h.sketch).unwrap_or_else(|e| panic!("{tool:?}: {e}"));
                assert!(p.area() > 1e-5, "{tool:?}");
            } else {
                assert!(matches!(h.sketch.entities[0], Entity::Arc { .. }));
            }
        }
    }

    #[test]
    fn deleting_a_line_keeps_the_rest_consistent() {
        let mut h = Hand::new(Tool::Rect);
        h.click([0.0, 0.0]);
        h.click([0.03, 0.02]);
        delete_items(&mut h.sketch, &[Item::Entity(1)]);
        assert_eq!(h.sketch.entities.len(), 3);
        for c in &h.sketch.constraints {
            for e in constraint_entities(&h.sketch, c) {
                assert!(e < 3);
            }
        }
        assert!(topo_cad::profile(&h.sketch).is_err(), "open now");
        h.ed.changed(&mut h.sketch);
        assert!(!matches!(h.ed.status, Status::Over { .. }));
    }

    #[test]
    fn relations_on_two_lines() {
        let mut h = Hand::new(Tool::Line);
        h.click([0.0, 0.0]);
        h.click([0.03, 0.013]);
        h.key(egui::Key::Escape);
        h.click([0.0, 0.02]);
        h.click([0.01, 0.05]);
        h.key(egui::Key::Escape);
        h.ed.selection = vec![Item::Entity(0), Item::Entity(1)];
        let rel = h.ed.relations(&h.sketch);
        let names: Vec<&str> = rel.iter().map(|r| r.0).collect();
        assert!(
            names.contains(&"Perpendicular") && names.contains(&"Parallel"),
            "{names:?}"
        );
        let perp = rel.into_iter().find(|r| r.0 == "Perpendicular").unwrap().1;
        h.ed.add_relation(&mut h.sketch, perp);
        assert!((line_angle(&h.sketch, 0, 1) - 90.0).abs() < 1e-6);
    }

    #[test]
    fn typed_values_take_units() {
        assert_eq!(
            parse_value("12", Quantity::Length, Units::SiMm),
            Some(0.012)
        );
        assert_eq!(
            parse_value("2 cm", Quantity::Length, Units::SiMm),
            Some(0.02)
        );
        assert_eq!(
            parse_value("1in", Quantity::Length, Units::SiMm),
            Some(0.0254)
        );
        assert_eq!(
            parse_value("45", Quantity::Number, Units::Imperial),
            Some(45.0)
        );
        assert_eq!(parse_value("abc", Quantity::Length, Units::SiMm), None);
        assert_eq!(trim_number(40.0), "40");
        assert_eq!(trim_number(2.50), "2.5");
    }
}
