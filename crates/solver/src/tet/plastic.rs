//! Small-strain plasticity on ten-node tetrahedra: von Mises flow with hardening, optionally
//! weaker in tension than in compression (Drucker-Prager with volume-preserving flow), and
//! rigid flat platens with friction.
use super::fem::{Dmat, Elastic, Model, Sym};
use super::shape::ShapeError;
use super::sparse::{add, conjugate_gradients, dot, Blocks, Multigrid};
use crate::element::elasticity;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use topo_core::material::Hardening;

#[derive(Clone, Debug)]
pub struct Law {
    pub e: f64,
    pub nu: f64,
    pub flow: Hardening,
    /// Yield in compression over yield in tension.
    pub ratio: f64,
}

/// State of one integration point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    /// Plastic strain, engineering shear.
    pub plastic: Sym,
    /// Equivalent plastic strain.
    pub p: f64,
}

pub struct Response {
    pub stress: Sym,
    pub state: Point,
    pub tangent: Option<Dmat>,
}

impl Law {
    /// Slope on the mean stress and share of the tensile flow stress in `q + a p = k`.
    fn cone(&self) -> (f64, f64) {
        (
            3.0 * (self.ratio - 1.0) / (self.ratio + 1.0),
            2.0 * self.ratio / (self.ratio + 1.0),
        )
    }

    /// Stress from total strain and the state at the start of the step.
    pub fn respond(&self, strain: &Sym, old: &Point, tangent: bool) -> Response {
        self.respond_scaled(strain, old, tangent, 1.0)
    }

    /// As `respond`, with the flow stress multiplied by `scale` (strain-rate strengthening).
    pub fn respond_scaled(&self, strain: &Sym, old: &Point, tangent: bool, scale: f64) -> Response {
        let g = self.e / (2.0 * (1.0 + self.nu));
        let k = self.e / (3.0 * (1.0 - 2.0 * self.nu));
        let el: Sym = std::array::from_fn(|i| strain[i] - old.plastic[i]);
        let vol = el[0] + el[1] + el[2];
        let p = k * vol;
        // Trial deviator; shear strains are engineering.
        let s: Sym = std::array::from_fn(|i| {
            if i < 3 {
                2.0 * g * (el[i] - vol / 3.0)
            } else {
                g * el[i]
            }
        });
        let norm2: f64 = (0..3).map(|i| s[i] * s[i]).sum::<f64>()
            + 2.0 * (3..6).map(|i| s[i] * s[i]).sum::<f64>();
        let q = (1.5 * norm2).sqrt();
        let (a, share) = self.cone();
        let limit = |x: f64| share * scale * self.flow.flow(x) - a * p;
        if q <= limit(old.p) {
            let mut out: Sym = s;
            for v in out.iter_mut().take(3) {
                *v += p;
            }
            return Response {
                stress: out,
                state: *old,
                tangent: tangent.then(|| elasticity(self.e, self.nu)),
            };
        }
        // q - 3 G d = limit(p + d), bracketed because the power law is vertical at zero.
        let f = |d: f64| q - 3.0 * g * d - limit(old.p + d).max(0.0);
        let (mut lo, mut hi) = (0.0, q / (3.0 * g));
        let mut d = 0.5 * hi;
        for _ in 0..60 {
            let v = f(d);
            if v > 0.0 {
                lo = d;
            } else {
                hi = d;
            }
            let slope = -3.0 * g - share * scale * self.flow.slope(old.p + d);
            let next = d - v / slope;
            let next = if next > lo && next < hi {
                next
            } else {
                0.5 * (lo + hi)
            };
            if (next - d).abs() <= 1e-14 + 1e-12 * next {
                d = next;
                break;
            }
            d = next;
        }
        let theta = 1.0 - 3.0 * g * d / q;
        let mut stress: Sym = s.map(|v| v * theta);
        let mut state = *old;
        state.p += d;
        for i in 0..6 {
            let dir = 1.5 * s[i] / q * d;
            state.plastic[i] += if i < 3 { dir } else { 2.0 * dir };
        }
        for v in stress.iter_mut().take(3) {
            *v += p;
        }
        let tangent = tangent.then(|| {
            let h = share * scale * self.flow.slope(state.p);
            let n: Sym = s.map(|v| v / norm2.sqrt());
            let bar = 1.0 / (1.0 + h / (3.0 * g)) - (1.0 - theta);
            std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    let mut v = -2.0 * g * bar * n[i] * n[j];
                    if i < 3 && j < 3 {
                        v += k - 2.0 * g * theta / 3.0;
                    }
                    if i == j {
                        v += if i < 3 { 2.0 * g * theta } else { g * theta };
                    }
                    v
                })
            })
        });
        Response {
            stress,
            state,
            tangent,
        }
    }
}

/// A rigid flat platen: `normal` points into the part, and the platen sits at `place` along it.
#[derive(Clone, Copy, Debug)]
pub struct Platen {
    pub axis: usize,
    /// +1 when the part is above the platen along the axis.
    pub side: f64,
    /// Where the platen is now.
    pub place: f64,
    pub friction: f64,
}

#[derive(Clone, Copy, Debug, Default)]
struct Touch {
    /// Tangential spring stretch carried by friction.
    slip: [f64; 2],
    on: bool,
}

pub struct Nonlinear<'a> {
    pub model: &'a Model,
    pub elastic: &'a Elastic,
    pub law: Law,
    pub u: Vec<f64>,
    pub points: Vec<[Point; 4]>,
    pub platens: Vec<Platen>,
    /// Outer points with the area each stands for.
    outer: Vec<(usize, f64)>,
    touch: Vec<Vec<Touch>>,
    /// Displacements at the end of the last finished step.
    base: Vec<f64>,
    spring: f64,
    /// Multigrid built from an earlier tangent, kept while it still works well: building it
    /// costs far more than a few extra conjugate-gradient steps.
    precond: Option<Multigrid>,
    /// Conjugate-gradient steps the first solve with it took, and whether to rebuild it.
    fresh_cost: usize,
    stale: bool,
}

pub struct StepReport {
    pub iterations: usize,
    pub rel_residual: f64,
}

impl<'a> Nonlinear<'a> {
    /// Springs as the platens will push, for building `Elastic::with_springs`.
    pub fn platen_springs(
        model: &Model,
        e: f64,
        platens: &[Platen],
        at: &[Vec<usize>],
    ) -> Vec<(usize, [f64; 3])> {
        let mut area = vec![0.0; model.points.len()];
        for f in &model.faces {
            for n in &f.nodes[3..] {
                area[*n as usize] += f.area / 3.0;
            }
        }
        let spring = 20.0 * e / model.spacing;
        let mut out = vec![];
        for (p, nodes) in platens.iter().zip(at) {
            for n in nodes {
                let mut k = [0.05 * spring * area[*n]; 3];
                k[p.axis] = spring * area[*n];
                out.push((*n, k));
            }
        }
        out
    }

    pub fn new(model: &'a Model, elastic: &'a Elastic, law: Law, platens: Vec<Platen>) -> Self {
        let mut area = std::collections::BTreeMap::new();
        for f in &model.faces {
            for n in &f.nodes[3..] {
                *area.entry(*n as usize).or_insert(0.0) += f.area / 3.0;
            }
        }
        let outer: Vec<(usize, f64)> = area.into_iter().collect();
        Self {
            u: vec![0.0; model.dofs()],
            base: vec![0.0; model.dofs()],
            points: vec![[Point::default(); 4]; model.tets.len()],
            touch: vec![vec![Touch::default(); outer.len()]; platens.len()],
            spring: 20.0 * law.e / model.spacing,
            precond: None,
            fresh_cost: 0,
            stale: true,
            outer,
            platens,
            law,
            model,
            elastic,
        }
    }

    /// Stresses for displacements `u`, without keeping them.
    fn stress(&self, t: usize, q: usize, e: &Sym) -> Sym {
        self.law.respond(e, &self.points[t][q], false).stress
    }

    /// Platen forces on the part, and their stiffness per point (diagonal per direction).
    /// Multigrid for the current tangent `k` (contact springs included). The coarse levels see
    /// each element as elastic material softened as a whole: the tangent's own
    /// direction-dependent softening confuses them.
    fn preconditioner(
        &self,
        tangents: &[[Dmat; 4]],
        contact: &[(usize, [f64; 3], [f64; 3])],
        k: Blocks,
        fixed: &[bool],
    ) -> Multigrid {
        let elastic = self.elastic.d;
        let full: f64 = (0..6).map(|i| elastic[i][i]).sum();
        let mut vertex = self.model.vertex_stiffness_with(|t| {
            let now: f64 = tangents[t]
                .iter()
                .map(|d| (0..6).map(|i| d[i][i]).sum::<f64>())
                .sum::<f64>()
                / 4.0;
            let s = (now / full).clamp(1e-3, 1.0);
            elastic.map(|r| r.map(|v| v * s))
        });
        for (n, _, s) in contact {
            if *n < self.model.corners {
                let d = vertex.find(*n, *n as u32);
                for a in 0..3 {
                    vertex.val[d][4 * a] += s[a];
                }
            }
        }
        self.model.multigrid(k, vertex, fixed)
    }

    fn contact(&self, u: &[f64]) -> (Vec<(usize, [f64; 3], [f64; 3])>, Vec<Vec<Touch>>) {
        let mut out = vec![];
        let mut all = vec![];
        for (k, pl) in self.platens.iter().enumerate() {
            let mut now = self.touch[k].clone();
            let t = [(pl.axis + 1) % 3, (pl.axis + 2) % 3];
            for (i, (n, area)) in self.outer.iter().enumerate() {
                let x = self.model.points[*n][pl.axis] + u[3 * n + pl.axis];
                let gap = pl.side * (x - pl.place);
                if gap >= 0.0 {
                    now[i] = Touch::default();
                    continue;
                }
                let stiff = self.spring * area;
                let push = -gap * stiff;
                let mut f = [0.0; 3];
                let mut s = [0.0; 3];
                f[pl.axis] = pl.side * push;
                s[pl.axis] = stiff;
                // Friction: an elastic spring that slides at the Coulomb limit. A trace of it
                // stays when there is none, so the part cannot drift away.
                let kt = 0.05 * stiff;
                let old = self.touch[k][i];
                let mut stretch: [f64; 2] = std::array::from_fn(|a| {
                    old.slip[a] + u[3 * n + t[a]] - self.base[3 * n + t[a]]
                });
                let force = kt * stretch[0].hypot(stretch[1]);
                let top = pl.friction.max(1e-4) * push;
                let mut kt_now = kt;
                if force > top {
                    stretch = stretch.map(|v| v * top / force);
                    kt_now = kt * top / force;
                }
                for a in 0..2 {
                    f[t[a]] = -kt * stretch[a];
                    s[t[a]] = kt_now;
                }
                now[i] = Touch {
                    slip: stretch,
                    on: true,
                };
                out.push((*n, f, s));
            }
            all.push(now);
        }
        (out, all)
    }

    /// Force on each platen along its axis (positive squeezes the part).
    pub fn platen_force(&self, k: usize) -> f64 {
        let pl = &self.platens[k];
        self.outer
            .iter()
            .map(|(n, area)| {
                let x = self.model.points[*n][pl.axis] + self.u[3 * n + pl.axis];
                (-pl.side * (x - pl.place)).max(0.0) * self.spring * area
            })
            .sum()
    }

    /// Solves for equilibrium. `hold` gives the wanted displacements at held directions.
    pub fn step(
        &mut self,
        force: &[f64],
        hold: Option<&[f64]>,
        tolerance: f64,
        cancel: &AtomicBool,
    ) -> Result<StepReport, ShapeError> {
        let fixed = &self.elastic.fixed;
        let mut report = StepReport {
            iterations: 0,
            rel_residual: f64::INFINITY,
        };
        let mut u = self.u.clone();
        if let Some(hold) = hold {
            // Start from the elastic answer to the new movement, so no element takes it all.
            let mut du: Vec<f64> = (0..u.len())
                .map(|i| if fixed[i] { hold[i] - u[i] } else { 0.0 })
                .collect();
            let zero = vec![0.0; u.len()];
            let r = self.elastic.solve(self.model, &zero, &mut du, 1e-4, cancel);
            if r.cancelled {
                return Err(ShapeError::Cancelled);
            }
            add(&mut u, 1.0, &du);
        }
        let mut last = f64::INFINITY;
        for it in 0..40 {
            if cancel.load(Ordering::Relaxed) {
                return Err(ShapeError::Cancelled);
            }
            let inner = self.model.internal(|t, q, e| self.stress(t, q, e), &u);
            let (contact, _) = self.contact(&u);
            let mut r: Vec<f64> = force.iter().zip(&inner).map(|(f, i)| f - i).collect();
            // Size to compare with: forces at held places, contacts and loads.
            let mut size = dot(force, force);
            for i in 0..r.len() {
                if fixed[i] {
                    size += inner[i] * inner[i];
                    r[i] = 0.0;
                }
            }
            for (n, f, _) in &contact {
                for a in 0..3 {
                    size += f[a] * f[a];
                    if !fixed[3 * n + a] {
                        r[3 * n + a] += f[a];
                    }
                }
            }
            let left = dot(&r, &r);
            if size == 0.0 && left == 0.0 {
                break;
            }
            // With nothing pushing back yet there is nothing to compare with.
            let rel = if size == 0.0 {
                1.0
            } else {
                (left / size).sqrt()
            };
            report.rel_residual = rel;
            report.iterations = it;
            if rel < tolerance {
                break;
            }
            if !rel.is_finite() || (it > 20 && rel > 0.9 * last) || it == 39 {
                return Err(ShapeError::NotConverged { rel_residual: rel });
            }
            last = rel;
            let tangents: Vec<[Dmat; 4]> = (0..self.model.tets.len())
                .into_par_iter()
                .map(|t| {
                    let v = self.model.local(t, &u);
                    std::array::from_fn(|q| {
                        let e = super::fem::strain(&self.model.at(t, q).0, &v);
                        self.law
                            .respond(&e, &self.points[t][q], true)
                            .tangent
                            .expect("tangent was asked for")
                    })
                })
                .collect();
            let mut k = self.model.stiffness(|t, q| tangents[t][q]);
            for (n, _, s) in &contact {
                let d = k.find(*n, *n as u32);
                for a in 0..3 {
                    k.val[d][4 * a] += s[a];
                }
            }
            let rebuild = self.stale || self.precond.is_none();
            if rebuild {
                self.precond = Some(self.preconditioner(&tangents, &contact, k.clone(), fixed));
            }
            k.hold(fixed);
            let mg = self.precond.as_ref().expect("built above");
            let mut du = vec![0.0; u.len()];
            let cg = conjugate_gradients(
                |x, y| k.multiply(x, y),
                mg,
                &r,
                &mut du,
                // Inexact Newton: each step solved to a tenth of its own size. Asking more
                // (a tenth of the residual) took 93 s instead of 69 s on the compression test,
                // with the same answers.
                0.1,
                80,
                cancel,
            );
            // Rebuild when the kept one has clearly fallen behind the material.
            if rebuild {
                self.fresh_cost = cg.iterations;
                self.stale = false;
            } else if cg.iterations > (2 * self.fresh_cost).max(self.fresh_cost + 12)
                || !cg.converged
            {
                self.stale = true;
            }
            if cg.cancelled {
                return Err(ShapeError::Cancelled);
            }
            if du.iter().any(|v| !v.is_finite()) {
                return Err(ShapeError::NotConverged { rel_residual: rel });
            }
            // Shorten the step when it makes things worse.
            let mut t = 1.0;
            for _ in 0..7 {
                let mut next = u.clone();
                add(&mut next, t, &du);
                let inner = self.model.internal(|e, q, s| self.stress(e, q, s), &next);
                let (contact, _) = self.contact(&next);
                let mut r2: Vec<f64> = force.iter().zip(&inner).map(|(f, i)| f - i).collect();
                for (n, f, _) in &contact {
                    for a in 0..3 {
                        r2[3 * n + a] += f[a];
                    }
                }
                let left: f64 = r2
                    .iter()
                    .zip(fixed)
                    .filter(|(_, f)| !**f)
                    .map(|(v, _)| v * v)
                    .sum();
                if left < dot(&r, &r) || t < 0.02 {
                    break;
                }
                t *= 0.5;
            }
            add(&mut u, t, &du);
        }
        // Keep the step.
        let model = self.model;
        let law = &self.law;
        let new: Vec<[Point; 4]> = (0..model.tets.len())
            .into_par_iter()
            .map(|t| {
                let v = model.local(t, &u);
                std::array::from_fn(|q| {
                    let e = super::fem::strain(&model.at(t, q).0, &v);
                    law.respond(&e, &self.points[t][q], false).state
                })
            })
            .collect();
        let (_, touch) = self.contact(&u);
        self.points = new;
        self.touch = touch;
        self.base = u.clone();
        self.u = u;
        Ok(report)
    }

    /// Stress at the corners now.
    pub fn corner_stress(&self) -> Vec<Sym> {
        let d = elasticity(self.law.e, self.law.nu);
        self.model.corner_average(|t| {
            let v = self.model.local(t, &self.u);
            std::array::from_fn(|q| {
                let e = super::fem::strain(&self.model.at(t, q).0, &v);
                let el: Sym = std::array::from_fn(|i| e[i] - self.points[t][q].plastic[i]);
                super::fem::times(&d, &el)
            })
        })
    }

    pub fn corner_plastic(&self) -> Vec<f64> {
        self.model
            .corner_average(|t| std::array::from_fn(|q| [self.points[t][q].p]))
            .into_iter()
            .map(|v| v[0].max(0.0))
            .collect()
    }

    /// Largest equivalent plastic strain, as the mean over a tetrahedron, and where.
    pub fn worst(&self) -> (f64, usize) {
        self.points
            .iter()
            .enumerate()
            .map(|(t, p)| (p.iter().map(|q| q.p).sum::<f64>() / 4.0, t))
            .fold((0.0, 0), |m, v| if v.0 > m.0 { v } else { m })
    }

    /// Share of the volume that has yielded.
    pub fn yielded(&self) -> f64 {
        let (mut on, mut all) = (0.0, 0.0);
        for (t, p) in self.points.iter().enumerate() {
            let v = self.model.shape(t).volume;
            all += v;
            on += v * p.iter().filter(|q| q.p > 0.0).count() as f64 / 4.0;
        }
        on / all
    }

    /// Force at held directions that the rest of the part is pulled with.
    pub fn reaction(&self, nodes: &[usize], axis: usize) -> f64 {
        let inner = self.model.internal(
            |t, q, e| {
                // The state is already that of `u`, so respond from it elastically.
                let el: Sym = std::array::from_fn(|i| e[i] - self.points[t][q].plastic[i]);
                super::fem::times(&self.elastic.d, &el)
            },
            &self.u,
        );
        nodes.iter().map(|n| inner[3 * n + axis]).sum()
    }

    pub fn touching(&self, k: usize) -> usize {
        self.touch[k].iter().filter(|t| t.on).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tet::mesh::fill;

    fn steel() -> Law {
        Law {
            e: 200e9,
            nu: 0.3,
            flow: Hardening {
                a: 250e6,
                b: 500e6,
                n: 0.3,
                source: String::new(),
                temperature: 20.0,
            },
            ratio: 1.0,
        }
    }
    fn bar(size: [f64; 3], s: f64) -> Model {
        let f = move |x: [f64; 3]| {
            (0..3)
                .map(|a| x[a].min(size[a] - x[a]))
                .fold(f64::INFINITY, f64::min)
        };
        Model::new(&fill([0.0; 3], size, s, &f))
    }

    #[test]
    fn tangent_matches_finite_differences() {
        for ratio in [1.0] {
            let law = Law { ratio, ..steel() };
            let old = Point {
                plastic: [1e-3, -5e-4, -5e-4, 2e-4, 0.0, 1e-4],
                p: 1.1e-3,
            };
            let e = [4e-3, -1e-3, -1.2e-3, 1.5e-3, 8e-4, -6e-4];
            let d = law.respond(&e, &old, true).tangent.unwrap();
            for j in 0..6 {
                let h = 1e-9;
                let (mut a, mut b) = (e, e);
                a[j] += h;
                b[j] -= h;
                let (x, y) = (law.respond(&a, &old, false), law.respond(&b, &old, false));
                for i in 0..6 {
                    let fd = (x.stress[i] - y.stress[i]) / (2.0 * h);
                    assert!(
                        (d[i][j] - fd).abs() < 2e-3 * 200e9,
                        "{i}{j} {} {fd}",
                        d[i][j]
                    );
                }
            }
        }
    }

    #[test]
    fn weaker_in_tension_yields_at_both_given_strengths() {
        let mut law = steel();
        law.flow.b = 0.0;
        law.ratio = 2.0;
        // Uniaxial stress: strain e with lateral contraction.
        let at = |e: f64| {
            let x = [e, -0.3 * e, -0.3 * e, 0.0, 0.0, 0.0];
            law.respond(&x, &Point::default(), false)
        };
        let y = 250e6 / 200e9;
        assert_eq!(at(0.999 * y).state.p, 0.0);
        assert!(at(1.001 * y).state.p > 0.0);
        assert_eq!(at(-1.999 * y).state.p, 0.0);
        assert!(at(-2.001 * y).state.p > 0.0);
    }

    #[test]
    fn plastic_bar_follows_the_hardening_curve() {
        let m = bar([0.1, 0.05, 0.05], 0.025);
        let fixed: Vec<bool> = m
            .points
            .iter()
            .flat_map(|p| {
                let end = p[0] < 1e-9 || p[0] > 0.1 - 1e-9;
                [end, p[1] < 1e-9, p[2] < 1e-9]
            })
            .collect();
        let law = steel();
        let el = Elastic::new(&m, law.e, law.nu, fixed);
        let mut n = Nonlinear::new(&m, &el, law.clone(), vec![]);
        let stop = AtomicBool::new(false);
        for k in 1..=6 {
            let strain = 0.004 * k as f64;
            let mut hold = vec![0.0; m.dofs()];
            for (i, p) in m.points.iter().enumerate() {
                if p[0] > 0.1 - 1e-9 {
                    hold[3 * i] = strain * 0.1;
                }
            }
            let r = n
                .step(&vec![0.0; m.dofs()], Some(&hold), 1e-7, &stop)
                .unwrap();
            assert!(r.iterations < 12, "{}", r.iterations);
            // Known answer: stress = flow(plastic), strain = stress / E + plastic.
            let (mut lo, mut hi) = (0.0, strain);
            for _ in 0..80 {
                let p = 0.5 * (lo + hi);
                if law.flow.flow(p) / law.e + p > strain {
                    hi = p;
                } else {
                    lo = p;
                }
            }
            let want = law.flow.flow(lo);
            let end: Vec<usize> = (0..m.points.len())
                .filter(|i| m.points[*i][0] > 0.1 - 1e-9)
                .collect();
            let f = n.reaction(&end, 0);
            assert!(
                (f / (want * 0.0025) - 1.0).abs() < 1e-4,
                "{f} {}",
                want * 0.0025
            );
            assert!((n.worst().0 - lo).abs() < 1e-6);
            assert!(n.yielded() > 0.999);
        }
    }

    #[test]
    fn platens_without_friction_squeeze_evenly() {
        let m = bar([0.05, 0.1, 0.05], 0.025);
        let law = steel();
        let el = Elastic::new(&m, law.e, law.nu, vec![false; m.dofs()]);
        // Nothing is held: only the platens keep the part in place.
        let mut n = Nonlinear::new(
            &m,
            &el,
            law,
            vec![
                Platen {
                    axis: 1,
                    side: 1.0,
                    place: 0.0,
                    friction: 0.0,
                },
                Platen {
                    axis: 1,
                    side: -1.0,
                    place: 0.1,
                    friction: 0.0,
                },
            ],
        );
        let stop = AtomicBool::new(false);
        n.platens[1].place = 0.1 - 1e-4;
        n.step(&vec![0.0; m.dofs()], None, 1e-6, &stop).unwrap();
        let f = n.platen_force(1);
        // Platen springs take a share of the movement; stress follows what reaches the bar.
        let s = n.corner_stress();
        let mean = s.iter().map(|s| s[1]).sum::<f64>() / s.len() as f64;
        assert!((f / (-mean * 0.0025) - 1.0).abs() < 0.02, "{f} {mean}");
        assert!(mean < -0.9 * 200e6 && mean > -201e6, "{mean}");
        assert!((n.platen_force(0) / f - 1.0).abs() < 1e-3);
    }
}
