//! Eight-node cube element.

pub type Ke = [[f64; 24]; 24];

pub fn elasticity(e: f64, nu: f64) -> [[f64; 6]; 6] {
    let c = e / ((1.0 + nu) * (1.0 - 2.0 * nu));
    std::array::from_fn(|i| {
        std::array::from_fn(|j| match (i, j) {
            (0..=2, 0..=2) if i == j => c * (1.0 - nu),
            (0..=2, 0..=2) => c * nu,
            _ if i == j => c * (1.0 - 2.0 * nu) / 2.0,
            _ => 0.0,
        })
    })
}

/// Strain-displacement matrix at local point `x` in [-1, 1]^3.
/// Strain order: xx, yy, zz, xy, yz, zx (engineering shear).
pub fn strain_matrix(x: [f64; 3], h: f64) -> [[f64; 24]; 6] {
    let mut b = [[0.0; 24]; 6];
    for c in 0..8 {
        let s: [f64; 3] = std::array::from_fn(|a| if c >> a & 1 == 1 { 1.0 } else { -1.0 });
        let f: [f64; 3] = std::array::from_fn(|a| 1.0 + s[a] * x[a]);
        let g = [
            s[0] * f[1] * f[2] / (4.0 * h),
            s[1] * f[0] * f[2] / (4.0 * h),
            s[2] * f[0] * f[1] / (4.0 * h),
        ];
        let d = 3 * c;
        for a in 0..3 {
            b[a][d + a] = g[a];
        }
        b[3][d] = g[1];
        b[3][d + 1] = g[0];
        b[4][d + 1] = g[2];
        b[4][d + 2] = g[1];
        b[5][d + 2] = g[0];
        b[5][d] = g[2];
    }
    b
}

/// Stiffness of a cube element with edge `h` and Young's modulus 1.
pub fn h8_stiffness(nu: f64, h: f64) -> Ke {
    let d = elasticity(1.0, nu);
    let gp = 1.0 / 3f64.sqrt();
    let mut ke = [[0.0; 24]; 24];
    for q in 0..8 {
        let x = std::array::from_fn(|a| if q >> a & 1 == 1 { gp } else { -gp });
        let b = strain_matrix(x, h);
        for (i, row) in ke.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                let mut s = 0.0;
                for r in 0..6 {
                    for t in 0..6 {
                        s += b[r][i] * d[r][t] * b[t][j];
                    }
                }
                *v += s * h * h * h / 8.0;
            }
        }
    }
    ke
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corner(c: usize, h: f64) -> [f64; 3] {
        std::array::from_fn(|a| (c >> a & 1) as f64 * h)
    }
    fn mul(k: &Ke, u: &[f64; 24]) -> [f64; 24] {
        std::array::from_fn(|i| (0..24).map(|j| k[i][j] * u[j]).sum())
    }

    #[test]
    fn symmetric() {
        let k = h8_stiffness(0.3, 0.02);
        for i in 0..24 {
            for j in 0..24 {
                assert!((k[i][j] - k[j][i]).abs() <= 1e-12 * k[0][0]);
            }
        }
    }

    #[test]
    fn rigid_motion_makes_no_force() {
        let h = 0.02;
        let k = h8_stiffness(0.3, h);
        for m in 0..6 {
            let mut u = [0.0; 24];
            for c in 0..8 {
                let x = corner(c, h);
                if m < 3 {
                    u[3 * c + m] = h;
                } else {
                    let (b, d) = ((m - 2) % 3, (m - 1) % 3);
                    u[3 * c + b] = -x[d];
                    u[3 * c + d] = x[b];
                }
            }
            for f in mul(&k, &u) {
                assert!(f.abs() < 1e-12 * k[0][0] * h, "mode {m}: {f}");
            }
        }
    }

    #[test]
    fn constant_strain_energy_is_exact() {
        let (h, nu) = (0.02, 0.3);
        let k = h8_stiffness(nu, h);
        let d = elasticity(1.0, nu);
        for m in 0..6 {
            let mut u = [0.0; 24];
            for c in 0..8 {
                let x = corner(c, h);
                match m {
                    0..=2 => u[3 * c + m] = x[m],
                    3 => u[3 * c] = x[1],
                    4 => u[3 * c + 1] = x[2],
                    _ => u[3 * c + 2] = x[0],
                }
            }
            let f = mul(&k, &u);
            let energy: f64 = 0.5 * (0..24).map(|i| u[i] * f[i]).sum::<f64>();
            let want = 0.5 * d[m][m] * h * h * h;
            assert!((energy / want - 1.0).abs() < 1e-10, "mode {m}");
        }
    }
}
