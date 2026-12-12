//! Closed 2D profiles and paths built from a sketch's entities.
use serde::{Deserialize, Serialize};
use std::f64::consts::TAU;
use topo_core::cad::{Entity, Sketch};

/// Largest chord error of a flattened arc, as a fraction of its radius.
const ARC_CHORD_ERROR: f64 = 1e-4;
/// Segments per span of a flattened spline.
const SPLINE_SEGMENTS: usize = 64;
/// End points closer than this fraction of the sketch size are joined.
const JOIN_TOL: f64 = 1e-9;

/// Closed loops of a sketch. Inside is decided by the even-odd rule over all loops, so a
/// loop inside another is a hole.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// Each loop is implicitly closed (the first point is not repeated).
    pub loops: Vec<Vec<[f64; 2]>>,
}

fn segment_distance(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let ap = [p[0] - a[0], p[1] - a[1]];
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 > 0.0 {
        ((ap[0] * ab[0] + ap[1] * ab[1]) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (ap[0] - t * ab[0]).hypot(ap[1] - t * ab[1])
}

fn crossings(p: [f64; 2], l: &[[f64; 2]]) -> usize {
    let mut n = 0;
    for i in 0..l.len() {
        let a = l[i];
        let b = l[(i + 1) % l.len()];
        if (a[1] > p[1]) != (b[1] > p[1]) {
            let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
            if x > p[0] {
                n += 1;
            }
        }
    }
    n
}

fn shoelace(l: &[[f64; 2]]) -> f64 {
    let mut a = 0.0;
    for i in 0..l.len() {
        let p = l[i];
        let q = l[(i + 1) % l.len()];
        a += p[0] * q[1] - q[0] * p[1];
    }
    a / 2.0
}

impl Profile {
    /// Signed distance to the nearest loop edge: negative inside.
    pub fn distance(&self, p: [f64; 2]) -> f64 {
        let mut d = f64::INFINITY;
        let mut cross = 0;
        for l in &self.loops {
            for i in 0..l.len() {
                d = d.min(segment_distance(p, l[i], l[(i + 1) % l.len()]));
            }
            cross += crossings(p, l);
        }
        if cross % 2 == 1 {
            -d
        } else {
            d
        }
    }

    /// (lowest, highest) corner of the box around all loops.
    pub fn bounds(&self) -> ([f64; 2], [f64; 2]) {
        let mut lo = [f64::INFINITY; 2];
        let mut hi = [f64::NEG_INFINITY; 2];
        for p in self.loops.iter().flatten() {
            for a in 0..2 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        (lo, hi)
    }

    /// Area inside by the even-odd rule: loops nested an odd number of times are holes.
    pub fn area(&self) -> f64 {
        let mut total = 0.0;
        for (i, l) in self.loops.iter().enumerate() {
            let Some(&first) = l.first() else { continue };
            let depth = self
                .loops
                .iter()
                .enumerate()
                .filter(|&(j, other)| j != i && crossings(first, other) % 2 == 1)
                .count();
            let a = shoelace(l).abs();
            total += if depth % 2 == 0 { a } else { -a };
        }
        total
    }
}

/// Diagonal of the box around the points the entities use (1 when there are none).
pub(crate) fn sketch_size(s: &Sketch) -> f64 {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut grow = |p: [f64; 2], r: f64| {
        for a in 0..2 {
            lo[a] = lo[a].min(p[a] - r);
            hi[a] = hi[a].max(p[a] + r);
        }
    };
    for e in &s.entities {
        let r = match e {
            Entity::Circle { r, .. } if r.is_finite() => r.abs(),
            _ => 0.0,
        };
        for i in entity_points(e) {
            if let Some(&p) = s.points.get(i) {
                if p[0].is_finite() && p[1].is_finite() {
                    grow(p, r);
                }
            }
        }
    }
    let d = (hi[0] - lo[0]).hypot(hi[1] - lo[1]);
    if d.is_finite() && d > 0.0 {
        d
    } else {
        1.0
    }
}

/// Point indices an entity refers to.
pub(crate) fn entity_points(e: &Entity) -> Vec<usize> {
    match e {
        Entity::Line { a, b, .. } => vec![*a, *b],
        Entity::Circle { c, .. } => vec![*c],
        Entity::Arc { c, a, b, .. } => vec![*c, *a, *b],
        Entity::Spline { pts, .. } => pts.clone(),
        Entity::Point { p } => vec![*p],
    }
}

pub(crate) fn is_construction(e: &Entity) -> bool {
    match e {
        Entity::Line { construction, .. }
        | Entity::Circle { construction, .. }
        | Entity::Arc { construction, .. }
        | Entity::Spline { construction, .. } => *construction,
        Entity::Point { .. } => true,
    }
}

/// Points along a counter-clockwise arc about `c` from angle `a0` through `sweep` radians.
pub(crate) fn arc_points(c: [f64; 2], r: f64, a0: f64, sweep: f64) -> Vec<[f64; 2]> {
    let step = 2.0 * (1.0 - ARC_CHORD_ERROR).acos();
    let n = ((sweep / step).ceil() as usize).max(1);
    (0..=n)
        .map(|i| {
            let t = a0 + sweep * i as f64 / n as f64;
            [c[0] + r * t.cos(), c[1] + r * t.sin()]
        })
        .collect()
}

/// Counter-clockwise sweep from `a` to `b` about `c`, in (0, 2π].
pub(crate) fn arc_sweep(c: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ta = (a[1] - c[1]).atan2(a[0] - c[0]);
    let tb = (b[1] - c[1]).atan2(b[0] - c[0]);
    let s = (tb - ta).rem_euclid(TAU);
    if s <= 1e-12 {
        TAU
    } else {
        s
    }
}

fn catmull_rom(p: &[[f64; 2]], closed: bool) -> Vec<[f64; 2]> {
    let n = p.len();
    let at = |i: isize| -> [f64; 2] {
        if closed {
            p[i.rem_euclid(n as isize) as usize]
        } else {
            p[i.clamp(0, n as isize - 1) as usize]
        }
    };
    let spans = if closed { n } else { n - 1 };
    let mut out = vec![p[0]];
    for i in 0..spans as isize {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        for k in 1..=SPLINE_SEGMENTS {
            let t = k as f64 / SPLINE_SEGMENTS as f64;
            let (t2, t3) = (t * t, t * t * t);
            out.push(std::array::from_fn(|a| {
                0.5 * (2.0 * p1[a]
                    + (p2[a] - p0[a]) * t
                    + (2.0 * p0[a] - 5.0 * p1[a] + 4.0 * p2[a] - p3[a]) * t2
                    + (3.0 * p1[a] - p0[a] - 3.0 * p2[a] + p3[a]) * t3)
            }));
        }
    }
    out
}

fn fmt(p: [f64; 2]) -> String {
    format!("({:.4}, {:.4})", p[0], p[1])
}

/// A polyline and whether it is closed.
pub(crate) type Chain = (Vec<[f64; 2]>, bool);

/// The entity as a polyline and whether it is closed on its own. `None` for points.
pub(crate) fn polyline(s: &Sketch, e: &Entity) -> Result<Option<Chain>, String> {
    let mut pts = Vec::new();
    for i in entity_points(e) {
        match s.points.get(i) {
            Some(p) if p[0].is_finite() && p[1].is_finite() => pts.push(*p),
            _ => return Err("The sketch refers to a point that does not exist.".into()),
        }
    }
    Ok(match e {
        Entity::Point { .. } => None,
        Entity::Line { .. } => Some((pts, false)),
        Entity::Circle { r, .. } => {
            if !(r.is_finite() && *r > 0.0) {
                return Err(format!("The circle at {} has no size.", fmt(pts[0])));
            }
            let mut l = arc_points(pts[0], *r, 0.0, TAU);
            l.pop();
            Some((l, true))
        }
        Entity::Arc { a, b, .. } => {
            let (c, pa, pb) = (pts[0], pts[1], pts[2]);
            let r = (pa[0] - c[0]).hypot(pa[1] - c[1]);
            if r <= 0.0 {
                return Err(format!("The arc at {} has no size.", fmt(c)));
            }
            let sweep = arc_sweep(c, pa, pb);
            let a0 = (pa[1] - c[1]).atan2(pa[0] - c[0]);
            let mut l = arc_points(c, r, a0, sweep);
            if a == b {
                l.pop();
                Some((l, true))
            } else {
                // End exactly on the end points so neighbours join.
                l[0] = pa;
                *l.last_mut().unwrap() = pb;
                Some((l, false))
            }
        }
        Entity::Spline { pts: idx, .. } => {
            if pts.len() < 2 {
                return Ok(None);
            }
            let closed = idx.len() > 2 && idx.first() == idx.last();
            if closed {
                pts.pop();
            }
            let mut l = catmull_rom(&pts, closed);
            if closed {
                l.pop();
            }
            Some((l, closed))
        }
    })
}

/// Non-construction entities joined end to end into chains: (points, closed).
fn chains(s: &Sketch) -> Result<Vec<Chain>, String> {
    let tol = JOIN_TOL * sketch_size(s);
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) <= tol;
    let mut done = Vec::new();
    let mut open: Vec<Vec<[f64; 2]>> = Vec::new();
    for e in &s.entities {
        if is_construction(e) {
            continue;
        }
        let Some((l, closed)) = polyline(s, e)? else {
            continue;
        };
        if closed {
            done.push((l, true));
        } else if near(l[0], *l.last().unwrap()) {
            return Err(format!(
                "The sketch has a zero-length line at {}.",
                fmt(l[0])
            ));
        } else {
            open.push(l);
        }
    }
    let mut used = vec![false; open.len()];
    for i in 0..open.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut cur = open[i].clone();
        // Grow at the tail, then at the head.
        for _ in 0..2 {
            loop {
                let end = *cur.last().unwrap();
                if cur.len() > 2 && near(end, cur[0]) {
                    break;
                }
                let next = (0..open.len()).find_map(|j| {
                    if used[j] {
                        None
                    } else if near(open[j][0], end) {
                        Some((j, false))
                    } else if near(*open[j].last().unwrap(), end) {
                        Some((j, true))
                    } else {
                        None
                    }
                });
                let Some((j, rev)) = next else { break };
                used[j] = true;
                let mut add = open[j].clone();
                if rev {
                    add.reverse();
                }
                cur.extend_from_slice(&add[1..]);
            }
            cur.reverse();
        }
        let closed = cur.len() > 2 && near(cur[0], *cur.last().unwrap());
        if closed {
            cur.pop();
        }
        done.push((cur, closed));
    }
    Ok(done)
}

/// The closed loops of the sketch's non-construction entities.
pub fn profile(s: &Sketch) -> Result<Profile, String> {
    let mut loops = Vec::new();
    for (l, closed) in chains(s)? {
        if !closed {
            return Err(format!("The sketch has an open end at {}.", fmt(l[0])));
        }
        if shoelace(&l).abs() > 0.0 && l.len() >= 3 {
            loops.push(l);
        }
    }
    if loops.is_empty() {
        return Err("The sketch has no closed shape.".into());
    }
    Ok(Profile { loops })
}

/// The sketch's one chain of non-construction entities in world coordinates, for sweeps.
/// A closed chain repeats its first point at the end.
pub fn path(s: &Sketch) -> Result<Vec<[f64; 3]>, String> {
    let mut c = chains(s)?;
    if c.is_empty() {
        return Err("The sketch has no path.".into());
    }
    if c.len() > 1 {
        return Err("The path must be one connected chain.".into());
    }
    let (mut l, closed) = c.remove(0);
    if closed {
        l.push(l[0]);
    }
    Ok(l.into_iter().map(|p| s.plane.to_world(p)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use topo_core::cad::{Constraint, Plane};

    fn line(a: usize, b: usize) -> Entity {
        Entity::Line {
            a,
            b,
            construction: false,
        }
    }
    fn sketch(points: Vec<[f64; 2]>, entities: Vec<Entity>) -> Sketch {
        Sketch {
            plane: Plane::front(),
            on: "Front".into(),
            points,
            entities,
            constraints: Vec::<Constraint>::new(),
        }
    }
    fn rectangle() -> Sketch {
        sketch(
            vec![[0.0, 0.0], [0.04, 0.0], [0.04, 0.02], [0.0, 0.02]],
            vec![line(0, 1), line(1, 2), line(2, 3), line(3, 0)],
        )
    }

    #[test]
    fn circle_inside_rectangle_is_a_hole() {
        let mut s = rectangle();
        s.points.push([0.02, 0.01]);
        let r = 0.005;
        s.entities.push(Entity::Circle {
            c: 4,
            r,
            construction: false,
        });
        let p = profile(&s).unwrap();
        assert_eq!(p.loops.len(), 2);
        assert!(p.distance([0.02, 0.01]) > 0.0);
        assert!(p.distance([0.005, 0.01]) < 0.0);
        assert!(p.distance([0.05, 0.01]) > 0.0);
        assert!((p.distance([0.005, 0.01]) + 0.005).abs() < 1e-12);
        let expected = 0.04 * 0.02 - std::f64::consts::PI * r * r;
        assert!(
            ((p.area() - expected) / expected).abs() < 1e-3,
            "{}",
            p.area()
        );
        let (lo, hi) = p.bounds();
        assert!(lo[0].abs() < 1e-12 && (hi[1] - 0.02).abs() < 1e-12);
    }

    #[test]
    fn open_profile_is_an_error_not_a_panic() {
        let mut s = rectangle();
        s.entities.pop();
        let e = profile(&s).unwrap_err();
        assert!(e.starts_with("The sketch has an open end at ("), "{e}");
        let empty = sketch(vec![], vec![]);
        assert_eq!(
            profile(&empty).unwrap_err(),
            "The sketch has no closed shape."
        );
        let mut construction = rectangle();
        for e in &mut construction.entities {
            if let Entity::Line { construction, .. } = e {
                *construction = true;
            }
        }
        assert_eq!(
            profile(&construction).unwrap_err(),
            "The sketch has no closed shape."
        );
        let zero = sketch(vec![[0.0, 0.0], [0.0, 0.0]], vec![line(0, 1)]);
        assert!(profile(&zero).is_err());
        let bad = sketch(vec![[0.0, 0.0]], vec![line(0, 7)]);
        assert!(profile(&bad).is_err());
    }

    #[test]
    fn arcs_and_splines_flatten_into_loops() {
        // Half disc: a line and a counter-clockwise arc.
        let s = sketch(
            vec![[0.01, 0.0], [-0.01, 0.0], [0.0, 0.0]],
            vec![
                Entity::Arc {
                    c: 2,
                    a: 0,
                    b: 1,
                    construction: false,
                },
                line(1, 0),
            ],
        );
        let area = profile(&s).unwrap().area();
        let expected = std::f64::consts::PI * 1e-4 / 2.0;
        assert!(((area - expected) / expected).abs() < 1e-3, "{area}");
        // A closed spline gives one loop.
        let s = sketch(
            vec![[0.0, 0.0], [0.01, 0.0], [0.01, 0.01], [0.0, 0.01]],
            vec![Entity::Spline {
                pts: vec![0, 1, 2, 3, 0],
                construction: false,
            }],
        );
        let p = profile(&s).unwrap();
        assert_eq!(p.loops.len(), 1);
        assert!(p.distance([0.005, 0.005]) < 0.0);
    }

    #[test]
    fn path_is_one_chain_in_world_coordinates() {
        let mut s = sketch(
            vec![[0.0, 0.0], [0.01, 0.0], [0.01, 0.02]],
            vec![line(1, 2), line(0, 1)],
        );
        s.plane = Plane::top();
        let p = path(&s).unwrap();
        assert_eq!(p.len(), 3);
        let ends = [p[0], p[2]];
        assert!(ends.contains(&[0.0, 0.0, 0.0]));
        assert!(ends.contains(&[0.01, 0.0, -0.02]));
        s.entities.push(Entity::Circle {
            c: 0,
            r: 0.1,
            construction: false,
        });
        assert!(path(&s).is_err());
        assert!(path(&sketch(vec![], vec![])).is_err());
    }
}
