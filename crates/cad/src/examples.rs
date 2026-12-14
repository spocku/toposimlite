//! Ready-made parts built from a feature tree, each with a support and a load on its faces.
//! They sit beside `Design::examples()`, which are drawn from shapes.
use crate::build::{apply, rebuild};
use topo_core::cad::{EndCondition, Entity, Feature, HoleKind, Model, Node, Plane, Sketch};
use topo_core::design::{Faces, Load, LoadKind, Place, Region, Support, SupportKind};
use topo_core::Design;

fn node(name: &str, feature: Feature) -> Node {
    Node {
        name: name.into(),
        suppressed: false,
        feature,
    }
}

/// A closed outline of straight lines through `points`, in order.
fn outline(plane: Plane, on: &str, points: Vec<[f64; 2]>) -> Feature {
    let n = points.len();
    Feature::Sketch(Sketch {
        plane,
        on: on.into(),
        points,
        entities: (0..n)
            .map(|i| Entity::Line {
                a: i,
                b: (i + 1) % n,
                construction: false,
            })
            .collect(),
        constraints: vec![],
    })
}

fn extrude(sketch: usize, depth: f64) -> Feature {
    Feature::Extrude {
        sketch,
        depth,
        end: EndCondition::Blind,
        reverse: false,
        draft_deg: 0.0,
        cut: false,
    }
}

/// The smooth face around `seed` (model coordinates), turned less than 20 degrees from it.
fn face(d: &Design, seed: [f64; 3]) -> Place {
    Place::Faces(Faces {
        solid: 0,
        seed: std::array::from_fn(|a| seed[a] + d.model_offset[a]),
        angle: 30.0,
        spread: 20.0,
    })
}

const NOWHERE: Region = Region {
    min: [0.0; 3],
    max: [0.0; 3],
};

/// Builds the model into a design, held on the face at `fixed` and pushed with `force`
/// (newtons) on the face at `pushed`.
fn part(
    name: &str,
    features: Vec<Node>,
    cells: usize,
    fixed: [f64; 3],
    pushed: [f64; 3],
    force: [f64; 3],
) -> Design {
    let model = Model {
        features,
        resolution: 160,
    };
    let mut d = Design::empty();
    d.name = name.into();
    d.cells = cells;
    let built = rebuild(&model);
    d.cad = Some(model);
    apply(&mut d, &built);
    d.supports.push(Support {
        name: "Fixed face".into(),
        region: NOWHERE,
        fix: [true; 3],
        kind: SupportKind::Fixed,
        faces: None,
        picks: vec![face(&d, fixed)],
    });
    d.loads.push(Load {
        name: "Force".into(),
        region: NOWHERE,
        kind: LoadKind::Force(force),
        case: 0,
        faces: None,
        picks: vec![face(&d, pushed)],
    });
    d
}

/// Wall bracket: an L section extruded 30 mm, a rounded inside corner and a through hole in
/// each leg. Held on the back of the upright, pushed down on the end of the foot.
fn bracket() -> Design {
    let (t, foot, height, width) = (0.008, 0.06, 0.05, 0.03);
    let features = vec![
        node(
            "Sketch 1",
            outline(
                Plane::front(),
                "Front",
                vec![
                    [0.0, 0.0],
                    [foot, 0.0],
                    [foot, t],
                    [t, t],
                    [t, height],
                    [0.0, height],
                ],
            ),
        ),
        node("Extrude 1", extrude(0, width)),
        node(
            "Fillet 1",
            Feature::Fillet {
                edges: vec![[t, t, width / 2.0]],
                radius: 0.005,
            },
        ),
        node(
            "Hole 1",
            Feature::Hole {
                at: [0.04, t, width / 2.0],
                normal: [0.0, 1.0, 0.0],
                diameter: 0.008,
                depth: None,
                kind: HoleKind::Simple,
            },
        ),
        node(
            "Hole 2",
            Feature::Hole {
                at: [t, 0.034, width / 2.0],
                normal: [1.0, 0.0, 0.0],
                diameter: 0.008,
                depth: None,
                kind: HoleKind::Simple,
            },
        ),
    ];
    part(
        "Bracket with holes",
        features,
        80,
        [0.0, 0.03, width / 2.0],
        [0.054, t, width / 2.0],
        [0.0, -500.0, 0.0],
    )
}

/// Shaft with a flange: a stepped outline turned about the y axis, six counterbored bolt
/// holes in a circle. Held under the flange, pushed sideways at the shaft's end.
fn flanged_shaft() -> Design {
    let (flange_r, flange_t, shaft_r, length) = (0.04, 0.008, 0.012, 0.06);
    let features = vec![
        node(
            "Sketch 1",
            outline(
                Plane::front(),
                "Front",
                vec![
                    [0.0, 0.0],
                    [flange_r, 0.0],
                    [flange_r, flange_t],
                    [shaft_r, flange_t],
                    [shaft_r, length],
                    [0.0, length],
                ],
            ),
        ),
        // The axis: the outline's edge on x = 0 (points 5 to 0).
        node(
            "Revolve 1",
            Feature::Revolve {
                sketch: 0,
                axis: 5,
                degrees: 360.0,
                cut: false,
            },
        ),
        node(
            "Hole 1",
            Feature::Hole {
                at: [0.028, flange_t, 0.0],
                normal: [0.0, 1.0, 0.0],
                diameter: 0.006,
                depth: None,
                kind: HoleKind::Counterbore {
                    diameter: 0.01,
                    depth: 0.003,
                },
            },
        ),
        node(
            "Circular pattern 1",
            Feature::CircularPattern {
                features: vec![2],
                point: [0.0; 3],
                axis: [0.0, 1.0, 0.0],
                count: 6,
                degrees: 360.0,
            },
        ),
    ];
    part(
        "Flanged shaft",
        features,
        80,
        [0.02, 0.0, 0.02],
        [0.0, length, 0.0],
        [300.0, 0.0, 0.0],
    )
}

/// An 80 × 50 × 30 mm box hollowed to 3 mm walls, open at the top. Held on its floor,
/// pushed in on one long side.
fn shelled_box() -> Design {
    let (x, z, h) = (0.04, 0.025, 0.03);
    let features = vec![
        node(
            "Sketch 1",
            outline(
                Plane::top(),
                "Top",
                vec![[-x, -z], [x, -z], [x, z], [-x, z]],
            ),
        ),
        node("Extrude 1", extrude(0, h)),
        node(
            "Shell 1",
            Feature::Shell {
                open_faces: vec![[0.0, h, 0.0]],
                thickness: 0.003,
            },
        ),
    ];
    part(
        "Shelled box",
        features,
        96,
        [0.0, 0.0, 0.0],
        [0.0, h / 2.0, z],
        [0.0, 0.0, -200.0],
    )
}

/// Names of the ready-made parts, in order. Listing them builds nothing.
pub const NAMES: [&str; 3] = ["Bracket with holes", "Flanged shaft", "Shelled box"];

/// The ready-made part called `name`, built (each takes a rebuild of about a sixth of a second).
pub fn example(name: &str) -> Option<Design> {
    match NAMES.iter().position(|n| *n == name)? {
        0 => Some(bracket()),
        1 => Some(flanged_shaft()),
        _ => Some(shelled_box()),
    }
}

/// The ready-made parts made from a feature tree: a bracket, a flanged shaft and a box.
/// Builds all three; to list them, use [`NAMES`].
pub fn examples() -> Vec<Design> {
    NAMES.iter().filter_map(|n| example(n)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn every_example_builds_without_warnings() {
        for d in examples() {
            let model = d.cad.as_ref().expect("a model");
            let t = std::time::Instant::now();
            let b = rebuild(model);
            let ms = t.elapsed().as_secs_f64() * 1e3;
            println!(
                "{}: rebuilt in {ms:.0} ms, {} triangles, volume {:.3e} m3",
                d.name,
                b.tris.len(),
                b.volume
            );
            assert!(b.errors.is_empty(), "{}: {:?}", d.name, b.errors);
            assert!(!b.tris.is_empty(), "{}", d.name);
            assert!(
                topo_core::mesh::check(&b.tris).closed(),
                "{}: not closed",
                d.name
            );
            assert_eq!(d.solids.iter().filter(|s| s.from_model).count(), 1);
            let built = d
                .build(5_000_000)
                .unwrap_or_else(|e| panic!("{}: {e}", d.name));
            assert!(
                built.warnings.is_empty(),
                "{}: {:?}",
                d.name,
                built.warnings
            );
            // Volumes worked out by hand from the dimensions above.
            let want = match d.name.as_str() {
                // L section, plus the corner fill of the fillet, less two 8 mm holes.
                "Bracket with holes" => {
                    (0.06 * 0.008 + 0.008 * 0.042) * 0.03
                        + 0.005f64.powi(2) * (1.0 - PI / 4.0) * 0.03
                        - 2.0 * PI * 0.004f64.powi(2) * 0.008
                }
                // Flange and shaft, less six counterbored holes.
                "Flanged shaft" => {
                    PI * 0.04f64.powi(2) * 0.008 + PI * 0.012f64.powi(2) * 0.052
                        - 6.0 * PI * (0.003f64.powi(2) * 0.005 + 0.005f64.powi(2) * 0.003)
                }
                // Box less its open-topped hollow.
                _ => 0.08 * 0.05 * 0.03 - 0.074 * 0.044 * 0.027,
            };
            assert!(
                (b.volume / want - 1.0).abs() < 0.03,
                "{}: {} vs {want}",
                d.name,
                b.volume
            );
            assert!(d.history.is_empty() && !d.supports.is_empty() && !d.loads.is_empty());
        }
        let names: Vec<String> = examples().into_iter().map(|d| d.name).collect();
        assert_eq!(names, NAMES);
        assert!(example("No such part").is_none());
    }
}
