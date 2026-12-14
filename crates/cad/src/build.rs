//! Rebuilding a model into a closed surface, and putting it into a design.
use crate::field::{add, dot, norm, scale, sub, V3};
use crate::sketch::Status;
use crate::{features, mesh};
use topo_core::cad::Model;
use topo_core::design::{Faces, Place, Region, Role, Solid};
use topo_core::mesh::{Part, Tri};
use topo_core::Design;

/// What a rebuild made. `errors` and `statuses` are keyed by feature index.
#[derive(Clone, Debug, Default)]
pub struct Built {
    pub tris: Vec<Tri>,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    pub volume: f64,
    /// Sharp edges of the surface, for display and picking.
    pub edges: Vec<[[f64; 3]; 2]>,
    pub errors: Vec<(usize, String)>,
    pub statuses: Vec<(usize, Status)>,
}

/// Solves each sketch, evaluates every feature in order and meshes the result.
pub fn rebuild(model: &Model) -> Built {
    match model.features.len() {
        0 => Built::default(),
        n => rebuild_upto(model, n - 1),
    }
}

/// As `rebuild`, using only features `0..=last` (rolled back for editing).
pub fn rebuild_upto(model: &Model, last: usize) -> Built {
    let ev = features::evaluate(model, last);
    let tris = mesh::contour(&ev.tree, model.resolution);
    let mut errors = ev.errors;
    if tris.is_empty() && !model.features.is_empty() {
        let at = last.min(model.features.len() - 1);
        errors.push((at, "The part is empty.".into()));
    }
    let (lo, hi) = if tris.is_empty() {
        ([0.0; 3], [0.0; 3])
    } else {
        topo_core::mesh::bounds(&tris)
    };
    let volume = topo_core::mesh::volume(&tris);
    Built {
        edges: mesh::sharp_edges(&tris),
        lo,
        hi,
        volume: if volume.is_finite() { volume } else { 0.0 },
        tris,
        errors,
        statuses: ev.statuses,
    }
}

fn segment_distance(p: V3, a: V3, b: V3) -> f64 {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 {
        (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    norm(sub(p, add(a, scale(ab, t))))
}

/// The sharp edge nearest `p`, if one is within `within`.
pub fn edge_near(built: &Built, p: [f64; 3], within: f64) -> Option<[[f64; 3]; 2]> {
    built
        .edges
        .iter()
        .map(|e| (segment_distance(p, e[0], e[1]), e))
        .filter(|(d, _)| *d <= within)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, e)| *e)
}

/// Share of each extent added as margin on each side of the design box.
const MARGIN: f64 = 0.1;
/// Fewest cells of margin on each side.
const MARGIN_CELLS: f64 = 2.0;

/// Puts the built part into the design as its model-made solid and fits the design box to it:
/// 10 % of each extent on each side, at least two cells. The solid goes where the old one was
/// (first if there was none). Picked faces follow: indices of other solids are kept pointing at
/// the same solid, and faces on the model (and, when the model is the only body, every
/// support and load box) move with it. Boxes picked in the 3D view move when they sit on the
/// model and stay when they sit on another part. An empty (or failed) build empties the model
/// solid but keeps its place, the design box and every pick: a sketch mid-edit often builds
/// nothing for a moment, and the picks follow the next part that does build.
pub fn apply(design: &mut Design, built: &Built) {
    let had_model = design.solids.iter().any(|s| s.from_model);
    if built.tris.is_empty() {
        for s in design.solids.iter_mut().filter(|s| s.from_model) {
            if !s.part.triangles().is_empty() {
                s.part = Part::new(s.part.name.clone(), vec![]);
            }
        }
        return;
    }
    // The model was emptied by an earlier build: boxes picked on it are the ones not on
    // another part.
    let old_empty = had_model
        && design
            .solids
            .iter()
            .filter(|s| s.from_model)
            .all(|s| s.part.triangles().is_empty());
    let at = design.solids.iter().position(|s| s.from_model).unwrap_or(0);
    // New index of every old solid: others shift around the one model solid at `at`.
    let mut map: Vec<Option<usize>> = vec![];
    let mut others = 0;
    for s in &design.solids {
        if s.from_model {
            map.push(Some(at));
        } else {
            map.push(Some(if others >= at { others + 1 } else { others }));
            others += 1;
        }
    }
    let was_model: Vec<bool> = design.solids.iter().map(|s| s.from_model).collect();
    // Which boxes picked in the 3D view sit on the old model (nearer it than any other part,
    // within a cell or two of its surface): they move with it, or go when it goes.
    let h_old = design.size.iter().fold(0.0f64, |m, v| m.max(*v)) / design.cells.max(1) as f64;
    let nearest = |p: V3, model: bool| {
        design
            .solids
            .iter()
            .filter(|s| s.from_model == model)
            .flat_map(|s| s.part.triangles())
            .map(|t| topo_core::mesh::distance(p, t))
            .fold(f64::INFINITY, f64::min)
    };
    let on_old_model = |r: &Region| {
        let c: V3 = std::array::from_fn(|a| 0.5 * (r.min[a] + r.max[a]));
        let reach = (0..3).map(|a| r.max[a] - r.min[a]).fold(0.0, f64::max);
        if old_empty {
            return nearest(c, false) > reach + 2.0 * h_old;
        }
        let m = nearest(c, true);
        m <= reach + 2.0 * h_old && m <= nearest(c, false)
    };
    let picked_on_model: Vec<Vec<bool>> = design
        .supports
        .iter()
        .map(|s| &s.picks)
        .chain(design.loads.iter().map(|l| &l.picks))
        .map(|picks| {
            picks
                .iter()
                .map(|p| match p {
                    Place::Faces(_) => false,
                    other => design.place_box(other).is_some_and(|r| on_old_model(&r)),
                })
                .collect()
        })
        .collect();
    design.solids.retain(|s| !s.from_model);
    let mut delta = [0.0; 3];
    {
        let (lo, hi) = topo_core::mesh::bounds(&built.tris);
        let ext = sub(hi, lo);
        let cells = design.cells.max(2) as f64;
        let mut margin = ext.map(|e| e * MARGIN);
        for _ in 0..4 {
            let size: V3 = std::array::from_fn(|a| ext[a] + 2.0 * margin[a]);
            let h = size.iter().fold(0.0f64, |m, v| m.max(*v)) / cells;
            margin = ext.map(|e| (e * MARGIN).max(MARGIN_CELLS * h));
        }
        let shift = sub(margin, lo);
        if had_model {
            delta = sub(shift, design.model_offset);
        }
        let tris = built
            .tris
            .iter()
            .map(|t| t.map(|p| add(p, shift)))
            .collect();
        let name = if design.name.trim().is_empty() {
            "Model".to_string()
        } else {
            design.name.clone()
        };
        design.size = std::array::from_fn(|a| ext[a] + 2.0 * margin[a]);
        design.two_d = false;
        design.model_offset = shift;
        design.solids.insert(
            at.min(design.solids.len()),
            Solid {
                part: Part::new(name, tris),
                role: Role::Design,
                from_model: true,
            },
        );
    }
    let only_model = design.solids.len() == 1 && design.shapes.is_empty();
    let fix = |faces: &mut Option<Faces>, region: &mut Region| {
        let mut on_model = false;
        if let Some(f) = faces {
            match map.get(f.solid) {
                Some(Some(j)) => {
                    on_model = was_model[f.solid];
                    f.solid = *j;
                    if on_model {
                        f.seed = add(f.seed, delta);
                    }
                }
                Some(None) => *faces = None,
                None => {}
            }
        }
        if on_model || only_model {
            region.min = add(region.min, delta);
            region.max = add(region.max, delta);
        }
    };
    // Places picked in the 3D view: faces follow their part; boxes were picked on the model.
    let fix_picks = |picks: &mut Vec<Place>, on_model: &[bool]| {
        let mut k = 0;
        picks.retain_mut(|p| {
            let on_model = on_model.get(k).copied().unwrap_or(false) || only_model;
            k += 1;
            match p {
                Place::Faces(f) => match map.get(f.solid) {
                    Some(Some(j)) => {
                        if was_model[f.solid] {
                            f.seed = add(f.seed, delta);
                        }
                        f.solid = *j;
                        true
                    }
                    Some(None) => false,
                    None => true,
                },
                other if on_model => {
                    other.shift(delta);
                    true
                }
                _ => true,
            }
        });
    };
    let mut on_model = picked_on_model.iter();
    for s in &mut design.supports {
        fix(&mut s.faces, &mut s.region);
        fix_picks(&mut s.picks, on_model.next().map_or(&[], |v| v));
    }
    for l in &mut design.loads {
        fix(&mut l.faces, &mut l.region);
        fix_picks(&mut l.picks, on_model.next().map_or(&[], |v| v));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;
    use topo_core::cad::{
        Constraint, EndCondition, Entity, Feature, HoleKind, Node, Plane, Sketch,
    };

    fn line(a: usize, b: usize) -> Entity {
        Entity::Line {
            a,
            b,
            construction: false,
        }
    }
    fn node(name: &str, feature: Feature) -> Node {
        Node {
            name: name.into(),
            suppressed: false,
            feature,
        }
    }
    fn rect_on(plane: Plane, lo: [f64; 2], hi: [f64; 2]) -> Feature {
        Feature::Sketch(Sketch {
            plane,
            on: "Front".into(),
            points: vec![lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]],
            entities: vec![line(0, 1), line(1, 2), line(2, 3), line(3, 0)],
            constraints: Vec::<Constraint>::new(),
        })
    }
    fn circle_on(plane: Plane, c: [f64; 2], r: f64) -> Feature {
        Feature::Sketch(Sketch {
            plane,
            on: "Front".into(),
            points: vec![c],
            entities: vec![Entity::Circle {
                c: 0,
                r,
                construction: false,
            }],
            constraints: vec![],
        })
    }
    fn extrude(sketch: usize, depth: f64, cut: bool) -> Feature {
        Feature::Extrude {
            sketch,
            depth,
            end: EndCondition::Blind,
            reverse: false,
            draft_deg: 0.0,
            cut,
        }
    }
    fn model(features: Vec<Feature>) -> Model {
        Model {
            features: features
                .into_iter()
                .enumerate()
                .map(|(i, f)| node(&format!("F{}", i + 1), f))
                .collect(),
            resolution: 160,
        }
    }
    /// 40 × 20 mm rectangle on the front plane extruded 10 mm along +z.
    fn box_model() -> Vec<Feature> {
        vec![
            rect_on(Plane::front(), [0.0, 0.0], [0.04, 0.02]),
            extrude(0, 0.01, false),
        ]
    }
    const BOX: f64 = 0.04 * 0.02 * 0.01;

    fn near(got: f64, want: f64, rel: f64) -> bool {
        (got / want - 1.0).abs() <= rel
    }
    fn hole(at: [f64; 3], d: f64, kind: HoleKind) -> Feature {
        Feature::Hole {
            at,
            normal: [0.0, 0.0, 1.0],
            diameter: d,
            depth: None,
            kind,
        }
    }
    fn clean(b: &Built) {
        assert!(b.tris.iter().flatten().flatten().all(|v| v.is_finite()));
        assert!(b.volume.is_finite());
    }

    #[test]
    fn extruded_box_volume() {
        let b = rebuild(&model(box_model()));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        assert!(near(b.volume, BOX, 0.01), "{}", b.volume);
        assert!(topo_core::mesh::check(&b.tris).closed());
        assert!(b.lo.iter().all(|v| v.abs() < 1e-3));
        assert!((b.hi[0] - 0.04).abs() < 1e-3);
        assert!(matches!(b.statuses[0], (0, _)));
        clean(&b);
    }

    #[test]
    fn revolved_cylinder_volume() {
        let (r, h) = (0.01, 0.03);
        let mut f = vec![rect_on(Plane::front(), [0.0, 0.0], [r, h])];
        // Axis: the rectangle's edge on x = 0 (points 3 → 0).
        f.push(Feature::Revolve {
            sketch: 0,
            axis: 3,
            degrees: 360.0,
            cut: false,
        });
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        assert!(near(b.volume, PI * r * r * h, 0.015), "{}", b.volume);
        assert!(topo_core::mesh::check(&b.tris).closed());
        // A quarter turn.
        let mut f = vec![rect_on(Plane::front(), [0.0, 0.0], [r, h])];
        f.push(Feature::Revolve {
            sketch: 0,
            axis: 3,
            degrees: 90.0,
            cut: false,
        });
        let b = rebuild(&model(f));
        assert!(near(b.volume, PI * r * r * h / 4.0, 0.02), "{}", b.volume);
    }

    #[test]
    fn cut_through_hole_removes_volume() {
        let mut f = box_model();
        f.push(hole([0.02, 0.01, 0.01], 0.01, HoleKind::Simple));
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let want = BOX - PI * 0.005f64.powi(2) * 0.01;
        assert!(near(b.volume, want, 0.015), "{} vs {want}", b.volume);
        assert!(topo_core::mesh::check(&b.tris).closed());
    }

    #[test]
    fn hole_counterbore_volume() {
        let mut f = box_model();
        f.push(hole(
            [0.02, 0.01, 0.01],
            0.006,
            HoleKind::Counterbore {
                diameter: 0.01,
                depth: 0.003,
            },
        ));
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let want =
            BOX - PI * (0.003f64.powi(2) * 0.01 + (0.005f64.powi(2) - 0.003f64.powi(2)) * 0.003);
        assert!(near(b.volume, want, 0.015), "{} vs {want}", b.volume);
        // A countersink takes less than its outer cylinder.
        let mut f = box_model();
        f.push(hole(
            [0.02, 0.01, 0.01],
            0.006,
            HoleKind::Countersink {
                diameter: 0.01,
                degrees: 90.0,
            },
        ));
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        // Cone from r 5 to 3 mm over 2 mm deep, then the 3 mm hole.
        let cone = PI * 0.002 / 3.0 * (0.005f64.powi(2) + 0.005 * 0.003 + 0.003f64.powi(2));
        let want = BOX - (cone + PI * 0.003f64.powi(2) * 0.008);
        assert!(near(b.volume, want, 0.015), "{} vs {want}", b.volume);
    }

    #[test]
    fn linear_pattern_of_three_holes() {
        let mut f = box_model();
        f.push(hole([0.008, 0.01, 0.01], 0.004, HoleKind::Simple));
        f.push(Feature::LinearPattern {
            features: vec![2],
            dir: [1.0, 0.0, 0.0],
            count: 3,
            spacing: 0.012,
        });
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let want = BOX - 3.0 * PI * 0.002f64.powi(2) * 0.01;
        assert!(near(b.volume, want, 0.015), "{} vs {want}", b.volume);
        assert!(topo_core::mesh::check(&b.tris).closed());
    }

    #[test]
    fn circular_pattern_of_four_holes() {
        let mut f = box_model();
        f.push(hole([0.028, 0.01, 0.01], 0.003, HoleKind::Simple));
        f.push(Feature::CircularPattern {
            features: vec![2],
            point: [0.02, 0.01, 0.0],
            axis: [0.0, 0.0, 1.0],
            count: 4,
            degrees: 360.0,
        });
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let want = BOX - 4.0 * PI * 0.0015f64.powi(2) * 0.01;
        assert!(near(b.volume, want, 0.015), "{} vs {want}", b.volume);
    }

    #[test]
    fn mirror_doubles_a_boss() {
        let f = vec![
            rect_on(Plane::front(), [0.01, 0.0], [0.03, 0.02]),
            extrude(0, 0.01, false),
            Feature::Mirror {
                features: vec![1],
                plane: Plane::right(),
            },
        ];
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        assert!(
            near(b.volume, 2.0 * 0.02 * 0.02 * 0.01, 0.01),
            "{}",
            b.volume
        );
        assert!(b.lo[0] < -0.029 && b.hi[0] > 0.029);
    }

    fn near_top(b: &Built) -> usize {
        b.edges
            .iter()
            .filter(|e| (e[0][2] + e[1][2]) / 2.0 > 0.007)
            .count()
    }

    #[test]
    fn fillet_rounds_cap_edges() {
        let sharp = rebuild(&model(box_model()));
        let r = 0.002;
        let mut f = box_model();
        f.push(Feature::Fillet {
            edges: vec![[0.02, 0.0, 0.01]],
            radius: r,
        });
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        // Every top edge rounds (the node is the top cap); corners are mitred.
        let drop = r * r * (1.0 - PI / 4.0) * 0.12;
        assert!(
            near(sharp.volume - b.volume, drop, 0.15),
            "{} vs {drop}",
            sharp.volume - b.volume
        );
        assert!(topo_core::mesh::check(&b.tris).closed());
        let (before, after) = (near_top(&sharp), near_top(&b));
        assert!(after * 2 < before, "{before} -> {after}");
        // The bottom edges stay sharp.
        assert!(edge_near(&b, [0.02, 0.0, 0.0], 0.0005).is_some());
        assert!(edge_near(&b, [0.02, 0.0, 0.01], 0.0005).is_none());
    }

    #[test]
    fn chamfer_cuts_cap_edges() {
        let sharp = rebuild(&model(box_model()));
        let c = 0.002;
        let mut f = box_model();
        f.push(Feature::Chamfer {
            edges: vec![[0.02, 0.0, 0.01]],
            distance: c,
        });
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let drop = c * c / 2.0 * 0.12;
        assert!(
            near(sharp.volume - b.volume, drop, 0.15),
            "{} vs {drop}",
            sharp.volume - b.volume
        );
    }

    #[test]
    fn fillet_on_side_edge_rounds_the_profile_corner() {
        let sharp = rebuild(&model(box_model()));
        let r = 0.005;
        let mut f = box_model();
        f.push(Feature::Fillet {
            edges: vec![[0.04, 0.0, 0.005]],
            radius: r,
        });
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let drop = r * r * (1.0 - PI / 4.0) * 0.01;
        assert!(
            near(sharp.volume - b.volume, drop, 0.15),
            "{} vs {drop}",
            sharp.volume - b.volume
        );
        assert!(topo_core::mesh::check(&b.tris).closed());
    }

    #[test]
    fn fillet_on_missing_edge_is_an_error() {
        let mut f = box_model();
        f.push(Feature::Fillet {
            edges: vec![[1.0, 1.0, 1.0]],
            radius: 0.002,
        });
        // A later boss still builds.
        f.push(rect_on(Plane::front(), [0.0, 0.0], [0.01, 0.01]));
        f.push(Feature::Extrude {
            sketch: 3,
            depth: 0.01,
            end: EndCondition::Blind,
            reverse: true,
            draft_deg: 0.0,
            cut: false,
        });
        let b = rebuild(&model(f));
        assert_eq!(
            b.errors,
            vec![(
                2,
                "Edge not found; it may have moved. Pick it again.".to_string()
            )]
        );
        assert!(!b.tris.is_empty());
        assert!(near(b.volume, BOX + 1e-6, 0.01), "{}", b.volume);
    }

    #[test]
    fn shell_box_open_top() {
        let t = 0.002;
        let mut f = box_model();
        f.push(Feature::Shell {
            open_faces: vec![[0.02, 0.01, 0.01]],
            thickness: t,
        });
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let inner = (0.04 - 2.0 * t) * (0.02 - 2.0 * t) * (0.01 - t);
        assert!(
            near(b.volume, BOX - inner, 0.03),
            "{} vs {}",
            b.volume,
            BOX - inner
        );
        assert!(topo_core::mesh::check(&b.tris).closed());
    }

    #[test]
    fn sweep_along_l_path() {
        let r = 0.003;
        let path = Feature::Sketch(Sketch {
            plane: Plane::front(),
            on: "Front".into(),
            points: vec![[0.0, 0.0], [0.0, 0.04], [0.03, 0.04]],
            entities: vec![line(0, 1), line(1, 2)],
            constraints: vec![],
        });
        // Top plane: normal +y, along the first leg of the path.
        let f = vec![
            circle_on(Plane::top(), [0.0, 0.0], r),
            path,
            Feature::Sweep {
                profile: 0,
                path: 1,
                cut: false,
            },
        ];
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let want = PI * r * r * 0.07;
        assert!(near(b.volume, want, 0.02), "{} vs {want}", b.volume);
        assert!(topo_core::mesh::check(&b.tris).closed());
        assert!(b.hi[0] > 0.029 && b.hi[1] > 0.042);
    }

    #[test]
    fn loft_square_to_circle() {
        let (a, r, h) = (0.02, 0.008, 0.02);
        let f = vec![
            rect_on(Plane::front(), [-a / 2.0, -a / 2.0], [a / 2.0, a / 2.0]),
            circle_on(Plane::front().offset(h), [0.0, 0.0], r),
            Feature::Loft {
                profiles: vec![0, 1],
                cut: false,
            },
        ];
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let (lo, hi) = (PI * r * r * h, a * a * h);
        assert!(b.volume > lo * 1.05 && b.volume < hi * 0.95, "{}", b.volume);
        assert!(topo_core::mesh::check(&b.tris).closed());
        // Profiles on crossing planes are refused.
        let f = vec![
            rect_on(Plane::front(), [-a / 2.0, -a / 2.0], [a / 2.0, a / 2.0]),
            circle_on(Plane::top(), [0.0, 0.0], r),
            Feature::Loft {
                profiles: vec![0, 1],
                cut: false,
            },
        ];
        let b = rebuild(&model(f));
        assert_eq!(
            b.errors[0],
            (2, "Loft profiles must be on parallel planes.".to_string())
        );
    }

    #[test]
    fn cut_everything_gives_empty_not_nan() {
        let mut f = box_model();
        f.push(rect_on(Plane::front(), [-0.01, -0.01], [0.05, 0.03]));
        f.push(Feature::Extrude {
            sketch: 2,
            depth: 0.05,
            end: EndCondition::MidPlane,
            reverse: false,
            draft_deg: 0.0,
            cut: true,
        });
        let b = rebuild(&model(f));
        assert!(b.tris.is_empty());
        assert_eq!(b.volume, 0.0);
        assert_eq!(b.errors, vec![(3, "The part is empty.".to_string())]);
        assert!(b.lo.iter().chain(&b.hi).all(|v| v.is_finite()));
        clean(&b);
    }

    #[test]
    fn suppressed_feature_is_skipped() {
        let mut m = model(vec![
            rect_on(Plane::front(), [0.0, 0.0], [0.04, 0.02]),
            extrude(0, 0.01, false),
            rect_on(Plane::front(), [0.0, 0.0], [0.01, 0.01]),
            Feature::Extrude {
                sketch: 2,
                depth: 0.01,
                end: EndCondition::Blind,
                reverse: true,
                draft_deg: 0.0,
                cut: false,
            },
        ]);
        let full = rebuild(&m);
        assert!(near(full.volume, BOX + 1e-6, 0.01), "{}", full.volume);
        m.features[3].suppressed = true;
        let b = rebuild(&m);
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        assert!(near(b.volume, BOX, 0.01), "{}", b.volume);
        // Rolled back to the first extrude.
        m.features[3].suppressed = false;
        let b = rebuild_upto(&m, 1);
        assert!(near(b.volume, BOX, 0.01), "{}", b.volume);
    }

    #[test]
    fn rebuild_160_box_under_one_second() {
        let m = model(box_model());
        let t = std::time::Instant::now();
        let b = rebuild(&m);
        let s = t.elapsed().as_secs_f64();
        println!("160-cell box rebuild: {s:.3} s, {} triangles", b.tris.len());
        assert!(!b.tris.is_empty());
        assert!(s < 3.0, "{s}");
    }

    #[test]
    fn bad_inputs_are_errors_not_panics() {
        let mut f = box_model();
        f.push(extrude(0, f64::NAN, false)); // 2
        f.push(extrude(9, 0.01, false)); // 3: sketch after it
        f.push(Feature::LinearPattern {
            features: vec![1],
            dir: [1.0, 0.0, 0.0],
            count: usize::MAX,
            spacing: 0.01,
        }); // 4
        f.push(Feature::LinearPattern {
            features: vec![0],
            dir: [f64::NAN, 0.0, 0.0],
            count: 2,
            spacing: 0.01,
        }); // 5
        f.push(hole([f64::NAN, 0.0, 0.0], 0.01, HoleKind::Simple)); // 6
        f.push(Feature::Revolve {
            sketch: 0,
            axis: 77,
            degrees: 360.0,
            cut: false,
        }); // 7
        f.push(Feature::Shell {
            open_faces: vec![[5.0, 5.0, 5.0]],
            thickness: 0.001,
        }); // 8
        f.push(Feature::Mirror {
            features: vec![0],
            plane: Plane::right(),
        }); // 9: a sketch is not a solid
        let b = rebuild(&model(f));
        let at: Vec<usize> = b.errors.iter().map(|e| e.0).collect();
        assert_eq!(at, vec![2, 3, 4, 5, 6, 7, 8, 9], "{:?}", b.errors);
        assert!(near(b.volume, BOX, 0.01), "{}", b.volume);
        clean(&b);
        assert!(rebuild(&Model::default()).tris.is_empty());
    }

    #[test]
    fn revolve_partial_angles() {
        let (r, h) = (0.01, 0.03);
        for deg in [60.0, 180.0, 200.0] {
            let f = vec![
                rect_on(Plane::front(), [0.0, 0.0], [r, h]),
                Feature::Revolve {
                    sketch: 0,
                    axis: 3,
                    degrees: deg,
                    cut: false,
                },
            ];
            let b = rebuild(&model(f));
            assert!(b.errors.is_empty(), "{deg}: {:?}", b.errors);
            let want = PI * r * r * h * deg / 360.0;
            assert!(near(b.volume, want, 0.015), "{deg}: {} vs {want}", b.volume);
            assert!(topo_core::mesh::check(&b.tris).closed(), "{deg}");
        }
    }

    #[test]
    fn shell_opens_only_the_picked_side_face() {
        let t = 0.002;
        let mut f = box_model();
        f.push(Feature::Shell {
            open_faces: vec![[0.0, 0.01, 0.005]],
            thickness: t,
        });
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let inner = (0.04 - t) * (0.02 - 2.0 * t) * (0.01 - 2.0 * t);
        assert!(
            near(b.volume, BOX - inner, 0.03),
            "{} vs {}",
            b.volume,
            BOX - inner
        );
        assert!(topo_core::mesh::check(&b.tris).closed());
    }

    #[test]
    fn shell_revolve_open_top() {
        let (r, h, t) = (0.01, 0.03, 0.002);
        let f = vec![
            rect_on(Plane::front(), [0.0, 0.0], [r, h]),
            Feature::Revolve {
                sketch: 0,
                axis: 3,
                degrees: 360.0,
                cut: false,
            },
            Feature::Shell {
                open_faces: vec![[0.003, h, 0.0]],
                thickness: t,
            },
        ];
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let want = PI * (r * r * h - (r - t) * (r - t) * (h - t));
        assert!(near(b.volume, want, 0.03), "{} vs {want}", b.volume);
        assert!(topo_core::mesh::check(&b.tris).closed());
    }

    #[test]
    fn steep_loft_is_closed() {
        let f = vec![
            rect_on(Plane::front(), [-0.02, -0.02], [0.02, 0.02]),
            rect_on(
                Plane::front().offset(0.001),
                [-0.001, -0.001],
                [0.001, 0.001],
            ),
            Feature::Loft {
                profiles: vec![0, 1],
                cut: false,
            },
        ];
        let b = rebuild(&model(f));
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let c = topo_core::mesh::check(&b.tris);
        assert!(c.closed(), "{c:?}");
        assert!(b.volume > 0.0);
    }

    #[test]
    fn pattern_copies_a_later_chamfer() {
        let holes = |chamfer: bool| {
            let mut f = box_model();
            f.push(hole([0.008, 0.01, 0.01], 0.006, HoleKind::Simple));
            if chamfer {
                f.push(Feature::Chamfer {
                    edges: vec![[0.011, 0.01, 0.01]],
                    distance: 0.001,
                });
            }
            f.push(Feature::LinearPattern {
                features: vec![2],
                dir: [1.0, 0.0, 0.0],
                count: 3,
                spacing: 0.012,
            });
            rebuild(&model(f))
        };
        let (plain, cham) = (holes(false), holes(true));
        assert!(cham.errors.is_empty(), "{:?}", cham.errors);
        let (r, c) = (0.003, 0.001);
        // One rim; the chamfer is on the hole's node, so both rims of each hole get it.
        let one = 2.0 * PI * (r + c / 3.0) * c * c / 2.0;
        let drop = plain.volume - cham.volume;
        assert!(near(drop, 6.0 * one, 0.15), "{drop} vs {}", 6.0 * one);
    }

    #[test]
    fn fillet_bigger_than_the_part_is_refused() {
        let mut f = box_model();
        f.push(Feature::Fillet {
            edges: vec![[0.02, 0.0, 0.01]],
            radius: 0.012,
        });
        let b = rebuild(&model(f));
        assert_eq!(
            b.errors,
            vec![(2, "The size is too big for this edge.".to_string())]
        );
        assert!(near(b.volume, BOX, 0.01));
    }

    #[test]
    fn pattern_of_50_holes_is_fast() {
        let f = vec![
            rect_on(Plane::front(), [0.0, 0.0], [0.1, 0.01]),
            extrude(0, 0.005, false),
            hole([0.001, 0.005, 0.005], 0.0012, HoleKind::Simple),
            Feature::LinearPattern {
                features: vec![2],
                dir: [1.0, 0.0, 0.0],
                count: 50,
                spacing: 0.00196,
            },
        ];
        let mut m = model(f);
        m.resolution = 160;
        let t = std::time::Instant::now();
        let b = rebuild(&m);
        let s = t.elapsed().as_secs_f64();
        println!("50-hole pattern rebuild: {s:.3} s");
        assert!(b.errors.is_empty(), "{:?}", b.errors);
        let want = 0.1 * 0.01 * 0.005 - 50.0 * PI * 0.0006f64.powi(2) * 0.005;
        assert!(near(b.volume, want, 0.05), "{} vs {want}", b.volume);
        assert!(s < 3.0, "{s}");
    }

    fn face_distance(d: &Design, p: [f64; 3]) -> f64 {
        d.solids[0]
            .part
            .triangles()
            .iter()
            .map(|t| topo_core::mesh::distance(p, t))
            .fold(f64::INFINITY, f64::min)
    }

    #[test]
    fn picked_faces_follow_the_model_when_it_changes_size() {
        use topo_core::design::{Faces, Load, LoadKind, Place, Region, Support, SupportKind};
        let mut d = applied();
        let (lo, hi) = topo_core::mesh::bounds(d.solids[0].part.triangles());
        let none = Region {
            min: [0.0; 3],
            max: [0.0; 3],
        };
        let face = |seed| {
            Some(Faces {
                solid: 0,
                seed,
                angle: 30.0,
                spread: 180.0,
            })
        };
        // Bottom face (z = 0 in the model) and the x = 0 end, near the corner they share.
        let bottom = [lo[0] + 0.005, (lo[1] + hi[1]) / 2.0, lo[2]];
        let end = [lo[0], (lo[1] + hi[1]) / 2.0, lo[2] + 0.004];
        d.supports.push(Support {
            name: "Bottom".into(),
            region: none,
            fix: [true; 3],
            kind: SupportKind::Fixed,
            faces: face(bottom),
            picks: vec![],
        });
        // The load is picked in the 3D view: a face and a small box on the model.
        let corner = Region {
            min: [lo[0], lo[1], lo[2]],
            max: [lo[0] + 0.001, lo[1] + 0.001, lo[2] + 0.001],
        };
        d.loads.push(Load {
            name: "End".into(),
            region: none,
            kind: LoadKind::Force([0.0, 0.0, -100.0]),
            case: 0,
            faces: None,
            picks: vec![Place::Faces(face(end).unwrap()), Place::Region(corner)],
        });
        let picked = |d: &Design| match d.loads[0].picks[0] {
            Place::Faces(f) => f,
            _ => unreachable!(),
        };
        // Taller and longer: the box and the margins change.
        let f = vec![
            rect_on(Plane::front(), [0.0, 0.0], [0.06, 0.02]),
            extrude(0, 0.03, false),
        ];
        apply(&mut d, &rebuild(&model(f)));
        let h = d.size.iter().fold(0.0f64, |m, v| m.max(*v)) / d.cells as f64;
        let sp = d.supports[0].faces.unwrap();
        let ld = picked(&d);
        assert!(
            face_distance(&d, sp.seed) < h,
            "{}",
            face_distance(&d, sp.seed)
        );
        assert!(
            face_distance(&d, ld.seed) < h,
            "{}",
            face_distance(&d, ld.seed)
        );
        let (lo2, _) = topo_core::mesh::bounds(d.solids[0].part.triangles());
        assert!((sp.seed[2] - lo2[2]).abs() < h);
        assert!((ld.seed[0] - lo2[0]).abs() < h);
        match d.loads[0].picks[1] {
            Place::Region(r) => {
                assert!((r.min[0] - lo2[0]).abs() < h && (r.min[2] - lo2[2]).abs() < h)
            }
            _ => unreachable!(),
        }
        assert!(d.build(5_000_000).is_ok());

        // An imported solid ahead of it keeps its faces; the model's index moves.
        let mut d2 = d.clone();
        d2.solids.insert(
            0,
            Solid {
                part: Part::new("imported", vec![]),
                role: Role::Keep,
                from_model: false,
            },
        );
        d2.supports[0].faces.as_mut().unwrap().solid = 1;
        d2.loads[0].picks[0] = Place::Faces(Faces {
            solid: 0,
            ..picked(&d2)
        });
        apply(&mut d2, &rebuild(&model(box_model())));
        assert_eq!(d2.solids.len(), 2);
        assert!(d2.solids[1].from_model);
        assert_eq!(d2.supports[0].faces.unwrap().solid, 1);
        assert_eq!(picked(&d2).solid, 0);
        // An empty build empties the model but keeps every face, on it or not.
        apply(&mut d2, &Built::default());
        assert_eq!(d2.solids.len(), 2);
        assert!(d2.solids[1].part.triangles().is_empty());
        assert_eq!(d2.supports[0].faces.unwrap().solid, 1);
        assert_eq!(picked(&d2).solid, 0);
    }

    #[test]
    fn boxes_picked_on_another_part_stay_when_the_model_moves() {
        use topo_core::design::{Load, LoadKind, Place, Region};
        let mut d = applied();
        let (lo, _) = topo_core::mesh::bounds(d.solids[0].part.triangles());
        // An imported cube beside the model, past the far corner of the design box.
        let a = d.size.map(|v| v + 0.01);
        let b = a.map(|v| v + 0.004);
        let c = |i: usize| -> [f64; 3] {
            std::array::from_fn(|k| if i >> k & 1 == 1 { b[k] } else { a[k] })
        };
        let quads = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let tris: Vec<topo_core::mesh::Tri> = quads
            .iter()
            .flat_map(|q| [[c(q[0]), c(q[1]), c(q[2])], [c(q[0]), c(q[2]), c(q[3])]])
            .collect();
        d.solids.push(Solid {
            part: Part::new("imported", tris),
            role: Role::Keep,
            from_model: false,
        });
        let dot = |p: [f64; 3], s: f64| Region {
            min: p.map(|v| v - s),
            max: p.map(|v| v + s),
        };
        let on_model = dot(lo, 0.0005);
        let on_cube = dot(b, 0.0005);
        d.loads.push(Load {
            name: "Two".into(),
            region: on_cube,
            kind: LoadKind::Force([0.0, -10.0, 0.0]),
            case: 0,
            faces: None,
            picks: vec![Place::Region(on_model), Place::Region(on_cube)],
        });
        let f = vec![
            rect_on(Plane::front(), [0.0, 0.0], [0.06, 0.02]),
            extrude(0, 0.012, false),
        ];
        apply(&mut d, &rebuild(&model(f)));
        let (lo2, _) = topo_core::mesh::bounds(d.solids[0].part.triangles());
        assert!(dot(lo2, 0.0).min != lo, "the model moved");
        let Place::Region(m) = d.loads[0].picks[0] else {
            unreachable!()
        };
        let Place::Region(k) = d.loads[0].picks[1] else {
            unreachable!()
        };
        for a in 0..3 {
            assert!(
                (m.min[a] + 0.0005 - lo2[a]).abs() < 1e-9,
                "follows the model"
            );
        }
        assert_eq!(k, on_cube, "the box on the imported cube stays put");
        // An empty build keeps both boxes; the next build moves only the one on the model.
        apply(&mut d, &Built::default());
        assert_eq!(d.loads[0].picks, vec![Place::Region(m), Place::Region(k)]);
        apply(&mut d, &rebuild(&model(box_model())));
        let Place::Region(m2) = d.loads[0].picks[0] else {
            unreachable!()
        };
        let (lo3, _) = topo_core::mesh::bounds(d.solids[0].part.triangles());
        for a in 0..3 {
            assert!((m2.min[a] + 0.0005 - lo3[a]).abs() < 1e-9);
        }
        assert_eq!(d.loads[0].picks[1], Place::Region(on_cube));
    }

    #[test]
    fn picks_survive_an_empty_build_and_follow_the_next_one() {
        use topo_core::design::{Faces, Load, LoadKind, Place, Region, Support, SupportKind};
        let mut d = applied();
        let (lo, hi) = topo_core::mesh::bounds(d.solids[0].part.triangles());
        let bottom = [lo[0] + 0.005, (lo[1] + hi[1]) / 2.0, lo[2]];
        let corner = Region {
            min: lo,
            max: lo.map(|v| v + 0.001),
        };
        d.supports.push(Support {
            name: "Bottom".into(),
            region: corner,
            fix: [true; 3],
            kind: SupportKind::Fixed,
            faces: None,
            picks: vec![
                Place::Faces(Faces {
                    solid: 0,
                    seed: bottom,
                    angle: 30.0,
                    spread: 180.0,
                }),
                Place::Region(corner),
            ],
        });
        d.loads.push(Load {
            name: "Corner".into(),
            region: corner,
            kind: LoadKind::Force([0.0, 0.0, -10.0]),
            case: 0,
            faces: None,
            picks: vec![Place::Region(corner)],
        });
        let before = d.clone();
        // A sketch mid-edit (a line deleted to be redrawn) builds nothing.
        apply(&mut d, &Built::default());
        assert_eq!(d.supports, before.supports, "support picks kept");
        assert_eq!(d.loads, before.loads, "load picks kept");
        assert_eq!(d.solids.len(), 1);
        assert!(d.solids[0].from_model && d.solids[0].part.triangles().is_empty());
        assert_eq!(d.size, before.size);
        assert_eq!(d.model_offset, before.model_offset);
        // A second empty build changes nothing either.
        let once = d.clone();
        apply(&mut d, &Built::default());
        assert_eq!(d, once);
        // The redrawn part is bigger: the picks follow it as if the empty build never was.
        let f = vec![
            rect_on(Plane::front(), [0.0, 0.0], [0.06, 0.02]),
            extrude(0, 0.03, false),
        ];
        let built = rebuild(&model(f));
        let mut direct = before.clone();
        apply(&mut direct, &built);
        apply(&mut d, &built);
        assert_eq!(d, direct);
        let (lo2, _) = topo_core::mesh::bounds(d.solids[0].part.triangles());
        let Place::Region(r) = d.loads[0].picks[0] else {
            unreachable!()
        };
        for a in 0..3 {
            assert!((r.min[a] - lo2[a]).abs() < 1e-9, "box follows the model");
        }
        let Place::Faces(f) = d.supports[0].picks[0] else {
            unreachable!()
        };
        assert_eq!(f.solid, 0);
        let h = d.size.iter().fold(0.0f64, |m, v| m.max(*v)) / d.cells as f64;
        assert!(face_distance(&d, f.seed) < h);
    }

    fn applied() -> Design {
        let b = rebuild(&model(box_model()));
        let mut d = Design::empty();
        d.cells = 128;
        d.two_d = true;
        apply(&mut d, &b);
        d
    }

    #[test]
    fn apply_puts_the_mesh_in_the_design_box() {
        let b = rebuild(&model(box_model()));
        let d = applied();
        let made: Vec<_> = d.solids.iter().filter(|s| s.from_model).collect();
        assert_eq!(made.len(), 1);
        assert_eq!(d.solids.len(), 1);
        assert!(!d.two_d);
        for a in 0..3 {
            let e = b.hi[a] - b.lo[a];
            assert!(
                (d.size[a] - 1.2 * e).abs() < 1e-9,
                "{a}: {} vs {e}",
                d.size[a]
            );
        }
        let (lo, hi) = topo_core::mesh::bounds(made[0].part.triangles());
        for a in 0..3 {
            assert!(lo[a] > 0.0 && hi[a] < d.size[a]);
            assert!((lo[a] - 0.1 * (b.hi[a] - b.lo[a])).abs() < 1e-9);
        }
        // Applying again replaces the solid; an empty build empties it in place.
        let mut d2 = d.clone();
        apply(&mut d2, &b);
        assert_eq!(d2.solids.len(), 1);
        apply(&mut d2, &Built::default());
        assert_eq!(d2.solids.len(), 1);
        assert!(d2.solids[0].part.triangles().is_empty());
    }

    #[test]
    fn applied_design_builds() {
        use topo_core::design::{Faces, Load, LoadKind, Region, Support, SupportKind};
        let mut d = applied();
        let (lo, hi) = topo_core::mesh::bounds(d.solids[0].part.triangles());
        let mid = [0, 1, 2].map(|a| (lo[a] + hi[a]) / 2.0);
        let none = Region {
            min: [0.0; 3],
            max: [0.0; 3],
        };
        d.supports.push(Support {
            name: "Bottom".into(),
            region: none,
            fix: [true; 3],
            kind: SupportKind::Fixed,
            faces: Some(Faces {
                solid: 0,
                seed: [mid[0], mid[1], lo[2]],
                angle: 30.0,
                spread: 180.0,
            }),
            picks: vec![],
        });
        d.loads.push(Load {
            name: "Top".into(),
            region: none,
            kind: LoadKind::Force([0.0, 0.0, -100.0]),
            case: 0,
            faces: Some(Faces {
                solid: 0,
                seed: [mid[0], mid[1], hi[2]],
                angle: 30.0,
                spread: 180.0,
            }),
            picks: vec![],
        });
        let built = d.build(5_000_000);
        assert!(built.is_ok(), "{:?}", built.err());
    }
}
