//! The editable project, and how it becomes a solver problem.
use crate::material::{library, Material};
use crate::problem::{Cell, LoadCase, Problem, ProblemError, Spin};
use crate::{Grid, Units};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const FILE_VERSION: u32 = 3;
/// About 1 kB of graphics memory per cell was measured in stage 1.
pub const BYTES_PER_CELL: u64 = 1100;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Geometry {
    Rect { min: [f64; 2], max: [f64; 2] },
    Circle { center: [f64; 2], radius: f64 },
    Polygon { points: Vec<[f64; 2]> },
    Stroke { points: Vec<[f64; 2]>, width: f64 },
}

impl Geometry {
    pub fn contains(&self, p: [f64; 2]) -> bool {
        match self {
            Geometry::Rect { min, max } => {
                let lo = |a: usize| min[a].min(max[a]);
                let hi = |a: usize| min[a].max(max[a]);
                (0..2).all(|a| p[a] >= lo(a) && p[a] <= hi(a))
            }
            Geometry::Circle { center, radius } => {
                (p[0] - center[0]).hypot(p[1] - center[1]) <= *radius
            }
            Geometry::Polygon { points } => {
                let mut inside = false;
                for (i, a) in points.iter().enumerate() {
                    let b = points[(i + 1) % points.len()];
                    if (a[1] > p[1]) != (b[1] > p[1])
                        && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
                    {
                        inside = !inside;
                    }
                }
                inside
            }
            Geometry::Stroke { points, width } => {
                let near = |a: [f64; 2], b: [f64; 2]| {
                    let d = [b[0] - a[0], b[1] - a[1]];
                    let l = d[0] * d[0] + d[1] * d[1];
                    let t = if l > 0.0 {
                        (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    (p[0] - a[0] - t * d[0]).hypot(p[1] - a[1] - t * d[1]) <= width / 2.0
                };
                match points.len() {
                    0 => false,
                    1 => near(points[0], points[0]),
                    _ => points.windows(2).any(|w| near(w[0], w[1])),
                }
            }
        }
    }

    /// Distance to the outline, positive inside.
    pub fn depth_at(&self, p: [f64; 2]) -> f64 {
        let to_segment = |a: [f64; 2], b: [f64; 2]| {
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = d[0] * d[0] + d[1] * d[1];
            let t = if l > 0.0 {
                (((p[0] - a[0]) * d[0] + (p[1] - a[1]) * d[1]) / l).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (p[0] - a[0] - t * d[0]).hypot(p[1] - a[1] - t * d[1])
        };
        match self {
            Geometry::Rect { min, max } => (0..2)
                .map(|a| (p[a] - min[a].min(max[a])).min(min[a].max(max[a]) - p[a]))
                .fold(f64::INFINITY, f64::min),
            Geometry::Circle { center, radius } => {
                radius - (p[0] - center[0]).hypot(p[1] - center[1])
            }
            Geometry::Polygon { points } => {
                let d = (0..points.len())
                    .map(|i| to_segment(points[i], points[(i + 1) % points.len()]))
                    .fold(f64::INFINITY, f64::min);
                if self.contains(p) {
                    d
                } else {
                    -d
                }
            }
            Geometry::Stroke { points, width } => {
                let d = match points.len() {
                    0 => f64::INFINITY,
                    1 => to_segment(points[0], points[0]),
                    _ => points
                        .windows(2)
                        .map(|w| to_segment(w[0], w[1]))
                        .fold(f64::INFINITY, f64::min),
                };
                width / 2.0 - d
            }
        }
    }

    pub fn translate(&mut self, d: [f64; 2]) {
        let mv = |p: &mut [f64; 2]| {
            p[0] += d[0];
            p[1] += d[1];
        };
        match self {
            Geometry::Rect { min, max } => {
                mv(min);
                mv(max);
            }
            Geometry::Circle { center, .. } => mv(center),
            Geometry::Polygon { points } | Geometry::Stroke { points, .. } => {
                points.iter_mut().for_each(mv)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    Design,
    Keep,
    Hole,
}

/// Shapes apply in list order; a later one wins where they overlap.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape {
    pub geometry: Geometry,
    pub role: Role,
    /// Depth range in metres; the full depth when absent.
    pub z: Option<[f64; 2]>,
}

/// An imported solid (STL or OBJ), placed in the design box. Applied after the drawn shapes,
/// in list order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Solid {
    pub part: crate::mesh::Part,
    pub role: Role,
    /// Made by the parametric model rather than imported; rebuilt whenever the model changes.
    #[serde(default)]
    pub from_model: bool,
}

/// Box in metres. A box thinner than a cell picks the nearest layer of points.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

/// How a support holds. A roller holds only the direction into the face it sits on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SupportKind {
    #[default]
    Fixed,
    Roller,
    /// Holds like `Fixed`: a point cannot turn in this model anyway.
    Pin,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Support {
    pub name: String,
    pub region: Region,
    pub fix: [bool; 3],
    #[serde(default)]
    pub kind: SupportKind,
    /// On an imported part: the smooth face around a picked point instead of the box.
    #[serde(default)]
    pub faces: Option<Faces>,
    /// Places picked in the 3D view. When there are any they replace `faces` and `region`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<Place>,
}

/// One place a support or load acts on, picked in the 3D view: a face of a part, a picked
/// edge, a flat patch of a drawn part, or a small box (around a picked point).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Place {
    Faces(Faces),
    Region(Region),
    /// The points within about half a cell of the segment from `a` to `b`.
    Edge {
        a: [f64; 3],
        b: [f64; 3],
    },
    /// The points inside `region` within about half a cell of the plane through `point`.
    Plane {
        region: Region,
        point: [f64; 3],
        normal: [f64; 3],
    },
}

impl Place {
    /// Every number in it, to check they are usable.
    pub fn numbers(&self) -> Vec<f64> {
        match self {
            Place::Faces(f) => vec![f.seed[0], f.seed[1], f.seed[2], f.angle, f.spread],
            Place::Region(r) => r.min.iter().chain(&r.max).copied().collect(),
            Place::Edge { a, b } => a.iter().chain(b).copied().collect(),
            Place::Plane {
                region,
                point,
                normal,
            } => region
                .min
                .iter()
                .chain(&region.max)
                .chain(point)
                .chain(normal)
                .copied()
                .collect(),
        }
    }

    /// Moves it by `d`.
    pub fn shift(&mut self, d: [f64; 3]) {
        let add = |p: &mut [f64; 3]| (0..3).for_each(|k| p[k] += d[k]);
        match self {
            Place::Faces(f) => add(&mut f.seed),
            Place::Region(r) => {
                add(&mut r.min);
                add(&mut r.max);
            }
            Place::Edge { a, b } => {
                add(a);
                add(b);
            }
            Place::Plane { region, point, .. } => {
                add(&mut region.min);
                add(&mut region.max);
                add(point);
            }
        }
    }
}

/// How far a point is from a picked edge or flat patch; for picking grid and mesh points.
#[derive(Clone, Copy, Debug)]
pub enum Locus {
    Segment([f64; 3], [f64; 3]),
    Plane {
        region: Region,
        point: [f64; 3],
        normal: [f64; 3],
    },
}

impl Locus {
    pub fn of(place: &Place) -> Option<Self> {
        match *place {
            Place::Edge { a, b } => Some(Locus::Segment(a, b)),
            Place::Plane {
                region,
                point,
                normal,
            } => Some(Locus::Plane {
                region,
                point,
                normal,
            }),
            _ => None,
        }
    }

    /// The box around it, `pad` wider on every side.
    pub fn bounds(&self, pad: f64) -> Region {
        let (lo, hi) = match self {
            Locus::Segment(a, b) => (
                std::array::from_fn(|k| a[k].min(b[k])),
                std::array::from_fn(|k| a[k].max(b[k])),
            ),
            Locus::Plane { region, .. } => (
                std::array::from_fn(|k| region.min[k].min(region.max[k])),
                std::array::from_fn(|k| region.min[k].max(region.max[k])),
            ),
        };
        Region {
            min: lo.map(|v: f64| v - pad),
            max: hi.map(|v: f64| v + pad),
        }
    }

    /// The distance from `x`. `flat`: a plate, where depth does not count.
    pub fn distance(&self, x: [f64; 3], flat: bool) -> f64 {
        let keep = |v: [f64; 3]| if flat { [v[0], v[1], 0.0] } else { v };
        let x = keep(x);
        let sub = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] { std::array::from_fn(|k| a[k] - b[k]) };
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        match *self {
            Locus::Segment(a, b) => {
                let (a, b) = (keep(a), keep(b));
                let ab = sub(b, a);
                let l2 = dot(ab, ab);
                let t = if l2 > 0.0 {
                    (dot(sub(x, a), ab) / l2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let q: [f64; 3] = std::array::from_fn(|k| a[k] + t * ab[k]);
                dot(sub(x, q), sub(x, q)).sqrt()
            }
            Locus::Plane {
                region,
                point,
                normal,
            } => {
                let n = keep(normal);
                let l = dot(n, n).sqrt();
                let across = if l > 0.0 {
                    (dot(sub(x, keep(point)), n) / l).abs()
                } else {
                    0.0
                };
                // Outside the box counts too.
                let r = Locus::Segment(region.min, region.max).bounds(0.0);
                let out = (0..if flat { 2 } else { 3 })
                    .map(|k| (r.min[k] - x[k]).max(x[k] - r.max[k]).max(0.0))
                    .fold(0.0, f64::max);
                across.max(out)
            }
        }
    }
}

/// A face of an imported part, found from a picked point: every triangle reached from the one
/// nearest the point without crossing an edge sharper than `angle` degrees.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Faces {
    /// Which imported part.
    pub solid: usize,
    pub seed: [f64; 3],
    pub angle: f64,
    /// Only faces turned less than this many degrees from the picked one; 180 keeps all.
    #[serde(default = "all_round")]
    pub spread: f64,
}

fn all_round() -> f64 {
    180.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LoadKind {
    /// Total force, N.
    Force([f64; 3]),
    /// Pa, pushing into the exposed faces.
    Pressure(f64),
    /// Total torque vector, N m, about the middle of the region.
    Torque([f64; 3]),
    /// m/s^2 on the whole part; the region is not used.
    Gravity([f64; 3]),
    /// Steady rotation of the whole part; the region is not used.
    Spin {
        axis: [f64; 3],
        point: [f64; 3],
        rpm: f64,
    },
    /// A point mass, kg: weighs `kg` times the gravity of its case, shared over the region.
    Mass { kg: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Load {
    pub name: String,
    pub region: Region,
    pub kind: LoadKind,
    pub case: usize,
    /// On an imported part: the smooth face around a picked point instead of the box.
    #[serde(default)]
    pub faces: Option<Faces>,
    /// Places picked in the 3D view. When there are any they replace `faces` and `region`,
    /// and the load's total is shared over all of them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub picks: Vec<Place>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Case {
    pub name: String,
    pub weight: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Goal {
    /// As stiff as possible with a given amount of material.
    #[default]
    Stiff,
    /// As light as possible without passing the stress limit.
    Light,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct StressLimit {
    /// Von Mises, Pa.
    pub limit: f64,
    /// Cells around supports and loads that are not checked.
    pub skip: f64,
}

/// Bone-like: no neighbourhood may hold more than a given share of material.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bone {
    pub fraction: f64,
    /// Diameter of the neighbourhood, m. Sets the pore size.
    pub pore: f64,
}

/// Printing direction: up along `axis`, or down when not `positive`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuildDir {
    pub axis: usize,
    pub positive: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OptSettings {
    pub volume_fraction: f64,
    /// Cells.
    pub radius: f64,
    pub penalty: f64,
    pub max_iterations: usize,
    #[serde(default)]
    pub goal: Goal,
    /// Sharpens the shape step by step so a run settles.
    #[serde(default = "yes")]
    pub sharpen: bool,
    #[serde(default)]
    pub stress: Option<StressLimit>,
    #[serde(default)]
    pub bone: Option<Bone>,
    #[serde(default)]
    pub overhang: Option<BuildDir>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Design {
    pub version: u32,
    pub name: String,
    pub units: Units,
    /// Width, height, depth in metres.
    pub size: [f64; 3],
    pub two_d: bool,
    /// Cells along the longest edge.
    pub cells: usize,
    pub material: Material,
    pub shapes: Vec<Shape>,
    /// Imported parts. Older files have none.
    #[serde(default)]
    pub solids: Vec<Solid>,
    pub supports: Vec<Support>,
    pub loads: Vec<Load>,
    pub cases: Vec<Case>,
    pub optimize: OptSettings,
    /// The parametric model this design was made from, if any.
    #[serde(default)]
    pub cad: Option<crate::cad::Model>,
    /// Where the model's own origin sits in the design box: the shift last used to place the
    /// model-made solid, so picked faces can follow it when the part changes size.
    #[serde(default)]
    pub model_offset: [f64; 3],
    /// Saved test results.
    #[serde(default)]
    pub history: Vec<crate::cad::Study>,
}

pub struct Built {
    pub problem: Problem,
    /// Real depth over modelled depth: 1 in 3D. Multiply energies by it.
    pub depth_scale: f64,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum BuildError {
    BadSize,
    TooManyCells {
        cells: u64,
        limit: u64,
    },
    NoMaterial,
    NoSupports,
    NoLoads,
    SupportMisses(String),
    LoadMisses(String),
    BadNumber(String),
    /// A loaded body that nothing holds.
    LooseBody(String),
    /// A support (`true`) or load on a modelled part with nothing picked.
    NothingPicked(bool, String),
    Problem(ProblemError),
}

/// Points of a support and the directions held at them.
type Held = (Vec<(usize, f64)>, [bool; 3]);

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadSize => f.write_str("Width, height and depth must be positive."),
            Self::TooManyCells { cells, limit } => write!(
                f,
                "This mesh needs about {:.1} GB of graphics memory ({cells} cells, limit {limit}). Use fewer cells.",
                (cells * BYTES_PER_CELL) as f64 / 1e9
            ),
            Self::NoMaterial => f.write_str("There is no solid yet. Draw a shape."),
            Self::NoSupports => f.write_str("Add at least one support."),
            Self::NoLoads => f.write_str("Add at least one load."),
            Self::SupportMisses(n) => write!(f, "Support \"{n}\" does not touch the part."),
            Self::LoadMisses(n) => write!(f, "Load \"{n}\" does not touch the part."),
            Self::BadNumber(n) => write!(f, "\"{n}\" has a value that is not usable."),
            Self::LooseBody(n) => write!(
                f,
                "Load \"{n}\" acts on a piece that is not fully held. Connect it or add supports."
            ),
            Self::NothingPicked(support, n) => write!(
                f,
                "{} \"{n}\" has no places picked.",
                if *support { "Fixture" } else { "Load" }
            ),
            Self::Problem(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for BuildError {}

#[derive(Clone, Debug, PartialEq)]
pub enum OpenError {
    Newer(u32),
    Damaged(String),
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Newer(v) => write!(
                f,
                "This project was made by a newer toposimlite (format {v}). Update the app to open it."
            ),
            Self::Damaged(m) => write!(f, "This is not a readable toposimlite project: {m}"),
        }
    }
}
impl std::error::Error for OpenError {}

impl Design {
    pub fn empty() -> Self {
        Self {
            version: FILE_VERSION,
            name: "Untitled".into(),
            units: Units::SiMm,
            size: [0.2, 0.1, 0.05],
            two_d: false,
            cells: 64,
            material: library().remove(0),
            shapes: vec![],
            solids: vec![],
            supports: vec![],
            loads: vec![],
            cases: vec![Case {
                name: "Case 1".into(),
                weight: 1.0,
            }],
            optimize: OptSettings {
                volume_fraction: 0.3,
                radius: 1.5,
                penalty: 3.0,
                max_iterations: 250,
                goal: Goal::Stiff,
                sharpen: true,
                stress: None,
                bone: None,
                overhang: None,
            },
            cad: None,
            model_offset: [0.0; 3],
            history: vec![],
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("a project is always writable")
    }

    pub fn from_json(text: &str) -> Result<Self, OpenError> {
        #[derive(Deserialize)]
        struct Head {
            version: u32,
        }
        let damaged = |e: serde_json::Error| OpenError::Damaged(e.to_string());
        let head: Head = serde_json::from_str(text).map_err(damaged)?;
        if head.version > FILE_VERSION {
            return Err(OpenError::Newer(head.version));
        }
        // Older formats lack only settings that have defaults.
        let mut d: Design = serde_json::from_str(text).map_err(damaged)?;
        d.version = FILE_VERSION;
        if d.cases.is_empty() || d.loads.iter().any(|l| l.case >= d.cases.len()) {
            return Err(OpenError::Damaged("a load has no load case".into()));
        }
        Ok(d)
    }

    pub fn grid(&self) -> Result<Grid, BuildError> {
        if !self.size.iter().all(|v| v.is_finite() && *v > 0.0) || self.cells < 2 {
            return Err(BuildError::BadSize);
        }
        let used = if self.two_d { 2 } else { 3 };
        let longest = self.size[..used].iter().fold(0.0f64, |m, v| m.max(*v));
        let h = longest / self.cells as f64;
        let n = |a: usize| ((self.size[a] / h).round() as usize).max(1);
        let nz = if self.two_d { 1 } else { n(2) };
        Ok(Grid::new(n(0), n(1), nz, h))
    }

    /// Cells from the sketch alone; also used for the preview.
    pub fn voxels(&self, g: &Grid) -> Vec<Cell> {
        let mut cells: Vec<Cell> = (0..g.elements())
            .map(|e| {
                let p = g.elem_ijk(e);
                let x = p.map(|v| (v as f64 + 0.5) * g.h);
                let mut c = Cell::Void;
                for s in &self.shapes {
                    let in_z = self.two_d
                        || s.z
                            .is_none_or(|[a, b]| x[2] >= a.min(b) && x[2] <= a.max(b));
                    if in_z && s.geometry.contains([x[0], x[1]]) {
                        c = match s.role {
                            Role::Design => Cell::Design,
                            Role::Keep => Cell::Keep,
                            Role::Hole => Cell::Void,
                        };
                    }
                }
                c
            })
            .collect();
        if self.solids.is_empty() {
            return cells;
        }
        let axis = |n: usize| -> Vec<f64> { (0..n).map(|i| (i as f64 + 0.5) * g.h).collect() };
        let (xs, ys, zs) = (axis(g.nx), axis(g.ny), axis(g.nz));
        let zs = if self.two_d {
            vec![self.size[2] / 2.0]
        } else {
            zs
        };
        for s in &self.solids {
            let inside = crate::mesh::inside_grid(s.part.triangles(), [&xs, &ys, &zs]);
            for (c, &i) in cells.iter_mut().zip(&inside) {
                if i {
                    *c = match s.role {
                        Role::Design => Cell::Design,
                        Role::Keep => Cell::Keep,
                        Role::Hole => Cell::Void,
                    };
                }
            }
        }
        cells
    }

    /// Depth below the surface of the drawn part, m: positive inside, negative outside.
    /// Exact near flat and round faces; the true geometry rather than its cells.
    pub fn depth_at(&self, x: [f64; 3]) -> f64 {
        let mut d = f64::NEG_INFINITY;
        for s in &self.shapes {
            let mut v = s.geometry.depth_at([x[0], x[1]]);
            if let (Some([a, b]), false) = (s.z, self.two_d) {
                v = v.min(x[2] - a.min(b)).min(a.max(b) - x[2]);
            }
            d = match s.role {
                Role::Hole => d.min(-v),
                _ => d.max(v),
            };
        }
        for s in &self.solids {
            let v = s.part.field().depth(x);
            d = match s.role {
                Role::Hole => d.min(-v),
                _ => d.max(v),
            };
        }
        for (x, s) in x.iter().zip(self.size) {
            d = d.min(*x).min(s - x);
        }
        d
    }

    pub fn build(&self, max_cells: u64) -> Result<Built, BuildError> {
        let g = self.grid()?;
        let total = g.elements() as u64;
        if total > max_cells {
            return Err(BuildError::TooManyCells {
                cells: total,
                limit: max_cells,
            });
        }
        let mut warnings = vec![];
        let cells = self.voxels(&g);
        if cells.iter().all(|c| *c == Cell::Void) {
            return Err(BuildError::NoMaterial);
        }
        if self.supports.is_empty() {
            return Err(BuildError::NoSupports);
        }
        if self.loads.is_empty() {
            return Err(BuildError::NoLoads);
        }
        let real: [f64; 3] = [g.nx as f64 * g.h, g.ny as f64 * g.h, g.nz as f64 * g.h];
        let used = if self.two_d { 2 } else { 3 };
        for a in 0..used {
            if (real[a] / self.size[a] - 1.0).abs() > 0.02 {
                warnings.push(format!(
                    "{} is modelled as {} instead of {}. More cells bring it closer.",
                    ["Width", "Height", "Depth"][a],
                    self.units.text(crate::Quantity::Length, real[a]),
                    self.units.text(crate::Quantity::Length, self.size[a])
                ));
            }
        }
        for (i, s) in self.shapes.iter().enumerate() {
            let alone = Design {
                shapes: vec![Shape {
                    role: Role::Keep,
                    ..s.clone()
                }],
                ..self.clone()
            };
            if alone.voxels(&g).iter().all(|c| *c == Cell::Void) {
                warnings.push(format!(
                    "Shape {} covers no cell. It is too small or outside the box.",
                    i + 1
                ));
            }
        }

        let mut p = Problem {
            grid: g,
            e0: self.material.youngs.value,
            nu: self.material.poisson.value,
            density: self.material.density.value,
            cells,
            fixed: vec![false; g.dofs()],
            cases: self
                .cases
                .iter()
                .map(|c| LoadCase {
                    name: c.name.clone(),
                    weight: c.weight,
                    force: vec![0.0; g.dofs()],
                    gravity: [0.0; 3],
                    spin: None,
                })
                .collect(),
        };
        let mut roller_noted = false;
        for s in &self.supports {
            if !s
                .region
                .min
                .iter()
                .chain(&s.region.max)
                .all(|v| v.is_finite())
                || !s
                    .picks
                    .iter()
                    .all(|q| q.numbers().iter().all(|v| v.is_finite()))
            {
                return Err(BuildError::BadNumber(s.name.clone()));
            }
            if self.needs_picks() && s.picks.is_empty() && s.faces.is_none() {
                return Err(BuildError::NothingPicked(true, s.name.clone()));
            }
            let nodes = self.nodes(&p, &s.faces, &s.region, &s.picks);
            if nodes.is_empty() {
                return Err(BuildError::SupportMisses(s.name.clone()));
            }
            // What each group of points holds: a roller holds each picked place's own normal.
            let groups: Vec<Held> = match s.kind {
                SupportKind::Fixed | SupportKind::Pin => vec![(nodes, s.fix)],
                SupportKind::Roller => {
                    if !roller_noted {
                        roller_noted = true;
                        warnings.push(
                            "Roller supports hold the nearest axis to the face normal on the grid."
                                .into(),
                        );
                    }
                    let one = |axis: usize| std::array::from_fn(|a| a == axis);
                    if s.picks.is_empty() {
                        vec![(nodes, one(self.face_axis(s)))]
                    } else {
                        s.picks
                            .iter()
                            .map(|q| (self.place_nodes(&p, q), one(self.place_axis(q))))
                            .collect()
                    }
                }
            };
            for (nodes, fix) in groups {
                for (n, _) in nodes {
                    for a in 0..3 {
                        // A 2D slab stays free to thin out; only its middle plane is held in z.
                        p.fixed[3 * n + a] |= fix[a] && !(self.two_d && a == 2);
                    }
                }
            }
        }
        if self.two_d {
            for n in 0..(g.nx + 1) * (g.ny + 1) {
                p.fixed[3 * n + 2] = true; // the slab's middle plane
            }
        }

        let depth_scale = if self.two_d { self.size[2] / g.h } else { 1.0 };
        // What each case's gravity adds up to, for point masses.
        let mut gravity = vec![[0.0; 3]; p.cases.len()];
        for l in &self.loads {
            if let (LoadKind::Gravity(v), Some(c)) = (&l.kind, gravity.get_mut(l.case)) {
                for a in 0..3 {
                    c[a] += if self.two_d && a == 2 { 0.0 } else { v[a] };
                }
            }
        }
        let mut touched: Vec<(String, Vec<usize>)> = vec![];
        for l in &self.loads {
            let numbers: Vec<f64> = match &l.kind {
                LoadKind::Force(v) | LoadKind::Torque(v) | LoadKind::Gravity(v) => v.to_vec(),
                LoadKind::Pressure(v) => vec![*v],
                LoadKind::Mass { kg } => vec![*kg],
                LoadKind::Spin { axis, point, rpm } => {
                    let length: f64 = axis.iter().map(|v| v * v).sum();
                    let mut v = vec![*rpm, if length > 0.0 { 0.0 } else { f64::NAN }];
                    v.extend(axis.iter().chain(point));
                    v
                }
            };
            let places_ok = l
                .picks
                .iter()
                .all(|q| q.numbers().iter().all(|v| v.is_finite()));
            if !numbers.iter().all(|v| v.is_finite()) || !places_ok || l.case >= p.cases.len() {
                return Err(BuildError::BadNumber(l.name.clone()));
            }
            if let LoadKind::Gravity(v) = l.kind {
                for (a, x) in v.iter().enumerate() {
                    let flat = self.two_d && a == 2;
                    p.cases[l.case].gravity[a] += if flat { 0.0 } else { *x };
                }
                continue;
            }
            if let LoadKind::Spin { axis, point, rpm } = l.kind {
                // A plate can only spin in its own plane, and a case has one axis.
                let tilted = self.two_d && (axis[0] != 0.0 || axis[1] != 0.0);
                if tilted || p.cases[l.case].spin.is_some() {
                    return Err(BuildError::BadNumber(l.name.clone()));
                }
                let length = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
                p.cases[l.case].spin = Some(Spin {
                    axis: axis.map(|v| v / length),
                    point,
                    omega: rpm * std::f64::consts::TAU / 60.0,
                });
                continue;
            }
            if self.needs_picks() && l.picks.is_empty() && l.faces.is_none() {
                return Err(BuildError::NothingPicked(false, l.name.clone()));
            }
            let nodes = self.nodes(&p, &l.faces, &l.region, &l.picks);
            if nodes.is_empty() {
                return Err(BuildError::LoadMisses(l.name.clone()));
            }
            let f = match &l.kind {
                LoadKind::Mass { kg } => {
                    let g = gravity[l.case];
                    if g == [0.0; 3] {
                        warnings.push(format!("Point mass {} has no gravity in its case.", l.name));
                        continue;
                    }
                    share_force(&nodes, g.map(|x| kg * x / depth_scale))
                }
                LoadKind::Force(v) => share_force(&nodes, v.map(|x| x / depth_scale)),
                LoadKind::Torque(v) => share_torque(&g, &nodes, v.map(|x| x / depth_scale)),
                LoadKind::Pressure(v) => pressure(&p, &nodes, *v),
                LoadKind::Gravity(_) | LoadKind::Spin { .. } => unreachable!(),
            };
            if f.is_empty() {
                return Err(BuildError::LoadMisses(l.name.clone()));
            }
            touched.push((l.name.clone(), f.iter().map(|(n, _)| *n).collect()));
            for (n, v) in f {
                for a in 0..3 {
                    if !(self.two_d && a == 2) {
                        p.cases[l.case].force[3 * n + a] += v[a];
                    }
                }
            }
        }

        // Pieces nothing holds: an error when loaded, otherwise left out.
        let bodies = p.bodies();
        if bodies.len() > 1 {
            let mut dropped = 0;
            for b in &bodies {
                if p.rigid_modes_held(b) == 6 {
                    continue;
                }
                let mut on = vec![false; g.nodes()];
                b.iter()
                    .flat_map(|&e| g.elem_nodes(e))
                    .for_each(|n| on[n] = true);
                if let Some((name, _)) = touched.iter().find(|(_, t)| t.iter().any(|&n| on[n])) {
                    return Err(BuildError::LooseBody(name.clone()));
                }
                for &e in b {
                    p.cells[e] = Cell::Void;
                }
                dropped += 1;
            }
            if dropped == bodies.len() {
                return Err(BuildError::Problem(ProblemError::Unsupported));
            }
            if dropped > 0 {
                warnings.push(format!(
                    "{dropped} loose piece(s) are not held by any support and were left out."
                ));
            }
        }
        // Points with no material around them take no part.
        let mut alive = vec![false; g.nodes()];
        for e in (0..g.elements()).filter(|&e| p.active(e)) {
            g.elem_nodes(e).iter().for_each(|&n| alive[n] = true);
        }
        // Cases nobody loads are ignored rather than solved as zero.
        let used: Vec<bool> = (0..p.cases.len())
            .map(|c| self.loads.iter().any(|l| l.case == c))
            .collect();
        let mut keep = used.iter();
        p.cases.retain(|_| *keep.next().unwrap());
        for (n, ok) in alive.iter().enumerate() {
            if !ok {
                p.fixed[3 * n..3 * n + 3].fill(true);
            }
        }
        p.validate().map_err(BuildError::Problem)?;
        Ok(Built {
            problem: p,
            depth_scale,
            warnings,
        })
    }

    /// Points a support or load acts on: its picked places together (a point in two of them
    /// counts once), or else its face or box.
    fn nodes(
        &self,
        p: &Problem,
        faces: &Option<Faces>,
        region: &Region,
        picks: &[Place],
    ) -> Vec<(usize, f64)> {
        if picks.is_empty() {
            return match faces {
                Some(f) => self.pick_faces(p, f),
                None => self.pick(p, region),
            };
        }
        let mut at = std::collections::HashMap::new();
        let mut out: Vec<(usize, f64)> = vec![];
        for place in picks {
            for (n, w) in self.place_nodes(p, place) {
                match at.get(&n) {
                    Some(&k) => {
                        let old: &mut (usize, f64) = &mut out[k];
                        old.1 = old.1.max(w);
                    }
                    None => {
                        at.insert(n, out.len());
                        out.push((n, w));
                    }
                }
            }
        }
        out
    }

    /// A modelled part's supports and loads act only where they are picked: the old box
    /// fallback would sit in the margin around it.
    pub fn needs_picks(&self) -> bool {
        self.cad.is_some()
    }

    /// Points of one picked place, each with its share.
    fn place_nodes(&self, p: &Problem, place: &Place) -> Vec<(usize, f64)> {
        match place {
            Place::Faces(f) => self.pick_faces(p, f),
            Place::Region(r) => self.pick(p, r),
            Place::Edge { .. } | Place::Plane { .. } => match Locus::of(place) {
                Some(l) => self.pick_near(p, &l),
                None => vec![],
            },
        }
    }

    /// Points of the part within about half a cell of an edge or flat patch.
    fn pick_near(&self, p: &Problem, l: &Locus) -> Vec<(usize, f64)> {
        let g = &p.grid;
        let reach = 0.75 * g.h;
        let b = l.bounds(reach);
        let flat = self.two_d;
        self.pick(p, &b)
            .into_iter()
            .filter(|(n, _)| {
                let x = g.node_ijk(*n).map(|v| v as f64 * g.h);
                l.distance(x, flat) <= reach
            })
            .collect()
    }

    /// The axis a roller holds on one picked place: nearest the face's normal; for a box, its
    /// thinnest direction; for an edge, the direction it runs along least.
    pub fn place_axis(&self, place: &Place) -> usize {
        let used = if self.two_d { 2 } else { 3 };
        let biggest = |n: [f64; 3]| {
            (0..used)
                .max_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs()))
                .unwrap_or(0)
        };
        let thinnest = |lo: [f64; 3], hi: [f64; 3]| {
            (0..used)
                .min_by(|&a, &b| (hi[a] - lo[a]).abs().total_cmp(&(hi[b] - lo[b]).abs()))
                .unwrap_or(0)
        };
        match place {
            Place::Faces(f) => {
                let n = self.faces_normal(f);
                if n.iter().any(|v| v.abs() > 0.0) {
                    biggest(n)
                } else {
                    0
                }
            }
            Place::Plane { normal, .. } => biggest(*normal),
            Place::Region(r) => thinnest(r.min, r.max),
            Place::Edge { a, b } => thinnest(*a, *b),
        }
    }

    /// The area-weighted normal of a picked face (not normalised).
    fn faces_normal(&self, f: &Faces) -> [f64; 3] {
        let mut n = [0.0f64; 3];
        if let Some(solid) = self.solids.get(f.solid) {
            let tris = solid.part.triangles();
            for i in crate::mesh::patch(tris, f.seed, f.angle, f.spread) {
                let [a, b, c] = tris[i];
                let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                n[0] += u[1] * v[2] - u[2] * v[1];
                n[1] += u[2] * v[0] - u[0] * v[2];
                n[2] += u[0] * v[1] - u[1] * v[0];
            }
        }
        n
    }

    /// The box around a picked place, for drawing it.
    pub fn place_box(&self, p: &Place) -> Option<Region> {
        match p {
            Place::Faces(f) => self.faces_box(f),
            Place::Region(r) => Some(*r),
            Place::Edge { .. } | Place::Plane { .. } => Locus::of(p).map(|l| l.bounds(0.0)),
        }
    }

    /// The axis a roller without picked places holds: nearest the normal of its face, or
    /// the thinnest direction of its box.
    pub fn face_axis(&self, s: &Support) -> usize {
        match &s.faces {
            Some(f) if self.faces_normal(f).iter().any(|v| v.abs() > 0.0) => {
                self.place_axis(&Place::Faces(*f))
            }
            _ => self.place_axis(&Place::Region(s.region)),
        }
    }

    /// Points of the part within about a cell of a picked face, each with its share.
    fn pick_faces(&self, p: &Problem, f: &Faces) -> Vec<(usize, f64)> {
        let Some(solid) = self.solids.get(f.solid) else {
            return vec![];
        };
        if !f.seed.iter().chain([&f.angle]).all(|v| v.is_finite()) {
            return vec![];
        }
        let tris = solid.part.triangles();
        let g = &p.grid;
        let reach = 0.75 * g.h;
        let n = [g.nx, g.ny, g.nz];
        let mut seen = std::collections::HashSet::new();
        let mut out = vec![];
        for i in crate::mesh::patch(tris, f.seed, f.angle, f.spread) {
            let t = &tris[i];
            let (lo, hi) = crate::mesh::bounds(std::slice::from_ref(t));
            let range = |a: usize| {
                let l = ((lo[a] - reach) / g.h).floor().max(0.0) as usize;
                let h = (((hi[a] + reach) / g.h).ceil().max(0.0) as usize).min(n[a]);
                l..=h
            };
            for k in range(2) {
                for j in range(1) {
                    for i in range(0) {
                        let at = [i as f64 * g.h, j as f64 * g.h, k as f64 * g.h];
                        let node = g.node(i, j, k);
                        if seen.contains(&node) || crate::mesh::distance(at, t) > reach {
                            continue;
                        }
                        let around = (0..8)
                            .filter(|c| {
                                let (a, b, d) = (c & 1, c >> 1 & 1, c >> 2);
                                i >= a
                                    && j >= b
                                    && k >= d
                                    && i - a < g.nx
                                    && j - b < g.ny
                                    && k - d < g.nz
                                    && p.active(g.elem(i - a, j - b, k - d))
                            })
                            .count();
                        if around > 0 {
                            seen.insert(node);
                            out.push((node, around as f64));
                        }
                    }
                }
            }
        }
        out
    }

    /// The box around a picked face, so the face shows on the drawing and in 3D.
    pub fn faces_box(&self, f: &Faces) -> Option<Region> {
        let tris = self.solids.get(f.solid)?.part.triangles();
        let picked: Vec<_> = crate::mesh::patch(tris, f.seed, f.angle, f.spread)
            .into_iter()
            .map(|i| tris[i])
            .collect();
        let (min, max) = crate::mesh::bounds(&picked);
        min.iter()
            .all(|v| v.is_finite())
            .then_some(Region { min, max })
    }

    /// Points of the part inside a region, each with its share (number of cells around it).
    fn pick(&self, p: &Problem, r: &Region) -> Vec<(usize, f64)> {
        let g = &p.grid;
        let mut out = vec![];
        let used = if self.two_d { 2 } else { 3 };
        let n = [g.nx, g.ny, g.nz];
        let mut range = [[0usize, 0]; 3];
        for a in 0..3 {
            range[a] = [0, n[a]];
            if a >= used {
                continue;
            }
            let (lo, hi) = (r.min[a].min(r.max[a]) / g.h, r.min[a].max(r.max[a]) / g.h);
            if hi - lo < 1.0 {
                let mid = ((lo + hi) / 2.0).round();
                if mid < 0.0 || mid > n[a] as f64 {
                    return out;
                }
                range[a] = [mid as usize; 2];
            } else {
                let (l, h) = (
                    (lo - 1e-6).ceil().max(0.0),
                    (hi + 1e-6).floor().min(n[a] as f64),
                );
                if h < l {
                    return out;
                }
                range[a] = [l as usize, h as usize];
            }
        }
        for k in range[2][0]..=range[2][1] {
            for j in range[1][0]..=range[1][1] {
                for i in range[0][0]..=range[0][1] {
                    let mut around = 0;
                    for c in 0..8 {
                        let (a, b, d) = (c & 1, c >> 1 & 1, c >> 2);
                        if i >= a
                            && j >= b
                            && k >= d
                            && i - a < g.nx
                            && j - b < g.ny
                            && k - d < g.nz
                            && p.active(g.elem(i - a, j - b, k - d))
                        {
                            around += 1;
                        }
                    }
                    if around > 0 {
                        out.push((g.node(i, j, k), around as f64));
                    }
                }
            }
        }
        out
    }

    /// Ready-made starting points.
    pub fn examples() -> Vec<Design> {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64, role| Shape {
            geometry: Geometry::Rect {
                min: [x0, y0],
                max: [x1, y1],
            },
            role,
            z: None,
        };
        let region = |min: [f64; 3], max: [f64; 3]| Region { min, max };
        let support = |name: &str, r: Region, fix| Support {
            name: name.into(),
            region: r,
            fix,
            kind: SupportKind::Fixed,
            faces: None,
            picks: vec![],
        };
        let force = |name: &str, r: Region, f, case| Load {
            name: name.into(),
            region: r,
            kind: LoadKind::Force(f),
            case,
            faces: None,
            picks: vec![],
        };
        let base = Design::empty();

        let cantilever = Design {
            name: "3D cantilever".into(),
            size: [0.2, 0.1, 0.05],
            shapes: vec![rect(0.0, 0.0, 0.2, 0.1, Role::Design)],
            supports: vec![support(
                "Wall",
                region([0.0; 3], [0.0, 0.1, 0.05]),
                [true; 3],
            )],
            loads: vec![force(
                "Tip force",
                region([0.2, 0.0, 0.0], [0.2, 0.0, 0.05]),
                [0.0, -2500.0, 0.0],
                0,
            )],
            ..base.clone()
        };
        let mut mbb = Design {
            name: "2D MBB beam (half)".into(),
            size: [0.18, 0.06, 0.01],
            two_d: true,
            cells: 180,
            shapes: vec![rect(0.0, 0.0, 0.18, 0.06, Role::Design)],
            supports: vec![
                support(
                    "Symmetry",
                    region([0.0; 3], [0.0, 0.06, 0.01]),
                    [true, false, false],
                ),
                support(
                    "Roller",
                    region([0.18, 0.0, 0.0], [0.18, 0.0, 0.01]),
                    [false, true, false],
                ),
            ],
            loads: vec![force(
                "Centre force",
                region([0.0, 0.06, 0.0], [0.0, 0.06, 0.01]),
                [0.0, -1200.0, 0.0],
                0,
            )],
            ..base.clone()
        };
        mbb.optimize.volume_fraction = 0.5;
        mbb.optimize.radius = 2.4;
        let mut bracket = Design {
            name: "3D L-bracket".into(),
            size: [0.1, 0.1, 0.03],
            cells: 80,
            shapes: vec![
                rect(0.0, 0.0, 0.1, 0.1, Role::Design),
                rect(0.04, 0.04, 0.1, 0.1, Role::Hole),
                rect(0.09, 0.02, 0.1, 0.04, Role::Keep),
            ],
            supports: vec![support(
                "Top",
                region([0.0, 0.1, 0.0], [0.04, 0.1, 0.03]),
                [true; 3],
            )],
            loads: vec![force(
                "Hook",
                region([0.09, 0.04, 0.0], [0.1, 0.04, 0.03]),
                [0.0, -2400.0, 0.0],
                0,
            )],
            ..base.clone()
        };
        bracket.optimize.volume_fraction = 0.4;
        let mut bridge = Design {
            name: "2D bridge".into(),
            size: [0.2, 0.075, 0.01],
            two_d: true,
            cells: 200,
            shapes: vec![
                rect(0.0, 0.0, 0.2, 0.075, Role::Design),
                rect(0.0, 0.0, 0.2, 0.004, Role::Keep),
            ],
            supports: vec![
                support(
                    "Left",
                    region([0.0; 3], [0.0, 0.0, 0.01]),
                    [true, true, false],
                ),
                support(
                    "Right",
                    region([0.2, 0.0, 0.0], [0.2, 0.0, 0.01]),
                    [false, true, false],
                ),
            ],
            loads: vec![force(
                "Deck",
                region([0.0, 0.0, 0.0], [0.2, 0.0, 0.01]),
                [0.0, -2800.0, 0.0],
                0,
            )],
            ..base.clone()
        };
        bridge.optimize.volume_fraction = 0.35;
        bridge.optimize.radius = 2.4;
        let torque = Design {
            name: "3D torque arm".into(),
            size: [0.12, 0.06, 0.05],
            cells: 72,
            shapes: vec![
                rect(0.0, 0.0, 0.12, 0.06, Role::Design),
                rect(0.115, 0.0, 0.12, 0.06, Role::Keep),
            ],
            supports: vec![support(
                "Wall",
                region([0.0; 3], [0.0, 0.06, 0.05]),
                [true; 3],
            )],
            loads: vec![
                Load {
                    name: "Twist".into(),
                    region: region([0.12, 0.0, 0.0], [0.12, 0.06, 0.05]),
                    kind: LoadKind::Torque([60.0, 0.0, 0.0]),
                    case: 0,
                    faces: None,
                    picks: vec![],
                },
                force(
                    "Bend",
                    region([0.12, 0.0, 0.0], [0.12, 0.06, 0.05]),
                    [0.0, -2000.0, 0.0],
                    1,
                ),
            ],
            cases: vec![
                Case {
                    name: "Twist".into(),
                    weight: 1.0,
                },
                Case {
                    name: "Bend".into(),
                    weight: 1.0,
                },
            ],
            ..base
        };
        vec![cantilever, bracket, torque, mbb, bridge]
    }
}

fn share_force(nodes: &[(usize, f64)], f: [f64; 3]) -> Vec<(usize, [f64; 3])> {
    let total: f64 = nodes.iter().map(|(_, w)| w).sum();
    nodes
        .iter()
        .map(|(n, w)| (*n, f.map(|v| v * w / total)))
        .collect()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// Rotational traction whose total force is zero and total moment is exactly `t`.
fn share_torque(g: &Grid, nodes: &[(usize, f64)], t: [f64; 3]) -> Vec<(usize, [f64; 3])> {
    let pos = |n: usize| g.node_ijk(n).map(|v| v as f64 * g.h);
    let total: f64 = nodes.iter().map(|(_, w)| w).sum();
    let mut c = [0.0; 3];
    for (n, w) in nodes {
        let x = pos(*n);
        for a in 0..3 {
            c[a] += w * x[a] / total;
        }
    }
    // Moment of f = w (k x r) is M k, with M the weighted inertia matrix; solve M k = t.
    let mut m = [[0.0; 4]; 3];
    let arms: Vec<([f64; 3], f64)> = nodes
        .iter()
        .map(|(n, w)| {
            let x = pos(*n);
            (std::array::from_fn(|a| (x[a] - c[a]) / g.h), *w)
        })
        .collect();
    for (r, w) in &arms {
        let rr: f64 = r.iter().map(|v| v * v).sum();
        for a in 0..3 {
            for b in 0..3 {
                m[a][b] += w * (if a == b { rr } else { 0.0 } - r[a] * r[b]);
            }
        }
    }
    for a in 0..3 {
        m[a][3] = t[a] / g.h;
    }
    let scale = (0..3).map(|a| m[a][a]).fold(0.0, f64::max);
    let mut used = [false; 3];
    for _ in 0..3 {
        let Some(p) = (0..3)
            .filter(|&i| !used[i])
            .max_by(|&a, &b| m[a][a].total_cmp(&m[b][b]))
        else {
            break;
        };
        used[p] = true;
        if m[p][p] <= 1e-9 * scale {
            if m[p][3].abs() > 1e-9 * t.iter().map(|v| v.abs()).sum::<f64>() / g.h {
                return vec![]; // the region has no lever arm for this torque
            }
            m[p] = [0.0; 4];
            m[p][p] = 1.0;
            continue;
        }
        let d = m[p][p];
        m[p].iter_mut().for_each(|v| *v /= d);
        let row = m[p];
        for (i, r) in m.iter_mut().enumerate() {
            if i != p {
                let f = r[p];
                r.iter_mut().zip(row).for_each(|(v, q)| *v -= f * q);
            }
        }
    }
    let k = [m[0][3], m[1][3], m[2][3]];
    nodes
        .iter()
        .zip(&arms)
        .map(|((n, _), (r, w))| (*n, cross(k, *r).map(|v| v * w)))
        .collect()
}

fn pressure(p: &Problem, nodes: &[(usize, f64)], value: f64) -> Vec<(usize, [f64; 3])> {
    let g = &p.grid;
    let mut on = vec![false; g.nodes()];
    nodes.iter().for_each(|(n, _)| on[*n] = true);
    let mut f = vec![[0.0; 3]; g.nodes()];
    let mut hit = vec![false; g.nodes()];
    let n = [g.nx, g.ny, g.nz];
    let stride = [1, g.nx, g.nx * g.ny];
    for e in (0..g.elements()).filter(|&e| p.active(e)) {
        let q = g.elem_ijk(e);
        let corners = g.elem_nodes(e);
        for a in 0..3 {
            for side in 0..2 {
                let outside = if side == 1 {
                    q[a] + 1 == n[a] || !p.active(e + stride[a])
                } else {
                    q[a] == 0 || !p.active(e - stride[a])
                };
                let face: Vec<usize> = (0..8)
                    .filter(|c| c >> a & 1 == side)
                    .map(|c| corners[c])
                    .collect();
                if outside && face.iter().all(|&m| on[m]) {
                    let sign = if side == 1 { -1.0 } else { 1.0 };
                    for m in face {
                        f[m][a] += sign * value * g.h * g.h / 4.0;
                        hit[m] = true;
                    }
                }
            }
        }
    }
    (0..g.nodes())
        .filter(|&m| hit[m])
        .map(|m| (m, f[m]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMIT: u64 = 2_000_000;

    fn block() -> Design {
        let mut d = Design::examples().remove(0);
        d.cells = 20;
        d
    }
    fn total(p: &Problem, case: usize) -> [f64; 3] {
        let mut t = [0.0; 3];
        for (i, v) in p.cases[case].force.iter().enumerate() {
            t[i % 3] += v;
        }
        t
    }
    fn moment(p: &Problem, about: [f64; 3]) -> [f64; 3] {
        let g = &p.grid;
        let mut t = [0.0; 3];
        for n in 0..g.nodes() {
            let x = g.node_ijk(n).map(|v| v as f64 * g.h);
            let r = std::array::from_fn(|a| x[a] - about[a]);
            let f = std::array::from_fn(|a| p.cases[0].force[3 * n + a]);
            let m = cross(r, f);
            (0..3).for_each(|a| t[a] += m[a]);
        }
        t
    }
    fn close(a: [f64; 3], b: [f64; 3], tol: f64) {
        assert!((0..3).all(|i| (a[i] - b[i]).abs() < tol), "{a:?} vs {b:?}");
    }

    #[test]
    fn every_example_builds_without_warnings() {
        for d in Design::examples() {
            let b = d.build(LIMIT).unwrap_or_else(|e| panic!("{}: {e}", d.name));
            assert!(b.warnings.is_empty(), "{}: {:?}", d.name, b.warnings);
        }
    }

    #[test]
    fn shape_areas() {
        let mut d = block();
        d.cells = 200;
        d.two_d = true;
        let area = |d: &Design| {
            let g = d.grid().unwrap();
            let n = d.voxels(&g).iter().filter(|c| **c != Cell::Void).count();
            n as f64 * g.h * g.h
        };
        let set = |d: &mut Design, geometry| {
            d.shapes = vec![Shape {
                geometry,
                role: Role::Design,
                z: None,
            }]
        };
        set(
            &mut d,
            Geometry::Circle {
                center: [0.1, 0.05],
                radius: 0.04,
            },
        );
        assert!((area(&d) / (std::f64::consts::PI * 0.0016) - 1.0).abs() < 0.02);
        set(
            &mut d,
            Geometry::Polygon {
                points: vec![[0.0, 0.0], [0.2, 0.0], [0.0, 0.1]],
            },
        );
        assert!((area(&d) / 0.01 - 1.0).abs() < 0.02);
        set(
            &mut d,
            Geometry::Stroke {
                points: vec![[0.02, 0.05], [0.18, 0.05]],
                width: 0.02,
            },
        );
        let want = 0.16 * 0.02 + std::f64::consts::PI * 1e-4;
        assert!((area(&d) / want - 1.0).abs() < 0.03);
    }

    #[test]
    fn later_shape_wins_and_depth_range_applies() {
        let d = Design::examples().remove(1);
        let g = d.grid().unwrap();
        let c = d.voxels(&g);
        assert_eq!(c[g.elem(70, 70, 5)], Cell::Void);
        assert_eq!(c[g.elem(75, 20, 5)], Cell::Keep);
        assert_eq!(c[g.elem(5, 5, 5)], Cell::Design);
        let mut d = block();
        d.shapes[0].z = Some([0.0, 0.025]);
        let g = d.grid().unwrap();
        let c = d.voxels(&g);
        assert_eq!(c[g.elem(3, 3, 0)], Cell::Design);
        assert_eq!(c[g.elem(3, 3, g.nz - 1)], Cell::Void);
    }

    #[test]
    fn force_total_is_exact() {
        let mut d = block();
        d.loads[0].kind = LoadKind::Force([10.0, -2500.0, 30.0]);
        close(
            total(&d.build(LIMIT).unwrap().problem, 0),
            [10.0, -2500.0, 30.0],
            1e-9,
        );
    }

    #[test]
    fn torque_is_exact_and_pushes_nowhere() {
        let mut d = block();
        d.loads[0].region = Region {
            min: [0.2, 0.0, 0.0],
            max: [0.2, 0.1, 0.05],
        };
        for t in [[60.0, 0.0, 0.0], [0.0, 20.0, 0.0], [5.0, 6.0, 7.0]] {
            d.loads[0].kind = LoadKind::Torque(t);
            let p = d.build(LIMIT).unwrap().problem;
            close(total(&p, 0), [0.0; 3], 1e-9);
            close(moment(&p, [0.3, -0.2, 0.1]), t, 1e-9);
        }
    }

    #[test]
    fn torque_without_lever_arm_is_refused() {
        let mut d = block();
        d.loads[0].region = Region {
            min: [0.2, 0.0, 0.0],
            max: [0.2, 0.0, 0.05],
        };
        d.loads[0].kind = LoadKind::Torque([0.0, 0.0, 5.0]);
        assert!(matches!(d.build(LIMIT), Err(BuildError::LoadMisses(_))));
    }

    #[test]
    fn pressure_total_is_exact() {
        let mut d = block();
        d.loads[0].region = Region {
            min: [0.2, 0.0, 0.0],
            max: [0.2, 0.1, 0.05],
        };
        d.loads[0].kind = LoadKind::Pressure(2e6);
        close(
            total(&d.build(LIMIT).unwrap().problem, 0),
            [-2e6 * 0.005, 0.0, 0.0],
            1e-6,
        );
    }

    #[test]
    fn pressure_away_from_a_surface_is_refused() {
        let mut d = block();
        d.loads[0].region = Region {
            min: [0.1, 0.03, 0.02],
            max: [0.1, 0.07, 0.03],
        };
        d.loads[0].kind = LoadKind::Pressure(2e6);
        assert_eq!(
            d.build(LIMIT).err(),
            Some(BuildError::LoadMisses("Tip force".into()))
        );
    }

    #[test]
    fn two_d_loads_scale_with_modelled_depth() {
        let d = Design::examples().remove(3);
        let b = d.build(LIMIT).unwrap();
        assert!((b.depth_scale - 10.0).abs() < 1e-9);
        close(total(&b.problem, 0), [0.0, -120.0, 0.0], 1e-9);
    }

    #[test]
    fn missing_pieces_are_named() {
        let mut d = block();
        d.loads[0].region = Region {
            min: [0.5; 3],
            max: [0.5; 3],
        };
        assert_eq!(
            d.build(LIMIT).err(),
            Some(BuildError::LoadMisses("Tip force".into()))
        );
        let mut d = block();
        d.supports[0].region = Region {
            min: [0.5; 3],
            max: [0.5; 3],
        };
        assert_eq!(
            d.build(LIMIT).err(),
            Some(BuildError::SupportMisses("Wall".into()))
        );
        let mut d = block();
        d.shapes.clear();
        assert_eq!(d.build(LIMIT).err(), Some(BuildError::NoMaterial));
        let mut d = block();
        d.loads[0].kind = LoadKind::Force([f64::NAN, 0.0, 0.0]);
        assert_eq!(
            d.build(LIMIT).err(),
            Some(BuildError::BadNumber("Tip force".into()))
        );
        let mut d = block();
        d.cells = 2000;
        assert!(matches!(
            d.build(LIMIT),
            Err(BuildError::TooManyCells { .. })
        ));
    }

    fn slab(x0: f64, x1: f64, role: Role) -> Shape {
        Shape {
            geometry: Geometry::Rect {
                min: [x0, 0.0],
                max: [x1, 0.1],
            },
            role,
            z: None,
        }
    }

    #[test]
    fn loaded_island_is_an_error_and_loose_island_is_dropped() {
        let mut d = block();
        d.shapes.push(slab(0.1, 0.12, Role::Hole));
        assert_eq!(
            d.build(LIMIT).err(),
            Some(BuildError::LooseBody("Tip force".into()))
        );
        d.loads[0].region = Region {
            min: [0.1, 0.0, 0.0],
            max: [0.1, 0.0, 0.05],
        };
        let b = d.build(LIMIT).unwrap();
        assert!(b.warnings[0].contains("loose"));
        let g = b.problem.grid;
        assert!(!b.problem.active(g.elem(18, 5, 2)));
    }

    #[test]
    fn useless_shape_is_warned_about() {
        let mut d = block();
        d.shapes.push(Shape {
            geometry: Geometry::Circle {
                center: [0.101, 0.051],
                radius: 1e-5,
            },
            role: Role::Hole,
            z: None,
        });
        assert!(d.build(LIMIT).unwrap().warnings[0].contains("Shape 2"));
    }

    #[test]
    fn files_round_trip() {
        for d in Design::examples() {
            assert_eq!(Design::from_json(&d.to_json()).unwrap(), d);
        }
    }

    #[test]
    fn bad_files_are_refused() {
        let mut d = block();
        d.version = 99;
        assert_eq!(Design::from_json(&d.to_json()), Err(OpenError::Newer(99)));
        let text = block().to_json();
        assert!(matches!(
            Design::from_json(&text[..100]),
            Err(OpenError::Damaged(_))
        ));
        let mut d = block();
        d.loads[0].case = 7;
        assert!(matches!(
            Design::from_json(&d.to_json()),
            Err(OpenError::Damaged(_))
        ));
    }

    #[test]
    fn a_support_on_a_curved_face_holds_only_that_face() {
        use crate::mesh::{tests::cylinder, Part};
        let tris: Vec<_> = cylinder(0.01, 0.03, 48)
            .into_iter()
            .map(|t| t.map(|p| [p[0] + 0.0105, p[1] + 0.0105, p[2]]))
            .collect();
        let mut d = Design::empty();
        d.size = [0.021, 0.021, 0.03];
        d.cells = 42;
        d.solids.push(Solid {
            part: Part::new("rod", tris),
            role: Role::Design,
            from_model: false,
        });
        let faces = Faces {
            solid: 0,
            seed: [0.0206, 0.0105, 0.015],
            angle: 30.0,
            spread: 180.0,
        };
        d.supports.push(Support {
            name: "Side".into(),
            region: Region {
                min: [0.0; 3],
                max: [0.0; 3],
            },
            fix: [true; 3],
            kind: SupportKind::Fixed,
            faces: Some(faces),
            picks: vec![],
        });
        d.loads.push(Load {
            name: "Top".into(),
            region: Region {
                min: [0.0, 0.0, 0.03],
                max: [0.021, 0.021, 0.03],
            },
            kind: LoadKind::Force([0.0, 0.0, 100.0]),
            case: 0,
            faces: None,
            picks: vec![],
        });
        let b = d.build(1_000_000).unwrap();
        let g = b.problem.grid;
        // Points with no material around them are held anyway; only the part's points count.
        let mut alive = vec![false; g.nodes()];
        for e in (0..g.elements()).filter(|&e| b.problem.active(e)) {
            g.elem_nodes(e).iter().for_each(|&n| alive[n] = true);
        }
        let held: Vec<usize> = (0..g.nodes())
            .filter(|&n| b.problem.fixed[3 * n] && alive[n])
            .collect();
        assert!(held.len() > 100, "{}", held.len());
        for n in held {
            let [i, j, k] = g.node_ijk(n);
            let (x, y) = (i as f64 * g.h - 0.0105, j as f64 * g.h - 0.0105);
            let r = x.hypot(y);
            assert!((r - 0.01).abs() < 1.5 * g.h, "held point {r} from the axis");
            let _ = k;
        }
        let bx = d.faces_box(&faces).unwrap();
        assert!(bx.min[2] < 1e-9 && bx.max[2] > 0.03 - 1e-9);
    }

    #[test]
    fn version_two_files_still_open() {
        let d = Design::examples().remove(0);
        let mut v: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let o = v.as_object_mut().unwrap();
        o.remove("cad");
        o.remove("history");
        o["version"] = 2.into();
        for s in o["supports"].as_array_mut().unwrap() {
            s.as_object_mut().unwrap().remove("kind");
        }
        let back = Design::from_json(&v.to_string()).unwrap();
        assert_eq!(back.shapes, d.shapes);
        assert_eq!(back.version, FILE_VERSION);
        assert!(back.cad.is_none() && back.history.is_empty());
        assert_eq!(back.supports[0].kind, SupportKind::Fixed);
    }

    #[test]
    fn plane_round_trip() {
        use crate::cad::Plane;
        let planes = [
            (Plane::front(), [0.0, 0.0, 1.0]),
            (Plane::top(), [0.0, 1.0, 0.0]),
            (Plane::right(), [1.0, 0.0, 0.0]),
            (Plane::top().offset(0.3), [0.0, 1.0, 0.0]),
        ];
        for (pl, n) in planes {
            close(pl.normal(), n, 1e-12);
            let l = pl.to_local(pl.to_world([0.37, -1.2]));
            assert!(
                (l[0] - 0.37).abs() < 1e-12 && (l[1] + 1.2).abs() < 1e-12 && l[2].abs() < 1e-12
            );
        }
        assert!((Plane::top().offset(0.3).origin[1] - 0.3).abs() < 1e-12);
    }

    #[test]
    fn point_mass_weighs_its_mass_times_gravity() {
        let mut d = block();
        d.loads.push(Load {
            name: "g".into(),
            region: d.loads[0].region,
            kind: LoadKind::Gravity([0.0, -9.81, 0.0]),
            case: 0,
            faces: None,
            picks: vec![],
        });
        let before = total(&d.build(LIMIT).unwrap().problem, 0);
        d.loads.push(Load {
            name: "Motor".into(),
            region: Region {
                min: [0.1, 0.1, 0.0],
                max: [0.1, 0.1, 0.05],
            },
            kind: LoadKind::Mass { kg: 2.0 },
            case: 0,
            faces: None,
            picks: vec![],
        });
        let b = d.build(LIMIT).unwrap();
        let after = total(&b.problem, 0);
        close(
            [
                after[0] - before[0],
                after[1] - before[1],
                after[2] - before[2],
            ],
            [0.0, -19.62, 0.0],
            1e-9,
        );
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);
        // No gravity in its case: nothing added, and a warning.
        d.loads.remove(d.loads.len() - 2);
        let b = d.build(LIMIT).unwrap();
        close(total(&b.problem, 0), [0.0, -2500.0, 0.0], 1e-9);
        assert!(b
            .warnings
            .iter()
            .any(|w| w == "Point mass Motor has no gravity in its case."));
    }

    #[test]
    fn picked_places_share_the_load_total() {
        let mut d = block();
        let edge = |y: f64| {
            Place::Region(Region {
                min: [0.2, y, 0.0],
                max: [0.2, y, 0.05],
            })
        };
        // Two edges of the end face, one picked twice: its points count once.
        d.loads[0].picks = vec![edge(0.0), edge(0.1), edge(0.0)];
        d.supports[0].picks = vec![Place::Region(d.supports[0].region)];
        d.supports[0].region = Region {
            min: [0.1, 0.05, 0.02],
            max: [0.1, 0.05, 0.02],
        };
        let b = d.build(LIMIT).unwrap();
        let p = &b.problem;
        close(total(p, 0), [0.0, -2500.0, 0.0], 1e-9);
        let g = p.grid;
        let on = |y: usize| {
            (0..g.nodes())
                .filter(|&n| {
                    let [i, j, _] = g.node_ijk(n);
                    i == g.nx && j == y
                })
                .map(|n| p.cases[0].force[3 * n + 1])
                .sum::<f64>()
        };
        close([on(0), on(g.ny), 0.0], [-1250.0, -1250.0, 0.0], 1e-9);
        // The wall is held through its pick; the box left in `region` is not used.
        assert!((0..g.nodes()).any(|n| g.node_ijk(n)[0] == 0 && p.fixed[3 * n]));
        let mid = g.node(10, 5, 2);
        assert!(!p.fixed[3 * mid]);
    }

    #[test]
    fn a_diagonal_edge_picks_only_points_near_it() {
        let mut d = block();
        // Across the top face from corner to corner: its box is the whole top.
        let (a, b) = ([0.0, 0.1, 0.0], [0.2, 0.1, 0.05]);
        d.loads[0].picks = vec![Place::Edge { a, b }];
        let built = d.build(LIMIT).unwrap();
        let p = &built.problem;
        let g = p.grid;
        let on: Vec<usize> = (0..g.nodes())
            .filter(|&n| p.cases[0].force[3 * n + 1] != 0.0)
            .collect();
        assert!(on.len() >= 20, "{}", on.len());
        let along = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
        let l2: f64 = along.iter().map(|v| v * v).sum();
        for &n in &on {
            let x = g.node_ijk(n).map(|v| v as f64 * g.h);
            let t = (0..3).map(|k| (x[k] - a[k]) * along[k]).sum::<f64>() / l2;
            let q: [f64; 3] = std::array::from_fn(|k| a[k] + t.clamp(0.0, 1.0) * along[k]);
            let dist = (0..3).map(|k| (x[k] - q[k]).powi(2)).sum::<f64>().sqrt();
            assert!(dist <= 0.76 * g.h, "{x:?} is {dist} from the edge");
        }
        // The top face has (nx + 1) * (nz + 1) points; the edge takes a small share.
        assert!(on.len() < (g.nx + 1) * (g.nz + 1) / 2, "{}", on.len());
        close(total(p, 0), [0.0, -2500.0, 0.0], 1e-9);
    }

    #[test]
    fn a_slanted_flat_patch_picks_only_points_on_it() {
        let mut d = block();
        // A plane through the block's corner edge at 45 degrees, inside its box.
        let s = 0.5f64.sqrt();
        d.loads[0].picks = vec![Place::Plane {
            region: Region {
                min: [0.15, 0.05, 0.0],
                max: [0.2, 0.1, 0.05],
            },
            point: [0.2, 0.05, 0.0],
            normal: [s, s, 0.0],
        }];
        let built = d.build(LIMIT).unwrap();
        let p = &built.problem;
        let g = p.grid;
        for n in (0..g.nodes()).filter(|&n| p.cases[0].force[3 * n + 1] != 0.0) {
            let x = g.node_ijk(n).map(|v| v as f64 * g.h);
            let off = (x[0] - 0.2) * s + (x[1] - 0.05) * s;
            assert!(off.abs() <= 0.76 * g.h, "{x:?}");
        }
    }

    #[test]
    fn roller_on_two_faces_holds_each_face_normal() {
        let mut d = block();
        d.supports[0].kind = SupportKind::Roller;
        d.supports[0].fix = [false; 3];
        // The x = 0 wall and the y = 0 floor: x held on the wall, y on the floor.
        let wall = Region {
            min: [0.0, 0.02, 0.0],
            max: [0.0, 0.08, 0.05],
        };
        let floor = Region {
            min: [0.05, 0.0, 0.0],
            max: [0.15, 0.0, 0.05],
        };
        d.supports[0].picks = vec![Place::Region(wall), Place::Region(floor)];
        d.supports.push(Support {
            name: "Pin".into(),
            region: Region {
                min: [0.2, 0.1, 0.0],
                max: [0.2, 0.1, 0.05],
            },
            fix: [true; 3],
            kind: SupportKind::Pin,
            faces: None,
            picks: vec![],
        });
        let b = d.build(LIMIT).unwrap();
        let g = b.problem.grid;
        let fixed =
            |i: usize, j: usize, k: usize, a: usize| b.problem.fixed[3 * g.node(i, j, k) + a];
        assert!(fixed(0, 5, 2, 0) && !fixed(0, 5, 2, 1));
        assert!(fixed(10, 0, 2, 1) && !fixed(10, 0, 2, 0));
    }

    #[test]
    fn picked_places_must_be_usable_numbers() {
        let mut d = block();
        d.supports[0].picks = vec![Place::Region(Region {
            min: [f64::NAN, 0.0, 0.0],
            max: [0.0, 0.1, 0.05],
        })];
        assert_eq!(
            d.build(LIMIT).err(),
            Some(BuildError::BadNumber(d.supports[0].name.clone()))
        );
        let mut d = block();
        d.loads[0].picks = vec![Place::Edge {
            a: [0.2, 0.0, 0.0],
            b: [0.2, f64::INFINITY, 0.0],
        }];
        assert_eq!(
            d.build(LIMIT).err(),
            Some(BuildError::BadNumber(d.loads[0].name.clone()))
        );
    }

    #[test]
    fn a_modelled_part_needs_places_picked() {
        let mut d = block();
        d.cad = Some(crate::cad::Model::default());
        let e = d.build(LIMIT).err().unwrap();
        assert_eq!(
            e.to_string(),
            format!("Fixture \"{}\" has no places picked.", d.supports[0].name)
        );
        d.supports[0].picks = vec![Place::Region(d.supports[0].region)];
        let e = d.build(LIMIT).err().unwrap();
        assert_eq!(
            e.to_string(),
            format!("Load \"{}\" has no places picked.", d.loads[0].name)
        );
    }

    #[test]
    fn roller_holds_only_the_face_normal() {
        let mut d = block();
        d.supports[0].kind = SupportKind::Roller;
        d.supports[0].fix = [false; 3];
        // Something else must hold the part against sliding and turning.
        d.supports.push(Support {
            name: "Pin".into(),
            region: Region {
                min: [0.2, 0.1, 0.0],
                max: [0.2, 0.1, 0.05],
            },
            fix: [true; 3],
            kind: SupportKind::Pin,
            faces: None,
            picks: vec![],
        });
        let b = d.build(LIMIT).unwrap();
        let g = b.problem.grid;
        let held = |a: usize| {
            (0..g.nodes())
                .filter(|&n| b.problem.fixed[3 * n + a])
                .count()
        };
        // The wall is the x = 0 face: only x is held on it (plus points with no material).
        let on_wall = (0..g.nodes()).filter(|&n| g.node_ijk(n)[0] == 0).count();
        assert!(held(0) >= on_wall);
        assert!(held(1) < on_wall && held(2) < on_wall);
        assert!(
            b.warnings
                .iter()
                .filter(|w| w.starts_with("Roller supports hold"))
                .count()
                == 1
        );
    }

    #[test]
    fn files_round_trip_with_model() {
        use crate::cad::*;
        let mut d = Design::empty();
        let sketch = Sketch {
            plane: Plane::front(),
            on: "Front".into(),
            points: vec![[0.0, 0.0], [0.1, 0.0], [0.1, 0.05], [0.0, 0.05]],
            entities: (0..4)
                .map(|i| Entity::Line {
                    a: i,
                    b: (i + 1) % 4,
                    construction: false,
                })
                .collect(),
            constraints: vec![
                Constraint::Horizontal(0),
                Constraint::Length { e: 0, value: 0.1 },
            ],
        };
        d.cad = Some(Model {
            features: vec![
                Node {
                    name: "Sketch 1".into(),
                    suppressed: false,
                    feature: Feature::Sketch(sketch),
                },
                Node {
                    name: "Extrude 1".into(),
                    suppressed: false,
                    feature: Feature::Extrude {
                        sketch: 0,
                        depth: 0.02,
                        end: EndCondition::Blind,
                        reverse: false,
                        draft_deg: 0.0,
                        cut: false,
                    },
                },
            ],
            resolution: 160,
        });
        d.history.push(Study {
            kind: "beam".into(),
            title: "Deflection".into(),
            when: "2026-12-12".into(),
            inputs: vec![("Load".into(), "10 N".into())],
            rows: vec![("Tip".into(), "1 mm".into())],
            curves: vec![StudyCurve {
                title: "t".into(),
                x_label: "x".into(),
                y_label: "y".into(),
                lines: vec![("a".into(), vec![[0.0, 1.0]])],
                log: [true, false],
            }],
            warnings: vec![],
            assumptions: vec![],
            valid: true,
            picture_png: Some("AAAA".into()),
        });
        d.solids.push(Solid {
            part: crate::mesh::Part::new("m", vec![]),
            role: Role::Keep,
            from_model: true,
        });
        let back = Design::from_json(&d.to_json()).unwrap();
        assert_eq!(back.cad, d.cad);
        assert_eq!(back.history, d.history);
        assert_eq!(back.version, 3);
        assert!(back.solids[0].from_model);
    }

    #[test]
    fn study_curves_saved_before_log_axes_load_as_linear() {
        let json = r#"{"title":"t","x_label":"x","y_label":"y","lines":[["a",[[1.0,2.0]]]]}"#;
        let c: crate::cad::StudyCurve = serde_json::from_str(json).unwrap();
        assert_eq!(c.log, [false, false]);
        assert_eq!(c.lines[0].1, vec![[1.0, 2.0]]);
    }
}
