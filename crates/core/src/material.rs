use serde::{Deserialize, Serialize};

/// One property in SI units, with where it came from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prop {
    pub value: f64,
    pub source: String,
    /// Degrees Celsius.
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
    #[serde(default)]
    pub warning: Option<String>,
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
}
