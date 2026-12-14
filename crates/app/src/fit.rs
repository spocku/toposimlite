//! Text that fits the room it is given: cut short with "…", the whole of it on hover.
use eframe::egui::{self, text::LayoutJob, Color32, FontId, Galley, Response, Ui};
use std::sync::Arc;

/// `text` on one line no wider than `width`, ending in "…" when cut. True when cut.
pub fn line(ui: &Ui, text: &str, font: FontId, colour: Color32, width: f32) -> (Arc<Galley>, bool) {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(8.0));
    let g = ui.painter().layout_job(job);
    let cut = g.elided;
    (g, cut)
}

/// A drop-down as wide as the room left on the row, its text cut short when it is too long,
/// with the whole text on hover.
pub fn combo<R>(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    shown: impl Into<String>,
    add: impl FnOnce(&mut Ui) -> R,
) -> Response {
    let shown = shown.into();
    let width = ui.available_width().max(72.0);
    let s = ui.spacing();
    let room = width - s.icon_width - s.icon_spacing - 2.0 * s.button_padding.x;
    let font = egui::TextStyle::Button.resolve(ui.style());
    let need = ui
        .painter()
        .layout_no_wrap(shown.clone(), font, Color32::WHITE)
        .size()
        .x;
    let r = ui
        .scope(|ui| {
            ui.set_max_width(width);
            egui::ComboBox::from_id_salt(id)
                .selected_text(shown.clone())
                .width(width)
                .truncate()
                .show_ui(ui, add)
                .response
        })
        .inner;
    if need > room {
        r.on_hover_text(shown)
    } else {
        r
    }
}
