//! Tension between two grips and compression between two platens, with plasticity.
use crate::rig::{body, box_tris, grip_bodies, layers, ramp, shifted, view, Rig, AXES};
use crate::{choice, number, Body, Ctl, Curve, Input, Kind, Outcome, Param, Test, Values, REST};
use topo_core::{Design, Quantity};
use topo_solver::recover::von_mises;
use topo_solver::tet::buckle::buckling;
use topo_solver::tet::fem::{strain, Elastic, Model};
use topo_solver::tet::plastic::{Law, Nonlinear, Platen};
use topo_solver::tet::shape::ShapeError;

/// Tetrahedra the plastic tests aim for; each load step solves the mesh several times.
const BUDGETS: [usize; 3] = [6_000, 25_000, 80_000];

fn budget(v: &Values) -> usize {
    BUDGETS[v.pick("detail").min(2)]
}

pub(crate) fn law(input: &Input) -> Result<Law, String> {
    let m = input.material();
    let flow = m
        .flow()
        .ok_or("This material has no yield strength or hardening data.")?;
    let ratio = match (&m.compressive_yield, &m.yield_strength) {
        (Some(c), Some(t)) if c.value >= t.value => c.value / t.value,
        _ => 1.0,
    };
    Ok(Law {
        e: m.youngs.value,
        nu: m.poisson.value,
        flow,
        ratio,
    })
}

fn needs_yield(d: &Design) -> Option<String> {
    d.material
        .flow()
        .is_none()
        .then(|| "This material has no yield strength or hardening data.".into())
}

fn longest(d: &Design) -> usize {
    (0..3)
        .max_by(|a, b| d.size[*a].total_cmp(&d.size[*b]))
        .unwrap_or(0)
}

fn common(design: &Design) -> Vec<Param> {
    vec![
        choice("axis", "Along", &AXES, longest(design), ""),
        Param {
            key: "most",
            label: "Stop at",
            kind: Kind::Number(Quantity::Strain, 0.0),
            default: 0.05,
            hint: "Largest change in length, as a share of the length between the ends",
        },
        Param {
            key: "area",
            label: "Reference area",
            kind: Kind::Number(Quantity::Area, 0.0),
            default: 0.0,
            hint: "For engineering stress. 0 plots load against movement only",
        },
        number(
            "gauge",
            "Gauge length",
            Quantity::Length,
            0.0,
            "For engineering strain. 0 uses the length between the ends",
        ),
        choice(
            "detail",
            "Mesh",
            &["Coarse", "Normal", "Fine"],
            1,
            "Finer takes longer and follows small features better",
        ),
    ]
}

struct History {
    /// Movement, load.
    load: Vec<[f64; 2]>,
    /// Strain, stress of the point that yields most.
    probe: Vec<[f64; 2]>,
    worst: f64,
    worst_at: usize,
    yielded: f64,
    ended: String,
}

/// Stress and total strain measures of one tetrahedron.
fn probe(n: &Nonlinear, t: usize) -> [f64; 2] {
    let m = n.model;
    let v = m.local(t, &n.u);
    let mut e = [0.0; 6];
    let mut s = 0.0;
    for q in 0..4 {
        let g = strain(&m.at(t, q).0, &v);
        let r = n.law.respond(&g, &n.points[t][q], false);
        s += von_mises(&r.stress) / 4.0;
        for k in 0..6 {
            e[k] += g[k] / 4.0;
        }
    }
    let tensor = [e[0], e[1], e[2], e[3] / 2.0, e[4] / 2.0, e[5] / 2.0];
    [2.0 / 3.0 * von_mises(&tensor), s]
}

/// Moves the far end step by step. `apply` sets the movement and solves; `force` reads the load.
#[allow(clippy::too_many_arguments)]
fn march(
    n: &mut Nonlinear,
    first: f64,
    most: f64,
    break_strain: Option<f64>,
    ctl: &Ctl,
    mut apply: impl FnMut(&mut Nonlinear, f64) -> Result<(), ShapeError>,
    force: impl Fn(&Nonlinear) -> f64,
    touching: impl Fn(&Nonlinear) -> bool,
) -> Result<History, String> {
    let mut h = History {
        load: vec![[0.0, 0.0]],
        probe: vec![],
        worst: 0.0,
        worst_at: 0,
        yielded: 0.0,
        ended: "Reached the chosen end.".into(),
    };
    (ctl.live)(0, h.load[0]);
    let mut at = 0.0;
    let mut step = first * 0.5;
    let mut fails = 0;
    let mut kept: Vec<(usize, [f64; 2])> = vec![];
    while at < most * (1.0 - 1e-9) {
        let to = (at + step).min(most);
        (ctl.progress)(
            &format!("Moving the end, {:.0} %", 100.0 * to / most),
            0.2 + 0.75 * (to / most) as f32,
        );
        let saved = (n.u.clone(), n.points.clone());
        let got = apply(n, to);
        match got {
            Ok(()) => {
                at = to;
                fails = 0;
                let p = [at, force(n)];
                h.load.push(p);
                (ctl.live)(0, p);
                let (w, t) = n.worst();
                h.worst = w;
                h.worst_at = t;
                kept.push((t, probe(n, t)));
                if at >= first {
                    step = (step * 1.3).min(most / 12.0).max(first * 0.5);
                }
                if break_strain.is_some_and(|b| w >= b) {
                    h.ended = "The most strained point reached the strain at break.".into();
                    break;
                }
                if touching(n) {
                    h.ended = "Separate parts of the surface met. Later behaviour needs self-contact, which is not modelled.".into();
                    break;
                }
            }
            Err(ShapeError::Cancelled) => return Err("Cancelled.".into()),
            Err(e) => {
                n.u = saved.0;
                n.points = saved.1;
                step *= 0.4;
                fails += 1;
                if fails > 5 {
                    if h.load.len() < 4 {
                        return Err(e.to_string());
                    }
                    h.ended = "The solver found no further equilibrium: the part is giving way or is badly distorted.".into();
                    break;
                }
            }
        }
    }
    h.yielded = n.yielded();
    h.probe = vec![[0.0, 0.0]];
    h.probe
        .extend(kept.iter().filter(|k| k.0 == h.worst_at).map(|k| k.1));
    h.probe.push(probe(n, h.worst_at));
    Ok(h)
}

/// Movement at which the first point yields, from an elastic solution for unit movement.
fn first_yield(model: &Model, el: &Elastic, law: &Law, u: &[f64]) -> f64 {
    let mut top = 0.0f64;
    let s: Vec<_> = (0..model.tets.len())
        .map(|t| model.elastic_stress(&el.d, u, t))
        .collect();
    for q in s.iter().flatten() {
        top = top.max(von_mises(q));
    }
    law.flow.flow(0.0) / top.max(1e-300)
}

/// Load where the curve is 0.2 % of the gauge length away from its first slope.
fn offset_yield(load: &[[f64; 2]], gauge: f64) -> Option<[f64; 2]> {
    let slope = load.get(1).map(|p| p[1] / p[0])?;
    let gap = |p: &[f64; 2]| p[1] - slope * (p[0] - 0.002 * gauge);
    load.windows(2).find_map(|w| {
        let (a, b) = (gap(&w[0]), gap(&w[1]));
        (a > 0.0 && b <= 0.0).then(|| {
            let t = a / (a - b);
            [
                w[0][0] + t * (w[1][0] - w[0][0]),
                w[0][1] + t * (w[1][1] - w[0][1]),
            ]
        })
    })
}

fn report(o: &mut Outcome, input: &Input, v: &Values, h: &History, length: f64) {
    let area = v.get("area");
    let gauge = if v.get("gauge") > 0.0 {
        v.get("gauge")
    } else {
        length
    };
    let slope = h.load.get(1).map_or(0.0, |p| p[1] / p[0]);
    o.row(
        "Stiffness",
        slope,
        Quantity::Stiffness,
        "first slope of the curve",
    );
    let peak = h
        .load
        .iter()
        .fold([0.0, 0.0], |m, p| if p[1] > m[1] { *p } else { m });
    o.row("Highest load", peak[1], Quantity::Force, "within the run");
    let mut c = Curve::new(
        "Load and movement",
        ("Movement", Quantity::Length),
        ("Load", Quantity::Force),
    );
    c.lines.push(("Part".into(), h.load.clone()));
    let offset = offset_yield(&h.load, gauge);
    if let Some(p) = offset {
        o.row(
            "Load at 0.2 % offset",
            p[1],
            Quantity::Force,
            "of the gauge length",
        );
        c.marks.push(("0.2 %".into(), p));
    }
    c.marks.push(("Highest".into(), peak));
    o.curves.push(c);
    if area > 0.0 {
        let mut c = Curve::new(
            "Engineering stress and strain",
            ("Strain", Quantity::Strain),
            ("Stress", Quantity::Stress),
        );
        let to = |p: &[f64; 2]| [p[0] / gauge, p[1] / area];
        c.lines
            .push(("Whole part".into(), h.load.iter().map(to).collect()));
        if let Some(p) = offset {
            c.marks.push(("0.2 %".into(), to(&p)));
            o.row(
                "Yield stress (0.2 %)",
                p[1] / area,
                Quantity::Stress,
                "engineering",
            );
        }
        o.row(
            "Highest stress (load / area)",
            peak[1] / area,
            Quantity::Stress,
            "engineering",
        );
        o.curves.push(c);
    }
    if let Ok(law) = law(input) {
        let mut c = Curve::new(
            "Material and the most strained point",
            ("Strain", Quantity::Strain),
            ("Stress", Quantity::Stress),
        );
        let end = h.worst.max(0.02) * 1.2;
        let mut line = vec![[0.0, 0.0]];
        line.extend((0..=60).map(|i| {
            let p = end * (i as f64 / 60.0).powi(2);
            let s = law.flow.flow(p);
            [s / law.e + p, s]
        }));
        c.lines.push(("Material, tension".into(), line));
        c.lines.push(("Point".into(), h.probe.clone()));
        o.curves.push(c);
    }
    o.row(
        "Largest plastic strain",
        h.worst,
        Quantity::Strain,
        "mean over one element",
    );
    o.row(
        "Volume that yielded",
        h.yielded,
        Quantity::Strain,
        "share of the part",
    );
    o.text("How it ended", h.ended.clone(), "");
}

pub struct Tension;

impl Test for Tension {
    fn id(&self) -> &'static str {
        "tension"
    }
    fn name(&self) -> &'static str {
        "Tension"
    }
    fn hint(&self) -> &'static str {
        "Pull the part between two grips: stiffness, yield, highest load, predicted break"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let mut p = common(design);
        let long = design.size[longest(design)];
        p.insert(
            1,
            number(
                "grip",
                "Grip depth",
                Quantity::Length,
                0.08 * long,
                "Points this close to each end move with the grip",
            ),
        );
        p
    }
    fn missing(&self, d: &Design) -> Option<String> {
        needs_yield(d)
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let axis = v.pick("axis").min(2);
        let rig = Rig::new(input, budget(v), ctl)?;
        let m = &*rig.model;
        let law = law(input)?;
        let grip = v.get("grip").max(1e-6 * m.spacing);
        let length = rig.hi[axis] - rig.lo[axis] - 2.0 * grip;
        if length <= 2.0 * m.spacing {
            return Err("The grips leave no free length. Make the grip depth smaller.".into());
        }
        let (a, b) = (rig.end(axis, false, grip), rig.end(axis, true, grip));
        let mut fixed = vec![false; m.dofs()];
        for n in a.iter().chain(&b) {
            fixed[3 * n..3 * n + 3].fill(true);
        }
        (ctl.progress)("Preparing the solve", 0.08);
        let el = Elastic::new(m, law.e, law.nu, fixed);
        let mut unit = vec![0.0; m.dofs()];
        for n in &b {
            unit[3 * n + axis] = 1.0;
        }
        let zero = vec![0.0; m.dofs()];
        let mut u = unit.clone();
        let r = el.solve(m, &zero, &mut u, 1e-8, ctl.cancel);
        if r.cancelled {
            return Err("Cancelled.".into());
        }
        if !r.converged {
            return Err("The elastic solve did not converge.".into());
        }
        let first = first_yield(m, &el, &law, &u);
        let most = v.get("most") * length;
        let mut n = Nonlinear::new(m, &el, law.clone(), vec![]);
        let limit = input
            .material()
            .elongation
            .as_ref()
            .map(|e| (1.0 + e.value).ln());
        let cancel = ctl.cancel;
        let h = march(
            &mut n,
            first,
            most,
            limit,
            ctl,
            |n, to| {
                let hold: Vec<f64> = unit.iter().map(|x| x * to).collect();
                n.step(&zero, Some(&hold), 1e-5, cancel).map(|_| ())
            },
            |n| n.reaction(&b, axis),
            |_| false,
        )?;
        let mut o = Outcome::new("Tension");
        let at_first = h.load.get(1).map_or(0.0, |p| p[1] / p[0] * first);
        o.row(
            "Load at first yield",
            at_first,
            Quantity::Force,
            "somewhere in the part",
        );
        report(&mut o, input, v, &h, length);
        let broke = limit.is_some_and(|l| h.worst >= l);
        match limit {
            Some(_) if broke => {
                let p = h.load[h.load.len() - 1];
                o.row("Predicted break: load", p[1], Quantity::Force, "estimate");
                o.row(
                    "Predicted break: movement",
                    p[0],
                    Quantity::Length,
                    "estimate",
                );
            }
            Some(_) => o.text("Predicted break", "not reached", "raise \"Stop at\""),
            None => o.text("Predicted break", "no elongation data", ""),
        }
        let (section, at) = rig.smallest_section(axis, 0.1, 0.9);
        o.row("Smallest section", section, Quantity::Area, {
            format!("at {} = {:.4} m", AXES[axis], at)
        });
        if let Some(s) = &input.material().ultimate {
            o.row(
                "Load when that section reaches ultimate",
                section * s.value,
                Quantity::Force,
                "area times ultimate strength; an upper bound for uneven parts",
            );
        }
        o.warnings
            .extend(beyond_the_data(input, v, &h, length, section));
        o.assumptions = vec![
            "Small strains: no necking, so the load does not drop before the break.".into(),
            "Break: one element's mean plastic strain reaches ln(1 + elongation). Elongation is a gauge-length average, so at notches this depends on the mesh.".into(),
            format!("Flow curve: {}", law.flow.source),
        ];
        let pulled = h.load.last().map_or(0.0, |p| p[0]);
        let bodies = grip_bodies(rig.lo, rig.hi, axis, grip);
        finish(&mut o, &rig, &n, bodies, |s| {
            let mut t = [0.0; 3];
            t[axis] = s * pulled;
            vec![REST, shifted(t)]
        });
        Ok(o)
    }
}

/// Where the model has gone past what it or its material data can say, in plain words.
fn beyond_the_data(
    input: &Input,
    v: &Values,
    h: &History,
    length: f64,
    section: f64,
) -> Vec<String> {
    let mut out = vec![];
    if section <= 0.0 {
        return out;
    }
    let m = input.material();
    let peak = h.load.iter().map(|p| p[1]).fold(0.0, f64::max);
    if let Some(u) = &m.ultimate {
        let carry = section * u.value;
        if peak > carry {
            out.push(format!(
                "The highest load is {:.0} % of what the smallest section carries at the ultimate strength. A real part necks and loses load before that; this model cannot neck, so the curve past that point is too high.",
                100.0 * peak / carry
            ));
        }
    }
    let gauge = if v.get("gauge") > 0.0 {
        v.get("gauge")
    } else {
        length
    };
    if let (Some(p), Some(y)) = (offset_yield(&h.load, gauge), &m.yield_strength) {
        let s = p[1] / section;
        if s > 1.25 * y.value {
            out.push(format!(
                "The flow curve yields at about {:.0} MPa (0.2 % offset over the smallest section), above the listed yield strength of {:.0} MPa. The curve was fitted to tested material; the listed value is a minimum.",
                s / 1e6,
                y.value / 1e6
            ));
        }
    }
    out
}

/// The picture, played as a load ramp with the grips or platens moving along.
fn finish(
    o: &mut Outcome,
    rig: &Rig,
    n: &Nonlinear,
    bodies: Vec<Body>,
    poses: impl Fn(f64) -> Vec<[f64; 12]>,
) {
    if rig.dropped > 0 {
        o.warnings.push(format!(
            "{} separate piece(s) were left out; only the largest was tested.",
            rig.dropped
        ));
    }
    let l = layers(&n.corner_stress(), Some(n.corner_plastic()));
    let mut w = view(&rig.mesh, rig.model.clone(), n.u.clone(), l);
    ramp(&mut w, bodies, false, poses);
    o.view = Some(w);
}

/// Two platens beyond the ends of a part along `axis`: the fixed one first.
fn platen_bodies(lo: [f64; 3], hi: [f64; 3], axis: usize) -> Vec<Body> {
    let cross = (0..3)
        .filter(|a| *a != axis)
        .map(|a| hi[a] - lo[a])
        .fold(0.0, f64::max);
    let thick = 0.1 * cross.max(hi[axis] - lo[axis]);
    let plate = |from: f64, to: f64| {
        let mut a = lo.map(|v| v - 0.3 * cross);
        let mut b = hi.map(|v| v + 0.3 * cross);
        a[axis] = from;
        b[axis] = to;
        box_tris(a, b)
    };
    vec![
        body("Fixed platen", plate(lo[axis] - thick, lo[axis])),
        body("Moving platen", plate(hi[axis], hi[axis] + thick)),
    ]
}

/// Whether two far-apart places of the surface now overlap or nearly touch.
pub fn self_contact(m: &Model, u: &[f64]) -> bool {
    let reach = 0.35 * m.spacing;
    let mut bins: std::collections::HashMap<[i64; 3], Vec<usize>> = Default::default();
    let now = |f: usize| -> [f64; 3] {
        let n = &m.faces[f].nodes;
        std::array::from_fn(|a| {
            (0..3)
                .map(|k| {
                    let i = n[k] as usize;
                    m.points[i][a] + u[3 * i + a]
                })
                .sum::<f64>()
                / 3.0
        })
    };
    let at: Vec<[f64; 3]> = (0..m.faces.len()).map(now).collect();
    for (f, p) in at.iter().enumerate() {
        bins.entry(p.map(|v| (v / reach).floor() as i64))
            .or_default()
            .push(f);
    }
    (0..m.faces.len()).any(|f| {
        let b = at[f].map(|v| (v / reach).floor() as i64);
        (0..27).any(|k| {
            let q = [b[0] + k % 3 - 1, b[1] + k / 3 % 3 - 1, b[2] + k / 9 - 1];
            bins.get(&q).is_some_and(|l| {
                l.iter().any(|&g| {
                    let (x, y) = (&m.faces[f], &m.faces[g]);
                    let was: f64 = (0..3)
                        .map(|a| (x.centre[a] - y.centre[a]).powi(2))
                        .sum::<f64>()
                        .sqrt();
                    let facing: f64 = (0..3).map(|a| x.normal[a] * y.normal[a]).sum();
                    let d: [f64; 3] = std::array::from_fn(|a| at[g][a] - at[f][a]);
                    let dist = d.iter().map(|v| v * v).sum::<f64>().sqrt();
                    // Started well apart across empty space, and now meets face to face.
                    let outside: f64 = (0..3)
                        .map(|a| x.normal[a] * (y.centre[a] - x.centre[a]))
                        .sum();
                    f != g
                        && was > 1.2 * m.spacing
                        && facing < -0.3
                        && outside > 0.0
                        && dist < reach
                })
            })
        })
    })
}

pub struct Compression;

impl Test for Compression {
    fn id(&self) -> &'static str {
        "compression"
    }
    fn name(&self) -> &'static str {
        "Compression"
    }
    fn hint(&self) -> &'static str {
        "Squeeze the part between two rigid platens: stiffness, yield, peak load, buckling"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let mut p = common(design);
        p.insert(
            1,
            Param {
                key: "friction",
                label: "Friction",
                kind: Kind::Number(Quantity::Number, 0.0),
                default: 0.2,
                hint: "Coefficient between part and platens; 0 slides freely",
            },
        );
        p
    }
    fn missing(&self, d: &Design) -> Option<String> {
        needs_yield(d)
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let axis = v.pick("axis").min(2);
        let rig = Rig::new(input, budget(v), ctl)?;
        let m = &*rig.model;
        let law = law(input)?;
        let length = rig.hi[axis] - rig.lo[axis];
        let friction = v.get("friction");
        // Elastic answer with the ends stuck to the platens: sizes the steps, and gives the
        // buckling load.
        (ctl.progress)("Preparing the solve", 0.06);
        let tiny = 1e-6 * m.spacing;
        let (a, b) = (rig.end(axis, false, tiny), rig.end(axis, true, tiny));
        if a.len() < 3 || b.len() < 3 {
            return Err(
                "The ends are too pointed for the platens on this mesh. Use flat ends.".into(),
            );
        }
        let mut fixed = vec![false; m.dofs()];
        for n in a.iter().chain(&b) {
            fixed[3 * n..3 * n + 3].fill(true);
        }
        let stuck = Elastic::new(m, law.e, law.nu, fixed);
        let mut u = vec![0.0; m.dofs()];
        for n in &b {
            u[3 * n + axis] = -1.0;
        }
        let zero = vec![0.0; m.dofs()];
        let r = stuck.solve(m, &zero, &mut u, 1e-8, ctl.cancel);
        if r.cancelled {
            return Err("Cancelled.".into());
        }
        if !r.converged {
            return Err("The elastic solve did not converge.".into());
        }
        let first = first_yield(m, &stuck, &law, &u);
        let per_unit: f64 = {
            let f = stuck.reactions(m, &u, &zero);
            b.iter().map(|n| -f[3 * n + axis]).sum()
        };
        let mode = buckling(m, &stuck, &u, ctl.cancel, &|f| {
            (ctl.progress)("Finding the buckling load", 0.1 + 0.1 * f)
        })
        .map_err(|e| e.to_string())?;

        let plates = vec![
            Platen {
                axis,
                side: 1.0,
                place: rig.lo[axis],
                friction,
            },
            Platen {
                axis,
                side: -1.0,
                place: rig.hi[axis],
                friction,
            },
        ];
        let springs = Nonlinear::platen_springs(m, law.e, &plates, &[a.clone(), b.clone()]);
        let el = Elastic::with_springs(m, law.e, law.nu, vec![false; m.dofs()], &springs);
        let mut n = Nonlinear::new(m, &el, law.clone(), plates);
        let most = v.get("most") * length;
        let cancel = ctl.cancel;
        let hi = rig.hi[axis];
        let mut before = 0.0;
        let h = march(
            &mut n,
            first,
            most,
            None,
            ctl,
            |n, to| {
                n.platens[1].place = hi - to;
                // Start from a part shortened evenly, so the platens do not dig in.
                let more = 0.9 * (to - before) / length;
                for (i, p) in m.points.iter().enumerate() {
                    n.u[3 * i + axis] -= more * (p[axis] - (hi - length));
                }
                n.step(&zero, None, 1e-3, cancel)?;
                before = to;
                Ok(())
            },
            |n| n.platen_force(1),
            |n| self_contact(m, &n.u),
        )?;
        let mut o = Outcome::new("Compression");
        o.row(
            "Load at first yield",
            first * per_unit,
            Quantity::Force,
            "with the ends stuck to the platens",
        );
        report(&mut o, input, v, &h, length);
        match mode {
            Some(b) => {
                o.row(
                    "Buckling load",
                    b.factor * per_unit,
                    Quantity::Force,
                    "linear, perfect part, ends stuck to the platens",
                );
                let peak = h.load.iter().fold(0.0f64, |m, p| m.max(p[1]));
                if b.factor * per_unit < peak {
                    o.warnings.push(
                        "The buckling load is below the highest load of the curve. The curve does not include sideways buckling, so the buckling load is the limit.".into(),
                    );
                }
            }
            None => o.text("Buckling load", "none found", ""),
        }
        o.assumptions = vec![
            "Small strains. The curve does not include buckling or large changes of shape.".into(),
            "Rigid platens with Coulomb friction. Self-contact is not modelled; the run stops when struts meet.".into(),
            format!("Flow curve: {}", law.flow.source),
        ];
        let pushed = h.load.last().map_or(0.0, |p| p[0]);
        let bodies = platen_bodies(rig.lo, rig.hi, axis);
        finish(&mut o, &rig, &n, bodies, |s| {
            let mut t = [0.0; 3];
            t[axis] = -s * pushed;
            vec![REST, shifted(t)]
        });
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{block, go};
    use topo_core::design::{Geometry, Role, Shape};

    #[test]
    fn bar_in_tension_follows_the_material() {
        let (l, w) = (0.2, 0.02);
        let i = block([l, w, w], 50);
        let o = go(&Tension, &i, |v| {
            v.set("grip", 1e-6);
            v.set("most", 0.03);
            v.set("area", w * w);
            v.set("detail", 0.0);
        })
        .unwrap();
        let area = w * w;
        let stiff = 200e9 * area / l;
        let got = o.value("Stiffness").unwrap();
        assert!((got / stiff - 1.0).abs() < 0.02, "{got} {stiff}");
        // Stress at 3 % strain from the flow curve.
        let h = i.design.material.hardening.clone().unwrap();
        let (mut lo, mut hi) = (0.0, 0.03);
        for _ in 0..60 {
            let p = 0.5 * (lo + hi);
            if h.flow(p) / 200e9 + p > 0.03 {
                hi = p;
            } else {
                lo = p;
            }
        }
        let top = o.value("Highest load").unwrap();
        assert!((top / (h.flow(lo) * area) - 1.0).abs() < 0.03, "{top}");
        let y = o.value("Yield stress (0.2 %)").unwrap();
        assert!((y / h.flow(0.002) - 1.0).abs() < 0.04, "{y}");
        assert!((o.value("Smallest section").unwrap() / area - 1.0).abs() < 1e-3);
        assert_eq!(o.curves.len(), 3);
        // About 507 MPa at 3 % against a 400 MPa ultimate, and the fit yields near 407 MPa
        // against a listed 250 MPa: both must be said, not left in the assumptions.
        assert!(
            o.warnings.iter().any(|w| w.contains("cannot neck")),
            "{:?}",
            o.warnings
        );
        assert!(
            o.warnings.iter().any(|w| w.contains("listed yield")),
            "{:?}",
            o.warnings
        );
        assert!(
            o.warnings.iter().all(|w| !w.contains("  ")),
            "{:?}",
            o.warnings
        );
    }

    fn small_bar(v: &mut Values) {
        v.set("grip", 0.01);
        v.set("most", 0.01);
        v.set("detail", 0.0);
    }

    #[test]
    fn statics_frames_ramp_to_the_result() {
        let i = block([0.1, 0.02, 0.02], 20);
        let o = go(&Tension, &i, small_bar).unwrap();
        let v = o.view.unwrap();
        assert_eq!(v.timeline, crate::Timeline::Ramp);
        assert_eq!(v.frames.len(), crate::RAMP_FRAMES);
        assert_eq!(v.frames[0].t, 0.0);
        assert!(v.frames.windows(2).all(|w| w[1].t > w[0].t));
        let last = v.frames.last().unwrap();
        assert_eq!(last.t, 1.0);
        // No copies: the player scales the view's own answer by t.
        assert!(v
            .frames
            .iter()
            .all(|f| f.displacement.is_empty() && f.values.is_none() && f.alive.is_none()));
        assert!(v.displacement.iter().any(|d| *d != 0.0));
        // Plastic stress does not grow in step with the load: the final layer is shown.
        assert!(!v.linear_layer);
        // Two grips; the far one moves along the bar with the ramp, the near one stays.
        assert_eq!(v.bodies.len(), 2);
        for f in v.frames.iter() {
            assert_eq!(f.poses.len(), 2);
            assert_eq!(f.poses[0], crate::REST);
        }
        let moved = last.poses[1][9];
        assert!(moved > 0.0, "{moved}");
        assert!(v.bodies.iter().all(|b| !b.tris.is_empty()));
    }

    #[test]
    fn live_samples_match_final_curve() {
        let i = block([0.1, 0.02, 0.02], 20);
        let (o, seen) = crate::testing::go_live(&Tension, &i, small_bar);
        let o = o.unwrap();
        let got: Vec<[f64; 2]> = seen.iter().filter(|s| s.0 == 0).map(|s| s.1).collect();
        assert!(got.len() > 3);
        assert_eq!(got, o.curves[0].lines[0].1);
    }

    #[test]
    fn a_waist_breaks_first() {
        let mut i = block([0.1, 0.03, 0.01], 50);
        for y in [0.0, 0.03] {
            i.design.shapes.push(Shape {
                geometry: Geometry::Circle {
                    center: [0.05, y],
                    radius: 0.01,
                },
                role: Role::Hole,
                z: None,
            });
        }
        i.problem = std::sync::Arc::new(i.design.build(1_000_000).unwrap().problem);
        let o = go(&Tension, &i, |v| {
            v.set("most", 0.2);
            v.set("detail", 0.0);
        })
        .unwrap();
        assert!((o.value("Smallest section").unwrap() / 1e-4 - 1.0).abs() < 0.05);
        let broke = o
            .value("Predicted break: load")
            .expect("it reaches the break strain");
        // Above yield of the waist, below its limit with full hardening and constraint.
        assert!(broke > 250e6 * 1e-4 && broke < 800e6 * 1e-4, "{broke}");
        let v = o.view.unwrap();
        let plastic = &v
            .layers
            .iter()
            .find(|l| l.name == "Plastic strain")
            .unwrap()
            .values;
        let at = (0..plastic.len())
            .max_by(|a, b| plastic[*a].total_cmp(&plastic[*b]))
            .unwrap();
        assert!((v.model.points[at][0] - 0.05).abs() < 0.01);
    }

    #[test]
    fn block_in_compression_with_and_without_friction() {
        let i = block([0.04, 0.04, 0.04], 16);
        let run = |mu: f64| {
            go(&Compression, &i, |v| {
                v.set("axis", 1.0);
                v.set("friction", mu);
                v.set("detail", 0.0);
                v.set("most", 0.03);
            })
            .unwrap()
        };
        let free = run(0.0);
        let stiff = 200e9 * 0.04;
        let got = free.value("Stiffness").unwrap();
        // The platen springs are part of the movement.
        assert!((got / stiff - 1.0).abs() < 0.06, "{got} {stiff}");
        let rough = run(0.5);
        let (a, b) = (
            free.value("Highest load").unwrap(),
            rough.value("Highest load").unwrap(),
        );
        assert!(b > 1.02 * a && b < 1.5 * a, "{a} {b}");
        let h = i.design.material.hardening.clone().unwrap();
        let want = h.flow(0.028) * 0.0016;
        assert!((a / want - 1.0).abs() < 0.06, "{a} {want}");
    }

    #[test]
    fn slender_column_reports_its_buckling_load() {
        let (l, w) = (0.4, 0.02);
        let i = block([l, w, w], 80);
        let o = go(&Compression, &i, |v| {
            v.set("most", 0.002);
            v.set("detail", 0.0);
        })
        .unwrap();
        // Both ends stuck: 4 pi^2 E I / L^2.
        let want = 4.0 * std::f64::consts::PI.powi(2) * 200e9 * w.powi(4) / 12.0 / (l * l);
        let got = o.value("Buckling load").unwrap();
        assert!((got / want - 1.0).abs() < 0.04, "{got} {want}");
    }

    #[test]
    fn meeting_faces_are_noticed() {
        use topo_solver::tet::mesh::fill;
        // Two plates joined at one end: a slot between them.
        let f = |x: [f64; 3]| {
            let b = x[0]
                .min(1.0 - x[0])
                .min(x[1])
                .min(1.0 - x[1])
                .min(x[2])
                .min(0.3 - x[2]);
            let slot = (x[0] - 0.2).min(0.2 - (x[1] - 0.5).abs());
            b.min(-slot)
        };
        let m = Model::new(&fill([0.0; 3], [1.0, 1.0, 0.3], 0.1, &f));
        let mut u = vec![0.0; m.dofs()];
        assert!(!self_contact(&m, &u));
        for (i, p) in m.points.iter().enumerate() {
            if p[1] > 0.5 {
                u[3 * i + 1] = -0.39 * p[0];
            }
        }
        assert!(self_contact(&m, &u));
    }
}
