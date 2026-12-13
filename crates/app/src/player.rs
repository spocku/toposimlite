//! Playing a test back: the player's state, where a time falls between frames, and the
//! in-between displacements, values and body poses.
use crate::plot::plot_at;
use crate::theme::{color, Theme};
use crate::{App, Tab};
use eframe::egui::{self, CornerRadius, FontId, Rect, Ui, Vec2};
use std::sync::Arc;
use std::time::Instant;
use topo_tests::{Frame, Timeline};

/// Wall-clock seconds a whole run takes at 1x.
pub const PLAY_SECONDS: f64 = 4.0;
/// Seconds of one 0 -> 1 -> 0 swing of "Animate".
pub const SWING_SECONDS: f64 = 2.4;
pub const SPEEDS: [f64; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];

#[derive(Clone, Debug, PartialEq)]
pub struct Player {
    pub playing: bool,
    /// On the run's own timeline (load share, seconds or share of the pull).
    pub t: f64,
    pub speed: f64,
    pub looping: bool,
}

impl Default for Player {
    fn default() -> Self {
        Self {
            playing: false,
            t: 0.0,
            speed: 1.0,
            looping: false,
        }
    }
}

impl Player {
    /// Moves on by `dt` wall-clock seconds over a run spanning `span`.
    pub fn step(&mut self, dt: f64, span: (f64, f64)) {
        let (a, b) = span;
        let len = (b - a).max(0.0);
        if !self.playing || len <= 0.0 {
            self.t = self.t.clamp(a, b.max(a));
            return;
        }
        let mut t = self.t.clamp(a, b) + dt * self.speed * len / PLAY_SECONDS;
        if t >= b {
            if self.looping {
                t = a + (t - a) % len;
            } else {
                t = b;
                self.playing = false;
            }
        }
        self.t = t;
    }

    /// Back to the start when at the end, then plays.
    pub fn play(&mut self, span: (f64, f64)) {
        if self.t >= span.1 || self.t < span.0 {
            self.t = span.0;
        }
        self.playing = true;
    }
}

/// First and last frame times.
pub fn span(frames: &[Frame]) -> (f64, f64) {
    match (frames.first(), frames.last()) {
        (Some(a), Some(b)) => (a.t, b.t),
        _ => (0.0, 1.0),
    }
}

/// The frames either side of `t` and how far along from the first to the second (0..1).
pub fn locate(frames: &[Frame], t: f64) -> (usize, usize, f64) {
    let n = frames.len();
    if n == 0 {
        return (0, 0, 0.0);
    }
    if t <= frames[0].t {
        return (0, 0, 0.0);
    }
    if t >= frames[n - 1].t {
        return (n - 1, n - 1, 0.0);
    }
    // The first frame after t; frames are in time order.
    let j = frames.partition_point(|f| f.t <= t).clamp(1, n - 1);
    let (a, b) = (frames[j - 1].t, frames[j].t);
    let f = if b > a { (t - a) / (b - a) } else { 0.0 };
    (j - 1, j, f.clamp(0.0, 1.0))
}

pub fn lerp(a: &[f64], b: &[f64], f: f64) -> Vec<f64> {
    if b.len() != a.len() || f <= 0.0 {
        return a.to_vec();
    }
    a.iter().zip(b).map(|(x, y)| x + (y - x) * f).collect()
}

/// Rotation matrix (row by row) to a unit quaternion (w, x, y, z).
fn quat(m: &[f64; 12]) -> [f64; 4] {
    let r = |i: usize, j: usize| m[3 * i + j];
    let tr = r(0, 0) + r(1, 1) + r(2, 2);
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [
            0.25 * s,
            (r(2, 1) - r(1, 2)) / s,
            (r(0, 2) - r(2, 0)) / s,
            (r(1, 0) - r(0, 1)) / s,
        ]
    } else if r(0, 0) > r(1, 1) && r(0, 0) > r(2, 2) {
        let s = (1.0 + r(0, 0) - r(1, 1) - r(2, 2)).sqrt() * 2.0;
        [
            (r(2, 1) - r(1, 2)) / s,
            0.25 * s,
            (r(0, 1) + r(1, 0)) / s,
            (r(0, 2) + r(2, 0)) / s,
        ]
    } else if r(1, 1) > r(2, 2) {
        let s = (1.0 + r(1, 1) - r(0, 0) - r(2, 2)).sqrt() * 2.0;
        [
            (r(0, 2) - r(2, 0)) / s,
            (r(0, 1) + r(1, 0)) / s,
            0.25 * s,
            (r(1, 2) + r(2, 1)) / s,
        ]
    } else {
        let s = (1.0 + r(2, 2) - r(0, 0) - r(1, 1)).sqrt() * 2.0;
        [
            (r(1, 0) - r(0, 1)) / s,
            (r(0, 2) + r(2, 0)) / s,
            (r(1, 2) + r(2, 1)) / s,
            0.25 * s,
        ]
    };
    let l = q.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-300);
    q.map(|v| v / l)
}

/// Unit quaternion to a rotation matrix, row by row.
fn matrix([w, x, y, z]: [f64; 4]) -> [f64; 9] {
    [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y - w * z),
        2.0 * (x * z + w * y),
        2.0 * (x * y + w * z),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z - w * x),
        2.0 * (x * z - w * y),
        2.0 * (y * z + w * x),
        1.0 - 2.0 * (x * x + y * y),
    ]
}

/// Translation straight, rotation by normalized quaternion lerp.
pub fn lerp_pose(a: &[f64; 12], b: &[f64; 12], f: f64) -> [f64; 12] {
    if a == b || f <= 0.0 {
        return *a;
    }
    if f >= 1.0 {
        return *b;
    }
    let (p, mut q) = (quat(a), quat(b));
    // The short way round.
    if p.iter().zip(&q).map(|(x, y)| x * y).sum::<f64>() < 0.0 {
        q = q.map(|v| -v);
    }
    // Normalized lerp at a corrected share, so equal steps turn equal angles.
    let cos = p
        .iter()
        .zip(&q)
        .map(|(x, y)| x * y)
        .sum::<f64>()
        .clamp(-1.0, 1.0);
    let angle = cos.acos();
    let (wa, wb) = if angle > 1e-6 {
        let s = angle.sin();
        (((1.0 - f) * angle).sin() / s, (f * angle).sin() / s)
    } else {
        (1.0 - f, f)
    };
    let m: [f64; 4] = std::array::from_fn(|k| wa * p[k] + wb * q[k]);
    let l = m.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-300);
    let r = matrix(m.map(|v| v / l));
    let mut out = [0.0; 12];
    out[..9].copy_from_slice(&r);
    for k in 9..12 {
        out[k] = a[k] + (b[k] - a[k]) * f;
    }
    out
}

/// What a moment of the run means, for the bar under the view.
pub fn label(timeline: Timeline, t: f64, units: topo_core::Units) -> String {
    match timeline {
        Timeline::Ramp => format!("Load ramp: {:.0} % of full load", 100.0 * t),
        Timeline::Share => format!("Pull: {:.0} %", 100.0 * t),
        Timeline::Time => units.text(topo_core::Quantity::Time, t),
    }
}

/// Where "Animate" is in its 0 -> 1 -> 0 swing after `seconds`.
pub fn swing(seconds: f64) -> f64 {
    let u = (seconds / SWING_SECONDS).rem_euclid(1.0);
    0.5 - 0.5 * (std::f64::consts::TAU * u).cos()
}

/// How much of the deformation to draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Deform {
    /// Exaggerated so the bending can be seen (a run in time is shown at true size).
    Auto,
    /// True size.
    True,
    Custom(f32),
}

impl Deform {
    pub fn times(self) -> Option<f32> {
        match self {
            Deform::Auto => None,
            Deform::True => Some(1.0),
            Deform::Custom(k) => Some(k),
        }
    }
}

/// What goes in the bar under the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bar {
    None,
    /// A result that does not move: Animate and the deformation scale.
    Still,
    /// A test with frames to play.
    Player(Timeline),
}

const BAR: f32 = 38.0;

/// The drawn part's triangles, by scene version and share of the deformation drawn.
pub type ProbeTris = ((u64, u32), Arc<Vec<topo_core::mesh::Tri>>);

impl App {
    /// Share of the deformation drawn this frame.
    pub(crate) fn deform_shown(&self) -> f32 {
        self.animate
            .map_or(1.0, |s| swing(s.elapsed().as_secs_f64()) as f32)
    }

    /// The shown test's frames, when it has some.
    fn test_frames(&self) -> Option<Arc<Vec<Frame>>> {
        if self.tab != Tab::Tests || self.bench.running() {
            return None;
        }
        let o = self.bench.outcome()?;
        let v = o.view.as_ref()?;
        (!v.frames.is_empty()).then(|| v.frames.clone())
    }

    /// Moves the playback on, and starts it once for each new result.
    pub(crate) fn step_player(&mut self, ctx: &egui::Context, dt: f32) {
        if let Some(frames) = self.test_frames() {
            let sp = span(&frames);
            if self.player_for != self.bench.number {
                self.player_for = self.bench.number;
                self.player.t = sp.0;
                self.player.playing = true;
                self.animate = None;
                // Something should be seen moving: a load ramp needs its bending on.
                if self.options.bend <= 0.0 {
                    self.options.bend = 0.08;
                }
            }
            if self.player.playing {
                self.player.step(dt.min(0.1) as f64, sp);
                ctx.request_repaint();
            }
        }
        if self.animate.is_some() {
            ctx.request_repaint();
        }
    }

    /// Model tab: the view, the still-result bar and the optimization graphs.
    pub(crate) fn results_center(&mut self, ui: &mut Ui) {
        let Some(r) = &self.run else {
            self.viewport(ui);
            return;
        };
        let has = r.handle.latest().is_some();
        let curves = if !r.analyze && !self.graphs_hidden {
            crate::live::optimizer_curves(&r.handle.history())
        } else {
            vec![]
        };
        let bar = if has { Bar::Still } else { Bar::None };
        let running = self.busy();
        self.center(ui, bar, &curves, None, running);
    }

    /// The view, a bar under it, then graphs.
    pub(crate) fn center(
        &mut self,
        ui: &mut Ui,
        bar: Bar,
        curves: &[topo_tests::Curve],
        cursor: Option<f64>,
        live: bool,
    ) {
        let full = ui.available_size();
        let plots = if curves.is_empty() {
            0.0
        } else {
            (full.y * 0.34).clamp(170f32.min(full.y * 0.45), 320.0)
        };
        // A narrow view puts the bar's tools on a second row.
        let narrow = full.x < 820.0;
        let rows = match bar {
            Bar::None => 0.0,
            Bar::Player(_) if narrow => 2.0,
            Bar::Still if narrow && self.animate.is_some() => 2.0,
            _ => 1.0,
        };
        let bar_h = rows * BAR;
        let view_h = (full.y - plots - bar_h).max(60.0);
        ui.allocate_ui(Vec2::new(full.x, view_h), |ui| self.viewport(ui));
        if bar != Bar::None {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(full.x, bar_h), egui::Sense::hover());
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect.shrink2(Vec2::new(6.0, 0.0)))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.spacing_mut().item_spacing.y = 0.0;
            match bar {
                Bar::Player(timeline) => self.player_bar(&mut child, timeline, narrow),
                Bar::Still => self.still_bar(&mut child, narrow),
                Bar::None => {}
            }
        }
        if plots > 0.0 {
            let n = curves.len() as f32;
            let gap = 8.0;
            let w = (full.x - gap * (n - 1.0)) / n;
            let units = self.doc.design.units;
            let theme = self.theme().clone();
            let h = plots - 8.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for c in curves {
                    plot_at(ui, c, units, &theme, Vec2::new(w, h), cursor);
                }
            });
            if live {
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
    }

    /// One row of a bar under the view.
    fn bar_row(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
        let w = ui.available_width();
        ui.allocate_ui_with_layout(
            Vec2::new(w, BAR),
            egui::Layout::left_to_right(egui::Align::Center),
            add,
        );
    }

    fn scale_menu(&mut self, ui: &mut Ui, moving: bool) {
        let auto = if moving {
            "Auto (true size)"
        } else {
            "Auto (exaggerated)"
        };
        let text = match self.deform {
            Deform::Auto => "Auto",
            Deform::True => "1x",
            Deform::Custom(_) => "Custom",
        };
        ui.label("Scale")
            .on_hover_text("How much the deformation is enlarged to be seen");
        let before = self.deform;
        egui::ComboBox::from_id_salt("deformation scale")
            .selected_text(text)
            .width(74.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.deform, Deform::Auto, auto);
                ui.selectable_value(&mut self.deform, Deform::True, "1x (true size)");
                let custom = match self.deform {
                    Deform::Custom(k) => k,
                    _ => 10.0,
                };
                ui.selectable_value(&mut self.deform, Deform::Custom(custom), "Custom");
            });
        if let Deform::Custom(mut k) = self.deform {
            let speed = (k * 0.02).max(0.01);
            let r = ui.add(
                egui::DragValue::new(&mut k)
                    .range(0.01..=10000.0)
                    .speed(speed)
                    .prefix("x"),
            );
            if r.changed() {
                self.deform = Deform::Custom(k);
            }
        }
        if self.deform != before && self.deform != Deform::Auto && self.options.bend <= 0.0 {
            self.options.bend = 0.08;
        }
    }

    /// Animate and the deformation scale, for a result that does not move by itself.
    fn still_bar(&mut self, ui: &mut Ui, narrow: bool) {
        let on = self.animate.is_some();
        let note = "Load ramp 0 -> full -> 0: not a time history";
        Self::bar_row(ui, |ui| {
            let r = ui
                .selectable_label(on, "Animate")
                .on_hover_text("Grow the deformation from nothing to full and back, over and over");
            if r.clicked() {
                self.animate = if on { None } else { Some(Instant::now()) };
                if !on && self.options.bend <= 0.0 {
                    self.options.bend = 0.08;
                }
            }
            ui.separator();
            self.scale_menu(ui, false);
            if let Some(r) = &self.run {
                if !r.analyze && self.tab == Tab::Model {
                    ui.separator();
                    let mut shown = !self.graphs_hidden;
                    if ui
                        .toggle_value(&mut shown, "Graphs")
                        .on_hover_text("Objective and material share per step, under the view")
                        .changed()
                    {
                        self.graphs_hidden = !shown;
                    }
                }
            }
            if on && !narrow {
                ui.separator();
                self.dim_text(ui, note);
            }
        });
        if on && narrow {
            Self::bar_row(ui, |ui| self.dim_text(ui, note));
        }
    }

    /// Play, scrub, speed, loop and the moment shown.
    fn player_bar(&mut self, ui: &mut Ui, timeline: Timeline, narrow: bool) {
        let Some(frames) = self.test_frames() else {
            return;
        };
        let sp = span(&frames);
        let units = self.doc.design.units;
        let label = label(timeline, self.player.t, units);
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let label_w = ui
            .painter()
            .layout_no_wrap(label.clone(), font, color(&self.theme().text))
            .size()
            .x
            + 12.0;
        // Speed, loop and scale take about this much when they share the row.
        let tools_w = if narrow { 0.0 } else { 330.0 };
        let theme = self.theme().clone();
        Self::bar_row(ui, |ui| {
            let playing = self.player.playing;
            let r = play_button(ui, playing, &theme).on_hover_text(if playing {
                "Pause"
            } else {
                "Play"
            });
            if r.clicked() {
                if playing {
                    self.player.playing = false;
                } else {
                    self.player.play(sp);
                }
            }
            let scrub_w = (ui.available_width() - label_w - tools_w - 16.0).max(60.0);
            ui.spacing_mut().slider_width = scrub_w;
            let mut t = self.player.t;
            let r = ui
                .add(egui::Slider::new(&mut t, sp.0..=sp.1).show_value(false))
                .on_hover_text("Drag to any moment");
            if r.changed() {
                self.player.t = t;
                self.player.playing = false;
            }
            ui.label(egui::RichText::new(label).monospace())
                .on_hover_text(match timeline {
                Timeline::Ramp => {
                    "A still answer shown growing with the load: a load ramp, not a history in time"
                }
                Timeline::Share => "The share of the pull done, not seconds",
                Timeline::Time => "Time since the start of the run",
            });
            if !narrow {
                self.player_tools(ui, timeline);
            }
        });
        if narrow {
            Self::bar_row(ui, |ui| self.player_tools(ui, timeline));
        }
    }

    fn player_tools(&mut self, ui: &mut Ui, timeline: Timeline) {
        let speed = self.player.speed;
        egui::ComboBox::from_id_salt("play speed")
            .selected_text(format!("{speed}x"))
            .width(56.0)
            .show_ui(ui, |ui| {
                for s in SPEEDS {
                    ui.selectable_value(&mut self.player.speed, s, format!("{s}x"));
                }
            })
            .response
            .on_hover_text("Playback speed");
        ui.toggle_value(&mut self.player.looping, "Loop")
            .on_hover_text("Play over and over");
        ui.separator();
        self.scale_menu(ui, timeline != Timeline::Ramp);
    }

    /// The value under the pointer on the plotted part.
    pub(crate) fn probe(&mut self, ui: &Ui, resp: &egui::Response, rect: Rect) {
        let Some(at) = self.probe_pin.or_else(|| resp.hover_pos()) else {
            return;
        };
        let sc = self.scene.clone();
        if resp.dragged()
            || !sc.legend.present
            || sc.raw.is_empty()
            || !sc.segments.is_empty()
            || self.animate.is_some()
            || (self.player.playing && self.tab == Tab::Tests)
            || !rect.contains(at)
        {
            return;
        }
        let deform = self.deform_shown();
        let key = (sc.version, deform.to_bits());
        let tris = match &self.probe_tris {
            Some((k, t)) if *k == key => t.clone(),
            _ => {
                let place = |i: u32| -> [f64; 3] {
                    let v = &sc.vertices[i as usize];
                    std::array::from_fn(|a| (v[a] + v[7 + a] * deform) as f64)
                };
                let t: Arc<Vec<topo_core::mesh::Tri>> = Arc::new(
                    sc.indices[..sc.part]
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|c| [place(c[0]), place(c[1]), place(c[2])])
                        .collect(),
                );
                self.probe_tris = Some((key, t.clone()));
                t
            }
        };
        let (origin, dir) = crate::pick::ray(&self.camera, sc.size, rect, at);
        let section = self.section_on.then_some(self.section);
        let Some((hit, _, i)) = crate::pick::hit_tri(&tris, origin, dir) else {
            return;
        };
        if let Some((axis, s)) = section {
            if hit[axis] as f32 > s * sc.size[axis] {
                return;
            }
        }
        // The nearest corner of the triangle met carries the value.
        let corners = &sc.indices[3 * i..3 * i + 3];
        let near = (0..3)
            .min_by(|&a, &b| {
                let d = |k: usize| {
                    let p = tris[i][k];
                    (0..3).map(|j| (p[j] - hit[j]).powi(2)).sum::<f64>()
                };
                d(a).total_cmp(&d(b))
            })
            .unwrap_or(0);
        let Some(value) = sc.raw.get(corners[near] as usize).copied() else {
            return;
        };
        if !value.is_finite() {
            return;
        }
        let t = self.theme();
        let text = format!(
            "{}\n{}",
            self.legend_name(),
            self.legend_value(value as f64)
        );
        let font = FontId::proportional(t.text_size * 0.95);
        let p = ui.painter_at(rect);
        let g = p.layout_no_wrap(text, font, color(&t.text));
        let mut card =
            Rect::from_min_size(at + Vec2::new(16.0, 12.0), g.size() + Vec2::new(14.0, 10.0));
        if card.right() > rect.right() - 4.0 {
            card = card.translate(Vec2::new(-card.width() - 32.0, 0.0));
        }
        if card.bottom() > rect.bottom() - 4.0 {
            card = card.translate(Vec2::new(0.0, -card.height() - 24.0));
        }
        let mark = crate::pick::project(&self.camera, sc.size, rect, hit).unwrap_or(at);
        p.circle_filled(mark, 4.0, color(&t.text));
        p.circle_stroke(mark, 4.0, egui::Stroke::new(1.5, color(&t.background)));
        let back = color(&t.card[1]).to_opaque();
        p.rect_filled(card, CornerRadius::same(t.radius), back);
        p.rect_stroke(
            card,
            CornerRadius::same(t.radius),
            egui::Stroke::new(1.0, color(&t.card_edge)),
            egui::StrokeKind::Inside,
        );
        p.galley(card.min + Vec2::new(7.0, 5.0), g, color(&t.text));
    }
}

/// A round button with a play triangle or two pause bars, drawn rather than typed so it
/// looks the same in every font.
fn play_button(ui: &mut Ui, playing: bool, t: &Theme) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(BAR - 8.0), egui::Sense::click());
    let p = ui.painter_at(rect);
    let fill = color(&t.accent);
    let fill = if r.hovered() {
        fill
    } else {
        fill.gamma_multiply(0.85)
    };
    p.circle_filled(rect.center(), rect.width() / 2.0, fill);
    let ink = color(&t.background);
    let c = rect.center();
    let s = rect.width() * 0.2;
    if playing {
        for dx in [-0.55, 0.55] {
            let bar =
                Rect::from_center_size(c + Vec2::new(dx * s, 0.0), Vec2::new(s * 0.6, s * 2.0));
            p.rect_filled(bar, 1.0, ink);
        }
    } else {
        p.add(egui::Shape::convex_polygon(
            vec![
                c + Vec2::new(-0.7 * s, -s),
                c + Vec2::new(1.1 * s, 0.0),
                c + Vec2::new(-0.7 * s, s),
            ],
            ink,
            egui::Stroke::NONE,
        ));
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use topo_tests::REST;

    fn frame(t: f64, d: f64, pose: [f64; 12]) -> Frame {
        Frame {
            t,
            displacement: vec![d; 3],
            values: Some(vec![10.0 * d]),
            alive: None,
            poses: vec![pose],
        }
    }

    fn turned_z(angle: f64, shift: f64) -> [f64; 12] {
        let (s, c) = angle.sin_cos();
        [c, -s, 0.0, s, c, 0.0, 0.0, 0.0, 1.0, shift, 0.0, 0.0]
    }

    #[test]
    fn player_interpolates_between_frames() {
        let frames = vec![
            frame(0.0, 0.0, REST),
            frame(1.0, 2.0, turned_z(0.0, 0.0)),
            frame(3.0, 4.0, turned_z(std::f64::consts::FRAC_PI_2, 2.0)),
        ];
        let (i, j, f) = locate(&frames, 0.5);
        assert_eq!((i, j), (0, 1));
        assert!((f - 0.5).abs() < 1e-12);
        let (i, j, f) = locate(&frames, 2.5);
        assert_eq!((i, j), (1, 2));
        assert!((f - 0.75).abs() < 1e-12);
        // Outside the run: the end frames themselves.
        assert_eq!(locate(&frames, -1.0), (0, 0, 0.0));
        assert_eq!(locate(&frames, 9.0), (2, 2, 0.0));
        let d = lerp(&frames[1].displacement, &frames[2].displacement, 0.25);
        assert_eq!(d, vec![2.5; 3]);
        // Half way through a quarter turn about z is an eighth turn, and still a rotation.
        let p = lerp_pose(&frames[1].poses[0], &frames[2].poses[0], 0.5);
        let a = std::f64::consts::FRAC_PI_4;
        let want = turned_z(a, 1.0);
        for k in 0..12 {
            assert!(
                (p[k] - want[k]).abs() < 1e-9,
                "{k}: {} vs {}",
                p[k],
                want[k]
            );
        }
        assert_eq!(lerp_pose(&REST, &REST, 0.3), REST);
    }

    #[test]
    fn player_loops_and_clamps() {
        let span = (0.0, 2.0);
        let mut p = Player {
            playing: true,
            ..Default::default()
        };
        // A whole run takes PLAY_SECONDS at 1x.
        p.step(PLAY_SECONDS / 4.0, span);
        assert!((p.t - 0.5).abs() < 1e-9);
        p.speed = 2.0;
        p.step(PLAY_SECONDS / 4.0, span);
        assert!((p.t - 1.5).abs() < 1e-9);
        // Without loop it stops at the end.
        p.step(PLAY_SECONDS, span);
        assert_eq!(p.t, 2.0);
        assert!(!p.playing);
        // Play at the end starts again from the beginning.
        p.play(span);
        assert!(p.playing && p.t == 0.0);
        // With loop it wraps round.
        p.looping = true;
        p.speed = 1.0;
        p.step(PLAY_SECONDS * 1.25, span);
        assert!(p.playing);
        assert!((p.t - 0.5).abs() < 1e-9, "{}", p.t);
        // Paused, nothing moves; a time outside the run is pulled back in.
        p.playing = false;
        p.t = 7.0;
        p.step(1.0, span);
        assert_eq!(p.t, 2.0);
        assert!((swing(0.0)).abs() < 1e-12);
        assert!((swing(SWING_SECONDS / 2.0) - 1.0).abs() < 1e-12);
        assert!((swing(SWING_SECONDS)).abs() < 1e-12);
    }

    #[test]
    fn labels_never_call_a_ramp_or_a_pull_seconds() {
        let u = topo_core::Units::SiMm;
        assert_eq!(label(Timeline::Share, 0.45, u), "Pull: 45 %");
        let r = label(Timeline::Ramp, 0.5, u);
        assert!(r.starts_with("Load ramp: 50 %"), "{r}");
        assert!(!r.contains(" s"));
        assert!(label(Timeline::Time, 0.002, u).contains("ms"));
    }
}
