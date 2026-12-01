//! From design variables to the density that is built: smoothing, sharpening, 45-degree rule.
//! Every link can carry a gradient back exactly.
use crate::filter::DensityFilter;
use rayon::prelude::*;
use topo_core::design::BuildDir;
use topo_core::{Cell, Grid};

/// Smooth step (Wang, Lazarov and Sigmund 2011) about `eta`. `beta` 0 leaves values alone.
fn sharpen(x: f64, beta: f64, eta: f64) -> f64 {
    if beta == 0.0 {
        return x;
    }
    let t = (beta * eta).tanh();
    (t + (beta * (x - eta)).tanh()) / (t + (beta * (1.0 - eta)).tanh())
}

fn sharpen_slope(x: f64, beta: f64, eta: f64) -> f64 {
    if beta == 0.0 {
        return 1.0;
    }
    let s = (beta * (x - eta)).tanh();
    beta * (1.0 - s * s) / ((beta * eta).tanh() + (beta * (1.0 - eta)).tanh())
}

/// Langelaar's layer filter: a cell can hold no more than the fullest of the cells below it.
struct Layers {
    grid: Grid,
    cells: Vec<Cell>,
    axis: usize,
    /// Grid index of the k-th printed layer.
    order: Vec<usize>,
    /// Offsets inside a layer towards the supporting cells.
    under: Vec<[isize; 3]>,
    q: f64,
}

const P: f64 = 40.0;
const EPS: f64 = 1e-4;
const TINY: f64 = 1e-200;

impl Layers {
    fn new(grid: Grid, cells: &[Cell], dir: BuildDir) -> Self {
        let n = [grid.nx, grid.ny, grid.nz];
        let axis = dir.axis.min(2);
        let mut order: Vec<usize> = (0..n[axis]).collect();
        if !dir.positive {
            order.reverse();
        }
        // The plate is under the first layer that holds part of the solid.
        let has = |l: usize| {
            (0..cells.len()).any(|e| cells[e] != Cell::Void && grid.elem_ijk(e)[axis] == l)
        };
        while order.len() > 1 && !has(order[0]) {
            order.remove(0);
        }
        let mut under = vec![[0isize; 3]];
        for a in (0..3).filter(|&a| a != axis && n[a] > 1) {
            for s in [-1, 1] {
                let mut o = [0; 3];
                o[a] = s;
                under.push(o);
            }
        }
        let q = P + (under.len() as f64).ln() / 0.5f64.ln();
        Self {
            grid,
            cells: cells.to_vec(),
            axis,
            order,
            under,
            q,
        }
    }

    fn layer(&self, k: usize) -> Vec<usize> {
        let g = &self.grid;
        let n = [g.nx, g.ny, g.nz];
        let (b, c) = ((self.axis + 1) % 3, (self.axis + 2) % 3);
        let mut out = Vec::with_capacity(n[b] * n[c]);
        for v in 0..n[c] {
            for u in 0..n[b] {
                let mut p = [0; 3];
                p[self.axis] = self.order[k];
                p[b] = u;
                p[c] = v;
                out.push(g.elem(p[0], p[1], p[2]));
            }
        }
        out
    }

    fn below(&self, e: usize, k: usize) -> impl Iterator<Item = usize> + '_ {
        let g = self.grid;
        let n = [g.nx as isize, g.ny as isize, g.nz as isize];
        let p = g.elem_ijk(e).map(|v| v as isize);
        self.under.iter().filter_map(move |o| {
            let mut q: [isize; 3] = std::array::from_fn(|a| p[a] + o[a]);
            q[self.axis] = self.order[k - 1] as isize;
            (0..3)
                .all(|a| q[a] >= 0 && q[a] < n[a])
                .then(|| g.elem(q[0] as usize, q[1] as usize, q[2] as usize))
        })
    }

    /// Fullest supporting cell, smoothed, and the factor its slope shares.
    fn support(&self, e: usize, k: usize, out: &[f64]) -> (f64, f64) {
        let s: f64 = self
            .below(e, k)
            .map(|b| out[b].max(0.0).powf(P))
            .sum::<f64>()
            + TINY;
        let v = s.powf(1.0 / self.q);
        (v, v / s * P / self.q)
    }

    fn apply(&self, x: &[f64]) -> Vec<f64> {
        let mut out = x.to_vec();
        for k in 1..self.order.len() {
            let layer = self.layer(k);
            let new: Vec<f64> = layer
                .par_iter()
                .with_min_len(256)
                .map(|&e| {
                    if self.cells[e] != Cell::Design {
                        return x[e];
                    }
                    let (s, _) = self.support(e, k, &out);
                    0.5 * (x[e] + s - ((x[e] - s).powi(2) + EPS).sqrt() + EPS.sqrt())
                })
                .collect();
            layer.iter().zip(new).for_each(|(&e, v)| out[e] = v);
        }
        out
    }

    /// Gradient by the result `out` back to the blueprint `x`.
    fn transpose(&self, x: &[f64], out: &[f64], y: &[f64]) -> Vec<f64> {
        let mut seed = y.to_vec();
        let mut dx = vec![0.0; y.len()];
        for k in (0..self.order.len()).rev() {
            for e in self.layer(k) {
                if self.cells[e] != Cell::Design {
                    continue;
                }
                if k == 0 {
                    dx[e] = seed[e];
                    continue;
                }
                let (s, share) = self.support(e, k, out);
                let r = (x[e] - s) / ((x[e] - s).powi(2) + EPS).sqrt();
                dx[e] = 0.5 * (1.0 - r) * seed[e];
                let ds = 0.5 * (1.0 + r) * seed[e] * share;
                if ds != 0.0 {
                    for b in self.below(e, k) {
                        if self.cells[b] == Cell::Design {
                            seed[b] += ds * out[b].max(0.0).powf(P - 1.0);
                        }
                    }
                }
            }
        }
        dx
    }
}

/// Solid design cells with nothing solid under them at 45 degrees.
pub fn unsupported(grid: Grid, cells: &[Cell], rho: &[f32], dir: BuildDir) -> usize {
    let l = Layers::new(grid, cells, dir);
    (1..l.order.len())
        .flat_map(|k| l.layer(k).into_iter().map(move |e| (e, k)))
        .filter(|&(e, k)| {
            cells[e] == Cell::Design && rho[e] >= 0.5 && !l.below(e, k).any(|b| rho[b] >= 0.5)
        })
        .count()
}

/// The whole chain, with the values of the last forward pass kept for the way back.
pub struct Chain {
    filter: DensityFilter,
    cells: Vec<Cell>,
    layers: Option<Layers>,
    pub beta: f64,
    pub eta: f64,
    smooth: Vec<f64>,
    sharp: Vec<f64>,
    rho: Vec<f64>,
}

impl Chain {
    pub fn new(grid: Grid, radius: f64, cells: &[Cell], overhang: Option<BuildDir>) -> Self {
        Self {
            filter: DensityFilter::new(grid, radius, cells),
            cells: cells.to_vec(),
            layers: overhang.map(|d| Layers::new(grid, cells, d)),
            beta: 0.0,
            eta: 0.5,
            smooth: vec![],
            sharp: vec![],
            rho: vec![],
        }
    }

    pub fn apply(&mut self, x: &[f64]) -> &[f64] {
        self.smooth = self.filter.apply(x);
        let (beta, eta) = (self.beta, self.eta);
        self.sharp = self
            .smooth
            .par_iter()
            .with_min_len(4096)
            .zip(&self.cells)
            .map(|(v, c)| match c {
                Cell::Design => sharpen(*v, beta, eta),
                _ => *v,
            })
            .collect();
        self.rho = match &self.layers {
            Some(l) => l.apply(&self.sharp),
            None => self.sharp.clone(),
        };
        &self.rho
    }

    /// Raises the sharpening and moves its threshold so the same design keeps its amount of
    /// material; otherwise every half-full strut would vanish at once.
    pub fn raise(&mut self, beta: f64, x: &[f64]) {
        let want = self.apply(x).iter().sum::<f64>();
        self.beta = beta;
        let (mut lo, mut hi) = (0.05, 0.95);
        for _ in 0..20 {
            self.eta = 0.5 * (lo + hi);
            if self.apply(x).iter().sum::<f64>() > want {
                lo = self.eta;
            } else {
                hi = self.eta;
            }
        }
    }

    /// Gradient by density to gradient by design variable, at the last `apply`.
    pub fn transpose(&self, y: &[f64]) -> Vec<f64> {
        let back;
        let y = match &self.layers {
            Some(l) => {
                back = l.transpose(&self.sharp, &self.rho, y);
                &back
            }
            None => y,
        };
        let z: Vec<f64> = y
            .par_iter()
            .with_min_len(4096)
            .zip(self.smooth.par_iter().zip(&self.cells))
            .map(|(y, (v, c))| match c {
                Cell::Design => y * sharpen_slope(*v, self.beta, self.eta),
                _ => 0.0,
            })
            .collect();
        self.filter.transpose(&z)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(chain: &mut Chain, n: usize, design: impl Fn(usize) -> bool) {
        let x: Vec<f64> = (0..n)
            .map(|e| {
                if design(e) {
                    0.15 + 0.7 * (e as f64 * 12.9898).sin().abs()
                } else {
                    (e % 2) as f64
                }
            })
            .collect();
        let y: Vec<f64> = (0..n).map(|e| (e as f64 * 0.77).cos()).collect();
        let value =
            |c: &mut Chain, x: &[f64]| c.apply(x).iter().zip(&y).map(|(a, b)| a * b).sum::<f64>();
        value(chain, &x);
        let grad = chain.transpose(&y);
        let top = grad.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        for e in (0..n).filter(|&e| design(e)) {
            let h = 1e-6;
            let (mut a, mut b) = (x.clone(), x.clone());
            a[e] += h;
            b[e] -= h;
            let fd = (value(chain, &a) - value(chain, &b)) / (2.0 * h);
            assert!(
                (grad[e] - fd).abs() < 1e-6 * top,
                "cell {e}: {} {fd}",
                grad[e]
            );
        }
    }

    fn mixed(g: Grid) -> Vec<Cell> {
        let mut c = vec![Cell::Design; g.elements()];
        c[g.elem(1, 1, 0)] = Cell::Keep;
        c[g.elem(2, 2, 1)] = Cell::Keep;
        c[g.elem(3, 1, 1)] = Cell::Void;
        c
    }

    #[test]
    fn gradients_match_for_every_link_and_direction() {
        let g = Grid::new(5, 4, 3, 1.0);
        let cells = mixed(g);
        let design = |e: usize| cells[e] == Cell::Design;
        for beta in [0.0, 1.0, 8.0] {
            let mut dirs = vec![None];
            for axis in 0..3 {
                for positive in [true, false] {
                    dirs.push(Some(BuildDir { axis, positive }));
                }
            }
            for d in dirs {
                let mut c = Chain::new(g, 1.5, &cells, d);
                c.beta = beta;
                c.eta = 0.4;
                // Odd cells of other kinds hold 1; make keep cells 1 and void cells 0.
                let n = g.elements();
                check(&mut c, n, design);
            }
        }
    }

    #[test]
    fn plate_gradients() {
        let g = Grid::new(6, 5, 1, 1.0);
        let cells = vec![Cell::Design; 30];
        let dir = BuildDir {
            axis: 1,
            positive: true,
        };
        let mut c = Chain::new(g, 1.5, &cells, Some(dir));
        c.beta = 4.0;
        check(&mut c, 30, |_| true);
    }

    #[test]
    fn a_floating_bar_vanishes_and_a_45_degree_ramp_stays() {
        let g = Grid::new(9, 6, 1, 1.0);
        let cells = vec![Cell::Design; 54];
        let dir = BuildDir {
            axis: 1,
            positive: true,
        };
        let l = Layers::new(g, &cells, dir);
        let mut bar = vec![0.0; 54];
        let mut ramp = vec![0.0; 54];
        for i in 0..9 {
            bar[g.elem(i, 3, 0)] = 1.0;
        }
        for j in 0..6 {
            ramp[g.elem(j, j, 0)] = 1.0;
        }
        assert!(l.apply(&bar).iter().all(|v| *v < 0.05));
        let r = l.apply(&ramp);
        for j in 0..6 {
            assert!(r[g.elem(j, j, 0)] > 0.9, "layer {j}");
        }
        let as32 = |v: &[f64]| v.iter().map(|v| *v as f32).collect::<Vec<_>>();
        assert_eq!(unsupported(g, &cells, &as32(&bar), dir), 9);
        assert_eq!(unsupported(g, &cells, &as32(&ramp), dir), 0);
        // Upside down the ramp hangs from nothing but is still a ramp.
        let down = BuildDir {
            axis: 1,
            positive: false,
        };
        assert_eq!(unsupported(g, &cells, &as32(&ramp), down), 0);
    }

    #[test]
    fn sharpening_keeps_the_ends() {
        for b in [0.0, 1.0, 16.0] {
            for eta in [0.3, 0.5, 0.8] {
                let (a, z) = (sharpen(0.0, b, eta), sharpen(1.0, b, eta));
                assert!(a.abs() < 1e-15 && (z - 1.0).abs() < 1e-15);
            }
        }
    }
}
