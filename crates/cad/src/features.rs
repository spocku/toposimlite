//! Features turned into the distance tree, in order.
#![allow(clippy::needless_range_loop)]
use crate::field::{
    add, cross, dot, mat_mul, norm, scale, sub, unit, Aabb, Blend, Leaf, Loft, Op, Piece, Shape2,
    Sweep, Tree, V3,
};
use crate::profile::{path, profile};
use crate::sketch::{solve, Status};
use topo_core::cad::{EndCondition, Entity, Feature, HoleKind, Model, Plane, Sketch};

/// A picked edge is the node whose operands are both within this many cells of zero.
const EDGE_CELLS: f64 = 1.5;
/// A picked corner of a profile within this many cells counts.
const CORNER_CELLS: f64 = 2.0;
/// Most copies a pattern makes.
const MAX_COPIES: usize = 1000;

/// What a feature does: a solid to add (and whether it cuts), or a whole new tree.
type Step = (Option<(Tree, bool)>, Option<Tree>);

pub(crate) struct Eval {
    pub tree: Tree,
    pub errors: Vec<(usize, String)>,
    pub statuses: Vec<(usize, Status)>,
}

/// The plane with unit, perpendicular axes.
fn frame(p: &Plane) -> Result<Plane, String> {
    let bad = || "The sketch plane is not valid.".to_string();
    let x = unit(p.x).ok_or_else(bad)?;
    let y = unit(sub(p.y, scale(x, dot(p.y, x)))).ok_or_else(bad)?;
    if !p.origin.iter().all(|v| v.is_finite()) {
        return Err(bad());
    }
    Ok(Plane {
        origin: p.origin,
        x,
        y,
    })
}

fn positive(v: f64, what: &str) -> Result<f64, String> {
    if v.is_finite() && v > 0.0 {
        Ok(v)
    } else {
        Err(format!("The {what} must be more than zero."))
    }
}

/// Model-wide size used for "through all": the diagonal of what exists, at least `own`.
fn model_size(tree: &Tree, own: f64) -> f64 {
    let b = tree.bounds();
    let d = if b.is_finite() { b.diagonal() } else { 0.0 };
    d.max(own).max(1e-6)
}

fn cell(tree: &Tree, resolution: usize) -> f64 {
    let b = tree.bounds();
    if b.is_empty() || !b.is_finite() {
        return 0.0;
    }
    let e = sub(b.hi, b.lo);
    e.iter().fold(0.0f64, |m, v| m.max(*v)) / resolution.clamp(8, 400) as f64
}

fn half(n: V3, through: V3) -> Tree {
    Tree::Leaf(Leaf::Half {
        n,
        o: dot(n, through),
    })
}

fn extrude(
    sk: &Sketch,
    depth: f64,
    end: EndCondition,
    reverse: bool,
    draft_deg: f64,
    tree: &Tree,
) -> Result<Tree, String> {
    let plane = frame(&sk.plane)?;
    let prof = profile(sk)?;
    let (plo, phi) = prof.bounds();
    let own = (phi[0] - plo[0]).hypot(phi[1] - plo[1]);
    let dir = if reverse { -1.0 } else { 1.0 };
    let (h0, h1) = match end {
        EndCondition::Blind => (0.0, positive(depth, "depth")?),
        EndCondition::MidPlane => {
            let d = positive(depth, "depth")?;
            (-d / 2.0, d / 2.0)
        }
        EndCondition::ThroughAll => (0.0, 2.0 * model_size(tree, own)),
    };
    if !(draft_deg.is_finite() && draft_deg.abs() < 89.0) {
        return Err("The draft angle must be between -89 and 89 degrees.".into());
    }
    let (tan, cos) = (draft_deg.to_radians().tan(), draft_deg.to_radians().cos());
    // Heights along the normal.
    let (w0, w1) = if dir > 0.0 { (h0, h1) } else { (-h1, -h0) };
    let grow = [h0, h1].iter().fold(0.0f64, |m, h| m.max(-h * tan));
    let n = plane.normal();
    let mut corners = vec![];
    for w in [w0, w1] {
        for uv in [
            [plo[0] - grow, plo[1] - grow],
            [phi[0] + grow, plo[1] - grow],
            [phi[0] + grow, phi[1] + grow],
            [plo[0] - grow, phi[1] + grow],
        ] {
            corners.push(add(plane.to_world(uv), scale(n, w)));
        }
    }
    let bounds = Aabb::of(corners);
    let prism = Tree::Leaf(Leaf::Prism {
        plane: plane.clone(),
        shape: Shape2::new(prof.loops, false),
        tan,
        cos,
        dir,
        bounds,
    });
    let o = plane.origin;
    let bottom = half(scale(n, -1.0), add(o, scale(n, w0)));
    let top = half(n, add(o, scale(n, w1)));
    // Start face first so each cap is its own two-operand node.
    let (first, second) = if dir > 0.0 {
        (bottom, top)
    } else {
        (top, bottom)
    };
    Ok(Tree::op(
        Op::Intersect,
        Tree::op(Op::Intersect, prism, first),
        second,
    ))
}

/// A turned 2D shape in (radius, axial) coordinates; `r_max` and the axial range give bounds.
fn turn(a: V3, axis: V3, shape: Shape2, degrees: f64) -> Result<Tree, String> {
    let axis = unit(axis).ok_or("The axis has no length.")?;
    let helper = if axis[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let e1 = unit(cross(axis, helper)).ok_or("The axis has no length.")?;
    turn_framed(a, axis, e1, shape, degrees)
}

fn turn_framed(a: V3, axis: V3, e1: V3, shape: Shape2, degrees: f64) -> Result<Tree, String> {
    let e2 = cross(axis, e1);
    let (lo, hi) = shape.bounds();
    let r = hi[0].max(0.0);
    let c0 = add(a, scale(axis, lo[1]));
    let c1 = add(a, scale(axis, hi[1]));
    let ext: V3 = std::array::from_fn(|k| r * (1.0 - axis[k] * axis[k]).max(0.0).sqrt());
    let bounds = Aabb::of([sub(c0, ext), add(c0, ext), sub(c1, ext), add(c1, ext)]);
    let leaf = Tree::Leaf(Leaf::Turn {
        a,
        axis,
        e1,
        e2,
        shape,
        bounds,
    });
    let deg = positive(degrees, "angle")?.min(360.0);
    if deg >= 360.0 - 1e-9 {
        return Ok(leaf);
    }
    let th = deg.to_radians();
    // Angle φ from e1 towards e2. Inside the first half-plane for φ in (0, π), the second
    // for φ in (θ − π, θ): sin(φ − θ) < 0.
    let h1 = half(scale(e2, -1.0), a);
    let h2 = half(sub(scale(e2, th.cos()), scale(e1, th.sin())), a);
    let wedge = Tree::op(
        if deg <= 180.0 {
            Op::Intersect
        } else {
            Op::Union
        },
        h1,
        h2,
    );
    Ok(Tree::op(Op::Intersect, leaf, wedge))
}

fn revolve(sk: &Sketch, axis: usize, degrees: f64) -> Result<Tree, String> {
    let plane = frame(&sk.plane)?;
    let Some(Entity::Line { a, b, .. }) = sk.entities.get(axis) else {
        return Err("The axis must be a line in the sketch.".into());
    };
    let (Some(&pa), Some(&pb)) = (sk.points.get(*a), sk.points.get(*b)) else {
        return Err("The axis must be a line in the sketch.".into());
    };
    let l = (pb[0] - pa[0]).hypot(pb[1] - pa[1]);
    if !(l.is_finite() && l > 0.0) {
        return Err("The axis has no length.".into());
    }
    let d = [(pb[0] - pa[0]) / l, (pb[1] - pa[1]) / l];
    let n2 = [-d[1], d[0]];
    let prof = profile(sk)?;
    let mut loops: Vec<Vec<[f64; 2]>> = prof
        .loops
        .iter()
        .map(|l| {
            l.iter()
                .map(|p| {
                    let q = [p[0] - pa[0], p[1] - pa[1]];
                    [q[0] * n2[0] + q[1] * n2[1], q[0] * d[0] + q[1] * d[1]]
                })
                .collect()
        })
        .collect();
    let (lo, hi) = Shape2::new(loops.clone(), false).bounds();
    let tol = 1e-9 * (hi[0] - lo[0]).hypot(hi[1] - lo[1]).max(1e-12);
    if lo[0] < -tol && hi[0] > tol {
        return Err("The profile must not cross the axis.".into());
    }
    let side = if hi[0] > tol { 1.0 } else { -1.0 };
    for p in loops.iter_mut().flatten() {
        p[0] *= side;
    }
    let a3 = plane.to_world(pa);
    let axis3 = sub(plane.to_world([pa[0] + d[0], pa[1] + d[1]]), a3);
    let e1 = scale(
        sub(plane.to_world([pa[0] + n2[0], pa[1] + n2[1]]), a3),
        side,
    );
    turn_framed(a3, axis3, e1, Shape2::new(loops, true), degrees)
}

fn hole(
    at: V3,
    normal: V3,
    diameter: f64,
    depth: Option<f64>,
    kind: &HoleKind,
    tree: &Tree,
) -> Result<Tree, String> {
    if !at.iter().all(|v| v.is_finite()) {
        return Err("The hole position is not valid.".into());
    }
    let n = unit(normal).ok_or("The hole direction is not valid.")?;
    let r = positive(diameter, "diameter")? / 2.0;
    let size = model_size(tree, diameter);
    let depth = match depth {
        Some(d) => positive(d, "depth")?,
        None => 2.0 * size,
    };
    let top = size;
    let mut l = vec![[0.0, -top]];
    match kind {
        HoleKind::Simple => l.extend([[r, -top], [r, depth]]),
        HoleKind::Counterbore {
            diameter: cd,
            depth: cdep,
        } => {
            let rc = positive(*cd, "counterbore diameter")? / 2.0;
            let cdep = positive(*cdep, "counterbore depth")?;
            if rc <= r {
                return Err("The counterbore must be wider than the hole.".into());
            }
            if cdep >= depth {
                return Err("The counterbore must be shallower than the hole.".into());
            }
            l.extend([[rc, -top], [rc, cdep], [r, cdep], [r, depth]]);
        }
        HoleKind::Countersink {
            diameter: sd,
            degrees,
        } => {
            let rs = positive(*sd, "countersink diameter")? / 2.0;
            if rs <= r {
                return Err("The countersink must be wider than the hole.".into());
            }
            if !(degrees.is_finite() && *degrees > 1.0 && *degrees < 179.0) {
                return Err("The countersink angle must be between 1 and 179 degrees.".into());
            }
            let sdep = (rs - r) / (degrees.to_radians() / 2.0).tan();
            if sdep >= depth {
                return Err("The countersink must be shallower than the hole.".into());
            }
            l.extend([[rs, -top], [rs, 0.0], [r, sdep], [r, depth]]);
        }
    }
    l.push([0.0, depth]);
    turn(at, scale(n, -1.0), Shape2::new(vec![l], true), 360.0)
}

fn sweep(prof_sk: &Sketch, path_sk: &Sketch) -> Result<Tree, String> {
    let plane = frame(&prof_sk.plane)?;
    let prof = profile(prof_sk)?;
    let mut pts = path(path_sk)?;
    if !pts.iter().flatten().all(|v| v.is_finite()) {
        return Err("The path is not valid.".into());
    }
    let (plo, phi) = prof.bounds();
    let tiny = 1e-9 * (phi[0] - plo[0]).hypot(phi[1] - plo[1]).max(1e-9);
    pts.dedup_by(|a, b| norm(sub(*a, *b)) <= tiny);
    if pts.len() < 2 {
        return Err("The path has no length.".into());
    }
    let closed = pts.len() > 3 && norm(sub(pts[0], *pts.last().unwrap())) <= tiny;
    if closed {
        let last = pts.len() - 1;
        pts[last] = pts[0];
    }
    let segs = pts.len() - 1;
    let tang: Vec<V3> = (0..segs)
        .map(|i| unit(sub(pts[i + 1], pts[i])).unwrap_or([1.0, 0.0, 0.0]))
        .collect();
    // Mitre plane normal at each path point.
    let mitre = |i: usize| -> Result<V3, String> {
        let (t_in, t_out) = if i == 0 {
            if !closed {
                return Ok(tang[0]);
            }
            (tang[segs - 1], tang[0])
        } else if i == segs {
            if !closed {
                return Ok(tang[segs - 1]);
            }
            (tang[segs - 1], tang[0])
        } else {
            (tang[i - 1], tang[i])
        };
        if dot(t_in, t_out) < -0.5 {
            return Err("The path turns back too sharply.".into());
        }
        Ok(unit(add(t_in, t_out)).unwrap_or(t_out))
    };
    let at3 = plane.to_local(pts[0]);
    let at = [at3[0], at3[1]];
    // First frame: the profile's axes squared to the path, then carried by reflections.
    let t0 = tang[0];
    let nn = unit(sub(plane.x, scale(t0, dot(plane.x, t0))))
        .or_else(|| unit(sub(plane.y, scale(t0, dot(plane.y, t0)))))
        .ok_or("The profile plane does not cross the path.")?;
    let bb = {
        let y = sub(plane.y, scale(t0, dot(plane.y, t0)));
        unit(sub(y, scale(nn, dot(y, nn)))).unwrap_or(cross(t0, nn))
    };
    let (mut n, mut b) = (nn, bb);
    let mut pieces = vec![];
    let mut max_stretch = 1.0f64;
    for i in 0..segs {
        if i > 0 {
            let m = unit(add(tang[i - 1], tang[i])).unwrap_or(tang[i]);
            let refl = |v: V3| sub(v, scale(m, 2.0 * dot(v, m)));
            // Reflection in the mitre plane: points on the plane keep their profile
            // coordinates, so neighbouring pieces meet exactly.
            n = refl(n);
            b = refl(b);
            n = sub(n, scale(tang[i], dot(n, tang[i])));
            b = sub(b, scale(tang[i], dot(b, tang[i])));
            n = unit(n).unwrap_or(n);
            b = unit(b).unwrap_or(b);
        }
        let ms = mitre(i)?;
        let me = mitre(i + 1)?;
        max_stretch = max_stretch
            .max(1.0 / dot(ms, tang[i]).max(0.5))
            .max(1.0 / dot(me, tang[i]).max(0.5));
        pieces.push(Piece {
            start: pts[i],
            end: pts[i + 1],
            t: tang[i],
            n,
            b,
            ms,
            me,
        });
    }
    let shape = Shape2::new(prof.loops, false);
    let reach = shape.reach(at);
    let bounds = Aabb::of(pts.iter().copied()).grow(reach * max_stretch * 1.5);
    Ok(Tree::Leaf(Leaf::Sweep(Box::new(Sweep {
        shape,
        at,
        reach,
        pieces,
        bounds,
    }))))
}

fn loft(sks: &[&Sketch]) -> Result<Tree, String> {
    if sks.len() < 2 {
        return Err("A loft needs at least two profiles.".into());
    }
    let first = frame(&sks[0].plane)?;
    let n = first.normal();
    let o = first.origin;
    let mut levels = vec![];
    let mut corners = vec![];
    let mut boxes: Vec<(f64, [V3; 4], f64, usize)> = vec![];
    for sk in sks {
        let pl = frame(&sk.plane)?;
        if norm(cross(pl.normal(), n)) > 1e-6 {
            return Err("Loft profiles must be on parallel planes.".into());
        }
        let prof = profile(sk)?;
        let w = dot(sub(pl.origin, o), n);
        let (lo, hi) = prof.bounds();
        let four = [lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]].map(|uv| pl.to_world(uv));
        corners.extend(four);
        let diag = (hi[0] - lo[0]).hypot(hi[1] - lo[1]);
        boxes.push((w, four, diag, prof.loops.len()));
        levels.push((w, pl, Shape2::new(prof.loops, false)));
    }
    levels.sort_by(|a, b| a.0.total_cmp(&b.0));
    let span = levels.last().unwrap().0 - levels[0].0;
    if levels
        .windows(2)
        .any(|w| w[1].0 - w[0].0 <= 1e-9 * span.max(1e-9))
        || span <= 0.0
    {
        return Err("Loft profiles must be on different planes.".into());
    }
    let (w0, w1) = (levels[0].0, levels.last().unwrap().0);
    // Every section's box at both ends, so the hull covers the whole loft.
    let all: Vec<V3> = corners
        .iter()
        .flat_map(|c| {
            let w = dot(sub(*c, o), n);
            [add(*c, scale(n, w0 - w)), add(*c, scale(n, w1 - w))]
        })
        .collect();
    let bounds = Aabb::of(all);
    // How fast the blended distance can change with height, from the section boxes; sections
    // with holes may differ by up to half their size anywhere.
    boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let lip = boxes
        .windows(2)
        .map(|w| {
            let mut d = (0..4)
                .map(|k| {
                    let v = sub(w[1].1[k], w[0].1[k]);
                    norm(sub(v, scale(n, dot(v, n))))
                })
                .fold(0.0f64, f64::max);
            if w[0].3 > 1 || w[1].3 > 1 {
                d += 0.5 * w[0].2.max(w[1].2);
            }
            (1.0 + (d / (w[1].0 - w[0].0)).powi(2)).sqrt()
        })
        .collect();
    Ok(Tree::Leaf(Leaf::Loft(Box::new(Loft {
        origin: o,
        n,
        levels,
        lip,
        bounds,
    }))))
}

fn rotation(axis: V3, ang: f64) -> [[f64; 3]; 3] {
    let (s, c) = ang.sin_cos();
    let [x, y, z] = axis;
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y - s * z, t * x * z + s * y],
        [t * x * y + s * z, t * y * y + c, t * y * z - s * x],
        [t * x * z - s * y, t * y * z + s * x, t * z * z + c],
    ]
}

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Rounds or chamfers each picked edge: the deciding two-operand node there, else the
/// profile corner the edge comes from.
fn blend_edges(tree: &Tree, edges: &[V3], b: Blend, resolution: usize) -> Result<Tree, String> {
    if edges.is_empty() {
        return Err("Pick at least one edge.".into());
    }
    let h = cell(tree, resolution);
    if h <= 0.0 {
        return Err("There is no part to change yet.".into());
    }
    let mut out = tree.clone();
    let lost = || "Edge not found; it may have moved. Pick it again.".to_string();
    for &p in edges {
        if !p.iter().all(|v| v.is_finite()) {
            return Err(lost());
        }
        let w = out.walk(p, EDGE_CELLS * h);
        let node = out.at_mut(&w.path);
        if w.at_node {
            if let Tree::Op {
                op,
                a,
                b: bt,
                blend,
                ..
            } = node
            {
                let size = match b {
                    Blend::Sharp => 0.0,
                    Blend::Round(r) | Blend::Chamfer(r) => r,
                };
                if *op != Op::Union && !room_for(*op, a, bt, w.local, size, h) {
                    return Err("The size is too big for this edge.".into());
                }
                *blend = b;
            }
            continue;
        }
        // A side edge of an extrusion or a circular edge of a revolve: a profile corner.
        let Tree::Leaf(leaf) = node else {
            return Err(lost());
        };
        let Some((shape, uv)) = leaf.shape_at(w.local) else {
            return Err(lost());
        };
        if !shape.blend_corner(uv, CORNER_CELLS * h, b)? {
            return Err(lost());
        }
    }
    Ok(out)
}

fn gradient(f: impl Fn(V3) -> f64, p: V3, eps: f64) -> Option<V3> {
    unit(std::array::from_fn(|k| {
        let mut e = [0.0; 3];
        e[k] = eps;
        f(add(p, e)) - f(sub(p, e))
    }))
}

/// Whether a blend of `size` fits at the edge point `p` of `a op b`: the material must
/// reach at least `size` along each face, away from the edge.
fn room_for(op: Op, a: &Tree, b: &Tree, p: V3, size: f64, h: f64) -> bool {
    let fb = |q: V3| {
        if op == Op::Subtract {
            -b.eval(q)
        } else {
            b.eval(q)
        }
    };
    let field = |q: V3| a.eval(q).max(fb(q));
    let eps = h * 1e-2;
    let (Some(na), Some(nb)) = (gradient(|q| a.eval(q), p, eps), gradient(fb, p, eps)) else {
        return true;
    };
    let start = sub(p, scale(add(na, nb), 0.25 * h));
    // Along each face: away from the other face's normal.
    [scale(nb, -1.0), scale(na, -1.0)].iter().all(|dir| {
        let mut t = 0.0;
        while t < size {
            let v = field(add(start, scale(*dir, t)));
            if v > 0.0 {
                return false;
            }
            t += (-v).max(0.25 * h);
        }
        true
    })
}

fn shell(tree: &Tree, faces: &[V3], t: f64, resolution: usize) -> Result<Tree, String> {
    let t = positive(t, "thickness")?;
    let h = cell(tree, resolution);
    if h <= 0.0 {
        return Err("There is no part to shell yet.".into());
    }
    let core = Tree::Grow {
        by: -t,
        child: Box::new(tree.clone()),
    };
    let mut cavity = core.clone();
    for &p in faces {
        if !p.iter().all(|v| v.is_finite())
            || tree.eval(p).abs().partial_cmp(&(CORNER_CELLS * h)) != Some(std::cmp::Ordering::Less)
        {
            return Err("Face not found; it may have moved. Pick it again.".into());
        }
        let n = gradient(|q| tree.eval(q), p, h * 1e-2)
            .ok_or("Face not found; it may have moved. Pick it again.")?;
        // Open only this face: the cavity's section just inside the face, carried out through
        // it, between 1.5t inside and 2t outside the face's plane.
        let o = dot(n, p);
        let section = Tree::Slide {
            n,
            o: o - 1.5 * t,
            child: Box::new(core.clone()),
        };
        let band = Tree::op(
            Op::Intersect,
            Tree::Leaf(Leaf::Half { n, o: o + 2.0 * t }),
            Tree::Leaf(Leaf::Half {
                n: scale(n, -1.0),
                o: -(o - 1.5 * t),
            }),
        );
        cavity = Tree::op(Op::Union, cavity, Tree::op(Op::Intersect, section, band));
    }
    Ok(Tree::op(Op::Subtract, tree.clone(), cavity))
}

fn copies(
    i: usize,
    model: &Model,
    kinds: &[Option<bool>],
    list: &[usize],
    maps: Vec<([[f64; 3]; 3], V3)>,
    tree: &Tree,
) -> Result<Tree, String> {
    if list.is_empty() {
        return Err("Pick at least one feature to copy.".into());
    }
    if maps.len() > MAX_COPIES {
        return Err(format!("At most {MAX_COPIES} copies can be made."));
    }
    let mut parts = vec![];
    for &f in list {
        if f >= i {
            return Err("A pattern can copy only features above it.".into());
        }
        match (kinds[f], tree.tagged(f)) {
            (Some(cut), Some((s, blend))) => parts.push((s.clone(), cut, blend)),
            _ => {
                return Err(format!(
                    "\"{}\" is not a built solid feature, so it cannot be copied.",
                    model.features[f].name
                ))
            }
        }
    }
    let mut out = tree.clone();
    for (r, t) in maps {
        if !r.iter().flatten().chain(&t).all(|v| v.is_finite()) {
            return Err("The pattern direction is not valid.".into());
        }
        for (s, cut, blend) in &parts {
            let m = Tree::Map {
                r,
                t,
                child: Box::new(s.clone()),
            };
            out = Tree::op(if *cut { Op::Subtract } else { Op::Union }, out, m);
            // The copy joins with the blend the original joins with (a later fillet).
            if let Tree::Op { blend: bl, .. } = &mut out {
                *bl = *blend;
            }
        }
    }
    Ok(out)
}

/// Evaluates features `0..=last`, skipping suppressed ones and ones with errors.
pub(crate) fn evaluate(model: &Model, last: usize) -> Eval {
    let nf = model.features.len();
    let mut ev = Eval {
        tree: Tree::Empty,
        errors: vec![],
        statuses: vec![],
    };
    let mut sketches: Vec<Option<Sketch>> = vec![None; nf];
    // Whether each built solid feature cuts.
    let mut kinds: Vec<Option<bool>> = vec![None; nf];
    let res = model.resolution;
    for i in 0..nf.min(last.saturating_add(1)) {
        let node = &model.features[i];
        if node.suppressed {
            continue;
        }
        if let Feature::Sketch(s) = &node.feature {
            let mut s = s.clone();
            let st = solve(&mut s);
            ev.statuses.push((i, st));
            sketches[i] = Some(s);
            continue;
        }
        let sketch = |k: usize| -> Result<&Sketch, String> {
            if k >= i {
                return Err("The sketch must come before this feature.".into());
            }
            sketches[k].as_ref().ok_or_else(|| {
                format!(
                    "\"{}\" is not a usable sketch.",
                    model
                        .features
                        .get(k)
                        .map(|n| n.name.as_str())
                        .unwrap_or("?")
                )
            })
        };
        let tree = &ev.tree;
        let too_many = match &node.feature {
            Feature::LinearPattern { count, .. } | Feature::CircularPattern { count, .. } => {
                *count > MAX_COPIES + 1
            }
            _ => false,
        };
        if too_many {
            ev.errors
                .push((i, format!("At most {MAX_COPIES} copies can be made.")));
            continue;
        }
        // A solid to add (and whether it cuts), or a whole new tree.
        let result: Result<Step, String> = (|| {
            Ok(match &node.feature {
                Feature::Sketch(_) | Feature::Plane(_) => (None, None),
                Feature::Extrude {
                    sketch: k,
                    depth,
                    end,
                    reverse,
                    draft_deg,
                    cut,
                } => (
                    Some((
                        extrude(sketch(*k)?, *depth, *end, *reverse, *draft_deg, tree)?,
                        *cut,
                    )),
                    None,
                ),
                Feature::Revolve {
                    sketch: k,
                    axis,
                    degrees,
                    cut,
                } => (Some((revolve(sketch(*k)?, *axis, *degrees)?, *cut)), None),
                Feature::Sweep {
                    profile: pk,
                    path: qk,
                    cut,
                } => (Some((sweep(sketch(*pk)?, sketch(*qk)?)?, *cut)), None),
                Feature::Loft { profiles, cut } => {
                    let sks = profiles
                        .iter()
                        .map(|k| sketch(*k))
                        .collect::<Result<Vec<_>, _>>()?;
                    (Some((loft(&sks)?, *cut)), None)
                }
                Feature::Hole {
                    at,
                    normal,
                    diameter,
                    depth,
                    kind,
                } => (
                    Some((hole(*at, *normal, *diameter, *depth, kind, tree)?, true)),
                    None,
                ),
                Feature::Fillet { edges, radius } => (
                    None,
                    Some(blend_edges(
                        tree,
                        edges,
                        Blend::Round(positive(*radius, "radius")?),
                        res,
                    )?),
                ),
                Feature::Chamfer { edges, distance } => (
                    None,
                    Some(blend_edges(
                        tree,
                        edges,
                        Blend::Chamfer(positive(*distance, "distance")?),
                        res,
                    )?),
                ),
                Feature::Shell {
                    open_faces,
                    thickness,
                } => (None, Some(shell(tree, open_faces, *thickness, res)?)),
                Feature::LinearPattern {
                    features,
                    dir,
                    count,
                    spacing,
                } => {
                    let d = unit(*dir).ok_or("The pattern direction is not valid.")?;
                    if !spacing.is_finite() {
                        return Err("The spacing is not valid.".into());
                    }
                    let maps = (1..*count)
                        .map(|k| (IDENTITY, scale(d, spacing * k as f64)))
                        .collect();
                    (None, Some(copies(i, model, &kinds, features, maps, tree)?))
                }
                Feature::CircularPattern {
                    features,
                    point,
                    axis,
                    count,
                    degrees,
                } => {
                    let ax = unit(*axis).ok_or("The pattern axis is not valid.")?;
                    if !degrees.is_finite() || *count == 0 {
                        return Err("The pattern angle is not valid.".into());
                    }
                    let step = if degrees.abs() >= 360.0 - 1e-9 {
                        360.0 / *count as f64
                    } else {
                        degrees / (*count as f64 - 1.0).max(1.0)
                    };
                    let maps = (1..*count)
                        .map(|k| {
                            let r = rotation(ax, (step * k as f64).to_radians());
                            (r, sub(*point, mat_mul(&r, *point)))
                        })
                        .collect();
                    (None, Some(copies(i, model, &kinds, features, maps, tree)?))
                }
                Feature::Mirror { features, plane } => {
                    let pl = frame(plane)?;
                    let n = pl.normal();
                    let r: [[f64; 3]; 3] = std::array::from_fn(|a| {
                        std::array::from_fn(|b| IDENTITY[a][b] - 2.0 * n[a] * n[b])
                    });
                    let t = scale(n, 2.0 * dot(pl.origin, n));
                    (
                        None,
                        Some(copies(i, model, &kinds, features, vec![(r, t)], tree)?),
                    )
                }
            })
        })();
        match result {
            Ok((Some((solid, cut)), _)) => {
                if cut && matches!(ev.tree, Tree::Empty) {
                    ev.errors.push((i, "There is nothing to cut.".into()));
                    continue;
                }
                let t = std::mem::replace(&mut ev.tree, Tree::Empty);
                let tagged = Tree::Tag {
                    feature: i,
                    child: Box::new(solid),
                };
                ev.tree = Tree::op(if cut { Op::Subtract } else { Op::Union }, t, tagged);
                kinds[i] = Some(cut);
            }
            Ok((None, Some(mut t))) => {
                t.refresh();
                ev.tree = t;
            }
            Ok((None, None)) => {}
            Err(e) => ev.errors.push((i, e)),
        }
    }
    ev
}
