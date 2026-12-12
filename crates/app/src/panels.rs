//! The cards around the drawing: workflow on the left, properties and results on the right.
use crate::actions::{self, Action};
use crate::layout::{Fit, Layout, Pane};
use crate::scene::Mode;
use crate::sketch::{role_color, Pick, Tool};
use crate::theme::color;
use crate::{App, Level, Tab};
use eframe::egui::{self, RichText, Ui};
use topo_core::design::*;
use topo_core::{library, Cell, Design, Quantity, Units};
use topo_solver::optimize::{LimitKind, RunState};

/// A number box in display units for a value stored in SI.
fn number(ui: &mut Ui, u: Units, q: Quantity, v: &mut f64, min: f64) -> egui::Response {
    let (label, k) = u.unit(q);
    let mut shown = *v / k;
    let speed = (shown.abs() * 0.01).max(1e-4);
    let r = ui.add(
        egui::DragValue::new(&mut shown)
            .speed(speed)
            .range(min / k..=f64::MAX)
            .max_decimals(4)
            .suffix(format!(" {label}")),
    );
    if r.changed() && shown.is_finite() {
        *v = shown * k;
    }
    r
}

fn any(ui: &mut Ui, u: Units, q: Quantity, v: &mut f64) {
    number(ui, u, q, v, f64::MIN);
}

/// Two thirds of the yield strength when that is known.
fn default_stress(yield_: Option<f64>) -> StressLimit {
    StressLimit {
        limit: yield_.map_or(10e6, |y| y / 1.5),
        skip: 2.5,
    }
}

impl App {
    pub fn button(&mut self, ui: &mut Ui, a: Action) {
        let i = actions::get(a);
        let on = self.is_on(a);
        let label = match a {
            Action::Pause if self.paused => "Resume",
            _ => i.label,
        };
        let enabled = self.enabled(a);
        let hint = format!("{} ({})", i.hint, ui.ctx().format_shortcut(&i.shortcut));
        let r = ui
            .push_id(i.id, |ui| {
                ui.add_enabled(enabled, egui::Button::selectable(on, label))
            })
            .inner
            .on_hover_text(hint);
        if r.clicked() {
            self.queue.push(a);
        }
    }

    pub fn title_text(&self, ui: &mut Ui, text: &str) {
        self.title(ui, text);
    }

    pub fn dim_text(&self, ui: &mut Ui, text: impl Into<String>) {
        self.dim(ui, text);
    }

    fn title(&self, ui: &mut Ui, text: &str) {
        ui.add_space(4.0);
        let text = if self.theme().uppercase_titles {
            text.to_uppercase()
        } else {
            text.to_owned()
        };
        ui.label(
            RichText::new(text)
                .color(color(&self.theme().heading))
                .heading(),
        );
    }

    fn dim(&self, ui: &mut Ui, text: impl Into<String>) {
        ui.label(
            RichText::new(text.into())
                .color(color(&self.theme().text_dim))
                .small(),
        );
    }

    pub fn left(&mut self, ui: &mut Ui) {
        if self.restore.is_some() && ui.button("Restore last session").clicked() {
            if let Some(d) = self.restore.take() {
                self.load(d);
            }
        }
        if self.tab == Tab::Tests {
            self.tests_left(ui);
            return;
        }
        self.title(ui, "1 Solid");
        let u = self.doc.design.units;
        ui.horizontal_wrapped(|ui| {
            ui.label("Size");
            for v in &mut self.doc.design.size {
                number(ui, u, Quantity::Length, v, 1e-6);
            }
        });
        ui.horizontal_wrapped(|ui| {
            let d = &mut self.doc.design;
            ui.selectable_value(&mut d.two_d, false, "3D solid");
            ui.selectable_value(&mut d.two_d, true, "2D plate");
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Detail");
            let top = if self.doc.design.two_d { 600 } else { 160 };
            ui.add(egui::Slider::new(&mut self.doc.design.cells, 8..=top).suffix(" cells"));
        });
        if let Ok(g) = self.doc.design.grid() {
            let gb = g.elements() as f64 * BYTES_PER_CELL as f64 / 1e9;
            let k = g.elements() as f64 / 1000.0;
            let text = format!(
                "{} x {} x {} = {k:.0}k cells, ~{gb:.2} GB",
                g.nx, g.ny, g.nz
            );
            self.dim(ui, text);
            if let Some(rate) = self.step_rate {
                let step = rate * g.elements() as f64;
                let text = format!(
                    "About {} a step here; an optimization takes 50 to 150 steps",
                    seconds(step)
                );
                self.dim(ui, text);
            }
            if g.elements() as u64 > self.power.max_cells {
                let t = self.theme().warning.clone();
                ui.colored_label(
                    color(&t),
                    format!(
                        "Too fine for this computer (limit {}k cells). Lower Detail.",
                        self.power.max_cells / 1000
                    ),
                );
            }
        }
        if self.tab == Tab::Sketch {
            ui.horizontal_wrapped(|ui| {
                for (tool, name, hint) in Tool::ALL {
                    if ui
                        .selectable_label(self.sketch.tool == tool, name)
                        .on_hover_text(hint)
                        .clicked()
                    {
                        self.sketch.cancel();
                        self.sketch.tool = tool;
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Draws");
                for (role, name) in [
                    (Role::Design, "Solid"),
                    (Role::Keep, "Must stay"),
                    (Role::Hole, "Hole"),
                ] {
                    let c = role_color(self.theme(), role);
                    let on = self.sketch.role == role;
                    let text = if on {
                        RichText::new(name)
                    } else {
                        RichText::new(name).color(c)
                    };
                    if ui.selectable_label(on, text).clicked() {
                        self.sketch.role = role;
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut self.sketch.snap, "Snap");
                if self.sketch.tool == Tool::Brush {
                    ui.label("Width");
                    number(ui, u, Quantity::Length, &mut self.sketch.brush, 1e-5);
                }
            });
        }

        self.title(ui, "2 Material");
        let materials = library();
        let name = self.doc.design.material.name.clone();
        egui::ComboBox::from_id_salt("material")
            .selected_text(name)
            .width(ui.available_width() - 8.0)
            .show_ui(ui, |ui| {
                for m in materials {
                    let on = self.doc.design.material == m;
                    if ui.selectable_label(on, &m.name).clicked() {
                        self.doc.design.material = m;
                    }
                }
            });
        self.material_values(ui);

        self.title(ui, "3 Supports and loads");
        self.items(ui);

        self.title(ui, "4 Solve");
        ui.horizontal_wrapped(|ui| {
            for a in [Action::Analyze, Action::Optimize, Action::Verify] {
                self.button(ui, a);
            }
        });
        ui.horizontal_wrapped(|ui| {
            for a in [Action::Pause, Action::Stop] {
                self.button(ui, a);
            }
        });
        let mat_yield = self
            .doc
            .design
            .material
            .yield_strength
            .as_ref()
            .map(|y| y.value);
        let cell = self.doc.design.grid().map_or(1e-3, |g| g.h);
        let two_d = self.doc.design.two_d;
        let o = &mut self.doc.design.optimize;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut o.goal, Goal::Stiff, "Stiffest")
                .on_hover_text("As stiff as possible with this much material");
            ui.selectable_value(&mut o.goal, Goal::Light, "Lightest")
                .on_hover_text("As light as possible without passing the stress limit");
            if o.goal == Goal::Light && o.stress.is_none() {
                o.stress = Some(default_stress(mat_yield));
            }
        });
        let mut percent = o.volume_fraction * 100.0;
        if o.goal == Goal::Stiff {
            ui.label("Material to keep");
            let s = egui::Slider::new(&mut percent, 5.0..=95.0)
                .suffix(" %")
                .fixed_decimals(0);
            if ui.add(s).changed() {
                o.volume_fraction = percent / 100.0;
            }
        }
        ui.label("Smallest member (cells)");
        ui.add(egui::Slider::new(&mut o.radius, 1.1..=5.0).fixed_decimals(1));
        ui.horizontal_wrapped(|ui| {
            ui.label("Step limit");
            ui.add(egui::DragValue::new(&mut o.max_iterations).range(5..=1000));
            ui.label("Penalty");
            ui.add(
                egui::DragValue::new(&mut o.penalty)
                    .range(1.0..=6.0)
                    .speed(0.05),
            );
        });
        ui.checkbox(&mut o.sharpen, "Sharpen")
            .on_hover_text("Turns half-full cells into solid or empty ones, step by step");
        let mut stress = o.stress.is_some();
        if ui.checkbox(&mut stress, "Stress limit").changed() {
            o.stress = stress.then(|| default_stress(mat_yield));
            if !stress {
                o.goal = Goal::Stiff;
            }
        }
        if let Some(s) = &mut o.stress {
            ui.horizontal_wrapped(|ui| {
                number(ui, u, Quantity::Stress, &mut s.limit, 1.0);
                ui.label("near");
                ui.add(
                    egui::DragValue::new(&mut s.skip)
                        .range(0.0..=10.0)
                        .speed(0.05)
                        .suffix(" cells"),
                )
                .on_hover_text("Cells this close to supports and loads may carry twice the limit");
            });
        }
        let mut bone = o.bone.is_some();
        if ui
            .checkbox(&mut bone, "Bone-like")
            .on_hover_text("Limits the material in every neighbourhood, which makes a porous part")
            .changed()
        {
            o.bone = bone.then_some(Bone {
                fraction: 0.5,
                pore: 12.0 * cell,
            });
            if bone {
                o.radius = o.radius.max(2.5);
            }
        }
        if let Some(b) = &mut o.bone {
            let mut share = b.fraction * 100.0;
            ui.horizontal_wrapped(|ui| {
                ui.label("Fill");
                let s = egui::Slider::new(&mut share, 20.0..=90.0)
                    .suffix(" %")
                    .fixed_decimals(0);
                if ui.add(s).changed() {
                    b.fraction = share / 100.0;
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Pore size");
                number(ui, u, Quantity::Length, &mut b.pore, 2.0 * cell);
            });
            if o.radius < 2.2 {
                let text = "Struts may be under four cells. Raise the smallest member.";
                ui.label(RichText::new(text).small());
            }
        }
        let mut print = o.overhang.is_some();
        if ui
            .checkbox(&mut print, "Prints without supports")
            .on_hover_text("Nothing may hang out by more than 45 degrees")
            .changed()
        {
            o.overhang = print.then_some(BuildDir {
                axis: 1,
                positive: true,
            });
        }
        if let Some(d) = &mut o.overhang {
            if two_d && d.axis == 2 {
                d.axis = 1;
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("Up is");
                for (axis, name) in ["x", "y", "z"].into_iter().enumerate() {
                    if two_d && axis == 2 {
                        continue;
                    }
                    for (positive, sign) in [(true, "+"), (false, "-")] {
                        ui.selectable_value(
                            d,
                            BuildDir { axis, positive },
                            format!("{sign}{name}"),
                        );
                    }
                }
            });
        }

        self.title(ui, "5 Export");
        ui.horizontal_wrapped(|ui| self.button(ui, Action::ExportStl));
        self.dim(
            ui,
            "The shape shown in 3D, in millimetres. The surface is checked first.",
        );
    }

    fn material_values(&mut self, ui: &mut Ui) {
        let u = self.doc.design.units;
        let custom = !library().contains(&self.doc.design.material);
        egui::CollapsingHeader::new("Values and sources")
            .id_salt("material values")
            .show(ui, |ui| {
                let m = &mut self.doc.design.material;
                let before = m.clone();
                ui.horizontal(|ui| {
                    ui.label("E").on_hover_text(&m.youngs.source);
                    number(ui, u, Quantity::Stress, &mut m.youngs.value, 1.0);
                });
                ui.horizontal(|ui| {
                    ui.label("Poisson").on_hover_text(&m.poisson.source);
                    ui.add(
                        egui::DragValue::new(&mut m.poisson.value)
                            .range(0.0..=0.49)
                            .speed(0.002),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Density").on_hover_text(&m.density.source);
                    ui.add(
                        egui::DragValue::new(&mut m.density.value)
                            .range(1.0..=30_000.0)
                            .suffix(" kg/m3"),
                    );
                });
                ui.horizontal(|ui| match &mut m.yield_strength {
                    Some(y) => {
                        ui.label("Yield").on_hover_text(&y.source);
                        number(ui, u, Quantity::Stress, &mut y.value, 1.0);
                    }
                    None => {
                        ui.label("Yield: no data");
                        if ui.button("Add").clicked() {
                            m.yield_strength = Some(topo_core::Prop {
                                value: 100e6,
                                source: "Entered by hand".into(),
                                temperature: 20.0,
                            });
                        }
                    }
                });
                // A changed value no longer comes from the library's source.
                let hand = |new: &mut topo_core::Prop, old: &topo_core::Prop| {
                    if new.value != old.value {
                        new.source = "Entered by hand".into();
                    }
                };
                hand(&mut m.youngs, &before.youngs);
                hand(&mut m.poisson, &before.poisson);
                hand(&mut m.density, &before.density);
                if let (Some(a), Some(b)) = (&mut m.yield_strength, &before.yield_strength) {
                    hand(a, b);
                }
                let source = m.youngs.source.clone();
                self.dim(ui, source);
                if custom {
                    self.dim(ui, "Custom values, saved in this project.");
                }
            });
        if let Some(w) = self.doc.design.material.warning.clone() {
            ui.label(RichText::new(w).color(color(&self.theme().warning)).small());
        }
    }

    fn items(&mut self, ui: &mut Ui) {
        let d = &self.doc.design;
        let mut rows: Vec<(Pick, String, egui::Color32)> = vec![];
        for (i, s) in d.shapes.iter().enumerate() {
            let what = match s.geometry {
                Geometry::Rect { .. } => "rectangle",
                Geometry::Circle { .. } => "circle",
                Geometry::Polygon { .. } => "polygon",
                Geometry::Stroke { .. } => "brush",
            };
            rows.push((
                Pick::Shape(i),
                format!("{} {what}", i + 1),
                role_color(self.theme(), s.role),
            ));
        }
        for (i, s) in d.solids.iter().enumerate() {
            rows.push((
                Pick::Solid(i),
                format!("{} part {}", d.shapes.len() + i + 1, s.part.name),
                role_color(self.theme(), s.role),
            ));
        }
        for (i, s) in d.supports.iter().enumerate() {
            rows.push((Pick::Support(i), s.name.clone(), color(&self.theme().info)));
        }
        for (i, l) in d.loads.iter().enumerate() {
            rows.push((Pick::Load(i), l.name.clone(), color(&self.theme().warning)));
        }
        if rows.is_empty() {
            self.dim(
                ui,
                "Nothing yet. Open an example, or draw in the Sketch tab.",
            );
        }
        ui.horizontal_wrapped(|ui| {
            for (pick, name, c) in rows {
                let on = self.sketch.selected == Some(pick);
                let text = if on {
                    RichText::new(name)
                } else {
                    RichText::new(name).color(c)
                };
                if ui.selectable_label(on, text).clicked() {
                    self.sketch.selected = Some(pick);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("+ Gravity").clicked() {
                self.doc.design.loads.push(Load {
                    name: "Gravity".into(),
                    region: Region {
                        min: [0.0; 3],
                        max: [0.0; 3],
                    },
                    kind: LoadKind::Gravity([0.0, -9.81, 0.0]),
                    case: 0,
                    faces: None,
                });
                self.sketch.selected = Some(Pick::Load(self.doc.design.loads.len() - 1));
            }
            if ui.button("+ Load case").clicked() {
                let n = self.doc.design.cases.len() + 1;
                self.doc.design.cases.push(Case {
                    name: format!("Case {n}"),
                    weight: 1.0,
                });
            }
        });
        if self.doc.design.cases.len() > 1 {
            let mut gone = None;
            for (i, c) in self.doc.design.cases.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut c.name).desired_width(90.0));
                    ui.label("weight");
                    ui.add(
                        egui::DragValue::new(&mut c.weight)
                            .range(0.01..=100.0)
                            .speed(0.01),
                    );
                    if i > 0 && ui.button("x").clicked() {
                        gone = Some(i);
                    }
                });
            }
            if let Some(i) = gone {
                let d = &mut self.doc.design;
                d.cases.remove(i);
                for l in &mut d.loads {
                    l.case = if l.case == i {
                        0
                    } else {
                        l.case - (l.case > i) as usize
                    };
                }
            }
        }
    }

    pub fn right(&mut self, ui: &mut Ui) {
        if self.tab == Tab::Tests {
            self.tests_right(ui);
            return;
        }
        self.sketch.tidy(&self.doc.design);
        if let Some(pick) = self.sketch.selected {
            self.title(ui, "Selected");
            self.properties(ui, pick);
            self.button(ui, Action::Delete);
            ui.separator();
        }
        self.title(ui, "Result");
        self.result(ui);
    }

    fn region(ui: &mut Ui, u: Units, r: &mut Region, two_d: bool) {
        for (a, name) in ["x", "y", "z"].into_iter().enumerate() {
            if two_d && a == 2 {
                continue;
            }
            ui.horizontal(|ui| {
                ui.label(name);
                any(ui, u, Quantity::Length, &mut r.min[a]);
                ui.label("to");
                any(ui, u, Quantity::Length, &mut r.max[a]);
            });
        }
    }

    fn vector(ui: &mut Ui, u: Units, q: Quantity, v: &mut [f64; 3], axes: &[usize]) {
        for &a in axes {
            ui.horizontal(|ui| {
                ui.label(["x", "y", "z"][a]);
                any(ui, u, q, &mut v[a]);
            });
        }
    }

    fn properties(&mut self, ui: &mut Ui, pick: Pick) {
        let d = &mut self.doc.design;
        let (u, two_d) = (d.units, d.two_d);
        let depth = d.size[2];
        match pick {
            Pick::Shape(i) => {
                let n = d.shapes.len();
                let s = &mut d.shapes[i];
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut s.role, Role::Design, "Solid");
                    ui.selectable_value(&mut s.role, Role::Keep, "Must stay");
                    ui.selectable_value(&mut s.role, Role::Hole, "Hole");
                });
                let pair = |ui: &mut Ui, name: &str, p: &mut [f64; 2]| {
                    ui.horizontal(|ui| {
                        ui.label(name);
                        any(ui, u, Quantity::Length, &mut p[0]);
                        any(ui, u, Quantity::Length, &mut p[1]);
                    });
                };
                match &mut s.geometry {
                    Geometry::Rect { min, max } => {
                        pair(ui, "From", min);
                        pair(ui, "To", max);
                    }
                    Geometry::Circle { center, radius } => {
                        pair(ui, "Middle", center);
                        ui.horizontal(|ui| {
                            ui.label("Radius");
                            number(ui, u, Quantity::Length, radius, 1e-6);
                        });
                    }
                    Geometry::Polygon { points } => {
                        for (k, p) in points.iter_mut().enumerate().take(24) {
                            pair(ui, &format!("{}", k + 1), p);
                        }
                    }
                    Geometry::Stroke { width, .. } => {
                        ui.horizontal(|ui| {
                            ui.label("Width");
                            number(ui, u, Quantity::Length, width, 1e-6);
                        });
                    }
                }
                if !two_d {
                    let mut part = s.z.is_some();
                    if ui.checkbox(&mut part, "Only part of the depth").changed() {
                        s.z = part.then_some([0.0, depth]);
                    }
                    if let Some(z) = &mut s.z {
                        pair(ui, "Depth", z);
                    }
                }
                // Later shapes win, so order matters.
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(i > 0, egui::Button::new("Earlier"))
                        .clicked()
                    {
                        d.shapes.swap(i, i - 1);
                        self.sketch.selected = Some(Pick::Shape(i - 1));
                    }
                    if ui
                        .add_enabled(i + 1 < n, egui::Button::new("Later"))
                        .clicked()
                    {
                        d.shapes.swap(i, i + 1);
                        self.sketch.selected = Some(Pick::Shape(i + 1));
                    }
                });
                self.dim(ui, "Where shapes overlap, the later one wins.");
            }
            Pick::Solid(i) => {
                let n = d.solids.len();
                let s = &mut d.solids[i];
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut s.role, Role::Design, "Solid");
                    ui.selectable_value(&mut s.role, Role::Keep, "Must stay");
                    ui.selectable_value(&mut s.role, Role::Hole, "Hole");
                });
                let (lo, hi) = topo_core::mesh::bounds(s.part.triangles());
                let size: Vec<String> = (0..3)
                    .map(|a| u.text(Quantity::Length, hi[a] - lo[a]))
                    .collect();
                ui.label(
                    RichText::new(format!(
                        "{} triangles, {}",
                        s.part.triangles().len(),
                        size.join(" x ")
                    ))
                    .small()
                    .weak(),
                );
                // Moving by a typed amount: the change applies when the field is left.
                let mut shift = [0.0f64; 3];
                ui.horizontal_wrapped(|ui| {
                    ui.label("Move by");
                    for v in &mut shift {
                        any(ui, u, Quantity::Length, v);
                    }
                });
                if shift != [0.0; 3] {
                    s.part = s.part.moved(1.0, shift);
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(i > 0, egui::Button::new("Earlier"))
                        .clicked()
                    {
                        d.solids.swap(i, i - 1);
                        self.sketch.selected = Some(Pick::Solid(i - 1));
                    }
                    if ui
                        .add_enabled(i + 1 < n, egui::Button::new("Later"))
                        .clicked()
                    {
                        d.solids.swap(i, i + 1);
                        self.sketch.selected = Some(Pick::Solid(i + 1));
                    }
                });
                self.dim(
                    ui,
                    "Imported parts apply after drawn shapes. Delete removes it.",
                );
            }
            Pick::Support(i) => {
                let s = &mut d.supports[i];
                ui.text_edit_singleline(&mut s.name);
                ui.horizontal(|ui| {
                    ui.label("Hold");
                    for (a, name) in ["x", "y", "z"].into_iter().enumerate() {
                        if !(two_d && a == 2) {
                            ui.checkbox(&mut s.fix[a], name);
                        }
                    }
                });
                let (parts, centre) = parts_centre(d);
                let s = &mut d.supports[i];
                if !Self::face_choice(ui, &mut s.faces, parts, centre, &mut self.sketch, pick) {
                    Self::region(ui, u, &mut s.region, two_d);
                }
                self.refresh_face_box(pick);
            }
            Pick::Load(i) => {
                let cases: Vec<String> = d.cases.iter().map(|c| c.name.clone()).collect();
                let l = &mut d.loads[i];
                ui.text_edit_singleline(&mut l.name);
                ui.horizontal_wrapped(|ui| {
                    let kinds = [
                        ("Force", LoadKind::Force([0.0, -1000.0, 0.0])),
                        ("Pressure", LoadKind::Pressure(1e6)),
                        ("Torque", LoadKind::Torque([0.0, 0.0, 10.0])),
                        ("Gravity", LoadKind::Gravity([0.0, -9.81, 0.0])),
                        (
                            "Spin",
                            LoadKind::Spin {
                                axis: [0.0, 0.0, 1.0],
                                point: [d.size[0] / 2.0, d.size[1] / 2.0, 0.0],
                                rpm: 3000.0,
                            },
                        ),
                    ];
                    for (name, new) in kinds {
                        let on = std::mem::discriminant(&l.kind) == std::mem::discriminant(&new);
                        if ui.selectable_label(on, name).clicked() && !on {
                            l.kind = new;
                        }
                    }
                });
                let flat: &[usize] = if two_d { &[0, 1] } else { &[0, 1, 2] };
                match &mut l.kind {
                    LoadKind::Spin { .. } => {}
                    LoadKind::Force(v) => Self::vector(ui, u, Quantity::Force, v, flat),
                    LoadKind::Pressure(v) => {
                        any(ui, u, Quantity::Stress, v);
                    }
                    LoadKind::Torque(v) => {
                        let axes: &[usize] = if two_d { &[2] } else { &[0, 1, 2] };
                        Self::vector(ui, u, Quantity::Torque, v, axes)
                    }
                    LoadKind::Mass { kg } => {
                        ui.horizontal(|ui| {
                            ui.label("Mass");
                            ui.add(egui::DragValue::new(kg).speed(0.05).suffix(" kg"));
                        });
                    }
                    LoadKind::Gravity(v) => {
                        for &a in flat {
                            ui.horizontal(|ui| {
                                ui.label(["x", "y", "z"][a]);
                                ui.add(egui::DragValue::new(&mut v[a]).speed(0.05).suffix(" m/s2"));
                            });
                        }
                    }
                }
                if let LoadKind::Spin { axis, point, rpm } = &mut l.kind {
                    ui.add(egui::DragValue::new(rpm).range(0.0..=1e6).suffix(" rpm"));
                    ui.horizontal(|ui| {
                        ui.label("Axis");
                        for (a, name) in ["x", "y", "z"].into_iter().enumerate() {
                            let mut v = [0.0; 3];
                            v[a] = 1.0;
                            if !two_d || a == 2 {
                                ui.selectable_value(axis, v, name);
                            }
                        }
                    });
                    ui.label("Through");
                    Self::vector(ui, u, Quantity::Length, point, &[0, 1, 2]);
                }
                if cases.len() > 1 {
                    egui::ComboBox::from_label("Case")
                        .selected_text(&cases[l.case])
                        .show_ui(ui, |ui| {
                            for (k, c) in cases.iter().enumerate() {
                                ui.selectable_value(&mut l.case, k, c);
                            }
                        });
                }
                if !matches!(l.kind, LoadKind::Gravity(_) | LoadKind::Spin { .. }) {
                    let (parts, centre) = parts_centre(d);
                    let l = &mut d.loads[i];
                    if !Self::face_choice(ui, &mut l.faces, parts, centre, &mut self.sketch, pick) {
                        Self::region(ui, u, &mut l.region, two_d);
                    }
                }
                self.refresh_face_box(pick);
            }
        }
    }

    /// For designs with imported parts: put a support or load on a face picked in the sketch
    /// instead of a box. Returns true when a face is used.
    fn face_choice(
        ui: &mut Ui,
        faces: &mut Option<topo_core::design::Faces>,
        parts: usize,
        centre: [f64; 3],
        sketch: &mut crate::sketch::Sketch,
        pick: Pick,
    ) -> bool {
        if parts == 0 {
            *faces = None;
            return false;
        }
        let mut on = faces.is_some();
        if ui
            .checkbox(&mut on, "On a face of the imported part")
            .on_hover_text(
                "For curved faces: the smooth face around a point you pick in the Sketch tab",
            )
            .changed()
        {
            *faces = on.then_some(topo_core::design::Faces {
                solid: 0,
                seed: centre,
                angle: 30.0,
                spread: 180.0,
            });
            if on {
                sketch.face_pick = Some(pick);
            }
        }
        let Some(f) = faces else { return false };
        if parts > 1 {
            ui.horizontal(|ui| {
                ui.label("Part");
                for k in 0..parts {
                    ui.selectable_value(&mut f.solid, k, format!("{}", k + 1));
                }
            });
        }
        // Labels above their sliders: the side panel can be narrow.
        ui.spacing_mut().slider_width = (ui.available_width() - 90.0).clamp(60.0, 200.0);
        ui.label("Stops at edges sharper than");
        ui.add(
            egui::Slider::new(&mut f.angle, 2.0..=89.0)
                .suffix(" deg")
                .max_decimals(0),
        );
        ui.label("Goes round at most")
            .on_hover_text("For smooth parts with no sharp edges: how far from the picked direction the face may turn");
        ui.add(
            egui::Slider::new(&mut f.spread, 5.0..=180.0)
                .suffix(" deg")
                .max_decimals(0),
        );
        let waiting = sketch.face_pick == Some(pick);
        let label = if waiting {
            "Click the part in the Sketch tab..."
        } else {
            "Pick the face again"
        };
        if ui.selectable_label(waiting, label).clicked() {
            sketch.face_pick = if waiting { None } else { Some(pick) };
        }
        true
    }

    /// Keeps a face-picked support or load's box around its face, for drawing it.
    fn refresh_face_box(&mut self, pick: Pick) {
        let d = &self.doc.design;
        let faces = match pick {
            Pick::Support(i) => d.supports.get(i).and_then(|s| s.faces),
            Pick::Load(i) => d.loads.get(i).and_then(|l| l.faces),
            _ => None,
        };
        let Some(f) = faces.filter(|f| f.seed.iter().all(|v| v.is_finite())) else {
            return;
        };
        if self.face_box.as_ref().is_some_and(|(k, _)| *k == f) {
            return; // unchanged: finding the face again is not free
        }
        let Some(bx) = d.faces_box(&f) else { return };
        self.face_box = Some((f, bx));
        let d = &mut self.doc.design;
        match pick {
            Pick::Support(i) => d.supports[i].region = bx,
            Pick::Load(i) => d.loads[i].region = bx,
            _ => {}
        }
    }

    fn result(&mut self, ui: &mut Ui) {
        let u = self.doc.design.units;
        let Some(run) = &self.run else {
            self.dim(
                ui,
                "Press Analyze to see stress and load paths, or Optimize to remove material.",
            );
            return;
        };
        let Some(s) = run.handle.latest() else {
            let text = match run.handle.state() {
                RunState::Failed(m) => m,
                _ => "Preparing the first step...".into(),
            };
            ui.label(text);
            return;
        };
        let scale = run.depth_scale;
        let part = run
            .problem
            .cells
            .iter()
            .filter(|c| **c != Cell::Void)
            .count() as f64;
        let cell = run.problem.grid.h.powi(3) * scale;
        let full = part * cell * run.problem.density;
        let cases: Vec<String> = run.problem.cases.iter().map(|c| c.name.clone()).collect();
        let totals = self
            .scene
            .totals
            .filter(|_| self.scene.revision == self.doc.revision);
        let yielding = self
            .doc
            .design
            .material
            .yield_strength
            .as_ref()
            .map(|y| y.value);
        let (analyze, state) = (run.analyze, run.handle.state());
        let thin = self.scene.thin;
        let printing = self.doc.design.optimize.overhang.is_some();
        let checked_away = s.limits.iter().any(|l| l.kind == LimitKind::Stress);
        let hanging = s.unsupported;

        if cases.len() > 1 {
            ui.horizontal_wrapped(|ui| {
                for (i, c) in cases.iter().enumerate() {
                    ui.selectable_value(&mut self.options.case, i, c);
                }
            });
        }
        let dim = color(&self.theme().text_dim);
        let data = color(self.theme().data.as_ref().unwrap_or(&self.theme().text));
        egui::Grid::new("values").num_columns(2).show(ui, |ui| {
            let mut row = |a: &str, b: String| {
                ui.label(RichText::new(a).color(dim));
                ui.label(RichText::new(b).color(data));
                ui.end_row();
            };
            if let Some(t) = totals {
                row("Peak stress", u.text(Quantity::Stress, t.von_mises));
                match yielding {
                    Some(y) => row("Safety", format!("{:.2}", y / t.von_mises.max(1.0))),
                    None => row("Safety", "no yield data".into()),
                }
                if t.strain.is_finite() {
                    row("Peak strain", format!("{:.4} %", t.strain * 100.0));
                }
                row("Max move", u.text(Quantity::Length, t.displacement));
            }
            row("Mass", u.text(Quantity::Mass, full * s.volume));
            if !analyze {
                row("Was", u.text(Quantity::Mass, full));
                row("Kept", format!("{:.1} %", s.volume * 100.0));
                row("Step", s.iteration.to_string());
                row("Change", format!("{:.3}", s.change));
            }
            row("Compliance", u.text(Quantity::Energy, s.compliance * scale));
            if !analyze {
                for l in &s.limits {
                    let text = match l.kind {
                        LimitKind::Stress => u.text(Quantity::Stress, l.value),
                        _ => format!("{:.1} %", l.value * 100.0),
                    };
                    let name = match l.kind {
                        LimitKind::Volume => "Material",
                        LimitKind::Stress => "Cube stress",
                        LimitKind::Local => "Local fill",
                    };
                    let mark = if l.met { "ok" } else { "MISSED" };
                    row(name, format!("{text} {mark}"));
                }
                row("Half-full", format!("{:.1} %", s.grey * 100.0));
                if let Some(t) = thin {
                    row("Thin struts", format!("{t:.1} cells"));
                }
            }
            row("True error", format!("{:.0e}", s.rel_residual));
            row("Step time", format!("{:.2} s", s.step_time.as_secs_f64()));
        });
        match state {
            RunState::Failed(m) | RunState::Infeasible(m) => {
                ui.colored_label(color(&self.theme().danger), m);
            }
            RunState::Stopped => {
                let text = "Stopped before converging. The shape may still change.";
                ui.colored_label(color(&self.theme().warning), text);
            }
            RunState::Converged if !analyze => {
                ui.colored_label(color(&self.theme().success), "Converged");
            }
            _ => {}
        }
        if !analyze {
            let warn = color(&self.theme().warning);
            if thin.is_some_and(|t| t < 4.0) {
                let text = "Some struts are under four cells thick. Their stress is not reliable: use more detail or a larger smallest member.";
                ui.colored_label(warn, text);
            }
            if printing && hanging > 0 {
                let text = format!("{hanging} cells still hang free when printed.");
                ui.colored_label(warn, text);
            }
            if checked_away {
                self.dim(
                    ui,
                    "The stress limit is checked on cubes. Close to supports and loads twice the limit is allowed.",
                );
            }
        }
        self.final_result(ui);
        if self.verified().is_some() && self.show_final {
            return;
        }
        ui.colored_label(
            color(&self.theme().warning),
            "PRELIMINARY: stress on cubes. Peaks at corners, loads and supports are not exact.",
        );
        if self.options.mode == Mode::LoadPaths {
            let (n, ok) = self.scene.lines;
            self.dim(ui, format!("{ok} of {n} load paths reach a support."));
        }
    }

    /// The final-shape analysis: what it found, and how far to trust it.
    fn final_result(&mut self, ui: &mut Ui) {
        if let Some(f) = self.final_run.as_ref().filter(|f| f.task.running()) {
            let (text, share) = f.task.progress();
            ui.separator();
            ui.add(egui::ProgressBar::new(share).text(text));
            return;
        }
        let Some(v) = self.verified() else {
            self.dim(ui, "Press Verify to check the smooth final shape.");
            return;
        };
        let u = self.doc.design.units;
        ui.separator();
        self.title(ui, "Final shape");
        ui.checkbox(&mut self.show_final, "Show it");
        let case = self.options.case.min(v.cases.len() - 1);
        let r = &v.cases[case];
        let (stiff, peak) = v.error(case);
        let yielding = self.doc.design.material.yield_strength.as_ref();
        let dim = color(&self.theme().text_dim);
        let data = color(self.theme().data.as_ref().unwrap_or(&self.theme().text));
        egui::Grid::new("final").num_columns(2).show(ui, |ui| {
            let mut row = |a: &str, b: String| {
                ui.label(RichText::new(a).color(dim));
                ui.label(RichText::new(b).color(data));
                ui.end_row();
            };
            row("Peak", u.text(Quantity::Stress, r.peak));
            row("Peak, clear", u.text(Quantity::Stress, v.clear[case].0));
            if let Some(y) = yielding {
                row("Safety", format!("{:.2}", y.value / r.peak.max(1.0)));
            }
            let mass = v.volume * self.doc.design.material.density.value;
            row("Mass", u.text(Quantity::Mass, mass));
            row("Mesh: energy", format!("{:.1} %", stiff * 100.0));
            row("Mesh: peak", format!("{:.1} %", peak * 100.0));
            let (f, c) = v.clear[case];
            let change = ((f - c) / f.max(1.0)).abs();
            row("Mesh: clear", format!("{:.1} %", change * 100.0));
            row("Elements", format!("{}k", v.part.model.tets.len() / 1000));
            row("True error", format!("{:.0e}", r.rel_residual));
        });
        let text = format!(
            "\"Mesh\" rows: change from a coarse mesh of {}k elements to the fine one. \"Clear\": further than {} from supports, loads and sharp corners.",
            v.coarse_elements / 1000,
            u.text(Quantity::Length, v.clear_distance)
        );
        self.dim(ui, text);
        let warn = color(&self.theme().warning);
        if let Some(p) = v.peak_place(case) {
            let text = format!("The peak is {p}; it depends on the mesh.");
            ui.colored_label(warn, text);
        }
        if peak > 0.1 {
            let text = "The two meshes disagree on the peak by more than 10 %. Do not rely on it.";
            ui.colored_label(warn, text);
        }
        let growing = v.corners.iter().filter(|c| c.growing()).count();
        if !v.corners.is_empty() {
            let text = format!(
                "{} sharp inward corner(s); {growing} where stress keeps growing with a finer mesh. Round them.",
                v.corners.len()
            );
            ui.colored_label(warn, text);
            for c in v.corners.iter().take(4) {
                let p = c.at.map(|x| u.text(Quantity::Length, x));
                let text = format!(
                    "{}, {}, {}: {}",
                    p[0],
                    p[1],
                    p[2],
                    u.text(Quantity::Stress, c.fine)
                );
                self.dim(ui, text);
            }
        }
        let check = v.surface.check();
        match check.problem() {
            Some(p) => {
                ui.colored_label(color(&self.theme().danger), p);
            }
            None => self.dim(ui, "Closed surface, ready to export."),
        }
    }

    pub fn model_bar(&mut self, ui: &mut Ui) {
        let has = self
            .run
            .as_ref()
            .is_some_and(|r| r.handle.latest().is_some());
        let safe = self.doc.design.material.yield_strength.is_some();
        let on_final = self.show_final && self.verified().is_some();
        let pad = 2.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x;
        let room = ui.available_width();
        let width = |ui: &Ui, text: &str| {
            let font = egui::TextStyle::Button.resolve(ui.style());
            ui.painter()
                .layout_no_wrap(text.to_owned(), font, egui::Color32::WHITE)
                .size()
                .x
                + pad
        };
        // Rows are broken by hand: the built-in wrapping lets the last button stick out.
        let mut rows: Vec<Vec<Mode>> = vec![vec![]];
        let mut used = 0.0;
        for m in Mode::ALL {
            let w = width(ui, m.label());
            if used + w > room - 12.0 && used > 0.0 {
                rows.push(vec![]);
                used = 0.0;
            }
            used += w;
            rows.last_mut().expect("there is a row").push(m);
        }
        for row in rows {
            ui.horizontal(|ui| {
                for m in row {
                    let shown = !(on_final && matches!(m, Mode::Density | Mode::Strain));
                    let ok = (has || !m.needs_result()) && (m != Mode::Safety || safe) && shown;
                    let on = self.options.mode == m;
                    let r = ui.add_enabled(ok, egui::Button::selectable(on, m.label()));
                    if r.clicked() {
                        self.options.mode = m;
                    }
                    if m == Mode::Safety && !safe {
                        r.on_disabled_hover_text("This material has no yield strength.");
                    }
                }
            });
        }
        let views = [
            Action::ViewIso,
            Action::ViewFront,
            Action::ViewSide,
            Action::ViewTop,
            Action::XRay,
            Action::Section,
            Action::Bend,
            Action::Grid,
        ];
        let mut rows: Vec<Vec<Action>> = vec![vec![]];
        let mut used = 0.0;
        for a in views {
            let w = width(ui, actions::get(a).label);
            if used + w > room - 12.0 && used > 0.0 {
                rows.push(vec![]);
                used = 0.0;
            }
            used += w;
            rows.last_mut().expect("there is a row").push(a);
        }
        for row in rows {
            ui.horizontal(|ui| {
                for a in row {
                    self.button(ui, a);
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            if self.section_on {
                for (a, name) in ["x", "y", "z"].into_iter().enumerate() {
                    ui.selectable_value(&mut self.section.0, a, name);
                }
                ui.add(egui::Slider::new(&mut self.section.1, 0.0..=1.0).show_value(false));
            }
            if has && !self.run.as_ref().is_some_and(|r| r.analyze) {
                ui.label("Above");
                ui.spacing_mut().slider_width = 70.0;
                ui.add(egui::Slider::new(&mut self.options.threshold, 0.1..=0.9).fixed_decimals(2));
            }
        });
    }

    pub fn top(&mut self, ui: &mut Ui) {
        let compact = self.arrangement.compact_top;
        let tiny = self.arrangement.tiny_top;
        ui.horizontal_centered(|ui| {
            let t = self.theme();
            ui.label(
                RichText::new(if tiny { "topo" } else { "toposimlite" })
                    .color(color(&t.heading))
                    .heading()
                    .strong(),
            );
            if !tiny {
                let name = &self.doc.design.name;
                let star = if self.doc.dirty() { " *" } else { "" };
                ui.label(RichText::new(format!("{name}{star}")).color(color(&t.text_dim)));
            }
            let (text, c) = self.status();
            let lamp = ui
                .allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover())
                .1
                .on_hover_text(text.clone());
            ui.painter().circle_filled(lamp.rect.center(), 5.0, c);
            if !compact {
                ui.label(RichText::new(text).color(c));
            }
            ui.separator();
            if compact {
                ui.menu_button("Menu", |ui| {
                    ui.menu_button("File", |ui| self.file_menu(ui));
                    ui.menu_button("View", |ui| self.view_menu(ui));
                    ui.menu_button("Examples", |ui| self.examples_menu(ui));
                    ui.menu_button("Help", |ui| self.help_menu(ui));
                    ui.separator();
                    self.units_and_theme(ui);
                });
            } else {
                ui.menu_button("File", |ui| self.file_menu(ui));
                ui.menu_button("View", |ui| self.view_menu(ui));
                ui.menu_button("Help", |ui| self.help_menu(ui));
                ui.menu_button("Examples", |ui| self.examples_menu(ui));
            }
            for a in [Action::Undo, Action::Redo] {
                self.button(ui, a);
            }
            ui.separator();
            for a in [Action::Sketch, Action::Model, Action::Tests] {
                self.button(ui, a);
            }
            // Panels that became drawers on this narrow window slide in from these.
            for pane in Pane::BOTH {
                if self.arrangement.fit(pane) == Some(Fit::Drawer) {
                    let open = self.drawer == Some(pane);
                    if ui.selectable_label(open, pane.title()).clicked() {
                        self.toggle_pane(pane);
                    }
                }
            }
            if !compact {
                ui.separator();
                self.units_and_theme(ui);
            }
        });
    }

    fn file_menu(&mut self, ui: &mut Ui) {
        for a in [
            Action::New,
            Action::Open,
            Action::Save,
            Action::SaveAs,
            Action::ImportPart,
            Action::ExportStl,
            Action::ExportObj,
            Action::ExportDxf,
            Action::ExportDrawing,
            Action::ExportCsv,
            Action::ExportReport,
            Action::ExportPdf,
        ] {
            self.button(ui, a);
        }
    }

    fn view_menu(&mut self, ui: &mut Ui) {
        for a in [
            Action::LeftPanel,
            Action::RightPanel,
            Action::Effects,
            Action::LowPower,
        ] {
            self.button(ui, a);
        }
        ui.menu_button("Interface size", |ui| {
            for (z, name) in [
                (0.0, "Fit the window"),
                (0.8, "80 %"),
                (0.9, "90 %"),
                (1.0, "100 %"),
                (1.1, "110 %"),
                (1.25, "125 %"),
                (1.5, "150 %"),
            ] {
                let on = (self.layout.zoom - z).abs() < 0.01;
                if ui.selectable_label(on, name).clicked() {
                    self.layout.zoom = z;
                    self.save_settings();
                }
            }
            self.dim(ui, "Ctrl + and Ctrl - also work");
        });
        if ui
            .button("Reset panels")
            .on_hover_text("Steps on the left, results on the right, default widths")
            .clicked()
        {
            let zoom = self.layout.zoom;
            self.layout = Layout {
                zoom,
                ..Layout::default()
            };
            self.save_settings();
        }
    }

    fn help_menu(&mut self, ui: &mut Ui) {
        self.button(ui, Action::Tour);
        ui.hyperlink_to("Guide and source", "https://github.com/spocku/toposimlite");
    }

    fn examples_menu(&mut self, ui: &mut Ui) {
        for d in Design::examples() {
            if ui.button(&d.name).clicked() {
                self.load(d);
                ui.close();
            }
        }
    }

    fn units_and_theme(&mut self, ui: &mut Ui) {
        egui::ComboBox::from_id_salt("units")
            .selected_text(self.doc.design.units.name())
            .width(190.0)
            .show_ui(ui, |ui| {
                for u in Units::ALL {
                    ui.selectable_value(&mut self.doc.design.units, u, u.name());
                }
            });
        let names: Vec<String> = self.themes.iter().map(|t| t.name.clone()).collect();
        let mut pick = self.theme_index;
        egui::ComboBox::from_id_salt("theme")
            .selected_text(&names[pick])
            .width(120.0)
            .show_ui(ui, |ui| {
                for (i, n) in names.iter().enumerate() {
                    ui.selectable_value(&mut pick, i, n);
                }
            });
        if pick != self.theme_index {
            self.set_theme(ui.ctx(), pick);
        }
    }

    pub fn bottom(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let t = self.theme();
            let (level, text) = match self.log.last() {
                Some(l) => l.clone(),
                None => (Level::Info, "Ready".into()),
            };
            let c = match level {
                Level::Info => color(&t.text_dim),
                Level::Good => color(&t.success),
                Level::Warn => color(&t.warning),
                Level::Bad => color(&t.danger),
            };
            ui.menu_button("Log", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(300.0)
                    .show(ui, |ui| {
                        for (_, l) in self.log.iter().rev().take(60) {
                            ui.label(l);
                        }
                    });
            });
            // Long messages are cut to the room left by the numbers on the right.
            let reserve = if self.arrangement.tiny_top {
                60.0
            } else if self.arrangement.compact_top {
                380.0
            } else {
                560.0
            };
            let room = (ui.available_width() - reserve).max(40.0);
            ui.allocate_ui(egui::vec2(room, ui.available_height()), |ui| {
                ui.add(egui::Label::new(RichText::new(text.clone()).color(c)).truncate())
                    .on_hover_text(text);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.dim(ui, format!("v{}", env!("CARGO_PKG_VERSION")));
                if !self.arrangement.compact_top {
                    let (m, w) = self.frame_times();
                    self.dim(ui, format!("frame {m:.1} / {w:.0} ms"));
                }
                if !self.arrangement.tiny_top {
                    self.dim(ui, self.solver_name.clone());
                }
            });
        });
    }
}

/// A short duration in words: "0.4 s", "12 s", "3 min".
pub fn seconds(s: f64) -> String {
    if s < 10.0 {
        format!("{s:.1} s")
    } else if s < 120.0 {
        format!("{s:.0} s")
    } else {
        format!("{:.0} min", s / 60.0)
    }
}

/// Number of imported parts, and the middle of the first one (where a new face pick starts).
fn parts_centre(d: &topo_core::Design) -> (usize, [f64; 3]) {
    let centre = d.solids.first().map_or([0.0; 3], |s| {
        let (lo, hi) = topo_core::mesh::bounds(s.part.triangles());
        [0, 1, 2].map(|a| 0.5 * (lo[a] + hi[a]))
    });
    (d.solids.len(), centre)
}
