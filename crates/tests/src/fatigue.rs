//! High-cycle fatigue: Basquin with Goodman's mean-stress correction and a surface factor.
use crate::rig::{layers, ramp, still, support_bodies, view};
use crate::{choice, number, Ctl, Curve, Input, Kind, Layer, Outcome, Param, Test, Values};
use topo_core::material::Basquin;
use topo_core::{Design, Quantity};
use topo_solver::recover::{principals, von_mises};
use topo_solver::tet::shape::{verify, BUDGET};

/// Cycles to failure from a highest stress and the lowest-over-highest ratio of the load.
/// `None` when the mean stress alone passes the ultimate strength.
pub fn life(peak: f64, ratio: f64, b: &Basquin, ultimate: f64, surface: f64) -> Option<f64> {
    let (amplitude, mean) = split(peak, ratio);
    let left = 1.0 - mean.max(0.0) / ultimate;
    if left <= 0.0 {
        return None;
    }
    let reversed = amplitude / left;
    if reversed <= 0.0 {
        return Some(f64::INFINITY);
    }
    Some(0.5 * (reversed / (surface * b.strength)).powf(1.0 / b.exponent))
}

fn split(peak: f64, ratio: f64) -> (f64, f64) {
    (
        0.5 * (peak * (1.0 - ratio)).abs(),
        0.5 * peak * (1.0 + ratio),
    )
}

/// Goodman safety factor on the load for a wanted life.
pub fn factor(peak: f64, ratio: f64, b: &Basquin, ultimate: f64, surface: f64, cycles: f64) -> f64 {
    let (amplitude, mean) = split(peak, ratio);
    let allowed = surface * b.strength * (2.0 * cycles).powf(b.exponent);
    1.0 / (amplitude / allowed + mean.max(0.0) / ultimate).max(1e-300)
}

pub struct Fatigue;

impl Test for Fatigue {
    fn id(&self) -> &'static str {
        "fatigue"
    }
    fn name(&self) -> &'static str {
        "Fatigue"
    }
    fn hint(&self) -> &'static str {
        "Repeat the design's loads: life, safety factor and the points that crack first"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let cases: Vec<&str> = design.cases.iter().map(|c| c.name.as_str()).collect();
        vec![
            choice("case", "Load case", &cases, 0, ""),
            Param {
                key: "ratio",
                label: "Lowest / highest load",
                kind: Kind::Number(Quantity::Number, -1.0),
                default: -1.0,
                hint: "-1 swings both ways, 0 pulls and releases",
            },
            number("cycles", "Wanted life", Quantity::Cycles, 1e6, ""),
            Param {
                key: "surface",
                label: "Surface factor",
                kind: Kind::Number(Quantity::Number, 0.05),
                default: 1.0,
                hint: "1 is polished like the test bars. Rough or printed surfaces are lower",
            },
        ]
    }
    fn missing(&self, d: &Design) -> Option<String> {
        let m = &d.material;
        if m.basquin.is_none() {
            return Some(
                "This material has no fatigue data. Add it under Values and sources.".into(),
            );
        }
        if m.ultimate.is_none() {
            return Some("This material has no ultimate strength.".into());
        }
        if d.supports.is_empty() || d.loads.is_empty() {
            return Some("Add supports and loads first.".into());
        }
        None
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let m = input.material();
        let (b, su) = (
            m.basquin.clone().ok_or("No fatigue data.")?,
            m.ultimate.as_ref().ok_or("No ultimate strength.")?.value,
        );
        let surface = v.get("surface").clamp(0.05, 1.0);
        let ratio = v.get("ratio").clamp(-1.0, 1.0);
        let cycles = v.get("cycles").max(1.0);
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
        // Size by von Mises, sign by the larger principal stress.
        let signed: Vec<f64> = case
            .stress
            .iter()
            .map(|s| {
                let [hi, _, lo] = principals(s);
                von_mises(s) * if hi >= -lo { 1.0 } else { -1.0 }
            })
            .collect();
        let lives: Vec<f64> = signed
            .iter()
            .map(|s| life(*s, ratio, &b, su, surface).unwrap_or(0.0))
            .collect();
        let factors: Vec<f64> = signed
            .iter()
            .map(|s| factor(*s, ratio, &b, su, surface, cycles))
            .collect();
        let model = &r.part.model;
        let mut order: Vec<usize> = (0..lives.len()).collect();
        order.sort_by(|a, b| factors[*a].total_cmp(&factors[*b]));
        // The worst places, each well away from the ones before it.
        let mut places: Vec<usize> = vec![];
        let apart = 4.0 * model.spacing;
        for n in order {
            let p = model.points[n];
            if places.iter().all(|q| {
                let q = model.points[*q];
                (0..3).map(|a| (p[a] - q[a]).powi(2)).sum::<f64>() > apart * apart
            }) {
                places.push(n);
            }
            if places.len() == 5 {
                break;
            }
        }
        let mut o = Outcome::new("Fatigue");
        let worst = places[0];
        if lives[worst] > 1e12 {
            o.text("Life", "over 1e12 cycles", "beyond what the data can say");
        } else {
            o.row("Life", lives[worst], Quantity::Cycles, "at the worst point");
        }
        o.row(
            "Safety factor",
            factors[worst],
            Quantity::Number,
            format!("on the load, for {cycles:.0} cycles (Goodman)"),
        );
        let (amp, mean) = split(signed[worst], ratio);
        o.row("Stress amplitude", amp, Quantity::Stress, "worst point");
        o.row("Mean stress", mean, Quantity::Stress, "worst point");
        for (i, n) in places.iter().enumerate() {
            let p = model.points[*n].map(|x| format!("{:.1}", x * 1e3));
            o.text(
                format!("Point {}", i + 1),
                format!("{:.2} at {}, {}, {} mm", factors[*n], p[0], p[1], p[2]),
                "safety factor",
            );
        }
        let top = case.peak;
        if let Some(y) = &m.yield_strength {
            if top > y.value {
                o.warnings.push("Some points yield. High-cycle fatigue does not cover that: the life is outside its range there.".into());
            }
        } else {
            o.warnings
                .push("No yield strength: the app cannot tell whether points yield.".into());
        }
        if lives[worst] < 1e3 {
            o.warnings.push(
                "A life under 1000 cycles is outside the range of the stress-life method.".into(),
            );
        }
        if let Some(p) = r.peak_place(c) {
            o.warnings.push(format!(
                "The highest stress is {p} and depends on the mesh, and the life with it."
            ));
        }
        let mut curve = Curve::new(
            "Stress and life",
            ("Cycles", Quantity::Cycles),
            ("Stress amplitude", Quantity::Stress),
        );
        curve.log = [true, true];
        let line = |k: f64| -> Vec<[f64; 2]> {
            (0..=40)
                .map(|i| {
                    let n = 10f64.powf(3.0 + 6.0 * i as f64 / 40.0);
                    [n, k * b.strength * (2.0 * n).powf(b.exponent)]
                })
                .collect()
        };
        curve
            .lines
            .push(("Material, fully reversed".into(), line(1.0)));
        if surface < 1.0 {
            curve
                .lines
                .push(("With the surface factor".into(), line(surface)));
        }
        let left = 1.0 - mean.max(0.0) / su;
        if left > 0.0 && lives[worst].is_finite() && lives[worst] > 0.0 {
            curve
                .marks
                .push(("Worst point".into(), [lives[worst], amp / left]));
        }
        o.curves.push(curve);
        o.assumptions = vec![
            "Stress-life method for elastic stress; constant load cycle; no notch factor beyond the computed stress.".into(),
            "Mean stress by Goodman; compression gets no benefit.".into(),
            format!("Fatigue data: {}", b.source),
        ];
        let mut l = layers(&case.stress, None);
        l.insert(
            0,
            Layer {
                name: "Fatigue safety".into(),
                quantity: Quantity::Number,
                values: factors.iter().map(|f| f.min(10.0)).collect(),
                signed: false,
            },
        );
        let mut w = view(
            &r.part.mesh,
            std::sync::Arc::new(model.clone()),
            case.displacement.clone(),
            l,
        );
        let bodies = support_bodies(
            model,
            &r.part.supports,
            &crate::statics::names(&input.design),
        );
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

    fn data() -> Basquin {
        Basquin {
            strength: 1000e6,
            exponent: -0.1,
            source: String::new(),
            temperature: 20.0,
        }
    }

    #[test]
    fn life_by_hand() {
        let b = data();
        // Fully reversed at the stress Basquin gives for a million cycles.
        let s = 1000e6 * 2e6f64.powf(-0.1);
        assert!((life(s, -1.0, &b, 500e6, 1.0).unwrap() / 1e6 - 1.0).abs() < 1e-9);
        assert!((factor(s, -1.0, &b, 500e6, 1.0, 1e6) - 1.0).abs() < 1e-9);
        // Pull and release: amplitude and mean are both half.
        let p = 200e6;
        let eq = 100e6 / (1.0 - 100.0 / 500.0);
        let n = 0.5 * (eq / 1000e6f64).powf(-10.0);
        assert!((life(p, 0.0, &b, 500e6, 1.0).unwrap() / n - 1.0).abs() < 1e-9);
        // A rough surface lowers life; compression in the mean gives no benefit.
        assert!(life(p, 0.0, &b, 500e6, 0.8).unwrap() < n);
        let c = life(-p, 0.0, &b, 500e6, 1.0).unwrap();
        assert!((c / (0.5 * (100e6 / 1000e6f64).powf(-10.0)) - 1.0).abs() < 1e-9);
        // Steady load never tires; mean above ultimate fails at once.
        assert_eq!(life(p, 1.0, &b, 500e6, 1.0), Some(f64::INFINITY));
        assert_eq!(life(1200e6, 0.9, &b, 500e6, 1.0), None);
    }

    #[test]
    fn bar_in_tension_agrees_with_the_formula() {
        let mut i = block([0.1, 0.02, 0.02], 25);
        i.design.material.basquin = Some(data());
        i.design.material.poisson.value = 0.0;
        let mut p = (*i.problem).clone();
        p.nu = 0.0;
        i.problem = std::sync::Arc::new(p);
        let f = 60_000.0; // 150 MPa
        i.design.loads[0].kind = topo_core::design::LoadKind::Force([f, 0.0, 0.0]);
        let o = go(&Fatigue, &i, |v| v.set("ratio", 0.0)).unwrap();
        let want = life(150e6, 0.0, &data(), 400e6, 1.0).unwrap();
        let got = o.value("Life").unwrap();
        assert!((got / want).ln().abs() < 0.3, "{got} {want}");
        assert!((o.value("Stress amplitude").unwrap() / 75e6 - 1.0).abs() < 0.03);
        // A safety factor does not grow with the load: the ramp shows it as it is.
        let v = o.view.as_ref().unwrap();
        assert_eq!(v.timeline, crate::Timeline::Ramp);
        assert!(!v.linear_layer);
    }
}
