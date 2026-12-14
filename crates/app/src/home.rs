//! The home screen: start a part, open one, try an example, or pick up recent work.
use crate::icons::{self, Icon};
use crate::shell::Ink;
use crate::theme::color;
use crate::{recent, App};
use eframe::egui::{self, Align2, CornerRadius, FontId, Rect, RichText, Sense, Ui, Vec2};
use topo_core::Design;

/// Names of every ready-made example: the drawn ones, then the parts made from a feature
/// tree. Worked out once; listing them every frame builds nothing.
pub fn example_names() -> &'static [String] {
    static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    NAMES.get_or_init(|| {
        Design::examples()
            .into_iter()
            .map(|d| d.name)
            .chain(topo_cad::examples::NAMES.iter().map(|n| n.to_string()))
            .collect()
    })
}

/// The example called `name`, made when asked for (a model part is built then).
pub fn example(name: &str) -> Option<Design> {
    Design::examples()
        .into_iter()
        .find(|d| d.name == name)
        .or_else(|| topo_cad::example(name))
}

/// What a recent-work card asks for.
enum CardAction {
    Open(String),
    Report(String),
    Remove(String),
}

impl App {
    pub(crate) fn home(&mut self, ui: &mut Ui) {
        let ink = self.ink();
        let t = self.theme().clone();
        let rect = ui.max_rect();
        let side = (rect.width() * 0.26).clamp(220.0, 300.0);
        let left = Rect::from_min_size(rect.min, Vec2::new(side, rect.height()));
        let right = Rect::from_min_max(egui::pos2(left.right() + 16.0, rect.top()), rect.max);
        t.paint_card(ui.painter(), left);
        t.paint_card(ui.painter(), right);
        ui.scope_builder(egui::UiBuilder::new().max_rect(left.shrink(18.0)), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("home start")
                .show(ui, |ui| self.home_start(ui, ink));
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(right.shrink(18.0)), |ui| {
            self.home_recent(ui, ink);
        });
    }

    fn big_button(
        &self,
        ui: &mut Ui,
        ink: Ink,
        icon: Icon,
        label: &str,
        primary: bool,
    ) -> egui::Response {
        let h = 40.0;
        let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        let rad = CornerRadius::same(ink.radius);
        let (fill, fg) = if primary {
            (ink.accent, color(&self.theme().on_accent))
        } else if resp.hovered() || resp.has_focus() {
            (ink.hover, ink.text)
        } else {
            (color(&self.theme().widget), ink.text)
        };
        let fill = if primary && (resp.hovered() || resp.has_focus()) {
            fill.gamma_multiply(0.85)
        } else {
            fill
        };
        ui.painter().rect_filled(r, rad, fill);
        if !primary {
            ui.painter().rect_stroke(
                r,
                rad,
                egui::Stroke::new(1.0, ink.edge),
                egui::StrokeKind::Inside,
            );
        }
        let ir = Rect::from_center_size(r.left_center() + Vec2::new(22.0, 0.0), Vec2::splat(22.0));
        icons::paint(ui.painter(), ir, icon, fg);
        ui.painter().text(
            r.left_center() + Vec2::new(42.0, 0.0),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(self.theme().text_size),
            fg,
        );
        resp
    }

    fn home_start(&mut self, ui: &mut Ui, ink: Ink) {
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.label(
            RichText::new("TopoSimLite")
                .size(self.theme().heading_size + 8.0)
                .strong()
                .color(ink.text),
        );
        ui.label(RichText::new("Model, load, test and optimize a part.").color(ink.dim));
        ui.add_space(12.0);
        if self
            .big_button(ui, ink, Icon::New, "New part", true)
            .clicked()
        {
            self.new_part();
        }
        if self
            .big_button(ui, ink, Icon::Open, "Open...", false)
            .clicked()
        {
            self.queue.push(crate::actions::Action::Open);
        }
        if let Some(d) = self.restore.clone() {
            if self
                .big_button(ui, ink, Icon::Undo, "Restore last session", false)
                .on_hover_text(format!("\"{}\", as it was when the app closed", d.name))
                .clicked()
            {
                self.restore = None;
                self.load(d);
            }
        }
        ui.add_space(14.0);
        ui.label(RichText::new("Examples").strong().color(ink.dim));
        ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
            for name in example_names() {
                let r = ui
                    .selectable_label(false, name)
                    .on_hover_text(format!("Open the example \"{name}\""));
                if r.clicked() {
                    if let Some(d) = example(name) {
                        self.load(d);
                    }
                }
            }
        });
    }

    fn home_recent(&mut self, ui: &mut Ui, ink: Ink) {
        ui.label(
            RichText::new("Recent work")
                .size(self.theme().heading_size + 2.0)
                .strong()
                .color(ink.text),
        );
        ui.add_space(6.0);
        if self.recent.is_empty() {
            ui.label(
                RichText::new(
                    "Projects you open or save appear here, with a picture, the date and the tests run on them.",
                )
                .color(ink.dim),
            );
            return;
        }
        let list = self.recent.clone();
        let card = Vec2::new(220.0, 246.0);
        let gap = 14.0;
        let columns = ((ui.available_width() + gap) / (card.x + gap))
            .floor()
            .max(1.0) as usize;
        let mut asked = None;
        egui::ScrollArea::vertical()
            .id_salt("recent")
            .auto_shrink(false)
            .show(ui, |ui| {
                for row in list.chunks(columns) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for e in row {
                            if let Some(a) = self.recent_card(ui, ink, &e.0, e.1, card) {
                                asked = Some(a);
                            }
                        }
                    });
                    ui.add_space(gap);
                }
            });
        match asked {
            Some(CardAction::Open(p)) => self.open_path(std::path::Path::new(&p)),
            Some(CardAction::Report(p)) => {
                let ctx = ui.ctx().clone();
                self.export_project_report(&ctx, &p);
            }
            Some(CardAction::Remove(p)) => {
                recent::remove(&p);
                self.recent = recent::checked();
            }
            None => {}
        }
    }

    fn thumbnail(&mut self, ctx: &egui::Context, file: &str) -> Option<egui::TextureHandle> {
        if let Some(t) = self.thumbs.get(file) {
            return t.clone();
        }
        let image = std::fs::File::open(file).ok().and_then(|f| {
            let mut r = png::Decoder::new(std::io::BufReader::new(f))
                .read_info()
                .ok()?;
            let mut buf = vec![0; r.output_buffer_size()?];
            let info = r.next_frame(&mut buf).ok()?;
            if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
                return None;
            }
            Some(egui::ColorImage::from_rgba_unmultiplied(
                [info.width as usize, info.height as usize],
                &buf[..info.buffer_size()],
            ))
        });
        let tex = image.map(|i| ctx.load_texture(file, i, egui::TextureOptions::LINEAR));
        self.thumbs.insert(file.to_owned(), tex.clone());
        tex
    }

    fn recent_card(
        &mut self,
        ui: &mut Ui,
        ink: Ink,
        e: &recent::Entry,
        exists: bool,
        size: Vec2,
    ) -> Option<CardAction> {
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        let rad = CornerRadius::same(ink.radius);
        let p = ui.painter().clone();
        let hovered = exists && (resp.hovered() || resp.has_focus());
        p.rect_filled(
            rect,
            rad,
            if hovered {
                ink.hover
            } else {
                color(&self.theme().widget)
            },
        );
        p.rect_stroke(
            rect,
            rad,
            egui::Stroke::new(1.0, if hovered { ink.accent } else { ink.edge }),
            egui::StrokeKind::Inside,
        );
        let pic = Rect::from_min_size(rect.min + Vec2::splat(8.0), Vec2::new(size.x - 16.0, 118.0));
        let back = color(
            self.theme()
                .viewport
                .as_ref()
                .map_or(&self.theme().background, |v| &v[0]),
        );
        p.rect_filled(pic, rad, back);
        let tex = e
            .thumbnail_png
            .as_deref()
            .and_then(|f| self.thumbnail(ui.ctx(), f));
        match tex {
            Some(t) => {
                let s = t.resolution_vec2();
                let k = (pic.width() / s.x).min(pic.height() / s.y);
                let r = Rect::from_center_size(pic.center(), s * k);
                p.image(
                    t.id(),
                    r,
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    if exists {
                        egui::Color32::WHITE
                    } else {
                        egui::Color32::from_white_alpha(90)
                    },
                );
            }
            None => icons::paint(
                &p,
                Rect::from_center_size(pic.center(), Vec2::splat(48.0)),
                Icon::Part,
                ink.dim.gamma_multiply(if exists { 0.8 } else { 0.4 }),
            ),
        }
        let fg = if exists {
            ink.text
        } else {
            ink.dim.gamma_multiply(0.7)
        };
        let font = FontId::proportional(self.theme().text_size);
        let small = FontId::proportional(ink.small);
        let mut job = egui::text::LayoutJob::simple_singleline(e.name.clone(), font, fg);
        job.wrap.max_width = pic.width();
        job.wrap.max_rows = 1;
        let g = ui.painter().layout_job(job);
        p.galley(pic.left_bottom() + Vec2::new(0.0, 8.0), g, fg);
        let when = if exists {
            format!("Opened {}", e.opened)
        } else {
            "File not found".to_owned()
        };
        p.text(
            pic.left_bottom() + Vec2::new(0.0, 30.0),
            Align2::LEFT_TOP,
            when,
            small.clone(),
            ink.dim,
        );
        let tests = if e.tests.is_empty() {
            "No tests run".to_owned()
        } else {
            e.tests.join(", ")
        };
        let mut job = egui::text::LayoutJob::simple_singleline(tests, small, ink.dim);
        job.wrap.max_width = pic.width();
        job.wrap.max_rows = 1;
        let g = ui.painter().layout_job(job);
        p.galley(pic.left_bottom() + Vec2::new(0.0, 48.0), g, ink.dim);
        let mut out = None;
        if exists {
            if resp.on_hover_text(&e.path).clicked() {
                out = Some(CardAction::Open(e.path.clone()));
            }
            let br = Rect::from_min_max(
                egui::pos2(rect.left() + 8.0, rect.bottom() - 32.0),
                rect.right_bottom() - Vec2::new(8.0, 6.0),
            );
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(br)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            if child
                .button("Open")
                .on_hover_text(format!("Open {}", e.name))
                .clicked()
            {
                out = Some(CardAction::Open(e.path.clone()));
            }
            if child
                .button("Export report")
                .on_hover_text("A PDF report of this project with all its saved studies")
                .clicked()
            {
                out = Some(CardAction::Report(e.path.clone()));
            }
        } else {
            let br = Rect::from_min_size(
                rect.right_bottom() - Vec2::new(78.0, 30.0),
                Vec2::new(70.0, 24.0),
            );
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(br));
            if child
                .button("Remove")
                .on_hover_text("Take it off this list")
                .clicked()
            {
                out = Some(CardAction::Remove(e.path.clone()));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{example, example_names};

    #[test]
    fn examples_list_has_drawn_and_model_parts() {
        let names = example_names();
        for want in ["Bracket with holes", "Flanged shaft", "Shelled box"] {
            assert!(
                names.iter().any(|n| n == want),
                "{want} missing from {names:?}"
            );
        }
        assert_eq!(
            names.len(),
            topo_core::Design::examples().len() + topo_cad::examples::NAMES.len()
        );
        // Each name opens its example; a model part comes with its model and built solid.
        for n in names {
            let d = example(n).unwrap_or_else(|| panic!("{n} does not open"));
            assert_eq!(&d.name, n);
        }
        let shaft = example("Flanged shaft").unwrap();
        assert!(shaft.cad.is_some() && shaft.solids.iter().any(|s| s.from_model));
        assert!(example("No such part").is_none());
    }

    #[test]
    fn listing_examples_builds_nothing() {
        // The home screen and the Examples menu list them every frame. A model rebuild takes
        // about 0.15 s, so a thousand listings far under that build nothing.
        let _ = example_names();
        let t = std::time::Instant::now();
        let mut count = 0;
        for _ in 0..1000 {
            count += example_names().len();
        }
        assert_eq!(count, 1000 * example_names().len());
        assert!(t.elapsed().as_secs_f64() < 0.01, "{:?}", t.elapsed());
        // The same list each time: worked out once.
        assert!(std::ptr::eq(example_names(), example_names()));
    }
}
