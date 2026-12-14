//! The project's studies: every finished test, analysis or optimization is kept in the design's
//! history, with the numbers the solver gave, its curves and a picture of the view. The Report
//! tab lists them; ticked ones go into the PDF or HTML report.
use crate::{App, Tab};
use eframe::egui;
use std::sync::Arc;
use topo_core::cad::{Study, StudyCurve};
use topo_core::mesh::base64;
use topo_core::{Cell, Design, Problem, Quantity, Units};
use topo_report::project;
use topo_solver::optimize::{RunState, Snapshot};
use topo_solver::recover::recover;
use topo_tests::{Kind, Outcome, Value};

/// Kind of study, as the report shows it.
pub const TEST: &str = "Test";
pub const ANALYSIS: &str = "Analysis";
pub const OPTIMIZATION: &str = "Optimization";

/// Keeps a finished test's result in the design's history and returns its place there.
pub fn record(design: &mut Design, outcome: &Outcome, picture_png: Option<Vec<u8>>) -> usize {
    record_as(design, TEST, outcome, picture_png)
}

/// Keeps a finished test, analysis or optimization in the design's history, its values in the
/// design's units, and returns its place there.
pub fn record_as(
    design: &mut Design,
    kind: &str,
    outcome: &Outcome,
    picture_png: Option<Vec<u8>>,
) -> usize {
    let study = study_of(design.units, kind, outcome, picture_png);
    design.history.push(study);
    design.history.len() - 1
}

/// A value of the solver's output as text in `units`.
pub fn value_text(units: Units, v: &Value) -> String {
    match v {
        Value::Si(v, Quantity::Cycles) => format!("{v:.3e} cycles"),
        Value::Si(v, q) => units.text(*q, *v),
        Value::Text(t) => t.clone(),
    }
}

/// An axis label with its unit, as the curves are stored in shown units.
fn axis(units: Units, a: &topo_tests::Axis) -> (String, f64) {
    let (u, k) = units.unit(a.quantity);
    if u.is_empty() {
        (a.label.clone(), k)
    } else {
        (format!("{} ({u})", a.label), k)
    }
}

pub fn study_of(
    units: Units,
    kind: &str,
    outcome: &Outcome,
    picture_png: Option<Vec<u8>>,
) -> Study {
    let curves = outcome
        .curves
        .iter()
        .map(|c| {
            let ((x_label, kx), (y_label, ky)) = (axis(units, &c.x), axis(units, &c.y));
            StudyCurve {
                title: c.title.clone(),
                x_label,
                y_label,
                lines: c
                    .lines
                    .iter()
                    .map(|(name, pts)| {
                        let pts = pts.iter().map(|p| [p[0] / kx, p[1] / ky]).collect();
                        (name.clone(), pts)
                    })
                    .collect(),
                log: c.log,
            }
        })
        .collect();
    Study {
        kind: kind.to_string(),
        title: outcome.test.clone(),
        when: now(),
        inputs: vec![],
        rows: outcome
            .rows
            .iter()
            .map(|r| (r.label.clone(), value_text(units, &r.value)))
            .collect(),
        curves,
        warnings: outcome.warnings.clone(),
        assumptions: outcome.assumptions.clone(),
        valid: outcome.valid,
        picture_png: picture_png.map(|p| base64::encode(&p)),
    }
}

/// Today and the time of day, UTC, as `YYYY-MM-DD HH:MM UTC`.
fn now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (h, m) = ((secs / 3600) % 24, (secs / 60) % 60);
    format!("{} {h:02}:{m:02} UTC", crate::export::today())
}

/// Puts a picture on the newest study that equals `study` and has none yet.
pub fn attach_picture(design: &mut Design, study: &Study, png: &[u8]) -> bool {
    match design
        .history
        .iter_mut()
        .rev()
        .find(|s| s.picture_png.is_none() && *s == study)
    {
        Some(s) => {
            s.picture_png = Some(base64::encode(png));
            true
        }
        None => false,
    }
}

/// The outcome to keep from a test's end: none when it failed or was stopped.
pub fn finished(
    end: Option<&Result<Arc<Outcome>, String>>,
    cancelled: bool,
) -> Option<Arc<Outcome>> {
    match end {
        Some(Ok(o)) if !cancelled => Some(o.clone()),
        _ => None,
    }
}

/// Indices of the ticked studies; studies past the end of `ticks` are ticked.
pub fn ticked(ticks: &[bool], n: usize) -> Vec<usize> {
    (0..n)
        .filter(|&i| ticks.get(i).copied().unwrap_or(true))
        .collect()
}

/// Names of the part's features, for the report; suppressed ones say so.
pub fn features(d: &Design) -> Vec<String> {
    d.cad.as_ref().map_or(vec![], |m| {
        m.features
            .iter()
            .map(|n| {
                if n.suppressed {
                    format!("{} (suppressed)", n.name)
                } else {
                    n.name.clone()
                }
            })
            .collect()
    })
}

/// The HTML report of the ticked studies.
pub fn report_html(d: &Design, ticks: &[bool]) -> String {
    project::project_html(d, &features(d), &ticked(ticks, d.history.len()))
}

/// The PDF report of the ticked studies.
pub fn report_pdf(d: &Design, ticks: &[bool]) -> Result<Vec<u8>, String> {
    project::project_pdf(d, &features(d), &ticked(ticks, d.history.len()))
}

/// What the status line says when a report will hold no study, and why.
pub fn no_studies_note(d: &Design, ticks: &[bool]) -> Option<&'static str> {
    if d.history.is_empty() {
        Some("Making the report: no studies recorded yet, so it holds only the part.")
    } else if ticked(ticks, d.history.len()).is_empty() {
        Some("Making the report: no studies ticked, so it holds only the part.")
    } else {
        None
    }
}

/// Removes study `i` and its tick.
pub fn delete(d: &mut Design, ticks: &mut Vec<bool>, i: usize) {
    if i < d.history.len() {
        d.history.remove(i);
    }
    if i < ticks.len() {
        ticks.remove(i);
    }
}

/// What a test asked for, as the study's inputs.
pub fn test_inputs(
    test: &dyn topo_tests::Test,
    design: &Design,
    values: &topo_tests::Values,
    optimized: bool,
) -> Vec<(String, String)> {
    let u = design.units;
    let mut out = vec![(
        "Shape tested".to_string(),
        if optimized { "Optimized" } else { "As drawn" }.to_string(),
    )];
    out.push(("Material".into(), design.material.name.clone()));
    for p in test.params(design) {
        let v = values.get(p.key);
        let text = match &p.kind {
            // A zero that means "use the default" says so, in the test's own words.
            Kind::Number(_, _) if v == 0.0 && p.hint.contains(". 0 ") => {
                let meaning = p.hint.split(". 0 ").nth(1).unwrap_or_default();
                format!("0 ({meaning})")
            }
            Kind::Number(q, _) => value_text(u, &Value::Si(v, *q)),
            Kind::Choice(list) => list.get(v as usize).cloned().unwrap_or_default(),
            Kind::Switch => if v != 0.0 { "on" } else { "off" }.to_string(),
        };
        out.push((p.label.to_string(), text));
    }
    out
}

/// What an analysis or optimization run found, as rows straight from its last solution:
/// none when it failed or the user stopped it.
#[allow(clippy::too_many_arguments)]
pub fn run_outcome(
    analyze: bool,
    state: &RunState,
    cancelled: bool,
    problem: &Problem,
    snapshot: &Snapshot,
    depth_scale: f64,
    steps: &[(f64, f64)],
    yield_strength: Option<f64>,
) -> Option<Outcome> {
    let verdict = match state {
        RunState::Converged => "Converged".to_string(),
        RunState::Stopped if !cancelled && !analyze => {
            "Reached the step limit before converging".to_string()
        }
        RunState::Infeasible(m) if !analyze => format!("Limits not met: {m}"),
        _ => return None,
    };
    let mut o = Outcome::new(if analyze { ANALYSIS } else { OPTIMIZATION });
    // Cells shown as solid, as in the view.
    let kept = |e: usize| problem.active(e) && snapshot.density.get(e).is_none_or(|d| *d >= 0.5);
    let mut worst = 0.0f64;
    let cases = snapshot.displacement.len();
    for (c, u) in snapshot.displacement.iter().enumerate() {
        let f = recover(problem, u);
        let most = |v: &[f32]| {
            (0..v.len())
                .filter(|&e| kept(e))
                .fold(0.0f32, |m, e| m.max(v[e])) as f64
        };
        let (stress, moved) = (most(&f.von_mises), most(&f.displacement));
        worst = worst.max(stress);
        let tail = if cases > 1 {
            let name = problem
                .cases
                .get(c)
                .map_or(String::new(), |k| k.name.clone());
            format!(", {name}")
        } else {
            String::new()
        };
        o.row(
            format!("Max stress{tail}"),
            stress,
            Quantity::Stress,
            "von Mises, on cubes",
        );
        o.row(
            format!("Max displacement{tail}"),
            moved,
            Quantity::Length,
            "",
        );
    }
    match yield_strength {
        Some(y) if worst > 0.0 => o.row(
            "Min safety factor",
            y / worst,
            Quantity::Number,
            "yield strength over max stress",
        ),
        _ => o.text("Min safety factor", "no yield data", ""),
    }
    let part = problem.cells.iter().filter(|c| **c != Cell::Void).count() as f64;
    let full = part * problem.grid.h.powi(3) * depth_scale * problem.density;
    o.row("Mass", full * snapshot.volume, Quantity::Mass, "");
    if !analyze {
        o.text("Verdict", verdict.clone(), "");
        o.row("Steps", snapshot.iteration as f64, Quantity::Number, "");
        o.row(
            "Material kept",
            snapshot.volume * 100.0,
            Quantity::Number,
            "percent",
        );
        o.row(
            "Compliance",
            snapshot.compliance * depth_scale,
            Quantity::Energy,
            "lower is stiffer",
        );
        let mut c = topo_tests::Curve::new(
            "Convergence",
            ("Step", Quantity::Number),
            ("Compliance", Quantity::Energy),
        );
        c.lines.push((
            "Compliance".into(),
            steps
                .iter()
                .enumerate()
                .map(|(i, (comp, _))| [(i + 1) as f64, comp * depth_scale])
                .collect(),
        ));
        o.curves.push(c);
        if !matches!(state, RunState::Converged) {
            o.warnings.push(verdict);
        }
        o.valid = !matches!(state, RunState::Infeasible(_));
    }
    o.assumptions
        .push("Stress on cubes: peaks at corners, loads and supports are not exact.".into());
    Some(o)
}

/// What an analysis or optimization was asked to do, as the study's inputs.
pub fn run_inputs(design: &Design, problem: &Problem, analyze: bool) -> Vec<(String, String)> {
    let mut out = vec![
        ("Material".to_string(), design.material.name.clone()),
        ("Cells".to_string(), problem.grid.elements().to_string()),
        (
            "Load cases".to_string(),
            problem
                .cases
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
                .join(", "),
        ),
    ];
    if !analyze {
        out.push((
            "Material to keep".into(),
            format!("{:.0} %", design.optimize.volume_fraction * 100.0),
        ));
    }
    out
}

/// The region `view` (in points) of a window picture, scaled to [`PICTURE_WIDTH`] pixels wide,
/// as PNG.
pub fn picture(img: &egui::ColorImage, view: egui::Rect, ppp: f32) -> Vec<u8> {
    let crop = img.region(&view, Some(ppp));
    let (w, h) = (crop.width(), crop.height());
    if w == 0 || h == 0 {
        return vec![];
    }
    let nw = PICTURE_WIDTH;
    let nh = ((h * nw) as f64 / w as f64).round().max(1.0) as usize;
    let src = crop.pixels();
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1).min(h));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1).min(w));
            // The average of the pixels under this one (one pixel when enlarging).
            let mut sum = [0u32; 4];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let p = src[yy * w + xx].to_srgba_unmultiplied();
                    for k in 0..4 {
                        sum[k] += p[k] as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            out.extend(sum.iter().map(|s| (s / n) as u8));
        }
    }
    let mut png = vec![];
    {
        let mut e = png::Encoder::new(&mut png, nw as u32, nh as u32);
        e.set_color(png::ColorType::Rgba);
        if let Ok(mut wr) = e.write_header() {
            let _ = wr.write_image_data(&out);
        }
    }
    png
}

pub const PICTURE_WIDTH: usize = 800;

/// A finished run on its way into the history, or a picture for a study kept already.
pub enum Mail {
    Done {
        kind: &'static str,
        outcome: Box<Outcome>,
        inputs: Vec<(String, String)>,
        revision: u64,
        tab: Tab,
    },
    Picture(Box<Study>, Vec<u8>),
}

/// A study waiting for its picture, and frames left before taking it.
pub struct Due {
    pub study: Study,
    pub tab: Tab,
    pub frames: u32,
}

impl App {
    /// Keeps a finished test (not a stopped or failed one) in the history.
    pub(crate) fn record_test(
        &mut self,
        outcome: &Outcome,
        inputs: Vec<(String, String)>,
        revision: u64,
    ) {
        let _ = self.studies.0.send(Mail::Done {
            kind: TEST,
            outcome: Box::new(outcome.clone()),
            inputs,
            revision,
            tab: Tab::Tests,
        });
    }

    /// Sums up a finished analysis or optimization on another thread, then keeps it.
    pub(crate) fn record_run(&mut self, ctx: Option<&egui::Context>) {
        let Some(r) = &self.run else { return };
        let Some(snapshot) = r.handle.latest() else {
            return;
        };
        let (state, cancelled, analyze) = (r.handle.state(), r.cancelled, r.analyze);
        if state == RunState::Running {
            return;
        }
        let (problem, depth, steps) = (r.problem.clone(), r.depth_scale, r.handle.history());
        let yield_strength = self
            .doc
            .design
            .material
            .yield_strength
            .as_ref()
            .map(|y| y.value);
        let inputs = run_inputs(&self.doc.design, &problem, analyze);
        let (mail, revision, wake) = (self.studies.0.clone(), self.doc.revision, ctx.cloned());
        std::thread::spawn(move || {
            let o = run_outcome(
                analyze,
                &state,
                cancelled,
                &problem,
                &snapshot,
                depth,
                &steps,
                yield_strength,
            );
            if let Some(outcome) = o {
                let _ = mail.send(Mail::Done {
                    kind: if analyze { ANALYSIS } else { OPTIMIZATION },
                    outcome: Box::new(outcome),
                    inputs,
                    revision,
                    tab: Tab::Model,
                });
                if let Some(w) = wake {
                    w.request_repaint();
                }
            }
        });
    }

    /// Puts arriving studies and pictures into the history; takes a due picture of the view.
    pub(crate) fn follow_history(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.studies.1.try_recv() {
            match m {
                Mail::Done {
                    kind,
                    outcome,
                    inputs,
                    revision,
                    tab,
                } => {
                    let i = if kind == TEST {
                        record(&mut self.doc.design, &outcome, None)
                    } else {
                        record_as(&mut self.doc.design, kind, &outcome, None)
                    };
                    self.doc.design.history[i].inputs = inputs;
                    let title = self.doc.design.history[i].title.clone();
                    self.say(
                        crate::Level::Info,
                        format!("{title}: kept in the project's studies (Report tab)."),
                    );
                    // A picture only of the result as it is shown, for the design it answers.
                    if revision == self.doc.revision {
                        self.picture_due.push_back(Due {
                            study: self.doc.design.history[i].clone(),
                            tab,
                            frames: 4,
                        });
                    }
                }
                Mail::Picture(study, png) => {
                    attach_picture(&mut self.doc.design, &study, &png);
                }
            }
        }
        let current = self.scene_is_current();
        // One at a time, oldest first; each waits for its own frames.
        let Some(due) = self.picture_due.front_mut() else {
            return;
        };
        let shown = self.space == crate::shell::Space::Part
            && self.tab == due.tab
            && self.view_rect.is_positive();
        if !shown {
            // Its result is no longer on screen: it stays without a picture.
            self.picture_due.pop_front();
            ctx.request_repaint();
            return;
        }
        if due.frames > 0 {
            // Wait for the view to show the finished result.
            if current || due.frames > 1 {
                due.frames -= 1;
            }
            ctx.request_repaint();
            return;
        }
        let study = Box::new(self.picture_due.pop_front().unwrap().study);
        let (view, ppp, mail, wake) = (
            self.view_rect,
            ctx.pixels_per_point(),
            self.studies.0.clone(),
            ctx.clone(),
        );
        self.bare_view = 3;
        let shot = egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
            let png = picture(&img, view, ppp);
            if !png.is_empty() {
                let _ = mail.send(Mail::Picture(study, png));
                wake.request_repaint();
            }
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(shot));
    }

    /// The Report tab: the project's studies, ticked ones going into the report.
    pub(crate) fn report_panel(&mut self, ui: &mut egui::Ui) {
        self.title_text(ui, "Studies");
        let n = self.doc.design.history.len();
        self.report_ticks
            .resize(n.max(self.report_ticks.len()), true);
        self.report_ticks.truncate(n);
        if n == 0 {
            self.dim_text(
                ui,
                "Each finished test, analysis or optimization is kept here. Tick the ones to put in the report.",
            );
        }
        let dim = crate::theme::color(&self.theme().text_dim);
        let danger = crate::theme::color(&self.theme().danger);
        for i in 0..n {
            let s = &self.doc.design.history[i];
            let (title, sub, valid) = (
                s.title.clone(),
                format!("{} \u{b7} {}", s.kind, s.when),
                s.valid,
            );
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.report_ticks[i], "")
                    .on_hover_text("Put this study in the report");
                let r = ui.selectable_label(self.report_pick == Some(i), &title);
                if r.clicked() {
                    self.report_pick = if self.report_pick == Some(i) {
                        None
                    } else {
                        Some(i)
                    };
                }
            });
            ui.horizontal(|ui| {
                ui.add_space(26.0);
                ui.label(egui::RichText::new(sub).small().color(dim));
                if !valid {
                    ui.label(egui::RichText::new("not valid").small().color(danger));
                }
            });
        }
        if self.report_pick.is_some_and(|p| p >= n) {
            self.report_pick = None;
        }
        ui.add_space(6.0);
        let picked = ticked(&self.report_ticks, n).len();
        ui.horizontal_wrapped(|ui| {
            let tip = format!("A report of the part and the {picked} ticked studies");
            if ui
                .button("Export PDF\u{2026}")
                .on_hover_text(&tip)
                .clicked()
            {
                self.export_studies(ui.ctx(), true);
            }
            if ui
                .button("Export HTML\u{2026}")
                .on_hover_text(&tip)
                .clicked()
            {
                self.export_studies(ui.ctx(), false);
            }
            let r = ui
                .add_enabled(
                    self.report_pick.is_some(),
                    egui::Button::new("Delete study"),
                )
                .on_hover_text("Take the selected study out of the project, after asking")
                .on_disabled_hover_text("Click a study's name to select it first");
            if r.clicked() {
                self.ask_delete_study();
            }
        });
        self.delete_prompt(ui);
        ui.separator();
    }

    /// Asks before taking the selected study out; the Report tab shows the question.
    pub(crate) fn ask_delete_study(&mut self) {
        if let Some(i) = self
            .report_pick
            .filter(|&i| i < self.doc.design.history.len())
        {
            self.delete_asked = Some(i);
            self.delete_focus = true;
            if self.ribbon != crate::shell::Ribbon::Report {
                self.set_ribbon(crate::shell::Ribbon::Report);
            }
        }
    }

    /// "Delete <title>? Delete / Cancel". Cancel has the keyboard first; Tab reaches Delete,
    /// Esc cancels.
    fn delete_prompt(&mut self, ui: &mut egui::Ui) {
        let Some(i) = self.delete_asked else { return };
        let Some(title) = self.doc.design.history.get(i).map(|s| s.title.clone()) else {
            self.delete_asked = None;
            return;
        };
        let fresh = std::mem::take(&mut self.delete_focus);
        let mut answer = None;
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.label(format!("Delete {title}? It cannot be undone."));
            ui.horizontal(|ui| {
                if ui.button("Delete").clicked() {
                    answer = Some(true);
                }
                let cancel = ui.button("Cancel");
                if fresh {
                    cancel.request_focus();
                }
                if cancel.clicked() || ui.input(|k| k.key_pressed(egui::Key::Escape)) {
                    answer = Some(false);
                }
            });
        });
        match answer {
            Some(true) => {
                delete(&mut self.doc.design, &mut self.report_ticks, i);
                self.report_pick = None;
                self.delete_asked = None;
                self.say(crate::Level::Info, format!("Deleted the study {title}."));
            }
            Some(false) => self.delete_asked = None,
            None => {}
        }
    }

    /// The project report of the ticked studies, as PDF or HTML.
    pub(crate) fn export_studies(&mut self, ctx: &egui::Context, pdf: bool) {
        let (what, ext) = if pdf {
            ("Report (PDF)", "pdf")
        } else {
            ("Report (HTML)", "html")
        };
        let Some(path) = self.pick_file(what, ext) else {
            return;
        };
        let (d, ticks) = (self.doc.design.clone(), self.report_ticks.clone());
        match no_studies_note(&d, &ticks) {
            Some(note) => self.say(crate::Level::Warn, note),
            None => self.say(crate::Level::Info, "Making the report..."),
        }
        self.write_file_later(ctx, path, move || {
            if pdf {
                report_pdf(&d, &ticks)
            } else {
                Ok(report_html(&d, &ticks).into_bytes())
            }
        });
    }

    /// The report of a saved project with all its studies, from its library card.
    pub(crate) fn export_project_report(&mut self, ctx: &egui::Context, project: &str) {
        let text = match std::fs::read_to_string(project) {
            Ok(t) => t,
            Err(e) => {
                self.say(crate::Level::Bad, format!("Cannot open: {e}"));
                return;
            }
        };
        let d = match Design::from_json(&text) {
            Ok(d) => d,
            Err(e) => {
                self.say(crate::Level::Bad, e.to_string());
                return;
            }
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Report (PDF)", &["pdf"])
            .set_file_name(format!("{}.pdf", crate::file_name(&d.name)))
            .save_file()
        else {
            return;
        };
        match no_studies_note(&d, &[]) {
            Some(note) => self.say(crate::Level::Warn, note),
            None => self.say(crate::Level::Info, "Making the report..."),
        }
        self.write_file_later(ctx, path, move || report_pdf(&d, &[]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Doc;
    use topo_tests::Curve;

    fn tension() -> Outcome {
        let mut o = Outcome::new("Tension");
        o.row("Peak force", 1234.0, Quantity::Force, "from the solver");
        o.text("Breaks at", "the neck", "");
        let mut c = Curve::new(
            "Force against stretch",
            ("Stretch", Quantity::Length),
            ("Force", Quantity::Force),
        );
        c.lines
            .push(("Part".into(), vec![[0.0, 0.0], [0.001, 1000.0]]));
        o.curves.push(c);
        o.warnings.push("Coarse mesh".into());
        o.assumptions.push("Linear until yield".into());
        o
    }

    #[test]
    fn a_log_curve_stays_log_in_its_study() {
        let mut o = tension();
        o.curves[0].log = [true, true];
        let s = study_of(Units::SiMm, TEST, &o, None);
        assert_eq!(s.curves[0].log, [true, true]);
        let s = study_of(Units::SiMm, TEST, &tension(), None);
        assert_eq!(s.curves[0].log, [false, false]);
    }

    #[test]
    fn exporting_with_no_studies_says_so() {
        let mut d = Design::empty();
        assert!(no_studies_note(&d, &[])
            .unwrap()
            .contains("no studies recorded"));
        record(&mut d, &tension(), None);
        assert_eq!(no_studies_note(&d, &[true]), None);
        assert!(no_studies_note(&d, &[false])
            .unwrap()
            .contains("no studies ticked"));
    }

    #[test]
    fn finishing_a_test_records_one_study() {
        let mut d = Design::empty();
        d.units = Units::SiMm;
        let o = tension();
        let i = record(&mut d, &o, Some(vec![1, 2, 3]));
        assert_eq!((i, d.history.len()), (0, 1));
        let s = &d.history[0];
        assert_eq!((s.kind.as_str(), s.title.as_str()), (TEST, "Tension"));
        assert!(!s.when.is_empty());
        // Every row comes from the outcome, in the design's units.
        assert_eq!(
            s.rows,
            vec![
                (
                    "Peak force".to_string(),
                    Units::SiMm.text(Quantity::Force, 1234.0)
                ),
                ("Breaks at".to_string(), "the neck".to_string()),
            ]
        );
        let c = &s.curves[0];
        assert_eq!(c.title, "Force against stretch");
        assert_eq!(
            (c.x_label.as_str(), c.y_label.as_str()),
            ("Stretch (mm)", "Force (N)")
        );
        assert_eq!(c.lines[0].0, "Part");
        assert!((c.lines[0].1[1][0] - 1.0).abs() < 1e-9);
        assert!((c.lines[0].1[1][1] - 1000.0).abs() < 1e-9);
        assert_eq!(s.warnings, vec!["Coarse mesh".to_string()]);
        assert_eq!(s.assumptions, vec!["Linear until yield".to_string()]);
        assert!(s.valid);
        assert_eq!(s.picture_png, Some(base64::encode(&[1, 2, 3])));

        // Only a finished, successful run is kept; a stopped or failed one leaves nothing.
        let ok: Result<Arc<Outcome>, String> = Ok(Arc::new(o));
        let failed: Result<Arc<Outcome>, String> = Err("no supports".into());
        assert!(finished(Some(&ok), false).is_some());
        assert!(finished(Some(&ok), true).is_none());
        assert!(finished(Some(&failed), false).is_none());
        assert!(finished(None, false).is_none());

        // Keeping a study neither clears the results (the revision stays) nor is undone.
        let mut doc = Doc::new(Design::empty());
        let before = doc.design.clone();
        doc.design.size[0] *= 2.0;
        doc.commit(before, true);
        let revision = doc.revision;
        let before = doc.design.clone();
        record(&mut doc.design, &tension(), None);
        doc.commit(before, true);
        assert_eq!(doc.revision, revision);
        assert!(doc.dirty());
        doc.undo();
        assert_eq!(doc.design.history.len(), 1, "undo keeps the study");
        assert_eq!(doc.design.size[0], Design::empty().size[0]);
        doc.redo();
        assert_eq!(doc.design.history.len(), 1);
    }

    #[test]
    fn report_export_uses_checked_studies_only() {
        let mut d = Design::empty();
        for name in ["Alpha pull", "Beta bend", "Gamma twist"] {
            record(&mut d, &Outcome::new(name), None);
        }
        let mut ticks = vec![true, false, true];
        assert_eq!(ticked(&ticks, 3), vec![0, 2]);
        // A study newer than the list is ticked.
        assert_eq!(ticked(&[false], 3), vec![1, 2]);
        let html = report_html(&d, &ticks);
        assert!(html.contains("Alpha pull") && html.contains("Gamma twist"));
        assert!(!html.contains("Beta bend"));
        delete(&mut d, &mut ticks, 0);
        assert_eq!(d.history.len(), 2);
        assert_eq!(ticks, vec![false, true]);
        let html = report_html(&d, &ticks);
        assert!(html.contains("Gamma twist"));
        assert!(!html.contains("Alpha pull") && !html.contains("Beta bend"));
    }
}
