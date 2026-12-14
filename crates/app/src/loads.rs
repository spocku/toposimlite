//! Fixtures and loads on the part in the 3D view: picking faces, edges and points from any
//! side, the Properties forms with a direction for each load, and the marks that show them.
use crate::icons::Icon;
use crate::panels::{any, number};
use crate::pick::{self, add, cross, dot, scale, sub, unit, Hit, PickFilter, V};
use crate::shell::{Editing, Panel};
use crate::theme;
use crate::view::Mark;
use crate::App;
use eframe::egui::{self, Rect, RichText, Ui};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use topo_core::design::*;
use topo_core::mesh::Tri;
use topo_core::{Design, Quantity};

/// Sharp edges to pick, kept with the parts' triangle addresses they were found from.
type EdgeCache = (Vec<(usize, usize)>, Arc<Vec<[V; 2]>>, Arc<EdgeEnds>);

/// Where a load points.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Aim {
    /// Square to the first picked face, into it (or out of it).
    #[default]
    Normal,
    /// Along an edge picked for the purpose, turned toward the face by `tilt`.
    Edge,
    /// Along the normal of a face picked for the purpose.
    Face,
    /// Straight down, along -Y: gravity's usual direction.
    Down,
    /// Typed as x, y and z.
    Components,
}

impl Aim {
    fn label(self) -> &'static str {
        match self {
            Aim::Normal => "Normal to the face",
            Aim::Edge => "Along a picked edge",
            Aim::Face => "Normal of a picked face",
            Aim::Down => "Down (-Y)",
            Aim::Components => "Components X, Y, Z",
        }
    }
}

/// A face, edge or point that a support or load acts on, ready to draw: its triangles on
/// the shown part, outline, a few spread-out points with their normals, and its normal.
#[derive(Default)]
pub struct Patch {
    tris: Vec<Tri>,
    outline: Vec<[V; 2]>,
    samples: Vec<(V, V)>,
    normal: Option<V>,
    centre: V,
}

/// The state of the open fixture or load form, and what the pointer is over.
#[derive(Default)]
pub struct Study {
    /// The form this state belongs to.
    open: Option<Editing>,
    pub aim: Aim,
    /// `Aim::Normal`: out of the face rather than into it.
    pub out: bool,
    /// Turns `Edge`, `Face` and `Down` the other way.
    pub flip: bool,
    /// The picked edge's direction or the picked face's normal.
    pub reference: Option<V>,
    /// `Aim::Edge`: degrees turned from the edge toward the face.
    pub tilt: f64,
    pub magnitude: f64,
    /// The next click picks the edge or face the load points along.
    pub aiming: bool,
    pub hover: Option<Hit>,
    /// The scene's surface as triangles, by the surface's address.
    shown: RefCell<Option<(usize, Arc<Vec<Tri>>)>>,
    /// The parts' sharp edges, by the parts' triangle addresses.
    edges: RefCell<Option<EdgeCache>>,
    patches: RefCell<HashMap<[u64; 8], Arc<Patch>>>,
    /// The part's centre of mass and box, by the parts' addresses.
    mass: RefCell<Option<MassCache>>,
    /// The parts' triangles together, by their addresses.
    surface: RefCell<Option<SurfaceCache>>,
    /// Which triangles share each edge, per surface address.
    adjacency: RefCell<HashMap<(usize, usize), Arc<topo_core::mesh::Adjacency>>>,
    /// The face under the pointer.
    hover_patch: RefCell<Option<HoverCache>>,
}

type SurfaceCache = (Vec<(usize, usize)>, Arc<Vec<Tri>>);

/// The face last under the pointer: its triangles, so moving on it finds it again at once.
struct HoverCache {
    surface: Vec<(usize, usize)>,
    solid: Option<usize>,
    ids: std::collections::HashSet<usize>,
    place: Place,
    patch: Arc<Patch>,
}

type MassCache = ((usize, usize), (V, [V; 2]));

/// The direction a load points along, or `None` when it is typed as components or its face
/// or edge is not picked yet. `face` is the first picked face's outward normal.
pub fn direction(s: &Study, face: Option<V>) -> Option<V> {
    let turn = |v: V| if s.flip { scale(v, -1.0) } else { v };
    match s.aim {
        Aim::Normal => face.map(|n| if s.out { n } else { scale(n, -1.0) }),
        Aim::Edge => s.reference.map(|e| turn(tilted(e, face, s.tilt))),
        Aim::Face => s.reference.map(turn),
        Aim::Down => Some(turn([0.0, -1.0, 0.0])),
        Aim::Components => None,
    }
}

/// `edge` turned by `degrees` toward the inside of a face with outward normal `face`, in the
/// plane holding both.
pub fn tilted(edge: V, face: Option<V>, degrees: f64) -> V {
    let e = unit(edge);
    let Some(n) = face.filter(|_| degrees != 0.0) else {
        return e;
    };
    let inward = scale(n, -1.0);
    let across = sub(inward, scale(e, dot(inward, e)));
    if dot(across, across) < 1e-18 {
        return e;
    }
    let (s, c) = degrees.to_radians().sin_cos();
    unit(add(scale(e, c), scale(unit(across), s)))
}

/// The unit direction a picked edge or face gives: along the edge, or the face's normal.
pub fn reference_of(hit: &Hit) -> Option<V> {
    match *hit {
        Hit::Edge { a, b } => {
            let d = sub(b, a);
            // The same way whichever end the edge was found from: toward its biggest axis.
            // Ties go to the first axis (x before y before z).
            let big = (0..3).fold(0, |b, i| {
                if d[i].abs() > d[b].abs() * (1.0 + 1e-9) {
                    i
                } else {
                    b
                }
            });
            let d = if d[big] < 0.0 { scale(d, -1.0) } else { d };
            (dot(d, d) > 0.0).then(|| unit(d))
        }
        Hit::Face { normal, .. } => Some(unit(normal)),
        Hit::Vertex(_) => None,
    }
}

fn cell(d: &Design) -> f64 {
    d.size.iter().fold(1e-9f64, |m, v| m.max(*v)) / d.cells.max(1) as f64
}

fn padded(lo: V, hi: V, pad: f64) -> Region {
    Region {
        min: std::array::from_fn(|a| lo[a].min(hi[a]) - pad),
        max: std::array::from_fn(|a| lo[a].max(hi[a]) + pad),
    }
}

/// The place a click on `hit` picks: the smooth face of a part around the point; the edge
/// itself; a box one cell across around a point; on drawn shapes, the flat face of the shown
/// surface. With `as_point`, a face gives the point clicked (for point masses).
pub fn place_of(hit: &Hit, d: &Design, shown: &[Tri], as_point: bool) -> Place {
    let h = cell(d);
    match *hit {
        Hit::Face {
            point,
            solid: Some(s),
            ..
        } if !as_point => Place::Faces(Faces {
            solid: s,
            seed: point,
            angle: 30.0,
            spread: 180.0,
        }),
        Hit::Face {
            point,
            normal,
            solid: None,
            tri,
        } if !as_point => {
            let ids = if tri < shown.len() {
                topo_core::mesh::Adjacency::new(shown).patch(shown, tri, 30.0, 30.0)
            } else {
                topo_core::mesh::patch(shown, point, 30.0, 30.0)
            };
            let tris: Vec<Tri> = ids.iter().map(|&i| shown[i]).collect();
            plane_place(&tris, point, normal, h)
        }
        Hit::Face { point, .. } | Hit::Vertex(point) => {
            Place::Region(padded(point, point, 0.5 * h))
        }
        Hit::Edge { a, b } => Place::Edge { a, b },
    }
}

/// A flat patch of the shown surface as a place: its box, a point on it and its normal.
fn plane_place(tris: &[Tri], point: V, normal: V, h: f64) -> Place {
    if tris.is_empty() {
        return Place::Region(padded(point, point, 0.5 * h));
    }
    let mut area = [0.0; 3];
    for t in tris {
        area = add(area, cross(sub(t[1], t[0]), sub(t[2], t[0])));
    }
    let n = if dot(area, area) > 0.0 {
        let n = unit(area);
        if dot(n, normal) < 0.0 {
            scale(n, -1.0)
        } else {
            n
        }
    } else {
        normal
    };
    let (lo, hi) = topo_core::mesh::bounds(tris);
    Place::Plane {
        region: padded(lo, hi, 0.5 * h),
        point,
        normal: n,
    }
}

/// The pieces of edge meeting at each end point.
pub type EdgeEnds = HashMap<[u64; 3], Vec<usize>>;

pub fn edge_ends(edges: &[[V; 2]]) -> EdgeEnds {
    let mut at: EdgeEnds = HashMap::new();
    for (i, e) in edges.iter().enumerate() {
        at.entry(e[0].map(f64::to_bits)).or_default().push(i);
        at.entry(e[1].map(f64::to_bits)).or_default().push(i);
    }
    at
}

/// The whole straight edge a picked piece belongs to: pieces of `edges` joined end to end
/// (sharing an end point exactly) while they keep within a few degrees of its direction.
pub fn whole_edge(edges: &[[V; 2]], at: &EdgeEnds, a: V, b: V) -> (V, V) {
    let d = sub(b, a);
    let len = dot(d, d).sqrt();
    if len <= 0.0 {
        return (a, b);
    }
    let dir = scale(d, 1.0 / len);
    let key = |p: V| p.map(f64::to_bits);
    let cos = 5f64.to_radians().cos();
    let mut ends = [a, b];
    for (end, sign) in [(1usize, 1.0), (0, -1.0)] {
        // Walk on from this end while a piece leaves it along the edge.
        for _ in 0..edges.len() {
            let here = ends[end];
            let next = at.get(&key(here)).and_then(|list| {
                list.iter().find_map(|&i| {
                    let e = edges[i];
                    let q = if key(e[0]) == key(here) { e[1] } else { e[0] };
                    let s = sub(q, here);
                    let l = dot(s, s).sqrt();
                    (l > 0.0 && dot(s, dir) * sign / l >= cos).then_some(q)
                })
            });
            match next {
                Some(q) => ends[end] = q,
                None => break,
            }
        }
    }
    (ends[0], ends[1])
}

fn inside(r: &Region, p: V, slack: f64) -> bool {
    (0..3).all(|a| p[a] >= r.min[a] - slack && p[a] <= r.max[a] + slack)
}

fn region_centre(r: &Region) -> V {
    std::array::from_fn(|a| 0.5 * (r.min[a] + r.max[a]))
}

fn key_of(v: &[f64]) -> [u64; 8] {
    let mut k = [0u64; 8];
    for (o, x) in k.iter_mut().zip(v) {
        *o = x.to_bits();
    }
    k
}

/// Outline, spread-out points and normal of a set of triangles.
fn patch_from(tris: Vec<Tri>, big: f64, fallback: Option<Region>) -> Patch {
    let mut area = [0.0; 3];
    let mut count: HashMap<[i64; 6], (usize, [V; 2])> = HashMap::new();
    let q = 1e-7 * big.max(1e-9);
    let key = |p: V| p.map(|v| (v / q).round() as i64);
    for t in &tris {
        area = add(area, cross(sub(t[1], t[0]), sub(t[2], t[0])));
        for e in 0..3 {
            let (a, b) = (t[e], t[(e + 1) % 3]);
            let (ka, kb) = (key(a), key(b));
            let k = if ka < kb {
                [ka[0], ka[1], ka[2], kb[0], kb[1], kb[2]]
            } else {
                [kb[0], kb[1], kb[2], ka[0], ka[1], ka[2]]
            };
            count.entry(k).or_insert((0, [a, b])).0 += 1;
        }
    }
    let outline = count
        .into_values()
        .filter(|(n, _)| *n == 1)
        .map(|(_, s)| s)
        .collect();
    let normal = (dot(area, area) > 0.0).then(|| unit(area));
    let (lo, hi) = if tris.is_empty() {
        fallback.map_or(([0.0; 3], [0.0; 3]), |r| (r.min, r.max))
    } else {
        topo_core::mesh::bounds(&tris)
    };
    let extent = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max);
    let spacing = (extent / 4.0).max(0.035 * big);
    let mut samples: Vec<(V, V)> = vec![];
    for t in &tris {
        let c = scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0);
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        if dot(n, n) <= 0.0 {
            continue;
        }
        if samples
            .iter()
            .all(|(p, _)| dot(sub(*p, c), sub(*p, c)).sqrt() >= spacing)
        {
            samples.push((c, unit(n)));
            if samples.len() >= 30 {
                break;
            }
        }
    }
    let centre = std::array::from_fn(|a| 0.5 * (lo[a] + hi[a]));
    if samples.is_empty() {
        samples.push((centre, normal.unwrap_or([0.0; 3])));
    }
    Patch {
        tris,
        outline,
        samples,
        normal,
        centre,
    }
}

impl App {
    /// The shown surface as triangles (scene coordinates), kept until the scene changes.
    fn shown_tris(&self) -> Arc<Vec<Tri>> {
        let s = &self.scene.surface;
        let at = Arc::as_ptr(s) as usize;
        let mut c = self.study.shown.borrow_mut();
        if let Some((k, t)) = c.as_ref() {
            if *k == at {
                return t.clone();
            }
        }
        let p = |i: u32| s.points[i as usize].map(|v| v as f64);
        let t: Arc<Vec<Tri>> = Arc::new(
            s.triangles
                .iter()
                .map(|t| [p(t[0]), p(t[1]), p(t[2])])
                .collect(),
        );
        *c = Some((at, t.clone()));
        t
    }

    /// Drawn shapes are picked on the shown surface; parts on their own triangles.
    fn drawn(&self) -> bool {
        let d = &self.doc.design;
        !d.shapes.is_empty() || d.solids.is_empty()
    }

    /// What the parts' surfaces are, by address, to know when kept results are out of date.
    fn surface_key(&self) -> Vec<(usize, usize)> {
        let d = &self.doc.design;
        let mut key: Vec<(usize, usize)> = d
            .solids
            .iter()
            .filter(|s| s.role != Role::Hole)
            .map(|s| {
                (
                    s.part.triangles().as_ptr() as usize,
                    s.part.triangles().len(),
                )
            })
            .collect();
        if self.drawn() {
            key.push((Arc::as_ptr(&self.scene.surface) as usize, usize::MAX));
        }
        key
    }

    /// The surface places are found on: the shown one for drawn shapes, else the parts'
    /// (kept until they change).
    fn place_surface(&self) -> Arc<Vec<Tri>> {
        if self.drawn() {
            return self.shown_tris();
        }
        let key = self.surface_key();
        if let Some((k, t)) = self.study.surface.borrow().as_ref() {
            if *k == key {
                return t.clone();
            }
        }
        let t: Arc<Vec<Tri>> = Arc::new(
            self.doc
                .design
                .solids
                .iter()
                .filter(|s| s.role != Role::Hole)
                .flat_map(|s| s.part.triangles().iter().copied())
                .collect(),
        );
        *self.study.surface.borrow_mut() = Some((key, t.clone()));
        t
    }

    /// What hides edges from the camera when picking (kept until the parts change).
    fn pick_cover(&self) -> Arc<Vec<Tri>> {
        if self.drawn() {
            return self.shown_tris();
        }
        self.place_surface()
    }

    /// Which triangles meet along each edge of a surface, kept per surface.
    fn adjacency(&self, tris: &[Tri]) -> Arc<topo_core::mesh::Adjacency> {
        let key = (tris.as_ptr() as usize, tris.len());
        if let Some(a) = self.study.adjacency.borrow().get(&key) {
            return a.clone();
        }
        let a = Arc::new(topo_core::mesh::Adjacency::new(tris));
        let mut c = self.study.adjacency.borrow_mut();
        if c.len() > 8 {
            c.clear();
        }
        c.insert(key, a.clone());
        a
    }

    /// Sharp edges to pick (the parts' own, and the drawn surface's), and their ends.
    fn pick_edges(&self) -> (Arc<Vec<[V; 2]>>, Arc<EdgeEnds>) {
        let d = &self.doc.design;
        let key = self.surface_key();
        let mut c = self.study.edges.borrow_mut();
        if let Some((k, e, ends)) = c.as_ref() {
            if *k == key {
                return (e.clone(), ends.clone());
            }
        }
        let mut out: Vec<[V; 2]> = vec![];
        for s in d.solids.iter().filter(|s| s.role != Role::Hole) {
            out.extend(topo_cad::mesh::sharp_edges(s.part.triangles()));
        }
        if self.drawn() {
            out.extend(
                self.scene
                    .edges
                    .iter()
                    .map(|e| [[e[0], e[1], e[2]], [e[3], e[4], e[5]]].map(|p| p.map(f64::from))),
            );
        }
        let ends = Arc::new(edge_ends(&out));
        let e = Arc::new(out);
        *c = Some((key, e.clone(), ends.clone()));
        (e, ends)
    }

    /// What a place looks like on the part (kept until the part changes; only found again
    /// when it is not kept).
    fn patch(&self, place: &Place) -> Arc<Patch> {
        let d = &self.doc.design;
        let big = d.size.iter().fold(1e-9f64, |m, v| m.max(*v));
        let surface = self.surface_key();
        let stamp = surface.iter().fold(0u64, |a, (p, n)| {
            a.rotate_left(13) ^ (*p as u64) ^ (*n as u64).rotate_left(29)
        });
        let mut key = key_of(&place.numbers());
        key[7] = stamp
            ^ match place {
                Place::Faces(f) => 1 + f.solid as u64,
                Place::Region(_) => 1 << 40,
                Place::Edge { .. } => 2 << 40,
                Place::Plane { .. } => 3 << 40,
            };
        if let Place::Plane { normal, .. } = place {
            // The box and point fill the first nine numbers; the normal tells planes apart.
            key[6] ^= normal
                .iter()
                .fold(0u64, |a, v| a.rotate_left(21) ^ v.to_bits());
        }
        if let Some(p) = self.study.patches.borrow().get(&key) {
            return p.clone();
        }
        let h = cell(d);
        let made = match *place {
            Place::Faces(f) => {
                let Some(s) = d.solids.get(f.solid) else {
                    return Arc::default();
                };
                let tris = s.part.triangles();
                let start = topo_core::mesh::nearest(tris, f.seed);
                let ids = self.adjacency(tris).patch(tris, start, f.angle, f.spread);
                patch_from(ids.iter().map(|&i| tris[i]).collect(), big, None)
            }
            Place::Region(r) => {
                let slack = 1e-6 * big;
                let tris = self
                    .place_surface()
                    .iter()
                    .filter(|t| {
                        let c = scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0);
                        inside(&r, c, slack)
                    })
                    .copied()
                    .collect();
                let mut p = patch_from(tris, big, Some(r));
                p.outline.clear();
                p.normal = None;
                p.centre = region_centre(&r);
                p
            }
            Place::Edge { a, b } => {
                let samples = (0..5)
                    .map(|k| (add(a, scale(sub(b, a), (k as f64 + 0.5) / 5.0)), [0.0; 3]))
                    .collect();
                Patch {
                    tris: vec![],
                    outline: vec![[a, b]],
                    samples,
                    normal: None,
                    centre: scale(add(a, b), 0.5),
                }
            }
            Place::Plane {
                region,
                point,
                normal,
            } => {
                let l = topo_core::design::Locus::Plane {
                    region,
                    point,
                    normal,
                };
                let tris = self
                    .place_surface()
                    .iter()
                    .filter(|t| {
                        let c = scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0);
                        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
                        l.distance(c, false) <= 0.5 * h && dot(unit(n), normal).abs() > 0.95
                    })
                    .copied()
                    .collect();
                let mut p = patch_from(tris, big, Some(region));
                p.normal = Some(unit(normal));
                p
            }
        };
        let p = Arc::new(made);
        let mut c = self.study.patches.borrow_mut();
        if c.len() > 256 {
            c.clear();
        }
        c.insert(key, p.clone());
        p
    }

    /// The patch under the pointer: kept while the pointer stays on the same face, so moving
    /// over a big part does not search it again every frame.
    fn hover_patch(&self, hit: &Hit, as_point: bool) -> (Place, Arc<Patch>) {
        let d = &self.doc.design;
        let Hit::Face {
            point,
            normal,
            solid,
            tri,
        } = *hit
        else {
            let shown = self.shown_tris();
            let place = place_of(hit, d, &shown, as_point);
            let p = self.patch(&place);
            return (place, p);
        };
        if as_point {
            let place = place_of(hit, d, &[], true);
            return (place, self.patch(&place));
        }
        let surface = self.surface_key();
        if let Some(c) = self.study.hover_patch.borrow().as_ref() {
            if c.surface == surface && c.solid == solid && c.ids.contains(&tri) {
                return (c.place, c.patch.clone());
            }
        }
        let big = d.size.iter().fold(1e-9f64, |m, v| m.max(*v));
        let shown;
        let (tris, angle, spread): (&[Tri], f64, f64) = match solid {
            Some(s) => (d.solids[s].part.triangles(), 30.0, 180.0),
            None => {
                shown = self.shown_tris();
                (&shown[..], 30.0, 30.0)
            }
        };
        if tri >= tris.len() {
            return (place_of(hit, d, tris, false), Arc::default());
        }
        let ids = self.adjacency(tris).patch(tris, tri, angle, spread);
        let picked: Vec<Tri> = ids.iter().map(|&i| tris[i]).collect();
        let place = match solid {
            Some(s) => Place::Faces(Faces {
                solid: s,
                seed: point,
                angle,
                spread,
            }),
            None => plane_place(&picked, point, normal, cell(d)),
        };
        let patch = Arc::new(patch_from(picked, big, None));
        *self.study.hover_patch.borrow_mut() = Some(HoverCache {
            surface,
            solid,
            ids: ids.into_iter().collect(),
            place,
            patch: patch.clone(),
        });
        (place, patch)
    }

    /// The outward normal of a place: only faces have one (edges and points do not).
    fn place_normal(&self, place: &Place) -> Option<V> {
        match place {
            Place::Faces(_) | Place::Plane { .. } => self.patch(place).normal,
            Place::Region(_) | Place::Edge { .. } => None,
        }
    }

    /// The places a support or load acts on, as the form lists them.
    fn places(&self, e: Editing) -> Vec<Place> {
        let d = &self.doc.design;
        let (picks, faces) = match e {
            Editing::Fixture(i) => match d.supports.get(i) {
                Some(s) => (&s.picks, s.faces),
                None => return vec![],
            },
            Editing::Load(i) | Editing::Gravity(i) | Editing::Mass(i) => match d.loads.get(i) {
                Some(l) => (&l.picks, l.faces),
                None => return vec![],
            },
            _ => return vec![],
        };
        if picks.is_empty() {
            faces.map(Place::Faces).into_iter().collect()
        } else {
            picks.clone()
        }
    }

    /// Writes the list back: picks replace the face and box; the box follows them so the
    /// design space draws them where they are.
    fn set_places(&mut self, e: Editing, places: Vec<Place>) {
        let boxes: Vec<Region> = places
            .iter()
            .filter_map(|p| self.doc.design.place_box(p))
            .collect();
        let d = &mut self.doc.design;
        let (picks, faces, region) = match e {
            Editing::Fixture(i) => match d.supports.get_mut(i) {
                Some(s) => (&mut s.picks, &mut s.faces, &mut s.region),
                None => return,
            },
            Editing::Load(i) | Editing::Gravity(i) | Editing::Mass(i) => match d.loads.get_mut(i) {
                Some(l) => (&mut l.picks, &mut l.faces, &mut l.region),
                None => return,
            },
            _ => return,
        };
        *faces = None;
        if let Some(first) = boxes.first() {
            let mut r = *first;
            for b in &boxes[1..] {
                for a in 0..3 {
                    r.min[a] = r.min[a].min(b.min[a]);
                    r.max[a] = r.max[a].max(b.max[a]);
                }
            }
            *region = r;
        }
        *picks = places;
    }

    /// Whether two places are the same face, edge or point (a second click takes it off).
    fn same_place(&self, a: &Place, b: &Place) -> bool {
        let big = self.doc.design.size.iter().fold(1e-9f64, |m, v| m.max(*v));
        match (a, b) {
            (Place::Faces(x), Place::Faces(y)) if x.solid == y.solid => self
                .patch(a)
                .tris
                .iter()
                .any(|t| topo_core::mesh::distance(y.seed, t) < 1e-7 * big),
            (Place::Edge { a: p, b: q }, Place::Edge { a: r, b: t }) => {
                let s = 1e-6 * big;
                let near = |u: V, v: V| dot(sub(u, v), sub(u, v)).sqrt() <= s;
                (near(*p, *r) && near(*q, *t)) || (near(*p, *t) && near(*q, *r))
            }
            (Place::Plane { region: x, .. }, Place::Plane { point, normal, .. }) => {
                let n = self.place_normal(a).unwrap_or([0.0; 3]);
                inside(x, *point, 1e-7 * big) && dot(n, unit(*normal)) > 0.99
            }
            (Place::Region(x), Place::Region(y)) => {
                let s = 1e-7 * big;
                inside(x, region_centre(y), s)
                    && inside(y, region_centre(x), s)
                    && (0..3).all(|k| {
                        let (p, q) = (x.max[k] - x.min[k], y.max[k] - y.min[k]);
                        (p - q).abs() <= 0.5 * p.max(q) + s
                    })
            }
            _ => false,
        }
    }

    /// What clicks in the view pick for the open form.
    fn study_filter(&self, e: Editing) -> PickFilter {
        let d = &self.doc.design;
        if self.study.aiming {
            return match self.study.aim {
                Aim::Edge => PickFilter::EDGES,
                Aim::Face => PickFilter::FACES,
                _ => PickFilter::NONE,
            };
        }
        match e {
            Editing::Fixture(_) | Editing::Mass(_) => PickFilter::ALL,
            Editing::Load(i) => match d.loads.get(i).map(|l| &l.kind) {
                Some(LoadKind::Pressure(_)) => PickFilter::FACES,
                Some(LoadKind::Spin { .. }) | None => PickFilter::NONE,
                Some(_) => PickFilter::ALL,
            },
            _ => PickFilter::NONE,
        }
    }

    /// Hover and clicks on the part while a fixture or load form is open.
    pub fn study_pointer(&mut self, ui: &Ui, resp: &egui::Response, rect: Rect) {
        self.study.hover = None;
        let e = match self.panel {
            Panel::Properties(
                e @ (Editing::Fixture(_)
                | Editing::Load(_)
                | Editing::Gravity(_)
                | Editing::Mass(_)),
            ) => e,
            _ => {
                // The form closed: the next one starts afresh, even on the same item.
                self.study.open = None;
                return;
            }
        };
        let filter = self.study_filter(e);
        if filter == PickFilter::NONE {
            return;
        }
        let Some(q) = resp.hover_pos() else {
            return;
        };
        let shown = if self.drawn() {
            self.shown_tris()
        } else {
            Arc::default()
        };
        let (edges, ends) = self.pick_edges();
        let cover = self.pick_cover();
        let size = self.scene.size;
        let hit = pick::pick(
            &self.camera,
            size,
            rect,
            q,
            &self.doc.design,
            &shown,
            &cover,
            &edges,
            filter,
        )
        .map(|h| match h {
            // A picked piece of an edge stands for the whole straight edge.
            Hit::Edge { a, b } => {
                let (a, b) = whole_edge(&edges, &ends, a, b);
                Hit::Edge { a, b }
            }
            other => other,
        });
        self.study.hover = hit;
        if hit.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if let (true, Some(h)) = (resp.clicked(), hit) {
            self.study_click(e, h);
        }
    }

    /// A click on the part: picks the load's edge or face to point along, or adds the place
    /// to the list (or takes it off when it is there already).
    pub fn study_click(&mut self, e: Editing, hit: Hit) {
        if self.study.aiming {
            if let Some(r) = reference_of(&hit) {
                self.study.reference = Some(r);
                self.study.aiming = false;
            }
            return;
        }
        let (place, _) = self.hover_patch(&hit, matches!(e, Editing::Mass(_)));
        let mut places = self.places(e);
        let before = places.len();
        places.retain(|p| !self.same_place(p, &place));
        if places.len() == before {
            places.push(place);
        }
        self.set_places(e, places);
    }

    /// Sets the form's state when a different fixture or load opens.
    pub(crate) fn study_open(&mut self, e: Editing) {
        if self.study.open == Some(e) {
            return;
        }
        let new = self.editing_before.as_ref().is_some_and(|b| match e {
            Editing::Fixture(i) => i >= b.supports.len(),
            Editing::Load(i) | Editing::Gravity(i) | Editing::Mass(i) => i >= b.loads.len(),
            _ => false,
        });
        let length = |v: &[f64; 3]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
        let s = &mut self.study;
        s.open = Some(e);
        s.out = false;
        s.flip = false;
        s.reference = None;
        s.tilt = 0.0;
        s.aiming = false;
        s.aim = Aim::Components;
        s.magnitude = 0.0;
        if let Editing::Load(i) | Editing::Gravity(i) = e {
            match self.doc.design.loads.get(i).map(|l| &l.kind) {
                Some(LoadKind::Force(v) | LoadKind::Torque(v)) => {
                    s.magnitude = length(v);
                    if new {
                        s.aim = Aim::Normal;
                    }
                }
                Some(LoadKind::Gravity(v)) => {
                    s.magnitude = length(v);
                    if v[0] == 0.0 && v[2] == 0.0 && v[1] < 0.0 {
                        s.aim = Aim::Down;
                    }
                }
                _ => {}
            }
        }
    }

    /// The fixture form: type and the picked places.
    pub fn fixture_form(&mut self, ui: &mut Ui, i: usize) {
        let e = Editing::Fixture(i);
        self.study_open(e);
        let two_d = self.doc.design.two_d;
        let s = &mut self.doc.design.supports[i];
        ui.text_edit_singleline(&mut s.name);
        ui.horizontal_wrapped(|ui| {
            ui.label("Type");
            ui.selectable_value(&mut s.kind, SupportKind::Fixed, "Fixed");
            ui.selectable_value(&mut s.kind, SupportKind::Roller, "Roller");
            ui.selectable_value(&mut s.kind, SupportKind::Pin, "Pin");
        });
        match s.kind {
            SupportKind::Fixed => {
                ui.horizontal(|ui| {
                    ui.label("Hold");
                    for (a, name) in ["x", "y", "z"].into_iter().enumerate() {
                        if !(two_d && a == 2) {
                            ui.checkbox(&mut s.fix[a], name);
                        }
                    }
                });
            }
            SupportKind::Roller => {
                self.dim_text(
                    ui,
                    "Holds only the direction into the face; it may slide along it.",
                );
            }
            SupportKind::Pin => {
                if s.fix != [true; 3] {
                    s.fix = [true; 3];
                }
                self.dim_text(ui, "Holds the points in place; they may still turn.");
            }
        }
        ui.add_space(6.0);
        self.places_ui(ui, e, "faces, edges or points");
    }

    /// The list of picked places with a remove button each, and the box fallback.
    fn places_ui(&mut self, ui: &mut Ui, e: Editing, what: &str) {
        let ink = self.ink();
        let places = self.places(e);
        let h = cell(&self.doc.design);
        let parts = self.doc.design.solids.len();
        ui.label(RichText::new("Picked").strong().color(ink.text));
        let mut remove = None;
        for (k, p) in places.iter().enumerate() {
            let label = match p {
                Place::Faces(f) if parts > 1 => format!("Face on part {}", f.solid + 1),
                Place::Faces(_) => "Face".to_string(),
                Place::Edge { .. } => "Edge".into(),
                Place::Plane { .. } => "Face (drawn part)".into(),
                Place::Region(r) => {
                    let thin = (0..3).filter(|&a| r.max[a] - r.min[a] < 1.5 * h).count();
                    match thin {
                        3 => "Point".into(),
                        2 => "Edge".into(),
                        _ => "Box".into(),
                    }
                }
            };
            ui.horizontal(|ui| {
                let size = egui::vec2(22.0, 20.0);
                let gone = crate::shell::icon_button(
                    ui,
                    ink,
                    Icon::Cancel,
                    None,
                    "Remove",
                    size,
                    false,
                    true,
                )
                .on_hover_text("Take this off the list");
                if gone.clicked() {
                    remove = Some(k);
                }
                ui.label(format!("{}. {label}", k + 1));
            });
        }
        if let Some(k) = remove {
            let mut p = places.clone();
            p.remove(k);
            self.set_places(e, p);
        }
        let needs = self.doc.design.needs_picks();
        if places.is_empty() {
            let text = if needs {
                "Pick places: nothing is picked yet, and the study will not run until something is."
            } else {
                "Nothing picked yet: the box below is used."
            };
            ui.label(RichText::new(text).color(ink.accent));
        }
        self.dim_text(
            ui,
            format!(
                "Click {what} of the part in the view to add them; click again to take one off. \
                 Turn the view to reach any side."
            ),
        );
        if needs {
            // A modelled part is held and loaded only where it is picked.
            return;
        }
        let u = self.doc.design.units;
        let two_d = self.doc.design.two_d;
        egui::CollapsingHeader::new("Advanced: box region")
            .id_salt(("box region", e_key(e)))
            .default_open(places.is_empty())
            .show(ui, |ui| {
                let d = &mut self.doc.design;
                let r = match e {
                    Editing::Fixture(i) => d.supports.get_mut(i).map(|s| &mut s.region),
                    Editing::Load(i) | Editing::Gravity(i) | Editing::Mass(i) => {
                        d.loads.get_mut(i).map(|l| &mut l.region)
                    }
                    _ => None,
                };
                let Some(r) = r else { return };
                ui.label(
                    RichText::new("Used only when nothing is picked (as in older projects).")
                        .small()
                        .color(ink.dim),
                );
                for (a, name) in ["x", "y", "z"].into_iter().enumerate() {
                    if two_d && a == 2 {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.label(name);
                        any(ui, u, Quantity::Length, &mut r.min[a]);
                        ui.label("to");
                        any(ui, u, Quantity::Length, &mut r.max[a]);
                    });
                }
            });
    }

    /// The direction choices of a force, torque or gravity, and its size.
    fn direction_ui(&mut self, ui: &mut Ui, e: Editing, q: Quantity, choices: &[Aim]) {
        let ink = self.ink();
        let u = self.doc.design.units;
        let two_d = self.doc.design.two_d;
        let places = self.places(e);
        let normals: Vec<V> = places.iter().filter_map(|p| self.place_normal(p)).collect();
        let face = normals.first().copied();
        // Faces turned different ways cannot share one force square to them all.
        let mixed = normals.iter().any(|n| dot(*n, normals[0]) < 0.999);
        let area: f64 = places
            .iter()
            .filter(|p| self.place_normal(p).is_some())
            .map(|p| {
                self.patch(p)
                    .tris
                    .iter()
                    .map(|t| {
                        0.5 * dot(
                            cross(sub(t[1], t[0]), sub(t[2], t[0])),
                            cross(sub(t[1], t[0]), sub(t[2], t[0])),
                        )
                        .sqrt()
                    })
                    .sum::<f64>()
            })
            .sum();
        let only_edges = !places.is_empty() && normals.is_empty();
        let gravity = matches!(e, Editing::Gravity(_));
        let mut to_pressure = None;
        let s = &mut self.study;
        let before = s.aim;
        egui::ComboBox::from_id_salt(("aim", e_key(e)))
            .selected_text(s.aim.label())
            .width(ui.available_width().min(220.0))
            .show_ui(ui, |ui| {
                for a in choices {
                    ui.selectable_value(&mut s.aim, *a, a.label());
                }
            });
        if s.aim != before {
            s.reference = None;
            s.aiming = matches!(s.aim, Aim::Edge | Aim::Face);
            s.flip = false;
        }
        match s.aim {
            Aim::Normal => {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut s.out, false, "Into the face");
                    ui.selectable_value(&mut s.out, true, "Out of it");
                });
                if only_edges {
                    ui.label(
                        RichText::new(
                            "Only edges or points are picked, and they have no normal. Pick a \
                             face, or choose Along a picked edge or Components.",
                        )
                        .color(ink.accent),
                    );
                } else if face.is_none() {
                    ui.label(RichText::new("Pick a face of the part.").color(ink.accent));
                } else if mixed {
                    ui.label(
                        RichText::new(
                            "The picked faces point different ways; this force is square to the \
                             first one only. A pressure pushes square to each face.",
                        )
                        .color(ink.accent),
                    );
                    if area > 0.0
                        && ui
                            .button("Make it a pressure")
                            .on_hover_text("The same total, square to every picked face")
                            .clicked()
                    {
                        let sign = if s.out { -1.0 } else { 1.0 };
                        to_pressure = Some(sign * s.magnitude / area);
                    }
                }
            }
            Aim::Edge | Aim::Face => {
                let what = if s.aim == Aim::Edge { "edge" } else { "face" };
                let text = if s.aiming {
                    format!("Click an {what} in the view...")
                } else if s.reference.is_some() {
                    format!("Pick another {what}")
                } else {
                    format!("Pick the {what}")
                };
                if ui.selectable_label(s.aiming, text).clicked() {
                    s.aiming = !s.aiming;
                }
                if s.aim == Aim::Edge && !gravity {
                    ui.horizontal(|ui| {
                        ui.label("Turned toward the face by");
                        ui.add(
                            egui::DragValue::new(&mut s.tilt)
                                .range(-90.0..=90.0)
                                .speed(1.0)
                                .suffix(" deg"),
                        );
                    });
                }
            }
            Aim::Down | Aim::Components => {}
        }
        if gravity {
            s.tilt = 0.0;
        }
        let aim = s.aim;
        let dir = direction(s, face);
        let mut reverse = false;
        let d = &mut self.doc.design;
        if let (Some(p), Editing::Load(i)) = (to_pressure, e) {
            if let Some(l) = d.loads.get_mut(i) {
                l.kind = LoadKind::Pressure(p);
            }
            return;
        }
        let Some(v) = (match e {
            Editing::Load(i) | Editing::Gravity(i) => match d.loads.get_mut(i).map(|l| &mut l.kind)
            {
                Some(LoadKind::Force(v) | LoadKind::Torque(v) | LoadKind::Gravity(v)) => Some(v),
                _ => None,
            },
            _ => None,
        }) else {
            return;
        };
        let flat: &[usize] = match (two_d, q) {
            (true, Quantity::Torque) => &[2],
            (true, _) => &[0, 1],
            _ => &[0, 1, 2],
        };
        if aim == Aim::Components {
            for &a in flat {
                ui.horizontal(|ui| {
                    ui.label(["x", "y", "z"][a]);
                    any(ui, u, q, &mut v[a]);
                });
            }
            self.study.magnitude = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        } else {
            ui.horizontal(|ui| {
                ui.label("Size");
                number(ui, u, q, &mut self.study.magnitude, 0.0);
            });
            if let Some(dir) = dir {
                let mut w = scale(dir, self.study.magnitude);
                for (a, x) in w.iter_mut().enumerate() {
                    if !flat.contains(&a) {
                        *x = 0.0;
                    }
                }
                *v = w;
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("Reverse")
                .on_hover_text("Point the other way")
                .clicked()
            {
                reverse = true;
            }
            let shown: Vec<String> = flat
                .iter()
                .map(|&a| format!("{} {}", ["x", "y", "z"][a], u.text(q, v[a])))
                .collect();
            ui.label(RichText::new(shown.join("  ")).small().color(ink.dim));
        });
        if reverse {
            match aim {
                Aim::Components => *v = v.map(|x| -x),
                Aim::Normal => self.study.out = !self.study.out,
                _ => self.study.flip = !self.study.flip,
            }
        }
    }

    /// The load form: kind, direction and size, case, and the picked places.
    pub fn load_form(&mut self, ui: &mut Ui, i: usize, e: Editing) {
        self.study_open(e);
        let ink = self.ink();
        let d = &mut self.doc.design;
        let (u, two_d) = (d.units, d.two_d);
        let cases: Vec<String> = d.cases.iter().map(|c| c.name.clone()).collect();
        let size = d.size;
        let gravity: [f64; 3] = d
            .loads
            .iter()
            .filter(|l| l.case == d.loads[i].case)
            .filter_map(|l| match l.kind {
                LoadKind::Gravity(g) => Some(g),
                _ => None,
            })
            .fold([0.0; 3], add);
        let l = &mut d.loads[i];
        ui.text_edit_singleline(&mut l.name);
        if let Editing::Load(_) = e {
            ui.horizontal_wrapped(|ui| {
                let kinds = [
                    ("Force", LoadKind::Force([0.0, -1000.0, 0.0])),
                    ("Pressure", LoadKind::Pressure(1e6)),
                    ("Torque", LoadKind::Torque([0.0, 0.0, 10.0])),
                    (
                        "Spin",
                        LoadKind::Spin {
                            axis: [0.0, 0.0, 1.0],
                            point: [size[0] / 2.0, size[1] / 2.0, 0.0],
                            rpm: 3000.0,
                        },
                    ),
                ];
                for (name, new) in kinds {
                    let on = std::mem::discriminant(&l.kind) == std::mem::discriminant(&new);
                    if ui.selectable_label(on, name).clicked() && !on {
                        if let LoadKind::Force(v) | LoadKind::Torque(v) = new {
                            self.study.magnitude = v.iter().map(|x| x * x).sum::<f64>().sqrt();
                        }
                        l.kind = new;
                    }
                }
            });
        }
        let mut places = true;
        match &mut l.kind {
            LoadKind::Force(_) => {
                self.direction_ui(
                    ui,
                    e,
                    Quantity::Force,
                    &[Aim::Normal, Aim::Edge, Aim::Face, Aim::Components],
                );
            }
            LoadKind::Torque(_) => {
                self.dim_text(
                    ui,
                    "Twists about this axis, through the middle of what is picked.",
                );
                self.direction_ui(
                    ui,
                    e,
                    Quantity::Torque,
                    &[Aim::Normal, Aim::Edge, Aim::Face, Aim::Components],
                );
            }
            LoadKind::Gravity(_) => {
                places = false;
                self.dim_text(ui, "The part's own weight, in any direction.");
                self.direction_ui(
                    ui,
                    e,
                    Quantity::Acceleration,
                    &[Aim::Down, Aim::Edge, Aim::Face, Aim::Components],
                );
            }
            LoadKind::Pressure(p) => {
                ui.horizontal(|ui| {
                    ui.label("Pressure");
                    any(ui, u, Quantity::Stress, p);
                });
                ui.horizontal(|ui| {
                    if ui
                        .button("Reverse")
                        .on_hover_text("Pull out of the faces instead of pushing in")
                        .clicked()
                    {
                        *p = -*p;
                    }
                    let text = if *p >= 0.0 {
                        "Pushes into the faces"
                    } else {
                        "Pulls out of the faces"
                    };
                    ui.label(RichText::new(text).small().color(ink.dim));
                });
            }
            LoadKind::Mass { kg } => {
                ui.horizontal(|ui| {
                    ui.label("Mass");
                    ui.add(
                        egui::DragValue::new(kg)
                            .speed(0.05)
                            .range(0.0..=1e9)
                            .suffix(" kg"),
                    );
                });
                let g = gravity.iter().map(|x| x * x).sum::<f64>().sqrt();
                let text = if g > 0.0 {
                    format!(
                        "Weighs {} with its case's gravity.",
                        u.text(Quantity::Force, *kg * g)
                    )
                } else {
                    "Its case has no gravity yet: add Gravity for it to weigh anything.".into()
                };
                ui.label(RichText::new(text).small().color(ink.dim));
            }
            LoadKind::Spin { axis, point, rpm } => {
                places = false;
                ui.add(egui::DragValue::new(rpm).range(0.0..=1e6).suffix(" rpm"));
                ui.horizontal(|ui| {
                    ui.label("Axis");
                    for (a, name) in ["x", "y", "z"].into_iter().enumerate() {
                        let mut v = [0.0; 3];
                        v[a] = 1.0;
                        if !two_d || a == 2 {
                            ui.selectable_value(axis, v, name);
                        }
                    }
                });
                ui.label("Through");
                for (a, x) in point.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(["x", "y", "z"][a]);
                        any(ui, u, Quantity::Length, x);
                    });
                }
            }
        }
        let l = &mut self.doc.design.loads[i];
        if cases.len() > 1 {
            egui::ComboBox::from_label("Case")
                .selected_text(&cases[l.case.min(cases.len() - 1)])
                .show_ui(ui, |ui| {
                    for (k, c) in cases.iter().enumerate() {
                        ui.selectable_value(&mut l.case, k, c);
                    }
                });
        }
        if places {
            ui.add_space(6.0);
            let what = match l.kind {
                LoadKind::Pressure(_) => "faces",
                LoadKind::Mass { .. } => "a point, edge or face",
                _ => "faces, edges or points",
            };
            let pressure = matches!(l.kind, LoadKind::Pressure(_));
            self.places_ui(ui, e, what);
            if self.places(e).len() > 1 && !pressure {
                self.dim_text(ui, "The total is shared over everything picked.");
            }
        }
    }

    /// Supports and loads as view lines: arrows along each load (a field of them over a
    /// picked face), ground marks for fixtures, and what the pointer is over.
    pub fn study_marks(&self, out: &mut Vec<Mark>) {
        let d = &self.doc.design;
        let t = self.theme();
        let big = d.size.iter().fold(1e-9f64, |m, v| m.max(*v));
        let fixture = theme::rgb(&t.info);
        let force = theme::rgb(&t.warning);
        let pressure = theme::rgb(&t.danger);
        let twist = theme::rgb(&t.accent);
        let weight = theme::rgb(&t.success);
        let mid: V = d.size.map(|v| v * 0.5);
        let needs = d.needs_picks();
        let places_of = |picks: &[Place], faces: Option<Faces>, region: Region| -> Vec<Place> {
            if !picks.is_empty() {
                picks.to_vec()
            } else if let Some(f) = faces {
                vec![Place::Faces(f)]
            } else if needs {
                // Nothing is picked yet, and no box stands in for it.
                vec![]
            } else {
                vec![Place::Region(region)]
            }
        };
        // A normal that faces away from the middle of the part when the face gives none.
        let outward = |p: &Patch, at: V, n: V| -> V {
            if dot(n, n) > 0.0 {
                n
            } else if let Some(n) = p.normal {
                n
            } else {
                let away = sub(at, mid);
                if dot(away, away) > 0.0 {
                    unit(away)
                } else {
                    [0.0, 1.0, 0.0]
                }
            }
        };
        let outline = |out: &mut Vec<Mark>, place: &Place, p: &Patch, c: [f32; 3]| {
            for s in &p.outline {
                out.push(line(s[0], s[1], c));
            }
            if let Place::Region(r) = place {
                cage(out, r, 0.004 * big, c);
            }
        };
        for s in &d.supports {
            for place in places_of(&s.picks, s.faces, s.region) {
                let p = self.patch(&place);
                outline(out, &place, &p, fixture);
                for (at, n) in p.samples.iter().take(16) {
                    let n = outward(&p, *at, *n);
                    ground(out, *at, n, 0.04 * big, s.kind, fixture);
                }
            }
        }
        for l in &d.loads {
            match l.kind {
                LoadKind::Gravity(g) => {
                    if dot(g, g) > 0.0 {
                        // Outside the part on the side it is pulled from, pointing at the
                        // centre of mass, so it shows from any usual view.
                        let (c, [lo, hi]) = self.centre_of_mass();
                        let dir = unit(g);
                        let reach = (0..8)
                            .map(|i| {
                                let p: V = std::array::from_fn(|a| {
                                    if i >> a & 1 == 1 {
                                        hi[a]
                                    } else {
                                        lo[a]
                                    }
                                });
                                dot(sub(c, p), dir)
                            })
                            .fold(0.0, f64::max);
                        let tip = sub(c, scale(dir, reach + 0.04 * big));
                        arrow(out, sub(tip, scale(dir, 0.2 * big)), tip, 1, weight);
                        let s = 0.015 * big;
                        for k in 0..3 {
                            let mut e = [0.0; 3];
                            e[k] = s;
                            out.push(line(sub(c, e), add(c, e), weight));
                        }
                    }
                    continue;
                }
                LoadKind::Spin { axis, point, .. } => {
                    if dot(axis, axis) > 0.0 {
                        ring(out, point, unit(axis), 0.12 * big, twist);
                        let a = scale(unit(axis), 0.15 * big);
                        out.push(line(sub(point, a), add(point, a), twist));
                    }
                    continue;
                }
                _ => {}
            }
            let places = places_of(&l.picks, l.faces, l.region);
            let patches: Vec<Arc<Patch>> = places.iter().map(|p| self.patch(p)).collect();
            let colour = match l.kind {
                LoadKind::Pressure(_) => pressure,
                LoadKind::Torque(_) => twist,
                LoadKind::Mass { .. } => weight,
                _ => force,
            };
            for (place, p) in places.iter().zip(&patches) {
                outline(out, place, p, colour.map(|v| v * 0.7));
            }
            match l.kind {
                LoadKind::Force(v) if dot(v, v) > 0.0 => {
                    let dir = unit(v);
                    for p in &patches {
                        for (at, n) in &p.samples {
                            let n = outward(p, *at, *n);
                            pointed(out, *at, dir, n, 0.075 * big, force);
                        }
                    }
                }
                LoadKind::Pressure(v) if v != 0.0 => {
                    for p in &patches {
                        for (at, n) in &p.samples {
                            let n = outward(p, *at, *n);
                            let dir = scale(n, -v.signum());
                            pointed(out, *at, dir, n, 0.06 * big, pressure);
                        }
                    }
                }
                LoadKind::Torque(v) if dot(v, v) > 0.0 => {
                    let c = centre(&patches);
                    let dir = unit(v);
                    let a = scale(dir, 0.18 * big);
                    arrow(out, c, add(c, a), 2, twist);
                    ring(out, c, dir, 0.07 * big, twist);
                }
                LoadKind::Mass { .. } => {
                    let g: V = d
                        .loads
                        .iter()
                        .filter(|k| k.case == l.case)
                        .filter_map(|k| match k.kind {
                            LoadKind::Gravity(g) => Some(g),
                            _ => None,
                        })
                        .fold([0.0; 3], add);
                    let dir = if dot(g, g) > 0.0 {
                        unit(g)
                    } else {
                        [0.0, -1.0, 0.0]
                    };
                    for p in &patches {
                        let c = p.centre;
                        let r = Region {
                            min: sub(c, [0.012 * big; 3]),
                            max: add(c, [0.012 * big; 3]),
                        };
                        cage(out, &r, 0.0, weight);
                        arrow(out, c, add(c, scale(dir, 0.12 * big)), 1, weight);
                    }
                }
                _ => {}
            }
        }
        // What the pointer is over.
        let hot = theme::rgb(&t.accent);
        match self.study.hover {
            Some(h @ Hit::Face { .. }) => {
                let as_point = matches!(self.panel, Panel::Properties(Editing::Mass(_)));
                let aiming = self.study.aiming;
                let (place, p) = self.hover_patch(&h, as_point || aiming);
                outline(out, &place, &p, hot);
                if let Hit::Face { point, normal, .. } = h {
                    arrow(out, point, add(point, scale(normal, 0.05 * big)), 1, hot);
                }
            }
            Some(Hit::Edge { a, b }) => {
                let n = scale(unit(sub(a, mid)), 0.002 * big);
                out.push(line(a, b, hot));
                out.push(line(add(a, n), add(b, n), hot));
            }
            Some(Hit::Vertex(p)) => {
                let s = 0.012 * big;
                for k in 0..3 {
                    let mut e = [0.0; 3];
                    e[k] = s;
                    out.push(line(sub(p, e), add(p, e), hot));
                }
            }
            None => {}
        }
    }

    /// The middle of the part's volume (of its closed surface) and the corners of the box
    /// around it, kept until the part changes.
    fn centre_of_mass(&self) -> (V, [V; 2]) {
        let d = &self.doc.design;
        let key = (
            Arc::as_ptr(&self.scene.surface) as usize,
            d.solids
                .iter()
                .map(|s| s.part.triangles().as_ptr() as usize ^ s.part.triangles().len())
                .fold(0usize, |a, b| a.rotate_left(7) ^ b),
        );
        if let Some((k, c)) = *self.study.mass.borrow() {
            if k == key {
                return c;
            }
        }
        let surface = self.place_surface();
        let mut v = 0.0;
        let mut m = [0.0; 3];
        for t in surface.iter() {
            let w = dot(t[0], cross(t[1], t[2])) / 6.0;
            v += w;
            m = add(m, scale(add(add(t[0], t[1]), t[2]), w / 4.0));
        }
        let c = if v.abs() > 1e-18 {
            scale(m, 1.0 / v)
        } else {
            d.size.map(|s| s * 0.5)
        };
        let corners = if surface.is_empty() {
            [[0.0; 3], d.size]
        } else {
            let (lo, hi) = topo_core::mesh::bounds(&surface);
            [lo, hi]
        };
        *self.study.mass.borrow_mut() = Some((key, (c, corners)));
        (c, corners)
    }
}

fn e_key(e: Editing) -> String {
    format!("{e:?}")
}

fn centre(patches: &[Arc<Patch>]) -> V {
    let n = patches.len().max(1) as f64;
    scale(
        patches.iter().fold([0.0; 3], |c, p| add(c, p.centre)),
        1.0 / n,
    )
}

fn line(a: V, b: V, color: [f32; 3]) -> Mark {
    Mark {
        a: a.map(|v| v as f32),
        b: b.map(|v| v as f32),
        color,
    }
}

/// Any unit direction square to `n`.
fn across(n: V) -> V {
    let k = if n[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    unit(cross(n, k))
}

/// An arrow from `a` to `b` with `heads` heads (two mean a twist), crossed so one shows
/// from any side.
fn arrow(out: &mut Vec<Mark>, a: V, b: V, heads: usize, c: [f32; 3]) {
    let d = sub(b, a);
    let len = dot(d, d).sqrt();
    if len <= 0.0 {
        return;
    }
    out.push(line(a, b, c));
    let dir = scale(d, 1.0 / len);
    let one = across(dir);
    let two = cross(dir, one);
    let head = 0.22 * len;
    for k in 0..heads {
        let tip = sub(b, scale(dir, k as f64 * 0.6 * head));
        let base = sub(tip, scale(dir, head));
        for side in [one, two] {
            for s in [-1.0, 1.0] {
                out.push(line(tip, add(base, scale(side, s * 0.4 * head)), c));
            }
        }
    }
}

/// An arrow along `dir` at a point of a face with outward normal `n`: ending on the face
/// when it pushes in, starting there when it pulls away.
fn pointed(out: &mut Vec<Mark>, at: V, dir: V, n: V, len: f64, c: [f32; 3]) {
    let lift = scale(n, 0.004 * len / 0.075);
    let at = add(at, lift);
    if dot(dir, n) <= 0.0 {
        arrow(out, sub(at, scale(dir, len)), at, 1, c);
    } else {
        arrow(out, at, add(at, scale(dir, len)), 1, c);
    }
}

/// A circle about `axis`, three quarters round with a head: a turn.
fn ring(out: &mut Vec<Mark>, c: V, axis: V, r: f64, color: [f32; 3]) {
    let u = across(axis);
    let v = cross(axis, u);
    let at = |a: f64| add(c, add(scale(u, r * a.cos()), scale(v, r * a.sin())));
    let n = 18;
    let end = 1.5 * std::f64::consts::PI;
    for k in 0..n {
        let (a, b) = (end * k as f64 / n as f64, end * (k + 1) as f64 / n as f64);
        out.push(line(at(a), at(b), color));
    }
    let tip = at(end);
    let back = sub(at(end - 0.35), tip);
    let side = scale(axis, 0.35 * r);
    out.push(line(tip, add(add(tip, back), side), color));
    out.push(line(tip, sub(add(tip, back), side), color));
}

/// A box's twelve edges, `pad` out.
fn cage(out: &mut Vec<Mark>, r: &Region, pad: f64, c: [f32; 3]) {
    let lo: V = std::array::from_fn(|a| r.min[a].min(r.max[a]) - pad);
    let hi: V = std::array::from_fn(|a| r.min[a].max(r.max[a]) + pad);
    let p =
        |i: usize| -> V { std::array::from_fn(|a| if i >> a & 1 == 1 { hi[a] } else { lo[a] }) };
    for i in 0..8usize {
        for a in 0..3 {
            if i >> a & 1 == 0 {
                out.push(line(p(i), p(i | 1 << a), c));
            }
        }
    }
}

/// A fixture's mark at a point of its face: a hatched ground plate (fixed), a triangle on a
/// plate (pin) or a wheel on a plate (roller), on the outside of the face.
fn ground(out: &mut Vec<Mark>, at: V, n: V, s: f64, kind: SupportKind, c: [f32; 3]) {
    let t = across(n);
    let u = cross(n, t);
    let off = |p: V, k: f64| add(p, scale(n, k * s));
    let plate = match kind {
        SupportKind::Fixed => off(at, 0.12),
        SupportKind::Pin => {
            let base = off(at, 1.0);
            for side in [-0.6, 0.6] {
                out.push(line(at, add(base, scale(t, side * s)), c));
            }
            out.push(line(
                add(base, scale(t, -0.6 * s)),
                add(base, scale(t, 0.6 * s)),
                c,
            ));
            off(at, 1.15)
        }
        SupportKind::Roller => {
            let r = 0.4 * s;
            let mid = off(at, 0.4);
            let n_seg = 12;
            for k in 0..n_seg {
                let a = std::f64::consts::TAU * k as f64 / n_seg as f64;
                let b = std::f64::consts::TAU * (k + 1) as f64 / n_seg as f64;
                let p = |x: f64| add(mid, add(scale(t, r * x.cos()), scale(n, r * x.sin())));
                out.push(line(p(a), p(b), c));
            }
            off(at, 0.85)
        }
    };
    out.push(line(sub(plate, scale(t, s)), add(plate, scale(t, s)), c));
    out.push(line(sub(plate, scale(u, s)), add(plate, scale(u, s)), c));
    for k in [-0.8, -0.27, 0.27, 0.8] {
        let from = add(plate, scale(t, k * s));
        out.push(line(
            from,
            add(from, add(scale(n, 0.45 * s), scale(t, -0.35 * s))),
            c,
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick::tests::box_design;
    use crate::view::Camera;
    use eframe::egui::{Pos2, Vec2};

    fn study(aim: Aim) -> Study {
        Study {
            aim,
            magnitude: 500.0,
            ..Default::default()
        }
    }

    #[test]
    fn force_along_picked_edge_has_that_direction() {
        let edge = Hit::Edge {
            a: [0.03, 0.07, 0.07],
            b: [0.07, 0.07, 0.03],
        };
        let mut s = study(Aim::Edge);
        s.reference = reference_of(&edge);
        let want = unit([0.04, 0.0, -0.04]);
        let got = direction(&s, Some([0.0, 1.0, 0.0])).unwrap();
        assert!(dot(got, want) > 1.0 - 1e-12, "{got:?}");
        // Turned 30 degrees toward the face (into it): 30 degrees from the edge, pointing in.
        s.tilt = 30.0;
        let got = direction(&s, Some([0.0, 1.0, 0.0])).unwrap();
        assert!((dot(got, want) - 30f64.to_radians().cos()).abs() < 1e-12);
        assert!((got[1] + 0.5).abs() < 1e-12, "{got:?}");
        s.flip = true;
        let back = direction(&s, Some([0.0, 1.0, 0.0])).unwrap();
        assert!(dot(back, got) < -1.0 + 1e-12);
    }

    #[test]
    fn force_normal_into_face_points_inward() {
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        let d = box_design([0.03; 3], [0.07; 3]);
        // Seen from behind and below: the face met is the back (z = 0.03) or bottom one.
        let mut c = Camera::default();
        c.look(3.4, -0.5);
        let hit = pick::pick(
            &c,
            [0.1; 3],
            rect,
            rect.center(),
            &d,
            &[],
            &pick::cover(&d, &[]),
            &[],
            PickFilter::FACES,
        )
        .unwrap();
        let Hit::Face { point, normal, .. } = hit else {
            panic!("{hit:?}");
        };
        let place = place_of(&hit, &d, &[], false);
        assert!(matches!(place, Place::Faces(f) if f.solid == 0 && f.seed == point));
        let ids = topo_core::mesh::patch(d.solids[0].part.triangles(), point, 30.0, 180.0);
        let p = patch_from(
            ids.iter()
                .map(|&i| d.solids[0].part.triangles()[i])
                .collect(),
            0.1,
            None,
        );
        let n = p.normal.unwrap();
        assert!(
            dot(n, normal) > 0.999,
            "the patch faces the same way as the hit"
        );
        let s = study(Aim::Normal);
        let dir = direction(&s, Some(n)).unwrap();
        // Inward: from the face toward the middle of the box.
        let to_middle = unit(sub([0.05; 3], point));
        assert!(dot(dir, to_middle) > 0.0 && dot(dir, n) < -0.999, "{dir:?}");
        let out = Study {
            out: true,
            ..study(Aim::Normal)
        };
        assert!(dot(direction(&out, Some(n)).unwrap(), n) > 0.999);
    }

    #[test]
    fn edges_stay_edges_and_points_become_boxes_one_cell_across() {
        let d = box_design([0.03; 3], [0.07; 3]);
        let h = 0.1 / 50.0;
        let (a, b) = ([0.03, 0.07, 0.07], [0.07, 0.07, 0.03]);
        let e = place_of(&Hit::Edge { a, b }, &d, &[], false);
        assert_eq!(e, Place::Edge { a, b });
        let hit = Hit::Face {
            point: [0.05, 0.07, 0.05],
            normal: [0.0, 1.0, 0.0],
            solid: Some(0),
            tri: 0,
        };
        let Place::Region(r) = place_of(&hit, &d, &[], true) else {
            panic!("a point mass takes the point")
        };
        assert!((0..3).all(|a| (r.max[a] - r.min[a] - h).abs() < 1e-12));
    }

    #[test]
    fn a_picked_piece_of_edge_grows_to_the_whole_straight_edge() {
        // Pieces along x, then a turn up y at the end: the turn is not the same edge.
        let p = |x: f64, y: f64| [x, y, 0.0];
        let edges = vec![
            [p(0.0, 0.0), p(0.1, 0.0)],
            [p(0.2, 0.0), p(0.1, 0.0)],
            [p(0.2, 0.0), p(0.3, 0.0)],
            [p(0.3, 0.0), p(0.3, 0.1)],
        ];
        let ends = edge_ends(&edges);
        let (a, b) = whole_edge(&edges, &ends, p(0.1, 0.0), p(0.2, 0.0));
        assert_eq!((a, b), (p(0.0, 0.0), p(0.3, 0.0)));
    }

    #[test]
    fn an_edge_points_the_same_way_from_either_end() {
        let (a, b) = ([0.0, 0.0, 0.0], [0.1, -0.02, 0.0]);
        let one = reference_of(&Hit::Edge { a, b }).unwrap();
        let two = reference_of(&Hit::Edge { a: b, b: a }).unwrap();
        assert!(dot(one, two) > 1.0 - 1e-12 && one[0] > 0.0);
    }

    #[test]
    fn a_slanted_face_of_a_drawn_part_is_a_flat_patch() {
        let d = box_design([0.03; 3], [0.07; 3]);
        // Two triangles of a face at 45 degrees.
        let shown = vec![
            [[0.0, 0.0, 0.0], [0.1, 0.1, 0.0], [0.1, 0.1, 0.1]],
            [[0.0, 0.0, 0.0], [0.1, 0.1, 0.1], [0.0, 0.0, 0.1]],
        ];
        let s = 0.5f64.sqrt();
        let hit = Hit::Face {
            point: [0.05, 0.05, 0.05],
            normal: [s, -s, 0.0],
            solid: None,
            tri: 0,
        };
        let Place::Plane { normal, .. } = place_of(&hit, &d, &shown, false) else {
            panic!("a flat patch")
        };
        assert!(dot(normal, [s, -s, 0.0]) > 0.999, "{normal:?}");
    }

    /// Hover cost on a dense part: a filleted block at the default resolution. Run with
    /// `cargo test --release -p toposimlite hover_cost -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn hover_cost_on_a_dense_part() {
        use std::time::Instant;
        use topo_core::cad::{
            Constraint, EndCondition, Entity, Feature, Model, Node, Plane, Sketch,
        };
        let line = |a, b| Entity::Line {
            a,
            b,
            construction: false,
        };
        let node = |f| Node {
            name: "F".into(),
            suppressed: false,
            feature: f,
        };
        let m = Model {
            features: vec![
                node(Feature::Sketch(Sketch {
                    plane: Plane::front(),
                    on: "Front".into(),
                    points: vec![[0.0, 0.0], [0.06, 0.0], [0.06, 0.04], [0.0, 0.04]],
                    entities: vec![line(0, 1), line(1, 2), line(2, 3), line(3, 0)],
                    constraints: Vec::<Constraint>::new(),
                })),
                node(Feature::Extrude {
                    sketch: 0,
                    depth: 0.02,
                    end: EndCondition::Blind,
                    reverse: false,
                    draft_deg: 0.0,
                    cut: false,
                }),
                node(Feature::Fillet {
                    edges: vec![[0.06, 0.04, 0.01], [0.0, 0.04, 0.01], [0.03, 0.04, 0.02]],
                    radius: 0.006,
                }),
            ],
            ..Default::default()
        };
        let mut d = Design::empty();
        topo_cad::apply(&mut d, &topo_cad::rebuild(&m));
        let tris = d.solids[0].part.triangles().to_vec();
        println!("triangles: {}", tris.len());
        let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 800.0));
        let size = d.size.map(|v| v as f32);
        let mut c = Camera::default();
        c.look(0.6, 0.4);
        let t = Instant::now();
        let cover = pick::cover(&d, &[]);
        let edges = topo_cad::mesh::sharp_edges(&tris);
        let ends = edge_ends(&edges);
        let adjacency = topo_core::mesh::Adjacency::new(&tris);
        println!(
            "once per part (cover, edges, ends, adjacency): {:?}",
            t.elapsed()
        );
        let frames = 60;
        let (mut pick_time, mut cached, mut old) = (0.0, 0.0, 0.0);
        let mut ids: std::collections::HashSet<usize> = Default::default();
        for k in 0..frames {
            let at = rect.center() + Vec2::new(k as f32 * 2.0 - 60.0, 10.0);
            let t = Instant::now();
            let hit = pick::pick(&c, size, rect, at, &d, &[], &cover, &edges, PickFilter::ALL);
            let hit = hit.map(|h| match h {
                Hit::Edge { a, b } => {
                    let (a, b) = whole_edge(&edges, &ends, a, b);
                    Hit::Edge { a, b }
                }
                o => o,
            });
            pick_time += t.elapsed().as_secs_f64();
            if let Some(Hit::Face { tri, point, .. }) = hit {
                let t = Instant::now();
                if !ids.contains(&tri) {
                    ids = adjacency
                        .patch(&tris, tri, 30.0, 180.0)
                        .into_iter()
                        .collect();
                }
                cached += t.elapsed().as_secs_f64();
                let t = Instant::now();
                let _ = pick::cover(&d, &[]);
                let _ = topo_core::mesh::patch(&tris, point, 30.0, 180.0);
                old += t.elapsed().as_secs_f64();
            }
        }
        let ms = |s: f64| 1e3 * s / frames as f64;
        println!(
            "per frame: pick {:.2} ms, hover patch kept {:.3} ms (before: cover + patch {:.2} ms)",
            ms(pick_time),
            ms(cached),
            ms(old)
        );
    }
}
