//! Bringing an STL or OBJ part into the design.
use crate::{App, Level};
use eframe::egui::{self, RichText};
use std::path::Path;
use topo_core::design::{Role, Solid};
use topo_core::mesh::{self, Check, Part, Tri};
use topo_core::Quantity;

/// File units, with their size in metres. Most STL files are in millimetres.
pub const UNITS: [(&str, f64); 4] = [("mm", 1e-3), ("cm", 1e-2), ("m", 1.0), ("inch", 0.0254)];

pub struct Importing {
    pub name: String,
    pub tris: Vec<Tri>,
    pub check: Check,
    pub unit: usize,
    /// Make the design box the part's size, with the part in its corner.
    pub fit: bool,
    /// Remove the drawn shapes and earlier parts.
    pub replace: bool,
    pub role: Role,
}

impl Importing {
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let file = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let tris = mesh::read(&bytes, &file).map_err(|e| e.to_string())?;
        let name = path
            .file_stem()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "part".into());
        Ok(Self {
            check: mesh::check(&tris),
            name,
            tris,
            unit: 0,
            fit: true,
            replace: true,
            role: Role::Design,
        })
    }

    /// The part in metres, placed in a box of `size` (or a fitted box), with that box.
    pub fn placed(&self, size: [f64; 3]) -> Result<(Part, [f64; 3]), String> {
        let k = UNITS[self.unit].1;
        let (lo, hi) = mesh::bounds(&self.tris);
        let part_size = [0, 1, 2].map(|a| (hi[a] - lo[a]) * k);
        if part_size.iter().any(|v| *v <= 0.0 || !v.is_finite()) {
            return Err("The part is flat: it has no thickness in one direction.".into());
        }
        let raw = Part::new(self.name.clone(), self.tris.clone());
        if self.fit {
            let d = [0, 1, 2].map(|a| -lo[a] * k);
            return Ok((raw.moved(k, d), part_size));
        }
        // Centred in the current box.
        let d = [0, 1, 2].map(|a| (size[a] - part_size[a]) / 2.0 - lo[a] * k);
        Ok((raw.moved(k, d), size))
    }
}

impl App {
    pub(crate) fn import_part(&mut self) {
        let pick = rfd::FileDialog::new()
            .add_filter("3D part", &["stl", "obj"])
            .pick_file();
        let Some(p) = pick else { return };
        match Importing::from_file(&p) {
            Ok(i) => self.importing = Some(i),
            Err(e) => self.say(Level::Bad, e),
        }
    }

    /// The import choices, until the part is added or the import is cancelled.
    pub(crate) fn import_window(&mut self, ctx: &egui::Context) {
        let Some(mut imp) = self.importing.take() else {
            return;
        };
        let u = self.doc.design.units;
        let mut done = None;
        egui::Window::new("Import part")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let head = crate::theme::color(&self.theme().heading);
                ui.label(RichText::new(&imp.name).strong().color(head));
                let c = &imp.check;
                ui.label(format!(
                    "{} triangles, {}",
                    c.triangles,
                    if c.closed() {
                        "closed surface"
                    } else {
                        "surface with gaps"
                    }
                ));
                ui.horizontal(|ui| {
                    ui.label("File units");
                    for (i, (name, _)) in UNITS.iter().enumerate() {
                        ui.selectable_value(&mut imp.unit, i, *name);
                    }
                });
                let k = UNITS[imp.unit].1;
                let size: Vec<String> = c
                    .size
                    .iter()
                    .map(|v| u.text(Quantity::Length, v * k))
                    .collect();
                ui.label(format!("Size {}", size.join(" x ")));
                let cc = c.volume * k * k * k * 1e6;
                ui.label(format!("Volume {cc:.3} cm3"));
                ui.horizontal(|ui| {
                    ui.label("Use as");
                    ui.selectable_value(&mut imp.role, Role::Design, "Solid");
                    ui.selectable_value(&mut imp.role, Role::Keep, "Must stay");
                    ui.selectable_value(&mut imp.role, Role::Hole, "Hole");
                });
                ui.checkbox(&mut imp.fit, "Make the design box the part's size");
                ui.checkbox(&mut imp.replace, "Replace the drawn shapes");
                for w in c.warnings() {
                    ui.label(
                        RichText::new(w)
                            .small()
                            .color(crate::theme::color(&self.theme().warning)),
                    );
                }
                ui.horizontal(|ui| {
                    if ui.button("Add part").clicked() {
                        done = Some(true);
                    }
                    if ui.button("Cancel").clicked() {
                        done = Some(false);
                    }
                });
            });
        match done {
            None => self.importing = Some(imp),
            Some(false) => {}
            Some(true) => self.add_part(&imp),
        }
    }

    pub(crate) fn add_part(&mut self, imp: &Importing) {
        let d = &mut self.doc.design;
        match imp.placed(d.size) {
            Err(e) => self.say(Level::Bad, e),
            Ok((part, size)) => {
                let big = (0..3).any(|a| size[a] > d.size[a] * 1.0001) && !imp.fit;
                d.size = size;
                d.two_d = false;
                if imp.replace {
                    d.shapes.clear();
                    d.solids.clear();
                }
                d.solids.push(Solid {
                    part,
                    role: imp.role,
                    from_model: false,
                });
                if d.name == "Untitled" || imp.replace {
                    d.name = imp.name.clone();
                }
                let n = d.solids.len() - 1;
                self.sketch.selected = Some(crate::sketch::Pick::Solid(n));
                self.say(
                    Level::Good,
                    format!(
                        "Added {} ({} triangles). Place supports and loads in the Sketch tab; they reach through the whole depth.",
                        imp.name, imp.check.triangles
                    ),
                );
                if big {
                    self.say(
                        Level::Warn,
                        "The part is bigger than the design box and sticks out of it.",
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube_mm() -> Importing {
        // A 20 x 10 x 5 mm block whose corner is not at the origin.
        let lo = [5.0, -3.0, 100.0];
        let hi = [25.0, 7.0, 105.0];
        let p = |i: usize| [0, 1, 2].map(|a| if i >> a & 1 == 1 { hi[a] } else { lo[a] });
        let quads = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let tris: Vec<Tri> = quads
            .iter()
            .flat_map(|q| [[p(q[0]), p(q[1]), p(q[2])], [p(q[0]), p(q[2]), p(q[3])]])
            .collect();
        Importing {
            name: "block".into(),
            check: mesh::check(&tris),
            tris,
            unit: 0,
            fit: true,
            replace: true,
            role: Role::Design,
        }
    }

    #[test]
    fn fitted_part_sits_in_the_corner_in_metres() {
        let (part, size) = cube_mm().placed([1.0; 3]).unwrap();
        assert!((size[0] - 0.020).abs() < 1e-12 && (size[2] - 0.005).abs() < 1e-12);
        let (lo, hi) = mesh::bounds(part.triangles());
        assert!(lo.iter().all(|v| v.abs() < 1e-12));
        assert!((hi[1] - 0.010).abs() < 1e-12);
    }

    #[test]
    fn unfitted_part_is_centred_and_inches_scale() {
        let mut i = cube_mm();
        i.fit = false;
        i.unit = 3;
        let (part, size) = i.placed([1.0, 1.0, 1.0]).unwrap();
        assert_eq!(size, [1.0; 3]);
        let (lo, hi) = mesh::bounds(part.triangles());
        for a in 0..3 {
            assert!(((lo[a] + hi[a]) / 2.0 - 0.5).abs() < 1e-9);
        }
        assert!((hi[0] - lo[0] - 20.0 * 0.0254).abs() < 1e-9);
    }

    #[test]
    fn imported_block_fills_the_design_box() {
        let (part, size) = cube_mm().placed([1.0; 3]).unwrap();
        let mut d = topo_core::Design::empty();
        d.size = size;
        d.cells = 20;
        d.solids.push(Solid {
            part,
            role: Role::Design,
            from_model: false,
        });
        let g = d.grid().unwrap();
        let cells = d.voxels(&g);
        assert!(cells.iter().all(|c| *c == topo_core::Cell::Design));
        assert!(d.depth_at([0.01, 0.005, 0.0025]) > 0.0);
    }
}
