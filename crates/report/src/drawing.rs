//! A technical drawing of a part after ISO 128: three views in first-angle projection
//! (ISO 5456-2), visible edges as continuous wide lines and hidden edges as dashed narrow
//! lines (ISO 128-20, line group 0.5), overall dimensions (ISO 129-1), a frame with a filing
//! margin (ISO 5457) and a title block with the ISO 7200 fields. Written as SVG in
//! millimetres.
use crate::dxf::{slice, Polyline};
use std::collections::HashMap;
use std::fmt::Write;
use topo_core::mesh::{Lines, Tri};

/// What goes in the title block.
#[derive(Clone, Debug, Default)]
pub struct TitleBlock {
    pub title: String,
    pub material: String,
    pub number: String,
    pub date: String,
    pub created_by: String,
    pub owner: String,
}

#[derive(Clone, Debug)]
pub struct Drawing {
    pub svg: String,
    /// Sheet size in millimetres.
    pub sheet: [f64; 2],
    pub sheet_name: &'static str,
    /// Paper length per model length, for example 0.5 for 1:2.
    pub scale: f64,
    pub scale_text: String,
    pub visible_segments: usize,
    pub hidden_segments: usize,
    /// Round holes found in the section, dimensioned on the sheet.
    pub holes: Vec<Hole>,
}

/// A round hole in the section A-A: centre from the part's left and bottom edges, and
/// diameter, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hole {
    pub centre: [f64; 2],
    pub diameter: f64,
}

fn inside(p: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut c = false;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            c = !c;
        }
    }
    c
}

/// Loops of a cut that lie inside another loop and are round: holes, as (loop, centre,
/// diameter) in the cut's own units.
pub fn round_holes(loops: &[Polyline]) -> Vec<(usize, [f64; 2], f64)> {
    let mut out = vec![];
    for (i, l) in loops.iter().enumerate() {
        if !l.closed || l.points.len() < 8 {
            continue;
        }
        let enclosed = loops
            .iter()
            .enumerate()
            .any(|(j, o)| j != i && o.closed && inside(l.points[0], &o.points));
        if !enclosed {
            continue;
        }
        let n = l.points.len() as f64;
        let c = [
            l.points.iter().map(|p| p[0]).sum::<f64>() / n,
            l.points.iter().map(|p| p[1]).sum::<f64>() / n,
        ];
        let r: Vec<f64> = l
            .points
            .iter()
            .map(|p| (p[0] - c[0]).hypot(p[1] - c[1]))
            .collect();
        let mean = r.iter().sum::<f64>() / n;
        let worst = r.iter().map(|v| (v - mean).abs()).fold(0.0, f64::max);
        if mean > 0.0 && worst < 0.06 * mean {
            out.push((i, c, 2.0 * mean));
        }
    }
    out
}

/// Hatching for a cut face (ISO 128-50): narrow lines at 45 degrees, `spacing` apart, inside
/// the loops by the even-odd rule, so holes stay clear. Paper coordinates.
pub fn hatch(loops: &[Vec<[f64; 2]>], spacing: f64) -> Vec<[f64; 4]> {
    let all = loops.iter().flatten();
    let (lo, hi) = all.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| {
        (l.min(p[0] + p[1]), h.max(p[0] + p[1]))
    });
    let mut out = vec![];
    if !lo.is_finite() {
        return out;
    }
    // Lines x + y = s; offset by half a space so they never pass through corners exactly.
    let mut s = lo + 0.5 * spacing;
    while s < hi {
        let mut xs = vec![];
        for l in loops {
            for i in 0..l.len() {
                let (a, b) = (l[i], l[(i + 1) % l.len()]);
                let (sa, sb) = (a[0] + a[1], b[0] + b[1]);
                if (sa - s) * (sb - s) < 0.0 {
                    let u = (s - sa) / (sb - sa);
                    xs.push(a[0] + u * (b[0] - a[0]));
                }
            }
        }
        xs.sort_by(f64::total_cmp);
        for pair in xs.as_chunks::<2>().0 {
            out.push([pair[0], s - pair[0], pair[1], s - pair[1]]);
        }
        s += spacing;
    }
    out
}

/// A view: paper right and paper up as model axes with signs, and the side the viewer is on.
#[derive(Clone, Copy, Debug)]
struct View {
    right: (usize, f64),
    up: (usize, f64),
    /// Model axis pointing at the viewer, and its sign.
    toward: (usize, f64),
}

/// First angle: the view from above goes below the front view, the view from the left goes
/// to its right.
const FRONT: View = View {
    right: (0, 1.0),
    up: (1, 1.0),
    toward: (2, 1.0),
};
const ABOVE: View = View {
    right: (0, 1.0),
    up: (2, -1.0),
    toward: (1, 1.0),
};
const LEFT: View = View {
    right: (2, 1.0),
    up: (1, 1.0),
    toward: (0, -1.0),
};

/// ISO 5455 scales, largest first.
const SCALES: [(f64, &str); 13] = [
    (10.0, "10:1"),
    (5.0, "5:1"),
    (2.0, "2:1"),
    (1.0, "1:1"),
    (0.5, "1:2"),
    (0.2, "1:5"),
    (0.1, "1:10"),
    (0.05, "1:20"),
    (0.02, "1:50"),
    (0.01, "1:100"),
    (0.005, "1:200"),
    (0.002, "1:500"),
    (0.001, "1:1000"),
];

const MARGIN_LEFT: f64 = 20.0;
const MARGIN: f64 = 10.0;
const BLOCK: [f64; 2] = [180.0, 32.0];
/// Room around each view for its dimensions.
const GAP: f64 = 18.0;
const WIDE: f64 = 0.5;
const NARROW: f64 = 0.25;

fn fits(size_mm: [f64; 3], sheet: [f64; 2], k: f64) -> bool {
    let room_w = sheet[0] - MARGIN_LEFT - MARGIN;
    let room_h = sheet[1] - 2.0 * MARGIN - BLOCK[1];
    // Front, side and the section A-A in a row; the top view under the front.
    let w = (2.0 * size_mm[0] + size_mm[2]) * k + 4.0 * GAP;
    let h = (size_mm[1] + size_mm[2]) * k + 3.0 * GAP;
    w <= room_w && h <= room_h
}

/// The sheet and the largest standard scale at which the three views fit: A4 landscape when
/// it allows 1:1 or the same scale as A3, otherwise A3.
fn choose(size_mm: [f64; 3]) -> ([f64; 2], &'static str, f64, &'static str) {
    let best = |sheet| {
        SCALES
            .iter()
            .find(|(k, _)| fits(size_mm, sheet, *k))
            .copied()
    };
    let a4 = best([297.0, 210.0]);
    let a3 = best([420.0, 297.0]);
    match (a4, a3) {
        (Some(a), Some(b)) if a.0 >= 1.0 || a.0 >= b.0 => ([297.0, 210.0], "A4", a.0, a.1),
        (_, Some(b)) => ([420.0, 297.0], "A3", b.0, b.1),
        _ => ([420.0, 297.0], "A3", 0.001, "1:1000"),
    }
}

/// Numbers on dimensions: whole millimetres when exact enough, else one decimal.
pub fn mm(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if (r - r.round()).abs() < 1e-9 {
        format!("{}", r.round() as i64)
    } else {
        format!("{r:.1}")
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Edges to draw for a view: sharp edges (faces meeting at more than 35 degrees), outline
/// edges (one face toward the viewer, one away) and open edges.
fn edges(points: &[[f64; 3]], tris: &[[u32; 3]], view: View) -> Vec<(u32, u32)> {
    let normal = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| points[i as usize]);
        let (u, v) = (
            [0, 1, 2].map(|k| b[k] - a[k]),
            [0, 1, 2].map(|k| c[k] - a[k]),
        );
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-300);
        n.map(|x| x / l)
    };
    let normals: Vec<[f64; 3]> = tris.iter().map(normal).collect();
    let mut faces: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (f, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            faces.entry((a.min(b), a.max(b))).or_default().push(f);
        }
    }
    let cos_sharp = 35f64.to_radians().cos();
    let facing = |n: &[f64; 3]| n[view.toward.0] * view.toward.1;
    let mut out: Vec<(u32, u32)> = faces
        .into_iter()
        .filter(|(_, f)| match f.as_slice() {
            [a, b] => {
                let (n, m) = (&normals[*a], &normals[*b]);
                let dot = n[0] * m[0] + n[1] * m[1] + n[2] * m[2];
                dot < cos_sharp || facing(n) * facing(m) < 0.0
            }
            _ => true,
        })
        .map(|(e, _)| e)
        .collect();
    out.sort_unstable();
    out
}

/// Pieces of a view's edges in paper millimetres, sorted into visible and hidden.
struct Lines2 {
    visible: Vec<[f64; 4]>,
    hidden: Vec<[f64; 4]>,
}

#[allow(clippy::too_many_arguments)]
fn draw_view(
    points: &[[f64; 3]],
    tris: &[[u32; 3]],
    lines: &Lines,
    view: View,
    scale: f64,
    origin: [f64; 2],
    lo: [f64; 3],
    hi: [f64; 3],
) -> Lines2 {
    let ext = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max);
    let eps = 2e-3 * ext;
    let k = scale * 1e3;
    // Paper position of a model point: x to the right, y down from the view's top left.
    let left = if view.right.1 > 0.0 {
        lo[view.right.0]
    } else {
        -hi[view.right.0]
    };
    let top = if view.up.1 > 0.0 {
        hi[view.up.0]
    } else {
        -lo[view.up.0]
    };
    let paper = |p: [f64; 3]| {
        [
            origin[0] + (p[view.right.0] * view.right.1 - left) * k,
            origin[1] + (top - p[view.up.0] * view.up.1) * k,
        ]
    };
    let (a, sign) = view.toward;
    let (b, c) = match a {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    // Triangles around each point, to find an edge's neighbourhood.
    let mut around: Vec<Vec<u32>> = vec![vec![]; points.len()];
    for (f, t) in tris.iter().enumerate() {
        for &i in t {
            around[i as usize].push(f as u32);
        }
    }
    // Triangles within two steps of an edge never hide it: on a curved, faceted surface they
    // fold a little in front of an outline edge without covering it.
    let near = |i: u32, j: u32| {
        let mut ring: std::collections::HashSet<u32> = std::collections::HashSet::new();
        for &f in around[i as usize].iter().chain(&around[j as usize]) {
            for &v in &tris[f as usize] {
                ring.extend(&around[v as usize]);
            }
        }
        ring
    };
    let hidden = |p: [f64; 3], skip: &std::collections::HashSet<u32>| {
        lines
            .hits_by(a, p[b], p[c])
            .iter()
            .any(|&(h, f)| (h - p[a]) * sign > eps && !skip.contains(&f))
    };
    let mut out = Lines2 {
        visible: vec![],
        hidden: vec![],
    };
    for (i, j) in edges(points, tris, view) {
        let (p, q) = (points[i as usize], points[j as usize]);
        let (pp, qq) = (paper(p), paper(q));
        let len = ((qq[0] - pp[0]).powi(2) + (qq[1] - pp[1]).powi(2)).sqrt();
        if len < 0.05 {
            continue; // seen end on
        }
        let n = (len / 0.5).ceil().max(1.0) as usize;
        let at = |t: f64| [0, 1, 2].map(|m| p[m] + t * (q[m] - p[m]));
        let skip = near(i, j);
        let mut start = 0;
        let mut was = hidden(at(0.5 / n as f64), &skip);
        for s in 1..=n {
            let now = if s < n {
                hidden(at((s as f64 + 0.5) / n as f64), &skip)
            } else {
                !was
            };
            if now != was {
                let (u, v) = (
                    paper(at(start as f64 / n as f64)),
                    paper(at(s as f64 / n as f64)),
                );
                let seg = [u[0], u[1], v[0], v[1]];
                if was {
                    out.hidden.push(seg);
                } else {
                    out.visible.push(seg);
                }
                start = s;
                was = now;
            }
        }
    }
    out
}

/// Paper segments in 2 mm buckets, to find lines drawn over each other.
#[derive(Default)]
struct Kept {
    segs: Vec<[f64; 4]>,
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl Kept {
    const CELL: f64 = 2.0;
    const NEAR: f64 = 0.15;

    fn add(&mut self, s: [f64; 4]) {
        let i = self.segs.len();
        self.segs.push(s);
        let c = |v: f64| (v / Self::CELL).floor() as i64;
        let (x0, x1) = (
            c(s[0].min(s[2]) - Self::NEAR),
            c(s[0].max(s[2]) + Self::NEAR),
        );
        let (y0, y1) = (
            c(s[1].min(s[3]) - Self::NEAR),
            c(s[1].max(s[3]) + Self::NEAR),
        );
        for x in x0..=x1 {
            for y in y0..=y1 {
                self.cells.entry((x, y)).or_default().push(i);
            }
        }
    }

    fn near(&self, p: [f64; 2]) -> bool {
        let key = (
            (p[0] / Self::CELL).floor() as i64,
            (p[1] / Self::CELL).floor() as i64,
        );
        self.cells.get(&key).is_some_and(|list| {
            list.iter().any(|&i| {
                let s = self.segs[i];
                let d = [s[2] - s[0], s[3] - s[1]];
                let l = d[0] * d[0] + d[1] * d[1];
                let t = if l > 0.0 {
                    (((p[0] - s[0]) * d[0] + (p[1] - s[1]) * d[1]) / l).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (p[0] - s[0] - t * d[0]).hypot(p[1] - s[1] - t * d[1]) < Self::NEAR
            })
        })
    }

    /// Whether a segment lies along lines already kept, checked at five points.
    fn covers(&self, s: [f64; 4]) -> bool {
        [0.02, 0.25, 0.5, 0.75, 0.98]
            .iter()
            .all(|&t| self.near([s[0] + t * (s[2] - s[0]), s[1] + t * (s[3] - s[1])]))
    }
}

/// Drops repeats: a visible line over another visible one, and a hidden line over any line
/// already drawn (ISO 128: where lines coincide, the visible one is shown).
fn tidy(lines: Lines2) -> Lines2 {
    let mut kept = Kept::default();
    let mut visible = vec![];
    for s in lines.visible {
        if !kept.covers(s) {
            kept.add(s);
            visible.push(s);
        }
    }
    let mut hidden = vec![];
    for s in lines.hidden {
        if !kept.covers(s) {
            kept.add(s);
            hidden.push(s);
        }
    }
    Lines2 { visible, hidden }
}

/// Path data for many separate segments.
fn path(segs: &[[f64; 4]]) -> String {
    let mut d = String::new();
    for s in segs {
        let _ = write!(d, "M{:.2} {:.2}L{:.2} {:.2}", s[0], s[1], s[2], s[3]);
    }
    d
}

struct Svg {
    s: String,
}

impl Svg {
    fn line(&mut self, a: [f64; 2], b: [f64; 2], w: f64) {
        let _ = writeln!(
            self.s,
            r#"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="black" stroke-width="{w}"/>"#,
            a[0], a[1], b[0], b[1]
        );
    }
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, sw: f64) {
        let _ = writeln!(
            self.s,
            r#"<rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" fill="none" stroke="black" stroke-width="{sw}"/>"#
        );
    }
    fn text(&mut self, at: [f64; 2], size: f64, text: &str, anchor: &str, rotate: bool) {
        let turn = if rotate {
            format!(r#" transform="rotate(-90 {:.2} {:.2})""#, at[0], at[1])
        } else {
            String::new()
        };
        let _ = writeln!(
            self.s,
            r#"<text x="{:.2}" y="{:.2}" font-family="Arial" font-size="{size}" text-anchor="{anchor}"{turn}>{}</text>"#,
            at[0],
            at[1],
            escape(text)
        );
    }
    fn arrow(&mut self, tip: [f64; 2], dir: [f64; 2]) {
        // Closed filled arrowhead, 3 mm long, 15 degrees each side.
        let (l, w) = (3.0, 3.0 * 15f64.to_radians().tan());
        let base = [tip[0] - dir[0] * l, tip[1] - dir[1] * l];
        let side = [-dir[1] * w, dir[0] * w];
        let _ = writeln!(
            self.s,
            r#"<path d="M{:.2} {:.2}L{:.2} {:.2}L{:.2} {:.2}Z" fill="black"/>"#,
            tip[0],
            tip[1],
            base[0] + side[0],
            base[1] + side[1],
            base[0] - side[0],
            base[1] - side[1]
        );
    }
    /// A horizontal dimension between x0 and x1 at height y, from features at height `from`.
    fn dim_h(&mut self, x0: f64, x1: f64, from: f64, y: f64, value: &str) {
        let down = if y > from { 1.0 } else { -1.0 };
        for x in [x0, x1] {
            self.line([x, from + 1.0 * down], [x, y + 2.0 * down], NARROW);
        }
        self.line([x0, y], [x1, y], NARROW);
        self.arrow([x0, y], [-1.0, 0.0]);
        self.arrow([x1, y], [1.0, 0.0]);
        self.text([(x0 + x1) / 2.0, y - 1.0], 3.5, value, "middle", false);
    }
    /// A vertical dimension between y0 and y1 at x, from features at `from`; text reads
    /// from the right side of the sheet.
    fn dim_v(&mut self, y0: f64, y1: f64, from: f64, x: f64, value: &str) {
        let out = if x > from { 1.0 } else { -1.0 };
        for y in [y0, y1] {
            self.line([from + 1.0 * out, y], [x + 2.0 * out, y], NARROW);
        }
        self.line([x, y0], [x, y1], NARROW);
        self.arrow([x, y0], [0.0, -1.0]);
        self.arrow([x, y1], [0.0, 1.0]);
        self.text([x - 1.0, (y0 + y1) / 2.0], 3.5, value, "middle", true);
    }
}

/// The first-angle symbol: a truncated cone, small end left, and its end view to the right.
fn projection_symbol(svg: &mut Svg, at: [f64; 2]) {
    let [x, y] = at;
    let (r1, r2, len) = (1.5, 3.0, 6.0);
    let _ = writeln!(
        svg.s,
        r#"<path d="M{:.2} {:.2}L{:.2} {:.2}L{:.2} {:.2}L{:.2} {:.2}Z" fill="none" stroke="black" stroke-width="{NARROW}"/>"#,
        x,
        y - r1,
        x + len,
        y - r2,
        x + len,
        y + r2,
        x,
        y + r1
    );
    let cx = x + len + 4.0 + r2;
    for r in [r1, r2] {
        let _ = writeln!(
            svg.s,
            r#"<circle cx="{cx:.2}" cy="{y:.2}" r="{r}" fill="none" stroke="black" stroke-width="{NARROW}"/>"#
        );
    }
}

fn title_block(svg: &mut Svg, sheet: [f64; 2], info: &TitleBlock, scale: &str, name: &str) {
    let (w, h) = (BLOCK[0], BLOCK[1]);
    let x = sheet[0] - MARGIN - w;
    let y = sheet[1] - MARGIN - h;
    svg.rect(x, y, w, h, WIDE);
    let row = h / 4.0;
    // Columns: people and status | title and material | number, dates, scale, sheet.
    let (c1, c2) = (x + 50.0, x + 130.0);
    for cx in [c1, c2] {
        svg.line([cx, y], [cx, y + h], NARROW);
    }
    for r in 1..4 {
        let yy = y + r as f64 * row;
        svg.line([x, yy], [c1, yy], NARROW);
        svg.line([c2, yy], [x + w, yy], NARROW);
    }
    svg.line([c1, y + 2.0 * row], [c2, y + 2.0 * row], NARROW);
    svg.line([c1, y + 3.0 * row], [c2, y + 3.0 * row], NARROW);
    let split = c2 + 25.0;
    for r in 1..4 {
        let yy = y + r as f64 * row;
        svg.line([split, yy], [split, yy + row], NARROW);
    }
    let mut cell = |cx: f64, cy: f64, label: &str, value: &str, big: bool| {
        svg.text([cx + 1.0, cy + 2.4], 1.8, label, "start", false);
        let size = if big { 5.0 } else { 3.0 };
        let base = if big { cy + 12.0 } else { cy + 6.8 };
        svg.text([cx + 1.0, base], size, value, "start", false);
    };
    cell(x, y, "Created by", &info.created_by, false);
    cell(x, y + row, "Approved by", "-", false);
    cell(x, y + 2.0 * row, "Document type", "Part drawing", false);
    cell(
        x,
        y + 3.0 * row,
        "Document status",
        "Study, not released",
        false,
    );
    cell(c1, y, "Title", &info.title, true);
    cell(c1, y + 2.0 * row, "Material", &info.material, false);
    cell(c1, y + 3.0 * row, "Legal owner", &info.owner, false);
    cell(c2, y, "Identification number", &info.number, false);
    cell(c2, y + row, "Rev.", "A", false);
    cell(split, y + row, "Date of issue", &info.date, false);
    cell(c2, y + 2.0 * row, "Scale", scale, false);
    cell(c2, y + 3.0 * row, "Sheet", &format!("1/1  {name}"), false);
    cell(split, y + 3.0 * row, "Lang.", "en", false);
    projection_symbol(svg, [split + 3.0, y + 2.0 * row + 4.6]);
}

/// The drawing of a closed surface given in metres.
pub fn drawing(points: &[[f32; 3]], tris: &[[u32; 3]], info: &TitleBlock) -> Drawing {
    let p64: Vec<[f64; 3]> = points.iter().map(|p| p.map(|v| v as f64)).collect();
    let tri64: Vec<Tri> = tris.iter().map(|t| t.map(|i| p64[i as usize])).collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in &p64 {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    if p64.is_empty() {
        (lo, hi) = ([0.0; 3], [1e-3; 3]);
    }
    let size_mm = [0, 1, 2].map(|a| (hi[a] - lo[a]) * 1e3);
    let (sheet, sheet_name, k, scale_text) = choose(size_mm);
    let lines = Lines::new(&tri64);
    let x0 = MARGIN_LEFT + GAP;
    let y0 = MARGIN + GAP;
    let front_at = [x0, y0];
    let left_at = [x0 + size_mm[0] * k + GAP, y0];
    let above_at = [x0, y0 + size_mm[1] * k + GAP];
    let views = [(FRONT, front_at), (ABOVE, above_at), (LEFT, left_at)];
    let mut svg = Svg { s: String::new() };
    let _ = writeln!(
        svg.s,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}">"#,
        w = sheet[0],
        h = sheet[1]
    );
    let _ = writeln!(
        svg.s,
        r#"<rect width="{}" height="{}" fill="white"/>"#,
        sheet[0], sheet[1]
    );
    // Frame with the filing margin on the left.
    svg.rect(
        MARGIN_LEFT,
        MARGIN,
        sheet[0] - MARGIN_LEFT - MARGIN,
        sheet[1] - 2.0 * MARGIN,
        0.7,
    );
    let (mut nv, mut nh) = (0, 0);
    for (view, at) in views {
        let l = tidy(draw_view(&p64, tris, &lines, view, k, at, lo, hi));
        nv += l.visible.len();
        nh += l.hidden.len();
        let _ = writeln!(
            svg.s,
            r#"<path d="{}" fill="none" stroke="black" stroke-width="{NARROW}" stroke-dasharray="3 1"/>"#,
            path(&l.hidden)
        );
        let _ = writeln!(
            svg.s,
            r#"<path d="{}" fill="none" stroke="black" stroke-width="{WIDE}" stroke-linecap="round"/>"#,
            path(&l.visible)
        );
    }
    // Overall dimensions: width and height on the front view, depth on the side view.
    let (fw, fh, d) = (size_mm[0] * k, size_mm[1] * k, size_mm[2] * k);
    svg.dim_h(
        front_at[0],
        front_at[0] + fw,
        front_at[1],
        front_at[1] - 8.0,
        &mm(size_mm[0]),
    );
    svg.dim_v(
        front_at[1],
        front_at[1] + fh,
        front_at[0],
        front_at[0] - 8.0,
        &mm(size_mm[1]),
    );
    svg.dim_h(
        left_at[0],
        left_at[0] + d,
        left_at[1],
        left_at[1] - 8.0,
        &mm(size_mm[2]),
    );
    // Section A-A through the middle of the depth, seen from the front, beside the side view.
    let mid = 0.5 * (lo[2] + hi[2]);
    let sec_at = [left_at[0] + d + GAP, y0];
    let to_sec = |p: [f64; 2]| {
        [
            sec_at[0] + (p[0] - lo[0]) * 1e3 * k,
            sec_at[1] + (hi[1] - p[1]) * 1e3 * k,
        ]
    };
    let cut = slice(points, tris, 2, mid);
    let paper: Vec<Vec<[f64; 2]>> = cut
        .iter()
        .filter(|l| l.closed)
        .map(|l| l.points.iter().map(|p| to_sec(*p)).collect())
        .collect();
    for l in &paper {
        let mut dpath = String::new();
        for (i, p) in l.iter().enumerate() {
            let _ = write!(
                dpath,
                "{}{:.2} {:.2}",
                if i == 0 { "M" } else { "L" },
                p[0],
                p[1]
            );
        }
        dpath.push('Z');
        let _ = writeln!(
            svg.s,
            r#"<path d="{dpath}" fill="none" stroke="black" stroke-width="{WIDE}" stroke-linejoin="round"/>"#
        );
    }
    let _ = writeln!(
        svg.s,
        r#"<path d="{}" fill="none" stroke="black" stroke-width="0.18"/>"#,
        path(&hatch(&paper, 2.5))
    );
    if !paper.is_empty() {
        svg.text(
            [sec_at[0] + 0.5 * fw, sec_at[1] - 4.0],
            5.0,
            "A-A",
            "middle",
            false,
        );
        // The cutting plane on the top view: a chain line, wide at its ends, with arrows
        // pointing the way the section is seen and its letters.
        let y = above_at[1] + (mid - lo[2]) * 1e3 * k;
        let (xa, xb) = (above_at[0] - 6.0, above_at[0] + fw + 6.0);
        let _ = writeln!(
            svg.s,
            r#"<line x1="{xa:.2}" y1="{y:.2}" x2="{xb:.2}" y2="{y:.2}" stroke="black" stroke-width="{NARROW}" stroke-dasharray="8 1.5 1 1.5"/>"#
        );
        for (x, inward) in [(xa, 1.0), (xb, -1.0)] {
            svg.line([x, y], [x + inward * 5.0, y], WIDE);
            svg.line([x, y], [x, y - 6.0], NARROW);
            svg.arrow([x, y - 6.0], [0.0, -1.0]);
            svg.text([x - inward * 2.5, y - 4.0], 3.5, "A", "middle", false);
        }
    }
    // Round holes in the section: centre lines, diameter, and where the centre is.
    let mut holes = vec![];
    for (n, (_, c, dia)) in round_holes(&cut).into_iter().take(4).enumerate() {
        let at = to_sec(c);
        let r = 0.5 * dia * 1e3 * k;
        for (dx, dy) in [(1.0, 0.0), (0.0, 1.0)] {
            let_line_chain(&mut svg, at, dx, dy, r + 2.0);
        }
        let lean = std::f64::consts::FRAC_1_SQRT_2;
        let edge = [at[0] + r * lean, at[1] - r * lean];
        let tip = [edge[0] + 6.0, edge[1] - 6.0];
        svg.line(edge, tip, NARROW);
        svg.arrow(edge, [-lean, lean]);
        svg.line(tip, [tip[0] + 10.0, tip[1]], NARROW);
        let dia_mm = dia * 1e3;
        // Hatching stops behind the words (ISO 128-50): a white edge round the letters.
        let _ = writeln!(
            svg.s,
            r#"<text x="{:.2}" y="{:.2}" font-family="Arial" font-size="3.5" stroke="white" stroke-width="1.2" paint-order="stroke">Ø{}</text>"#,
            tip[0] + 1.0,
            tip[1] - 1.0,
            mm(dia_mm)
        );
        let off = 8.0 + 7.0 * n as f64;
        let (left, bottom) = (sec_at[0], sec_at[1] + fh);
        let from_left = (c[0] - lo[0]) * 1e3;
        let from_bottom = (c[1] - lo[1]) * 1e3;
        svg.dim_h(left, at[0], bottom, bottom + off, &mm(from_left));
        svg.dim_v(
            at[1],
            bottom,
            sec_at[0] + fw,
            sec_at[0] + fw + off,
            &mm(from_bottom),
        );
        holes.push(Hole {
            centre: [from_left, from_bottom],
            diameter: dia_mm,
        });
    }
    svg.text(
        [MARGIN_LEFT + 4.0, sheet[1] - MARGIN - BLOCK[1] - 4.0],
        3.5,
        "Dimensions in millimetres. First-angle projection.",
        "start",
        false,
    );
    title_block(&mut svg, sheet, info, scale_text, sheet_name);
    svg.s.push_str("</svg>\n");
    Drawing {
        svg: svg.s,
        sheet,
        sheet_name,
        scale: k,
        scale_text: scale_text.into(),
        visible_segments: nv,
        hidden_segments: nh,
        holes,
    }
}

/// A centre line (narrow chain) through `at` along (dx, dy), `half` long each way.
fn let_line_chain(svg: &mut Svg, at: [f64; 2], dx: f64, dy: f64, half: f64) {
    let _ = writeln!(
        svg.s,
        r#"<line x1="{:.2}" y1="{:.2}" x2="{:.2}" y2="{:.2}" stroke="black" stroke-width="{NARROW}" stroke-dasharray="6 1 1 1"/>"#,
        at[0] - dx * half,
        at[1] - dy * half,
        at[0] + dx * half,
        at[1] + dy * half
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dxf::tests::block;

    fn info() -> TitleBlock {
        TitleBlock {
            title: "Test block".into(),
            material: "Steel".into(),
            number: "TB-1".into(),
            date: "2026-12-02".into(),
            created_by: "toposimlite".into(),
            owner: "-".into(),
        }
    }

    #[test]
    fn scale_and_sheet_follow_the_part_size() {
        assert_eq!(choose([40.0, 20.0, 10.0]).3, "2:1");
        assert_eq!(choose([100.0, 60.0, 40.0]).3, "1:1");
        let (_, sheet, _, s) = choose([1000.0, 500.0, 300.0]);
        assert_eq!((sheet, s), ("A3", "1:10"));
        assert_eq!(mm(76.0), "76");
        assert_eq!(mm(16.04), "16");
        assert_eq!(mm(16.25), "16.3");
    }

    #[test]
    fn a_block_shows_only_its_outline_and_no_hidden_lines() {
        let (p, t) = block([0.0; 3], [0.04, 0.02, 0.01]);
        let d = drawing(&p, &t, &info());
        assert_eq!(d.scale_text, "2:1");
        assert_eq!(d.hidden_segments, 0, "a convex block hides nothing");
        // Four outline edges per view; the diagonals of each face are flat and not drawn.
        assert_eq!(d.visible_segments, 12);
        assert!(d.svg.contains(">40<") && d.svg.contains(">20<") && d.svg.contains(">10<"));
        assert!(d.svg.starts_with("<svg") && d.svg.trim_end().ends_with("</svg>"));
        assert!(d.svg.contains("Test block") && d.svg.contains("TB-1"));
    }

    #[test]
    fn a_hole_behind_the_front_face_is_dashed() {
        // A plate with a square pocket cut into its back: from the front, the pocket's edges
        // are behind the front face, so they are hidden.
        let (mut p, mut t) = block([0.0; 3], [0.04, 0.04, 0.01]);
        // Pocket as an inward box sharing nothing: a second body facing in, which is
        // enough for the visibility test.
        let (p2, t2) = block([0.015, 0.015, 0.0], [0.025, 0.025, 0.005]);
        let n = p.len() as u32;
        p.extend(p2);
        t.extend(t2.iter().map(|tr| [tr[0] + n, tr[2] + n, tr[1] + n]));
        let d = drawing(&p, &t, &info());
        let front = tidy(draw_view(
            &p.iter().map(|q| q.map(|v| v as f64)).collect::<Vec<_>>(),
            &t,
            &Lines::new(
                &t.iter()
                    .map(|tr| tr.map(|i| p[i as usize].map(|v| v as f64)))
                    .collect::<Vec<_>>(),
            ),
            FRONT,
            d.scale,
            [0.0, 0.0],
            [0.0; 3],
            [0.04, 0.04, 0.01],
        ));
        assert_eq!(front.hidden.len(), 4, "{:?}", front.hidden);
        assert_eq!(front.visible.len(), 4);
    }

    #[test]
    fn views_sit_in_first_angle_places() {
        // A tall thin block: the front view is tall, the view from above is short and below
        // it, the view from the left is to the right of the front view.
        let (p, t) = block([0.0; 3], [0.01, 0.04, 0.02]);
        let d = drawing(&p, &t, &info());
        let k = d.scale * 1e3;
        let lines = Lines::new(&[]);
        let pts: Vec<[f64; 3]> = p.iter().map(|q| q.map(|v| v as f64)).collect();
        let at = [0.0, 0.0];
        let (lo, hi) = ([0.0; 3], [0.01, 0.04, 0.02]);
        let ext = |v: &Lines2| {
            v.visible.iter().fold([0.0f64; 2], |m, s| {
                [m[0].max(s[0]).max(s[2]), m[1].max(s[1]).max(s[3])]
            })
        };
        let f = ext(&draw_view(&pts, &t, &lines, FRONT, d.scale, at, lo, hi));
        assert!((f[0] - 0.01 * k).abs() < 1e-6 && (f[1] - 0.04 * k).abs() < 1e-6);
        let a = ext(&draw_view(&pts, &t, &lines, ABOVE, d.scale, at, lo, hi));
        assert!((a[0] - 0.01 * k).abs() < 1e-6 && (a[1] - 0.02 * k).abs() < 1e-6);
        let l = ext(&draw_view(&pts, &t, &lines, LEFT, d.scale, at, lo, hi));
        assert!((l[0] - 0.02 * k).abs() < 1e-6 && (l[1] - 0.04 * k).abs() < 1e-6);
    }
}

#[cfg(test)]
mod section {
    use super::*;

    fn circle(c: [f64; 2], r: f64, n: usize) -> Vec<[f64; 2]> {
        (0..n)
            .map(|k| {
                let a = std::f64::consts::TAU * k as f64 / n as f64;
                [c[0] + r * a.cos(), c[1] + r * a.sin()]
            })
            .collect()
    }

    #[test]
    fn a_round_hole_is_found_and_a_square_corner_is_not() {
        let plate = Polyline {
            points: vec![[0.0, 0.0], [0.06, 0.0], [0.06, 0.04], [0.0, 0.04]],
            closed: true,
        };
        let hole = Polyline {
            points: circle([0.02, 0.025], 0.005, 40),
            closed: true,
        };
        let slot = Polyline {
            points: vec![
                [0.04, 0.01],
                [0.05, 0.01],
                [0.05, 0.03],
                [0.04, 0.03],
                [0.045, 0.031],
                [0.042, 0.02],
                [0.041, 0.015],
                [0.04, 0.012],
            ],
            closed: true,
        };
        let found = round_holes(&[plate, hole, slot]);
        assert_eq!(found.len(), 1);
        let (i, c, d) = found[0];
        assert_eq!(i, 1);
        assert!((c[0] - 0.02).abs() < 1e-9 && (c[1] - 0.025).abs() < 1e-9);
        assert!((d - 0.01).abs() < 1e-4, "{d}");
    }

    #[test]
    fn a_round_part_is_not_its_own_hole() {
        let disc = Polyline {
            points: circle([0.0, 0.0], 0.03, 60),
            closed: true,
        };
        let hole = Polyline {
            points: circle([0.01, 0.0], 0.004, 40),
            closed: true,
        };
        let found = round_holes(&[disc, hole]);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, 1);
    }

    #[test]
    fn hatching_covers_the_wall_and_leaves_the_hole_clear() {
        let outer = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 40.0], [0.0, 40.0]];
        let inner = vec![[10.0, 10.0], [30.0, 10.0], [30.0, 30.0], [10.0, 30.0]];
        let lines = hatch(&[outer.clone(), inner.clone()], 2.5);
        assert!(lines.len() > 30);
        for l in &lines {
            for t in [0.1, 0.5, 0.9] {
                let p = [l[0] + t * (l[2] - l[0]), l[1] + t * (l[3] - l[1])];
                assert!(inside(p, &outer) && !inside(p, &inner), "{p:?}");
            }
            // 45 degrees.
            assert!(((l[2] - l[0]) + (l[3] - l[1])).abs() < 1e-9);
        }
    }
}

#[cfg(test)]
mod folds {
    use super::*;

    /// A faceted surface can fold a little in front of its own outline; a triangle next to
    /// an edge does not hide that edge.
    #[test]
    fn a_neighbouring_triangle_does_not_hide_an_edge() {
        // Edge A-B is an open edge of the first triangle; the second shares A and leans
        // towards the viewer over part of A-B.
        let points: Vec<[f64; 3]> = vec![
            [0.0, 0.0, 0.0],
            [0.01, 0.0, 0.0],
            [0.005, -0.01, 0.0],
            [0.01, 0.005, 0.003],
            [0.005, -0.005, 0.003],
        ];
        let tris = vec![[0u32, 1, 2], [0, 3, 4]];
        let t64: Vec<Tri> = tris.iter().map(|t| t.map(|i| points[i as usize])).collect();
        let lines = Lines::new(&t64);
        let out = draw_view(
            &points, &tris, &lines, FRONT, 1.0, [0.0; 2], [-0.01; 3], [0.02; 3],
        );
        assert!(out.hidden.is_empty(), "{:?}", out.hidden);
        // A far triangle that is not a neighbour still hides it.
        let mut far = points.clone();
        far.extend([
            [0.002, 0.002, 0.005],
            [0.008, 0.002, 0.005],
            [0.005, -0.004, 0.005],
        ]);
        let mut ft = tris.clone();
        ft.push([5, 6, 7]);
        let f64t: Vec<Tri> = ft.iter().map(|t| t.map(|i| far[i as usize])).collect();
        let lines = Lines::new(&f64t);
        let out = draw_view(
            &far, &ft, &lines, FRONT, 1.0, [0.0; 2], [-0.01; 3], [0.02; 3],
        );
        assert!(!out.hidden.is_empty());
    }
}

#[cfg(test)]
mod ring {
    use super::*;
    use std::collections::HashMap;

    /// The sample ring (a torus seen along its axis in the front view): its outer and inner
    /// outlines are visible, and only the outlines of the far half are hidden behind it.
    #[test]
    fn the_sample_ring_has_clean_outlines() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/examples/ring.stl"
        ))
        .unwrap();
        let tris = topo_core::mesh::read(&bytes, "ring.stl").unwrap();
        let mut index: HashMap<[i64; 3], u32> = HashMap::new();
        let mut points: Vec<[f32; 3]> = vec![];
        let shared: Vec<[u32; 3]> = tris
            .iter()
            .map(|t| {
                t.map(|p| {
                    let k = p.map(|v| (v * 1e4).round() as i64);
                    *index.entry(k).or_insert_with(|| {
                        points.push(p.map(|v| (v * 1e-3) as f32));
                        points.len() as u32 - 1
                    })
                })
            })
            .collect();
        let lo = [0.0; 3];
        let hi = [0.076, 0.076, 0.016];
        let p64: Vec<[f64; 3]> = points.iter().map(|p| p.map(|v| v as f64)).collect();
        let t64: Vec<Tri> = shared.iter().map(|t| t.map(|i| p64[i as usize])).collect();
        let lines = Lines::new(&t64);
        let front = tidy(draw_view(
            &p64, &shared, &lines, FRONT, 1.0, [0.0; 2], lo, hi,
        ));
        let long = |s: &[[f64; 4]]| {
            s.iter()
                .map(|s| (s[2] - s[0]).hypot(s[3] - s[1]))
                .sum::<f64>()
        };
        // Outer and inner circles: 2 pi (38 + 22) mm, about 377 mm of outline.
        eprintln!(
            "front visible {:.0} mm, hidden {:.0} mm",
            long(&front.visible),
            long(&front.hidden)
        );
        assert!((long(&front.visible) - 377.0).abs() < 25.0);
        assert!(long(&front.hidden) < 10.0);
        // The whole sheet: the section through the ring's middle shows its 44 mm hole,
        // centred 38 mm from the left and bottom edges.
        let d = drawing(&points, &shared, &TitleBlock::default());
        assert_eq!(d.holes.len(), 1, "{:?}", d.holes);
        let h = d.holes[0];
        assert!((h.diameter - 44.0).abs() < 0.5, "{h:?}");
        assert!(
            (h.centre[0] - 38.0).abs() < 0.2 && (h.centre[1] - 38.0).abs() < 0.2,
            "{h:?}"
        );
        assert!(d.svg.contains("Ø44") && d.svg.contains(">A-A<"));
        if let Ok(path) = std::env::var("DUMP_SVG") {
            std::fs::write(path, &d.svg).unwrap();
        }
    }
}
