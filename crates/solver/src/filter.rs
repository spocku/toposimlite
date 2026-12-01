use rayon::prelude::*;
use topo_core::Grid;

/// Cone density filter. `radius` is in elements.
pub struct DensityFilter {
    grid: Grid,
    /// Neighbour offset and weight.
    cone: Vec<([isize; 3], f64)>,
    sum: Vec<f64>,
}

impl DensityFilter {
    pub fn new(grid: Grid, radius: f64) -> Self {
        let r = radius.ceil() as isize;
        let mut cone = Vec::new();
        for k in -r..=r {
            for j in -r..=r {
                for i in -r..=r {
                    let w = radius - ((i * i + j * j + k * k) as f64).sqrt();
                    if w > 0.0 {
                        cone.push(([i, j, k], w));
                    }
                }
            }
        }
        if cone.is_empty() {
            cone.push(([0; 3], 1.0));
        }
        let mut f = Self {
            grid,
            cone,
            sum: vec![],
        };
        f.sum = f.convolve(&vec![1.0; grid.elements()]);
        f
    }

    fn convolve(&self, x: &[f64]) -> Vec<f64> {
        let g = &self.grid;
        let n = [g.nx as isize, g.ny as isize, g.nz as isize];
        (0..g.elements())
            .into_par_iter()
            .map(|e| {
                let p = g.elem_ijk(e);
                let mut s = 0.0;
                for (o, w) in &self.cone {
                    let q: [isize; 3] = std::array::from_fn(|a| p[a] as isize + o[a]);
                    if (0..3).all(|a| q[a] >= 0 && q[a] < n[a]) {
                        s += w * x[g.elem(q[0] as usize, q[1] as usize, q[2] as usize)];
                    }
                }
                s
            })
            .collect()
    }

    pub fn apply(&self, x: &[f64]) -> Vec<f64> {
        let mut y = self.convolve(x);
        y.par_iter_mut().zip(&self.sum).for_each(|(y, s)| *y /= s);
        y
    }

    /// Exact transpose of `apply`, used to carry gradients back.
    pub fn transpose(&self, y: &[f64]) -> Vec<f64> {
        let scaled: Vec<f64> = y.par_iter().zip(&self.sum).map(|(y, s)| y / s).collect();
        self.convolve(&scaled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_constant_density() {
        let f = DensityFilter::new(Grid::new(6, 4, 3, 1.0), 2.3);
        assert!(f
            .apply(&vec![0.37; 72])
            .iter()
            .all(|v| (v - 0.37).abs() < 1e-14));
    }

    #[test]
    fn transpose_matches() {
        let f = DensityFilter::new(Grid::new(6, 4, 3, 1.0), 2.3);
        let x: Vec<f64> = (0..72).map(|i| (i as f64 * 1.7).sin()).collect();
        let y: Vec<f64> = (0..72).map(|i| (i as f64 * 0.9).cos()).collect();
        let a: f64 = f.apply(&x).iter().zip(&y).map(|(a, b)| a * b).sum();
        let b: f64 = f.transpose(&y).iter().zip(&x).map(|(a, b)| a * b).sum();
        assert!((a - b).abs() < 1e-12 * a.abs().max(1.0));
    }
}
