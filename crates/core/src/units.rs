use serde::{Deserialize, Serialize};

/// Display units. Everything is stored in SI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Units {
    SiMm,
    SiM,
    Imperial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quantity {
    Length,
    Force,
    Stress,
    Torque,
    Energy,
    Mass,
    Area,
    Stiffness,
    Speed,
    Acceleration,
    Time,
    /// Shown in percent.
    Strain,
    /// J/m^2
    Toughness,
    Rpm,
    Cycles,
    Number,
}

impl Units {
    pub const ALL: [Units; 3] = [Units::SiMm, Units::SiM, Units::Imperial];

    pub fn name(self) -> &'static str {
        match self {
            Units::SiMm => "SI-mm (mm, N, MPa)",
            Units::SiM => "SI-m (m, kN, GPa)",
            Units::Imperial => "Imperial (in, lbf, ksi)",
        }
    }

    /// Unit label, and how many SI units one of it is.
    pub fn unit(self, q: Quantity) -> (&'static str, f64) {
        const IN: f64 = 0.0254;
        const LBF: f64 = 4.4482216152605;
        use Quantity::*;
        match (self, q) {
            (_, Strain) => ("%", 0.01),
            (_, Rpm) => ("rpm", 1.0),
            (_, Cycles) => ("cycles", 1.0),
            (_, Number) => ("", 1.0),
            (_, Time) => ("ms", 1e-3),
            (Units::SiMm, Area) => ("mm2", 1e-6),
            (Units::SiMm, Stiffness) => ("N/mm", 1e3),
            (Units::SiM, Area) => ("m2", 1.0),
            (Units::SiM, Stiffness) => ("kN/m", 1e3),
            (Units::Imperial, Area) => ("in2", IN * IN),
            (Units::Imperial, Stiffness) => ("lbf/in", LBF / IN),
            (Units::SiMm | Units::SiM, Speed) => ("m/s", 1.0),
            (Units::Imperial, Speed) => ("ft/s", 0.3048),
            (Units::SiMm | Units::SiM, Acceleration) => ("m/s2", 1.0),
            (Units::Imperial, Acceleration) => ("ft/s2", 0.3048),
            (Units::SiMm | Units::SiM, Toughness) => ("kJ/m2", 1e3),
            (Units::Imperial, Toughness) => ("ft lbf/in2", 1.3558179483314 / (IN * IN)),
            (Units::SiMm, Length) => ("mm", 1e-3),
            (Units::SiMm, Force) => ("N", 1.0),
            (Units::SiMm, Stress) => ("MPa", 1e6),
            (Units::SiMm, Torque) => ("N mm", 1e-3),
            (Units::SiMm, Energy) => ("mJ", 1e-3),
            (Units::SiMm, Mass) => ("g", 1e-3),
            (Units::SiM, Length) => ("m", 1.0),
            (Units::SiM, Force) => ("kN", 1e3),
            (Units::SiM, Stress) => ("GPa", 1e9),
            (Units::SiM, Torque) => ("kN m", 1e3),
            (Units::SiM, Energy) => ("kJ", 1e3),
            (Units::SiM, Mass) => ("kg", 1.0),
            (Units::Imperial, Length) => ("in", IN),
            (Units::Imperial, Force) => ("lbf", LBF),
            (Units::Imperial, Stress) => ("ksi", 1000.0 * LBF / (IN * IN)),
            (Units::Imperial, Torque) => ("lbf in", LBF * IN),
            (Units::Imperial, Energy) => ("in lbf", LBF * IN),
            (Units::Imperial, Mass) => ("lb", 0.45359237),
        }
    }

    pub fn show(self, q: Quantity, si: f64) -> f64 {
        si / self.unit(q).1
    }
    pub fn to_si(self, q: Quantity, shown: f64) -> f64 {
        shown * self.unit(q).1
    }
    pub fn text(self, q: Quantity, si: f64) -> String {
        let v = self.show(q, si);
        let a = v.abs();
        let n = if a != 0.0 && !(1e-3..1e5).contains(&a) {
            format!("{v:.3e}")
        } else if a >= 100.0 {
            format!("{v:.1}")
        } else {
            format!("{v:.3}")
        };
        let unit = self.unit(q).0;
        if unit.is_empty() {
            n
        } else {
            format!("{n} {unit}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_conversions() {
        let i = Units::Imperial;
        assert!((i.show(Quantity::Stress, 6.894757293168e6) - 1.0).abs() < 1e-9);
        assert!((i.show(Quantity::Force, 4.4482216152605) - 1.0).abs() < 1e-12);
        assert_eq!(Units::SiMm.show(Quantity::Stress, 250e6), 250.0);
        assert_eq!(Units::SiM.text(Quantity::Force, 2500.0), "2.500 kN");
    }

    #[test]
    fn round_trip() {
        use Quantity::*;
        for u in Units::ALL {
            for q in [
                Length,
                Force,
                Stress,
                Torque,
                Energy,
                Mass,
                Area,
                Stiffness,
                Speed,
                Acceleration,
                Time,
                Strain,
                Toughness,
                Rpm,
                Cycles,
                Number,
            ] {
                assert!((u.to_si(q, u.show(q, 3.7)) - 3.7).abs() < 1e-12);
            }
        }
    }
}
