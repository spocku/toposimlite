//! Shared pieces of the tests: a mesh without the design's own supports, sections, and views.
use crate::{Ctl, Input, Layer, View};
use rayon::prelude::*;
use std::sync::Arc;
use topo_solver::recover::{principals, von_mises};
use topo_solver::tet::fem::{Model, Sym};
use topo_solver::tet::mesh::TetMesh;

/// A free part on its own mesh.
pub struct Rig {
    pub mesh: TetMesh,
    pub model: Arc<Model>,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    pub volume: f64,
    pub centroid: [f64; 3],
    /// Pieces left out because they do not belong to the largest one.
    pub dropped: usize,
}

impl Rig {
    /// Meshes the part with about `budget` tetrahedra and keeps its largest piece.
    pub fn new(input: &Input, budget: usize, ctl: &Ctl) -> Result<Self, String> {
        (ctl.progress)("Meshing the part", 0.02);
        let field = input.field();
        let trial = field.mesh(2.0 * input.cell()).volume();
        if trial <= 0.0 {
            return Err("The part is empty.".into());
        }
        let s = (12.5 * trial / budget as f64)
            .cbrt()
            .max(0.4 * input.cell());
        let mut mesh = field.mesh(s);
        let (of, count) = mesh.pieces();
        if count == 0 {
            return Err("The part is empty.".into());
        }
        if count > 1 {
            let mut v = vec![0.0; count];
            for t in 0..mesh.tets.len() {
                v[of[t] as usize] += topo_solver::tet::mesh::volume(mesh.corners(t));
            }
            let top = (0..count).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap();
            mesh.retain(|t| of[t] as usize == top);
        }
        let mut model = Model::new(&mesh);
        model.bend(&|x| field.value(x));
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in &model.points {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        let mut volume = 0.0;
        let mut centroid = [0.0; 3];
        for t in 0..mesh.tets.len() {
            let c = mesh.corners(t);
            let v = topo_solver::tet::mesh::volume(c);
            volume += v;
            for a in 0..3 {
                centroid[a] += v * c.iter().map(|p| p[a]).sum::<f64>() / 4.0;
            }
        }
        Ok(Self {
            centroid: centroid.map(|c| c / volume),
            volume,
            model: Arc::new(model),
            mesh,
            lo,
            hi,
            dropped: count - 1,
        })
    }

    /// Points within `depth` of one end along an axis.
    pub fn end(&self, axis: usize, top: bool, depth: f64) -> Vec<usize> {
        let at = if top { self.hi[axis] } else { self.lo[axis] };
        (0..self.model.points.len())
            .filter(|n| (self.model.points[*n][axis] - at).abs() <= depth)
            .collect()
    }

    /// Area cut by the plane `n . x = d` (n of unit length), with an optional side test.
    pub fn section(&self, n: [f64; 3], d: f64, keep: &(dyn Fn([f64; 3]) -> bool + Sync)) -> f64 {
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        (0..self.mesh.tets.len())
            .into_par_iter()
            .map(|t| {
                let p = self.mesh.corners(t);
                let v = p.map(|x| dot(n, x) - d);
                let mut pts: Vec<[f64; 3]> = vec![];
                for i in 0..4 {
                    for j in i + 1..4 {
                        if (v[i] > 0.0) != (v[j] > 0.0) {
                            let s = v[i] / (v[i] - v[j]);
                            pts.push(std::array::from_fn(|a| p[i][a] + s * (p[j][a] - p[i][a])));
                        }
                    }
                }
                if pts.len() < 3 {
                    return 0.0;
                }
                let mid: [f64; 3] = std::array::from_fn(|a| {
                    pts.iter().map(|p| p[a]).sum::<f64>() / pts.len() as f64
                });
                if !keep(mid) {
                    return 0.0;
                }
                // Triangles between the cut points add up right once put in order.
                let u: [f64; 3] = std::array::from_fn(|a| pts[0][a] - mid[a]);
                let w = [
                    n[1] * u[2] - n[2] * u[1],
                    n[2] * u[0] - n[0] * u[2],
                    n[0] * u[1] - n[1] * u[0],
                ];
                pts.sort_by(|a, b| {
                    let g = |p: &[f64; 3]| {
                        let r: [f64; 3] = std::array::from_fn(|k| p[k] - mid[k]);
                        dot(r, w).atan2(dot(r, u))
                    };
                    g(a).total_cmp(&g(b))
                });
                let mut area = 0.0;
                for i in 0..pts.len() {
                    let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                    let x: [f64; 3] = std::array::from_fn(|k| a[k] - mid[k]);
                    let y: [f64; 3] = std::array::from_fn(|k| b[k] - mid[k]);
                    let c = [
                        x[1] * y[2] - x[2] * y[1],
                        x[2] * y[0] - x[0] * y[2],
                        x[0] * y[1] - x[1] * y[0],
                    ];
                    area += 0.5 * dot(c, c).sqrt();
                }
                area
            })
            .sum()
    }

    /// Smallest cross-section along an axis between two shares of its length.
    pub fn smallest_section(&self, axis: usize, from: f64, to: f64) -> (f64, f64) {
        let mut n = [0.0; 3];
        n[axis] = 1.0;
        (0..=60)
            .map(|i| {
                let s = from + (to - from) * i as f64 / 60.0;
                let d =
                    self.lo[axis] + s * (self.hi[axis] - self.lo[axis]) + 1e-7 * self.model.spacing;
                (self.section(n, d, &|_| true), d)
            })
            .fold((f64::INFINITY, 0.0), |m, v| if v.0 < m.0 { v } else { m })
    }
}

pub fn layers(stress: &[Sym], plastic: Option<Vec<f64>>) -> Vec<Layer> {
    use topo_core::Quantity;
    let main = |s: &Sym| {
        let [hi, _, lo] = principals(s);
        if hi.abs() >= lo.abs() {
            hi
        } else {
            lo
        }
    };
    let mut out = vec![
        Layer {
            name: "Von Mises stress".into(),
            quantity: Quantity::Stress,
            values: stress.par_iter().map(von_mises).collect(),
            signed: false,
        },
        Layer {
            name: "Tension / compression".into(),
            quantity: Quantity::Stress,
            values: stress.par_iter().map(main).collect(),
            signed: true,
        },
    ];
    if let Some(p) = plastic {
        out.push(Layer {
            name: "Plastic strain".into(),
            quantity: Quantity::Strain,
            values: p,
            signed: false,
        });
    }
    out
}

pub fn view(
    mesh: &TetMesh,
    model: Arc<Model>,
    displacement: Vec<f64>,
    mut layers: Vec<Layer>,
) -> View {
    use topo_core::Quantity;
    let (surface, from) = mesh.surface();
    let size = (0..model.corners)
        .map(|n| {
            (0..3)
                .map(|a| displacement[3 * n + a].powi(2))
                .sum::<f64>()
                .sqrt()
        })
        .collect();
    layers.push(Layer {
        name: "Displacement".into(),
        quantity: Quantity::Length,
        values: size,
        signed: false,
    });
    View {
        model,
        surface: Arc::new(surface),
        from,
        displacement,
        layers,
        paths: vec![],
    }
}

pub const AXES: [&str; 3] = ["x", "y", "z"];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::block;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn sections_and_volume_of_a_block() {
        let i = block([0.1, 0.04, 0.02], 25);
        let stop = AtomicBool::new(false);
        let ctl = Ctl {
            cancel: &stop,
            progress: &|_, _| {},
            gpu: None,
        };
        let r = Rig::new(&i, 5000, &ctl).unwrap();
        assert!((r.volume / 8e-5 - 1.0).abs() < 1e-9);
        assert!((r.centroid[0] - 0.05).abs() < 1e-9);
        let (a, _) = r.smallest_section(0, 0.1, 0.9);
        assert!((a / 8e-4 - 1.0).abs() < 1e-6, "{a}");
        // Half of a plane.
        let s = 0.5f64.sqrt();
        let half = r.section([s, -s, 0.0], s * 0.03 + 1e-9, &|x| x[1] > 0.02);
        assert!(
            (half / (0.02 * 2f64.sqrt() * 0.02) - 1.0).abs() < 0.02,
            "{half}"
        );
    }
}
