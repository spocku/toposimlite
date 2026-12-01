use crate::Grid;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Void,
    /// The optimizer may remove it.
    Design,
    /// Must stay solid.
    Keep,
}

#[derive(Clone, Debug)]
pub struct LoadCase {
    pub name: String,
    pub weight: f64,
    /// Newtons per dof.
    pub force: Vec<f64>,
    /// Acceleration, m/s^2. Weight follows the amount of material.
    pub gravity: [f64; 3],
    pub spin: Option<Spin>,
}

/// Steady rotation: every bit of material is pulled away from the axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spin {
    /// Unit vector.
    pub axis: [f64; 3],
    /// A point on the axis, m.
    pub point: [f64; 3],
    /// rad/s
    pub omega: f64,
}

impl Spin {
    /// Outward acceleration at a position, m/s^2.
    pub fn at(&self, x: [f64; 3]) -> [f64; 3] {
        let r: [f64; 3] = std::array::from_fn(|a| x[a] - self.point[a]);
        let along: f64 = (0..3).map(|a| r[a] * self.axis[a]).sum();
        std::array::from_fn(|a| self.omega * self.omega * (r[a] - along * self.axis[a]))
    }
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub grid: Grid,
    /// Young's modulus, Pa.
    pub e0: f64,
    pub nu: f64,
    /// kg/m^3; only used with gravity.
    pub density: f64,
    pub cells: Vec<Cell>,
    pub fixed: Vec<bool>,
    pub cases: Vec<LoadCase>,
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
            Self::EmptyGrid => "The part has no material.",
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
    /// Solid block: left face clamped, 1 kN downward along the bottom edge of the right face.
    pub fn cantilever(grid: Grid) -> Self {
        let mut fixed = vec![false; grid.dofs()];
        let mut force = vec![0.0; grid.dofs()];
        for k in 0..=grid.nz {
            for j in 0..=grid.ny {
                let n = grid.node(0, j, k);
                fixed[3 * n..3 * n + 3].fill(true);
            }
        }
        for k in 0..=grid.nz {
            let w = if k == 0 || k == grid.nz { 0.5 } else { 1.0 };
            force[3 * grid.node(grid.nx, 0, k) + 1] = -1000.0 * w / grid.nz as f64;
        }
        Self {
            grid,
            e0: 210e9,
            nu: 0.3,
            density: 7850.0,
            cells: vec![Cell::Design; grid.elements()],
            fixed,
            cases: vec![LoadCase {
                name: "Load".into(),
                weight: 1.0,
                force,
                gravity: [0.0; 3],
                spin: None,
            }],
        }
    }

    pub fn active(&self, e: usize) -> bool {
        self.cells[e] != Cell::Void
    }

    pub fn has_body_load(&self, case: usize) -> bool {
        let c = &self.cases[case];
        c.gravity != [0.0; 3] || c.spin.is_some()
    }

    /// Acceleration felt by the material of a cell, m/s^2.
    pub fn body(&self, case: usize, e: usize) -> [f64; 3] {
        let c = &self.cases[case];
        let Some(s) = c.spin else { return c.gravity };
        let x = self
            .grid
            .elem_ijk(e)
            .map(|v| (v as f64 + 0.5) * self.grid.h);
        let a = s.at(x);
        std::array::from_fn(|i| a[i] + c.gravity[i])
    }

    /// Total force of a case, including weight, for a density field.
    pub fn case_force(&self, case: usize, rho: &[f64]) -> Vec<f64> {
        let c = &self.cases[case];
        let mut f = c.force.clone();
        if self.has_body_load(case) {
            let w = self.density * self.grid.h.powi(3) / 8.0;
            for (e, r) in rho.iter().enumerate().filter(|(e, _)| self.active(*e)) {
                let body = self.body(case, e);
                for n in self.grid.elem_nodes(e) {
                    for a in 0..3 {
                        f[3 * n + a] += w * r * body[a];
                    }
                }
            }
        }
        f
    }

    pub fn validate(&self) -> Result<(), ProblemError> {
        let g = &self.grid;
        if g.elements() == 0 || !(g.h.is_finite() && g.h > 0.0) {
            return Err(ProblemError::EmptyGrid);
        }
        if !(self.e0.is_finite() && self.e0 > 0.0 && self.nu > -1.0 && self.nu < 0.5) {
            return Err(ProblemError::BadMaterial);
        }
        if self.fixed.len() != g.dofs()
            || self.cells.len() != g.elements()
            || self.cases.iter().any(|c| c.force.len() != g.dofs())
        {
            return Err(ProblemError::WrongSize);
        }
        if !(0..g.elements()).any(|e| self.active(e)) {
            return Err(ProblemError::EmptyGrid);
        }
        let finite = |v: &f64| v.is_finite();
        if !self
            .cases
            .iter()
            .all(|c| c.force.iter().chain(&c.gravity).all(finite) && c.weight.is_finite())
        {
            return Err(ProblemError::NotFinite);
        }
        if self.cases.is_empty() {
            return Err(ProblemError::NoLoad);
        }
        let ones = vec![1.0; g.elements()];
        for i in 0..self.cases.len() {
            let f = self.case_force(i, &ones);
            if !f.iter().zip(&self.fixed).any(|(f, &x)| !x && *f != 0.0) {
                return Err(ProblemError::NoLoad);
            }
        }
        if self.bodies().iter().any(|b| self.rigid_modes_held(b) < 6) {
            return Err(ProblemError::Unsupported);
        }
        Ok(())
    }

    /// Groups of active cells joined face to face.
    pub fn bodies(&self) -> Vec<Vec<usize>> {
        let g = &self.grid;
        let mut seen: Vec<bool> = (0..g.elements()).map(|e| !self.active(e)).collect();
        let mut out = vec![];
        for start in 0..g.elements() {
            if seen[start] {
                continue;
            }
            seen[start] = true;
            let mut body = vec![start];
            let mut next = 0;
            while next < body.len() {
                let e = body[next];
                next += 1;
                let p = g.elem_ijk(e);
                let n = [g.nx, g.ny, g.nz];
                let stride = [1, g.nx, g.nx * g.ny];
                for a in 0..3 {
                    if p[a] > 0 && !seen[e - stride[a]] {
                        seen[e - stride[a]] = true;
                        body.push(e - stride[a]);
                    }
                    if p[a] + 1 < n[a] && !seen[e + stride[a]] {
                        seen[e + stride[a]] = true;
                        body.push(e + stride[a]);
                    }
                }
            }
            out.push(body);
        }
        out
    }

    /// Rank (0..=6) of the rigid-body motions of a body stopped by the supports.
    pub fn rigid_modes_held(&self, body: &[usize]) -> usize {
        let g = &self.grid;
        let mut nodes: Vec<usize> = body.iter().flat_map(|&e| g.elem_nodes(e)).collect();
        nodes.sort_unstable();
        nodes.dedup();
        let s = g.nx.max(g.ny).max(g.nz) as f64;
        let mut m = [[0.0f64; 6]; 6];
        for d in nodes
            .iter()
            .flat_map(|n| 3 * n..3 * n + 3)
            .filter(|&d| self.fixed[d])
        {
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
        assert!((p.cases[0].force.iter().sum::<f64>() + 1000.0).abs() < 1e-9);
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
        p.cases[0].force.fill(0.0);
        p.cases[0].force[1] = 5.0; // a clamped node
        assert_eq!(p.validate(), Err(ProblemError::NoLoad));
    }

    #[test]
    fn rejects_floating_island() {
        let mut p = cant();
        for e in 0..p.grid.elements() {
            if p.grid.elem_ijk(e)[0] == 2 {
                p.cells[e] = Cell::Void;
            }
        }
        assert_eq!(p.bodies().len(), 2);
        assert_eq!(p.validate(), Err(ProblemError::Unsupported));
    }

    #[test]
    fn gravity_totals_the_weight() {
        let mut p = cant();
        p.cases[0].gravity = [0.0, -9.81, 0.0];
        p.cases[0].force.fill(0.0);
        let f = p.case_force(0, &[0.5; 24]);
        let want = -0.5 * 7850.0 * 24.0 * 1e-6 * 9.81;
        let got: f64 = f.iter().skip(1).step_by(3).sum();
        assert!((got / want - 1.0).abs() < 1e-12);
    }

    #[test]
    fn spin_pulls_outwards_with_mass_times_radius() {
        let mut p = cant();
        p.cases[0].force.fill(0.0);
        p.cases[0].spin = Some(Spin {
            axis: [0.0, 0.0, 1.0],
            point: [0.0, 0.015, 0.0],
            omega: 100.0,
        });
        let f = p.case_force(0, &[1.0; 24]);
        // Centre of mass 0.02 m from the axis along x, on it along y.
        let mass = 7850.0 * 24e-6;
        let total: Vec<f64> = (0..3)
            .map(|a| f.iter().skip(a).step_by(3).sum::<f64>())
            .collect();
        assert!((total[0] / (mass * 1e4 * 0.02) - 1.0).abs() < 1e-12);
        assert!(total[1].abs() < 1e-9 && total[2] == 0.0);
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
