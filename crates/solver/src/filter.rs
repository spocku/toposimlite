use rayon::prelude::*;
use topo_core::{Cell, Grid};

/// Cone density filter over the part only. `radius` is in cells.
/// Keep cells are always 1 and void cells always 0 in the result.
pub struct DensityFilter {
    grid: Grid,
    cells: Vec<Cell>,
    /// Neighbour offset and weight.
    cone: Vec<([isize; 3], f64)>,
    sum: Vec<f64>,
}

impl DensityFilter {
    pub fn new(grid: Grid, radius: f64, cells: &[Cell]) -> Self {
        let r = radius.ceil().max(0.0) as isize;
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
            cells: cells.to_vec(),
            cone,
            sum: vec![],
        };
        let ones: Vec<f64> = cells
            .iter()
            .map(|c| (*c != Cell::Void) as u8 as f64)
            .collect();
        f.sum = f.convolve(&ones);
        f
    }

    /// `x` must be zero in void cells. Only design cells are computed.
    fn convolve(&self, x: &[f64]) -> Vec<f64> {
        let g = &self.grid;
        let n = [g.nx as isize, g.ny as isize, g.nz as isize];
        (0..g.elements())
            .into_par_iter()
            .map(|e: usize| {
                if self.cells[e] == Cell::Void {
                    return 0.0;
                }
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

    /// Design variables to physical density.
    pub fn apply(&self, x: &[f64]) -> Vec<f64> {
        let mut y = self.convolve(x);
        y.par_iter_mut().enumerate().for_each(|(e, y)| {
            *y = match self.cells[e] {
                Cell::Void => 0.0,
                Cell::Keep => 1.0,
                Cell::Design => *y / self.sum[e],
            }
        });
        y
    }

    /// Carries a gradient by physical density back to the design cells (zero elsewhere).
    pub fn transpose(&self, y: &[f64]) -> Vec<f64> {
        let scaled: Vec<f64> = (0..y.len())
            .into_par_iter()
            .map(|e| match self.cells[e] {
                Cell::Design => y[e] / self.sum[e],
                _ => 0.0,
            })
            .collect();
        let mut x = self.convolve(&scaled);
        x.par_iter_mut().enumerate().for_each(|(e, x)| {
            if self.cells[e] != Cell::Design {
                *x = 0.0;
            }
        });
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_constant_density() {
        let g = Grid::new(6, 4, 3, 1.0);
        let f = DensityFilter::new(g, 2.3, &[Cell::Design; 72]);
        let y = f.apply(&vec![0.37; 72]);
        assert!(y.iter().all(|v| (v - 0.37).abs() < 1e-14));
    }

    #[test]
    fn transpose_matches_with_holes() {
        let g = Grid::new(6, 4, 3, 1.0);
        let cells: Vec<Cell> = (0..72)
            .map(|e: usize| {
                if e.is_multiple_of(5) {
                    Cell::Void
                } else {
                    Cell::Design
                }
            })
            .collect();
        let f = DensityFilter::new(g, 2.3, &cells);
        let on = |e: usize| !e.is_multiple_of(5) as u8 as f64;
        let x: Vec<f64> = (0..72).map(|i| on(i) * (i as f64 * 1.7).sin()).collect();
        let y: Vec<f64> = (0..72).map(|i| (i as f64 * 0.9).cos()).collect();
        let a: f64 = f.apply(&x).iter().zip(&y).map(|(a, b)| a * b).sum();
        let b: f64 = f.transpose(&y).iter().zip(&x).map(|(a, b)| a * b).sum();
        assert!((a - b).abs() < 1e-12 * a.abs().max(1.0));
    }

    #[test]
    fn keep_and_void_are_exact() {
        let g = Grid::new(3, 1, 1, 1.0);
        let f = DensityFilter::new(g, 2.0, &[Cell::Keep, Cell::Design, Cell::Void]);
        let y = f.apply(&[1.0, 0.0, 0.0]);
        assert_eq!((y[0], y[2]), (1.0, 0.0));
        assert!(y[1] > 0.0 && y[1] < 1.0);
    }
}
