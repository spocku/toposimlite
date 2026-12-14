//! The distance tree: leaves are 2D shapes swept, turned or blended through space and flat
//! half-spaces; inner nodes are booleans with an optional round or chamfer blend. Negative
//! inside, roughly the distance to the surface outside.
#![allow(clippy::needless_range_loop)]
use std::f64::consts::FRAC_1_SQRT_2;
use topo_core::cad::Plane;

pub type V3 = [f64; 3];

/// The field far from everything: no material.
pub const FAR: f64 = 1e6;

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
/// `a` scaled to length 1, or `None` when it has no usable length.
pub fn unit(a: V3) -> Option<V3> {
    let l = norm(a);
    (l.is_finite() && l > 1e-300).then(|| scale(a, 1.0 / l))
}

/// An axis-aligned box; `lo > hi` on some axis means empty.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub lo: V3,
    pub hi: V3,
}

impl Aabb {
    pub const FULL: Aabb = Aabb {
        lo: [f64::NEG_INFINITY; 3],
        hi: [f64::INFINITY; 3],
    };
    pub const EMPTY: Aabb = Aabb {
        lo: [f64::INFINITY; 3],
        hi: [f64::NEG_INFINITY; 3],
    };
    pub fn of(points: impl IntoIterator<Item = V3>) -> Aabb {
        let mut b = Aabb::EMPTY;
        for p in points {
            for a in 0..3 {
                b.lo[a] = b.lo[a].min(p[a]);
                b.hi[a] = b.hi[a].max(p[a]);
            }
        }
        b
    }
    pub fn is_empty(&self) -> bool {
        (0..3).any(|a| {
            self.lo[a]
                .partial_cmp(&self.hi[a])
                .is_none_or(|o| o.is_gt())
        })
    }
    pub fn is_finite(&self) -> bool {
        self.lo.iter().chain(&self.hi).all(|v| v.is_finite())
    }
    pub fn union(&self, o: &Aabb) -> Aabb {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Aabb {
            lo: std::array::from_fn(|a| self.lo[a].min(o.lo[a])),
            hi: std::array::from_fn(|a| self.hi[a].max(o.hi[a])),
        }
    }
    pub fn intersect(&self, o: &Aabb) -> Aabb {
        let b = Aabb {
            lo: std::array::from_fn(|a| self.lo[a].max(o.lo[a])),
            hi: std::array::from_fn(|a| self.hi[a].min(o.hi[a])),
        };
        if b.is_empty() {
            Aabb::EMPTY
        } else {
            b
        }
    }
    pub fn grow(&self, d: f64) -> Aabb {
        if self.is_empty() {
            return *self;
        }
        Aabb {
            lo: self.lo.map(|v| v - d),
            hi: self.hi.map(|v| v + d),
        }
    }
    /// Length of the diagonal (0 when empty).
    pub fn diagonal(&self) -> f64 {
        if self.is_empty() {
            0.0
        } else {
            norm(sub(self.hi, self.lo))
        }
    }
    pub fn corners(&self) -> [V3; 8] {
        std::array::from_fn(|c| {
            std::array::from_fn(|a| {
                if c >> a & 1 == 0 {
                    self.lo[a]
                } else {
                    self.hi[a]
                }
            })
        })
    }
}

// ------------------------------------------------------------------------------ 2D shapes

/// Closed loops in 2D, inside by the even-odd rule. Segments flagged in `skip` count for
/// inside/outside but not for the distance: the axis edge of a turned profile is not a face.
#[derive(Clone, Debug, PartialEq)]
pub struct Shape2 {
    pub loops: Vec<Vec<[f64; 2]>>,
    /// Skip segments lying on x = 0 (the axis of a turned shape).
    pub on_axis: bool,
    skip: Vec<Vec<bool>>,
}

fn seg_dist2(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let ap = [p[0] - a[0], p[1] - a[1]];
    let l2 = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if l2 > 0.0 {
        ((ap[0] * ab[0] + ap[1] * ab[1]) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let d = [ap[0] - t * ab[0], ap[1] - t * ab[1]];
    d[0] * d[0] + d[1] * d[1]
}

fn len2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

impl Shape2 {
    pub fn new(loops: Vec<Vec<[f64; 2]>>, on_axis: bool) -> Self {
        let mut s = Self {
            loops,
            on_axis,
            skip: vec![],
        };
        s.refresh();
        s
    }

    fn refresh(&mut self) {
        let (lo, hi) = self.bounds();
        let tol = 1e-9 * len2(lo, hi).max(1e-12);
        let on_axis = self.on_axis;
        self.skip = self
            .loops
            .iter()
            .map(|l| {
                (0..l.len())
                    .map(|i| {
                        let (a, b) = (l[i], l[(i + 1) % l.len()]);
                        on_axis && a[0].abs() <= tol && b[0].abs() <= tol
                    })
                    .collect()
            })
            .collect();
    }

    /// Signed distance to the nearest edge that is a face: negative inside.
    pub fn distance(&self, p: [f64; 2]) -> f64 {
        let mut d2 = f64::INFINITY;
        let mut inside = false;
        for (l, skip) in self.loops.iter().zip(&self.skip) {
            let n = l.len();
            if n < 2 {
                continue;
            }
            let mut j = n - 1;
            for i in 0..n {
                let (a, b) = (l[j], l[i]);
                if (a[1] > p[1]) != (b[1] > p[1]) {
                    let x = a[0] + (p[1] - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                    if x > p[0] {
                        inside = !inside;
                    }
                }
                if !skip[j] {
                    d2 = d2.min(seg_dist2(p, a, b));
                }
                j = i;
            }
        }
        let d = if d2.is_finite() { d2.sqrt() } else { FAR };
        if inside {
            -d
        } else {
            d
        }
    }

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

    /// Largest distance of a loop point from `c`.
    pub fn reach(&self, c: [f64; 2]) -> f64 {
        self.loops
            .iter()
            .flatten()
            .fold(0.0f64, |m, p| m.max(len2(*p, c)))
    }

    /// Rounds (radius) or cuts (chamfer distance) the sharpest corner within `within` of `near`.
    /// `Ok(false)` when there is no corner there.
    pub fn blend_corner(&mut self, near: [f64; 2], within: f64, b: Blend) -> Result<bool, String> {
        let mut best: Option<(usize, usize, f64)> = None;
        for (li, l) in self.loops.iter().enumerate() {
            let n = l.len();
            if n < 3 {
                continue;
            }
            for i in 0..n {
                let (a, p, c) = (l[(i + n - 1) % n], l[i], l[(i + 1) % n]);
                let d = len2(p, near);
                if d > within {
                    continue;
                }
                let u1 = [a[0] - p[0], a[1] - p[1]];
                let u2 = [c[0] - p[0], c[1] - p[1]];
                let (l1, l2) = (u1[0].hypot(u1[1]), u2[0].hypot(u2[1]));
                if l1 <= 0.0 || l2 <= 0.0 {
                    continue;
                }
                // Turn angle between the incoming and outgoing directions.
                let cosang = ((u1[0] * u2[0] + u1[1] * u2[1]) / (l1 * l2)).clamp(-1.0, 1.0);
                if cosang < -(5f64.to_radians().cos()) {
                    continue; // nearly straight: a point of a flattened curve
                }
                if best.is_none_or(|(_, _, bd)| d < bd) {
                    best = Some((li, i, d));
                }
            }
        }
        let Some((li, i, _)) = best else {
            return Ok(false);
        };
        let l = &self.loops[li];
        let n = l.len();
        let (a, p, c) = (l[(i + n - 1) % n], l[i], l[(i + 1) % n]);
        let (l1, l2) = (len2(a, p), len2(c, p));
        let u1 = [(a[0] - p[0]) / l1, (a[1] - p[1]) / l1];
        let u2 = [(c[0] - p[0]) / l2, (c[1] - p[1]) / l2];
        let phi = (u1[0] * u2[0] + u1[1] * u2[1]).clamp(-1.0, 1.0).acos();
        let too_big = || Err("The size is too big for this edge.".to_string());
        let pts: Vec<[f64; 2]> = match b {
            Blend::Sharp => return Ok(true),
            Blend::Chamfer(c0) => {
                if !(c0 > 0.0 && c0.is_finite()) || c0 >= l1 || c0 >= l2 {
                    return too_big();
                }
                vec![
                    [p[0] + u1[0] * c0, p[1] + u1[1] * c0],
                    [p[0] + u2[0] * c0, p[1] + u2[1] * c0],
                ]
            }
            Blend::Round(r) => {
                let t = r / (phi / 2.0).tan();
                if !(r > 0.0 && t.is_finite()) || t >= l1 || t >= l2 {
                    return too_big();
                }
                let bis = [u1[0] + u2[0], u1[1] + u2[1]];
                let bl = bis[0].hypot(bis[1]);
                let k = r / (phi / 2.0).sin() / bl;
                let ctr = [p[0] + bis[0] * k, p[1] + bis[1] * k];
                let t1 = [p[0] + u1[0] * t, p[1] + u1[1] * t];
                let t2 = [p[0] + u2[0] * t, p[1] + u2[1] * t];
                let a1 = (t1[1] - ctr[1]).atan2(t1[0] - ctr[0]);
                let a2 = (t2[1] - ctr[1]).atan2(t2[0] - ctr[0]);
                let mut da = a2 - a1;
                while da > std::f64::consts::PI {
                    da -= std::f64::consts::TAU;
                }
                while da < -std::f64::consts::PI {
                    da += std::f64::consts::TAU;
                }
                let step = 2.0 * (1.0 - 1e-4f64).acos();
                let m = ((da.abs() / step).ceil() as usize).clamp(1, 4096);
                (0..=m)
                    .map(|k| {
                        let ang = a1 + da * k as f64 / m as f64;
                        [ctr[0] + r * ang.cos(), ctr[1] + r * ang.sin()]
                    })
                    .collect()
            }
        };
        self.loops[li].splice(i..=i, pts);
        self.refresh();
        Ok(true)
    }
}

// ------------------------------------------------------------------------------- leaves

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Blend {
    Sharp,
    Round(f64),
    Chamfer(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Union,
    Subtract,
    Intersect,
}

/// One straight piece of a sweep: the profile carried along `t`, cut by the mitre planes at
/// both ends (`dot(q - start, ms) >= 0` and `dot(q - end, me) <= 0`).
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub start: V3,
    pub end: V3,
    pub t: V3,
    pub n: V3,
    pub b: V3,
    pub ms: V3,
    pub me: V3,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sweep {
    pub shape: Shape2,
    /// Where the path sits in the profile's 2D coordinates.
    pub at: [f64; 2],
    /// Farthest profile point from `at`.
    pub reach: f64,
    pub pieces: Vec<Piece>,
    pub bounds: Aabb,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Loft {
    pub origin: V3,
    pub n: V3,
    /// Height along `n`, plane and shape of each section, lowest first.
    pub levels: Vec<(f64, Plane, Shape2)>,
    /// Per gap between levels: the blended distance is divided by this so it never changes
    /// faster than the real distance (a steep loft would otherwise fool the coarse pass).
    pub lip: Vec<f64>,
    pub bounds: Aabb,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Leaf {
    /// `dot(n, p) - o`: inside where negative.
    Half {
        n: V3,
        o: f64,
    },
    /// A 2D shape swept along its plane's normal without end. With draft the shape shrinks by
    /// `tan` per unit of height `dir * w`, and the distance is scaled by `cos`.
    Prism {
        plane: Plane,
        shape: Shape2,
        tan: f64,
        cos: f64,
        dir: f64,
        bounds: Aabb,
    },
    /// A 2D shape in (radius, axial) coordinates turned about the axis through `a` along `axis`;
    /// `e1`, `e2` complete the frame (angle 0 along `e1`).
    Turn {
        a: V3,
        axis: V3,
        e1: V3,
        e2: V3,
        shape: Shape2,
        bounds: Aabb,
    },
    Sweep(Box<Sweep>),
    Loft(Box<Loft>),
}

impl Leaf {
    pub fn eval(&self, p: V3) -> f64 {
        match self {
            Leaf::Half { n, o } => dot(*n, p) - o,
            Leaf::Prism {
                plane,
                shape,
                tan,
                cos,
                dir,
                ..
            } => {
                let l = plane.to_local(p);
                (shape.distance([l[0], l[1]]) + dir * l[2] * tan) * cos
            }
            Leaf::Turn {
                a,
                axis,
                e1,
                e2,
                shape,
                ..
            } => {
                let q = sub(p, *a);
                let r = dot(q, *e1).hypot(dot(q, *e2));
                shape.distance([r, dot(q, *axis)])
            }
            Leaf::Sweep(s) => s.eval(p),
            Leaf::Loft(l) => l.eval(p),
        }
    }

    pub fn bounds(&self) -> Aabb {
        match self {
            Leaf::Half { .. } => Aabb::FULL,
            Leaf::Prism { bounds, .. } | Leaf::Turn { bounds, .. } => *bounds,
            Leaf::Sweep(s) => s.bounds,
            Leaf::Loft(l) => l.bounds,
        }
    }

    /// The 2D shape and the point in its coordinates, for rounding a corner of the profile.
    pub fn shape_at(&mut self, p: V3) -> Option<(&mut Shape2, [f64; 2])> {
        match self {
            Leaf::Prism { plane, shape, .. } => {
                let l = plane.to_local(p);
                Some((shape, [l[0], l[1]]))
            }
            Leaf::Turn {
                a,
                axis,
                e1,
                e2,
                shape,
                ..
            } => {
                let q = sub(p, *a);
                let r = dot(q, *e1).hypot(dot(q, *e2));
                let t = dot(q, *axis);
                Some((shape, [r, t]))
            }
            _ => None,
        }
    }
}

impl Sweep {
    fn eval(&self, q: V3) -> f64 {
        let mut best = FAR;
        for pc in &self.pieces {
            let planes = (-dot(sub(q, pc.start), pc.ms)).max(dot(sub(q, pc.end), pc.me));
            if planes >= best {
                continue;
            }
            let x = sub(q, pc.start);
            let along = dot(x, pc.t);
            let perp = (dot(x, x) - along * along).max(0.0).sqrt();
            if planes.max(perp - self.reach) >= best {
                continue;
            }
            let u = [self.at[0] + dot(x, pc.n), self.at[1] + dot(x, pc.b)];
            best = best.min(self.shape.distance(u).max(planes));
        }
        best
    }
}

impl Loft {
    fn eval(&self, q: V3) -> f64 {
        let w = dot(sub(q, self.origin), self.n);
        let lv = &self.levels;
        let last = lv.len() - 1;
        let cap = (lv[0].0 - w).max(w - lv[last].0);
        let i = lv[..last]
            .iter()
            .rposition(|l| l.0 <= w)
            .unwrap_or(0)
            .min(last - 1);
        let (w0, p0, s0) = &lv[i];
        let (w1, p1, s1) = &lv[i + 1];
        let t = ((w - w0) / (w1 - w0)).clamp(0.0, 1.0);
        let l0 = p0.to_local(q);
        let l1 = p1.to_local(q);
        let d = s0.distance([l0[0], l0[1]]) * (1.0 - t) + s1.distance([l1[0], l1[1]]) * t;
        (d / self.lip.get(i).copied().unwrap_or(1.0).max(1.0)).max(cap)
    }
}

// --------------------------------------------------------------------------------- tree

#[derive(Clone, Debug, PartialEq)]
pub enum Tree {
    Empty,
    Leaf(Leaf),
    Op {
        op: Op,
        blend: Blend,
        a: Box<Tree>,
        b: Box<Tree>,
        /// Box around `b` (grown a little): far outside it `b` is replaced by the distance to
        /// the box, so long patterns stay cheap. Kept up to date by `refresh`.
        cull: Aabb,
    },
    /// The child placed by `world = r · local + t` (`r` orthogonal: a turn or a mirror).
    Map {
        r: [[f64; 3]; 3],
        t: V3,
        child: Box<Tree>,
    },
    /// The child's field minus `by`: grown outwards by `by`.
    Grow {
        by: f64,
        child: Box<Tree>,
    },
    /// The child's field at the point slid along `n` onto the plane `dot(n, x) = o`: the
    /// child's section there, extruded along `n`.
    Slide {
        n: V3,
        o: f64,
        child: Box<Tree>,
    },
    /// The subtree a feature added, so patterns copy it as it is now (with later blends).
    Tag {
        feature: usize,
        child: Box<Tree>,
    },
}

/// The combined field of two operands.
pub fn combine(op: Op, blend: Blend, a: f64, b: f64) -> f64 {
    let b = if op == Op::Subtract { -b } else { b };
    match (op, blend) {
        (Op::Union, Blend::Sharp) => a.min(b),
        (Op::Union, Blend::Round(r)) => r.max(a.min(b)) - (r - a).max(0.0).hypot((r - b).max(0.0)),
        (Op::Union, Blend::Chamfer(c)) => a.min(b).min((a + b - c) * FRAC_1_SQRT_2),
        (_, Blend::Sharp) => a.max(b),
        (_, Blend::Round(r)) => (-r).min(a.max(b)) + (r + a).max(0.0).hypot((r + b).max(0.0)),
        (_, Blend::Chamfer(c)) => a.max(b).max((a + b + c) * FRAC_1_SQRT_2),
    }
}

fn mat_t_mul(r: &[[f64; 3]; 3], v: V3) -> V3 {
    std::array::from_fn(|j| (0..3).map(|i| r[i][j] * v[i]).sum())
}
pub fn mat_mul(r: &[[f64; 3]; 3], v: V3) -> V3 {
    std::array::from_fn(|i| dot(r[i], v))
}

/// Distance from `p` to the box (0 inside).
fn box_distance(b: &Aabb, p: V3) -> f64 {
    let mut s = 0.0;
    for a in 0..3 {
        let d = (b.lo[a] - p[a]).max(p[a] - b.hi[a]).max(0.0);
        s += d * d;
    }
    s.sqrt()
}

/// Where a walk down the tree ended.
pub struct Walk {
    /// Child choices from the root (0 = first operand or only child, 1 = second operand).
    pub path: Vec<u8>,
    /// Stopped at a two-operand node with both operands near zero (else at a leaf).
    pub at_node: bool,
    /// The point in the coordinates of the node reached.
    pub local: V3,
}

impl Tree {
    /// `a op b` with the obvious simplifications for empty operands.
    pub fn op(op: Op, a: Tree, b: Tree) -> Tree {
        match (op, &a, &b) {
            (Op::Union, Tree::Empty, _) => b,
            (Op::Union, _, Tree::Empty) | (Op::Subtract, _, Tree::Empty) => a,
            (Op::Subtract, Tree::Empty, _) | (Op::Intersect, Tree::Empty, _) => Tree::Empty,
            (Op::Intersect, _, Tree::Empty) => Tree::Empty,
            _ => {
                let mut t = Tree::Op {
                    op,
                    blend: Blend::Sharp,
                    a: Box::new(a),
                    b: Box::new(b),
                    cull: Aabb::FULL,
                };
                t.refresh();
                t
            }
        }
    }

    /// Recomputes the culling boxes after the tree changed; returns the tree's bounds.
    pub fn refresh(&mut self) -> Aabb {
        match self {
            Tree::Empty => Aabb::EMPTY,
            Tree::Leaf(l) => l.bounds(),
            Tree::Op {
                op,
                blend,
                a,
                b,
                cull,
            } => {
                let ba = a.refresh();
                let bb = b.refresh();
                *cull = if bb.is_finite() && !bb.is_empty() && *op != Op::Intersect {
                    bb.grow(0.05 * bb.diagonal() + blend_size(*blend))
                } else {
                    Aabb::FULL
                };
                match op {
                    Op::Union => ba.union(&bb).grow(blend_size(*blend)),
                    Op::Intersect => ba.intersect(&bb),
                    Op::Subtract => ba,
                }
            }
            Tree::Map { r, t, child } => map_bounds(r, *t, child.refresh()),
            Tree::Grow { by, child } => child.refresh().grow(by.max(0.0)),
            Tree::Slide { child, .. } => {
                child.refresh();
                Aabb::FULL
            }
            Tree::Tag { child, .. } => child.refresh(),
        }
    }

    pub fn eval(&self, p: V3) -> f64 {
        match self {
            Tree::Empty => FAR,
            Tree::Leaf(l) => l.eval(p),
            Tree::Op {
                op,
                blend,
                a,
                b,
                cull,
            } => {
                let va = a.eval(p);
                // Far outside b's box, the distance to the box stands in for b: it only
                // decides the result where b is far from the surface.
                let gap = box_distance(cull, p);
                let vb = if gap > 0.0 {
                    let bs = blend_size(*blend);
                    let near_b = match op {
                        Op::Union => gap < va + bs,
                        _ => gap < (-va).max(0.0) + bs,
                    };
                    if near_b {
                        b.eval(p)
                    } else {
                        gap
                    }
                } else {
                    b.eval(p)
                };
                combine(*op, *blend, va, vb)
            }
            Tree::Map { r, t, child } => child.eval(mat_t_mul(r, sub(p, *t))),
            Tree::Grow { by, child } => child.eval(p) - by,
            Tree::Slide { n, o, child } => child.eval(sub(p, scale(*n, dot(*n, p) - o))),
            Tree::Tag { child, .. } => child.eval(p),
        }
    }

    pub fn bounds(&self) -> Aabb {
        match self {
            Tree::Empty => Aabb::EMPTY,
            Tree::Leaf(l) => l.bounds(),
            Tree::Op {
                op, blend, a, b, ..
            } => match op {
                Op::Union => a.bounds().union(&b.bounds()).grow(blend_size(*blend)),
                Op::Intersect => a.bounds().intersect(&b.bounds()),
                Op::Subtract => a.bounds(),
            },
            Tree::Map { r, t, child } => map_bounds(r, *t, child.bounds()),
            Tree::Grow { by, child } => child.bounds().grow(by.max(0.0)),
            Tree::Slide { .. } => Aabb::FULL,
            Tree::Tag { child, .. } => child.bounds(),
        }
    }

    /// Walks from the root to the node deciding the field at `p`: stops at the first
    /// two-operand node whose operands are both within `tol` of zero, else at a leaf.
    pub fn walk(&self, p: V3, tol: f64) -> Walk {
        let mut path = vec![];
        let mut node = self;
        let mut q = p;
        loop {
            match node {
                Tree::Op { op, a, b, .. } => {
                    let va = a.eval(q);
                    let vb = if *op == Op::Subtract {
                        -b.eval(q)
                    } else {
                        b.eval(q)
                    };
                    if va.abs() < tol && vb.abs() < tol {
                        return Walk {
                            path,
                            at_node: true,
                            local: q,
                        };
                    }
                    let second = match op {
                        Op::Union => vb < va,
                        _ => vb > va,
                    };
                    path.push(second as u8);
                    node = if second { b } else { a };
                }
                Tree::Map { r, t, child } => {
                    q = mat_t_mul(r, sub(q, *t));
                    path.push(0);
                    node = child;
                }
                Tree::Slide { n, o, child } => {
                    q = sub(q, scale(*n, dot(*n, q) - o));
                    path.push(0);
                    node = child;
                }
                Tree::Grow { child, .. } | Tree::Tag { child, .. } => {
                    path.push(0);
                    node = child;
                }
                Tree::Empty | Tree::Leaf(_) => {
                    return Walk {
                        path,
                        at_node: false,
                        local: q,
                    }
                }
            }
        }
    }

    pub fn at_mut(&mut self, path: &[u8]) -> &mut Tree {
        let mut node = self;
        for &s in path {
            node = match node {
                Tree::Op { a, b, .. } => {
                    if s == 0 {
                        a
                    } else {
                        b
                    }
                }
                Tree::Map { child, .. }
                | Tree::Grow { child, .. }
                | Tree::Slide { child, .. }
                | Tree::Tag { child, .. } => child,
                _ => return node,
            };
        }
        node
    }

    /// The subtree feature `f` added, as it is now (not a copy made by a pattern), and the
    /// blend of the node that joins it to the part.
    pub fn tagged(&self, f: usize) -> Option<(&Tree, Blend)> {
        match self {
            Tree::Tag { feature, child } => {
                if *feature == f {
                    Some((child, Blend::Sharp))
                } else {
                    child.tagged(f)
                }
            }
            Tree::Op { a, b, blend, .. } => {
                if let Tree::Tag { feature, child } = &**b {
                    if *feature == f {
                        return Some((child, *blend));
                    }
                }
                a.tagged(f).or_else(|| b.tagged(f))
            }
            Tree::Grow { child, .. } => child.tagged(f),
            Tree::Empty | Tree::Leaf(_) | Tree::Map { .. } | Tree::Slide { .. } => None,
        }
    }
}

fn blend_size(b: Blend) -> f64 {
    match b {
        Blend::Sharp => 0.0,
        Blend::Round(r) => r.abs(),
        Blend::Chamfer(c) => c.abs(),
    }
}

fn map_bounds(r: &[[f64; 3]; 3], t: V3, b: Aabb) -> Aabb {
    if b.is_empty() {
        return b;
    }
    if !b.is_finite() {
        return Aabb::FULL;
    }
    Aabb::of(b.corners().map(|c| add(mat_mul(r, c), t)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_blend_rounds_a_square_corner() {
        let r = 0.1;
        // Corner of the quadrant x<0, y<0: point on the bisector at distance r from the arc.
        let v = combine(Op::Intersect, Blend::Round(r), -0.0, -0.0);
        assert!((v - (-r + r * 2f64.sqrt())).abs() < 1e-12);
        let s = Shape2::new(
            vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]],
            false,
        );
        let mut s2 = s.clone();
        assert!(s2
            .blend_corner([1.0, 1.0], 0.01, Blend::Round(0.2))
            .unwrap());
        assert!(s2.distance([0.99, 0.99]) > 0.0);
        assert!(s.distance([0.99, 0.99]) < 0.0);
    }

    #[test]
    fn axis_edges_are_not_faces() {
        let s = Shape2::new(
            vec![vec![[0.0, 0.0], [1.0, 0.0], [1.0, 2.0], [0.0, 2.0]]],
            true,
        );
        assert!((s.distance([0.0, 1.0]) + 1.0).abs() < 1e-12);
        assert!((s.distance([0.0, 3.0]) - 1.0).abs() < 1e-12);
    }
}
