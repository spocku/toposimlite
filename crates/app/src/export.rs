//! Exports beside STL: an OBJ mesh, a table of numbers (CSV) and a one-page HTML report with a
//! picture of the window. The report prints to PDF from any browser.
use crate::{file_name, state, App, Level};
use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;
use topo_core::Quantity;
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
            let mut png = vec![];
            {
                let mut e = png::Encoder::new(&mut png, img.width() as u32, img.height() as u32);
                e.set_color(png::ColorType::Rgba);
                if let Ok(mut w) = e.write_header() {
                    let _ = w.write_image_data(img.as_raw());
                }
            }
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
