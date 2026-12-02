use serde::{Deserialize, Serialize};

/// One property in SI units, with where it came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prop {
    pub value: f64,
    pub source: String,
    /// Degrees Celsius.
    pub temperature: f64,
}

/// Flow stress `a + b * (plastic strain)^n`, Pa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hardening {
    pub a: f64,
    pub b: f64,
    pub n: f64,
    pub source: String,
    pub temperature: f64,
}

impl Hardening {
    pub fn flow(&self, plastic: f64) -> f64 {
        self.a + self.b * plastic.max(0.0).powf(self.n)
    }
    pub fn slope(&self, plastic: f64) -> f64 {
        // The power law starts vertical; a tiny shift keeps the slope finite.
        self.b * self.n * (plastic.max(0.0) + 1e-6).powf(self.n - 1.0)
    }
}

/// Flow stress grows by `1 + c ln(rate / reference)` above the reference rate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rate {
    pub c: f64,
    /// 1/s
    pub reference: f64,
    pub source: String,
    pub temperature: f64,
}

/// Stress amplitude `strength * (2 N)^exponent` for fully reversed loading, Pa.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Basquin {
    pub strength: f64,
    pub exponent: f64,
    pub source: String,
    pub temperature: f64,
}

/// Crack growth per cycle `c * dK^m`: metres, with dK in MPa sqrt(m).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Paris {
    pub c: f64,
    pub m: f64,
    pub source: String,
    pub temperature: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    /// Pa
    pub youngs: Prop,
    pub poisson: Prop,
    /// kg/m^3
    pub density: Prop,
    /// Pa. Missing means results that need it are switched off.
    #[serde(default)]
    pub yield_strength: Option<Prop>,
    /// Pa
    #[serde(default)]
    pub ultimate: Option<Prop>,
    /// Pa, when it differs from tension.
    #[serde(default)]
    pub compressive_yield: Option<Prop>,
    /// Strain at break in a tension test.
    #[serde(default)]
    pub elongation: Option<Prop>,
    #[serde(default)]
    pub hardening: Option<Hardening>,
    #[serde(default)]
    pub rate: Option<Rate>,
    #[serde(default)]
    pub basquin: Option<Basquin>,
    /// Plane-strain fracture toughness, Pa sqrt(m).
    #[serde(default)]
    pub toughness: Option<Prop>,
    #[serde(default)]
    pub paris: Option<Paris>,
    #[serde(default)]
    pub warning: Option<String>,
}

impl Material {
    /// Plastic flow: the measured curve, or perfectly plastic at the yield strength.
    pub fn flow(&self) -> Option<Hardening> {
        if let Some(h) = &self.hardening {
            return Some(h.clone());
        }
        let y = self.yield_strength.as_ref()?;
        Some(Hardening {
            a: y.value,
            b: 0.0,
            n: 1.0,
            source: format!(
                "No hardening data; constant at the yield strength ({})",
                y.source
            ),
            temperature: y.temperature,
        })
    }

    /// Energy to open a crack, J/m^2, from toughness: `K^2 (1 - nu^2) / E`.
    pub fn fracture_energy(&self) -> Option<f64> {
        let k = self.toughness.as_ref()?.value;
        let nu = self.poisson.value;
        Some(k * k * (1.0 - nu * nu) / self.youngs.value)
    }
}

/// Built-in materials. Each is a plain data file.
pub fn library() -> Vec<Material> {
    [
        include_str!("../materials/structural-steel.json"),
        include_str!("../materials/aluminium-6061-t6.json"),
        include_str!("../materials/ti-6al-4v.json"),
        include_str!("../materials/pla.json"),
        include_str!("../materials/cortical-bone.json"),
    ]
    .iter()
    .map(|s| serde_json::from_str(s).expect("built-in material file is valid"))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_is_complete_and_plausible() {
        let l = library();
        assert_eq!(l.len(), 5);
        for m in &l {
            assert!(m.youngs.value > 1e8 && m.youngs.value < 1e12, "{}", m.name);
            assert!(m.poisson.value > 0.0 && m.poisson.value < 0.5);
            assert!(m.density.value > 500.0 && m.density.value < 20_000.0);
            assert!(!m.youngs.source.is_empty() && !m.density.source.is_empty());
        }
        for name in ["PLA", "Cortical bone"] {
            let m = l.iter().find(|m| m.name.starts_with(name)).unwrap();
            assert!(m.warning.is_some());
        }
    }

    #[test]
    fn every_optional_value_names_its_source_and_is_plausible() {
        for m in library() {
            for p in [
                &m.yield_strength,
                &m.ultimate,
                &m.compressive_yield,
                &m.elongation,
                &m.toughness,
            ]
            .into_iter()
            .flatten()
            {
                assert!(p.source.len() > 10, "{}", m.name);
            }
            if let Some(h) = &m.hardening {
                assert!(h.source.len() > 10 && h.n > 0.0 && h.n < 1.0);
                let y = m.yield_strength.as_ref().unwrap().value;
                // A fit over large strains may start off the nominal yield, but not far.
                assert!((h.a / y - 1.0).abs() < 0.25, "{} {}", m.name, h.a / y);
            }
            if let Some(b) = &m.basquin {
                assert!(b.exponent < -0.04 && b.exponent > -0.2 && b.source.len() > 10);
            }
            if let Some(p) = &m.paris {
                assert!(p.m > 2.0 && p.m < 5.0 && p.source.len() > 10);
            }
            if let Some(k) = &m.toughness {
                assert!(k.value > 1e5 && k.value < 3e8, "{}", m.name);
            }
        }
    }

    #[test]
    fn flow_curve_and_fracture_energy() {
        let steel = &library()[0];
        let h = steel.flow().unwrap();
        assert_eq!(h.flow(0.0), h.a);
        let d = (h.flow(0.0501) - h.flow(0.0499)) / 2e-4;
        assert!((h.slope(0.05) / d - 1.0).abs() < 1e-3);
        let al = &library()[1];
        let g = al.fracture_energy().unwrap();
        // 29 MPa sqrt(m) and 68.9 GPa: about 10.9 kJ/m^2.
        assert!((g - 10.88e3).abs() < 50.0, "{g}");
        // No yield strength, no flow curve: nothing is made up.
        let mut pla = library().remove(3);
        assert!(pla.flow().is_none() && pla.fracture_energy().is_none());
        pla.yield_strength = steel.yield_strength.clone();
        assert_eq!(pla.flow().unwrap().b, 0.0);
    }
}
