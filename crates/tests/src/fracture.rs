//! Fracture prediction: where a crack would start, the way it would go, how long it may get,
//! and how many cycles that takes. The crack does not change the stress; see Test to Failure
//! for a simulation that does.
use crate::rig::{layers, ramp, still, support_bodies, view};
use crate::{choice, number, Ctl, Curve, Input, Kind, Outcome, Param, Path, Test, Values};
use std::collections::HashMap;
use topo_core::{Design, Quantity};
use topo_solver::recover::principals;
use topo_solver::tet::fem::{Model, Sym};
use topo_solver::tet::shape::{verify, BUDGET};

/// Surface-crack geometry factor for a through-thickness edge crack.
const EDGE: f64 = 1.12;

/// Crack length at which a pull `s` breaks the part, m.
pub fn critical_length(toughness: f64, s: f64) -> f64 {
    (toughness / (EDGE * s)).powi(2) / std::f64::consts::PI
}

/// Cycles to grow a crack from `a0` to `a1` under a stress range `ds` (Pa).
pub fn growth_life(c: f64, m: f64, ds: f64, a0: f64, a1: f64) -> f64 {
    if a1 <= a0 {
        return 0.0;
    }
    if ds <= 0.0 {
        return f64::INFINITY;
    }
    // dK in MPa sqrt(m), as the constants are given.
    let k = EDGE * ds / 1e6 * std::f64::consts::PI.sqrt();
    let p = 1.0 - m / 2.0;
    if p.abs() < 1e-9 {
        (a1 / a0).ln() / (c * k.powf(m))
    } else {
        (a1.powf(p) - a0.powf(p)) / (p * c * k.powf(m))
    }
}

/// Direction of the largest principal stress.
pub fn main_direction(s: &Sym) -> [f64; 3] {
    // A column of (S - l2 I)(S - l3 I) points along it.
    let p = principals(s);
    let m = [[s[0], s[3], s[5]], [s[3], s[1], s[4]], [s[5], s[4], s[2]]];
    let shift = |l: f64| -> [[f64; 3]; 3] {
        std::array::from_fn(|i| std::array::from_fn(|j| m[i][j] - if i == j { l } else { 0.0 }))
    };
    let (a, b) = (shift(p[1]), shift(p[2]));
    let mut best = ([1.0, 0.0, 0.0], 0.0);
    for j in 0..3 {
        let v: [f64; 3] = std::array::from_fn(|i| (0..3).map(|k| a[i][k] * b[k][j]).sum::<f64>());
        let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        if n > best.1 {
            best = (v.map(|x| x / n), n);
        }
    }
    best.0
}

/// Finds the tetrahedron at a point and averages corner values there.
struct Finder<'a> {
    model: &'a Model,
    bins: HashMap<[i64; 3], Vec<u32>>,
    size: f64,
}

impl<'a> Finder<'a> {
    fn new(model: &'a Model) -> Self {
        let size = 1.5 * model.spacing;
        let mut bins: HashMap<[i64; 3], Vec<u32>> = HashMap::new();
        for (t, c) in model.tets.iter().enumerate() {
            let p: [[f64; 3]; 4] = std::array::from_fn(|i| model.points[c[i] as usize]);
            let lo: [i64; 3] = std::array::from_fn(|a| {
                (p.iter().map(|q| q[a]).fold(f64::INFINITY, f64::min) / size).floor() as i64
            });
            let hi: [i64; 3] = std::array::from_fn(|a| {
                (p.iter().map(|q| q[a]).fold(f64::NEG_INFINITY, f64::max) / size).floor() as i64
            });
            for k in lo[2]..=hi[2] {
                for j in lo[1]..=hi[1] {
                    for i in lo[0]..=hi[0] {
                        bins.entry([i, j, k]).or_default().push(t as u32);
                    }
                }
            }
        }
        Self { model, bins, size }
    }

    fn weights(&self, t: usize, x: [f64; 3]) -> [f64; 4] {
        let s = self.model.shape(t);
        let p0 = self.model.points[self.model.tets[t][0] as usize];
        // Linear functions from their gradients, anchored at the first corner.
        let mut w = [0.0; 4];
        for i in 0..4 {
            w[i] = if i == 0 { 1.0 } else { 0.0 }
                + (0..3).map(|a| s.grad[i][a] * (x[a] - p0[a])).sum::<f64>();
        }
        w
    }

    fn stress(&self, values: &[Sym], x: [f64; 3]) -> Option<Sym> {
        let list = self.bins.get(&x.map(|v| (v / self.size).floor() as i64))?;
        for t in list {
            let w = self.weights(*t as usize, x);
            if w.iter().all(|v| *v > -1e-6) {
                let c = &self.model.tets[*t as usize];
                return Some(std::array::from_fn(|k| {
                    (0..4).map(|i| w[i] * values[c[i] as usize][k]).sum()
                }));
            }
        }
        None
    }
}

/// Follows the plane across the largest pull, inwards from the surface.
fn trace(f: &Finder, values: &[Sym], start: [f64; 3], inward: [f64; 3]) -> Vec<[f64; 3]> {
    let step = 0.4 * f.model.spacing;
    let mut x: [f64; 3] = std::array::from_fn(|a| start[a] + 0.2 * step * inward[a]);
    let mut dir = inward;
    let mut out = vec![start];
    for _ in 0..4000 {
        let Some(s) = f.stress(values, x) else { break };
        if principals(&s)[0] <= 0.0 {
            break;
        }
        let n = main_direction(&s);
        let along: f64 = (0..3).map(|a| dir[a] * n[a]).sum();
        let d: [f64; 3] = std::array::from_fn(|a| dir[a] - along * n[a]);
        let l = d.iter().map(|v| v * v).sum::<f64>().sqrt();
        if l < 1e-3 {
            break;
        }
        dir = d.map(|v| v / l);
        out.push(x);
        x = std::array::from_fn(|a| x[a] + step * dir[a]);
    }
    out
}

pub struct Fracture;

impl Test for Fracture {
    fn id(&self) -> &'static str {
        "fracture"
    }
    fn name(&self) -> &'static str {
        "Fracture prediction"
    }
    fn hint(&self) -> &'static str {
        "Where a crack would start, its path, the longest safe crack, and crack-growth life"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let cases: Vec<&str> = design.cases.iter().map(|c| c.name.as_str()).collect();
        vec![
            choice("case", "Load case", &cases, 0, ""),
            number(
                "flaw",
                "Starting crack",
                Quantity::Length,
                0.5e-3,
                "The longest crack your inspection could miss",
            ),
            Param {
                key: "ratio",
                label: "Lowest / highest load",
                kind: Kind::Number(Quantity::Number, -1.0),
                default: 0.0,
                hint: "Only the pulling part of the cycle grows a crack",
            },
        ]
    }
    fn missing(&self, d: &Design) -> Option<String> {
        if d.material.toughness.is_none() {
            return Some(
                "This material has no fracture toughness. Add it under Values and sources.".into(),
            );
        }
        if d.supports.is_empty() || d.loads.is_empty() {
            return Some("Add supports and loads first.".into());
        }
        None
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let m = input.material();
        let k = m.toughness.as_ref().ok_or("No fracture toughness.")?.value;
        let flaw = v.get("flaw").max(1e-6);
        let ratio = v.get("ratio").clamp(-1.0, 1.0);
        let r = verify(
            &input.design,
            &input.problem,
            input.density.as_deref(),
            BUDGET,
            ctl.cancel,
            ctl.progress,
        )
        .map_err(|e| e.to_string())?;
        let name = &input.design.cases[v.pick("case").min(input.design.cases.len() - 1)].name;
        let Some(c) = r.cases.iter().position(|c| c.name == *name) else {
            return Err(format!("No load acts in \"{name}\"."));
        };
        let case = &r.cases[c];
        let model = &r.part.model;
        // Outer points by their largest pull, with the direction into the part.
        let mut inward: HashMap<u32, [f64; 3]> = HashMap::new();
        for f in &model.faces {
            for n in &f.nodes[..3] {
                let d = inward.entry(*n).or_insert([0.0; 3]);
                for a in 0..3 {
                    d[a] -= f.area * f.normal[a];
                }
            }
        }
        // Next to supports and loads the stress depends on the mesh; cracks do not start there.
        let part = &r.part;
        let away = 2.0 * model.spacing;
        let special: Vec<[f64; 3]> = part
            .supports
            .iter()
            .flatten()
            .copied()
            .chain((0..part.loaded.len()).filter(|n| part.loaded[*n]))
            .map(|n| model.points[n])
            .collect();
        let near = |p: [f64; 3]| {
            special
                .iter()
                .any(|q| (0..3).map(|a| (p[a] - q[a]).powi(2)).sum::<f64>() < away * away)
        };
        let mut order: Vec<(f64, u32)> = inward
            .keys()
            .filter(|n| !near(model.points[**n as usize]))
            .map(|n| (principals(&case.stress[*n as usize])[0], *n))
            .collect();
        order.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let apart = 5.0 * model.spacing;
        let mut spots: Vec<(f64, u32)> = vec![];
        for (s, n) in order {
            if s <= 0.0 || spots.len() == 5 {
                break;
            }
            let p = model.points[n as usize];
            if spots.iter().all(|(_, q)| {
                let q = model.points[*q as usize];
                (0..3).map(|a| (p[a] - q[a]).powi(2)).sum::<f64>() > apart * apart
            }) {
                spots.push((s, n));
            }
        }
        let mut o = Outcome::new("Fracture prediction");
        o.warnings.push(format!(
            "Cracks are not started within {:.1} mm of supports and loads, where stress depends on the mesh.",
            away * 1e3
        ));
        if spots.is_empty() {
            o.text(
                "Cracks",
                "none expected",
                "no point of the surface is pulled",
            );
            return Ok(o);
        }
        let finder = Finder::new(model);
        let mut paths = vec![];
        for (i, (s, n)) in spots.iter().enumerate() {
            let d = inward[n];
            let l = d.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-300);
            let line = trace(
                &finder,
                &case.stress,
                model.points[*n as usize],
                d.map(|v| v / l),
            );
            let length: f64 = line
                .windows(2)
                .map(|w| {
                    (0..3)
                        .map(|a| (w[1][a] - w[0][a]).powi(2))
                        .sum::<f64>()
                        .sqrt()
                })
                .sum();
            let critical = critical_length(k, *s);
            let p = model.points[*n as usize].map(|x| format!("{:.1}", x * 1e3));
            let label = format!("Crack {}", i + 1);
            o.text(
                label.clone(),
                format!("at {}, {}, {} mm", p[0], p[1], p[2]),
                format!("pull {:.1} MPa", s / 1e6),
            );
            let end = if critical < length {
                o.row(
                    format!("{label}: longest safe length"),
                    critical,
                    Quantity::Length,
                    format!("path to the far side {:.1} mm", length * 1e3),
                );
                critical
            } else {
                o.row(
                    format!("{label}: longest safe length"),
                    length,
                    Quantity::Length,
                    "it crosses the part before it runs by itself",
                );
                length
            };
            if flaw >= end {
                o.warnings.push(format!(
                    "{label}: the starting crack is already longer than the safe length."
                ));
            }
            match &m.paris {
                Some(pa) => {
                    let range = s * (1.0 - ratio.max(0.0));
                    let n = growth_life(pa.c, pa.m, range, flaw, end);
                    if n > 1e12 {
                        o.text(format!("{label}: cycles"), "over 1e12", "");
                    } else {
                        o.row(
                            format!("{label}: cycles"),
                            n,
                            Quantity::Cycles,
                            "from the starting crack to the safe length (Paris)",
                        );
                    }
                }
                None if i == 0 => o.text("Cycles to grow", "no crack-growth data", ""),
                None => {}
            }
            paths.push(Path {
                points: line,
                value: *s,
            });
        }
        if let Some(pa) = &m.paris {
            let s = spots[0].0;
            let range = s * (1.0 - ratio.max(0.0));
            let end = critical_length(k, s).min(
                paths[0]
                    .points
                    .windows(2)
                    .map(|w| {
                        (0..3)
                            .map(|a| (w[1][a] - w[0][a]).powi(2))
                            .sum::<f64>()
                            .sqrt()
                    })
                    .sum(),
            );
            if end > flaw && range > 0.0 {
                let mut c = Curve::new(
                    "Growth of crack 1",
                    ("Cycles", Quantity::Cycles),
                    ("Length", Quantity::Length),
                );
                let line = (0..=60)
                    .map(|i| {
                        let a = flaw * (end / flaw).powf(i as f64 / 60.0);
                        [growth_life(pa.c, pa.m, range, flaw, a), a]
                    })
                    .collect();
                c.lines.push(("Crack".into(), line));
                o.curves.push(c);
            }
        }
        if let Some(p) = r.peak_place(c) {
            o.warnings.push(format!(
                "The highest stress is {p} and depends on the mesh."
            ));
        }
        if let Some(y) = &m.yield_strength {
            if spots[0].0 > y.value {
                o.warnings.push(
                    "The pull passes the yield strength: linear crack rules do not hold there."
                        .into(),
                );
            }
        }
        o.assumptions = vec![
            "The path follows the plane across the largest pull of the uncracked part. A real crack changes the stress as it grows.".into(),
            format!("Edge crack, K = {EDGE} s sqrt(pi a), with the surface stress held constant along the crack (on the safe side when stress falls inwards)."),
            format!("Toughness: {}", m.toughness.as_ref().map_or("", |t| &t.source)),
        ];
        let l = layers(&case.stress, None);
        let mut w = view(
            &r.part.mesh,
            std::sync::Arc::new(model.clone()),
            case.displacement.clone(),
            l,
        );
        // The pull is the layer that matters here.
        w.layers.swap(0, 1);
        w.paths = paths;
        let bodies = support_bodies(
            model,
            &r.part.supports,
            &crate::statics::names(&input.design),
        );
        let n = bodies.len();
        // The first layer is the pull, which grows with the load.
        ramp(&mut w, bodies, true, still(n));
        o.view = Some(w);
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{block, go};
    use topo_core::design::LoadKind;

    #[test]
    fn formulas_by_hand() {
        // K = 1.12 s sqrt(pi a): 50 MPa sqrt(m) at 200 MPa gives 15.9 mm.
        let a = critical_length(50e6, 200e6);
        assert!((1.12 * 200e6 * (std::f64::consts::PI * a).sqrt() / 50e6 - 1.0).abs() < 1e-12);
        // Against a numerical sum of da / (C dK^m).
        let (c, m) = (6.9e-12, 3.0);
        let want: f64 = (0..200_000)
            .map(|i| {
                let a = 1e-3 + (a - 1e-3) * (i as f64 + 0.5) / 200_000.0;
                let dk = 1.12 * 100.0 * (std::f64::consts::PI * a).sqrt();
                (critical_length(50e6, 200e6) - 1e-3) / 200_000.0 / (c * dk.powf(m))
            })
            .sum();
        let got = growth_life(c, m, 100e6, 1e-3, a);
        assert!((got / want - 1.0).abs() < 1e-4, "{got} {want}");
        assert_eq!(growth_life(c, m, 0.0, 1e-3, a), f64::INFINITY);
        // The m = 2 form is the limit of the general one.
        let (x, y) = (
            growth_life(c, 2.0, 1e8, 1e-3, 2e-3),
            growth_life(c, 2.0001, 1e8, 1e-3, 2e-3),
        );
        assert!((x / y - 1.0).abs() < 1e-3);
    }

    #[test]
    fn main_direction_of_known_tensors() {
        let d = main_direction(&[1.0, 5.0, 2.0, 0.0, 0.0, 0.0]);
        assert!(d[1].abs() > 0.999999);
        // Pure shear in xy pulls along (1, 1, 0).
        let d = main_direction(&[0.0, 0.0, 0.0, 3.0, 0.0, 0.0]);
        assert!((d[0] * d[1] - 0.5).abs() < 1e-9 && d[2].abs() < 1e-9);
    }

    #[test]
    fn cantilever_cracks_at_the_top_of_the_wall_and_goes_down() {
        let mut i = block([0.2, 0.04, 0.02], 60);
        i.design.material.toughness = Some(topo_core::Prop {
            value: 50e6,
            source: "test value".into(),
            temperature: 20.0,
        });
        i.design.loads[0].kind = LoadKind::Force([0.0, -3000.0, 0.0]);
        let o = go(&Fracture, &i, |_| {}).unwrap();
        let v = o.view.unwrap();
        let p = &v.paths[0];
        let (a, b) = (p.points[0], p.points[p.points.len() - 1]);
        assert!(a[0] < 0.02 && a[1] > 0.035, "starts {a:?}");
        // Down towards the neutral axis and across the bar rather than along it.
        assert!(b[1] < 0.026 && (b[0] - a[0]).abs() < 0.03, "ends {b:?}");
        assert!(o.warnings.iter().any(|w| w.contains("at a support")));
    }
}
