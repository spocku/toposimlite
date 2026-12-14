//! Outlines of a part cut by a plane, written as DXF (release 12 text form), in millimetres.
//! R12 is the version every CAD and laser-cutting program still reads.
use std::collections::HashMap;
use std::fmt::Write;

/// A chain of points in the cutting plane (metres). Closed chains end where they start
/// without repeating the first point.
#[derive(Clone, Debug, PartialEq)]
pub struct Polyline {
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
}

/// Cuts a closed triangle surface with the plane `axis = at` and joins the pieces into
/// outlines. The other two axes, in order, become x and y of the outline.
pub fn slice(points: &[[f32; 3]], tris: &[[u32; 3]], axis: usize, at: f64) -> Vec<Polyline> {
    let (u, v) = match axis {
        0 => (1, 2),
        1 => (0, 2),
        _ => (0, 1),
    };
    // Each piece runs between two triangle edges; edges are named by their end points so
    // neighbouring triangles agree on where a crossing is.
    type Edge = (u32, u32);
    let key = |a: u32, b: u32| -> Edge { (a.min(b), a.max(b)) };
    let mut segs: Vec<(Edge, Edge)> = vec![];
    let mut place: HashMap<Edge, [f64; 2]> = HashMap::new();
    // A vertex exactly on the plane is nudged up, so every crossing is a clean edge crossing.
    let side = |i: u32| points[i as usize][axis] as f64 >= at;
    for t in tris {
        let up: Vec<bool> = t.iter().map(|&i| side(i)).collect();
        let n_up = up.iter().filter(|&&b| b).count();
        if n_up == 0 || n_up == 3 {
            continue;
        }
        let mut cut = vec![];
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            if up[k] != up[(k + 1) % 3] {
                let e = key(a, b);
                place.entry(e).or_insert_with(|| {
                    let (p, q) = (points[a as usize], points[b as usize]);
                    let s = (at - p[axis] as f64) / (q[axis] as f64 - p[axis] as f64);
                    let m = |c: usize| p[c] as f64 + s * (q[c] as f64 - p[c] as f64);
                    [m(u), m(v)]
                });
                cut.push(e);
            }
        }
        if cut.len() == 2 {
            segs.push((cut[0], cut[1]));
        }
    }
    // Join pieces end to end.
    let mut ends: HashMap<Edge, Vec<usize>> = HashMap::new();
    for (i, (a, b)) in segs.iter().enumerate() {
        ends.entry(*a).or_default().push(i);
        ends.entry(*b).or_default().push(i);
    }
    let mut used = vec![false; segs.len()];
    let mut out = vec![];
    for start in 0..segs.len() {
        if used[start] {
            continue;
        }
        used[start] = true;
        let (first, mut at_edge) = segs[start];
        let mut chain = vec![first, at_edge];
        let mut closed = false;
        loop {
            let next = ends[&at_edge].iter().copied().find(|&j| !used[j]);
            let Some(j) = next else { break };
            used[j] = true;
            let (a, b) = segs[j];
            at_edge = if a == at_edge { b } else { a };
            if at_edge == first {
                closed = true;
                break;
            }
            chain.push(at_edge);
        }
        if !closed {
            // Walk back from the start the other way to catch the rest of an open chain.
            let mut back = vec![];
            let mut e = first;
            while let Some(j) = ends[&e].iter().copied().find(|&j| !used[j]) {
                used[j] = true;
                let (a, b) = segs[j];
                e = if a == e { b } else { a };
                back.push(e);
            }
            back.reverse();
            back.extend(chain);
            chain = back;
        }
        out.push(Polyline {
            points: chain.iter().map(|e| place[e]).collect(),
            closed,
        });
    }
    out
}

/// A DXF file with one POLYLINE per outline, in millimetres, on layer "OUTLINE".
pub fn dxf(lines: &[Polyline]) -> String {
    let mut s = String::new();
    let mut pair = |code: i32, value: &str| {
        let _ = writeln!(s, "{code:>3}\n{value}");
    };
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in lines.iter().flat_map(|l| &l.points) {
        for a in 0..2 {
            lo[a] = lo[a].min(p[a] * 1e3);
            hi[a] = hi[a].max(p[a] * 1e3);
        }
    }
    if lines.is_empty() {
        lo = [0.0; 2];
        hi = [0.0; 2];
    }
    pair(0, "SECTION");
    pair(2, "HEADER");
    pair(9, "$ACADVER");
    pair(1, "AC1009");
    pair(9, "$INSUNITS");
    pair(70, "4");
    pair(9, "$EXTMIN");
    pair(10, &format!("{:.6}", lo[0]));
    pair(20, &format!("{:.6}", lo[1]));
    pair(9, "$EXTMAX");
    pair(10, &format!("{:.6}", hi[0]));
    pair(20, &format!("{:.6}", hi[1]));
    pair(0, "ENDSEC");
    pair(0, "SECTION");
    pair(2, "TABLES");
    pair(0, "TABLE");
    pair(2, "LAYER");
    pair(70, "1");
    pair(0, "LAYER");
    pair(2, "OUTLINE");
    pair(70, "0");
    pair(62, "7");
    pair(6, "CONTINUOUS");
    pair(0, "ENDTAB");
    pair(0, "ENDSEC");
    pair(0, "SECTION");
    pair(2, "ENTITIES");
    for l in lines {
        pair(0, "POLYLINE");
        pair(8, "OUTLINE");
        pair(66, "1");
        pair(70, if l.closed { "1" } else { "0" });
        for p in &l.points {
            pair(0, "VERTEX");
            pair(8, "OUTLINE");
            pair(10, &format!("{:.6}", p[0] * 1e3));
            pair(20, &format!("{:.6}", p[1] * 1e3));
        }
        pair(0, "SEQEND");
        pair(8, "OUTLINE");
    }
    pair(0, "ENDSEC");
    pair(0, "EOF");
    s
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A closed box surface with shared corner points.
    pub fn block(lo: [f32; 3], hi: [f32; 3]) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
        let p = (0..8)
            .map(|i| [0, 1, 2].map(|a| if i >> a & 1 == 1 { hi[a] } else { lo[a] }))
            .collect();
        let quads = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let t = quads
            .iter()
            .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
            .collect();
        (p, t)
    }

    /// A strict reader: group codes and values in pairs, sections closed, POLYLINEs made of
    /// VERTEX entries ended by SEQEND. Returns the outlines in millimetres.
    fn read(s: &str) -> Vec<(bool, Vec<[f64; 2]>)> {
        let lines: Vec<&str> = s.lines().collect();
        assert!(lines.len().is_multiple_of(2), "codes and values pair up");
        let pairs: Vec<(i32, &str)> = lines
            .chunks(2)
            .map(|c| (c[0].trim().parse().expect("a group code"), c[1]))
            .collect();
        assert_eq!(pairs.last(), Some(&(0, "EOF")));
        let opened = pairs.iter().filter(|p| **p == (0, "SECTION")).count();
        let closed = pairs.iter().filter(|p| **p == (0, "ENDSEC")).count();
        assert_eq!(opened, closed);
        let mut out = vec![];
        let mut i = 0;
        while i < pairs.len() {
            if pairs[i] == (0, "POLYLINE") {
                let mut flag = None;
                let mut pts = vec![];
                i += 1;
                while pairs[i].0 != 0 {
                    if pairs[i].0 == 70 {
                        flag = Some(pairs[i].1.trim() == "1");
                    }
                    i += 1;
                }
                while pairs[i] == (0, "VERTEX") {
                    let mut p = [f64::NAN; 2];
                    i += 1;
                    while pairs[i].0 != 0 {
                        match pairs[i].0 {
                            10 => p[0] = pairs[i].1.trim().parse().unwrap(),
                            20 => p[1] = pairs[i].1.trim().parse().unwrap(),
                            _ => {}
                        }
                        i += 1;
                    }
                    assert!(p.iter().all(|v| v.is_finite()));
                    pts.push(p);
                }
                assert_eq!(pairs[i], (0, "SEQEND"), "every polyline is ended");
                out.push((flag.expect("closed flag"), pts));
            }
            i += 1;
        }
        out
    }

    #[test]
    fn a_block_cuts_into_one_closed_rectangle() {
        let (p, t) = block([0.0; 3], [0.04, 0.02, 0.01]);
        let cut = slice(&p, &t, 2, 0.005);
        assert_eq!(cut.len(), 1);
        assert!(cut[0].closed);
        let got = read(&dxf(&cut));
        assert_eq!(got.len(), 1);
        let (closed, pts) = &got[0];
        assert!(closed);
        // Corners in millimetres; the diagonal crossings add points along the sides.
        for corner in [[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]] {
            assert!(
                pts.iter()
                    .any(|q| (q[0] - corner[0]).abs() < 1e-3 && (q[1] - corner[1]).abs() < 1e-3),
                "{corner:?} in {pts:?}"
            );
        }
        for q in pts {
            let on_side = q[0].abs() < 1e-3
                || (q[0] - 40.0).abs() < 1e-3
                || q[1].abs() < 1e-3
                || (q[1] - 20.0).abs() < 1e-3;
            assert!(on_side, "{q:?}");
        }
    }

    #[test]
    fn two_blocks_give_two_outlines_and_a_miss_gives_none() {
        let (mut p, mut t) = block([0.0; 3], [0.01; 3]);
        let (p2, t2) = block([0.02, 0.0, 0.0], [0.03, 0.01, 0.01]);
        let n = p.len() as u32;
        p.extend(p2);
        t.extend(t2.iter().map(|tr| tr.map(|i| i + n)));
        assert_eq!(slice(&p, &t, 2, 0.005).len(), 2);
        assert!(slice(&p, &t, 2, 0.5).is_empty());
        // An empty file is still a valid file.
        assert!(read(&dxf(&[])).is_empty());
    }

    #[test]
    fn cutting_along_x_uses_y_and_z() {
        let (p, t) = block([0.0; 3], [0.04, 0.02, 0.01]);
        let cut = slice(&p, &t, 0, 0.02);
        let pts = &cut[0].points;
        let max = pts
            .iter()
            .fold([0.0f64; 2], |m, q| [m[0].max(q[0]), m[1].max(q[1])]);
        assert!((max[0] - 0.02).abs() < 1e-6 && (max[1] - 0.01).abs() < 1e-6);
    }
}
