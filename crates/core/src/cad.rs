//! Parametric model data: sketches, features and saved studies. Evaluated by `topo-cad`.
use serde::{Deserialize, Serialize};

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// A drawing plane: an origin and two perpendicular unit axes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plane {
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
}

impl Plane {
    pub fn front() -> Self {
        Self {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
        }
    }
    pub fn top() -> Self {
        Self {
            origin: [0.0; 3],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 0.0, -1.0],
        }
    }
    pub fn right() -> Self {
        Self {
            origin: [0.0; 3],
            x: [0.0, 0.0, -1.0],
            y: [0.0, 1.0, 0.0],
        }
    }
    pub fn normal(&self) -> [f64; 3] {
        cross(self.x, self.y)
    }
    pub fn to_world(&self, p: [f64; 2]) -> [f64; 3] {
        std::array::from_fn(|a| self.origin[a] + p[0] * self.x[a] + p[1] * self.y[a])
    }
    /// (u, v, height along the normal).
    pub fn to_local(&self, p: [f64; 3]) -> [f64; 3] {
        let d = sub(p, self.origin);
        [dot(d, self.x), dot(d, self.y), dot(d, self.normal())]
    }
    /// The plane moved `d` along its normal.
    pub fn offset(&self, d: f64) -> Plane {
        let n = self.normal();
        Plane {
            origin: std::array::from_fn(|a| self.origin[a] + d * n[a]),
            ..self.clone()
        }
    }
}

/// Points are indices into `Sketch::points`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Entity {
    Line {
        a: usize,
        b: usize,
        construction: bool,
    },
    Circle {
        c: usize,
        r: f64,
        construction: bool,
    },
    /// Counter-clockwise from `a` to `b` about `c`.
    Arc {
        c: usize,
        a: usize,
        b: usize,
        construction: bool,
    },
    Spline {
        pts: Vec<usize>,
        construction: bool,
    },
    Point {
        p: usize,
    },
}

/// Point indices for point constraints, entity indices otherwise.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Constraint {
    Coincident(usize, usize),
    OnEntity(usize, usize),
    Horizontal(usize),
    Vertical(usize),
    Parallel(usize, usize),
    Perpendicular(usize, usize),
    Tangent(usize, usize),
    Equal(usize, usize),
    Concentric(usize, usize),
    Fixed(usize),
    Midpoint(usize, usize),
    Distance { a: usize, b: usize, value: f64 },
    HDistance { a: usize, b: usize, value: f64 },
    VDistance { a: usize, b: usize, value: f64 },
    Length { e: usize, value: f64 },
    Radius { e: usize, value: f64 },
    Diameter { e: usize, value: f64 },
    Angle { a: usize, b: usize, degrees: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sketch {
    pub plane: Plane,
    /// Name of the plane or face this sketch sits on, for display.
    pub on: String,
    pub points: Vec<[f64; 2]>,
    pub entities: Vec<Entity>,
    pub constraints: Vec<Constraint>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EndCondition {
    Blind,
    ThroughAll,
    MidPlane,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HoleKind {
    Simple,
    Counterbore { diameter: f64, depth: f64 },
    Countersink { diameter: f64, degrees: f64 },
}

/// `sketch`, `profile`, `path` and `features` index `Model::features`; `axis` is an entity
/// index (a construction line) in that sketch. Edge and face picks are world points on the
/// edge or face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Feature {
    Sketch(Sketch),
    Plane(Plane),
    Extrude {
        sketch: usize,
        depth: f64,
        end: EndCondition,
        reverse: bool,
        draft_deg: f64,
        cut: bool,
    },
    Revolve {
        sketch: usize,
        axis: usize,
        degrees: f64,
        cut: bool,
    },
    Sweep {
        profile: usize,
        path: usize,
        cut: bool,
    },
    Loft {
        profiles: Vec<usize>,
        cut: bool,
    },
    Fillet {
        edges: Vec<[f64; 3]>,
        radius: f64,
    },
    Chamfer {
        edges: Vec<[f64; 3]>,
        distance: f64,
    },
    Shell {
        open_faces: Vec<[f64; 3]>,
        thickness: f64,
    },
    Hole {
        at: [f64; 3],
        normal: [f64; 3],
        diameter: f64,
        depth: Option<f64>,
        kind: HoleKind,
    },
    LinearPattern {
        features: Vec<usize>,
        dir: [f64; 3],
        count: usize,
        spacing: f64,
    },
    CircularPattern {
        features: Vec<usize>,
        point: [f64; 3],
        axis: [f64; 3],
        count: usize,
        degrees: f64,
    },
    Mirror {
        features: Vec<usize>,
        plane: Plane,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub name: String,
    pub suppressed: bool,
    pub feature: Feature,
}

fn default_resolution() -> usize {
    160
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Model {
    pub features: Vec<Node>,
    /// Cells along the longest edge when the model becomes voxels.
    #[serde(default = "default_resolution")]
    pub resolution: usize,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            features: vec![],
            resolution: default_resolution(),
        }
    }
}

/// A saved result of a virtual test, kept in the project history.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Study {
    pub kind: String,
    pub title: String,
    pub when: String,
    pub inputs: Vec<(String, String)>,
    pub rows: Vec<(String, String)>,
    pub curves: Vec<StudyCurve>,
    pub warnings: Vec<String>,
    pub assumptions: Vec<String>,
    pub valid: bool,
    /// Base64 PNG (see `mesh::base64::encode`).
    pub picture_png: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudyCurve {
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    pub lines: Vec<(String, Vec<[f64; 2]>)>,
    /// Whether the x and y axes are drawn on a log scale (an S-N curve). Absent in files
    /// saved before it: linear.
    #[serde(default)]
    pub log: [bool; 2],
}
