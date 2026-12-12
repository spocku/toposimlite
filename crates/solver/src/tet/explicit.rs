//! Explicit dynamics on four-node tetrahedra, for impacts, pendulum tests and breaking.
//!
//! Central differences with lumped masses. Each element follows its own rotation (polar
//! decomposition of the deformation gradient) and finds its stress in the rotated frame with the
//! J2 law of `plastic`, so a part that only spins carries no stress. Volume change is averaged
//! over the elements around each corner (Bonet and Burton 1998), so the volume-keeping plastic
//! flow does not lock the four-node elements. Damage after the strain at break is regularised by
//! the fracture energy, so the energy used to break does not depend on the element size.
use super::fem::Sym;
use super::mesh::TetMesh;
use super::plastic::{Law, Point};
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};

type V3 = [f64; 3];
type M3 = [[f64; 3]; 3];

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}
fn mul(a: &M3, b: &M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}
fn transpose(a: &M3) -> M3 {
    std::array::from_fn(|i| std::array::from_fn(|j| a[j][i]))
}
fn det(a: &M3) -> f64 {
    a[0][0] * (a[1][1] * a[2][2] - a[1][2] * a[2][1])
        - a[0][1] * (a[1][0] * a[2][2] - a[1][2] * a[2][0])
        + a[0][2] * (a[1][0] * a[2][1] - a[1][1] * a[2][0])
}
fn inverse(a: &M3) -> M3 {
    let d = det(a);
    let c = |i: usize, j: usize| {
        let (r0, r1) = ((i + 1) % 3, (i + 2) % 3);
        let (c0, c1) = ((j + 1) % 3, (j + 2) % 3);
        a[r0][c0] * a[r1][c1] - a[r0][c1] * a[r1][c0]
    };
    // Adjugate over determinant: inverse[i][j] = cofactor[j][i] / d.
    std::array::from_fn(|i| std::array::from_fn(|j| c(j, i) / d))
}

/// Rotation of the polar decomposition `F = R U`, by Higham's iteration.
pub fn rotation(f: &M3) -> M3 {
    let mut r = *f;
    for _ in 0..30 {
        let it = transpose(&inverse(&r));
        let next: M3 = std::array::from_fn(|i| std::array::from_fn(|j| 0.5 * (r[i][j] + it[i][j])));
        let change: f64 = (0..3)
            .flat_map(|i| (0..3).map(move |j| (i, j)))
            .map(|(i, j)| (next[i][j] - r[i][j]).abs())
            .fold(0.0, f64::max);
        r = next;
        if change < 1e-13 {
            break;
        }
    }
    r
}

/// Rotation matrix of a unit quaternion (w, x, y, z).
fn quat_matrix(q: &[f64; 4]) -> M3 {
    let [w, x, y, z] = *q;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

/// The rotation part of `a`, refined from the last one (Mueller, Bender, Chentanez and
/// Macklin 2016): turns `q` until each of its axes lines up with the matching column of `a`.
pub fn refine_rotation(a: &M3, q: &mut [f64; 4], iterations: usize) {
    for _ in 0..iterations {
        let r = quat_matrix(q);
        let (mut omega, mut d) = ([0.0; 3], 0.0);
        for c in 0..3 {
            let rc = [r[0][c], r[1][c], r[2][c]];
            let ac = [a[0][c], a[1][c], a[2][c]];
            let x = cross(rc, ac);
            for k in 0..3 {
                omega[k] += x[k];
            }
            d += dot(rc, ac);
        }
        let scale = 1.0 / (d.abs() + 1e-12);
        let omega = omega.map(|v| v * scale);
        let angle = norm(omega);
        if angle < 1e-13 {
            break;
        }
        let (s, c) = (0.5 * angle).sin_cos();
        let axis = omega.map(|v| v / angle);
        let dq = [c, s * axis[0], s * axis[1], s * axis[2]];
        let p = *q;
        let mut n = [
            dq[0] * p[0] - dq[1] * p[1] - dq[2] * p[2] - dq[3] * p[3],
            dq[0] * p[1] + dq[1] * p[0] + dq[2] * p[3] - dq[3] * p[2],
            dq[0] * p[2] - dq[1] * p[3] + dq[2] * p[0] + dq[3] * p[1],
            dq[0] * p[3] + dq[1] * p[2] - dq[2] * p[1] + dq[3] * p[0],
        ];
        let l = (n.iter().map(|v| v * v).sum::<f64>()).sqrt();
        n.iter_mut().for_each(|v| *v /= l);
        *q = n;
    }
}

/// Fracture data: damage starts at `start` (equivalent plastic strain) and the element breaks
/// after using `energy` per unit crack area.
#[derive(Clone, Copy, Debug)]
pub struct Fracture {
    pub start: f64,
    pub energy: f64,
}

#[derive(Clone, Debug)]
pub struct Stuff {
    pub law: Law,
    pub density: f64,
    /// Johnson-Cook rate term: C and reference plastic strain rate.
    pub rate: Option<(f64, f64)>,
    pub fracture: Option<Fracture>,
}

#[derive(Clone, Copy, Debug)]
pub enum Shape {
    /// Solid below the plane: `normal` points out of the solid, towards the part.
    Plane { point: V3, normal: V3 },
    /// Infinitely long round bar.
    Cylinder { point: V3, axis: V3, radius: f64 },
}

#[derive(Clone, Debug)]
pub struct Rigid {
    pub name: String,
    pub shape: Shape,
    /// How far it has moved since the start.
    pub moved: V3,
    pub velocity: V3,
    /// None: moves at its velocity whatever pushes on it.
    pub mass: Option<f64>,
    pub friction: f64,
    /// Force the part puts on it now.
    pub force: V3,
}

impl Rigid {
    /// Signed distance from the surface (negative inside) and the outward normal there.
    fn gap(&self, x: V3) -> (f64, V3) {
        match self.shape {
            Shape::Plane { point, normal } => {
                let p = [
                    point[0] + self.moved[0],
                    point[1] + self.moved[1],
                    point[2] + self.moved[2],
                ];
                (dot(sub(x, p), normal), normal)
            }
            Shape::Cylinder {
                point,
                axis,
                radius,
            } => {
                let p = [
                    point[0] + self.moved[0],
                    point[1] + self.moved[1],
                    point[2] + self.moved[2],
                ];
                let d = sub(x, p);
                let along = dot(d, axis);
                let r = [
                    d[0] - along * axis[0],
                    d[1] - along * axis[1],
                    d[2] - along * axis[2],
                ];
                let l = norm(r).max(1e-300);
                (l - radius, r.map(|v| v / l))
            }
        }
    }
}

/// Energies at one moment, J.
#[derive(Clone, Copy, Debug, Default)]
pub struct Energy {
    pub kinetic: f64,
    /// Work of the internal forces: elastic, plastic and damage together.
    pub internal: f64,
    pub plastic: f64,
    pub damage: f64,
    /// Work done on the part by contacts (including friction and contact damping).
    pub contact: f64,
    /// Work done on the part by gravity and by held points.
    pub external: f64,
    /// Kinetic energy of rigid bodies with mass.
    pub rigid: f64,
    /// Elastic energy stored in the material now, from its own stresses and strains.
    pub elastic: f64,
}

impl Energy {
    /// Share of the energy that the balance cannot account for.
    /// The material's own energies (stored elastic, spent in plastic flow and in breaking) are
    /// compared with the work put in, so a run that blows up shows here.
    pub fn unexplained(&self, start: &Energy) -> f64 {
        let put_in = start.kinetic + self.contact + self.external;
        let now = self.kinetic + self.elastic + self.plastic + self.damage;
        let size = start
            .kinetic
            .max(self.elastic + self.plastic + self.damage)
            .max(self.kinetic)
            .max(self.contact.abs())
            .max(self.external.abs())
            .max(1e-300);
        (now - put_in).abs() / size
    }
}

/// The state of a run at one kept moment, for playing it back.
pub struct Snapshot {
    /// Movement of every point.
    pub u: Vec<V3>,
    /// Which elements are still there; none while nothing has broken.
    pub alive: Option<Vec<bool>>,
}

impl Explicit {
    /// This run's state now, as a snapshot.
    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            u: self.u.clone(),
            alive: (self.broken() > 0).then(|| self.alive.clone()),
        }
    }
}

pub struct Explicit {
    pub x0: Vec<V3>,
    pub tets: Vec<[u32; 4]>,
    pub stuff: Stuff,
    pub u: Vec<V3>,
    /// Velocity at the last half step.
    pub v: Vec<V3>,
    pub mass: Vec<f64>,
    /// Extra mass given to the smallest elements so the step can stay usable.
    pub added_mass: f64,
    pub dt: f64,
    pub time: f64,
    pub gravity: V3,
    /// Points moved at a set velocity: (node, velocity), applied to all three directions.
    pub held: Vec<(usize, V3)>,
    pub rigid: Vec<Rigid>,
    pub points: Vec<Point>,
    pub damage: Vec<f64>,
    pub alive: Vec<bool>,
    /// Plastic strain rate of each element at the last step.
    rate: Vec<f64>,
    volume: Vec<f64>,
    /// Inverse of the reference edge matrix.
    inverse: Vec<M3>,
    size: Vec<f64>,
    /// Elements around each node: (element, corner).
    around: Vec<Vec<(u32, u8)>>,
    surface: Vec<usize>,
    force: Vec<V3>,
    contact_force: Vec<V3>,
    pub energy: Energy,
    pub stress: Vec<Sym>,
    /// Damage dissipation rate needs the flow stress at damage start.
    damage_stress: Vec<f64>,
    contact_stiffness: Vec<f64>,
    /// Force each held point needed at the last step, for the work it does.
    held_need: Vec<V3>,
    /// Wave speed of each element, slowed by any extra mass.
    speed: Vec<f64>,
    /// Step at the start.
    pub dt0: f64,
    /// Elastic energy of each element at the last step.
    last_elastic: Vec<f64>,
    /// Elements removed because they were crushed or turned inside out.
    pub eroded: usize,
    /// A point moved faster than any real test could make it: the run went unstable.
    pub blew_up: bool,
    /// Rotation of each element at the last step, as a unit quaternion.
    turn: Vec<[f64; 4]>,
    /// Held speeds grow from zero to their full value over this time, s.
    pub ramp: Option<f64>,
    /// Points whose force (along an axis) and mean movement are followed every step.
    pub watch: Option<(Vec<usize>, usize)>,
    /// Force the watched points need along the axis (the reaction of a grip), and their mean
    /// movement along it, at the last step.
    pub watched: (f64, f64),
    /// Graphics-card runs log the energies every step too (slower; only when a test reads
    /// them while running).
    pub log_energy: bool,
    /// While the graphics card runs the engine: broken elements at the logged step.
    pub(crate) gpu_broken: Option<usize>,
    /// Highest von Mises stress of a living element at the last step (graphics-card runs).
    pub peak_stress: f64,
    /// Buffers kept between steps: large new allocations every step cost page faults.
    kin_buf: Vec<Kin>,
    out_buf: Vec<Element>,
    nodal_buf: Vec<(f64, f64)>,
}

type Kin = (f64, M3, Sym, [f64; 4]);

/// What one element found in a step.
#[derive(Clone, Copy, Default)]
struct Element {
    stress: Sym,
    point: Point,
    damage: f64,
    rate: f64,
    start: f64,
    forces: [V3; 4],
    plastic: f64,
    /// Energy spent by damage this step.
    broke: f64,
    elastic: f64,
    step: f64,
    /// Removed for distortion.
    crushed: bool,
    alive: bool,
}

impl Explicit {
    pub fn new(mesh: &TetMesh, stuff: Stuff) -> Self {
        let x0 = mesh.points.clone();
        let tets = mesh.tets.clone();
        let n = x0.len();
        let ne = tets.len();
        let law = &stuff.law;
        let lambda = law.e * law.nu / ((1.0 + law.nu) * (1.0 - 2.0 * law.nu));
        let mu = law.e / (2.0 * (1.0 + law.nu));
        let wave = ((lambda + 2.0 * mu) / stuff.density).sqrt();
        let mut volume = vec![0.0; ne];
        let mut inverse = vec![[[0.0; 3]; 3]; ne];
        let mut size = vec![0.0; ne];
        let mut steps = vec![0.0; ne];
        for (e, t) in tets.iter().enumerate() {
            let p = t.map(|i| x0[i as usize]);
            let dm: M3 = std::array::from_fn(|r| std::array::from_fn(|c| p[c + 1][r] - p[0][r]));
            volume[e] = det(&dm) / 6.0;
            inverse[e] = inverse_of(&dm);
            // Smallest height: three volumes over the largest face.
            let faces = [[1, 2, 3], [0, 2, 3], [0, 1, 3], [0, 1, 2]];
            let biggest = faces
                .iter()
                .map(|f| 0.5 * norm(cross(sub(p[f[1]], p[f[0]]), sub(p[f[2]], p[f[0]]))))
                .fold(0.0, f64::max);
            let height = 3.0 * volume[e] / biggest.max(1e-300);
            size[e] = volume[e].abs().cbrt();
            steps[e] = height / wave;
        }
        // The step: 0.8 of the smallest stable step, but not below 0.8 of the step of the
        // element at the half-percent mark; smaller elements get extra mass instead.
        let mut sorted = steps.clone();
        sorted.sort_by(f64::total_cmp);
        let floor = sorted[(ne / 200).min(ne - 1)];
        let dt = 0.8 * floor;
        let mut mass = vec![0.0; n];
        let mut added = 0.0;
        let mut speed = vec![wave; ne];
        for (e, t) in tets.iter().enumerate() {
            let m = stuff.density * volume[e];
            let scale = if steps[e] < floor {
                (floor / steps[e]).powi(2)
            } else {
                1.0
            };
            speed[e] = wave / scale.sqrt();
            added += m * (scale - 1.0);
            for i in t {
                mass[*i as usize] += 0.25 * m * scale;
            }
        }
        let mut around = vec![vec![]; n];
        for (e, t) in tets.iter().enumerate() {
            for (k, i) in t.iter().enumerate() {
                around[*i as usize].push((e as u32, k as u8));
            }
        }
        let mut area = vec![0.0; n];
        for (_, f) in mesh.boundary() {
            let p = f.map(|i| x0[i as usize]);
            let a = 0.5 * norm(cross(sub(p[1], p[0]), sub(p[2], p[0])));
            for i in f {
                area[i as usize] += a / 3.0;
            }
        }
        let surface: Vec<usize> = (0..n).filter(|i| area[*i] > 0.0).collect();
        // Stiff enough to keep the part out, soft enough to stay stable with this step.
        let contact_stiffness = surface.iter().map(|i| 0.2 * mass[*i] / (dt * dt)).collect();
        Self {
            u: vec![[0.0; 3]; n],
            v: vec![[0.0; 3]; n],
            force: vec![[0.0; 3]; n],
            contact_force: vec![[0.0; 3]; n],
            points: vec![Point::default(); ne],
            damage: vec![0.0; ne],
            alive: vec![true; ne],
            rate: vec![0.0; ne],
            stress: vec![[0.0; 6]; ne],
            damage_stress: vec![0.0; ne],
            added_mass: added,
            dt,
            time: 0.0,
            gravity: [0.0; 3],
            held: vec![],
            rigid: vec![],
            energy: Energy::default(),
            x0,
            tets,
            stuff,
            mass,
            volume,
            inverse,
            size,
            around,
            surface,
            contact_stiffness,
            held_need: vec![],
            speed,
            dt0: dt,
            last_elastic: vec![0.0; ne],
            eroded: 0,
            blew_up: false,
            turn: vec![[1.0, 0.0, 0.0, 0.0]; ne],
            kin_buf: vec![],
            out_buf: vec![],
            nodal_buf: vec![],
            gpu_broken: None,
            peak_stress: 0.0,
            ramp: None,
            watch: None,
            watched: (0.0, 0.0),
            log_energy: false,
        }
    }

    pub(crate) fn surface_nodes(&self) -> &[usize] {
        &self.surface
    }
    pub(crate) fn surface_stiffness(&self) -> &[f64] {
        &self.contact_stiffness
    }
    pub(crate) fn wave_speeds(&self) -> &[f64] {
        &self.speed
    }
    pub(crate) fn force_now(&self) -> &[V3] {
        &self.force
    }
    pub(crate) fn contact_now(&self) -> &[V3] {
        &self.contact_force
    }
    pub(crate) fn held_need_now(&self) -> &[V3] {
        &self.held_need
    }
    pub(crate) fn turn_now(&self) -> &[[f64; 4]] {
        &self.turn
    }
    /// Inverse edge matrices (rows), volumes, sizes and wave speeds.
    pub(crate) fn element_constants(&self) -> (&[M3], &[f64], &[f64], &[f64]) {
        (&self.inverse, &self.volume, &self.size, &self.speed)
    }
    /// Plastic strain rate, flow stress at damage start and stored elastic energy.
    pub(crate) fn element_state(&self, e: usize) -> (f64, f64, f64) {
        (self.rate[e], self.damage_stress[e], self.last_elastic[e])
    }
    /// Elements around each node as offsets into a list of `element << 2 | corner`.
    pub(crate) fn around_lists(&self) -> (Vec<u32>, Vec<u32>) {
        let mut offsets = vec![0u32];
        let mut entries = vec![];
        for list in &self.around {
            entries.extend(list.iter().map(|(e, k)| e << 2 | *k as u32));
            offsets.push(entries.len() as u32);
        }
        if entries.is_empty() {
            entries.push(0);
        }
        (offsets, entries)
    }
    pub(crate) fn set_forces(&mut self, force: Vec<V3>, contact: Vec<V3>) {
        self.force = force;
        self.contact_force = contact;
    }
    pub(crate) fn set_held_need(&mut self, need: Vec<V3>) {
        self.held_need = need;
    }
    pub(crate) fn set_element_state(&mut self, turn: Vec<[f64; 4]>, state: Vec<(f64, f64, f64)>) {
        self.turn = turn;
        for (e, (rate, start, elastic)) in state.into_iter().enumerate() {
            self.rate[e] = rate;
            self.damage_stress[e] = start;
            self.last_elastic[e] = elastic;
        }
    }

    pub fn total_mass(&self) -> f64 {
        self.volume.iter().sum::<f64>() * self.stuff.density
    }

    pub fn position(&self, i: usize) -> V3 {
        let (x, u) = (self.x0[i], self.u[i]);
        [x[0] + u[0], x[1] + u[1], x[2] + u[2]]
    }

    /// Gives every node the same starting velocity.
    pub fn set_velocity(&mut self, v: V3) {
        self.v.iter_mut().for_each(|x| *x = v);
        self.energy.kinetic = self.kinetic();
    }

    pub fn kinetic(&self) -> f64 {
        self.v
            .par_iter()
            .zip(&self.mass)
            .map(|(v, m)| 0.5 * m * dot(*v, *v))
            .sum()
    }

    /// Internal forces at the current displacement; updates stress, damage and element state,
    /// removes elements too distorted to go on, and returns the largest stable step now.
    fn internal(&mut self) -> f64 {
        let ne = self.tets.len();
        let n = self.x0.len();
        let dt = self.dt;
        // Deformation, its rotation and the strain in the rotated frame, per element.
        let mut kin = std::mem::take(&mut self.kin_buf);
        kin.resize(ne, (0.0, [[0.0; 3]; 3], [0.0; 6], [1.0, 0.0, 0.0, 0.0]));
        kin.par_iter_mut().enumerate().for_each(|(e, slot)| {
            *slot = {
                let t = self.tets[e];
                let p = t.map(|i| self.position(i as usize));
                let ds: M3 =
                    std::array::from_fn(|r| std::array::from_fn(|c| p[c + 1][r] - p[0][r]));
                let f = mul(&ds, &self.inverse[e]);
                let j = det(&f);
                let mut q = self.turn[e];
                if self.alive[e] && j > 0.0 {
                    // Three turns from the last step's rotation are plenty: it moved little.
                    refine_rotation(&f, &mut q, 3);
                }
                let r = quat_matrix(&q);
                let u = mul(&transpose(&r), &f);
                let strain: Sym = [
                    u[0][0] - 1.0,
                    u[1][1] - 1.0,
                    u[2][2] - 1.0,
                    u[0][1] + u[1][0],
                    u[1][2] + u[2][1],
                    u[0][2] + u[2][0],
                ];
                (j, r, strain, q)
            };
        });
        self.turn
            .par_iter_mut()
            .zip(kin.par_iter())
            .for_each(|(q, k)| *q = k.3);
        // Average nodal pressure (Bonet and Burton 1998): each corner carries the mean volume
        // change of the living elements around it, weighted by volume, and each element takes
        // the mean pressure of its four corners. That keeps the forces the exact derivative of
        // the stored energy, so they cannot feed energy in, and stops the four-node elements
        // locking under volume-keeping plastic flow.
        let mut nodal_weight = std::mem::take(&mut self.nodal_buf);
        nodal_weight.resize(n, (0.0, 0.0));
        nodal_weight
            .par_iter_mut()
            .enumerate()
            .for_each(|(i, slot)| {
                *slot = {
                    let (mut s, mut w) = (0.0, 0.0);
                    for (e, _) in &self.around[i] {
                        let e = *e as usize;
                        if self.alive[e] {
                            let st = &kin[e].2;
                            s += self.volume[e] * (st[0] + st[1] + st[2]);
                            w += self.volume[e];
                        }
                    }
                    if w > 0.0 {
                        (s / w, 0.25 * w)
                    } else {
                        (0.0, 0.0)
                    }
                };
            });
        let nodal_weight = &nodal_weight;
        let bulk = self.stuff.law.e / (3.0 * (1.0 - 2.0 * self.stuff.law.nu));
        let stuff = &self.stuff;
        let floor = 0.25 * self.dt0;
        let mut out = std::mem::take(&mut self.out_buf);
        out.resize(ne, Element::default());
        out.par_iter_mut().enumerate().for_each(|(e, slot)| {
            *slot = (|| {
                let t = self.tets[e];
                let dead = Element {
                    stress: [0.0; 6],
                    point: self.points[e],
                    damage: self.damage[e],
                    rate: 0.0,
                    start: self.damage_stress[e],
                    forces: [[0.0; 3]; 4],
                    plastic: 0.0,
                    broke: 0.0,
                    elastic: 0.0,
                    step: f64::INFINITY,
                    crushed: false,
                    alive: false,
                };
                if !self.alive[e] {
                    return dead;
                }
                let (j, r, strain, _) = kin[e];
                // The current smallest height decides this element's stable step.
                let p = t.map(|i| self.position(i as usize));
                let faces = [[1, 2, 3], [0, 2, 3], [0, 1, 3], [0, 1, 2]];
                let biggest = faces
                    .iter()
                    .map(|q| 0.5 * norm(cross(sub(p[q[1]], p[q[0]]), sub(p[q[2]], p[q[0]]))))
                    .fold(0.0, f64::max);
                let height = 3.0 * j * self.volume[e] / biggest.max(1e-300);
                let step = 0.8 * height / self.speed[e];
                if j <= 0.0 || step < floor {
                    // Crushed or turned inside out: it takes no further part.
                    return Element {
                        crushed: true,
                        ..dead
                    };
                }
                let scale = match stuff.rate {
                    Some((c, reference)) => 1.0 + c * (self.rate[e] / reference).max(1.0).ln(),
                    None => 1.0,
                };
                let old = self.points[e];
                let resp = stuff.law.respond_scaled(&strain, &old, false, scale);
                let dp = resp.state.p - old.p;
                // Shape-changing elastic energy density; the volume part is kept at the corners.
                let own = strain[0] + strain[1] + strain[2];
                let psi: f64 = (0..6)
                    .map(|i| 0.5 * resp.stress[i] * (strain[i] - resp.state.plastic[i]))
                    .sum::<f64>()
                    - 0.5 * bulk * own * own;
                let mut d = self.damage[e];
                let mut start = self.damage_stress[e];
                if let Some(fr) = stuff.fracture {
                    if resp.state.p >= fr.start {
                        if start == 0.0 {
                            start = scale * stuff.law.flow.flow(fr.start);
                        }
                        // Opening, at full flow stress, that uses up the fracture energy.
                        let reach = fr.energy / start.max(1.0);
                        let opened = self.size[e] * (resp.state.p - fr.start);
                        d = (opened / reach).clamp(d, 1.0);
                    }
                }
                let vol = self.volume[e];
                // No softening: four-node elements that soften gather all the strain and get
                // crushed. The element keeps its strength until the opening has used the
                // fracture energy, then it is removed (its stored energy counts as breaking).
                let broke = 0.0;
                // Work spent in plastic flow: stress times the plastic strain increment, exactly
                // as the return mapping made it.
                let plastic = (0..6)
                    .map(|i| resp.stress[i] * (resp.state.plastic[i] - old.plastic[i]))
                    .sum::<f64>()
                    * vol;
                let mut s = resp.stress;
                let mean = (s[0] + s[1] + s[2]) / 3.0;
                let shared =
                    bulk * t.iter().map(|i| nodal_weight[*i as usize].0).sum::<f64>() / 4.0;
                for v in s.iter_mut().take(3) {
                    *v += shared - mean;
                }
                // Forces in the rotated frame from the reference gradients, then rotated back.
                let inv = &self.inverse[e];
                let g0 = [
                    -(inv[0][0] + inv[1][0] + inv[2][0]),
                    -(inv[0][1] + inv[1][1] + inv[2][1]),
                    -(inv[0][2] + inv[1][2] + inv[2][2]),
                ];
                let g = [g0, inv[0], inv[1], inv[2]];
                let sigma: M3 = [[s[0], s[3], s[5]], [s[3], s[1], s[4]], [s[5], s[4], s[2]]];
                let forces: [V3; 4] = std::array::from_fn(|a| {
                    let local: V3 = std::array::from_fn(|i| -vol * dot(sigma[i], g[a]));
                    std::array::from_fn(|i| dot(r[i], local))
                });
                Element {
                    stress: s,
                    point: resp.state,
                    damage: d,
                    rate: dp / dt,
                    start,
                    forces,
                    plastic,
                    broke,
                    elastic: psi * vol,
                    step,
                    crushed: false,
                    alive: d < 1.0,
                }
            })();
        });
        // Each element writes its own state; only the totals are gathered.
        let (step, plastic, broke, eroded) = (
            out.par_iter(),
            self.stress.par_iter_mut(),
            self.points.par_iter_mut(),
            self.damage.par_iter_mut(),
            self.rate.par_iter_mut(),
            self.damage_stress.par_iter_mut(),
            self.last_elastic.par_iter_mut(),
            self.alive.par_iter_mut(),
        )
            .into_par_iter()
            .map(|(o, st, pt, dm, rt, ds, le, al)| {
                if !*al {
                    return (f64::INFINITY, 0.0, 0.0, 0usize);
                }
                if o.crushed {
                    // Removed for distortion: its stored energy leaves with it.
                    let held = *le;
                    *le = 0.0;
                    *al = false;
                    return (f64::INFINITY, 0.0, held, 1);
                }
                *st = o.stress;
                *pt = o.point;
                *dm = o.damage;
                *rt = o.rate;
                *ds = o.start;
                *le = o.elastic;
                if o.alive {
                    (o.step, o.plastic, o.broke, 0)
                } else {
                    // Broken through: what it still held is spent in the break.
                    *le = 0.0;
                    *al = false;
                    (f64::INFINITY, o.plastic, o.broke + o.elastic, 0)
                }
            })
            .reduce(
                || (f64::INFINITY, 0.0, 0.0, 0),
                |a, b| (a.0.min(b.0), a.1 + b.1, a.2 + b.2, a.3 + b.3),
            );
        self.eroded += eroded;
        self.energy.plastic += plastic;
        self.energy.damage += broke;
        let volume_energy: f64 = nodal_weight
            .par_iter()
            .map(|(v, w)| 0.5 * bulk * v * v * w)
            .sum();
        self.energy.elastic = self.last_elastic.par_iter().sum::<f64>() + volume_energy;
        let around = &self.around;
        let mut force = std::mem::take(&mut self.force);
        force.resize(n, [0.0; 3]);
        force.par_iter_mut().enumerate().for_each(|(i, slot)| {
            *slot = {
                let mut f = [0.0; 3];
                for (e, k) in &around[i] {
                    let g = out[*e as usize].forces[*k as usize];
                    for a in 0..3 {
                        f[a] += g[a];
                    }
                }
                f
            };
        });
        self.force = force;
        self.kin_buf = kin;
        self.out_buf = out;
        step
    }

    /// Contact forces on the surface nodes, and their reaction on the rigid bodies.
    fn contacts(&mut self) {
        for c in self.contact_force.iter_mut() {
            *c = [0.0; 3];
        }
        let me = &*self;
        let rigid = &me.rigid;
        let found: Vec<(usize, V3, usize)> = self
            .surface
            .par_iter()
            .enumerate()
            .flat_map_iter(|(s, &i)| {
                let x = me.position(i);
                let v = me.v[i];
                let k = me.contact_stiffness[s];
                let m = me.mass[i];
                rigid.iter().enumerate().filter_map(move |(b, body)| {
                    let (gap, n) = body.gap(x);
                    if gap >= 0.0 {
                        return None;
                    }
                    let rel = sub(v, body.velocity);
                    let vn = dot(rel, n);
                    // Penalty with a little damping against chatter.
                    let damping = 0.2 * (k * m).sqrt();
                    let fn_ = (-k * gap - damping * vn).max(0.0);
                    let vt = [rel[0] - vn * n[0], rel[1] - vn * n[1], rel[2] - vn * n[2]];
                    let st = norm(vt);
                    let ft = if st > 1e-12 {
                        let limit = body.friction * fn_;
                        // Sticks below a small slip speed, slides above it.
                        let soft = (m * st / me.dt).min(limit);
                        vt.map(|x| -soft * x / st)
                    } else {
                        [0.0; 3]
                    };
                    let f = [fn_ * n[0] + ft[0], fn_ * n[1] + ft[1], fn_ * n[2] + ft[2]];
                    Some((i, f, b))
                })
            })
            .collect();
        for r in self.rigid.iter_mut() {
            r.force = [0.0; 3];
        }
        for (i, f, b) in found {
            for a in 0..3 {
                self.contact_force[i][a] += f[a];
                self.rigid[b].force[a] -= f[a];
            }
        }
    }

    /// Force the supports must give the held `nodes` along `axis`, N.
    pub fn reaction(&self, nodes: &[usize], axis: usize) -> f64 {
        nodes
            .iter()
            .map(|i| -(self.force[*i][axis] + self.contact_force[*i][axis]))
            .sum()
    }

    /// One step of central differences, with the step size following the elements as they
    /// deform.
    pub fn step(&mut self) {
        let n = self.x0.len();
        let dt = self.dt;
        // Held speeds at the start of this step, ramped.
        let fac = self
            .ramp
            .filter(|r| *r > 0.0)
            .map_or(1.0, |r| (self.time / r).min(1.0));
        let old_force = self.force.clone();
        let old_contact = self.contact_force.clone();
        let old_u = self.u.clone();
        // Move: u(n+1) = u(n) + dt v(n+1/2).
        for (u, v) in self.u.iter_mut().zip(&self.v) {
            for a in 0..3 {
                u[a] += dt * v[a];
            }
        }
        for r in self.rigid.iter_mut() {
            for a in 0..3 {
                r.moved[a] += dt * r.velocity[a];
            }
        }
        self.time += dt;
        let stable = self.internal();
        self.contacts();
        let next = self.dt0.min(stable);
        // Work over the move, by the trapezoid rule.
        let du: Vec<V3> = (0..n).map(|i| sub(self.u[i], old_u[i])).collect();
        let work = |a: &[V3], b: &[V3]| -> f64 {
            (0..n)
                .into_par_iter()
                .map(|i| {
                    0.5 * dot(
                        [a[i][0] + b[i][0], a[i][1] + b[i][1], a[i][2] + b[i][2]],
                        du[i],
                    )
                })
                .sum()
        };
        self.energy.internal -= work(&old_force, &self.force);
        self.energy.contact += work(&old_contact, &self.contact_force);
        let g = self.gravity;
        self.energy.external += (0..n).map(|i| self.mass[i] * dot(g, du[i])).sum::<f64>();
        // Accelerate over the mean of the two half steps around this moment.
        let h = 0.5 * (dt + next);
        let held: std::collections::HashMap<usize, V3> = self
            .held
            .iter()
            .map(|(i, v)| (*i, v.map(|x| x * fac)))
            .collect();
        let v_old = self.v.clone();
        for i in 0..n {
            if let Some(hv) = held.get(&i) {
                self.v[i] = *hv;
                continue;
            }
            let m = self.mass[i].max(1e-300);
            for a in 0..3 {
                self.v[i][a] += h * ((self.force[i][a] + self.contact_force[i][a]) / m + g[a]);
            }
        }
        // Work by held points: what their supports had to push to keep them moving, by the
        // same trapezoid rule as the other forces.
        if self.held_need.len() != self.held.len() {
            self.held_need = vec![[0.0; 3]; self.held.len()];
        }
        let mut held_work = 0.0;
        for (k, (i, hv)) in self.held.iter().enumerate() {
            let hv = hv.map(|x| x * fac);
            let m = self.mass[*i];
            for a in 0..3 {
                let need = m * (hv[a] - v_old[*i][a]) / h
                    - self.force[*i][a]
                    - self.contact_force[*i][a]
                    - m * g[a];
                held_work += 0.5 * (need + self.held_need[k][a]) * du[*i][a];
                self.held_need[k][a] = need;
            }
        }
        self.energy.external += held_work;
        for r in self.rigid.iter_mut() {
            if let Some(m) = r.mass {
                for a in 0..3 {
                    r.velocity[a] += h * r.force[a] / m;
                }
            }
        }
        self.dt = next;
        let fastest = self
            .v
            .par_iter()
            .map(|v| dot(*v, *v))
            .reduce(|| 0.0, f64::max)
            .sqrt();
        let slowest_wave = self.speed.iter().copied().fold(f64::INFINITY, f64::min);
        if fastest > 0.1 * slowest_wave {
            self.blew_up = true;
        }
        if let Some((nodes, axis)) = &self.watch {
            let moved =
                nodes.iter().map(|i| self.u[*i][*axis]).sum::<f64>() / nodes.len().max(1) as f64;
            self.watched = (self.reaction(nodes, *axis), moved);
        }
        self.energy.kinetic = self.kinetic();
        self.energy.rigid = self
            .rigid
            .iter()
            .filter_map(|r| r.mass.map(|m| 0.5 * m * dot(r.velocity, r.velocity)))
            .sum();
    }

    /// Runs until `done` says so or `limit` seconds of model time pass.
    pub fn run(
        &mut self,
        limit: f64,
        cancel: &AtomicBool,
        mut each: impl FnMut(&Explicit) -> bool,
    ) -> bool {
        while self.time < limit {
            if cancel.load(Ordering::Relaxed) {
                return false;
            }
            self.step();
            if self.blew_up || each(self) {
                break;
            }
        }
        true
    }

    /// Living elements as a mesh, for drawing.
    pub fn living(&self) -> TetMesh {
        TetMesh {
            points: (0..self.x0.len()).map(|i| self.position(i)).collect(),
            tets: self
                .tets
                .iter()
                .zip(&self.alive)
                .filter(|(_, a)| **a)
                .map(|(t, _)| *t)
                .collect(),
            spacing: 0.0,
        }
    }

    /// Highest von Mises stress now: logged by the card during a graphics-card run, worked out
    /// from the elements otherwise.
    pub fn peak_von_mises(&self) -> f64 {
        if self.gpu_broken.is_some() {
            return self.peak_stress;
        }
        self.stress.iter().map(von_mises).fold(0.0, f64::max)
    }

    pub fn broken(&self) -> usize {
        match self.gpu_broken {
            Some(n) => n,
            None => self.alive.iter().filter(|a| !**a).count(),
        }
    }
}

fn inverse_of(m: &M3) -> M3 {
    inverse(m)
}

/// Von Mises stress of a stress vector (xx, yy, zz, xy, yz, xz).
pub fn von_mises(s: &Sym) -> f64 {
    let d = (s[0] - s[1]).powi(2) + (s[1] - s[2]).powi(2) + (s[2] - s[0]).powi(2);
    (0.5 * d + 3.0 * (s[3] * s[3] + s[4] * s[4] + s[5] * s[5])).sqrt()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tet::mesh::fill;
    use topo_core::material::Hardening;

    pub(crate) fn block(size: V3, h: f64) -> TetMesh {
        let f = move |x: V3| {
            (0..3)
                .map(|a| x[a].min(size[a] - x[a]))
                .fold(f64::INFINITY, f64::min)
        };
        fill([0.0; 3], size, h, &f)
    }
    pub(crate) fn steel(nu: f64, yield_: f64) -> Stuff {
        Stuff {
            law: Law {
                e: 200e9,
                nu,
                flow: Hardening {
                    a: yield_,
                    b: 0.3 * yield_,
                    n: 0.3,
                    source: String::new(),
                    temperature: 20.0,
                },
                ratio: 1.0,
            },
            density: 7800.0,
            rate: None,
            fracture: None,
        }
    }

    #[test]
    fn polar_rotation_of_a_stretched_turn() {
        let (c, s) = (0.6f64, 0.8f64);
        let r: M3 = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
        let u: M3 = [[1.1, 0.05, 0.0], [0.05, 0.95, 0.02], [0.0, 0.02, 1.02]];
        let got = rotation(&mul(&r, &u));
        for i in 0..3 {
            for j in 0..3 {
                assert!((got[i][j] - r[i][j]).abs() < 1e-10, "{got:?}");
            }
        }
    }

    #[test]
    fn refined_rotation_matches_the_polar_rotation() {
        let (c, s) = (0.6f64, 0.8f64);
        let r: M3 = [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]];
        let u: M3 = [[1.1, 0.05, 0.0], [0.05, 0.95, 0.02], [0.0, 0.02, 1.02]];
        let f = mul(&r, &u);
        let mut q = [1.0, 0.0, 0.0, 0.0];
        refine_rotation(&f, &mut q, 50);
        let got = quat_matrix(&q);
        let want = rotation(&f);
        for i in 0..3 {
            for j in 0..3 {
                assert!((got[i][j] - want[i][j]).abs() < 1e-9, "{got:?}");
            }
        }
    }

    #[test]
    fn spinning_part_carries_no_stress() {
        // Half a radian at 100 rad/s; centripetal stress is only about 0.1 MPa.
        let m = block([0.1, 0.05, 0.05], 0.0125);
        let mut x = Explicit::new(&m, steel(0.3, 250e6));
        let c = [0.05, 0.025, 0.025];
        for i in 0..x.x0.len() {
            let d = sub(x.x0[i], c);
            x.v[i] = [-100.0 * d[1], 100.0 * d[0], 0.0];
        }
        let start = x.kinetic();
        x.energy.kinetic = start;
        let begin = x.energy;
        x.run(0.005, &AtomicBool::new(false), |_| false);
        // A run that went unstable stops early and would pass the stress check by accident.
        assert!(
            !x.blew_up && x.time >= 0.005 - x.dt0,
            "stopped at {}",
            x.time
        );
        // Without rotation tracking every element is crushed and removed, keeping its tiny
        // early stress, so nothing may be removed here.
        assert_eq!(x.broken(), 0);
        let top = x.stress.iter().map(von_mises).fold(0.0, f64::max);
        assert!(top < 3e6, "{top}");
        // Each point starts moving in a straight line; only stress from the turned elements
        // pulls it round. Without that the part drifts apart, every radius 12 % longer by now.
        for i in 0..x.x0.len() {
            let (a, b) = (sub(x.x0[i], c), sub(x.position(i), c));
            let (ra, rb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
            assert!((rb - ra).abs() < 1e-3 * 0.06, "radius {ra} became {rb}");
        }
        assert!(x.energy.unexplained(&begin) < 0.01, "{:?}", x.energy);
    }

    #[test]
    fn bar_hitting_a_wall_rebounds_with_the_wave_speed() {
        // One-dimensional theory: contact lasts 2 L / c and the mean force is rho c A v.
        let (l, w) = (0.2, 0.02);
        let m = block([l, w, w], 0.005);
        let mut x = Explicit::new(&m, steel(0.0, 1e12));
        x.rigid.push(Rigid {
            name: "wall".into(),
            shape: Shape::Plane {
                point: [-1e-6, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
            },
            moved: [0.0; 3],
            velocity: [0.0; 3],
            mass: None,
            friction: 0.0,
            force: [0.0; 3],
        });
        x.set_velocity([-1.0, 0.0, 0.0]);
        let begin = x.energy;
        let c = (200e9f64 / 7800.0).sqrt();
        let (mut first, mut last) = (None, 0.0);
        x.run(4.0 * l / c, &AtomicBool::new(false), |x| {
            if x.rigid[0].force[0].abs() > 0.0 {
                first.get_or_insert(x.time);
                last = x.time;
            }
            false
        });
        assert!(!x.blew_up, "unstable");
        assert_eq!(x.broken(), 0);
        let duration = last - first.unwrap();
        assert!((duration / (2.0 * l / c) - 1.0).abs() < 0.1, "{duration}");
        let p: f64 = (0..x.x0.len()).map(|i| x.mass[i] * x.v[i][0]).sum::<f64>() / x.total_mass();
        assert!((p - 1.0).abs() < 0.05, "rebound {p}");
        assert!(x.energy.unexplained(&begin) < 0.03, "{:?}", x.energy);
    }

    #[test]
    fn slowly_pulled_bar_follows_the_flow_curve() {
        let (l, w) = (0.1, 0.02);
        let m = block([l, w, w], 0.005);
        let stuff = steel(0.3, 250e6);
        let flow = stuff.law.flow.clone();
        let mut x = Explicit::new(&m, stuff);
        let right: Vec<usize> = (0..x.x0.len()).filter(|i| x.x0[*i][0] > l - 1e-9).collect();
        let left: Vec<usize> = (0..x.x0.len()).filter(|i| x.x0[*i][0] < 1e-9).collect();
        for i in &left {
            x.held.push((*i, [0.0; 3]));
        }
        for i in &right {
            x.held.push((*i, [1.0, 0.0, 0.0]));
        }
        // 2 % stretch over 2 ms: about a hundred trips of the wave along the bar.
        x.run(0.002, &AtomicBool::new(false), |_| false);
        assert!(!x.blew_up, "unstable");
        assert_eq!(x.broken(), 0);
        let stress = x.reaction(&right, 0) / (w * w);
        let p = x.points.iter().map(|p| p.p).sum::<f64>() / x.points.len() as f64;
        let want = flow.flow(p);
        assert!((stress / want - 1.0).abs() < 0.06, "{stress} {want} at {p}");
    }

    /// `cargo test --release bench_steps -- --ignored --nocapture`: speed of a Charpy-sized run.
    #[test]
    #[ignore]
    fn bench_steps() {
        let m = block([0.055, 0.01, 0.01], 0.001);
        let mut x = Explicit::new(&m, steel(0.3, 250e6));
        x.set_velocity([0.0, -5.0, 0.0]);
        let t = std::time::Instant::now();
        for _ in 0..300 {
            x.step();
        }
        let s = t.elapsed().as_secs_f64();
        eprintln!(
            "BENCH {} tets, {} nodes, dt {:.2e}: {:.2} ms per step, {:.1} M element steps per second",
            x.tets.len(),
            x.x0.len(),
            x.dt,
            1e3 * s / 300.0,
            x.tets.len() as f64 * 300.0 / s / 1e6
        );
    }

    /// A 60 mm bar with a 6 x 6 mm neck, 6 mm long, pulled until it breaks.
    fn pull_neck(energy: f64) -> (Explicit, Energy, f64) {
        let (l, w, g, h) = (0.06, 0.01, 0.006, 0.002);
        let boxed = |x: V3, lo: V3, hi: V3| {
            (0..3)
                .map(|a| (x[a] - lo[a]).min(hi[a] - x[a]))
                .fold(f64::INFINITY, f64::min)
        };
        let f = move |x: V3| {
            let left = boxed(x, [0.0; 3], [(l - g) / 2.0, w, w]);
            let right = boxed(x, [(l + g) / 2.0, 0.0, 0.0], [l, w, w]);
            let neck = boxed(
                x,
                [(l - g) / 2.0 - h, 0.002, 0.002],
                [(l + g) / 2.0 + h, 0.008, 0.008],
            );
            left.max(right).max(neck)
        };
        let m = fill([0.0; 3], [l, w, w], h, &f);
        let mut stuff = steel(0.3, 250e6);
        stuff.fracture = Some(Fracture {
            start: 0.05,
            energy,
        });
        let mut x = Explicit::new(&m, stuff);
        let right: Vec<usize> = (0..x.x0.len()).filter(|i| x.x0[*i][0] > l - 1e-9).collect();
        for i in (0..x.x0.len()).filter(|i| x.x0[*i][0] < 1e-9) {
            x.held.push((i, [0.0; 3]));
        }
        for i in &right {
            x.held.push((*i, [4.0, 0.0, 0.0]));
        }
        let begin = x.energy;
        let mut peak = 0.0f64;
        x.run(0.01, &AtomicBool::new(false), |x| {
            let f = x.reaction(&right, 0);
            peak = peak.max(f);
            x.broken() > x.eroded && f < 0.02 * peak
        });
        let moved = x.u[right[0]][0];
        (x, begin, moved)
    }

    #[test]
    fn pulled_bar_breaks_in_its_neck_and_keeps_its_energy_balance() {
        let (l, g, h) = (0.06, 0.006, 0.002);
        let (x, begin, _) = pull_neck(2e5);
        assert!(!x.blew_up);
        // Broken through, not only crushed elements taken out.
        assert!(x.broken() > x.eroded, "it must break");
        for e in (0..x.tets.len()).filter(|e| !x.alive[*e]) {
            let c = x.tets[e].iter().map(|i| x.x0[*i as usize][0]).sum::<f64>() / 4.0;
            assert!(
                (c - l / 2.0).abs() < g / 2.0 + h,
                "broke outside the neck at {c}"
            );
        }
        // About 5 % here: the small-strain law in the rotated frame is an approximation at the
        // neck's 30 to 50 % strain. Runs that blow up miss by 30 % or more.
        let miss = x.energy.unexplained(&begin);
        assert!(miss < 0.08, "{miss} {:?}", x.energy);
    }

    #[test]
    fn tougher_material_takes_more_work_to_break() {
        // Four times the fracture energy adds about 22 J to a break that otherwise takes ~40 J.
        let (a, _, moved_a) = pull_neck(2e5);
        let (b, _, moved_b) = pull_neck(8e5);
        assert!(a.broken() > a.eroded && b.broken() > b.eroded);
        let (wa, wb) = (a.energy.external, b.energy.external);
        assert!(wb > 1.2 * wa, "{wa} {wb}");
        assert!(moved_b > moved_a, "{moved_a} {moved_b}");
    }
}
