//! Method of moving asymptotes (Svanberg 1987) for a few limits and many variables.
//! The convex subproblem is solved through its dual, which has one unknown per limit.
use rayon::prelude::*;

/// Cost of breaking a limit by one unit. Keeps the subproblem solvable when limits conflict.
const PENALTY: f64 = 1e4;
const CHUNK: usize = 8192;

pub struct Mma {
    pub move_limit: f64,
    old1: Vec<f64>,
    old2: Vec<f64>,
    low: Vec<f64>,
    upp: Vec<f64>,
    steps: usize,
}

struct Sub {
    /// Per variable: lower, upper, asymptotes.
    lo: Vec<f64>,
    hi: Vec<f64>,
    low: Vec<f64>,
    upp: Vec<f64>,
    /// Objective first, then limits.
    p: Vec<Vec<f64>>,
    q: Vec<Vec<f64>>,
    b: Vec<f64>,
}

impl Mma {
    pub fn new(move_limit: f64) -> Self {
        Self {
            move_limit,
            old1: vec![],
            old2: vec![],
            low: vec![],
            upp: vec![],
            steps: 0,
        }
    }

    /// Forgets the history, for use after the problem itself changed.
    pub fn restart(&mut self) {
        self.steps = 0;
    }

    /// Variables lie in 0..1. `g[i] <= 0` are the limits; `dg[i]` their gradients.
    pub fn update(&mut self, x: &[f64], df: &[f64], g: &[f64], dg: &[Vec<f64>]) -> Vec<f64> {
        let n = x.len();
        // The objective is scaled to about ten, so the cost of breaking a limit outweighs it.
        let top = (df.iter().map(|v| v.abs()).sum::<f64>() / 10.0).max(1e-300);
        if self.steps < 2 {
            self.low = x.iter().map(|x| x - 0.5).collect();
            self.upp = x.iter().map(|x| x + 0.5).collect();
        } else {
            for j in 0..n {
                let turn = (x[j] - self.old1[j]) * (self.old1[j] - self.old2[j]);
                let k = if turn > 0.0 {
                    1.2
                } else if turn < 0.0 {
                    0.7
                } else {
                    1.0
                };
                let l = x[j] - k * (self.old1[j] - self.low[j]);
                let u = x[j] + k * (self.upp[j] - self.old1[j]);
                self.low[j] = l.clamp(x[j] - 10.0, x[j] - 0.01);
                self.upp[j] = u.clamp(x[j] + 0.01, x[j] + 10.0);
            }
        }
        let m = g.len();
        let mut s = Sub {
            lo: vec![0.0; n],
            hi: vec![0.0; n],
            low: self.low.clone(),
            upp: self.upp.clone(),
            p: vec![],
            q: vec![],
            b: vec![],
        };
        for j in 0..n {
            let (l, u) = (self.low[j], self.upp[j]);
            s.lo[j] = (l + 0.1 * (x[j] - l)).max(x[j] - self.move_limit).max(0.0);
            s.hi[j] = (u - 0.1 * (u - x[j])).min(x[j] + self.move_limit).min(1.0);
        }
        for i in 0..=m {
            let d = |j: usize| if i == 0 { df[j] / top } else { dg[i - 1][j] };
            let pq: Vec<(f64, f64)> = (0..n)
                .into_par_iter()
                .with_min_len(CHUNK)
                .map(|j| {
                    let (a, b) = (self.upp[j] - x[j], x[j] - self.low[j]);
                    let (v, reg) = (d(j), 1e-3 / n as f64);
                    let curve = 0.001 * v.abs() + reg;
                    (
                        a * a * (v.max(0.0) + curve),
                        b * b * ((-v).max(0.0) + curve),
                    )
                })
                .collect();
            let value: f64 = (0..n)
                .into_par_iter()
                .with_min_len(CHUNK)
                .map(|j| pq[j].0 / (self.upp[j] - x[j]) + pq[j].1 / (x[j] - self.low[j]))
                .sum();
            s.b.push(if i == 0 { 0.0 } else { value - g[i - 1] });
            s.p.push(pq.iter().map(|v| v.0).collect());
            s.q.push(pq.iter().map(|v| v.1).collect());
        }
        let y = s.solve();
        self.old2 = std::mem::replace(&mut self.old1, x.to_vec());
        self.steps += 1;
        y
    }
}

/// Dual value, gradient, and minus its Hessian.
struct Dual {
    w: f64,
    grad: Vec<f64>,
    hess: Vec<Vec<f64>>,
}

impl Sub {
    /// Best x_j for multipliers `l`, its merged coefficients, and its curvature (zero when
    /// stuck at a bound).
    fn best(&self, l: &[f64], j: usize) -> (f64, f64, f64, f64) {
        let (mut p, mut q) = (self.p[0][j], self.q[0][j]);
        for (i, l) in l.iter().enumerate() {
            p += l * self.p[i + 1][j];
            q += l * self.q[i + 1][j];
        }
        let (a, b) = (p.sqrt(), q.sqrt());
        let free = (a * self.low[j] + b * self.upp[j]) / (a + b);
        let x = free.clamp(self.lo[j], self.hi[j]);
        let curve = if x == free {
            2.0 * p / (self.upp[j] - x).powi(3) + 2.0 * q / (x - self.low[j]).powi(3)
        } else {
            0.0
        };
        (x, p, q, curve)
    }

    fn dual(&self, l: &[f64]) -> Dual {
        let m = l.len();
        let size = 1 + m + m * m;
        let sum = (0..self.lo.len())
            .into_par_iter()
            .with_min_len(CHUNK)
            .fold(
                || vec![0.0; size],
                |mut s, j| {
                    let (x, p, q, curve) = self.best(l, j);
                    let (a, b) = (1.0 / (self.upp[j] - x), 1.0 / (x - self.low[j]));
                    s[0] += p * a + q * b;
                    let mut slope = [0.0; 8];
                    for i in 0..m {
                        let (p, q) = (self.p[i + 1][j], self.q[i + 1][j]);
                        s[1 + i] += p * a + q * b;
                        slope[i] = p * a * a - q * b * b;
                    }
                    if curve > 0.0 {
                        for i in 0..m {
                            for k in 0..m {
                                s[1 + m + i * m + k] += slope[i] * slope[k] / curve;
                            }
                        }
                    }
                    s
                },
            )
            .reduce(
                || vec![0.0; size],
                |mut a, b| {
                    a.iter_mut().zip(b).for_each(|(a, b)| *a += b);
                    a
                },
            );
        let mut d = Dual {
            w: sum[0],
            grad: vec![0.0; m],
            hess: vec![vec![0.0; m]; m],
        };
        for i in 0..m {
            let over = (l[i] - PENALTY).max(0.0);
            d.w -= l[i] * self.b[i + 1] + 0.5 * over * over;
            d.grad[i] = sum[1 + i] - self.b[i + 1] - over;
            for k in 0..m {
                d.hess[i][k] = sum[1 + m + i * m + k];
            }
            if over > 0.0 {
                d.hess[i][i] += 1.0;
            }
        }
        d
    }

    fn solve(&self) -> Vec<f64> {
        let m = self.b.len() - 1;
        let mut l = vec![1.0; m];
        let mut d = self.dual(&l);
        for _ in 0..80 {
            // Multipliers at zero that want to go below it are left out.
            let on: Vec<bool> = (0..m).map(|i| l[i] > 0.0 || d.grad[i] > 0.0).collect();
            let worst = (0..m)
                .filter(|&i| on[i])
                .map(|i| d.grad[i].abs())
                .fold(0.0, f64::max);
            if worst < 1e-9 {
                break;
            }
            let mut a = vec![vec![0.0; m + 1]; m];
            for i in 0..m {
                for k in 0..m {
                    a[i][k] = if on[i] && on[k] { d.hess[i][k] } else { 0.0 };
                }
                a[i][i] += if on[i] {
                    1e-14 + 1e-10 * d.hess[i][i]
                } else {
                    1.0
                };
                a[i][m] = if on[i] { d.grad[i] } else { 0.0 };
            }
            let mut step = gauss(a);
            // Far from the answer the model can be flat; do not jump further than this.
            for (s, l) in step.iter_mut().zip(&l) {
                let cap = 10.0 * l.max(1.0);
                *s = s.clamp(-cap, cap);
            }
            let mut t = 1.0;
            let mut moved = false;
            for _ in 0..40 {
                let next: Vec<f64> = l
                    .iter()
                    .zip(&step)
                    .map(|(l, s)| (l + t * s).max(0.0))
                    .collect();
                let e = self.dual(&next);
                let gain: f64 = (0..m).map(|i| d.grad[i] * (next[i] - l[i])).sum();
                if gain > 0.0 && e.w >= d.w + 1e-4 * gain - 1e-13 * d.w.abs() {
                    moved = next != l;
                    l = next;
                    d = e;
                    break;
                }
                t *= 0.5;
            }
            if !moved {
                break;
            }
        }
        (0..self.lo.len())
            .into_par_iter()
            .with_min_len(CHUNK)
            .map(|j| self.best(&l, j).0)
            .collect()
    }
}

/// Solves a small dense system given with its right-hand side in the last column.
pub(crate) fn gauss(mut a: Vec<Vec<f64>>) -> Vec<f64> {
    let m = a.len();
    for p in 0..m {
        let r = (p..m)
            .max_by(|&i, &k| a[i][p].abs().total_cmp(&a[k][p].abs()))
            .unwrap();
        a.swap(p, r);
        let row = a[p].clone();
        for (i, r) in a.iter_mut().enumerate() {
            if i != p && row[p] != 0.0 {
                let f = r[p] / row[p];
                r.iter_mut().zip(&row).for_each(|(v, q)| *v -= f * q);
            }
        }
    }
    (0..m)
        .map(|i| {
            if a[i][i] != 0.0 {
                a[i][m] / a[i][i]
            } else {
                0.0
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Svanberg's cantilever of five hollow sections: known answer 1.340.
    #[test]
    fn five_section_beam_reaches_the_published_weight() {
        let c = [61.0, 37.0, 19.0, 7.0, 1.0f64];
        let size = 10.0; // variables 0..1 mean 0..10
        let mut x = [0.5f64; 5].to_vec();
        let mut mma = Mma::new(0.2);
        let g = |x: &[f64]| (0..5).map(|i| c[i] / (size * x[i]).powi(3)).sum::<f64>() - 1.0;
        for _ in 0..60 {
            let df = vec![0.0624 * size; 5];
            let dg = (0..5)
                .map(|i| -3.0 * c[i] * size / (size * x[i]).powi(4))
                .collect();
            x = mma.update(&x, &df, &[g(&x)], &[dg]);
        }
        let weight = 0.0624 * size * x.iter().sum::<f64>();
        assert!((weight - 1.340).abs() < 1e-3, "{weight}");
        assert!(g(&x) < 1e-4);
        for (x, want) in x.iter().zip([6.016, 5.309, 4.494, 3.502, 2.153]) {
            assert!((size * x - want).abs() < 0.02, "{} {want}", size * x);
        }
    }

    #[test]
    fn two_active_limits() {
        // Minimise x^2 + y^2 with x + y >= 1 and y <= 0.3: answer (0.7, 0.3).
        let mut x = vec![0.9, 0.9];
        let mut mma = Mma::new(0.2);
        for _ in 0..80 {
            let g = [1.0 - x[0] - x[1], x[1] - 0.3];
            let df = [2.0 * x[0], 2.0 * x[1]];
            x = mma.update(&x, &df, &g, &[vec![-1.0, -1.0], vec![0.0, 1.0]]);
        }
        assert!(
            (x[0] - 0.7).abs() < 1e-3 && (x[1] - 0.3).abs() < 1e-3,
            "{x:?}"
        );
    }

    #[test]
    fn conflicting_limits_still_give_an_answer() {
        // x <= 0.2 and x >= 0.8 cannot both hold; the result must stay finite and in bounds.
        let mut x = vec![0.5];
        let mut mma = Mma::new(0.2);
        for _ in 0..20 {
            x = mma.update(
                &x,
                &[1.0],
                &[x[0] - 0.2, 0.8 - x[0]],
                &[vec![1.0], vec![-1.0]],
            );
            assert!(x[0].is_finite() && (0.0..=1.0).contains(&x[0]));
        }
    }
}
