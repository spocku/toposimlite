//! The project report: part, fixtures and loads, and the saved studies of a design's history.
//! One layout of facts feeds both the Typst PDF and the HTML page.
use crate::pdf::{lit, pdf_bytes, typeset_source};
use std::collections::HashMap;
use topo_core::cad::{Study, StudyCurve};
use topo_core::design::{LoadKind, Role, SupportKind};
use topo_core::{Cell, Design};

const DISCLAIMER: &str = "Study-grade estimates; not certification for safety-critical parts.";
const COLORS: [&str; 6] = [
    "#1f6feb", "#d1495b", "#2a9d5c", "#e08a00", "#7a4fd1", "#555555",
];

/// Today's date (UTC) as `YYYY-MM-DD`.
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let z = (secs / 86400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// A number with up to four significant digits, no trailing zeros.
fn num(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return format!("{v}");
    }
    let mag = v.abs().log10().floor() as i32;
    if !(-3..=5).contains(&mag) {
        return format!("{v:.3e}");
    }
    let dec = (3 - mag).max(0) as usize;
    let s = format!("{v:.dec$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn vec3(v: [f64; 3], unit: &str) -> String {
    format!("({}, {}, {}) {unit}", num(v[0]), num(v[1]), num(v[2]))
}

/// Tick values at a nice step (1, 2 or 5 times a power of ten) covering `lo..=hi`.
pub(crate) fn nice_ticks(lo: f64, hi: f64) -> Vec<f64> {
    if !(lo.is_finite() && hi.is_finite()) {
        return vec![0.0];
    }
    let span = hi - lo;
    if span <= 0.0 {
        return vec![lo];
    }
    let raw = span / 5.0;
    let p = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .iter()
        .map(|m| m * p)
        .find(|s| *s >= raw)
        .unwrap_or(10.0 * p);
    let first = (lo / step).ceil();
    let last = (hi / step).floor();
    (first as i64..=last as i64)
        .map(|i| {
            let v = i as f64 * step;
            if v.abs() < step * 1e-9 {
                0.0
            } else {
                v
            }
        })
        .collect()
}

/// Every line of a curve in plot space: log10 of the value on a log axis (where values
/// that are not positive cannot be drawn and are left out), the value itself otherwise.
fn plotted(c: &StudyCurve) -> Vec<Vec<[f64; 2]>> {
    let at = |v: f64, log: bool| {
        if !log {
            Some(v)
        } else if v > 0.0 {
            Some(v.log10())
        } else {
            None
        }
    };
    c.lines
        .iter()
        .map(|(_, pts)| {
            pts.iter()
                .filter(|p| p[0].is_finite() && p[1].is_finite())
                .filter_map(|p| Some([at(p[0], c.log[0])?, at(p[1], c.log[1])?]))
                .collect()
        })
        .collect()
}

/// The data range of a curve plot in plot space, widened a little when flat.
fn bounds(c: &StudyCurve) -> [f64; 4] {
    let mut b = [f64::MAX, f64::MIN, f64::MAX, f64::MIN];
    for pts in plotted(c) {
        for p in pts {
            b = [
                b[0].min(p[0]),
                b[1].max(p[0]),
                b[2].min(p[1]),
                b[3].max(p[1]),
            ];
        }
    }
    if b[0] > b[1] {
        return [0.0, 1.0, 0.0, 1.0];
    }
    for a in [0, 2] {
        if b[a + 1] - b[a] < 1e-12 {
            let w = b[a].abs().max(1.0) * 0.5;
            b[a] -= w;
            b[a + 1] += w;
        }
    }
    b
}

/// Ticks of one axis between plot-space `lo` and `hi`: (place in plot space, value shown).
/// A log axis is ticked at each power of ten, or at its ends when it spans less than one.
fn axis_ticks(lo: f64, hi: f64, log: bool) -> Vec<(f64, f64)> {
    if !log {
        return nice_ticks(lo, hi).into_iter().map(|v| (v, v)).collect();
    }
    let decades: Vec<(f64, f64)> = (lo.ceil() as i64..=hi.floor() as i64)
        .map(|k| (k as f64, 10f64.powi(k as i32)))
        .collect();
    if decades.is_empty() {
        vec![(lo, 10f64.powf(lo)), (hi, 10f64.powf(hi))]
    } else {
        decades
    }
}

/// An axis label, saying when the axis is a log scale.
fn axis_label(label: &str, log: bool) -> String {
    if log {
        format!("{label} (log scale)")
    } else {
        label.to_string()
    }
}

/// Points kept from a long line for drawing: the lowest and highest of each run of points,
/// in order, so the drawn line still reaches every peak and dip.
fn thinned(pts: &[[f64; 2]], most: usize) -> Vec<[f64; 2]> {
    if pts.len() <= most {
        return pts.to_vec();
    }
    let run = pts.len().div_ceil(most / 2).max(1);
    let mut out = Vec::with_capacity(most + 2);
    for (k, chunk) in pts.chunks(run).enumerate() {
        let lo = (0..chunk.len())
            .min_by(|&a, &b| chunk[a][1].total_cmp(&chunk[b][1]))
            .unwrap_or(0);
        let hi = (0..chunk.len())
            .max_by(|&a, &b| chunk[a][1].total_cmp(&chunk[b][1]))
            .unwrap_or(0);
        let mut keep = vec![lo, hi];
        if k == 0 {
            keep.push(0);
        }
        if (k + 1) * run >= pts.len() {
            keep.push(chunk.len() - 1);
        }
        keep.sort_unstable();
        keep.dedup();
        out.extend(keep.into_iter().map(|i| chunk[i]));
    }
    out
}

/// Every line of a curve as points in a box of `w` by `h`, y upwards flipped to the page.
fn scaled(c: &StudyCurve, w: f64, h: f64) -> Vec<Vec<[f64; 2]>> {
    let b = bounds(c);
    plotted(c)
        .iter()
        .map(|pts| {
            thinned(pts, 400)
                .iter()
                .map(|p| {
                    [
                        (p[0] - b[0]) / (b[1] - b[0]) * w,
                        h - (p[1] - b[2]) / (b[3] - b[2]) * h,
                    ]
                })
                .collect()
        })
        .collect()
}

struct Facts {
    material: Vec<(String, String)>,
    volume: String,
    mass: String,
    features: Vec<String>,
    fixtures: Vec<(String, String)>,
    loads: Vec<(String, String)>,
}

/// Volume of the part in m^3: the model's solid when there is one, else the cells.
fn part_volume(d: &Design) -> f64 {
    let model: Vec<_> = d
        .solids
        .iter()
        .filter(|s| s.from_model && s.role != Role::Hole)
        .collect();
    if !model.is_empty() {
        return model
            .iter()
            .map(|s: &&topo_core::design::Solid| {
                let part = &s.part;
                topo_core::mesh::volume(part.triangles()).abs()
            })
            .sum();
    }
    match d.grid() {
        Ok(g) => {
            let n = d
                .voxels(&g)
                .iter()
                .filter(|c| !matches!(c, Cell::Void))
                .count() as f64;
            let depth = if d.two_d { d.size[2] } else { g.h };
            n * g.h * g.h * depth
        }
        Err(_) => 0.0,
    }
}

fn facts(d: &Design, features: &[String]) -> Facts {
    let m = &d.material;
    let mut material = vec![(
        "Material".to_string(),
        format!("{} (density source: {})", m.name, m.density.source),
    )];
    material.push(("Density".into(), format!("{} kg/m^3", num(m.density.value))));
    material.push((
        "Young's modulus".into(),
        format!("{} Pa", num(m.youngs.value)),
    ));
    if let Some(y) = &m.yield_strength {
        material.push(("Yield strength".into(), format!("{} Pa", num(y.value))));
    }
    let volume = part_volume(d);
    let kind = |k: SupportKind| match k {
        SupportKind::Fixed => "fixed",
        SupportKind::Roller => "roller",
        SupportKind::Pin => "pin",
    };
    let fixtures = d
        .supports
        .iter()
        .map(|s| (s.name.clone(), kind(s.kind).to_string()))
        .collect();
    let loads = d
        .loads
        .iter()
        .map(|l| {
            let v = match &l.kind {
                LoadKind::Force(f) => format!("force {}", vec3(*f, "N")),
                LoadKind::Pressure(p) => format!("pressure {} Pa", num(*p)),
                LoadKind::Torque(t) => format!("torque {}", vec3(*t, "N m")),
                LoadKind::Gravity(g) => format!("gravity {}", vec3(*g, "m/s^2")),
                LoadKind::Spin { axis, point, rpm } => format!(
                    "spin {} rpm about axis {} through {}",
                    num(*rpm),
                    vec3(*axis, ""),
                    vec3(*point, "m")
                ),
                LoadKind::Mass { kg } => format!("point mass {} kg", num(*kg)),
            };
            (l.name.clone(), v)
        })
        .collect();
    Facts {
        material,
        volume: format!("{} m^3", num(volume)),
        mass: format!("{} kg", num(volume * m.density.value)),
        features: features.to_vec(),
        fixtures,
        loads,
    }
}

fn chosen<'a>(d: &'a Design, studies: &[usize]) -> Vec<&'a Study> {
    studies.iter().filter_map(|&i| d.history.get(i)).collect()
}

/// Why a report holds no study, when it holds none.
fn no_studies(d: &Design, studies: &[usize]) -> Option<&'static str> {
    if !chosen(d, studies).is_empty() {
        None
    } else if d.history.is_empty() {
        Some("No studies recorded: run an analysis or a test to add its results here.")
    } else {
        Some("No studies ticked: tick studies on the Report tab to add their results here.")
    }
}

// ---------- HTML ----------

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\'' => o.push_str("&#39;"),
            c => o.push(c),
        }
    }
    o
}

fn html_table(rows: &[(String, String)]) -> String {
    let mut s = String::from("<table>");
    for (a, b) in rows {
        s += &format!("<tr><th>{}</th><td>{}</td></tr>", esc(a), esc(b));
    }
    s + "</table>"
}

fn html_list(items: &[String]) -> String {
    if items.is_empty() {
        return "<p class=\"none\">None.</p>".into();
    }
    let li: String = items
        .iter()
        .map(|i| format!("<li>{}</li>", esc(i)))
        .collect();
    format!("<ul>{li}</ul>")
}

fn html_plot(c: &StudyCurve) -> String {
    let (w, h, l, t) = (460.0, 240.0, 56.0, 28.0);
    let b = bounds(c);
    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" width=\"{}\" class=\"plot\" font-family=\"Arial, sans-serif\" font-size=\"11\">",
        l + w + 16.0,
        t + h + 52.0,
        l + w + 16.0
    );
    s += &format!(
        "<text x=\"{l}\" y=\"14\" font-weight=\"bold\">{}</text>",
        esc(&c.title)
    );
    s += &format!(
        "<rect x=\"{l}\" y=\"{t}\" width=\"{w}\" height=\"{h}\" fill=\"none\" stroke=\"#888\"/>"
    );
    for (x, shown) in axis_ticks(b[0], b[1], c.log[0]) {
        let px = l + (x - b[0]) / (b[1] - b[0]) * w;
        s += &format!(
            "<line x1=\"{px:.1}\" y1=\"{t}\" x2=\"{px:.1}\" y2=\"{}\" stroke=\"#ddd\"/><text x=\"{px:.1}\" y=\"{}\" text-anchor=\"middle\">{}</text>",
            t + h,
            t + h + 14.0,
            num(shown)
        );
    }
    for (y, shown) in axis_ticks(b[2], b[3], c.log[1]) {
        let py = t + h - (y - b[2]) / (b[3] - b[2]) * h;
        s += &format!(
            "<line x1=\"{l}\" y1=\"{py:.1}\" x2=\"{}\" y2=\"{py:.1}\" stroke=\"#ddd\"/><text x=\"{}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
            l + w,
            l - 4.0,
            py + 4.0,
            num(shown)
        );
    }
    for (i, pts) in scaled(c, w, h).iter().enumerate() {
        let p: Vec<String> = pts
            .iter()
            .map(|p| format!("{:.1},{:.1}", l + p[0], t + p[1]))
            .collect();
        s += &format!(
            "<polyline points=\"{}\" fill=\"none\" stroke=\"{}\" stroke-width=\"1.5\"/>",
            p.join(" "),
            COLORS[i % COLORS.len()]
        );
    }
    s += &format!(
        "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\">{}</text>",
        l + w / 2.0,
        t + h + 30.0,
        esc(&axis_label(&c.x_label, c.log[0]))
    );
    s += &format!(
        "<text x=\"4\" y=\"{}\" transform=\"rotate(-90 4 {})\" text-anchor=\"middle\">{}</text>",
        t + h / 2.0,
        t + h / 2.0,
        esc(&axis_label(&c.y_label, c.log[1]))
    );
    if c.lines.len() > 1 {
        for (i, (name, _)) in c.lines.iter().enumerate() {
            s += &format!(
                "<text x=\"{}\" y=\"{}\" fill=\"{}\">{}</text>",
                l + 8.0 + i as f64 * 90.0,
                t + h + 46.0,
                COLORS[i % COLORS.len()],
                esc(&format!("\u{2014} {name}"))
            );
        }
    }
    s + "</svg>"
}

/// The report as one self-contained HTML page.
pub fn project_html(d: &Design, features: &[String], studies: &[usize]) -> String {
    let f = facts(d, features);
    let mut s = String::from(
        "<!DOCTYPE html><html lang=\"en\"><head><meta charset=\"utf-8\"><style>\
body{font-family:Arial,sans-serif;max-width:820px;margin:2em auto;color:#222}\
table{border-collapse:collapse;margin:.5em 0}th,td{text-align:left;padding:3px 12px 3px 0;vertical-align:top}\
h2{border-bottom:1px solid #999;margin-top:1.8em}.banner{background:#b3261e;color:#fff;padding:6px 10px;font-weight:bold}\
.warn{color:#843}.none,.sub{color:#666}img{max-width:100%}</style>",
    );
    s += &format!("<title>{}</title></head><body>", esc(&d.name));
    s += &format!(
        "<h1>{}</h1><p class=\"sub\">{}</p><p>{}</p>",
        esc(&d.name),
        today(),
        DISCLAIMER
    );
    s += "<h2>Part</h2>";
    let mut rows = f.material.clone();
    rows.push(("Volume".into(), f.volume.clone()));
    rows.push(("Mass".into(), f.mass.clone()));
    s += &html_table(&rows);
    s += "<h3>Features</h3>";
    s += &html_list(&f.features);
    s += "<h2>Fixtures and loads</h2><h3>Fixtures</h3>";
    s += &if f.fixtures.is_empty() {
        html_list(&[])
    } else {
        html_table(&f.fixtures)
    };
    s += "<h3>Loads</h3>";
    s += &if f.loads.is_empty() {
        html_list(&[])
    } else {
        html_table(&f.loads)
    };
    if let Some(note) = no_studies(d, studies) {
        s += &format!("<h2>Studies</h2><p class=\"none\">{}</p>", esc(note));
    }
    for st in chosen(d, studies) {
        s += &format!(
            "<h2>{}</h2><p class=\"sub\">{} &middot; {}</p>",
            esc(&st.title),
            esc(&st.kind),
            esc(&st.when)
        );
        if !st.valid {
            s += "<div class=\"banner\">Not valid: the result should not be relied on.</div>";
        }
        if let Some(p) = &st.picture_png {
            s += &format!(
                "<p><img alt=\"{}\" src=\"data:image/png;base64,{}\"></p>",
                esc(&format!("View of {}", st.title)),
                esc(p)
            );
        }
        s += "<h3>Inputs</h3>";
        s += &html_table(&st.inputs);
        s += "<h3>Results</h3>";
        s += &html_table(&st.rows);
        for c in &st.curves {
            s += &html_plot(c);
        }
        if !st.warnings.is_empty() {
            s += "<h3>Warnings</h3>";
            s += &html_list(&st.warnings).replace("<ul>", "<ul class=\"warn\">");
        }
        if !st.assumptions.is_empty() {
            s += "<h3>Assumptions</h3>";
            s += &html_list(&st.assumptions);
        }
    }
    s + "</body></html>"
}

// ---------- Typst ----------

fn typ_table(rows: &[(String, String)]) -> String {
    if rows.is_empty() {
        return "#text(fill: luma(110))[None.]\n".into();
    }
    let mut s = String::from(
        "#table(columns: (auto, 1fr), stroke: none, inset: (x: 4pt, y: 2.5pt), fill: (_, y) => if calc.odd(y) { luma(245) },\n",
    );
    for (a, b) in rows {
        s += &format!("  text(weight: \"bold\", {}), text({}),\n", lit(a), lit(b));
    }
    s + ")\n"
}

fn typ_list(items: &[String], fill: &str) -> String {
    if items.is_empty() {
        return "#text(fill: luma(110))[None.]\n".into();
    }
    items
        .iter()
        .map(|i| format!("- #text(fill: {fill}, {})\n", lit(i)))
        .collect()
}

fn hex(c: &str) -> String {
    format!("rgb({})", lit(c))
}

/// A curve plot drawn from primitives: frame, grid, ticks, labels, lines, legend.
fn typ_plot(c: &StudyCurve) -> String {
    let (w, h) = (400.0, 200.0);
    let b = bounds(c);
    let mut s = String::from("#block(breakable: false)[\n");
    s += &format!("#text(weight: \"bold\", {})\\\n", lit(&c.title));
    s += &format!("#box(width: {}pt, height: {}pt)[\n", w + 80.0, h + 56.0);
    let at = |x: f64, y: f64, body: String| {
        format!("#place(top + left, dx: {x:.1}pt, dy: {y:.1}pt, {body})\n")
    };
    let (ox, oy) = (52.0, 6.0);
    s += &at(
        ox,
        oy,
        format!("rect(width: {w}pt, height: {h}pt, stroke: 0.6pt + luma(120))"),
    );
    for (x, shown) in axis_ticks(b[0], b[1], c.log[0]) {
        let px = ox + (x - b[0]) / (b[1] - b[0]) * w;
        s += &at(
            px,
            oy,
            format!("line(start: (0pt, 0pt), end: (0pt, {h}pt), stroke: 0.3pt + luma(215))"),
        );
        s += &at(
            px - 20.0,
            oy + h + 3.0,
            format!(
                "box(width: 40pt, align(center, text(7pt, {})))",
                lit(&num(shown))
            ),
        );
    }
    for (y, shown) in axis_ticks(b[2], b[3], c.log[1]) {
        let py = oy + h - (y - b[2]) / (b[3] - b[2]) * h;
        s += &at(
            ox,
            py,
            format!("line(start: (0pt, 0pt), end: ({w}pt, 0pt), stroke: 0.3pt + luma(215))"),
        );
        s += &at(
            0.0,
            py - 4.0,
            format!(
                "box(width: {}pt, align(right, text(7pt, {})))",
                ox - 4.0,
                lit(&num(shown))
            ),
        );
    }
    for (i, pts) in scaled(c, w, h).iter().enumerate() {
        if pts.len() < 2 {
            continue;
        }
        let mut path = format!("curve.move(({:.2}pt, {:.2}pt))", pts[0][0], pts[0][1]);
        for p in &pts[1..] {
            path += &format!(", curve.line(({:.2}pt, {:.2}pt))", p[0], p[1]);
        }
        s += &at(
            ox,
            oy,
            format!(
                "curve(stroke: 1.2pt + {}, {path})",
                hex(COLORS[i % COLORS.len()])
            ),
        );
    }
    s += &at(
        ox,
        oy + h + 16.0,
        format!(
            "box(width: {w}pt, align(center, text(8pt, {})))",
            lit(&axis_label(&c.x_label, c.log[0]))
        ),
    );
    s += &at(
        0.0,
        oy + h + 16.0,
        format!(
            "box(width: {}pt, align(left, text(8pt, fill: luma(90), {})))",
            ox + 40.0,
            lit(&format!("y: {}", axis_label(&c.y_label, c.log[1])))
        ),
    );
    if c.lines.len() > 1 {
        for (i, (name, _)) in c.lines.iter().enumerate() {
            s += &at(
                ox + i as f64 * 90.0,
                oy + h + 30.0,
                format!(
                    "text(8pt, fill: {}, {})",
                    hex(COLORS[i % COLORS.len()]),
                    lit(&format!("\u{2014} {name}"))
                ),
            );
        }
    }
    s + "]\n]\n"
}

fn typst_source(
    d: &Design,
    features: &[String],
    studies: &[usize],
    files: &mut HashMap<String, Vec<u8>>,
) -> String {
    let f = facts(d, features);
    let mut s = String::new();
    s += &format!(
        "#set document(title: {}, author: \"toposimlite\")\n",
        lit(&d.name)
    );
    s += "#set page(paper: \"a4\", margin: (x: 18mm, y: 16mm), footer: context align(right, text(8pt, counter(page).display(\"1 / 1\", both: true))))\n";
    s += "#set text(font: (\"Arial\", \"Consolas\"), size: 9.5pt, lang: \"en\")\n";
    s += "#show heading.where(level: 2): it => block(above: 1.4em, below: 0.6em, stroke: (bottom: 0.5pt + gray), inset: (bottom: 3pt), width: 100%, it)\n";
    s += &format!("#heading(level: 1, {})\n", lit(&d.name));
    s += &format!("#text(fill: luma(80), {})\n\n", lit(&today()));
    s += &format!("#text({})\n\n", lit(DISCLAIMER));
    s += "#heading(level: 2, \"Part\")\n";
    let mut rows = f.material.clone();
    rows.push(("Volume".into(), f.volume.clone()));
    rows.push(("Mass".into(), f.mass.clone()));
    s += &typ_table(&rows);
    s += "#heading(level: 3, \"Features\")\n";
    s += &typ_list(&f.features, "luma(0)");
    s += "#heading(level: 2, \"Fixtures and loads\")\n#heading(level: 3, \"Fixtures\")\n";
    s += &typ_table(&f.fixtures);
    s += "#heading(level: 3, \"Loads\")\n";
    s += &typ_table(&f.loads);
    if let Some(note) = no_studies(d, studies) {
        s += "#heading(level: 2, \"Studies\")\n";
        s += &format!("#text(fill: luma(110), {})\n", lit(note));
    }
    for (n, st) in chosen(d, studies).into_iter().enumerate() {
        s += "#pagebreak(weak: true)\n";
        s += &format!("#heading(level: 2, {})\n", lit(&st.title));
        s += &format!(
            "#text(fill: luma(100), {})\n\n",
            lit(&format!("{} \u{b7} {}", st.kind, st.when))
        );
        if !st.valid {
            s += "#block(fill: rgb(\"#b3261e\"), inset: 6pt, width: 100%, text(fill: white, weight: \"bold\", \"Not valid: the result should not be relied on.\"))\n";
        }
        if let Some(bytes) = st
            .picture_png
            .as_deref()
            .and_then(topo_core::mesh::base64::decode)
        {
            let name = format!("/study{n}.png");
            s += &format!("#align(center, image({}, width: 70%))\n", lit(&name));
            files.insert(name, bytes);
        }
        s += "#heading(level: 3, \"Inputs\")\n";
        s += &typ_table(&st.inputs);
        s += "#heading(level: 3, \"Results\")\n";
        s += &typ_table(&st.rows);
        for c in &st.curves {
            s += &typ_plot(c);
        }
        if !st.warnings.is_empty() {
            s += "#heading(level: 3, \"Warnings\")\n";
            s += &typ_list(&st.warnings, "rgb(\"#884444\")");
        }
        if !st.assumptions.is_empty() {
            s += "#heading(level: 3, \"Assumptions\")\n";
            s += &typ_list(&st.assumptions, "luma(0)");
        }
    }
    s
}

/// The report as PDF bytes, typeset by Typst.
pub fn project_pdf(d: &Design, features: &[String], studies: &[usize]) -> Result<Vec<u8>, String> {
    let mut files = HashMap::new();
    let src = typst_source(d, features, studies, &mut files);
    pdf_bytes(&typeset_source(src, files)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use topo_core::cad::{Study, StudyCurve};
    use topo_core::Design;

    fn study(title: &str, curves: bool) -> Study {
        Study {
            kind: "static".into(),
            title: title.into(),
            when: "2026-12-12".into(),
            inputs: vec![("Load".into(), "100 N".into())],
            rows: vec![("Peak stress".into(), "12 MPa".into())],
            curves: if curves {
                vec![StudyCurve {
                    title: "Force vs time".into(),
                    x_label: "Time (s)".into(),
                    y_label: "Force (N)".into(),
                    lines: vec![
                        (
                            "a".into(),
                            (0..50).map(|i| [i as f64, (i * i) as f64]).collect(),
                        ),
                        ("b".into(), vec![[0.0, 5.0], [49.0, 1000.0]]),
                    ],
                    log: [false; 2],
                }]
            } else {
                vec![]
            },
            warnings: vec!["Mesh <coarse> & rough".into()],
            assumptions: vec!["Linear elastic".into()],
            valid: false,
            picture_png: None,
        }
    }

    fn design(n: usize, curves: bool) -> Design {
        let mut d = Design::empty();
        d.history = ["Study_A", "Study_B", "Study_C"]
            .iter()
            .take(n)
            .map(|t| study(t, curves))
            .collect();
        d
    }

    #[test]
    fn report_holds_only_listed_studies() {
        let html = project_html(&design(3, false), &[], &[0, 2]);
        assert!(html.contains("Study_A") && html.contains("Study_C"));
        assert!(!html.contains("Study_B"));
        assert!(html.contains("Not valid"));
        assert!(html.contains("Mesh &lt;coarse&gt; &amp; rough"));
    }

    #[test]
    fn pdf_holds_only_listed_studies() {
        let d = design(3, true);
        let mut files = HashMap::new();
        let src = typst_source(&d, &[], &[0, 2], &mut files);
        assert!(src.contains("Study_A") && src.contains("Study_C"));
        assert!(!src.contains("Study_B"));
        let pdf = project_pdf(&d, &[], &[0, 2]).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
    }

    #[test]
    fn pdf_with_curves_compiles() {
        let pdf = project_pdf(&design(2, true), &["Box".into()], &[0, 1]).unwrap();
        assert!(pdf.starts_with(b"%PDF"));
    }

    #[test]
    fn empty_history_still_makes_a_report() {
        let d = design(0, false);
        assert!(project_pdf(&d, &[], &[]).unwrap().starts_with(b"%PDF"));
        assert!(project_html(&d, &[], &[]).contains("Study-grade estimates"));
        // The reader is told why there are no results.
        assert!(project_html(&d, &[], &[]).contains("No studies recorded"));
        let mut files = HashMap::new();
        assert!(typst_source(&d, &[], &[], &mut files).contains("No studies recorded"));
        let d = design(2, false);
        assert!(project_html(&d, &[], &[]).contains("No studies ticked"));
        assert!(typst_source(&d, &[], &[], &mut files).contains("No studies ticked"));
        assert!(!project_html(&d, &[], &[0]).contains("No studies"));
    }

    #[test]
    fn a_study_picture_goes_into_both_formats() {
        let mut png = vec![];
        {
            let mut e = png::Encoder::new(&mut png, 2, 2);
            e.set_color(png::ColorType::Rgba);
            e.write_header()
                .unwrap()
                .write_image_data(&[255; 16])
                .unwrap();
        }
        let mut d = design(1, true);
        d.history[0].picture_png = Some(topo_core::mesh::base64::encode(&png));
        assert!(project_html(&d, &[], &[0]).contains("data:image/png;base64,"));
        assert!(project_html(&d, &[], &[0]).contains("alt=\"View of Study_A\""));
        assert!(project_pdf(&d, &[], &[0]).unwrap().starts_with(b"%PDF"));
    }

    fn curve(lines: Vec<(String, Vec<[f64; 2]>)>, log: [bool; 2]) -> StudyCurve {
        StudyCurve {
            title: "Stress and life".into(),
            x_label: "Cycles".into(),
            y_label: "Stress amplitude (MPa)".into(),
            lines,
            log,
        }
    }

    #[test]
    fn log_curves_are_drawn_on_log_axes_with_decade_ticks() {
        // An S-N line: a straight line on log-log axes.
        let pts: Vec<[f64; 2]> = (0..=40)
            .map(|i| {
                let n = 10f64.powf(3.0 + 6.0 * i as f64 / 40.0);
                [n, 900.0 * (2.0 * n).powf(-0.1)]
            })
            .collect();
        let c = curve(vec![("Life".into(), pts)], [true, true]);
        let line = &scaled(&c, 400.0, 200.0)[0];
        // Straight on the page: every point on the line through the ends.
        let (a, b) = (line[0], line[line.len() - 1]);
        for p in line {
            let t = (p[0] - a[0]) / (b[0] - a[0]);
            let y = a[1] + t * (b[1] - a[1]);
            assert!((p[1] - y).abs() < 1e-6, "{p:?} off the straight line");
        }
        // The x ticks are the decades 1e3 .. 1e9.
        let ticks = axis_ticks(bounds(&c)[0], bounds(&c)[1], true);
        let labels: Vec<f64> = ticks.iter().map(|t| t.1).collect();
        assert_eq!(labels, vec![1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9]);
        let html = project_html(&design_with(c.clone()), &[], &[0]);
        assert!(html.contains("(log scale)"), "the axis says it is log");
        assert!(project_pdf(&design_with(c), &[], &[0])
            .unwrap()
            .starts_with(b"%PDF"));
    }

    #[test]
    fn a_single_sample_spike_survives_thinning() {
        let mut pts: Vec<[f64; 2]> = (0..10_000).map(|i| [i as f64, 1.0]).collect();
        pts[5_001][1] = 100.0;
        pts[7_333][1] = -50.0;
        let c = curve(vec![("Force".into(), pts)], [false, false]);
        let line = &scaled(&c, 400.0, 200.0)[0];
        assert!(line.len() <= 1_000, "{} points", line.len());
        // y is flipped to the page: the peak is at the top, the dip at the bottom.
        let top = line.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        let bottom = line.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
        assert!(top.abs() < 1e-9, "peak drawn at {top}");
        assert!((bottom - 200.0).abs() < 1e-9, "dip drawn at {bottom}");
        // Still in order along x.
        assert!(line.windows(2).all(|w| w[0][0] <= w[1][0]));
    }

    fn design_with(c: StudyCurve) -> Design {
        let mut d = design(1, false);
        d.history[0].curves = vec![c];
        d
    }

    #[test]
    fn ticks_are_nice() {
        assert_eq!(
            nice_ticks(0.0, 1000.0),
            vec![0.0, 200.0, 400.0, 600.0, 800.0, 1000.0]
        );
    }
}
