//! Sketch solver (Levenberg-Marquardt over point coordinates and circle radii) and sketch
//! tools (fillet, offset, trim, mirror, patterns).
#![allow(clippy::needless_range_loop)]
use crate::profile::{arc_sweep, entity_points, polyline, sketch_size};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::f64::consts::{PI, TAU};
use std::ops::{Add, Div, Mul, Neg, Sub};
use topo_core::cad::{Constraint, Entity, Sketch};

/// How well a sketch is defined.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    /// Solved; `free` degrees of freedom remain (unknowns − rank of the Jacobian).
    Under { free: usize },
    /// Solved with no freedom left.
    Full,
    /// Could not be solved; the sketch is unchanged. Indices into `Sketch::constraints`.
    Over { conflicts: Vec<usize> },
}

const MAX_ITER: usize = 100;
/// Converged when the residual norm is below this times the sketch size.
const CONVERGED: f64 = 1e-10;
/// Pivot tolerance of the rank count, relative to the largest Jacobian entry.
const PIVOT_TOL: f64 = 1e-9;
/// A constraint is reported as a conflict when its residual after the failed solve is above
/// this times the sketch size (well above the solver's noise, well below a real conflict).
const CONFLICT: f64 = 1e-6;
/// Weight of the pull towards the dragged point's target.
const DRAG_WEIGHT: f64 = 0.1;

// ---------------------------------------------------------------- forward-mode derivative

/// A value and its derivative along one unknown (forward-mode automatic differentiation), so
/// the Jacobian is exact and the rank count is not blurred by finite-difference noise.
#[derive(Clone, Copy, Debug)]
struct D {
    v: f64,
    d: f64,
}
fn k(v: f64) -> D {
    D { v, d: 0.0 }
}
impl Add for D {
    type Output = D;
    fn add(self, o: D) -> D {
        D {
            v: self.v + o.v,
            d: self.d + o.d,
        }
    }
}
impl Sub for D {
    type Output = D;
    fn sub(self, o: D) -> D {
        D {
            v: self.v - o.v,
            d: self.d - o.d,
        }
    }
}
impl Mul for D {
    type Output = D;
    fn mul(self, o: D) -> D {
        D {
            v: self.v * o.v,
            d: self.d * o.v + self.v * o.d,
        }
    }
}
impl Mul<f64> for D {
    type Output = D;
    fn mul(self, o: f64) -> D {
        D {
            v: self.v * o,
            d: self.d * o,
        }
    }
}
impl Div for D {
    type Output = D;
    fn div(self, o: D) -> D {
        D {
            v: self.v / o.v,
            d: (self.d * o.v - self.v * o.d) / (o.v * o.v),
        }
    }
}
impl Neg for D {
    type Output = D;
    fn neg(self) -> D {
        D {
            v: -self.v,
            d: -self.d,
        }
    }
}
impl D {
    fn sqrt(self) -> D {
        let s = self.v.max(0.0).sqrt();
        D {
            v: s,
            d: if s > 0.0 { self.d / (2.0 * s) } else { 0.0 },
        }
    }
    fn abs(self) -> D {
        if self.v < 0.0 {
            -self
        } else {
            self
        }
    }
    fn atan2(self, x: D) -> D {
        let r2 = x.v * x.v + self.v * self.v;
        D {
            v: self.v.atan2(x.v),
            d: if r2 > 0.0 {
                (x.v * self.d - self.v * x.d) / r2
            } else {
                0.0
            },
        }
    }
}
type V = [D; 2];
fn vsub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1]]
}
fn vdot(a: V, b: V) -> D {
    a[0] * b[0] + a[1] * b[1]
}
fn vcross(a: V, b: V) -> D {
    a[0] * b[1] - a[1] * b[0]
}

// ---------------------------------------------------------------- the equation system

/// The equations of a sketch over the unknowns: x, y of every point, then the radius of
/// every circle.
struct Sys<'a> {
    s: &'a Sketch,
    radius_slot: Vec<Option<usize>>,
    n: usize,
    anchors: Vec<[f64; 2]>,
    size: f64,
    eps2: f64,
}

/// One equation: the constraint it comes from (`None` for an arc's own equal-radius
/// equation) and its residual.
type Row = (Option<usize>, D);

impl<'a> Sys<'a> {
    fn new(s: &'a Sketch, anchors: Vec<[f64; 2]>) -> Self {
        let mut n = 2 * s.points.len();
        let radius_slot = s
            .entities
            .iter()
            .map(|e| match e {
                Entity::Circle { c, .. } if *c < s.points.len() => {
                    n += 1;
                    Some(n - 1)
                }
                _ => None,
            })
            .collect();
        let mut size = sketch_size(s);
        for c in &s.constraints {
            if let Constraint::Distance { value, .. }
            | Constraint::HDistance { value, .. }
            | Constraint::VDistance { value, .. }
            | Constraint::Length { value, .. }
            | Constraint::Diameter { value, .. } = c
            {
                if value.is_finite() {
                    size = size.max(value.abs());
                }
            }
        }
        Self {
            s,
            radius_slot,
            n,
            anchors,
            size,
            eps2: (1e-12 * size).powi(2),
        }
    }

    fn x_of(&self) -> Vec<f64> {
        let mut x: Vec<f64> = self.s.points.iter().flatten().copied().collect();
        x.resize(self.n, 0.0);
        for (e, slot) in self.s.entities.iter().zip(&self.radius_slot) {
            if let (Entity::Circle { r, .. }, Some(i)) = (e, slot) {
                x[*i] = *r;
            }
        }
        x
    }

    fn np(&self) -> usize {
        self.s.points.len()
    }
    fn p(&self, x: &[D], i: usize) -> V {
        [x[2 * i], x[2 * i + 1]]
    }
    fn norm(&self, a: V) -> D {
        (vdot(a, a) + k(self.eps2)).sqrt()
    }
    fn unit(&self, a: V) -> V {
        let l = self.norm(a);
        [a[0] / l, a[1] / l]
    }
    fn line(&self, e: usize) -> Option<(usize, usize)> {
        match self.s.entities.get(e)? {
            Entity::Line { a, b, .. } if *a < self.np() && *b < self.np() => Some((*a, *b)),
            _ => None,
        }
    }
    /// Centre point index and radius of a circle or arc.
    fn round(&self, x: &[D], e: usize) -> Option<(usize, D)> {
        match self.s.entities.get(e)? {
            Entity::Circle { c, .. } => Some((*c, x[self.radius_slot[e]?])),
            Entity::Arc { c, a, b, .. } if *c < self.np() && *a < self.np() && *b < self.np() => {
                Some((*c, self.norm(vsub(self.p(x, *a), self.p(x, *c)))))
            }
            _ => None,
        }
    }
    fn arc_ends(&self, e: usize) -> Vec<usize> {
        match self.s.entities.get(e) {
            Some(Entity::Arc { a, b, .. }) => vec![*a, *b],
            _ => vec![],
        }
    }
    /// A pair of end points that are the same point, or held together by Coincident.
    fn joint(&self, p: &[usize], q: &[usize]) -> Option<(usize, usize)> {
        for &i in p {
            for &j in q {
                let tied = i == j
                    || self.s.constraints.iter().any(|c| {
                        matches!(c, Constraint::Coincident(a, b)
                            if (*a == i && *b == j) || (*a == j && *b == i))
                    });
                if tied {
                    return Some((i, j));
                }
            }
        }
        None
    }

    fn rows(&self, x: &[D], out: &mut Vec<Row>) {
        out.clear();
        let np = self.np();
        let size = self.size;
        let pt = |i: usize| self.p(x, i);
        for (ci, c) in self.s.constraints.iter().enumerate() {
            let tag = Some(ci);
            let mut push = |r: D| out.push((tag, r));
            use Constraint::*;
            match *c {
                Coincident(a, b) if a < np && b < np => {
                    let d = vsub(pt(a), pt(b));
                    push(d[0]);
                    push(d[1]);
                }
                OnEntity(p, e) if p < np => {
                    if let Some((a, b)) = self.line(e) {
                        let u = self.unit(vsub(pt(b), pt(a)));
                        push(vcross(u, vsub(pt(p), pt(a))));
                    } else if let Some((cc, r)) = self.round(x, e) {
                        push(self.norm(vsub(pt(p), pt(cc))) - r);
                    } else if let Some(Entity::Point { p: q }) = self.s.entities.get(e) {
                        if *q < np {
                            let d = vsub(pt(p), pt(*q));
                            push(d[0]);
                            push(d[1]);
                        }
                    }
                }
                Horizontal(e) => {
                    if let Some((a, b)) = self.line(e) {
                        push(pt(b)[1] - pt(a)[1]);
                    }
                }
                Vertical(e) => {
                    if let Some((a, b)) = self.line(e) {
                        push(pt(b)[0] - pt(a)[0]);
                    }
                }
                Parallel(e1, e2) | Perpendicular(e1, e2) => {
                    if let (Some((a1, b1)), Some((a2, b2))) = (self.line(e1), self.line(e2)) {
                        let u1 = self.unit(vsub(pt(b1), pt(a1)));
                        let u2 = self.unit(vsub(pt(b2), pt(a2)));
                        push(if matches!(c, Parallel(..)) {
                            vcross(u1, u2) * size
                        } else {
                            vdot(u1, u2) * size
                        });
                    }
                }
                Tangent(e1, e2) => {
                    let (l, rnd) = match (self.line(e1), self.line(e2)) {
                        (Some(l), None) => (Some((l, e2)), None),
                        (None, Some(l)) => (Some((l, e1)), None),
                        (Some((a1, b1)), Some((a2, b2))) => {
                            let u1 = self.unit(vsub(pt(b1), pt(a1)));
                            let u2 = self.unit(vsub(pt(b2), pt(a2)));
                            push(vcross(u1, u2) * size);
                            (None, None)
                        }
                        (None, None) => (None, Some((e1, e2))),
                    };
                    if let Some(((a, b), e)) = l {
                        if let Some((cc, r)) = self.round(x, e) {
                            let u = self.unit(vsub(pt(b), pt(a)));
                            if let Some((j, _)) = self.joint(&[a, b], &self.arc_ends(e)) {
                                // Radius at the joint is square to the line.
                                push(vdot(u, vsub(pt(j), pt(cc))));
                            } else {
                                push(vcross(u, vsub(pt(cc), pt(a))).abs() - r);
                            }
                        }
                    }
                    if let Some((e1, e2)) = rnd {
                        if let (Some((c1, r1)), Some((c2, r2))) =
                            (self.round(x, e1), self.round(x, e2))
                        {
                            if let Some((i, _)) = self.joint(&self.arc_ends(e1), &self.arc_ends(e2))
                            {
                                let n1 = self.unit(vsub(pt(i), pt(c1)));
                                let n2 = self.unit(vsub(pt(i), pt(c2)));
                                push(vcross(n1, n2) * size);
                            } else {
                                let d = self.norm(vsub(pt(c1), pt(c2)));
                                let outer = d - (r1 + r2);
                                let inner = d - (r1 - r2).abs();
                                push(if outer.v.abs() <= inner.v.abs() {
                                    outer
                                } else {
                                    inner
                                });
                            }
                        }
                    }
                }
                Equal(e1, e2) => {
                    if let (Some((a1, b1)), Some((a2, b2))) = (self.line(e1), self.line(e2)) {
                        push(self.norm(vsub(pt(b1), pt(a1))) - self.norm(vsub(pt(b2), pt(a2))));
                    } else if let (Some((_, r1)), Some((_, r2))) =
                        (self.round(x, e1), self.round(x, e2))
                    {
                        push(r1 - r2);
                    }
                }
                Concentric(e1, e2) => {
                    if let (Some((c1, _)), Some((c2, _))) = (self.round(x, e1), self.round(x, e2)) {
                        if c1 < np && c2 < np {
                            let d = vsub(pt(c1), pt(c2));
                            push(d[0]);
                            push(d[1]);
                        }
                    }
                }
                Fixed(p) if p < np => {
                    let a = self.anchors[p];
                    push(pt(p)[0] - k(a[0]));
                    push(pt(p)[1] - k(a[1]));
                }
                Midpoint(p, e) if p < np => {
                    if let Some((a, b)) = self.line(e) {
                        for i in 0..2 {
                            push(pt(p)[i] - (pt(a)[i] + pt(b)[i]) * 0.5);
                        }
                    }
                }
                Distance { a, b, value } if a < np && b < np => {
                    push(self.norm(vsub(pt(b), pt(a))) - k(value));
                }
                HDistance { a, b, value } if a < np && b < np => {
                    push((pt(b)[0] - pt(a)[0]).abs() - k(value));
                }
                VDistance { a, b, value } if a < np && b < np => {
                    push((pt(b)[1] - pt(a)[1]).abs() - k(value));
                }
                Length { e, value } => {
                    if let Some((a, b)) = self.line(e) {
                        push(self.norm(vsub(pt(b), pt(a))) - k(value));
                    } else if let Some((cc, r)) = self.round(x, e) {
                        match self.s.entities[e] {
                            Entity::Arc { a, b, .. } => {
                                let ra = vsub(pt(a), pt(cc));
                                let rb = vsub(pt(b), pt(cc));
                                let mut t = vcross(ra, rb).atan2(vdot(ra, rb));
                                if t.v <= 0.0 {
                                    t.v += TAU;
                                }
                                push(r * t - k(value));
                            }
                            _ => push(r * TAU - k(value)),
                        }
                    }
                }
                Radius { e, value } => {
                    if let Some((_, r)) = self.round(x, e) {
                        push(r - k(value));
                    }
                }
                Diameter { e, value } => {
                    if let Some((_, r)) = self.round(x, e) {
                        push(r * 2.0 - k(value));
                    }
                }
                Angle { a, b, degrees } => {
                    if let (Some((a1, b1)), Some((a2, b2))) = (self.line(a), self.line(b)) {
                        let u1 = vsub(pt(b1), pt(a1));
                        let u2 = vsub(pt(b2), pt(a2));
                        let t = vcross(u1, u2).atan2(vdot(u1, u2)).abs();
                        push((t - k(degrees.to_radians())) * size);
                    }
                }
                _ => {}
            }
        }
        // An arc's end points are on one circle.
        for e in &self.s.entities {
            if let Entity::Arc { c, a, b, .. } = *e {
                if c < np && a < np && b < np && a != b {
                    let r = (
                        None,
                        self.norm(vsub(pt(b), pt(c))) - self.norm(vsub(pt(a), pt(c))),
                    );
                    out.push(r);
                }
            }
        }
    }

    /// Residuals (hard rows, then the soft pull if any) and, if asked, the Jacobian by rows.
    fn eval(
        &self,
        x: &[f64],
        soft: Option<(usize, [f64; 2])>,
        jac: bool,
    ) -> (Vec<Row>, Vec<Vec<f64>>) {
        let mut xd: Vec<D> = x.iter().map(|&v| k(v)).collect();
        let mut rows = Vec::new();
        let add_soft = |xd: &[D], rows: &mut Vec<Row>| {
            if let Some((p, t)) = soft {
                rows.push((None, (xd[2 * p] - k(t[0])) * DRAG_WEIGHT));
                rows.push((None, (xd[2 * p + 1] - k(t[1])) * DRAG_WEIGHT));
            }
        };
        self.rows(&xd, &mut rows);
        add_soft(&xd, &mut rows);
        let mut j = Vec::new();
        if jac {
            j = vec![vec![0.0; x.len()]; rows.len()];
            let mut tmp = Vec::new();
            for col in 0..x.len() {
                xd[col].d = 1.0;
                self.rows(&xd, &mut tmp);
                add_soft(&xd, &mut tmp);
                xd[col].d = 0.0;
                for (r, row) in tmp.iter().enumerate() {
                    j[r][col] = row.1.d;
                }
            }
        }
        (rows, j)
    }
}

fn sq(rows: &[Row]) -> f64 {
    rows.iter().map(|r| r.1.v * r.1.v).sum()
}

/// Gaussian elimination with partial pivoting. `None` if singular or not finite.
fn lin_solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for c in 0..n {
        let p = (c..n).max_by(|&i, &j| a[i][c].abs().total_cmp(&a[j][c].abs()))?;
        if a[p][c].abs() < 1e-300 || !a[p][c].is_finite() {
            return None;
        }
        a.swap(c, p);
        b.swap(c, p);
        for r in c + 1..n {
            let f = a[r][c] / a[c][c];
            if f != 0.0 {
                for k in c..n {
                    a[r][k] -= f * a[c][k];
                }
                b[r] -= f * b[c];
            }
        }
    }
    let mut x = vec![0.0; n];
    for r in (0..n).rev() {
        let s: f64 = (r + 1..n).map(|k| a[r][k] * x[k]).sum();
        x[r] = (b[r] - s) / a[r][r];
    }
    x.iter().all(|v| v.is_finite()).then_some(x)
}

/// Numerical rank by Gaussian elimination with full pivoting.
fn rank(mut m: Vec<Vec<f64>>) -> usize {
    let rows = m.len();
    let cols = m.first().map_or(0, |r| r.len());
    let biggest = m.iter().flatten().fold(0.0f64, |a, v| a.max(v.abs()));
    if biggest == 0.0 || !biggest.is_finite() {
        return 0;
    }
    let tol = PIVOT_TOL * biggest;
    let mut colmap: Vec<usize> = (0..cols).collect();
    let mut r = 0;
    while r < rows.min(cols) {
        let mut best = (0.0, r, r);
        for i in r..rows {
            for j in r..cols {
                let v = m[i][colmap[j]].abs();
                if v > best.0 {
                    best = (v, i, j);
                }
            }
        }
        if best.0 <= tol {
            break;
        }
        m.swap(r, best.1);
        colmap.swap(r, best.2);
        let pc = colmap[r];
        for i in r + 1..rows {
            let f = m[i][pc] / m[r][pc];
            if f != 0.0 {
                for j in r..cols {
                    let c = colmap[j];
                    m[i][c] -= f * m[r][c];
                }
            }
        }
        r += 1;
    }
    r
}

/// Levenberg-Marquardt. Returns the best unknowns found and whether the hard equations are
/// met. Only steps that lower the residual are taken, so the result is never worse than
/// the start and never NaN.
fn lm(sys: &Sys, mut x: Vec<f64>, soft: Option<(usize, [f64; 2])>) -> (Vec<f64>, bool) {
    let tol = CONVERGED * sys.size;
    let n = x.len();
    let (mut r, mut j) = sys.eval(&x, soft, true);
    let hard = |r: &[Row]| -> f64 {
        let m = r.len() - if soft.is_some() { 2 } else { 0 };
        sq(&r[..m]).sqrt()
    };
    let mut lambda = 1e-3;
    for _ in 0..MAX_ITER {
        if soft.is_none() && hard(&r) < tol {
            return (x, true);
        }
        let mut a = vec![vec![0.0; n]; n];
        let mut g = vec![0.0; n];
        for (row, jr) in r.iter().zip(&j) {
            for p in 0..n {
                if jr[p] == 0.0 {
                    continue;
                }
                g[p] += jr[p] * row.1.v;
                for q in 0..n {
                    a[p][q] += jr[p] * jr[q];
                }
            }
        }
        let max_diag = (0..n).fold(0.0f64, |m, i| m.max(a[i][i]));
        if max_diag == 0.0 {
            break;
        }
        let cost = sq(&r);
        let mut taken = None;
        while lambda < 1e16 {
            let mut m = a.clone();
            for i in 0..n {
                m[i][i] += lambda * a[i][i].max(1e-9 * max_diag);
            }
            let step = lin_solve(m, g.iter().map(|v| -v).collect());
            if let Some(step) = step {
                let x2: Vec<f64> = x.iter().zip(&step).map(|(a, b)| a + b).collect();
                let (r2, _) = sys.eval(&x2, soft, false);
                let c2 = sq(&r2);
                if c2.is_finite() && c2 < cost {
                    lambda = (lambda * 0.3).max(1e-12);
                    let len = step.iter().map(|v| v * v).sum::<f64>().sqrt();
                    taken = Some((x2, len));
                    break;
                }
            }
            lambda *= 10.0;
        }
        let Some((x2, len)) = taken else { break };
        x = x2;
        (r, j) = sys.eval(&x, soft, true);
        if soft.is_some() && len < 1e-14 * sys.size {
            break;
        }
    }
    let ok = hard(&r) < tol;
    (x, ok)
}

/// Point indices a constraint names (the rest name entities).
fn constraint_points(c: &Constraint) -> Vec<usize> {
    use Constraint::*;
    match *c {
        Coincident(a, b)
        | Distance { a, b, .. }
        | HDistance { a, b, .. }
        | VDistance { a, b, .. } => vec![a, b],
        OnEntity(p, _) | Fixed(p) | Midpoint(p, _) => vec![p],
        _ => vec![],
    }
}

/// Status after a successful solve: unknowns that matter minus the Jacobian's rank.
fn status_at(sys: &Sys, x: &[f64]) -> Status {
    let s = sys.s;
    let mut used = vec![false; s.points.len()];
    for i in s
        .entities
        .iter()
        .flat_map(entity_points)
        .chain(s.constraints.iter().flat_map(constraint_points))
    {
        if let Some(u) = used.get_mut(i) {
            *u = true;
        }
    }
    let unknowns = 2 * used.iter().filter(|u| **u).count()
        + sys.radius_slot.iter().filter(|r| r.is_some()).count();
    let (_, j) = sys.eval(x, None, true);
    let free = unknowns.saturating_sub(rank(j));
    if free == 0 {
        Status::Full
    } else {
        Status::Under { free }
    }
}

fn conflicts(sys: &Sys, x: &[f64]) -> Status {
    let (rows, _) = sys.eval(x, None, false);
    let pick = |tol: f64| -> Vec<usize> {
        let mut v: Vec<usize> = rows
            .iter()
            // NaN residuals count as conflicts too.
            .filter(|r| r.1.v.abs() > tol || r.1.v.is_nan())
            .filter_map(|r| r.0)
            .collect();
        v.dedup();
        v
    };
    let mut c = pick(CONFLICT * sys.size);
    if c.is_empty() {
        c = pick(CONVERGED * sys.size);
    }
    Status::Over { conflicts: c }
}

/// Solves the sketch's constraints by moving points and circle radii. Fixed points stay where
/// they are. If it cannot be solved the sketch is left unchanged.
pub fn solve(s: &mut Sketch) -> Status {
    let anchors = s.points.clone();
    let (x, st) = {
        let sys = Sys::new(s, anchors);
        let (x, ok) = lm(&sys, sys.x_of(), None);
        if ok {
            let st = status_at(&sys, &x);
            (Some((x, sys.radius_slot.clone())), st)
        } else {
            (None, conflicts(&sys, &x))
        }
    };
    if let Some((x, slots)) = x {
        write_back(s, &x, &slots);
    }
    st
}

fn write_back(s: &mut Sketch, x: &[f64], slots: &[Option<usize>]) {
    for (i, p) in s.points.iter_mut().enumerate() {
        *p = [x[2 * i], x[2 * i + 1]];
    }
    for (e, slot) in s.entities.iter_mut().zip(slots) {
        if let (Entity::Circle { r, .. }, Some(i)) = (e, slot) {
            *r = x[*i];
        }
    }
}

/// Solves with a soft pull of `point` towards `to`: the point follows as far as the
/// constraints allow. Fixed points do not move.
pub fn drag(s: &mut Sketch, point: usize, to: [f64; 2]) -> Status {
    let fixed = s
        .constraints
        .iter()
        .any(|c| matches!(c, Constraint::Fixed(p) if *p == point));
    if fixed || point >= s.points.len() || !(to[0].is_finite() && to[1].is_finite()) {
        return solve(s);
    }
    let anchors = s.points.clone();
    let result = {
        let sys = Sys::new(s, anchors);
        let mut x0 = sys.x_of();
        x0[2 * point] = to[0];
        x0[2 * point + 1] = to[1];
        let (x1, _) = lm(&sys, x0, Some((point, to)));
        let (x2, ok) = lm(&sys, x1, None);
        ok.then(|| {
            let st = status_at(&sys, &x2);
            (x2, sys.radius_slot.clone(), st)
        })
    };
    match result {
        Some((x, slots, st)) => {
            write_back(s, &x, &slots);
            st
        }
        None => solve(s),
    }
}

// ---------------------------------------------------------------- sketch tools

fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}
fn add(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}
fn scale(a: [f64; 2], k: f64) -> [f64; 2] {
    [a[0] * k, a[1] * k]
}
fn dot(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn cross(a: [f64; 2], b: [f64; 2]) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn len(a: [f64; 2]) -> f64 {
    a[0].hypot(a[1])
}
fn unit(a: [f64; 2]) -> [f64; 2] {
    let l = len(a);
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        [0.0, 0.0]
    }
}
fn angle(a: [f64; 2]) -> f64 {
    a[1].atan2(a[0])
}
fn valid(s: &Sketch, e: &Entity) -> bool {
    entity_points(e).iter().all(|&i| i < s.points.len())
}

/// Rounds the corner where exactly two lines meet at `point` with a tangent arc. The old
/// corner stays as a point on both lines, so a length dimension on either line becomes a
/// distance to that corner and keeps its meaning.
pub fn sketch_fillet(s: &mut Sketch, point: usize, radius: f64) -> Result<(), String> {
    if point >= s.points.len() {
        return Err("That point is not in the sketch.".into());
    }
    if !(radius.is_finite() && radius > 0.0) {
        return Err("The fillet radius must be more than zero.".into());
    }
    let tol = 1e-9 * sketch_size(s);
    let p = s.points[point];
    // (line, corner is its `a`, far end)
    let mut hits = Vec::new();
    for (i, e) in s.entities.iter().enumerate() {
        if let Entity::Line {
            a,
            b,
            construction: false,
        } = *e
        {
            if !valid(s, e) {
                continue;
            }
            let at = |q: usize| q == point || len(sub(s.points[q], p)) <= tol;
            if at(a) && !at(b) {
                hits.push((i, true, b));
            } else if at(b) && !at(a) {
                hits.push((i, false, a));
            }
        }
    }
    if hits.len() != 2 {
        return Err("A sketch fillet needs a corner where exactly two lines meet.".into());
    }
    let u1 = unit(sub(s.points[hits[0].2], p));
    let u2 = unit(sub(s.points[hits[1].2], p));
    let corner = dot(u1, u2).clamp(-1.0, 1.0).acos();
    if !(1e-6..PI - 1e-6).contains(&corner) {
        return Err("The two lines are in line; there is no corner to round.".into());
    }
    let half = corner / 2.0;
    let t = radius / half.tan();
    let l1 = len(sub(s.points[hits[0].2], p));
    let l2 = len(sub(s.points[hits[1].2], p));
    if t >= l1 || t >= l2 {
        return Err("The fillet is too big for these lines.".into());
    }
    let t1 = add(p, scale(u1, t));
    let t2 = add(p, scale(u2, t));
    let c = add(p, scale(unit(add(u1, u2)), radius / half.sin()));
    let base = s.points.len();
    s.points.extend([t1, t2, c]);
    for (k, &(e, is_a, _)) in hits.iter().enumerate() {
        if let Entity::Line { a, b, .. } = &mut s.entities[e] {
            *(if is_a { a } else { b }) = base + k;
        }
    }
    let (from, to) = if cross(sub(t1, c), sub(t2, c)) > 0.0 {
        (base, base + 1)
    } else {
        (base + 1, base)
    };
    let arc = s.entities.len();
    s.entities.push(Entity::Arc {
        c: base + 2,
        a: from,
        b: to,
        construction: false,
    });
    for con in &mut s.constraints {
        if let Constraint::Length { e, value } = *con {
            if let Some(h) = hits.iter().find(|h| h.0 == e) {
                *con = Constraint::Distance {
                    a: h.2,
                    b: point,
                    value,
                };
            }
        }
    }
    for h in &hits {
        s.constraints.push(Constraint::OnEntity(point, h.0));
        s.constraints.push(Constraint::Tangent(h.0, arc));
    }
    s.constraints.push(Constraint::Radius {
        e: arc,
        value: radius,
    });
    Ok(())
}

/// Copies of `entities` moved `d` sideways. Selected entities that join end to end (same
/// point or same place, e.g. held by Coincident) are walked as chains; a closed chain is
/// taken counter-clockwise, so positive `d` moves it outward (concave arcs shrink, convex
/// ones grow). An open chain moves to the right of its first entity's direction. A lone
/// circle grows by `d`. Lines meeting at a corner meet at the new corner. New points are
/// appended to the sketch; the new entities are returned for the caller to add.
pub fn offset(s: &mut Sketch, entities: &[usize], d: f64) -> Vec<Entity> {
    if !d.is_finite() {
        return vec![];
    }
    let tol = 1e-9 * sketch_size(s);
    let sel: Vec<Entity> = entities
        .iter()
        .filter_map(|&e| s.entities.get(e))
        .filter(|e| valid(s, e) && !matches!(e, Entity::Point { .. }))
        .cloned()
        .collect();
    // Points grouped by place.
    let mut reps: Vec<[f64; 2]> = Vec::new();
    let mut cluster = |p: [f64; 2]| -> usize {
        match reps.iter().position(|r| len(sub(*r, p)) <= tol) {
            Some(i) => i,
            None => {
                reps.push(p);
                reps.len() - 1
            }
        }
    };
    let pt = |i: usize| s.points[i];
    // (start, end) places of open entities, in their own direction.
    let ends: Vec<Option<(usize, usize)>> = sel
        .iter()
        .map(|e| match e {
            Entity::Line { a, b, .. } => Some((*a, *b)),
            Entity::Arc { a, b, .. } if a != b => Some((*a, *b)),
            Entity::Spline { pts, .. } if pts.len() >= 2 && pts.first() != pts.last() => {
                Some((pts[0], *pts.last().unwrap()))
            }
            _ => None,
        })
        .map(|o| o.map(|(a, b)| (cluster(pt(a)), cluster(pt(b)))))
        .collect();
    // Walk chains and choose each entity's direction along them.
    let n = sel.len();
    let mut rev = vec![false; n];
    let mut seen = vec![false; n];
    for i in 0..n {
        let Some((h0, t0)) = ends[i] else { continue };
        if seen[i] {
            continue;
        }
        seen[i] = true;
        let mut chain = vec![i];
        let (mut head, mut tail) = (h0, t0);
        while tail != head {
            let Some(j) =
                (0..n).find(|&j| !seen[j] && ends[j].is_some_and(|(a, b)| a == tail || b == tail))
            else {
                break;
            };
            let (a, b) = ends[j].unwrap();
            seen[j] = true;
            rev[j] = a != tail;
            tail = if rev[j] { a } else { b };
            chain.push(j);
        }
        while tail != head {
            let Some(j) =
                (0..n).find(|&j| !seen[j] && ends[j].is_some_and(|(a, b)| a == head || b == head))
            else {
                break;
            };
            let (a, b) = ends[j].unwrap();
            seen[j] = true;
            rev[j] = b != head;
            head = if rev[j] { b } else { a };
            chain.insert(0, j);
        }
        if tail == head {
            let mut ring = Vec::new();
            for &j in &chain {
                if let Ok(Some((mut l, _))) = polyline(s, &sel[j]) {
                    if rev[j] {
                        l.reverse();
                    }
                    ring.extend(l);
                }
            }
            let twice_area: f64 = (0..ring.len())
                .map(|k| cross(ring[k], ring[(k + 1) % ring.len()]))
                .sum();
            if twice_area < 0.0 {
                for &j in &chain {
                    rev[j] = !rev[j];
                }
            }
        }
    }
    // Requests for points: (place, position, direction of the line it comes from).
    let mut req: Vec<(usize, [f64; 2], Option<[f64; 2]>)> = Vec::new();
    // Entities whose point fields are request ids (`usize::MAX - old` keeps an old point).
    let mut out = Vec::new();
    let mut ask = |old: usize, pos: [f64; 2], dir: Option<[f64; 2]>| {
        req.push((cluster(pt(old)), pos, dir));
        req.len() - 1
    };
    for (j, ent) in sel.iter().enumerate() {
        let sign = if rev[j] { -1.0 } else { 1.0 };
        match ent.clone() {
            Entity::Line { a, b, construction } => {
                // Direction of travel; the right of it is outward.
                let u = scale(unit(sub(pt(b), pt(a))), sign);
                if u == [0.0, 0.0] {
                    continue;
                }
                let nrm = scale([u[1], -u[0]], d);
                let a = ask(a, add(pt(a), nrm), Some(u));
                let b = ask(b, add(pt(b), nrm), Some(u));
                out.push(Entity::Line { a, b, construction });
            }
            Entity::Circle { c, r, construction } => {
                if r + d > 0.0 {
                    out.push(Entity::Circle {
                        c: usize::MAX - c,
                        r: r + d,
                        construction,
                    });
                }
            }
            Entity::Arc {
                c,
                a,
                b,
                construction,
            } => {
                // Travelled counter-clockwise the centre is on the left, so outward is away
                // from it; travelled clockwise, outward is towards it.
                let r = len(sub(pt(a), pt(c)));
                let r2 = r + sign * d;
                if r2 <= 0.0 || r == 0.0 {
                    continue;
                }
                let at = |q: usize| add(pt(c), scale(unit(sub(pt(q), pt(c))), r2));
                let (pa, pb) = (at(a), at(b));
                let a = ask(a, pa, None);
                let b = ask(b, pb, None);
                out.push(Entity::Arc {
                    c: usize::MAX - c,
                    a,
                    b,
                    construction,
                });
            }
            Entity::Spline { pts, construction } => {
                if pts.len() < 2 {
                    continue;
                }
                let m = pts.len();
                let ids = (0..m)
                    .map(|i| {
                        let prev = pt(pts[i.saturating_sub(1)]);
                        let next = pt(pts[(i + 1).min(m - 1)]);
                        let u = scale(unit(sub(next, prev)), sign);
                        ask(pts[i], add(pt(pts[i]), scale([u[1], -u[0]], d)), None)
                    })
                    .collect();
                out.push(Entity::Spline {
                    pts: ids,
                    construction,
                });
            }
            Entity::Point { .. } => {}
        }
    }
    // Resolve requests into new points, place by place.
    let mut final_index = vec![0; req.len()];
    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, r) in req.iter().enumerate() {
        groups.entry(r.0).or_default().push(i);
    }
    let mut places: Vec<usize> = groups.keys().copied().collect();
    places.sort_unstable();
    for place in places {
        let g = &groups[&place];
        if let [i, j] = g[..] {
            if let (Some(u1), Some(u2)) = (req[i].2, req[j].2) {
                let den = cross(u1, u2);
                if den.abs() > 1e-9 {
                    let t = cross(sub(req[j].1, req[i].1), u2) / den;
                    s.points.push(add(req[i].1, scale(u1, t)));
                    final_index[i] = s.points.len() - 1;
                    final_index[j] = s.points.len() - 1;
                    continue;
                }
            }
        }
        let mut made: Vec<([f64; 2], usize)> = Vec::new();
        for &i in g {
            let pos = req[i].1;
            final_index[i] = match made.iter().find(|m| len(sub(m.0, pos)) <= tol) {
                Some(m) => m.1,
                None => {
                    s.points.push(pos);
                    made.push((pos, s.points.len() - 1));
                    s.points.len() - 1
                }
            };
        }
    }
    let f = |i: usize| {
        if i > usize::MAX / 2 {
            usize::MAX - i
        } else {
            final_index[i]
        }
    };
    out.into_iter()
        .map(|e| match e {
            Entity::Line { a, b, construction } => Entity::Line {
                a: f(a),
                b: f(b),
                construction,
            },
            Entity::Circle { c, r, construction } => Entity::Circle {
                c: f(c),
                r,
                construction,
            },
            Entity::Arc {
                c,
                a,
                b,
                construction,
            } => Entity::Arc {
                c: f(c),
                a: f(a),
                b: f(b),
                construction,
            },
            Entity::Spline { pts, construction } => Entity::Spline {
                pts: pts.into_iter().map(f).collect(),
                construction,
            },
            p => p,
        })
        .collect()
}

#[derive(Clone, Copy)]
enum Prim {
    Seg([f64; 2], [f64; 2]),
    Arc {
        c: [f64; 2],
        r: f64,
        a0: f64,
        sweep: f64,
    },
}

fn prims(s: &Sketch, e: &Entity) -> Vec<Prim> {
    if !valid(s, e) {
        return vec![];
    }
    let pt = |i: usize| s.points[i];
    match *e {
        Entity::Line { a, b, .. } => vec![Prim::Seg(pt(a), pt(b))],
        Entity::Circle { c, r, .. } => vec![Prim::Arc {
            c: pt(c),
            r,
            a0: 0.0,
            sweep: TAU,
        }],
        Entity::Arc { c, a, b, .. } => vec![Prim::Arc {
            c: pt(c),
            r: len(sub(pt(a), pt(c))),
            a0: angle(sub(pt(a), pt(c))),
            sweep: if a == b {
                TAU
            } else {
                arc_sweep(pt(c), pt(a), pt(b))
            },
        }],
        Entity::Spline { .. } => match polyline(s, e) {
            Ok(Some((l, closed))) => {
                let mut v: Vec<Prim> = l.windows(2).map(|w| Prim::Seg(w[0], w[1])).collect();
                if closed {
                    v.push(Prim::Seg(*l.last().unwrap(), l[0]));
                }
                v
            }
            _ => vec![],
        },
        Entity::Point { .. } => vec![],
    }
}

fn on_arc(c: [f64; 2], a0: f64, sweep: f64, p: [f64; 2]) -> bool {
    (angle(sub(p, c)) - a0).rem_euclid(TAU) <= sweep + 1e-9
}

fn hits(p: Prim, q: Prim) -> Vec<[f64; 2]> {
    const E: f64 = 1e-12;
    match (p, q) {
        (Prim::Seg(a, b), Prim::Seg(c, d)) => {
            let (d1, d2) = (sub(b, a), sub(d, c));
            let den = cross(d1, d2);
            if den == 0.0 {
                return vec![];
            }
            let t = cross(sub(c, a), d2) / den;
            let u = cross(sub(c, a), d1) / den;
            if (-E..=1.0 + E).contains(&t) && (-E..=1.0 + E).contains(&u) {
                vec![add(a, scale(d1, t))]
            } else {
                vec![]
            }
        }
        (Prim::Seg(a, b), Prim::Arc { c, r, a0, sweep }) => {
            let d = sub(b, a);
            let f = sub(a, c);
            let qa = dot(d, d);
            let qb = 2.0 * dot(f, d);
            let qc = dot(f, f) - r * r;
            let disc = qb * qb - 4.0 * qa * qc;
            if qa == 0.0 || disc < 0.0 {
                return vec![];
            }
            let sq = disc.sqrt();
            [(-qb - sq) / (2.0 * qa), (-qb + sq) / (2.0 * qa)]
                .into_iter()
                .filter(|t| (-E..=1.0 + E).contains(t))
                .map(|t| add(a, scale(d, t)))
                .filter(|&p| on_arc(c, a0, sweep, p))
                .collect()
        }
        (Prim::Arc { .. }, Prim::Seg(..)) => hits(q, p),
        (
            Prim::Arc {
                c: c1,
                r: r1,
                a0: s1,
                sweep: w1,
            },
            Prim::Arc {
                c: c2,
                r: r2,
                a0: s2,
                sweep: w2,
            },
        ) => {
            let dv = sub(c2, c1);
            let d = len(dv);
            if d == 0.0 || d > r1 + r2 || d < (r1 - r2).abs() {
                return vec![];
            }
            let a = (r1 * r1 - r2 * r2 + d * d) / (2.0 * d);
            let h = (r1 * r1 - a * a).max(0.0).sqrt();
            let u = scale(dv, 1.0 / d);
            let base = add(c1, scale(u, a));
            let perp = [-u[1], u[0]];
            [add(base, scale(perp, h)), sub(base, scale(perp, h))]
                .into_iter()
                .filter(|&p| on_arc(c1, s1, w1, p) && on_arc(c2, s2, w2, p))
                .collect()
        }
    }
}

/// The constraint with its entity indices mapped; `None` when one is dropped.
fn remap(c: &Constraint, f: impl Fn(usize) -> Option<usize>) -> Option<Constraint> {
    use Constraint::*;
    Some(match *c {
        OnEntity(p, e) => OnEntity(p, f(e)?),
        Horizontal(e) => Horizontal(f(e)?),
        Vertical(e) => Vertical(f(e)?),
        Parallel(a, b) => Parallel(f(a)?, f(b)?),
        Perpendicular(a, b) => Perpendicular(f(a)?, f(b)?),
        Tangent(a, b) => Tangent(f(a)?, f(b)?),
        Equal(a, b) => Equal(f(a)?, f(b)?),
        Concentric(a, b) => Concentric(f(a)?, f(b)?),
        Midpoint(p, e) => Midpoint(p, f(e)?),
        Length { e, value } => Length { e: f(e)?, value },
        Radius { e, value } => Radius { e: f(e)?, value },
        Diameter { e, value } => Diameter { e: f(e)?, value },
        Angle { a, b, degrees } => Angle {
            a: f(a)?,
            b: f(b)?,
            degrees,
        },
        _ => c.clone(),
    })
}

fn delete_entity(s: &mut Sketch, e: usize) {
    s.entities.remove(e);
    s.constraints = s
        .constraints
        .iter()
        .filter_map(|c| {
            remap(c, |i| match i.cmp(&e) {
                std::cmp::Ordering::Less => Some(i),
                std::cmp::Ordering::Equal => None,
                std::cmp::Ordering::Greater => Some(i - 1),
            })
        })
        .collect();
}

fn drop_length(s: &mut Sketch, e: usize) {
    s.constraints
        .retain(|c| !matches!(c, Constraint::Length { e: x, .. } if *x == e));
}

/// Removes the piece of a line, arc or circle around `at` between the nearest crossings
/// with other entities. With no crossing the whole entity is deleted.
pub fn trim(s: &mut Sketch, entity: usize, at: [f64; 2]) {
    if !(at[0].is_finite() && at[1].is_finite()) {
        return;
    }
    let Some(target) = s.entities.get(entity).cloned() else {
        return;
    };
    if !valid(s, &target) {
        return;
    }
    let mut cuts = Vec::new();
    for p in prims(s, &target) {
        for (j, other) in s.entities.iter().enumerate() {
            if j != entity {
                for q in prims(s, other) {
                    cuts.extend(hits(p, q));
                }
            }
        }
    }
    let pt = |s: &Sketch, i: usize| s.points[i];
    // Nearest cut parameters below and above `at` on a parameter range (0, end).
    let bracket = |ts: Vec<f64>, tat: f64, end: f64| {
        let inner = ts
            .into_iter()
            .filter(|t| *t > 1e-9 * end && *t < end * (1.0 - 1e-9));
        let (mut lo, mut hi) = (None::<f64>, None::<f64>);
        for t in inner {
            if t < tat {
                lo = Some(lo.map_or(t, |l| l.max(t)));
            } else if t > tat {
                hi = Some(hi.map_or(t, |h| h.min(t)));
            }
        }
        (lo, hi)
    };
    match target {
        Entity::Line { a, b, construction } => {
            let (pa, pb) = (pt(s, a), pt(s, b));
            let d = sub(pb, pa);
            let l2 = dot(d, d);
            if l2 == 0.0 {
                return;
            }
            let t = |p: [f64; 2]| dot(sub(p, pa), d) / l2;
            let (lo, hi) = bracket(cuts.iter().map(|&p| t(p)).collect(), t(at), 1.0);
            let at_t = |s: &mut Sketch, t: f64| {
                s.points.push(add(pa, scale(d, t)));
                s.points.len() - 1
            };
            match (lo, hi) {
                (None, None) => return delete_entity(s, entity),
                (Some(lo), None) => {
                    let q = at_t(s, lo);
                    s.entities[entity] = Entity::Line {
                        a,
                        b: q,
                        construction,
                    };
                }
                (None, Some(hi)) => {
                    let q = at_t(s, hi);
                    s.entities[entity] = Entity::Line {
                        a: q,
                        b,
                        construction,
                    };
                }
                (Some(lo), Some(hi)) => {
                    let (ql, qh) = (at_t(s, lo), at_t(s, hi));
                    s.entities[entity] = Entity::Line {
                        a,
                        b: ql,
                        construction,
                    };
                    let new = s.entities.len();
                    s.entities.push(Entity::Line {
                        a: qh,
                        b,
                        construction,
                    });
                    let copies: Vec<Constraint> = s
                        .constraints
                        .iter()
                        .filter_map(|c| match *c {
                            Constraint::Horizontal(e) if e == entity => {
                                Some(Constraint::Horizontal(new))
                            }
                            Constraint::Vertical(e) if e == entity => {
                                Some(Constraint::Vertical(new))
                            }
                            _ => None,
                        })
                        .collect();
                    s.constraints.extend(copies);
                }
            }
            drop_length(s, entity);
        }
        Entity::Arc {
            c,
            a,
            b,
            construction,
        } => {
            let pc = pt(s, c);
            let r = len(sub(pt(s, a), pc));
            let a0 = angle(sub(pt(s, a), pc));
            let sweep = if a == b {
                TAU
            } else {
                arc_sweep(pc, pt(s, a), pt(s, b))
            };
            let phi = |p: [f64; 2]| (angle(sub(p, pc)) - a0).rem_euclid(TAU);
            let (lo, hi) = bracket(cuts.iter().map(|&p| phi(p)).collect(), phi(at), sweep);
            let at_phi = |s: &mut Sketch, t: f64| {
                s.points
                    .push(add(pc, scale([(a0 + t).cos(), (a0 + t).sin()], r)));
                s.points.len() - 1
            };
            match (lo, hi) {
                (None, None) => return delete_entity(s, entity),
                (Some(lo), None) => {
                    let q = at_phi(s, lo);
                    s.entities[entity] = Entity::Arc {
                        c,
                        a,
                        b: q,
                        construction,
                    };
                }
                (None, Some(hi)) => {
                    let q = at_phi(s, hi);
                    s.entities[entity] = Entity::Arc {
                        c,
                        a: q,
                        b,
                        construction,
                    };
                }
                (Some(lo), Some(hi)) => {
                    let (ql, qh) = (at_phi(s, lo), at_phi(s, hi));
                    s.entities[entity] = Entity::Arc {
                        c,
                        a,
                        b: ql,
                        construction,
                    };
                    s.entities.push(Entity::Arc {
                        c,
                        a: qh,
                        b,
                        construction,
                    });
                    // Both pieces keep one radius.
                    s.constraints
                        .push(Constraint::Equal(entity, s.entities.len() - 1));
                }
            }
            drop_length(s, entity);
        }
        Entity::Circle { c, r, construction } => {
            let pc = pt(s, c);
            let th: Vec<f64> = cuts.iter().map(|&p| angle(sub(p, pc))).collect();
            if th.is_empty() {
                return delete_entity(s, entity);
            }
            let tat = angle(sub(at, pc));
            let fwd = th
                .iter()
                .map(|t| (t - tat).rem_euclid(TAU))
                .fold(f64::INFINITY, f64::min);
            let back = th
                .iter()
                .map(|t| (tat - t).rem_euclid(TAU))
                .fold(f64::INFINITY, f64::min);
            if (fwd + back - TAU).abs() < 1e-9 {
                return; // a single crossing: nothing to cut out
            }
            let mut put = |t: f64| {
                s.points.push(add(pc, scale([t.cos(), t.sin()], r)));
                s.points.len() - 1
            };
            let qh = put(tat + fwd);
            let ql = put(tat - back);
            s.entities[entity] = Entity::Arc {
                c,
                a: qh,
                b: ql,
                construction,
            };
            drop_length(s, entity);
        }
        _ => {}
    }
}

/// Appends copies of `entities` with every point moved by `f`. Points for which `keep`
/// holds are shared rather than copied. `flip` reverses arcs (for mirror images).
fn copy_entities(
    s: &mut Sketch,
    entities: &[usize],
    f: &dyn Fn([f64; 2]) -> [f64; 2],
    keep: &dyn Fn([f64; 2]) -> bool,
    flip: bool,
) {
    let mut map: HashMap<usize, usize> = HashMap::new();
    let mut new = Vec::new();
    for &e in entities {
        let Some(ent) = s.entities.get(e).cloned() else {
            continue;
        };
        if !valid(s, &ent) {
            continue;
        }
        let mut m = |i: usize| -> usize {
            *map.entry(i).or_insert_with(|| {
                let p = s.points[i];
                if keep(p) {
                    i
                } else {
                    s.points.push(f(p));
                    s.points.len() - 1
                }
            })
        };
        new.push(match ent {
            Entity::Line { a, b, construction } => Entity::Line {
                a: m(a),
                b: m(b),
                construction,
            },
            Entity::Circle { c, r, construction } => Entity::Circle {
                c: m(c),
                r,
                construction,
            },
            Entity::Arc {
                c,
                a,
                b,
                construction,
            } => {
                let (c, a, b) = (m(c), m(a), m(b));
                let (a, b) = if flip { (b, a) } else { (a, b) };
                Entity::Arc {
                    c,
                    a,
                    b,
                    construction,
                }
            }
            Entity::Spline { pts, construction } => Entity::Spline {
                pts: pts.into_iter().map(&mut m).collect(),
                construction,
            },
            Entity::Point { p } => Entity::Point { p: m(p) },
        });
    }
    s.entities.extend(new);
}

/// Appends mirror images of `entities` across the line entity `about_line`. Points on the
/// line are shared, so a half shape drawn up to the line closes.
pub fn mirror(s: &mut Sketch, entities: &[usize], about_line: usize) {
    let Some(&Entity::Line { a, b, .. }) = s.entities.get(about_line) else {
        return;
    };
    if a >= s.points.len() || b >= s.points.len() {
        return;
    }
    let pa = s.points[a];
    let u = unit(sub(s.points[b], pa));
    if u == [0.0, 0.0] {
        return;
    }
    let tol = 1e-9 * sketch_size(s);
    let list: Vec<usize> = entities
        .iter()
        .copied()
        .filter(|&e| e != about_line)
        .collect();
    let f = |p: [f64; 2]| {
        let v = sub(p, pa);
        add(pa, sub(scale(u, 2.0 * dot(v, u)), v))
    };
    let keep = |p: [f64; 2]| cross(u, sub(p, pa)).abs() <= tol;
    copy_entities(s, &list, &f, &keep, true);
}

/// `count` copies in all (the original is the first), `spacing` apart along `dir`.
pub fn pattern_linear(
    s: &mut Sketch,
    entities: &[usize],
    dir: [f64; 2],
    count: usize,
    spacing: f64,
) {
    let u = unit(dir);
    if u == [0.0, 0.0] || !spacing.is_finite() {
        return;
    }
    for i in 1..count {
        let shift = scale(u, spacing * i as f64);
        copy_entities(s, entities, &|p| add(p, shift), &|_| false, false);
    }
}

/// `count` copies in all (the original is the first) about `centre`: evenly round the full
/// turn when `degrees` is 360, otherwise spread over `degrees` from first to last.
pub fn pattern_circular(
    s: &mut Sketch,
    entities: &[usize],
    centre: [f64; 2],
    count: usize,
    degrees: f64,
) {
    if count < 2 || !degrees.is_finite() || !(centre[0].is_finite() && centre[1].is_finite()) {
        return;
    }
    let step = if (degrees.abs() - 360.0).abs() < 1e-9 {
        degrees / count as f64
    } else {
        degrees / (count - 1) as f64
    }
    .to_radians();
    for i in 1..count {
        let (sn, cs) = (step * i as f64).sin_cos();
        let f = move |p: [f64; 2]| {
            let v = sub(p, centre);
            add(centre, [v[0] * cs - v[1] * sn, v[0] * sn + v[1] * cs])
        };
        copy_entities(s, entities, &f, &|_| false, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::profile;
    use topo_core::cad::Plane;
    use Constraint::*;

    fn sketch(
        points: Vec<[f64; 2]>,
        entities: Vec<Entity>,
        constraints: Vec<Constraint>,
    ) -> Sketch {
        Sketch {
            plane: Plane::front(),
            on: "Front".into(),
            points,
            entities,
            constraints,
        }
    }
    fn line(a: usize, b: usize) -> Entity {
        Entity::Line {
            a,
            b,
            construction: false,
        }
    }

    /// Four lines with their own end points joined by Coincident, H/V on every line and
    /// the first corner fixed at the origin. Constraints 0..=8; `extra` starts at 9.
    fn loose_rectangle(extra: Vec<Constraint>) -> Sketch {
        let points = vec![
            [0.0, 0.0],
            [0.035, 0.001],
            [0.036, -0.001],
            [0.037, 0.018],
            [0.038, 0.019],
            [0.001, 0.017],
            [-0.001, 0.018],
            [0.001, 0.001],
        ];
        let entities = vec![line(0, 1), line(2, 3), line(4, 5), line(6, 7)];
        let mut constraints = vec![
            Coincident(1, 2),
            Coincident(3, 4),
            Coincident(5, 6),
            Coincident(7, 0),
            Horizontal(0),
            Vertical(1),
            Horizontal(2),
            Vertical(3),
            Fixed(0),
        ];
        constraints.extend(extra);
        sketch(points, entities, constraints)
    }

    /// 40 x 20 mm rectangle on four shared corner points, fully defined.
    fn rectangle() -> Sketch {
        sketch(
            vec![[0.0, 0.0], [0.04, 0.0], [0.04, 0.02], [0.0, 0.02]],
            vec![line(0, 1), line(1, 2), line(2, 3), line(3, 0)],
            vec![
                Horizontal(0),
                Vertical(1),
                Horizontal(2),
                Vertical(3),
                Fixed(0),
                Length { e: 0, value: 0.04 },
                Length { e: 1, value: 0.02 },
            ],
        )
    }

    fn close(a: [f64; 2], b: [f64; 2], tol: f64) -> bool {
        (a[0] - b[0]).abs() <= tol && (a[1] - b[1]).abs() <= tol
    }

    #[test]
    fn rectangle_with_two_dimensions_and_relations_is_fully_defined() {
        let mut s = loose_rectangle(vec![
            Length { e: 0, value: 0.04 },
            Length { e: 1, value: 0.02 },
        ]);
        assert_eq!(solve(&mut s), Status::Full);
        assert!(close(s.points[3], [0.04, 0.02], 1e-9), "{:?}", s.points);
        assert!(close(s.points[4], [0.04, 0.02], 1e-9), "{:?}", s.points);
        assert!(close(s.points[0], [0.0, 0.0], 1e-12));
    }

    #[test]
    fn free_rectangle_reports_its_freedom() {
        // Width and height are the only freedoms left once a corner is fixed.
        let mut s = loose_rectangle(vec![]);
        assert_eq!(solve(&mut s), Status::Under { free: 2 });
        // Without the fixed corner the rectangle can also slide: two more.
        let mut s = loose_rectangle(vec![]);
        s.constraints.retain(|c| !matches!(c, Fixed(_)));
        assert_eq!(solve(&mut s), Status::Under { free: 4 });
    }

    #[test]
    fn contradictory_dimensions_are_over_defined() {
        let mut s = loose_rectangle(vec![
            Length { e: 0, value: 0.04 },
            Distance {
                a: 0,
                b: 1,
                value: 0.05,
            },
        ]);
        let before = s.clone();
        match solve(&mut s) {
            Status::Over { conflicts } => {
                assert!(conflicts.contains(&9), "{conflicts:?}");
                assert!(conflicts.contains(&10), "{conflicts:?}");
            }
            other => panic!("expected Over, got {other:?}"),
        }
        assert_eq!(s, before);
        assert!(s.points.iter().flatten().all(|v| v.is_finite()));
    }

    #[test]
    fn tangent_arc_meets_line() {
        let mut s = sketch(
            vec![
                [0.0, 0.0],
                [0.03, 0.002],
                [0.032, 0.012],
                [0.031, 0.0],
                [0.04, 0.015],
            ],
            vec![
                line(0, 1),
                Entity::Arc {
                    c: 2,
                    a: 3,
                    b: 4,
                    construction: false,
                },
            ],
            vec![
                Fixed(0),
                Horizontal(0),
                Coincident(1, 3),
                Tangent(0, 1),
                Radius { e: 1, value: 0.01 },
            ],
        );
        let status = solve(&mut s);
        assert!(!matches!(status, Status::Over { .. }), "{status:?}");
        let p = &s.points;
        let dir = [p[1][0] - p[0][0], p[1][1] - p[0][1]];
        let rad = [p[3][0] - p[2][0], p[3][1] - p[2][1]];
        let cos =
            (dir[0] * rad[0] + dir[1] * rad[1]) / (dir[0].hypot(dir[1]) * rad[0].hypot(rad[1]));
        let deg = cos.clamp(-1.0, 1.0).acos().to_degrees();
        assert!((deg - 90.0).abs() < 1e-6, "{deg}");
        let r = rad[0].hypot(rad[1]);
        assert!((r - 0.01).abs() < 1e-9);
    }

    #[test]
    fn sketch_fillet_rounds_a_corner() {
        let mut s = rectangle();
        assert_eq!(solve(&mut s), Status::Full);
        let before = profile(&s).unwrap().area();
        let r = 0.005;
        sketch_fillet(&mut s, 2, r).unwrap();
        assert_eq!(solve(&mut s), Status::Full);
        let after = profile(&s).unwrap().area();
        let expected = r * r * (1.0 - std::f64::consts::PI / 4.0);
        let loss = before - after;
        assert!(
            (loss / expected - 1.0).abs() < 0.005,
            "loss {loss} expected {expected}"
        );
        assert!(sketch_fillet(&mut rectangle(), 2, 0.05).is_err());
    }

    #[test]
    fn dragging_a_free_corner_stretches_the_rectangle() {
        let mut s = loose_rectangle(vec![]);
        solve(&mut s);
        let status = drag(&mut s, 4, [0.05, 0.03]);
        assert_eq!(status, Status::Under { free: 2 });
        assert!(close(s.points[4], [0.05, 0.03], 1e-9), "{:?}", s.points);
        assert!(close(s.points[1], [0.05, 0.0], 1e-9), "{:?}", s.points);
        // A fixed point does not follow the pull.
        let status = drag(&mut s, 0, [0.01, 0.01]);
        assert!(!matches!(status, Status::Over { .. }));
        assert!(close(s.points[0], [0.0, 0.0], 1e-12));
    }

    #[test]
    fn offset_rectangle_grows_by_the_distance() {
        let s0 = rectangle();
        let mut s = s0.clone();
        let new = offset(&mut s, &[0, 1, 2, 3], 0.001);
        assert_eq!(new.len(), 4);
        s.entities = new;
        let area = profile(&s).unwrap().area();
        assert!((area - 0.042 * 0.022).abs() < 1e-12, "{area}");
    }

    fn offset_area(mut s: Sketch, list: &[usize], d: f64) -> f64 {
        let new = offset(&mut s, list, d);
        assert_eq!(new.len(), list.len());
        s.entities = new;
        s.constraints.clear();
        profile(&s).unwrap().area()
    }

    #[test]
    fn offset_joins_corners_held_by_coincident() {
        let mut s = loose_rectangle(vec![
            Length { e: 0, value: 0.04 },
            Length { e: 1, value: 0.02 },
        ]);
        assert_eq!(solve(&mut s), Status::Full);
        let area = offset_area(s, &[0, 1, 2, 3], 0.001);
        assert!((area - 0.042 * 0.022).abs() < 1e-12, "{area}");
    }

    #[test]
    fn offset_follows_the_loop_not_each_line() {
        // Two lines drawn against the loop's direction.
        let mut s = rectangle();
        s.entities[1] = line(2, 1);
        s.entities[3] = line(0, 3);
        let area = offset_area(s.clone(), &[0, 1, 2, 3], 0.001);
        assert!((area - 0.042 * 0.022).abs() < 1e-12, "{area}");
        // A clockwise loop still grows outward.
        for e in &mut s.entities {
            if let Entity::Line { a, b, .. } = e {
                std::mem::swap(a, b);
            }
        }
        let area = offset_area(s, &[0, 1, 2, 3], 0.001);
        assert!((area - 0.042 * 0.022).abs() < 1e-12, "{area}");
    }

    #[test]
    fn offset_shrinks_a_concave_fillet() {
        // An L with its inside corner rounded: that arc is concave.
        let mut s = sketch(
            vec![
                [0.0, 0.0],
                [0.04, 0.0],
                [0.04, 0.01],
                [0.01, 0.01],
                [0.01, 0.04],
                [0.0, 0.04],
            ],
            vec![
                line(0, 1),
                line(1, 2),
                line(2, 3),
                line(3, 4),
                line(4, 5),
                line(5, 0),
            ],
            vec![],
        );
        let r = 0.005;
        sketch_fillet(&mut s, 3, r).unwrap();
        let k = 1.0 - std::f64::consts::PI / 4.0;
        let base = profile(&s).unwrap().area();
        assert!(
            ((base - (0.0007 + r * r * k)) / base).abs() < 1e-5,
            "{base}"
        );
        let d = 0.001;
        let area = offset_area(s, &[0, 1, 2, 3, 4, 5, 6], d);
        let expected =
            (0.04 + 2.0 * d) * (0.01 + 2.0 * d) + (0.01 + 2.0 * d) * 0.03 + (r - d).powi(2) * k;
        assert!(
            ((area - expected) / expected).abs() < 1e-3,
            "{area} vs {expected}"
        );
    }

    #[test]
    fn tools_ignore_non_finite_input() {
        let s0 = rectangle();
        let mut s = s0.clone();
        assert!(offset(&mut s, &[0, 1, 2, 3], f64::NAN).is_empty());
        trim(&mut s, 0, [f64::NAN, 0.0]);
        pattern_circular(&mut s, &[0], [f64::INFINITY, 0.0], 3, 360.0);
        assert_eq!(s, s0);
    }

    #[test]
    fn splitting_an_arc_keeps_one_radius() {
        // Two upright lines cross the arc; trimming between them splits it.
        let mut s2 = sketch(
            vec![
                [0.0, 0.0],
                [0.01, 0.0],
                [-0.01, 0.0],
                [0.005, -0.02],
                [0.005, 0.02],
                [-0.005, -0.02],
                [-0.005, 0.02],
            ],
            vec![
                Entity::Arc {
                    c: 0,
                    a: 1,
                    b: 2,
                    construction: false,
                },
                line(3, 4),
                line(5, 6),
            ],
            vec![],
        );
        trim(&mut s2, 0, [0.0, 0.01]);
        assert_eq!(s2.entities.len(), 4);
        assert!(s2.constraints.contains(&Equal(0, 3)));
    }

    #[test]
    fn trim_removes_the_piece_between_crossings() {
        let mut s = sketch(
            vec![
                [0.0, 0.0],
                [0.03, 0.0],
                [0.01, -0.01],
                [0.01, 0.01],
                [0.02, -0.01],
                [0.02, 0.01],
            ],
            vec![line(0, 1), line(2, 3), line(4, 5)],
            vec![],
        );
        trim(&mut s, 0, [0.015, 0.0]);
        assert_eq!(s.entities.len(), 4);
        fn ends(s: &Sketch, e: usize) -> ([f64; 2], [f64; 2]) {
            match s.entities[e] {
                Entity::Line { a, b, .. } => (s.points[a], s.points[b]),
                _ => panic!(),
            }
        }
        let (a, b) = ends(&s, 0);
        assert!(close(a, [0.0, 0.0], 1e-12) && close(b, [0.01, 0.0], 1e-12));
        let (a, b) = ends(&s, 3);
        assert!(close(a, [0.02, 0.0], 1e-12) && close(b, [0.03, 0.0], 1e-12));
        // The upright line keeps the half below the cut away at the crossing.
        trim(&mut s, 1, [0.01, 0.005]);
        let (a, b) = ends(&s, 1);
        assert!(close(a, [0.01, -0.01], 1e-12) && close(b, [0.01, 0.0], 1e-12));
        // Trimming a line that crosses nothing deletes it.
        s.points.extend([[0.0, 0.05], [0.01, 0.05]]);
        s.entities
            .push(line(s.points.len() - 2, s.points.len() - 1));
        trim(&mut s, 4, [0.005, 0.05]);
        assert_eq!(s.entities.len(), 4);
    }

    #[test]
    fn mirror_and_patterns_copy_entities() {
        let mut s = rectangle();
        s.points.push([0.05, -0.01]);
        s.points.push([0.05, 0.03]);
        s.entities.push(Entity::Line {
            a: 4,
            b: 5,
            construction: true,
        });
        mirror(&mut s, &[0, 1, 2, 3], 4);
        assert_eq!(s.entities.len(), 9);
        let mirrored: Vec<f64> = s.points[6..].iter().map(|p| p[0]).collect();
        assert!(mirrored
            .iter()
            .all(|x| (0.06 - 1e-12..=0.1 + 1e-12).contains(x)));

        let mut s = sketch(
            vec![[0.0, 0.0]],
            vec![Entity::Circle {
                c: 0,
                r: 0.002,
                construction: false,
            }],
            vec![],
        );
        pattern_linear(&mut s, &[0], [1.0, 0.0], 3, 0.01);
        assert_eq!(s.entities.len(), 3);
        assert!(close(s.points[2], [0.02, 0.0], 1e-12));
        pattern_circular(&mut s, &[0], [0.0, 0.01], 4, 360.0);
        assert_eq!(s.entities.len(), 6);
        assert!(close(s.points[4], [0.0, 0.02], 1e-12), "{:?}", s.points);
    }
}
