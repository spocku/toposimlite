//! Linear buckling: how many times the load can grow before the straight shape stops being
//! stable.
use super::fem::{Elastic, Model, Sym};
use super::shape::ShapeError;
use super::sparse::{add, conjugate_gradients, dot};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Mode {
    /// Load factor at buckling.
    pub factor: f64,
    pub shape: Vec<f64>,
}

/// y = Kg x, the stiffening by stress, with held directions left out.
fn geometric(model: &Model, stress: &[[Sym; 4]], fixed: &[bool], x: &[f64]) -> Vec<f64> {
    let mut y = model.gather(|t| {
        let u = model.local(t, x);
        let mut out = [[0.0; 3]; 10];
        for q in 0..4 {
            let (g, w) = model.at(t, q);
            let s = &stress[t][q];
            // Gradient of each displacement component, then stress times it.
            for c in 0..3 {
                let mut d = [0.0; 3];
                for n in 0..10 {
                    for a in 0..3 {
                        d[a] += g[n][a] * u[n][c];
                    }
                }
                let f = [
                    s[0] * d[0] + s[3] * d[1] + s[5] * d[2],
                    s[3] * d[0] + s[1] * d[1] + s[4] * d[2],
                    s[5] * d[0] + s[4] * d[1] + s[2] * d[2],
                ];
                for n in 0..10 {
                    out[n][c] += w * (g[n][0] * f[0] + g[n][1] * f[1] + g[n][2] * f[2]);
                }
            }
        }
        out
    });
    for (y, f) in y.iter_mut().zip(fixed) {
        if *f {
            *y = 0.0;
        }
    }

    y
}

/// Lowest positive load factor for the stresses of a solved load, or none when the load only
/// pulls. Lanczos on K^-1 (-Kg), kept K-orthogonal.
pub fn buckling(
    model: &Model,
    el: &Elastic,
    u: &[f64],
    cancel: &AtomicBool,
    progress: &(dyn Fn(f32) + Sync),
) -> Result<Option<Mode>, ShapeError> {
    let stress: Vec<[Sym; 4]> = (0..model.tets.len())
        .map(|t| model.elastic_stress(&el.d, u, t))
        .collect();
    let k = el.multigrid.matrix();
    let n = model.dofs();
    let mut v: Vec<f64> = (0..n)
        .map(|i| {
            if el.fixed[i] {
                0.0
            } else {
                ((i as f64 * 0.618_033_988_75 + 0.37).fract() - 0.5) * model.spacing
            }
        })
        .collect();
    let mut kv = vec![0.0; n];
    k.multiply(&v, &mut kv);
    let size = dot(&v, &kv).sqrt();
    v.iter_mut().for_each(|x| *x /= size);
    kv.iter_mut().for_each(|x| *x /= size);
    let (mut basis, mut kbasis) = (vec![v], vec![kv]);
    let (mut alpha, mut beta): (Vec<f64>, Vec<f64>) = (vec![], vec![]);
    let mut last = 0.0;
    const MAX: usize = 60;
    for step in 0..MAX {
        if cancel.load(Ordering::Relaxed) {
            return Err(ShapeError::Cancelled);
        }
        progress(step as f32 / MAX as f32);
        let mut rhs = geometric(model, &stress, &el.fixed, &basis[step]);
        rhs.iter_mut().for_each(|x| *x = -*x);
        let mut w = vec![0.0; n];
        let r = conjugate_gradients(
            |x, y| k.multiply(x, y),
            &el.multigrid,
            &rhs,
            &mut w,
            1e-7,
            1000,
            cancel,
        );
        if r.cancelled {
            return Err(ShapeError::Cancelled);
        }
        if !r.converged && r.rel_residual > 1e-4 {
            return Err(ShapeError::NotConverged {
                rel_residual: r.rel_residual,
            });
        }
        alpha.push(dot(&w, &kbasis[step]));
        for _ in 0..2 {
            for (b, kb) in basis.iter().zip(&kbasis) {
                let c = dot(&w, kb);
                add(&mut w, -c, b);
            }
        }
        let mut kw = vec![0.0; n];
        k.multiply(&w, &mut kw);
        let b = dot(&w, &kw).max(0.0).sqrt();
        let (value, vector) = top_eigen(&alpha, &beta);
        let scale = alpha.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let done = step >= 4 && (value - last).abs() < 1e-6 * value.abs();
        if done || b < 1e-10 * scale.max(1e-300) || step + 1 == MAX {
            if value <= 1e-9 * scale || scale == 0.0 {
                return Ok(None);
            }
            let mut shape = vec![0.0; n];
            for (c, q) in vector.iter().zip(&basis) {
                add(&mut shape, *c, q);
            }
            let top = shape.iter().fold(0.0f64, |m, v| m.max(v.abs()));
            shape.iter_mut().for_each(|v| *v /= top.max(1e-300));
            return Ok(Some(Mode {
                factor: 1.0 / value,
                shape,
            }));
        }
        last = value;
        beta.push(b);
        w.iter_mut().for_each(|x| *x /= b);
        kw.iter_mut().for_each(|x| *x /= b);
        basis.push(w);
        kbasis.push(kw);
    }
    Ok(None)
}

/// Largest eigenvalue of a symmetric tridiagonal matrix, with its vector.
fn top_eigen(a: &[f64], b: &[f64]) -> (f64, Vec<f64>) {
    let n = a.len();
    // Count of eigenvalues below x (Sturm sequence), then bisection.
    let below = |x: f64| {
        let mut count = 0;
        let mut d = 1.0;
        for i in 0..n {
            let off = if i > 0 { b[i - 1] * b[i - 1] } else { 0.0 };
            d = a[i] - x - if i > 0 { off / d } else { 0.0 };
            if d == 0.0 {
                d = 1e-300;
            }
            if d < 0.0 {
                count += 1;
            }
        }
        count
    };
    let reach = |i: usize| {
        let l = if i > 0 { b[i - 1].abs() } else { 0.0 };
        let r = if i + 1 < n { b[i].abs() } else { 0.0 };
        l + r
    };
    let mut lo = (0..n)
        .map(|i| a[i] - reach(i))
        .fold(f64::INFINITY, f64::min);
    let mut hi = (0..n)
        .map(|i| a[i] + reach(i))
        .fold(f64::NEG_INFINITY, f64::max);
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if below(mid) == n {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let x = 0.5 * (lo + hi);
    // Inverse iteration on the shifted matrix.
    let shift = x + 1e-10 * (hi.abs() + lo.abs()).max(1e-300);
    let mut v = vec![1.0; n];
    for _ in 0..4 {
        // Thomas algorithm.
        let mut c = vec![0.0; n];
        let mut d = vec![0.0; n];
        for i in 0..n {
            let l = if i > 0 { b[i - 1] } else { 0.0 };
            let mut m = a[i] - shift - if i > 0 { l * c[i - 1] } else { 0.0 };
            if m == 0.0 {
                m = 1e-300;
            }
            c[i] = if i + 1 < n { b[i] / m } else { 0.0 };
            d[i] = (v[i] - if i > 0 { l * d[i - 1] } else { 0.0 }) / m;
        }
        for i in (0..n).rev() {
            v[i] = d[i] - if i + 1 < n { c[i] * v[i + 1] } else { 0.0 };
        }
        let s = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        v.iter_mut().for_each(|x| *x /= s);
    }
    (x, v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tet::mesh::fill;

    #[test]
    fn column_matches_euler() {
        // Clamped at the bottom, pushed at the free top: Pcr = pi^2 E I / (4 L^2).
        let (l, w, t) = (0.5, 0.04, 0.02);
        let size = [w, l, t];
        let f = move |x: [f64; 3]| {
            (0..3)
                .map(|a| x[a].min(size[a] - x[a]))
                .fold(f64::INFINITY, f64::min)
        };
        let m = Model::new(&fill([0.0; 3], size, 0.01, &f));
        let fixed: Vec<bool> = m
            .points
            .iter()
            .flat_map(|p| [p[1] < 1e-9, p[1] < 1e-9, p[1] < 1e-9])
            .collect();
        let el = Elastic::new(&m, 70e9, 0.3, fixed);
        let top = m.faces_in([0.0, l, 0.0], [w, l, t], 0.005);
        let mut force = vec![0.0; m.dofs()];
        let load = 1000.0;
        m.traction(&mut force, &top, |_| [0.0, -load / (w * t), 0.0]);
        let stop = AtomicBool::new(false);
        let mut u = vec![0.0; m.dofs()];
        assert!(el.solve(&m, &force, &mut u, 1e-9, &stop).converged);
        let b = buckling(&m, &el, &u, &stop, &|_| {}).unwrap().unwrap();
        let i = w * t.powi(3) / 12.0;
        let want = std::f64::consts::PI.powi(2) * 70e9 * i / (4.0 * l * l);
        assert!(
            (b.factor * load / want - 1.0).abs() < 0.02,
            "{} {want}",
            b.factor * load
        );
        // It bends in its thin direction.
        let tip: f64 = m
            .points
            .iter()
            .zip(b.shape.chunks(3))
            .filter(|(p, _)| p[1] > l - 1e-9)
            .map(|(_, s)| s[2].abs())
            .fold(0.0, f64::max);
        assert!(tip > 0.9);
        // Pulling the same column never buckles it.
        u.iter_mut().for_each(|v| *v = -*v);
        let pulled = buckling(&m, &el, &u, &stop, &|_| {}).unwrap();
        assert!(pulled.is_none_or(|p| p.factor > 50.0 * b.factor));
    }

    #[test]
    fn small_eigenproblem() {
        let (v, x) = top_eigen(&[2.0, 2.0, 2.0], &[-1.0, -1.0]);
        assert!((v - (2.0 + 2f64.sqrt())).abs() < 1e-9);
        assert!((x[1] / x[0] + 2f64.sqrt()).abs() < 1e-6);
    }
}
