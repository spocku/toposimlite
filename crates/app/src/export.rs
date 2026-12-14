//! Exports beside STL: an OBJ mesh, a table of numbers (CSV) and a one-page HTML report with a
//! picture of the window. The report prints to PDF from any browser.
use crate::{file_name, state, App, Level};
use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;
use topo_core::Quantity;
use topo_report::drawing::TitleBlock;
use topo_solver::optimize::RunState;

/// Rows of a report section: label, value, note.
pub type Rows = Vec<(String, String, String)>;

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Standard base64, for putting the picture inside the page.
pub fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn png_of(img: &egui::ColorImage) -> Vec<u8> {
    let mut png = vec![];
    {
        let mut e = png::Encoder::new(&mut png, img.width() as u32, img.height() as u32);
        e.set_color(png::ColorType::Rgba);
        if let Ok(mut w) = e.write_header() {
            let _ = w.write_image_data(img.as_raw());
        }
    }
    png
}

/// Today's date as YYYY-MM-DD (UTC), for title blocks.
pub fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 86_400) as i64;
    // Civil date from days since 1970 (the algorithm by H. Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}")
}

/// A self-contained page: title, sections of rows, notes, and an optional PNG picture.
pub fn report_html(
    title: &str,
    sections: &[(String, Rows)],
    notes: &[String],
    picture: Option<&[u8]>,
) -> String {
    let mut h = String::new();
    h.push_str("<!doctype html><html><head><meta charset=\"utf-8\"><title>");
    h.push_str(&escape(title));
    h.push_str("</title><style>body{font-family:system-ui,sans-serif;max-width:900px;margin:2em auto;color:#111}\
        h1{font-size:1.6em}h2{font-size:1.15em;margin-top:1.6em;border-bottom:1px solid #ccc}\
        table{border-collapse:collapse;width:100%}td{padding:3px 8px;border-bottom:1px solid #eee;vertical-align:top}\
        td.v{font-variant-numeric:tabular-nums;white-space:nowrap}td.n{color:#555;font-size:.9em}\
        img{max-width:100%;border:1px solid #ccc}.note{color:#844;}</style></head><body>");
    h.push_str(&format!("<h1>{}</h1>", escape(title)));
    h.push_str(&format!(
        "<p>Made with toposimlite {}. These are estimates for study, not certification.</p>",
        env!("CARGO_PKG_VERSION")
    ));
    if let Some(png) = picture {
        h.push_str(&format!("<p><img alt=\"The app at the time of the report\" src=\"data:image/png;base64,{}\"></p>", base64(png)));
    }
    for (name, rows) in sections {
        h.push_str(&format!("<h2>{}</h2><table>", escape(name)));
        for (l, v, n) in rows {
            h.push_str(&format!(
                "<tr><td>{}</td><td class=\"v\">{}</td><td class=\"n\">{}</td></tr>",
                escape(l),
                escape(v),
                escape(n)
            ));
        }
        h.push_str("</table>");
    }
    if !notes.is_empty() {
        h.push_str("<h2>Warnings and assumptions</h2><ul>");
        for n in notes {
            h.push_str(&format!("<li class=\"note\">{}</li>", escape(n)));
        }
        h.push_str("</ul>");
    }
    h.push_str("</body></html>");
    h
}

impl App {
    fn pick(&self, what: &str, ext: &str) -> Option<PathBuf> {
        rfd::FileDialog::new()
            .add_filter(what, &[ext])
            .set_file_name(format!("{}.{ext}", file_name(&self.doc.design.name)))
            .save_file()
    }

    pub(crate) fn pick_file(&self, what: &str, ext: &str) -> Option<PathBuf> {
        self.pick(what, ext)
    }

    pub(crate) fn write_file_later(
        &self,
        ctx: &egui::Context,
        path: PathBuf,
        make: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
    ) {
        self.write_later(ctx, path, make)
    }

    fn write_later(
        &self,
        ctx: &egui::Context,
        path: PathBuf,
        make: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
    ) {
        let (mail, ctx) = (self.mail.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let m = match make().and_then(|b| state::write_safely(&path, &b)) {
                Ok(()) => (Level::Good, format!("Saved {}", path.display())),
                Err(e) => (Level::Bad, format!("Not saved. {e}")),
            };
            let _ = mail.send(m);
            ctx.request_repaint();
        });
    }

    pub fn export_obj(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pick("OBJ mesh", "obj") else {
            return;
        };
        let surface = self.scene.surface.clone();
        self.write_later(ctx, path, move || match surface.check().problem() {
            Some(p) => Err(p),
            None => Ok(surface.obj().into_bytes()),
        });
    }

    /// The last test's numbers when the Tests tab shows one, otherwise the run's history.
    pub fn export_csv(&mut self, ctx: &egui::Context) {
        let units = self.doc.design.units;
        let text = match (self.bench.outcome(), &self.run) {
            (Some(o), _) if self.tab == crate::Tab::Tests || self.run.is_none() => o.csv(units),
            (_, Some(r)) => {
                let (u, k) = units.unit(Quantity::Energy);
                let mut t = format!("Step,Compliance ({u}),Material share\n");
                for (i, (c, v)) in r.handle.history().iter().enumerate() {
                    t.push_str(&format!("{},{},{}\n", i + 1, c / k, v));
                }
                t
            }
            _ => {
                self.say(
                    Level::Warn,
                    "Nothing to export yet: analyze, optimize or run a test first.",
                );
                return;
            }
        };
        let Some(path) = self.pick("Table (CSV)", "csv") else {
            return;
        };
        self.write_later(ctx, path, move || Ok(text.into_bytes()));
    }

    /// Everything known now, as sections of rows.
    fn report_sections(&self) -> (Vec<(String, Rows)>, Vec<String>) {
        let d = &self.doc.design;
        let u = d.units;
        let m = &d.material;
        let row = |l: &str, v: String, n: &str| (l.to_string(), v, n.to_string());
        let mut sections = vec![];
        let mut notes = vec![];
        sections.push((
            "Part".to_string(),
            vec![
                row(
                    "Size",
                    format!(
                        "{} x {} x {}",
                        u.text(Quantity::Length, d.size[0]),
                        u.text(Quantity::Length, d.size[1]),
                        u.text(Quantity::Length, d.size[2])
                    ),
                    if d.two_d { "2D plate" } else { "3D solid" },
                ),
                row("Shapes", d.shapes.len().to_string(), ""),
                row(
                    "Imported parts",
                    d.solids.len().to_string(),
                    &d.solids
                        .iter()
                        .map(|s| s.part.name.clone())
                        .collect::<Vec<_>>()
                        .join(", "),
                ),
                row("Supports", d.supports.len().to_string(), ""),
                row("Loads", d.loads.len().to_string(), ""),
            ],
        ));
        let mut mat = vec![
            row("Material", m.name.clone(), ""),
            row(
                "Young's modulus",
                u.text(Quantity::Stress, m.youngs.value),
                &m.youngs.source,
            ),
            row(
                "Density",
                format!("{} kg/m3", m.density.value),
                &m.density.source,
            ),
        ];
        if let Some(y) = &m.yield_strength {
            mat.push(row(
                "Yield strength",
                u.text(Quantity::Stress, y.value),
                &y.source,
            ));
        }
        if let Some(w) = &m.warning {
            notes.push(w.clone());
        }
        sections.push(("Material".to_string(), mat));
        if let Some(r) = &self.run {
            if let Some(s) = r.handle.latest() {
                let state = match r.handle.state() {
                    RunState::Running => "still running".to_string(),
                    RunState::Converged => "converged".to_string(),
                    RunState::Stopped => "stopped before converging".to_string(),
                    RunState::Infeasible(m) | RunState::Failed(m) => m,
                };
                let mut rows = vec![
                    row(
                        "Kind",
                        if r.analyze {
                            "analysis"
                        } else {
                            "optimization"
                        }
                        .into(),
                        "",
                    ),
                    row("Ended", state, ""),
                    row("Steps", s.iteration.to_string(), ""),
                    row("Material kept", format!("{:.1} %", 100.0 * s.volume), ""),
                    row(
                        "Compliance",
                        u.text(Quantity::Energy, s.compliance),
                        "lower is stiffer",
                    ),
                ];
                if let Some(t) = &self.scene.totals {
                    rows.push(row(
                        "Peak stress",
                        u.text(Quantity::Stress, t.von_mises),
                        "on cubes: preliminary",
                    ));
                }
                for l in &s.limits {
                    rows.push(row(
                        &format!("Limit: {}", l.kind.name()),
                        format!("{:.3} of {:.3}", l.value, l.limit),
                        if l.met { "kept" } else { "missed" },
                    ));
                }
                sections.push(("Last run".to_string(), rows));
            }
        }
        if let Some(v) = self.verified() {
            let mut rows = vec![row("Elements", v.part.model.tets.len().to_string(), "")];
            for (i, c) in v.cases.iter().enumerate() {
                rows.push(row(
                    &format!("Peak stress, case {}", i + 1),
                    u.text(Quantity::Stress, c.peak),
                    "smooth final shape",
                ));
            }
            notes.extend(v.warnings.iter().cloned());
            sections.push(("Final shape".to_string(), rows));
        }
        if let Some(o) = self.bench.outcome() {
            let rows = o
                .rows
                .iter()
                .map(|r| {
                    let v = match &r.value {
                        topo_tests::Value::Si(v, Quantity::Cycles) => format!("{v:.3e} cycles"),
                        topo_tests::Value::Si(v, q) => u.text(*q, *v),
                        topo_tests::Value::Text(t) => t.clone(),
                    };
                    (r.label.clone(), v, r.note.clone())
                })
                .collect();
            if !o.valid {
                notes.push(format!("{}: NOT VALID, do not use these numbers.", o.test));
            }
            notes.extend(o.warnings.iter().map(|w| format!("{}: {w}", o.test)));
            notes.extend(
                o.assumptions
                    .iter()
                    .map(|a| format!("{} assumes: {a}", o.test)),
            );
            sections.push((format!("Test: {}", o.test), rows));
        }
        (sections, notes)
    }

    pub fn title_block_for_walk(&self) -> TitleBlock {
        self.title_block()
    }

    /// What the title block of a drawing says.
    fn title_block(&self) -> TitleBlock {
        let d = &self.doc.design;
        TitleBlock {
            title: d.name.clone(),
            material: d.material.name.clone(),
            number: file_name(&d.name).to_uppercase(),
            date: today(),
            created_by: format!("toposimlite {}", env!("CARGO_PKG_VERSION")),
            owner: "-".into(),
        }
    }

    /// The outline of the shown solid cut at mid-depth, as DXF in millimetres.
    pub fn export_dxf(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pick("DXF outline", "dxf") else {
            return;
        };
        let surface = self.scene.surface.clone();
        let at = self.doc.design.size[2] / 2.0;
        self.write_later(ctx, path, move || {
            let lines = topo_report::dxf::slice(&surface.points, &surface.triangles, 2, at);
            if lines.is_empty() {
                return Err("The solid does not reach the middle of the depth.".into());
            }
            Ok(topo_report::dxf::dxf(&lines).into_bytes())
        });
        self.say(
            Level::Info,
            "Cutting the solid at mid-depth for the DXF outline...",
        );
    }

    /// A drawing sheet of the shown solid (ISO 128, first-angle), as SVG.
    pub fn export_drawing(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pick("Drawing (SVG)", "svg") else {
            return;
        };
        let surface = self.scene.surface.clone();
        let info = self.title_block();
        self.write_later(ctx, path, move || {
            let d = topo_report::drawing::drawing(&surface.points, &surface.triangles, &info);
            Ok(d.svg.into_bytes())
        });
        self.say(Level::Info, "Drawing the views...");
    }

    /// The report as a PDF with the picture and, when there is a solid, its drawing sheet.
    pub fn export_pdf(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pick("Report (PDF)", "pdf") else {
            return;
        };
        self.pdf_to(ctx, path);
    }

    pub fn pdf_to(&mut self, ctx: &egui::Context, path: PathBuf) {
        let (sections, notes) = self.report_sections();
        let title = format!("toposimlite report: {}", self.doc.design.name);
        let surface =
            (!self.scene.indices.is_empty() && !self.stale()).then(|| self.scene.surface.clone());
        let info = self.title_block();
        let (mail, wake) = (self.mail.0.clone(), ctx.clone());
        let shot = egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
            let png = png_of(&img);
            // Typesetting takes a moment; the window carries on meanwhile.
            std::thread::spawn(move || {
                let drawing = surface
                    .filter(|s| !s.triangles.is_empty())
                    .map(|s| topo_report::drawing::drawing(&s.points, &s.triangles, &info));
                let r = topo_report::pdf::Report {
                    title: &title,
                    version: env!("CARGO_PKG_VERSION"),
                    sections: &sections,
                    notes: &notes,
                    picture: (!png.is_empty()).then_some(&png[..]),
                    drawing: drawing.as_ref().map(|d| (d.svg.as_str(), d.sheet)),
                };
                let m = match topo_report::pdf::report_pdf(&r)
                    .and_then(|b| state::write_safely(&path, &b))
                {
                    Ok(()) => (Level::Good, format!("Saved {}", path.display())),
                    Err(e) => (Level::Bad, format!("Not saved. {e}")),
                };
                let _ = mail.send(m);
                wake.request_repaint();
            });
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(shot));
        self.say(Level::Info, "Making the PDF report...");
    }

    /// Asks for a picture of the window; the page is written when it arrives.
    pub fn export_report(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pick("Report (HTML)", "html") else {
            return;
        };
        self.report_to(ctx, path);
    }

    /// Writes the report to `path` once the window's picture arrives.
    pub fn report_to(&mut self, ctx: &egui::Context, path: PathBuf) {
        let (sections, notes) = self.report_sections();
        let title = format!("toposimlite report: {}", self.doc.design.name);
        let (mail, wake) = (self.mail.0.clone(), ctx.clone());
        let shot = egui::ScreenshotCallback::new(move |img: Arc<egui::ColorImage>| {
            let png = png_of(&img);
            let page = report_html(
                &title,
                &sections,
                &notes,
                (!png.is_empty()).then_some(&png[..]),
            );
            let m = match state::write_safely(&path, page.as_bytes()) {
                Ok(()) => (Level::Good, format!("Saved {}", path.display())),
                Err(e) => (Level::Bad, format!("Not saved. {e}")),
            };
            let _ = mail.send(m);
            wake.request_repaint();
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(shot));
        self.say(Level::Info, "Making the report...");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn today_is_a_plain_date() {
        let t = today();
        assert_eq!(t.len(), 10);
        assert!(t.starts_with("20") && &t[4..5] == "-" && &t[7..8] == "-");
        let m: u32 = t[5..7].parse().unwrap();
        let d: u32 = t[8..10].parse().unwrap();
        assert!((1..=12).contains(&m) && (1..=31).contains(&d));
    }

    #[test]
    fn base64_matches_the_standard_examples() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn report_escapes_text_and_embeds_the_picture() {
        let page = report_html(
            "A <b> & c",
            &[(
                "Part".into(),
                vec![("Size".into(), "1 < 2".into(), String::new())],
            )],
            &["watch out".into()],
            Some(b"png"),
        );
        assert!(page.contains("A &lt;b&gt; &amp; c"));
        assert!(page.contains("1 &lt; 2"));
        assert!(page.contains("data:image/png;base64,cG5n"));
        assert!(page.contains("watch out"));
    }
}
