use crate::Grid;
use std::fmt;

#[derive(Clone, Debug)]
pub struct Problem {
    pub grid: Grid,
    /// Young's modulus, Pa.
    pub e0: f64,
    pub nu: f64,
    pub fixed: Vec<bool>,
    pub force: Vec<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ProblemError {
    EmptyGrid,
    BadMaterial,
    WrongSize,
    NotFinite,
    NoLoad,
    /// The part can still slide or spin freely.
    Unsupported,
}

impl fmt::Display for ProblemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyGrid => "The part has no elements.",
            Self::BadMaterial => {
                "Young's modulus must be positive and Poisson's ratio between -1 and 0.5."
            }
            Self::WrongSize => "Supports or loads do not match the grid.",
            Self::NotFinite => "A load is not a finite number.",
            Self::NoLoad => "No load acts on a free point. Add a load.",
            Self::Unsupported => "The part can still move or spin freely. Add supports.",
        })
    }
}
impl std::error::Error for ProblemError {}

impl Problem {
    /// Left face clamped, 1 kN downward along the bottom edge of the right face.
    pub fn cantilever(grid: Grid) -> Self {
        let mut p = Self {
            grid,
            e0: 210e9,
            nu: 0.3,
            fixed: vec![false; grid.dofs()],
            force: vec![0.0; grid.dofs()],
        };
        for k in 0..=grid.nz {
            for j in 0..=grid.ny {
                let n = grid.node(0, j, k);
                p.fixed[3 * n..3 * n + 3].fill(true);
            }
        }
        for k in 0..=grid.nz {
            let w = if k == 0 || k == grid.nz { 0.5 } else { 1.0 };
            p.force[3 * grid.node(grid.nx, 0, k) + 1] = -1000.0 * w / grid.nz as f64;
        }
        p
    }

    pub fn validate(&self) -> Result<(), ProblemError> {
        let g = &self.grid;
        if g.elements() == 0 || !(g.h.is_finite() && g.h > 0.0) {
            return Err(ProblemError::EmptyGrid);
        }
        if !(self.e0.is_finite() && self.e0 > 0.0 && self.nu > -1.0 && self.nu < 0.5) {
            return Err(ProblemError::BadMaterial);
        }
        if self.fixed.len() != g.dofs() || self.force.len() != g.dofs() {
            return Err(ProblemError::WrongSize);
        }
        if self.force.iter().any(|f| !f.is_finite()) {
            return Err(ProblemError::NotFinite);
        }
        if !self
            .force
            .iter()
            .zip(&self.fixed)
            .any(|(f, &x)| !x && *f != 0.0)
        {
            return Err(ProblemError::NoLoad);
        }
        if self.rigid_modes_held() < 6 {
            return Err(ProblemError::Unsupported);
        }
        Ok(())
    }

    /// Rank (0..=6) of the rigid-body motions stopped by the supports.
    fn rigid_modes_held(&self) -> usize {
        let g = &self.grid;
        let s = g.nx.max(g.ny).max(g.nz) as f64;
        let mut m = [[0.0f64; 6]; 6];
        for (d, _) in self.fixed.iter().enumerate().filter(|(_, &f)| f) {
            let [i, j, k] = g.node_ijk(d / 3);
            let x = [
                (i as f64 - g.nx as f64 / 2.0) / s,
                (j as f64 - g.ny as f64 / 2.0) / s,
                (k as f64 - g.nz as f64 / 2.0) / s,
            ];
            let mut row = [0.0; 6];
            row[d % 3] = 1.0;
            // Rotation about axis a moves axis b by -x[c] and axis c by x[b].
            for a in 0..3 {
                let (b, c) = ((a + 1) % 3, (a + 2) % 3);
                if d % 3 == b {
                    row[3 + a] = -x[c];
                } else if d % 3 == c {
                    row[3 + a] = x[b];
                }
            }
            for p in 0..6 {
                for q in 0..6 {
                    m[p][q] += row[p] * row[q];
                }
            }
        }
        // Elimination with diagonal pivoting; m is symmetric positive semidefinite.
        let scale = (0..6).map(|i| m[i][i]).fold(0.0, f64::max);
        let mut used = [false; 6];
        let mut rank = 0;
        while let Some(p) = (0..6)
            .filter(|&i| !used[i])
            .max_by(|&a, &b| m[a][a].total_cmp(&m[b][b]))
        {
            if m[p][p] <= 1e-9 * scale {
                break;
            }
            used[p] = true;
            rank += 1;
            let pivot = m[p];
            for (r, row) in m.iter_mut().enumerate() {
                if !used[r] {
                    let f = row[p] / pivot[p];
                    for (v, q) in row.iter_mut().zip(pivot) {
                        *v -= f * q;
                    }
                }
            }
        }
        rank
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cant() -> Problem {
        Problem::cantilever(Grid::new(4, 3, 2, 0.01))
    }

    #[test]
    fn cantilever_is_valid_and_carries_1kn() {
        let p = cant();
        assert_eq!(p.validate(), Ok(()));
        assert!((p.force.iter().sum::<f64>() + 1000.0).abs() < 1e-9);
    }

    #[test]
    fn rejects_no_support() {
        let mut p = cant();
        p.fixed.fill(false);
        assert_eq!(p.validate(), Err(ProblemError::Unsupported));
    }

    #[test]
    fn rejects_one_pinned_point() {
        let mut p = cant();
        p.fixed.fill(false);
        p.fixed[0..3].fill(true);
        assert_eq!(p.validate(), Err(ProblemError::Unsupported));
    }

    #[test]
    fn rejects_hinge_line() {
        let mut p = cant();
        p.fixed.fill(false);
        for k in 0..=2 {
            let n = p.grid.node(0, 0, k);
            p.fixed[3 * n..3 * n + 3].fill(true);
        }
        assert_eq!(p.validate(), Err(ProblemError::Unsupported));
    }

    #[test]
    fn rejects_load_only_on_supports() {
        let mut p = cant();
        p.force.fill(0.0);
        p.force[1] = 5.0; // a clamped node
        assert_eq!(p.validate(), Err(ProblemError::NoLoad));
    }

    #[test]
    fn element_corners_follow_bits() {
        let g = Grid::new(4, 3, 2, 1.0);
        let n = g.elem_nodes(g.elem(2, 1, 1));
        assert_eq!(n[0], g.node(2, 1, 1));
        assert_eq!(n[6], g.node(2, 2, 2));
        assert_eq!(g.node_ijk(n[5]), [3, 1, 2]);
    }
}
