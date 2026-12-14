//! Suspended, rotation and buckling: linear tests.
use crate::rig::{layers, ramp, still, support_bodies, view, Rig, AXES};
use crate::{choice, number, Ctl, Input, Kind, Outcome, Param, Test, Values};
use std::sync::Arc;
use topo_core::design::LoadKind;
use topo_core::{Design, Quantity, Spin};
use topo_solver::tet::buckle::buckling;
use topo_solver::tet::fem::{Elastic, Model};
use topo_solver::tet::shape::{analyse_case, full_depth, held_rank, Part, BUDGET};

/// The design's own supports on a body-following mesh, with a given size of mesh.
fn part(input: &Input, budget: usize, ctl: &Ctl) -> Result<Part, String> {
    (ctl.progress)("Meshing the part", 0.02);
    let field = input.field();
    let trial = field.mesh(2.0 * input.cell()).volume();
    if trial <= 0.0 {
        return Err("The part is empty.".into());
    }
    let s = (12.5 * trial / budget as f64)
        .cbrt()
        .max(0.4 * input.cell());
    Part::new(
        &input.design,
        field.mesh(s),
        &|x| field.value(x),
        input.cell(),
    )
    .map_err(|e| e.to_string())
}

/// Names of the design's supports, in order.
pub(crate) fn names(design: &Design) -> Vec<String> {
    design.supports.iter().map(|s| s.name.clone()).collect()
}

fn safety(o: &mut Outcome, input: &Input, peak: f64) {
    match &input.material().yield_strength {
        Some(y) => o.row(
            "Safety factor",
            y.value / peak.max(1.0),
            Quantity::Number,
            "yield over the highest stress",
        ),
        None => o.text("Safety factor", "no yield data", ""),
    }
}

pub struct Suspended;

impl Test for Suspended {
    fn id(&self) -> &'static str {
        "suspended"
    }
    fn name(&self) -> &'static str {
        "Suspended"
    }
    fn hint(&self) -> &'static str {
        "Hang the part from its supports under its own weight, with optional hung masses"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let mut at: Vec<String> = design
            .loads
            .iter()
            .filter(|l| !matches!(l.kind, LoadKind::Gravity(_) | LoadKind::Spin { .. }))
            .map(|l| l.name.clone())
            .collect();
        if at.is_empty() {
            at.push("No load place".into());
        }
        vec![
            choice(
                "down",
                "Down is",
                &["-x", "+x", "-y", "+y", "-z", "+z"],
                2,
                "",
            ),
            Param {
                key: "gravity",
                label: "Gravity (m/s2)",
                kind: Kind::Number(Quantity::Number, 0.0),
                default: 9.80665,
                hint: "Standard gravity is 9.80665",
            },
            number("mass", "Hung mass", Quantity::Mass, 0.0, "0 hangs nothing"),
            Param {
                key: "at",
                label: "Hung at",
                kind: Kind::Choice(at),
                default: 0.0,
                hint: "The place of one of the design's loads",
            },
        ]
    }
    fn missing(&self, design: &Design) -> Option<String> {
        design
            .supports
            .is_empty()
            .then(|| "Add at least one support to hang the part from.".into())
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        // The design's own loads are not used here, so a bad one cannot spoil the test.
        let mut design = input.design.clone();
        let places: Vec<_> = design
            .loads
            .iter()
            .filter(|l| !matches!(l.kind, LoadKind::Gravity(_) | LoadKind::Spin { .. }))
            .cloned()
            .collect();
        design.loads.clear();
        let input = &Input {
            design,
            problem: input.problem.clone(),
            density: input.density.clone(),
        };
        let p = part(input, BUDGET, ctl)?;
        let m = &p.model;
        let d = v.pick("down");
        let mut g = [0.0; 3];
        g[d / 2] = v.get("gravity") * if d.is_multiple_of(2) { -1.0 } else { 1.0 };
        let rho = input.material().density.value;
        let mut force = m.body_force(rho, |_| g);
        let mass = v.get("mass");
        if mass > 0.0 {
            let Some(l) = places.get(v.pick("at")) else {
                return Err("The design has no load place to hang the mass from.".into());
            };
            let r = full_depth(&input.design, &l.region);
            let faces = m.faces_in(r.min, r.max, input.cell());
            let area: f64 = faces.iter().map(|i| m.faces[*i].area).sum();
            if faces.is_empty() {
                return Err(format!("\"{}\" does not touch the part.", l.name));
            }
            m.traction(&mut force, &faces, |_| g.map(|x| x * mass / area));
        }
        (ctl.progress)("Solving", 0.3);
        let el = Elastic::new(m, input.problem.e0, input.problem.nu, p.fixed.clone());
        let r =
            analyse_case(m, &el, "Hanging", &force, 1e-8, ctl.cancel).map_err(|e| e.to_string())?;
        let mut o = Outcome::new("Suspended");
        let weight = rho * m.volume() * v.get("gravity");
        o.row("Own weight", weight, Quantity::Force, "");
        let reaction = el.reactions(m, &r.displacement, &force);
        let mut owner = vec![usize::MAX; m.points.len()];
        for (s, nodes) in p.supports.iter().enumerate() {
            for n in nodes {
                if owner[*n] == usize::MAX {
                    owner[*n] = s;
                }
            }
        }
        for (s, support) in input.design.supports.iter().enumerate() {
            let mut f = [0.0; 3];
            for n in (0..owner.len()).filter(|n| owner[*n] == s) {
                for a in 0..3 {
                    f[a] += reaction[3 * n + a];
                }
            }
            let up = -f[d / 2] * g[d / 2].signum();
            o.row(
                format!("Reaction at {}", support.name),
                up,
                Quantity::Force,
                format!("upwards; sideways {:.3} N", {
                    let side: f64 = (0..3).filter(|a| *a != d / 2).map(|a| f[a] * f[a]).sum();
                    side.sqrt()
                }),
            );
        }
        let total: f64 = reaction.iter().skip(d / 2).step_by(3).sum::<f64>() * -g[d / 2].signum();
        let want = weight + mass * v.get("gravity");
        o.row(
            "Reactions minus weight",
            total - want,
            Quantity::Force,
            "should be nearly zero",
        );
        if (total - want).abs() > 0.02 * want {
            o.valid = false;
            o.warnings
                .push("The reactions do not add up to the weight. Do not use this result.".into());
        }
        let sag = (0..m.points.len())
            .map(|n| r.displacement[3 * n + d / 2] * g[d / 2].signum())
            .fold(f64::NEG_INFINITY, f64::max);
        o.row("Largest sag", sag, Quantity::Length, "along gravity");
        o.row("Highest stress", r.peak, Quantity::Stress, "von Mises");
        safety(&mut o, input, r.peak);
        o.assumptions = vec![
            "Linear elastic, small movements. Supports hold their regions rigidly.".into(),
            "The hung mass pulls evenly over the faces of its place.".into(),
        ];
        if p.dropped > 0 {
            o.warnings
                .push(format!("{} loose piece(s) were left out.", p.dropped));
        }
        let l = layers(&r.stress, None);
        let mut w = view(&p.mesh, Arc::new(p.model.clone()), r.displacement, l);
        let bodies = support_bodies(&p.model, &p.supports, &names(&input.design));
        let n = bodies.len();
        ramp(&mut w, bodies, true, still(n));
        o.view = Some(w);
        Ok(o)
    }
}

pub struct Rotation;

/// Mean stress across planes through the axis, at unit spin, and the angle where it is highest.
fn mean_hoop(rig: &Rig, axis: usize, centre: [f64; 3], rho: f64) -> (f64, f64) {
    let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
    let mut best = (0.0, 0.0);
    for k in 0..36 {
        // A half of the part, on one side of a plane through the axis.
        let t = k as f64 * std::f64::consts::PI / 18.0;
        let mut n = [0.0; 3];
        n[b] = t.cos();
        n[c] = t.sin();
        let d = n[b] * centre[b] + n[c] * centre[c];
        let mut f = [0.0; 3];
        for i in 0..rig.mesh.tets.len() {
            let p = rig.mesh.corners(i);
            let v = topo_solver::tet::mesh::volume(p);
            let x: [f64; 3] = std::array::from_fn(|a| p.iter().map(|q| q[a]).sum::<f64>() / 4.0);
            if n[b] * x[b] + n[c] * x[c] > d {
                f[b] += rho * v * (x[b] - centre[b]);
                f[c] += rho * v * (x[c] - centre[c]);
            }
        }
        let pull = f[b] * n[b] + f[c] * n[c];
        let area = rig.section(n, d + 1e-7 * rig.model.spacing, &|_| true);
        if area > 0.0 && pull / area > best.0 {
            best = (pull / area, t.to_degrees());
        }
    }
    best
}

impl Test for Rotation {
    fn id(&self) -> &'static str {
        "rotation"
    }
    fn name(&self) -> &'static str {
        "Rotation"
    }
    fn hint(&self) -> &'static str {
        "Spin the part at a steady speed: stress, growth, yield speed and burst estimate"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let s = design.size;
        vec![
            choice(
                "axis",
                "Axis",
                &AXES,
                2,
                "The axis runs along this direction",
            ),
            number("rpm", "Speed", Quantity::Rpm, 10_000.0, ""),
            choice(
                "held",
                "Held by",
                &["Nothing (balanced)", "The design's supports"],
                0,
                "A balanced part needs no support to spin",
            ),
            choice(
                "through",
                "Axis passes",
                &["The centre of mass", "The point below"],
                0,
                "",
            ),
            number("x", "Point x", Quantity::Length, s[0] / 2.0, ""),
            number("y", "Point y", Quantity::Length, s[1] / 2.0, ""),
            number("z", "Point z", Quantity::Length, s[2] / 2.0, ""),
        ]
    }
    fn missing(&self, _: &Design) -> Option<String> {
        None
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let axis = v.pick("axis").min(2);
        let rpm = v.get("rpm");
        if rpm <= 0.0 {
            return Err("The speed must be positive.".into());
        }
        let omega = rpm * std::f64::consts::TAU / 60.0;
        let rho = input.material().density.value;
        let rig = Rig::new(input, BUDGET, ctl)?;
        let held = v.pick("held") == 1;
        let centre = if v.pick("through") == 0 {
            rig.centroid
        } else {
            [v.get("x"), v.get("y"), v.get("z")]
        };
        let mut unit = [0.0; 3];
        unit[axis] = 1.0;
        let spin = Spin {
            axis: unit,
            point: centre,
            omega,
        };
        let (mesh, model, fixed, holds) = if held {
            let mut design = input.design.clone();
            design.loads.clear();
            let i = Input {
                design,
                problem: input.problem.clone(),
                density: input.density.clone(),
            };
            let p = part(&i, BUDGET, ctl)?;
            (p.mesh, Arc::new(p.model), p.fixed, p.supports)
        } else {
            // Three points far apart stop the rigid motions without squeezing anything.
            let m = &rig.model;
            let mut fixed = vec![false; m.dofs()];
            let far = |from: &dyn Fn([f64; 3]) -> f64| {
                (0..m.corners)
                    .max_by(|a, b| from(m.points[*a]).total_cmp(&from(m.points[*b])))
                    .unwrap()
            };
            let d2 = |p: [f64; 3], q: [f64; 3]| (0..3).map(|a| (p[a] - q[a]).powi(2)).sum::<f64>();
            let a = far(&|p| -d2(p, rig.centroid));
            let pa = m.points[a];
            let b = far(&|p| d2(p, pa));
            let pb = m.points[b];
            let c = far(&|p| {
                let u: [f64; 3] = std::array::from_fn(|k| pb[k] - pa[k]);
                let w: [f64; 3] = std::array::from_fn(|k| p[k] - pa[k]);
                let x = [
                    u[1] * w[2] - u[2] * w[1],
                    u[2] * w[0] - u[0] * w[2],
                    u[0] * w[1] - u[1] * w[0],
                ];
                d2(x, [0.0; 3])
            });
            fixed[3 * a..3 * a + 3].fill(true);
            // Two directions across the line a-b, then one across the plane of all three.
            let u: [f64; 3] = std::array::from_fn(|k| (pb[k] - pa[k]).abs());
            let along = (0..3).max_by(|i, j| u[*i].total_cmp(&u[*j])).unwrap();
            for k in (0..3).filter(|k| *k != along) {
                fixed[3 * b + k] = true;
            }
            let free: Vec<usize> = (0..3).filter(|k| *k != along).collect();
            for k in free {
                fixed[3 * c + k] = true;
                if held_rank(&m.points, 0..m.points.len(), &fixed) == 6 {
                    break;
                }
                fixed[3 * c + k] = false;
            }
            (rig.mesh.clone(), rig.model.clone(), fixed, vec![])
        };
        let m = &*model;
        if held_rank(&m.points, 0..m.points.len(), &fixed) < 6 {
            return Err("The part can still move freely. Add supports.".into());
        }
        let mut force = m.body_force(rho, |x| spin.at(x));
        let net: f64 = (0..3)
            .map(|a| force.iter().skip(a).step_by(3).sum::<f64>().powi(2))
            .sum::<f64>()
            .sqrt();
        let scale = rho
            * rig.volume
            * omega
            * omega
            * (0..3)
                .filter(|a| *a != axis)
                .map(|a| rig.hi[a] - rig.lo[a])
                .fold(0.0, f64::max);
        if !held && net > 1e-3 * scale {
            return Err(format!(
                "The part is out of balance by {net:.1} N about this axis. Move the axis to the centre of mass, or choose to hold it by its supports."
            ));
        }
        if !held {
            // A mesh is never quite symmetric. What is left over would hang on the three
            // points and show up there as stress, so it is spread over the mass instead.
            relieve(m, rho, &mut force);
        }
        (ctl.progress)("Solving", 0.4);
        let el = Elastic::new(m, input.problem.e0, input.problem.nu, fixed);
        let r =
            analyse_case(m, &el, "Spin", &force, 1e-8, ctl.cancel).map_err(|e| e.to_string())?;
        // Rigid motions of a free part are only where it happened to be pinned: take out the
        // mean shift and turn before measuring growth.
        let mut u = r.displacement.clone();
        if !held {
            remove_rigid(&m.points, &mut u);
        }
        let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
        let radius = |p: [f64; 3]| (p[b] - centre[b]).hypot(p[c] - centre[c]);
        let outer = m.points.iter().map(|p| radius(*p)).fold(0.0, f64::max);
        let growth = (0..m.points.len())
            .filter(|n| radius(m.points[*n]) > 0.98 * outer)
            .map(|n| {
                let p = m.points[n];
                let x = [p[b] - centre[b], p[c] - centre[c]];
                (u[3 * n + b] * x[0] + u[3 * n + c] * x[1]) / radius(p)
            })
            .fold(f64::NEG_INFINITY, f64::max);
        let mut o = Outcome::new("Rotation");
        o.row("Speed", rpm, Quantity::Rpm, "");
        o.row(
            "Rim speed",
            omega * outer,
            Quantity::Speed,
            "at the outermost point",
        );
        o.row("Highest stress", r.peak, Quantity::Stress, "von Mises");
        o.row("Growth in radius", growth, Quantity::Length, "at the rim");
        safety(&mut o, input, r.peak);
        if let Some(y) = &input.material().yield_strength {
            o.row(
                "Yield speed",
                rpm * (y.value / r.peak).sqrt(),
                Quantity::Rpm,
                "first yielding anywhere; stress grows with speed squared",
            );
        }
        match (&input.material().ultimate, held) {
            (Some(s), false) => {
                let (hoop, angle) = mean_hoop(&rig, axis, centre, rho);
                o.row(
                    "Mean stress across the weakest plane",
                    hoop * omega * omega,
                    Quantity::Stress,
                    format!("plane facing {angle:.0} degrees from {}", AXES[b]),
                );
                o.row(
                    "Burst speed (estimate)",
                    (s.value / hoop).sqrt() * 60.0 / std::f64::consts::TAU,
                    Quantity::Rpm,
                    "when that mean reaches the ultimate strength",
                );
            }
            (None, _) => o.text("Burst speed", "no ultimate strength", ""),
            (_, true) => o.text("Burst speed", "only for a part nothing holds", ""),
        }
        o.assumptions = vec![
            "Linear elastic, steady speed, no air, no shaft fit.".into(),
            "Burst by mean stress across a plane through the axis (Robinson); ductile material."
                .into(),
        ];
        if rig.dropped > 0 {
            o.warnings
                .push(format!("{} loose piece(s) were left out.", rig.dropped));
        }
        let l = layers(&r.stress, None);
        let mut w = view(&mesh, model.clone(), u, l);
        let bodies = support_bodies(m, &holds, &names(&input.design));
        let n = bodies.len();
        ramp(&mut w, bodies, true, still(n));
        o.view = Some(w);
        Ok(o)
    }
}

/// Adds the body force of a rigid acceleration that cancels the net force and moment.
fn relieve(m: &Model, rho: f64, force: &mut [f64]) {
    let unit: Vec<Vec<f64>> = (0..6)
        .map(|k| {
            m.body_force(rho, move |x| {
                let mut a = [0.0; 3];
                if k < 3 {
                    a[k] = 1.0;
                } else {
                    let (b, c) = ((k - 2) % 3, (k - 1) % 3);
                    a[b] = -x[c];
                    a[c] = x[b];
                }
                a
            })
        })
        .collect();
    // Net force and moment of a nodal force field.
    let net = |f: &[f64]| -> [f64; 6] {
        let mut out = [0.0; 6];
        for (p, f) in m.points.iter().zip(f.chunks(3)) {
            for a in 0..3 {
                let (b, c) = ((a + 1) % 3, (a + 2) % 3);
                out[a] += f[a];
                out[3 + a] += p[b] * f[c] - p[c] * f[b];
            }
        }
        out
    };
    let columns: Vec<[f64; 6]> = unit.iter().map(|u| net(u)).collect();
    let want = net(force);
    let mut a = vec![vec![0.0; 7]; 6];
    for r in 0..6 {
        for c in 0..6 {
            a[r][c] = columns[c][r];
        }
        a[r][6] = -want[r];
    }
    for p in 0..6 {
        let r = (p..6)
            .max_by(|i, k| a[*i][p].abs().total_cmp(&a[*k][p].abs()))
            .unwrap();
        a.swap(p, r);
        let row = a[p].clone();
        if row[p].abs() < 1e-300 {
            return;
        }
        for (i, r) in a.iter_mut().enumerate() {
            if i != p {
                let f = r[p] / row[p];
                r.iter_mut().zip(&row).for_each(|(v, q)| *v -= f * q);
            }
        }
    }
    for k in 0..6 {
        let s = a[k][6] / a[k][k];
        force
            .iter_mut()
            .zip(&unit[k])
            .for_each(|(f, u)| *f += s * u);
    }
}

/// Takes the best-fitting shift and small turn out of a displacement field.
pub fn remove_rigid(points: &[[f64; 3]], u: &mut [f64]) {
    let n = points.len() as f64;
    let mid: [f64; 3] = std::array::from_fn(|a| points.iter().map(|p| p[a]).sum::<f64>() / n);
    let shift: [f64; 3] = std::array::from_fn(|a| u.iter().skip(a).step_by(3).sum::<f64>() / n);
    let mut m = [[0.0; 4]; 3];
    for (p, v) in points.iter().zip(u.chunks(3)) {
        let x: [f64; 3] = std::array::from_fn(|a| p[a] - mid[a]);
        let w: [f64; 3] = std::array::from_fn(|a| v[a] - shift[a]);
        let rr: f64 = x.iter().map(|v| v * v).sum();
        for a in 0..3 {
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            for k in 0..3 {
                m[a][k] += if a == k { rr } else { 0.0 } - x[a] * x[k];
            }
            m[a][3] += x[b] * w[c] - x[c] * w[b];
        }
    }
    for p in 0..3 {
        let d = m[p][p];
        if d.abs() < 1e-300 {
            continue;
        }
        m[p].iter_mut().for_each(|v| *v /= d);
        let row = m[p];
        for (i, r) in m.iter_mut().enumerate() {
            if i != p {
                let f = r[p];
                r.iter_mut().zip(row).for_each(|(v, q)| *v -= f * q);
            }
        }
    }
    let t = [m[0][3], m[1][3], m[2][3]];
    for (p, v) in points.iter().zip(u.chunks_mut(3)) {
        let x: [f64; 3] = std::array::from_fn(|a| p[a] - mid[a]);
        for a in 0..3 {
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            v[a] -= shift[a] + t[b] * x[c] - t[c] * x[b];
        }
    }
}

pub struct Buckling;

impl Test for Buckling {
    fn id(&self) -> &'static str {
        "buckling"
    }
    fn name(&self) -> &'static str {
        "Buckling"
    }
    fn hint(&self) -> &'static str {
        "How many times the design's loads can grow before the part gives way sideways"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let cases: Vec<&str> = design.cases.iter().map(|c| c.name.as_str()).collect();
        vec![choice("case", "Load case", &cases, 0, "")]
    }
    fn missing(&self, design: &Design) -> Option<String> {
        (design.supports.is_empty() || design.loads.is_empty())
            .then(|| "Add supports and loads first.".into())
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let p = part(input, BUDGET / 3, ctl)?;
        let name = &input.design.cases[v.pick("case").min(input.design.cases.len() - 1)].name;
        let Some(case) = p.cases.iter().find(|c| c.name == *name) else {
            return Err(format!("No load acts in \"{name}\"."));
        };
        (ctl.progress)("Solving", 0.15);
        let el = Elastic::new(
            &p.model,
            input.problem.e0,
            input.problem.nu,
            p.fixed.clone(),
        );
        let r = analyse_case(&p.model, &el, name, &case.force, 1e-8, ctl.cancel)
            .map_err(|e| e.to_string())?;
        let progress = |f: f32| (ctl.progress)("Finding the buckling load", 0.25 + 0.75 * f);
        let mode = buckling(&p.model, &el, &r.displacement, ctl.cancel, &progress)
            .map_err(|e| e.to_string())?;
        let mut o = Outcome::new("Buckling");
        o.row(
            "Highest stress",
            r.peak,
            Quantity::Stress,
            "at the given load",
        );
        let mut shown = r.displacement.clone();
        match mode {
            None => o.text("Load factor", "never buckles", "this load only pulls"),
            Some(b) => {
                o.row(
                    "Load factor",
                    b.factor,
                    Quantity::Number,
                    "times the given load",
                );
                if let Some(y) = &input.material().yield_strength {
                    let f = y.value / r.peak.max(1.0);
                    o.row("Yield factor", f, Quantity::Number, "times the given load");
                    if f < b.factor {
                        o.warnings.push(
                            "It yields before it buckles, so the real limit is lower.".into(),
                        );
                    }
                }
                if b.factor < 1.0 {
                    o.warnings.push("It buckles below the given load.".into());
                }
                shown = b.shape.iter().map(|s| s * p.model.spacing).collect();
            }
        }
        o.assumptions = vec![
            "Linear buckling of a perfect part. Real parts are not perfect and buckle earlier; a factor of at least 3 is a common aim.".into(),
            "The view shows the buckled shape, not to scale.".into(),
        ];
        let l = layers(&r.stress, None);
        let mut w = view(&p.mesh, Arc::new(p.model.clone()), shown, l);
        let bodies = support_bodies(&p.model, &p.supports, &names(&input.design));
        let n = bodies.len();
        ramp(&mut w, bodies, false, still(n));
        o.view = Some(w);
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{block, go};
    use topo_core::design::{Geometry, Role, Shape};

    #[test]
    fn hanging_bar_matches_theory() {
        // Held at the top (x = 0 end), gravity along +x.
        let l = 0.5;
        let mut i = block([l, 0.05, 0.05], 50);
        i.design.material.poisson.value = 0.0;
        let mut p = (*i.problem).clone();
        p.nu = 0.0;
        i.problem = std::sync::Arc::new(p);
        let o = go(&Suspended, &i, |v| v.set("down", 1.0)).unwrap();
        let (rho, e, g) = (7850.0, 200e9, 9.80665);
        let stress = rho * g * l;
        assert!((o.value("Highest stress").unwrap() / stress - 1.0).abs() < 0.02);
        let sag = rho * g * l * l / (2.0 * e);
        assert!((o.value("Largest sag").unwrap() / sag - 1.0).abs() < 0.01);
        let weight = rho * g * l * 0.0025;
        assert!((o.value("Reaction at Wall").unwrap() / weight - 1.0).abs() < 1e-3);
        assert!(o.valid);
        assert!(
            o.view.as_ref().unwrap().linear_layer,
            "linear stress ramps with the load"
        );
    }

    #[test]
    fn hung_mass_adds_to_the_reaction() {
        let i = block([0.2, 0.05, 0.05], 20);
        let o = go(&Suspended, &i, |v| v.set("mass", 10.0)).unwrap();
        let want = (7850.0 * 0.2 * 0.0025 + 10.0) * 9.80665;
        assert!((o.value("Reaction at Wall").unwrap() / want - 1.0).abs() < 1e-3);
    }

    pub fn disk(r: f64, hole: f64, t: f64) -> Input {
        let mut i = block([2.0 * r, 2.0 * r, t], 64);
        let circle = |radius, role| Shape {
            geometry: Geometry::Circle {
                center: [r, r],
                radius,
            },
            role,
            z: None,
        };
        i.design.shapes = vec![circle(r, Role::Design)];
        if hole > 0.0 {
            i.design.shapes.push(circle(hole, Role::Hole));
        }
        i.design.supports[0].region.max = [0.05 * r, 2.0 * r, t];
        i.design.loads[0].region.min = [1.95 * r, 0.0, 0.0];
        i.problem = std::sync::Arc::new(i.design.build(1_000_000).unwrap().problem);
        i
    }

    #[test]
    fn spinning_ring_matches_the_thick_disk_formula() {
        // Thin annular disk: highest hoop stress at the bore.
        let (a, b) = (0.03, 0.1);
        let i = disk(b, a, 0.012);
        let nu = i.problem.nu;
        let o = go(&Rotation, &i, |_| {}).unwrap();
        let w = 10_000.0 * std::f64::consts::TAU / 60.0;
        let want = 7850.0 * w * w / 4.0 * ((3.0 + nu) * b * b + (1.0 - nu) * a * a);
        let got = o.value("Highest stress").unwrap();
        // The bore as a whole; single points of a faceted circle run up to about 15 % high.
        let v = o.view.as_ref().unwrap();
        let bore: Vec<f64> = (0..v.layers[0].values.len())
            .filter(|n| {
                let p = v.model.points[*n];
                ((p[0] - b).hypot(p[1] - b) - a).abs() < 1e-4
            })
            .map(|n| v.layers[0].values[n])
            .collect();
        let mean = bore.iter().sum::<f64>() / bore.len() as f64;
        assert!((mean / want - 1.0).abs() < 0.03, "{mean} {want}");
        assert!(got > want && got < 1.16 * want, "{got} {want}");
        let grow = 7850.0 * w * w * b / (4.0 * 200e9) * ((1.0 - nu) * b * b + (3.0 + nu) * a * a);
        let g = o.value("Growth in radius").unwrap();
        assert!((g / grow - 1.0).abs() < 0.04, "{g} {grow}");
        // Mean hoop stress of a ring: rho w^2 (b^2 + ab + a^2) / 3.
        let mean = 7850.0 * w * w * (b * b + a * b + a * a) / 3.0;
        let m = o.value("Mean stress across the weakest plane").unwrap();
        assert!((m / mean - 1.0).abs() < 0.03, "{m} {mean}");
    }

    #[test]
    fn unbalanced_spin_is_refused() {
        let i = block([0.2, 0.05, 0.05], 20);
        let e = go(&Rotation, &i, |v| v.set("through", 1.0));
        assert!(e.is_ok(), "the middle of a block is its centre of mass");
        let e = go(&Rotation, &i, |v| {
            v.set("through", 1.0);
            v.set("x", 0.0);
        });
        assert!(matches!(e, Err(m) if m.contains("balance")));
    }

    #[test]
    fn column_buckles_at_the_euler_load() {
        let (l, w, t) = (0.5, 0.04, 0.02);
        let mut i = block([l, w, t], 100);
        i.design.loads[0].kind = LoadKind::Force([-1000.0, 0.0, 0.0]);
        let o = go(&Buckling, &i, |_| {}).unwrap();
        let want =
            std::f64::consts::PI.powi(2) * 200e9 * (w * t.powi(3) / 12.0) / (4.0 * l * l * 1000.0);
        let got = o.value("Load factor").unwrap();
        assert!((got / want - 1.0).abs() < 0.03, "{got} {want}");
    }
}
