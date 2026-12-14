//! Picking in the 3D view: the ray under the pointer, the face it meets on a mesh, and the
//! sharp edge nearest the pointer on screen.
use crate::view::Camera;
use eframe::egui::{Pos2, Rect};
use topo_core::mesh::Tri;

pub(crate) type V = [f64; 3];

pub(crate) fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub(crate) fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
pub(crate) fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
pub(crate) fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub(crate) fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
pub(crate) fn unit(a: V) -> V {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        a
    }
}

/// The view's mapping, as in `view::Draw`: the scene box `size` is centred and scaled to one.
struct Frame {
    axes: [V; 3],
    pan: [f64; 2],
    distance: f64,
    centre: V,
    k: f64,
    f: f64,
    aspect: f64,
}

impl Frame {
    fn new(camera: &Camera, size: [f32; 3], rect: Rect) -> Self {
        let aspect = (rect.width() / rect.height().max(1.0)) as f64;
        let f = 1.0 / 0.35f64.tan() * aspect.min(1.0);
        let big = size.iter().fold(1e-9f32, |m, v| m.max(*v)) as f64;
        Self {
            axes: camera.axes().map(|a| a.map(|v| v as f64)),
            pan: camera.pan.map(|v| v as f64),
            distance: camera.distance as f64,
            centre: size.map(|v| v as f64 / 2.0),
            k: 1.0 / big,
            f,
            aspect,
        }
    }
}

/// The ray through `at` on the view drawn in `rect`: origin and unit direction, in the scene's
/// coordinates (the design box, metres).
pub fn ray(camera: &Camera, size: [f32; 3], rect: Rect, at: Pos2) -> (V, V) {
    let fr = Frame::new(camera, size, rect);
    let nx = ((at.x - rect.center().x) / (rect.width() / 2.0).max(1.0)) as f64;
    let ny = (-(at.y - rect.center().y) / (rect.height() / 2.0).max(1.0)) as f64;
    let [right, up, forward] = fr.axes;
    let q0 = add(
        add(scale(right, -fr.pan[0]), scale(up, -fr.pan[1])),
        scale(forward, -fr.distance),
    );
    let d = add(
        add(scale(right, nx * fr.aspect / fr.f), scale(up, ny / fr.f)),
        forward,
    );
    (add(scale(q0, 1.0 / fr.k), fr.centre), unit(d))
}

/// Where a scene point is drawn, if it is in front of the camera.
pub fn project(camera: &Camera, size: [f32; 3], rect: Rect, p: V) -> Option<Pos2> {
    let fr = Frame::new(camera, size, rect);
    let q = scale(sub(p, fr.centre), fr.k);
    let [right, up, forward] = fr.axes;
    let w = dot(forward, q) + fr.distance;
    if w <= 1e-6 {
        return None;
    }
    let x = (dot(right, q) + fr.pan[0]) * fr.f / fr.aspect / w;
    let y = (dot(up, q) + fr.pan[1]) * fr.f / w;
    Some(Pos2::new(
        rect.center().x + (x as f32) * rect.width() / 2.0,
        rect.center().y - (y as f32) * rect.height() / 2.0,
    ))
}

/// The nearest triangle the ray meets: the point and the triangle's outward normal.
pub fn hit_mesh(tris: &[Tri], origin: V, dir: V) -> Option<(V, V)> {
    hit_tri(tris, origin, dir).map(|(p, n, _)| (p, n))
}

/// Like [`hit_mesh`], with the index of the triangle met.
pub fn hit_tri(tris: &[Tri], origin: V, dir: V) -> Option<(V, V, usize)> {
    let mut best: Option<(f64, V, usize)> = None;
    for (i, t) in tris.iter().enumerate() {
        let e1 = sub(t[1], t[0]);
        let e2 = sub(t[2], t[0]);
        let p = cross(dir, e2);
        let det = dot(e1, p);
        if det.abs() < 1e-18 {
            continue;
        }
        let inv = 1.0 / det;
        let s = sub(origin, t[0]);
        let u = dot(s, p) * inv;
        if !(-1e-9..=1.0 + 1e-9).contains(&u) {
            continue;
        }
        let q = cross(s, e1);
        let v = dot(dir, q) * inv;
        if v < -1e-9 || u + v > 1.0 + 1e-9 {
            continue;
        }
        let d = dot(e2, q) * inv;
        if d > 0.0 && best.is_none_or(|b| d < b.0) {
            best = Some((d, unit(cross(e1, e2)), i));
        }
    }
    best.map(|(d, n, i)| (add(origin, scale(dir, d)), n, i))
}

/// The closest point to `p` on the segment `a`–`b`.
pub fn closest_on(p: V, a: V, b: V) -> V {
    let ab = sub(b, a);
    let l2 = dot(ab, ab);
    let t = if l2 > 0.0 {
        (dot(sub(p, a), ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    add(a, scale(ab, t))
}

fn screen_closest(p: Pos2, a: Pos2, b: Pos2) -> (f32, f32) {
    let ab = b - a;
    let l2 = ab.length_sq();
    let t = if l2 > 0.0 {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((a + ab * t).distance(p), t)
}

/// Whether a scene point can be seen from the camera: nothing of the mesh is in front of it
/// (a little slack for the point itself lying on the surface).
pub fn visible(camera: &Camera, size: [f32; 3], rect: Rect, p: V, tris: &[Tri]) -> bool {
    let Some(q) = project(camera, size, rect, p) else {
        return false;
    };
    let (o, _) = ray(camera, size, rect, q);
    let to = sub(p, o);
    let far = dot(to, to).sqrt();
    let big = size.iter().fold(1e-9f32, |m, v| m.max(*v)) as f64;
    match hit_mesh(tris, o, unit(to)) {
        Some((h, _)) => dot(sub(h, o), sub(h, o)).sqrt() >= far - 0.004 * big,
        None => true,
    }
}

/// The edge nearest the pointer within `within` pixels that can be seen (each candidate is
/// tested with its own ray, so back edges next to the outline are not picked): its index and
/// the point on it under the pointer.
pub fn edge_at(
    camera: &Camera,
    size: [f32; 3],
    rect: Rect,
    at: Pos2,
    edges: &[[V; 2]],
    tris: &[Tri],
    within: f32,
) -> Option<(usize, V)> {
    let mut near: Vec<(f32, usize, V)> = vec![];
    for (i, e) in edges.iter().enumerate() {
        let (Some(a), Some(b)) = (
            project(camera, size, rect, e[0]),
            project(camera, size, rect, e[1]),
        ) else {
            continue;
        };
        let (dist, t) = screen_closest(at, a, b);
        if dist <= within {
            near.push((dist, i, add(e[0], scale(sub(e[1], e[0]), t as f64))));
        }
    }
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    near.into_iter()
        .find(|(_, i, p)| {
            let e = edges[*i];
            let mid = scale(add(e[0], e[1]), 0.5);
            visible(camera, size, rect, *p, tris) && visible(camera, size, rect, mid, tris)
        })
        .map(|(_, i, p)| (i, p))
}

/// What is under the pointer in the 3D view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    /// A point on a face, with the face's outward normal. `solid` is the design's part it
    /// lies on, or `None` on the shown surface of drawn shapes; `tri` the triangle met there.
    Face {
        point: V,
        normal: V,
        solid: Option<usize>,
        tri: usize,
    },
    Edge {
        a: V,
        b: V,
    },
    Vertex(V),
}

/// Which kinds of thing a pick may return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PickFilter {
    pub faces: bool,
    pub edges: bool,
    pub vertices: bool,
}

impl PickFilter {
    pub const ALL: Self = Self {
        faces: true,
        edges: true,
        vertices: true,
    };
    pub const FACES: Self = Self {
        faces: true,
        edges: false,
        vertices: false,
    };
    pub const EDGES: Self = Self {
        faces: false,
        edges: true,
        vertices: false,
    };
    pub const NONE: Self = Self {
        faces: false,
        edges: false,
        vertices: false,
    };
}

/// What hides an edge from the camera: the drawn surface when there is one, else the parts.
/// Callers keep it while the parts stay the same.
pub fn cover(design: &topo_core::Design, shown: &[Tri]) -> Vec<Tri> {
    if !shown.is_empty() {
        return shown.to_vec();
    }
    design
        .solids
        .iter()
        .filter(|s| s.role != topo_core::design::Role::Hole)
        .flat_map(|s| s.part.triangles().iter().copied())
        .collect()
}

/// On screen, edges and corners win over the face under them within this many pixels.
pub const NEAR_PX: f32 = 6.0;

/// The nearest face, edge or corner under `at`, from whichever side the part is seen. Faces
/// are looked for on the design's parts (not holes) and on `shown`, the drawn surface (for
/// shapes drawn in the design space); a part's own face wins unless the shown surface is
/// clearly nearer. Corners (ends of `edges`) and edges win within [`NEAR_PX`] when they can be
/// seen; `cover` (see [`cover`]) is what can hide them.
#[allow(clippy::too_many_arguments)]
pub fn pick(
    camera: &Camera,
    size: [f32; 3],
    rect: Rect,
    at: Pos2,
    design: &topo_core::Design,
    shown: &[Tri],
    cover: &[Tri],
    edges: &[[V; 2]],
    filter: PickFilter,
) -> Option<Hit> {
    use topo_core::design::Role;
    let parts: Vec<(usize, &[Tri])> = design
        .solids
        .iter()
        .enumerate()
        .filter(|(_, s)| s.role != Role::Hole)
        .map(|(i, s)| (i, s.part.triangles()))
        .collect();
    if filter.vertices || filter.edges {
        let seen = |p: V| visible(camera, size, rect, p, cover);
        if filter.vertices {
            let mut best: Option<(f32, V)> = None;
            for p in edges.iter().flatten() {
                if let Some(q) = project(camera, size, rect, *p) {
                    let d = q.distance(at);
                    if d <= NEAR_PX && best.is_none_or(|b| d < b.0) && seen(*p) {
                        best = Some((d, *p));
                    }
                }
            }
            if let Some((_, p)) = best {
                return Some(Hit::Vertex(p));
            }
        }
        if filter.edges {
            if let Some((i, _)) = edge_at(camera, size, rect, at, edges, cover, NEAR_PX) {
                let [a, b] = edges[i];
                return Some(Hit::Edge { a, b });
            }
        }
    }
    if !filter.faces {
        return None;
    }
    let (o, d) = ray(camera, size, rect, at);
    let far = |p: V| dot(sub(p, o), d);
    let mut best: Option<(f64, Hit)> = None;
    for (i, tris) in &parts {
        if let Some((p, n, tri)) = hit_tri(tris, o, d) {
            if best.is_none_or(|b| far(p) < b.0) {
                let normal = if dot(n, d) > 0.0 { scale(n, -1.0) } else { n };
                best = Some((
                    far(p),
                    Hit::Face {
                        point: p,
                        normal,
                        solid: Some(*i),
                        tri,
                    },
                ));
            }
        }
    }
    if let Some((p, n, tri)) = hit_tri(shown, o, d) {
        let big = design.size.iter().fold(1e-9f64, |m, v| m.max(*v));
        let cell = big / design.cells.max(1) as f64;
        if best.is_none_or(|b| far(p) < b.0 - 1.5 * cell) {
            let normal = if dot(n, d) > 0.0 { scale(n, -1.0) } else { n };
            best = Some((
                far(p),
                Hit::Face {
                    point: p,
                    normal,
                    solid: None,
                    tri,
                },
            ));
        }
    }
    best.map(|b| b.1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use eframe::egui::Vec2;

    /// A closed box, faces pointing out.
    pub fn cube_tris(lo: V, hi: V) -> Vec<Tri> {
        let p = |i: usize| [0, 1, 2].map(|a| if i >> a & 1 == 1 { hi[a] } else { lo[a] });
        let quads = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        quads
            .iter()
            .flat_map(|q| [[p(q[0]), p(q[1]), p(q[2])], [p(q[0]), p(q[2]), p(q[3])]])
            .collect()
    }

    fn cube() -> Vec<Tri> {
        cube_tris([0.0; 3], [0.1, 0.1, 0.1])
    }

    #[test]
    fn the_ray_through_the_middle_meets_the_near_face() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let size = [0.1f32; 3];
        let tris = cube();
        for (yaw, pitch) in [(0.0, 0.0), (1.2, 0.3), (-2.0, -0.7), (3.0, 1.2)] {
            let mut c = Camera::default();
            c.look(yaw, pitch);
            let (o, d) = ray(&c, size, rect, rect.center());
            let (p, n) = hit_mesh(&tris, o, d).expect("hits the cube");
            assert!(dot(n, d) < 0.0, "the face looks back at the camera");
            let back = project(&c, size, rect, p).unwrap();
            assert!(back.distance(rect.center()) < 0.5, "{back:?}");
        }
    }

    #[test]
    fn hidden_edges_are_never_picked() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(600.0, 400.0));
        let size = [0.1f32; 3];
        let tris = cube();
        let c0 = [0.0, 0.1];
        let corner = |i: usize| [0, 1, 2].map(|a| c0[i >> a & 1]);
        let mut edges = vec![];
        for i in 0..8usize {
            for a in 0..3 {
                if i >> a & 1 == 0 {
                    edges.push([corner(i), corner(i | 1 << a)]);
                }
            }
        }
        let mut c = Camera::default();
        c.look(0.6, 0.42);
        let mut hidden = 0;
        let mut seen = 0;
        for e in &edges {
            let mid = scale(add(e[0], e[1]), 0.5);
            if !visible(&c, size, rect, mid, &tris) {
                hidden += 1;
            }
        }
        assert_eq!(
            hidden, 3,
            "three edges of a cube are behind it from a corner view"
        );
        let mut y = 0.0;
        while y < 400.0 {
            let mut x = 0.0;
            while x < 600.0 {
                if let Some((i, _)) = edge_at(&c, size, rect, Pos2::new(x, y), &edges, &tris, 9.0) {
                    let e = edges[i];
                    let mid = scale(add(e[0], e[1]), 0.5);
                    assert!(
                        visible(&c, size, rect, mid, &tris),
                        "picked hidden edge {i}"
                    );
                    seen += 1;
                }
                x += 3.0;
            }
            y += 3.0;
        }
        assert!(seen > 100);
    }

    /// A design holding one imported box, `lo` to `hi`.
    pub fn box_design(lo: V, hi: V) -> topo_core::Design {
        let mut d = topo_core::Design::empty();
        d.size = [0.1, 0.1, 0.1];
        d.cells = 50;
        d.solids.push(topo_core::design::Solid {
            part: topo_core::mesh::Part::new("box", cube_tris(lo, hi)),
            role: topo_core::design::Role::Design,
            from_model: false,
        });
        d
    }

    #[test]
    fn ray_hits_the_near_face_of_a_box_from_any_side() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let d = box_design([0.03; 3], [0.07; 3]);
        let size = [0.1f32; 3];
        let h = std::f32::consts::FRAC_PI_2;
        // Front, right, back, left, top, bottom.
        for (yaw, pitch) in [
            (0.0, 0.0),
            (h, 0.0),
            (2.0 * h, 0.0),
            (-h, 0.0),
            (0.0, h),
            (0.0, -h),
        ] {
            let mut c = Camera::default();
            c.look(yaw, pitch);
            let (_, d_ray) = ray(&c, size, rect, rect.center());
            let hit = pick(
                &c,
                size,
                rect,
                rect.center(),
                &d,
                &[],
                &cover(&d, &[]),
                &[],
                PickFilter::FACES,
            );
            let Some(Hit::Face {
                point,
                normal,
                solid,
                ..
            }) = hit
            else {
                panic!("no face from {yaw} {pitch}: {hit:?}");
            };
            assert_eq!(solid, Some(0));
            assert!(
                dot(normal, d_ray) < -0.99,
                "{normal:?} looks back at the camera"
            );
            // The near face: the point is on the box's side facing the camera.
            let centre = [0.05; 3];
            assert!(dot(sub(point, centre), d_ray) < -0.019, "{point:?}");
        }
    }

    #[test]
    fn edges_and_corners_win_near_the_pointer() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let d = box_design([0.03; 3], [0.07; 3]);
        let size = [0.1f32; 3];
        let c = Camera::default();
        let corner = [0.07, 0.07, 0.07];
        let edge = [[0.03, 0.07, 0.07], corner];
        let edges = [edge];
        let all = PickFilter::ALL;
        let at = project(&c, size, rect, corner).unwrap();
        let hit = pick(
            &c,
            size,
            rect,
            at + Vec2::new(3.0, 2.0),
            &d,
            &[],
            &cover(&d, &[]),
            &edges,
            all,
        );
        assert!(
            matches!(hit, Some(Hit::Vertex(p)) if p == corner),
            "{hit:?}"
        );
        let mid = scale(add(edge[0], edge[1]), 0.5);
        let at = project(&c, size, rect, mid).unwrap();
        let hit = pick(
            &c,
            size,
            rect,
            at + Vec2::new(0.0, 4.0),
            &d,
            &[],
            &cover(&d, &[]),
            &edges,
            all,
        );
        assert!(matches!(hit, Some(Hit::Edge { .. })), "{hit:?}");
        // Faces only: the same place gives the face.
        let hit = pick(
            &c,
            size,
            rect,
            at + Vec2::new(0.0, 4.0),
            &d,
            &[],
            &cover(&d, &[]),
            &edges,
            PickFilter::FACES,
        );
        assert!(matches!(hit, Some(Hit::Face { .. })), "{hit:?}");
    }

    #[test]
    fn drawn_parts_are_picked_on_the_shown_surface() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let mut d = topo_core::Design::empty();
        d.size = [0.1; 3];
        let shown = cube_tris([0.02; 3], [0.08; 3]);
        let c = Camera::default();
        let hit = pick(
            &c,
            [0.1; 3],
            rect,
            rect.center(),
            &d,
            &shown,
            &shown,
            &[],
            PickFilter::ALL,
        );
        assert!(
            matches!(hit, Some(Hit::Face { solid: None, .. })),
            "{hit:?}"
        );
    }

    #[test]
    fn rays_and_projection_agree_off_centre() {
        let rect = Rect::from_min_size(Pos2::new(100.0, 50.0), Vec2::new(900.0, 500.0));
        let size = [0.2f32, 0.1, 0.05];
        let c = Camera {
            pan: [0.1, -0.05],
            ..Default::default()
        };
        let at = Pos2::new(333.0, 222.0);
        let (o, d) = ray(&c, size, rect, at);
        let p = add(o, scale(d, 0.3));
        let back = project(&c, size, rect, p).unwrap();
        assert!(back.distance(at) < 0.05, "{back:?}");
    }
}
