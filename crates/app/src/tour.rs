//! A short guided tour. It sits in a corner, never blocks the app, and can be replayed from
//! Help or with F11.
use crate::theme::color;
use crate::{App, Tab};
use eframe::egui::{self, RichText};

pub struct Step {
    pub title: &'static str,
    pub text: &'static str,
    /// The tab the step talks about.
    pub tab: Tab,
}

pub const STEPS: &[Step] = &[
    Step {
        title: "1. Draw",
        text: "Under Optimize, Design space (F1) is the drawing of the part: pick Rectangle, Circle, Polygon or Brush and draw. Solid may be removed by the optimizer, Must stay may not, Hole is empty. Design space in the Feature tree sets the box it lives in.",
        tab: Tab::Sketch,
    },
    Step {
        title: "2. Material",
        text: "Click Material in the Feature tree to choose one. Values and sources shows where every number comes from. Missing data switches off the tests that need it.",
        tab: Tab::Sketch,
    },
    Step {
        title: "3. Supports and loads",
        text: "Simulation has Fixture, Force, Pressure, Gravity and more; each opens its Properties on the left, with OK and Cancel. In Design space, Support and Load draw them by clicking or dragging. A part needs enough fixtures so it cannot move or spin.",
        tab: Tab::Sketch,
    },
    Step {
        title: "4. Analyze",
        text: "Press Analyze (F5). The view colours the part by stress, blue to red; the plot menu above the view switches to Load paths, Displacement and more. Stress on cubes is marked PRELIMINARY.",
        tab: Tab::Model,
    },
    Step {
        title: "5. Optimize",
        text: "Press Optimize (F6) to remove material that carries little load. Optimization settings in the Feature tree choose Stiffest or Lightest, a stress limit, Bone-like infill or printing without supports.",
        tab: Tab::Model,
    },
    Step {
        title: "6. Verify",
        text: "Press Verify (F4): the result is smoothed and analysed again on a mesh that follows its surface. These stresses are not preliminary; sharp inside corners are flagged.",
        tab: Tab::Model,
    },
    Step {
        title: "7. Test",
        text: "Open the Tests tab (F3): tension, compression, hanging, spinning, buckling, fatigue, cracks, drops, Charpy, Izod and pulling to failure, on the part as drawn or as optimized. Read the yellow warnings.",
        tab: Tab::Tests,
    },
    Step {
        title: "8. Save and share",
        text: "File saves the project. The Drawing tab exports a drawing sheet, DXF, STL and OBJ; the Report tab a PDF or HTML report and the numbers as CSV.",
        tab: Tab::Model,
    },
    Step {
        title: "9. Make it yours",
        text: "View, Theme picks a theme; View, Results colours picks blue-to-red or banded. Ctrl+L and Ctrl+K hide the side panels; drag their edges to resize. Your own themes go in %APPDATA%\\toposimlite\\themes and update while the app runs.",
        tab: Tab::Model,
    },
];

impl App {
    pub fn tour_window(&mut self, ctx: &egui::Context) {
        let Some(i) = self.tour else { return };
        let step = &STEPS[i.min(STEPS.len() - 1)];
        let t = self.theme().clone();
        let mut open = true;
        let mut next = None;
        egui::Window::new("Show me around")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(360.0)
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -70.0))
            .show(ctx, |ui| {
                ui.label(RichText::new(step.title).color(color(&t.heading)).strong());
                ui.label(step.text);
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.add_enabled(i > 0, egui::Button::new("Back")).clicked() {
                        next = Some(Some(i - 1));
                    }
                    let last = i + 1 == STEPS.len();
                    if ui.button(if last { "Done" } else { "Next" }).clicked() {
                        next = Some(if last { None } else { Some(i + 1) });
                    }
                    ui.label(
                        RichText::new(format!("{} of {}", i + 1, STEPS.len()))
                            .color(color(&t.text_dim)),
                    );
                });
            });
        if let Some(n) = next {
            self.tour = n;
            if let Some(k) = n {
                self.show_tab(STEPS[k].tab);
            }
        }
        if !open {
            self.tour = None;
        }
        if self.tour.is_none() && !self.toured {
            self.toured = true;
            self.save_settings();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_name_their_keys_and_count_up() {
        for (i, s) in STEPS.iter().enumerate() {
            assert!(s.title.starts_with(&format!("{}.", i + 1)), "{}", s.title);
            assert!(!s.text.is_empty());
        }
    }
}
