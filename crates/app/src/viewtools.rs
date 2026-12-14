//! Around the 3D view: the view toolbar, the view cube, the axis triad and the results legend.
use crate::actions::Action;
use crate::icons::Icon;
use crate::scene::Mode;
use crate::shell::icon_button;
use crate::theme::{color, ramp_at};
use crate::view::{Camera, Style};
use crate::{App, Tab};
use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Ui, Vec2};
use topo_core::Quantity;

/// Colour slices in the legend's bar: whole slices per band when banded, so the band edges
/// fall on the seven ticks (every second band of twelve).
pub fn legend_slices(bands: u32, signed: bool) -> u32 {
    if bands > 0 && !signed {
        bands * 4
    } else {
        64
    }
}

/// The isometric view: yaw and pitch.
pub const ISO: (f32, f32) = (std::f32::consts::FRAC_PI_4, 0.615_479_7);

/// Standard views: name, yaw, pitch.
pub const VIEWS: [(&str, f32, f32); 7] = [
    ("Front", 0.0, 0.0),
    ("Back", std::f32::consts::PI, 0.0),
    ("Top", 0.0, 1.5),
    ("Bottom", 0.0, -1.5),
    ("Left", -std::f32::consts::FRAC_PI_2, 0.0),
    ("Right", std::f32::consts::FRAC_PI_2, 0.0),
    ("Isometric", ISO.0, ISO.1),
];

/// The action of a standard view, for its shortcut.
pub fn view_action(name: &str) -> Option<Action> {
    match name {
        "Front" => Some(Action::ViewFront),
        "Top" => Some(Action::ViewTop),
        "Right" => Some(Action::ViewSide),
        "Isometric" => Some(Action::ViewIso),
        _ => None,
    }
}

/// The camera angles that look along `-d`, from the side `d` points to.
pub fn look_from(d: [f32; 3]) -> (f32, f32) {
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-9);
    let d = d.map(|v| v / len);
    let pitch = d[1].clamp(-1.0, 1.0).asin().clamp(-1.5, 1.5);
    let yaw = if d[0].abs() < 1e-6 && d[2].abs() < 1e-6 {
        0.0
    } else {
        d[0].atan2(d[2])
    };
    (yaw, pitch)
}

/// Cube faces: outward normal, the two directions across it, label.
/// Normal, across, up, name.
type Face = ([f32; 3], [f32; 3], [f32; 3], &'static str);

const FACES: [Face; 6] = [
    ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], "Front"),
    ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], "Back"),
    ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0], "Right"),
    ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], "Left"),
    ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], "Top"),
    ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], "Bottom"),
];

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The direction picked on a face of the cube: the face itself in the middle third, an edge
/// or a corner in the outer thirds. `u` and `v` run from -1 to 1 across the face.
pub fn cube_pick(face: usize, u: f32, v: f32) -> [f32; 3] {
    let (n, a, b, _) = FACES[face];
    let third = |x: f32| {
        if x > 1.0 / 3.0 {
            1.0
        } else if x < -1.0 / 3.0 {
            -1.0
        } else {
            0.0
        }
    };
    let (su, sv) = (third(u), third(v));
    std::array::from_fn(|i| n[i] + su * a[i] + sv * b[i])
}

impl App {
    /// Everything drawn over the 3D view.
    pub(crate) fn view_chrome(&mut self, ui: &mut Ui, rect: Rect) {
        self.view_toolbar(ui, rect);
        self.view_cube(ui, rect);
        self.triad(ui, rect);
    }

    fn pill(&self, ui: &Ui, r: Rect) {
        let t = self.theme();
        let fill = color(&t.card[1]).to_opaque().gamma_multiply(0.96);
        let rad = CornerRadius::same(t.radius.saturating_add(2));
        ui.painter().rect_filled(r, rad, fill);
        ui.painter().rect_stroke(
            r,
            rad,
            egui::Stroke::new(1.0, color(&t.card_edge)),
            egui::StrokeKind::Inside,
        );
    }

    /// The row of view buttons across the top of the view.
    fn view_toolbar(&mut self, ui: &mut Ui, rect: Rect) {
        let ink = self.ink();
        let has = self
            .run
            .as_ref()
            .is_some_and(|r| r.handle.latest().is_some());
        let test_layers: Vec<String> = match self.bench.outcome() {
            Some(o) if self.tab == Tab::Tests => o
                .view
                .as_ref()
                .map(|v| v.layers.iter().map(|l| l.name.clone()).collect())
                .unwrap_or_default(),
            _ => vec![],
        };
        let plot = if !test_layers.is_empty() {
            test_layers
                .get(self.bench.layer)
                .cloned()
                .unwrap_or_default()
        } else {
            self.options.mode.label().to_owned()
        };
        let font = FontId::proportional(ink.small + 1.0);
        let plot_w = ui
            .painter()
            .layout_no_wrap(format!("{plot}  v"), font.clone(), ink.text)
            .size()
            .x
            + 20.0;
        // From the left edge, stopping short of the view cube.
        let icons_w = 7.0 * 32.0 + 14.0 + 10.0;
        // A narrow view has the cube under the toolbar instead of beside it.
        let beside = if rect.width() < 560.0 { 10.0 } else { 120.0 };
        let room = (rect.width() - 10.0 - beside - icons_w).max(60.0);
        let plot_w = plot_w.min(room);
        let at = Rect::from_min_size(
            Pos2::new(rect.left() + 10.0, rect.top() + 8.0),
            Vec2::new(icons_w + plot_w, 36.0),
        );
        self.pill(ui, at);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(at.shrink2(Vec2::new(5.0, 2.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let ui = &mut child;
        ui.spacing_mut().item_spacing.x = 2.0;
        let size = Vec2::splat(30.0);
        if icon_button(ui, ink, Icon::Fit, None, "Zoom to fit", size, false, true)
            .on_hover_text("Zoom to fit: the whole part in view")
            .clicked()
        {
            let c = Camera::default();
            self.camera.distance = c.distance;
            self.camera.pan = c.pan;
        }
        let r = icon_button(
            ui,
            ink,
            Icon::Views,
            None,
            "Standard views",
            size,
            false,
            true,
        )
        .on_hover_text("Standard views");
        egui::Popup::menu(&r).show(|ui| self.views_menu(ui));
        let r = icon_button(
            ui,
            ink,
            Icon::Display,
            None,
            "Display style",
            size,
            false,
            true,
        )
        .on_hover_text(format!("Display style: {}", self.style.label()));
        egui::Popup::menu(&r).show(|ui| self.style_menu(ui));
        for (icon, a) in [
            (Icon::Section, Action::Section),
            (Icon::Deformed, Action::Bend),
            (Icon::Marks, Action::Grid),
        ] {
            let i = crate::actions::get(a);
            let tip = format!("{}: {}", i.label, i.hint);
            if icon_button(
                ui,
                ink,
                icon,
                None,
                i.label,
                size,
                self.is_on(a),
                self.enabled(a),
            )
            .on_hover_text(&tip)
            .on_disabled_hover_text(&tip)
            .clicked()
            {
                self.queue.push(a);
            }
        }
        let shows = self.options.mode != Mode::Solid || !test_layers.is_empty();
        // A test's part is always shown with its results; its layers are in the plot menu.
        let can = has && test_layers.is_empty();
        let why = if test_layers.is_empty() {
            "Results: analyze or optimize first"
        } else {
            "A test's results are always shown; pick what they show in the plot menu"
        };
        let r = icon_button(
            ui,
            ink,
            Icon::Results,
            None,
            "Results",
            size,
            shows && can,
            can,
        )
        .on_hover_text("Results on or off")
        .on_disabled_hover_text(why);
        if r.clicked() {
            if self.options.mode == Mode::Solid {
                self.options.mode = self.plot_before;
            } else {
                self.plot_before = self.options.mode;
                self.options.mode = Mode::Solid;
            }
        }
        ui.add_space(4.0);
        let (pr, resp) = ui.allocate_exact_size(Vec2::new(plot_w, 28.0), Sense::click());
        let resp = resp.on_hover_text("Which result the colours show");
        if resp.hovered() {
            ui.painter()
                .rect_filled(pr, CornerRadius::same(ink.radius), ink.hover);
        }
        let mut job = egui::text::LayoutJob::simple_singleline(plot.clone(), font, ink.text);
        job.wrap.max_width = (pr.width() - 26.0).max(10.0);
        job.wrap.max_rows = 1;
        let g = ui.painter().layout_job(job);
        ui.painter().galley(
            pr.left_center() + Vec2::new(8.0, -g.size().y / 2.0),
            g,
            ink.text,
        );
        let c = pr.right_center() - Vec2::new(10.0, 0.0);
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                c + Vec2::new(-4.0, -2.0),
                c + Vec2::new(4.0, -2.0),
                c + Vec2::new(0.0, 3.0),
            ],
            ink.dim,
            egui::Stroke::NONE,
        ));
        egui::Popup::menu(&resp).show(|ui| {
            if !test_layers.is_empty() {
                for (i, l) in test_layers.iter().enumerate() {
                    if ui.selectable_label(self.bench.layer == i, l).clicked() {
                        self.bench.layer = i;
                    }
                }
                return;
            }
            let safe = self.doc.design.material.yield_strength.is_some();
            let on_final = self.show_final && self.verified().is_some();
            for m in Mode::ALL {
                let shown = !(on_final && matches!(m, Mode::Density | Mode::Strain));
                let ok = (has || !m.needs_result()) && (m != Mode::Safety || safe) && shown;
                let r = ui.add_enabled(
                    ok,
                    egui::Button::selectable(self.options.mode == m, m.label()),
                );
                if r.clicked() {
                    self.options.mode = m;
                }
                if m == Mode::Safety && !safe {
                    r.on_disabled_hover_text("This material has no yield strength.");
                }
            }
            ui.separator();
            self.ramp_menu(ui);
        });
        // A second row for the section and the optimization's threshold, when they apply.
        let optimized = has && !self.run.as_ref().is_some_and(|r| r.analyze);
        if self.section_on || optimized {
            let row = Rect::from_min_size(
                at.left_bottom() + Vec2::new(0.0, 6.0),
                Vec2::new(at.width().max(300.0), 32.0),
            );
            self.pill(ui, row);
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row.shrink2(Vec2::new(10.0, 2.0)))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            let ui = &mut child;
            ui.spacing_mut().slider_width = 90.0;
            if self.section_on {
                ui.label("Section");
                for (a, name) in ["x", "y", "z"].into_iter().enumerate() {
                    ui.selectable_value(&mut self.section.0, a, name);
                }
                ui.add(egui::Slider::new(&mut self.section.1, 0.0..=1.0).show_value(false));
            }
            if optimized {
                ui.label("Show above");
                ui.add_space(4.0);
                ui.add(egui::Slider::new(&mut self.options.threshold, 0.1..=0.9).fixed_decimals(2))
                    .on_hover_text("Cells fuller than this are drawn");
            }
        }
    }

    pub(crate) fn views_menu(&mut self, ui: &mut Ui) {
        for (name, yaw, pitch) in VIEWS {
            let mut b = egui::Button::new(name);
            if let Some(a) = view_action(name) {
                let s = crate::actions::get(a).shortcut;
                b = b.shortcut_text(ui.ctx().format_shortcut(&s));
            }
            if ui.add(b).clicked() {
                if name == "Isometric" {
                    self.queue.push(Action::ViewIso);
                } else {
                    self.camera.look(yaw, pitch);
                }
                if self.tab == Tab::Sketch {
                    self.tab = Tab::Model;
                }
                ui.close();
            }
        }
    }

    pub(crate) fn style_menu(&mut self, ui: &mut Ui) {
        for s in Style::ALL {
            let mut b = egui::Button::selectable(self.style == s, s.label());
            if s == Style::Wireframe {
                let k = crate::actions::get(Action::XRay).shortcut;
                b = b.shortcut_text(ui.ctx().format_shortcut(&k));
            }
            if ui.add(b).clicked() {
                self.style = s;
                ui.close();
            }
        }
    }

    /// The cube in the top right corner: click a face, edge or corner to look from there.
    fn view_cube(&mut self, ui: &mut Ui, rect: Rect) {
        let size = 92.0;
        if rect.width() < 300.0 || rect.height() < 220.0 {
            return;
        }
        let optimized = self
            .run
            .as_ref()
            .is_some_and(|r| !r.analyze && r.handle.latest().is_some());
        let below = if self.section_on || optimized {
            90.0
        } else {
            52.0
        };
        let top = if rect.width() < 560.0 { below } else { 8.0 };
        let area = Rect::from_min_size(
            Pos2::new(rect.right() - size - 12.0, rect.top() + top),
            Vec2::splat(size),
        );
        let id = ui.scope_id().with("view cube");
        let resp = ui.interact(area, id, Sense::click());
        let [right, up, forward] = self.camera.axes();
        let eye = forward.map(|v| -v);
        let half = size * 0.27;
        let project =
            |p: [f32; 3]| -> Pos2 { area.center() + Vec2::new(dot(p, right), -dot(p, up)) * half };
        let t = self.theme();
        let ink = self.ink();
        let face_fill = color(&t.card[1]).to_opaque();
        let p = ui.painter_at(area.expand(2.0));
        // Faces facing the camera, nearest last.
        let mut shown: Vec<(usize, f32)> = (0..6)
            .map(|i| (i, dot(FACES[i].0, eye)))
            .filter(|(_, d)| *d > 0.02)
            .collect();
        shown.sort_by(|a, b| a.1.total_cmp(&b.1));
        let hover = resp.hover_pos();
        let mut picked: Option<[f32; 3]> = None;
        let mut hover_dir: Option<[f32; 3]> = None;
        for &(i, facing) in &shown {
            let (n, a, b, label) = FACES[i];
            let corner = |su: f32, sv: f32| -> [f32; 3] {
                std::array::from_fn(|k| n[k] + su * a[k] + sv * b[k])
            };
            let quad: Vec<Pos2> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                .iter()
                .map(|&(u, v)| project(corner(u, v)))
                .collect();
            let shade = 0.80 + 0.20 * facing;
            let fill = Color32::from_rgb(
                (face_fill.r() as f32 * shade) as u8,
                (face_fill.g() as f32 * shade) as u8,
                (face_fill.b() as f32 * shade) as u8,
            );
            p.add(egui::Shape::convex_polygon(
                quad.clone(),
                fill,
                egui::Stroke::new(1.0, ink.dim.gamma_multiply(0.7)),
            ));
            // Where on this face the pointer is: solve centre + u a' + v b' = pointer.
            let c = project(n);
            let au = project(corner(1.0, 0.0)) - c;
            let bv = project(corner(0.0, 1.0)) - c;
            let det = au.x * bv.y - au.y * bv.x;
            if let Some(h) = hover.filter(|_| det.abs() > 1e-3) {
                let q = h - c;
                let u = (q.x * bv.y - q.y * bv.x) / det;
                let v = (au.x * q.y - au.y * q.x) / det;
                if u.abs() <= 1.0 && v.abs() <= 1.0 {
                    let d = cube_pick(i, u, v);
                    hover_dir = Some(d);
                    // Light the picked third.
                    let third = |x: f32| (x * 1.5).round().clamp(-1.0, 1.0);
                    let (cu, cv) = (third(u), third(v));
                    let cell: Vec<Pos2> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                        .iter()
                        .map(|&(du, dv)| {
                            let uu = cu * 2.0 / 3.0 + du / 3.0;
                            let vv = cv * 2.0 / 3.0 + dv / 3.0;
                            project(corner(uu, vv))
                        })
                        .collect();
                    p.add(egui::Shape::convex_polygon(
                        cell,
                        ink.accent.gamma_multiply(0.45),
                        egui::Stroke::NONE,
                    ));
                    if resp.clicked() {
                        picked = Some(d);
                    }
                }
            }
            if facing > 0.35 {
                // Smaller on a face seen at a slant, so the name stays inside its face.
                let room = 2.0 * au.length() * 0.74;
                let mut size = (9.0 + 3.0 * facing).min(12.0);
                let wide = |z: f32| {
                    ui.painter()
                        .layout_no_wrap(label.into(), FontId::proportional(z), ink.text)
                        .size()
                        .x
                };
                let w = wide(size);
                if w > room {
                    size *= room / w;
                }
                if size >= 7.5 {
                    p.text(
                        c,
                        Align2::CENTER_CENTER,
                        label,
                        FontId::proportional(size),
                        ink.text,
                    );
                }
            }
        }
        resp.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                true,
                "View cube: look from a face, edge or corner (keys 1 to 4: standard views)",
            )
        });
        let resp = resp.on_hover_text("Click a face, edge or corner to look from there");
        if hover_dir.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let _ = resp;
        if let Some(d) = picked {
            let (yaw, pitch) = look_from(d);
            self.camera.look(yaw, pitch);
        }
    }

    /// The axis triad in the bottom left corner.
    fn triad(&self, ui: &Ui, rect: Rect) {
        if rect.height() < 160.0 {
            return;
        }
        let [right, up, _] = self.camera.axes();
        let o = rect.left_bottom() + Vec2::new(46.0, -46.0);
        let p = ui.painter_at(rect);
        let len = 30.0;
        let axes = [
            ([1.0, 0.0, 0.0], "X", Color32::from_rgb(214, 48, 49)),
            ([0.0, 1.0, 0.0], "Y", Color32::from_rgb(32, 150, 60)),
            ([0.0, 0.0, 1.0], "Z", Color32::from_rgb(31, 111, 235)),
        ];
        for (a, name, c) in axes {
            let tip = o + Vec2::new(dot(a, right), -dot(a, up)) * len;
            p.line_segment([o, tip], egui::Stroke::new(2.2, c));
            p.text(
                tip + (tip - o).normalized() * 9.0,
                Align2::CENTER_CENTER,
                name,
                FontId::proportional(12.0),
                c,
            );
        }
        p.circle_filled(o, 2.5, color(&self.theme().text_dim));
    }

    /// The results legend on the right: title, highest value, colour bar with seven labelled
    /// ticks, lowest value, and the yield strength when stress is shown.
    /// A plotted value with its unit, as the legend writes it.
    pub(crate) fn legend_value(&self, v: f64) -> String {
        let u = self.doc.design.units;
        match (self.legend_quantity(), self.scene.mode) {
            (Some(q), _) => u.text(q, v),
            (None, Mode::Strain) => format!("{:.4} %", v * 100.0),
            _ => format!("{v:.2}"),
        }
    }

    fn legend_quantity(&self) -> Option<Quantity> {
        match (&self.scene.legend.title, self.scene.mode) {
            (Some((_, q)), _) => Some(*q),
            (None, Mode::VonMises | Mode::Principal | Mode::LoadPaths) => Some(Quantity::Stress),
            (None, Mode::Displacement) => Some(Quantity::Length),
            _ => None,
        }
    }

    /// What the plot shows.
    pub(crate) fn legend_name(&self) -> String {
        match &self.scene.legend.title {
            Some((n, _)) => n.clone(),
            None => self.scene.mode.label().to_owned(),
        }
    }

    pub(crate) fn legend(&self, ui: &Ui, rect: Rect) {
        let l = &self.scene.legend;
        let t = self.theme();
        let p = ui.painter_at(rect);
        let font = FontId::proportional(t.text_size * 0.9);
        let (text, dim) = (color(&t.text), color(&t.text_dim));
        if self.scene.bend_factor > 0.0 {
            let k = self.scene.bend_factor;
            let m = if (k - 1.0).abs() < 1e-6 {
                "Deformation shown at true size (x1)".to_owned()
            } else if k < 10.0 {
                format!("Deformation shown x{k:.1}")
            } else {
                format!("Deformation shown x{k:.0}")
            };
            p.text(
                rect.right_bottom() - Vec2::new(16.0, 12.0),
                Align2::RIGHT_BOTTOM,
                m,
                font.clone(),
                text,
            );
        }
        if !l.present || rect.height() < 240.0 {
            return;
        }
        let show = |v: f64| self.legend_value(v);
        let quantity = self.legend_quantity();
        let name = self.legend_name();
        let stops = t.result_stops();
        let bands = t.bands();
        let small = FontId::proportional(t.text_size * 0.8);
        // A scale that stops below the peak on purpose (a hot spot would wash out the rest)
        // says so on its top band, so the top tick never reads as the largest value.
        // Safety factors stop at 5 by design.
        let clipped = !l.signed
            && (l.peak > l.high + 1e-9 * l.high.abs().max(1e-30)
                || (self.scene.mode == Mode::Safety && l.title.is_none()));
        let ticks: Vec<String> = (0..7)
            .map(|i| {
                let v = l.low + (l.high - l.low) * i as f64 / 6.0;
                match (l.signed, i) {
                    (true, 0) => format!("{} compression", show(v)),
                    (true, 6) => format!("{} tension", show(v)),
                    (false, 6) if clipped => format!("\u{2265} {}", show(v)),
                    _ => show(v),
                }
            })
            .collect();
        let peak = match self.scene.mode {
            Mode::Safety if l.title.is_none() => format!("Lowest {}", show(l.peak)),
            Mode::Density if l.title.is_none() => String::new(),
            _ => format!("Max {}", show(l.peak)),
        };
        let low = match self.scene.mode {
            Mode::Density if l.title.is_none() => String::new(),
            _ => format!("Min {}", show(l.low)),
        };
        let wide = |s: &str, f: &FontId| {
            ui.painter()
                .layout_no_wrap(s.to_owned(), f.clone(), text)
                .size()
                .x
        };
        let label_w = ticks.iter().map(|s| wide(s, &small)).fold(0.0, f32::max);
        let width = (18.0 + 10.0 + label_w)
            .max(wide(&peak, &font))
            .max(wide(&low, &font))
            .max(wide(&name, &font))
            .clamp(120.0, 260.0)
            + 20.0;
        // On the left under the view toolbar, above the triad.
        let optimized = self
            .run
            .as_ref()
            .is_some_and(|r| !r.analyze && r.handle.latest().is_some());
        let top = rect.top()
            + if self.section_on || optimized {
                94.0
            } else {
                56.0
            };
        // Without a highest value line the bar moves up under the title.
        let head = if peak.is_empty() { 34.0 } else { 52.0 };
        let foot = if low.is_empty() { 14.0 } else { 30.0 };
        let h = (rect.bottom() - 110.0 - (top + head) - 28.0).clamp(80.0, 280.0);
        let card = Rect::from_min_size(
            Pos2::new(rect.left() + 10.0, top),
            Vec2::new(width, h + head + foot),
        );
        let bar = Rect::from_min_size(card.left_top() + Vec2::new(10.0, head), Vec2::new(18.0, h));
        let back = color(&t.card[1]).to_opaque().gamma_multiply(0.9);
        p.rect_filled(card, CornerRadius::same(t.radius), back);
        p.rect_stroke(
            card,
            CornerRadius::same(t.radius),
            egui::Stroke::new(1.0, color(&t.card_edge)),
            egui::StrokeKind::Inside,
        );
        let mut job = egui::text::LayoutJob::simple_singleline(name, font.clone(), text);
        job.wrap.max_width = card.width() - 16.0;
        job.wrap.max_rows = 1;
        let g = ui.painter().layout_job(job);
        p.galley(card.left_top() + Vec2::new(10.0, 6.0), g, text);
        p.text(
            card.left_top() + Vec2::new(10.0, 26.0),
            Align2::LEFT_TOP,
            peak,
            font.clone(),
            dim,
        );
        // Banded: whole slices per band, so band edges fall on the ticks (every second band).
        let n = legend_slices(bands, l.signed);
        for i in 0..n {
            let k = (i as f32 + 0.5) / n as f32;
            let c = if l.signed {
                t.signed_at(k * 2.0 - 1.0)
            } else {
                ramp_at(&stops, bands, k)
            };
            let c = Color32::from_rgb(
                (c[0] * 255.0) as u8,
                (c[1] * 255.0) as u8,
                (c[2] * 255.0) as u8,
            );
            let y1 = bar.bottom() - bar.height() * i as f32 / n as f32;
            let y0 = bar.bottom() - bar.height() * (i + 1) as f32 / n as f32;
            p.rect_filled(
                Rect::from_x_y_ranges(bar.x_range(), (y0 - 0.5)..=y1),
                0.0,
                c,
            );
        }
        p.rect_stroke(
            bar,
            0.0,
            egui::Stroke::new(1.0, color(&t.card_edge)),
            egui::StrokeKind::Outside,
        );
        for (i, label) in ticks.iter().enumerate() {
            let k = i as f32 / 6.0;
            let y = bar.bottom() - bar.height() * k;
            p.line_segment(
                [Pos2::new(bar.right(), y), Pos2::new(bar.right() + 5.0, y)],
                egui::Stroke::new(1.0, dim),
            );
            p.text(
                Pos2::new(bar.right() + 8.0, y),
                Align2::LEFT_CENTER,
                label,
                small.clone(),
                text,
            );
        }
        p.text(
            Pos2::new(card.left() + 10.0, bar.bottom() + 9.0),
            Align2::LEFT_TOP,
            low,
            font,
            dim,
        );
        // The yield strength on the scale, when stress is shown and it is in range.
        let yield_ = self
            .doc
            .design
            .material
            .yield_strength
            .as_ref()
            .map(|y| y.value);
        if let (Some(y), Some(Quantity::Stress), false) = (yield_, quantity, l.signed) {
            if y > l.low && y < l.high {
                let k = ((y - l.low) / (l.high - l.low)) as f32;
                let yy = bar.bottom() - bar.height() * k;
                let danger = color(&t.danger);
                p.line_segment(
                    [
                        Pos2::new(bar.left() - 4.0, yy),
                        Pos2::new(bar.right() + 4.0, yy),
                    ],
                    egui::Stroke::new(2.0, danger),
                );
                p.text(
                    Pos2::new(card.right() - 6.0, yy - 2.0),
                    Align2::RIGHT_BOTTOM,
                    "yield",
                    small,
                    danger,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn banded_legend_slices_line_up_with_bands_and_ticks() {
        let b = crate::theme::BANDS;
        let n = legend_slices(b, false);
        assert_eq!(n % b, 0, "whole slices per band");
        assert_eq!(b % 6, 0, "seven ticks fall on band edges");
        // Every slice of a band has the band's colour.
        let s = crate::theme::RAINBOW;
        let per = n / b;
        for band in 0..b {
            let first = ramp_at(&s, b, (band * per) as f32 / n as f32 + 0.5 / n as f32);
            let last = ramp_at(&s, b, ((band + 1) * per) as f32 / n as f32 - 0.5 / n as f32);
            assert_eq!(first, last, "band {band}");
        }
    }

    #[test]
    fn cube_faces_edges_and_corners_set_the_camera() {
        let close =
            |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4;
        // Middle of the front face: the front view.
        assert!(close(look_from(cube_pick(0, 0.0, 0.0)), (0.0, 0.0)));
        // Middle of the right face: looking from +x.
        assert!(close(
            look_from(cube_pick(2, 0.1, -0.2)),
            (std::f32::consts::FRAC_PI_2, 0.0)
        ));
        // Top face: from above (pitch kept just short of straight down).
        assert!(close(look_from(cube_pick(4, 0.0, 0.0)), (0.0, 1.5)));
        // Top-right edge of the front face: between front and right, level.
        let (yaw, pitch) = look_from(cube_pick(0, 0.9, 0.0));
        assert!((yaw - std::f32::consts::FRAC_PI_4).abs() < 1e-4 && pitch.abs() < 1e-4);
        // Top-right corner of the front face: an isometric view.
        let (yaw, pitch) = look_from(cube_pick(0, 0.9, 0.9));
        assert!((yaw - std::f32::consts::FRAC_PI_4).abs() < 1e-4);
        assert!((pitch - (1.0f32 / 3.0f32.sqrt()).asin()).abs() < 1e-4);
        // The camera then looks back along that direction.
        let mut c = Camera::default();
        c.look(yaw, pitch);
        let f = c.axes()[2];
        let d = cube_pick(0, 0.9, 0.9);
        let n = (3.0f32).sqrt();
        assert!(f.iter().zip(d).all(|(a, b)| (a + b / n).abs() < 1e-4));
    }
}
