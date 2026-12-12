//! Stress and strain at cell centres, and load-path lines.
use crate::element::{elasticity, strain_matrix};
use crate::oc::Simp;
use rayon::prelude::*;
use topo_core::Problem;

/// Order: xx, yy, zz, xy, yz, zx. Strain uses engineering shear.
pub struct Fields {
    /// Stress in the solid material, Pa.
    pub stress: Vec<[f32; 6]>,
    pub strain: Vec<[f32; 6]>,
    pub von_mises: Vec<f32>,
    /// Principal stress of largest size, with its sign: tension positive.
    pub principal: Vec<f32>,
    /// Von Mises equivalent strain.
    pub equivalent_strain: Vec<f32>,
    /// Largest displacement of the cell's corners, m.
    pub displacement: Vec<f32>,
}

pub fn von_mises(s: &[f64; 6]) -> f64 {
    let d = (s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2);
    let t = s[3] * s[3] + s[4] * s[4] + s[5] * s[5];
    (0.5 * d + 3.0 * t).sqrt()
}

/// Principal stresses, largest first.
pub fn principals(s: &[f64; 6]) -> [f64; 3] {
    let q = (s[0] + s[1] + s[2]) / 3.0;
    let d = [s[0] - q, s[1] - q, s[2] - q];
    let shear = s[3] * s[3] + s[4] * s[4] + s[5] * s[5];
    let p = ((d[0] * d[0] + d[1] * d[1] + d[2] * d[2] + 2.0 * shear) / 6.0).sqrt();
    if p < 1e-300 {
        return [q; 3];
    }
    let det = d[0] * (d[1] * d[2] - s[4] * s[4]) - s[3] * (s[3] * d[2] - s[4] * s[5])
        + s[5] * (s[3] * s[4] - d[1] * s[5]);
    let phi = (det / (2.0 * p * p * p)).clamp(-1.0, 1.0).acos() / 3.0;
    let third = 2.0 * std::f64::consts::PI / 3.0;
    let a = q + 2.0 * p * phi.cos();
    let c = q + 2.0 * p * (phi + third).cos();
    [a, 3.0 * q - a - c, c]
}

pub fn recover(p: &Problem, u: &[f32]) -> Fields {
    let g = &p.grid;
    let d = elasticity(p.e0, p.nu);
    let b = strain_matrix([0.0; 3], g.h);
    type Row = ([f32; 6], [f32; 6], f32, f32, f32, f32);
    let rows: Vec<Row> = (0..g.elements())
        .into_par_iter()
        .map(|e| {
            if !p.active(e) {
                return Default::default();
            }
            let nodes = g.elem_nodes(e);
            let v: [f64; 24] = std::array::from_fn(|i| u[3 * nodes[i / 3] + i % 3] as f64);
            let eps: [f64; 6] =
                std::array::from_fn(|r| (0..24).map(|j| b[r][j] * v[j]).sum::<f64>());
            let s: [f64; 6] =
                std::array::from_fn(|r| (0..6).map(|j| d[r][j] * eps[j]).sum::<f64>());
            let [hi, _, lo] = principals(&s);
            let main = if hi.abs() >= lo.abs() { hi } else { lo };
            // Same measure on strain; shear is halved to make it a tensor.
            let t = [
                eps[0],
                eps[1],
                eps[2],
                eps[3] / 2.0,
                eps[4] / 2.0,
                eps[5] / 2.0,
            ];
            let eq = 2.0 / 3.0 * von_mises(&t);
            let move_ = (0..8)
                .map(|c| v[3 * c].hypot(v[3 * c + 1]).hypot(v[3 * c + 2]))
                .fold(0.0, f64::max);
            (
                s.map(|x| x as f32),
                eps.map(|x| x as f32),
                von_mises(&s) as f32,
                main as f32,
                eq as f32,
                move_ as f32,
            )
        })
        .collect();
    Fields {
        stress: rows.iter().map(|r| r.0).collect(),
        strain: rows.iter().map(|r| r.1).collect(),
        von_mises: rows.iter().map(|r| r.2).collect(),
        principal: rows.iter().map(|r| r.3).collect(),
        equivalent_strain: rows.iter().map(|r| r.4).collect(),
        displacement: rows.iter().map(|r| r.5).collect(),
    }
}

/// One load-path line from a load towards the supports.
pub struct Line {
    /// Metres.
    pub points: Vec<[f32; 3]>,
    /// Signed main principal stress along the line, Pa: tension positive.
    pub stress: Vec<f32>,
    /// Ended at a support, rather than in thin material.
    pub arrived: bool,
}

/// Follows `-sigma d`, where `d` is the direction of the load. Inside a body without other
/// loads that field has no sources, so it carries the load to the supports.
pub fn load_paths(
    p: &Problem,
    case: usize,
    density: &[f32],
    simp: Simp,
    fields: &Fields,
    threshold: f32,
    count: usize,
) -> Vec<Line> {
    let g = &p.grid;
    let solid = |e: usize| p.active(e) && density[e] >= threshold;
    // Stress carried by the cell as a whole, averaged to points.
    let nodal: Vec<[f64; 6]> = (0..g.nodes())
        .into_par_iter()
        .map(|n| {
            let [i, j, k] = g.node_ijk(n);
            let (mut s, mut w) = ([0.0; 6], 0.0);
            for c in 0..8 {
                let (a, b, d) = (c & 1, c >> 1 & 1, c >> 2);
                if i >= a && j >= b && k >= d && i - a < g.nx && j - b < g.ny && k - d < g.nz {
                    let e = g.elem(i - a, j - b, k - d);
                    if p.active(e) {
                        let m = (density[e] as f64).powf(simp.penalty);
                        for q in 0..6 {
                            s[q] += m * fields.stress[e][q] as f64;
                        }
                        w += 1.0;
                    }
                }
            }
            if w > 0.0 {
                s.iter_mut().for_each(|v| *v /= w);
            }
            s
        })
        .collect();
    let n = [g.nx, g.ny, g.nz];
    let cell_of = |x: [f64; 3]| -> Option<usize> {
        let q: [f64; 3] = std::array::from_fn(|a| x[a] / g.h);
        if (0..3).any(|a| q[a] < -1e-9 || q[a] > n[a] as f64 + 1e-9) {
            return None;
        }
        let i: [usize; 3] = std::array::from_fn(|a| (q[a].max(0.0) as usize).min(n[a] - 1));
        Some(g.elem(i[0], i[1], i[2]))
    };
    let sample = |x: [f64; 3]| -> [f64; 6] {
        let mut s = [0.0; 6];
        let q: [f64; 3] = std::array::from_fn(|a| (x[a] / g.h).clamp(0.0, n[a] as f64));
        let i: [usize; 3] = std::array::from_fn(|a| (q[a] as usize).min(n[a] - 1));
        for c in 0..8usize {
            let mut w = 1.0;
            let mut m = [0; 3];
            for a in 0..3 {
                let t = q[a] - i[a] as f64;
                let up = c >> a & 1;
                w *= if up == 1 { t } else { 1.0 - t };
                m[a] = i[a] + up;
            }
            let v = &nodal[g.node(m[0], m[1], m[2])];
            for r in 0..6 {
                s[r] += w * v[r];
            }
        }
        s
    };
    let flow = |x: [f64; 3], d: [f64; 3]| -> [f64; 3] {
        let s = sample(x);
        [
            -(s[0] * d[0] + s[3] * d[1] + s[5] * d[2]),
            -(s[3] * d[0] + s[1] * d[1] + s[4] * d[2]),
            -(s[5] * d[0] + s[4] * d[1] + s[2] * d[2]),
        ]
    };
    let norm = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();

    // Starting points: the loaded points, or for self-weight the part itself.
    let force = &p.cases[case].force;
    let mut seeds: Vec<([f64; 3], [f64; 3])> = (0..g.nodes())
        .filter_map(|m| {
            let f = [force[3 * m], force[3 * m + 1], force[3 * m + 2]];
            let l = norm(f);
            (l > 0.0).then(|| {
                let x = g.node_ijk(m).map(|v| v as f64 * g.h);
                (x, f.map(|v| v / l))
            })
        })
        .collect();
    if seeds.is_empty() {
        seeds = (0..g.elements())
            .filter(|&e| solid(e))
            .filter_map(|e| {
                let x = g.elem_ijk(e).map(|v| (v as f64 + 0.5) * g.h);
                let pull = p.body(case, e);
                let l = norm(pull);
                (l > 0.0).then(|| (x, pull.map(|v| v / l)))
            })
            .collect();
    }
    if seeds.len() > count {
        let total = seeds.len();
        seeds = (0..count)
            .map(|i| seeds[(2 * i + 1) * total / (2 * count)])
            .collect();
    }
    let size = [g.nx, g.ny, g.nz].map(|v| v as f64 * g.h);
    let held = |x: [f64; 3]| {
        let i = std::array::from_fn::<usize, 3, _>(|a| {
            ((x[a] / g.h).round().max(0.0) as usize).min(n[a])
        });
        let m = g.node(i[0], i[1], i[2]);
        // In 2D the middle plane is held in z everywhere, which is not a support.
        p.fixed[3 * m] || p.fixed[3 * m + 1]
    };
    let max_steps = 8 * (g.nx + g.ny + g.nz);
    seeds
        .into_par_iter()
        .filter_map(|(seed, d)| {
            // Step just inside the surface.
            let mut x: [f64; 3] = std::array::from_fn(|a| {
                let v = seed[a].clamp(0.02 * g.h, size[a] - 0.02 * g.h);
                if g.nz == 1 && a == 2 {
                    0.5 * g.h
                } else {
                    v
                }
            });
            if !cell_of(x).is_some_and(solid) {
                // The loaded point sits on an edge of the material: look around it.
                let near = (0..8).find_map(|c| {
                    let y: [f64; 3] = std::array::from_fn(|a| {
                        x[a] + if c >> a & 1 == 1 { 0.3 } else { -0.3 } * g.h
                    });
                    cell_of(y).filter(|&e| solid(e)).map(|_| y)
                });
                x = near?;
            }
            let mut line = Line {
                points: vec![],
                stress: vec![],
                arrived: false,
            };
            let first = norm(flow(x, d)).max(1e-300);
            let mut moved = 0.0;
            for _ in 0..max_steps {
                let s = sample(x);
                let [hi, _, lo] = principals(&s);
                line.points.push(x.map(|v| v as f32));
                line.stress
                    .push(if hi.abs() >= lo.abs() { hi } else { lo } as f32);
                if moved > 1.5 * g.h && held(x) {
                    line.arrived = true;
                    break;
                }
                let dir = |y: [f64; 3]| {
                    let v = flow(y, d);
                    let l = norm(v);
                    (l > 1e-4 * first).then(|| v.map(|c| c / l))
                };
                let Some(a) = dir(x) else { break };
                let half = std::array::from_fn(|i| x[i] + 0.2 * g.h * a[i]);
                let Some(b) = dir(half) else { break };
                let next: [f64; 3] = std::array::from_fn(|i| {
                    let v = x[i] + 0.4 * g.h * b[i];
                    if g.nz == 1 && i == 2 {
                        0.5 * g.h
                    } else {
                        v
                    }
                });
                // Slide along a surface instead of leaving through rounding or a stair step.
                let clamp =
                    |q: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| q[i].clamp(0.0, size[i])) };
                let ok = |q: &[f64; 3]| cell_of(*q).is_some_and(solid);
                let mut tries = vec![clamp(next)];
                let mut order = [0, 1, 2];
                order.sort_by(|&i, &j| b[i].abs().total_cmp(&b[j].abs()));
                for drop in order {
                    let mut q = next;
                    q[drop] = x[drop];
                    tries.push(clamp(q));
                }
                let far = |q: &[f64; 3]| norm(std::array::from_fn(|i| q[i] - x[i])) > 0.1 * g.h;
                let Some(next) = tries.into_iter().find(|q| ok(q) && far(q)) else {
                    line.arrived = held(clamp(next));
                    break;
                };
                moved += norm(std::array::from_fn(|i| next[i] - x[i]));
                x = next;
            }
            (line.points.len() > 2).then_some(line)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::{CpuSolver, LinearSolver, SolveOpts};
    use topo_core::design::*;
    use topo_core::{Design, Grid};

    fn solve(p: &Problem) -> Vec<f32> {
        let mut u = vec![0.0; p.grid.dofs()];
        let rho = vec![1.0; p.grid.elements()];
        let opts = SolveOpts {
            tolerance: 5e-8,
            ..Default::default()
        };
        CpuSolver
            .solve(
                p,
                &p.case_force(0, &rho),
                &Simp::default().modulus(p, &rho),
                &mut u,
                &opts,
            )
            .unwrap();
        u.iter().map(|&v| v as f32).collect()
    }

    fn bar(two_d: bool) -> Problem {
        let mut d = Design::examples().remove(0);
        d.two_d = two_d;
        d.cells = 20;
        d.supports = vec![
            Support {
                name: "x".into(),
                region: Region {
                    min: [0.0; 3],
                    max: [0.0, 0.1, 0.05],
                },
                fix: [true, false, false],
                kind: topo_core::design::SupportKind::Fixed,
                faces: None,
                picks: vec![],
            },
            Support {
                name: "y".into(),
                region: Region {
                    min: [0.0; 3],
                    max: [0.0, 0.0, 0.05],
                },
                fix: [false, true, false],
                kind: topo_core::design::SupportKind::Fixed,
                faces: None,
                picks: vec![],
            },
            Support {
                name: "z".into(),
                region: Region {
                    min: [0.0; 3],
                    max: [0.0, 0.1, 0.0],
                },
                fix: [false, false, true],
                kind: topo_core::design::SupportKind::Fixed,
                faces: None,
                picks: vec![],
            },
        ];
        d.loads[0].region = Region {
            min: [0.2, 0.0, 0.0],
            max: [0.2, 0.1, 0.05],
        };
        d.loads[0].kind = LoadKind::Force([50e3, 0.0, 0.0]); // 10 MPa
        d.build(1_000_000).unwrap().problem
    }

    #[test]
    fn principal_stresses_are_right() {
        let a = principals(&[10.0, 10.0, 0.0, 5.0, 0.0, 0.0]);
        for (x, y) in a.iter().zip([15.0, 5.0, 0.0]) {
            assert!((x - y).abs() < 1e-9, "{a:?}");
        }
        let a = principals(&[0.0, 0.0, 0.0, 0.0, 7.0, 0.0]);
        assert!((a[0] - 7.0).abs() < 1e-9 && (a[2] + 7.0).abs() < 1e-9);
        assert!((von_mises(&[0.0, 0.0, 0.0, 10.0, 0.0, 0.0]) - 300f64.sqrt()).abs() < 1e-9);
        assert!((von_mises(&[42.0, 0.0, 0.0, 0.0, 0.0, 0.0]) - 42.0).abs() < 1e-9);
    }

    #[test]
    fn tension_is_exact_in_3d_and_2d() {
        for two_d in [false, true] {
            let p = bar(two_d);
            let f = recover(&p, &solve(&p));
            for e in 0..p.grid.elements() {
                assert!((f.von_mises[e] / 10e6 - 1.0).abs() < 1e-4, "2D {two_d}");
                assert!((f.principal[e] / 10e6 - 1.0).abs() < 1e-4);
                assert!((f.strain[e][0] as f64 * p.e0 / 10e6 - 1.0).abs() < 1e-4);
                assert!((f.strain[e][1] as f64 * p.e0 / 10e6 + p.nu).abs() < 1e-4);
                assert!(f.stress[e][2].abs() < 1e3, "through-thickness stress");
            }
        }
    }

    fn bending(two_d: bool) -> (f64, f64) {
        let mut d = Design::examples().remove(0);
        d.size = [0.4, 0.05, 0.0125];
        d.two_d = two_d;
        d.cells = if two_d { 320 } else { 128 };
        d.shapes[0].geometry = Geometry::Rect {
            min: [0.0; 2],
            max: [0.4, 0.05],
        };
        d.supports[0].region = Region {
            min: [0.0; 3],
            max: [0.0, 0.05, 0.0125],
        };
        d.loads[0].region = Region {
            min: [0.4, 0.0, 0.0],
            max: [0.4, 0.05, 0.0125],
        };
        d.loads[0].kind = LoadKind::Force([0.0, -100.0, 0.0]);
        let p = d.build(1_000_000).unwrap().problem;
        let f = recover(&p, &solve(&p));
        let g = p.grid;
        let e = g.elem(g.nx / 2, g.ny - 1, 0);
        let x = (g.nx / 2) as f64 * g.h + g.h / 2.0;
        let y = 0.025 - g.h / 2.0;
        let i = 0.0125 * 0.05f64.powi(3) / 12.0;
        (f.stress[e][0] as f64, 100.0 * (0.4 - x) * y / i)
    }

    #[test]
    fn bending_stress_matches_beam_theory() {
        for two_d in [false, true] {
            let (got, want) = bending(two_d);
            assert!(
                (got / want - 1.0).abs() < 0.05,
                "2D {two_d}: {got} vs {want}"
            );
        }
    }

    #[test]
    fn load_paths_in_a_bar_are_straight_and_arrive() {
        let p = bar(false);
        let f = recover(&p, &solve(&p));
        let rho = vec![1.0; p.grid.elements()];
        let lines = load_paths(&p, 0, &rho, Simp::default(), &f, 0.5, 24);
        assert_eq!(lines.len(), 24);
        for l in &lines {
            assert!(l.arrived);
            let (a, b) = (l.points[0], l.points[l.points.len() - 1]);
            assert!(a[0] > 0.19 && b[0] < 0.01, "{a:?} {b:?}");
            for q in &l.points {
                assert!((q[1] - a[1]).abs() < 1e-4 && (q[2] - a[2]).abs() < 1e-4);
            }
            assert!(l.stress.iter().all(|s| (s / 10e6 - 1.0).abs() < 0.01));
        }
    }

    #[test]
    fn load_paths_stay_in_material() {
        let g = Grid::new(24, 12, 6, 0.01);
        let p = Problem::cantilever(g);
        let f = recover(&p, &solve(&p));
        let rho: Vec<f32> = (0..g.elements())
            .map(|e| if g.elem_ijk(e)[1] > 9 { 0.1 } else { 1.0 })
            .collect();
        let lines = load_paths(&p, 0, &rho, Simp::default(), &f, 0.5, 20);
        assert!(!lines.is_empty());
        for q in lines.iter().flat_map(|l| &l.points) {
            assert!(q[1] <= 0.1001);
        }
    }

    #[test]
    fn most_cantilever_paths_reach_the_wall() {
        let p = Problem::cantilever(Grid::new(32, 16, 8, 0.01));
        let f = recover(&p, &solve(&p));
        let rho = vec![1.0; p.grid.elements()];
        let lines = load_paths(&p, 0, &rho, Simp::default(), &f, 0.5, 40);
        let ok = lines.iter().filter(|l| l.arrived).count();
        assert!(ok * 10 >= lines.len() * 8, "{ok} of {}", lines.len());
    }
}
