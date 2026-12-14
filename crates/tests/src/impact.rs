//! Impact and breaking on the explicit engine: free fall, Charpy, Izod and Test to Failure.
use crate::rig::{body, box_tris, grip_bodies, layers, rod_tris, shifted, turned, view, Rig, AXES};
use crate::{
    choice, number, Body, Ctl, Curve, Frame, Input, Kind, Outcome, Param, Test, Timeline, Values,
    View, MAX_FRAMES, REST,
};
use std::sync::Arc;
use topo_core::{Design, Quantity};
use topo_solver::tet::explicit::{Energy, Explicit, Fracture, Rigid, Shape, Snapshot, Stuff};
use topo_solver::tet::fem::{Model, Sym, EDGES};
use topo_solver::tet::mesh::{fill, volume, TetMesh};

type V3 = [f64; 3];

/// Material for the engine. `breaking` asks for elongation and toughness.
pub(crate) fn stuff(input: &Input, breaking: bool) -> Result<Stuff, String> {
    let m = input.material();
    let law = crate::pull::law(input)?;
    let fracture = match (&m.elongation, &m.toughness) {
        (Some(a), Some(k)) => Some(Fracture {
            start: (1.0 + a.value).ln(),
            energy: (1.0 - law.nu * law.nu) * k.value * k.value / law.e,
        }),
        _ if breaking => return Err(BREAKING.into()),
        _ => None,
    };
    Ok(Stuff {
        density: m.density.value,
        rate: m.rate.as_ref().map(|r| (r.c, r.reference)),
        fracture,
        law,
    })
}

const BREAKING: &str =
    "Breaking needs the material's elongation at break and fracture toughness; this material lacks one or both.";

fn needs_breaking(d: &Design) -> Option<String> {
    let m = &d.material;
    if m.flow().is_none() {
        return Some("This material has no yield strength or hardening data.".into());
    }
    (m.elongation.is_none() || m.toughness.is_none()).then(|| BREAKING.into())
}

fn needs_yield(d: &Design) -> Option<String> {
    d.material
        .flow()
        .is_none()
        .then(|| "This material has no yield strength or hardening data.".into())
}

fn mesh_choice(default: usize) -> Param {
    choice(
        "detail",
        "Mesh",
        &["Coarse", "Normal", "Fine"],
        default,
        "Finer is slower; Normal is a fair balance",
    )
}

/// Corner values from element values, weighted by element volume over the living elements.
fn corner_average<T: Copy + Default>(
    x: &Explicit,
    of: impl Fn(usize) -> T,
    add: impl Fn(T, T, f64) -> T,
    scale: impl Fn(T, f64) -> T,
) -> Vec<T> {
    let n = x.x0.len();
    let mut sum = vec![T::default(); n];
    let mut w = vec![0.0; n];
    for (e, t) in x.tets.iter().enumerate() {
        if !x.alive[e] {
            continue;
        }
        let v = volume(t.map(|i| x.x0[i as usize]));
        for i in t {
            let i = *i as usize;
            sum[i] = add(sum[i], of(e), v);
            w[i] += v;
        }
    }
    sum.into_iter()
        .zip(w)
        .map(|(s, w)| if w > 0.0 { scale(s, 1.0 / w) } else { s })
        .collect()
}

/// Movement of every mesh point (edge middles too) from the movement of the corners.
fn spread(model: &Model, u: impl Fn(usize) -> V3) -> Vec<f64> {
    let mut d = vec![0.0; 3 * model.points.len()];
    for i in 0..model.corners {
        d[3 * i..3 * i + 3].copy_from_slice(&u(i));
    }
    for t in &model.tets {
        for (k, [a, b]) in EDGES.iter().enumerate() {
            let (m, i, j) = (t[4 + k] as usize, t[*a] as usize, t[*b] as usize);
            for c in 0..3 {
                d[3 * m + c] = 0.5 * (d[3 * i + c] + d[3 * j + c]);
            }
        }
    }
    d
}

/// Most memory the played-back frames of one run may take, bytes.
const FRAME_BYTES: usize = 256 << 20;

/// One kept moment of a run: corner movements, in single precision to keep it small.
struct Shot {
    t: f64,
    u: Vec<[f32; 3]>,
    alive: Option<Arc<Vec<bool>>>,
    poses: Vec<[f64; 12]>,
}

/// Snapshots of a run, evenly spaced on its clock. When more than `MAX_FRAMES` are kept, every
/// other one goes and the spacing doubles, so a run of any length ends with a bounded number.
struct Recorder {
    every: f64,
    next: f64,
    shots: Vec<Shot>,
    timeline: Timeline,
    /// The first snapshot that could not be read, if any.
    error: Option<String>,
}

impl Recorder {
    fn new(every: f64, timeline: Timeline) -> Self {
        Self {
            every: every.max(1e-12),
            next: 0.0,
            shots: vec![],
            timeline,
            error: None,
        }
    }

    fn shot(&self, t: f64, s: Snapshot, poses: Vec<[f64; 12]>) -> Shot {
        // Runs break rarely: frames with the same elements left share one list.
        let alive = s.alive.map(
            |a| match self.shots.iter().rev().find_map(|s| s.alive.as_ref()) {
                Some(before) if **before == a => before.clone(),
                _ => Arc::new(a),
            },
        );
        Shot {
            t,
            u: s.u.iter().map(|v| v.map(|x| x as f32)).collect(),
            alive,
            poses,
        }
    }

    /// Keeps a snapshot at `t` if one is due; `get` reads the run only then. A snapshot that
    /// cannot be read is skipped until the next one is due, and the first error is kept.
    fn offer(
        &mut self,
        t: f64,
        get: &dyn Fn() -> Result<Snapshot, String>,
        poses: impl FnOnce() -> Vec<[f64; 12]>,
    ) {
        if t < self.next {
            return;
        }
        match get() {
            Ok(s) => self.keep(t, s, poses()),
            Err(e) => {
                self.next = t + self.every;
                self.error.get_or_insert(e);
            }
        }
    }

    fn keep(&mut self, t: f64, s: Snapshot, poses: Vec<[f64; 12]>) {
        let shot = self.shot(t, s, poses);
        self.shots.push(shot);
        if self.shots.len() > MAX_FRAMES {
            let mut i = 0;
            self.shots.retain(|_| {
                i += 1;
                i % 2 == 1
            });
            self.every *= 2.0;
        }
        self.next = t + self.every;
    }

    /// The end of the run, always kept.
    fn last(&mut self, t: f64, s: Snapshot, poses: Vec<[f64; 12]>) {
        if self.shots.len() > 1 && self.shots.last().is_some_and(|s| s.t >= t) {
            self.shots.pop();
        }
        let shot = self.shot(t, s, poses);
        self.shots.push(shot);
        while self.shots.len() > MAX_FRAMES {
            let k = self.shots.len() - 2;
            self.shots.remove(k);
        }
    }
}

/// How a rig body moves during a run.
#[derive(Clone, Copy)]
enum Motion {
    Still,
    /// Along with a rigid body of the run.
    Slide(usize),
    /// A pendulum hammer about its pivot, by the distance its striker has gone along `strike`.
    Swing {
        rigid: usize,
        pivot: V3,
        axis: V3,
        strike: V3,
        reach: f64,
    },
    /// A grip that follows the watched points along an axis.
    Pull(usize),
}

fn poses(m: &[Motion], x: &Explicit) -> Vec<[f64; 12]> {
    m.iter()
        .map(|m| match *m {
            Motion::Still => REST,
            Motion::Slide(r) => shifted(x.rigid[r].moved),
            Motion::Swing {
                rigid,
                pivot,
                axis,
                strike,
                reach,
            } => {
                let gone: f64 = (0..3).map(|k| x.rigid[rigid].moved[k] * strike[k]).sum();
                turned(axis, gone / reach, pivot)
            }
            Motion::Pull(a) => {
                let mut t = [0.0; 3];
                t[a] = x.watched.1;
                shifted(t)
            }
        })
        .collect()
}

/// Bounds of the part at rest.
fn bounds(x: &Explicit) -> (V3, V3) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in &x.x0 {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    (lo, hi)
}

fn index(v: V3) -> usize {
    (0..3)
        .max_by(|a, b| v[*a].abs().total_cmp(&v[*b].abs()))
        .unwrap()
}

/// The machine of a pendulum test: anvils as round bars, vice jaws around the held points, and
/// the hammer (striker edge, head and arm) swinging about a pivot above the striker. `upright`:
/// the hammer hangs along the part's length (Izod), else along the striker edge (Charpy).
fn pendulum_bodies(x: &Explicit, striker: usize, upright: bool) -> (Vec<Body>, Vec<Motion>) {
    let (lo, hi) = bounds(x);
    let size = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max);
    let (mut bodies, mut motion) = (vec![], vec![]);
    for (i, r) in x.rigid.iter().enumerate() {
        let Shape::Cylinder {
            point,
            axis,
            radius,
        } = r.shape
        else {
            continue;
        };
        let c = index(axis);
        let half = 0.6 * (hi[c] - lo[c]);
        if i != striker {
            bodies.push(body(&r.name, rod_tris(point, c, radius, half)));
            motion.push(if r.mass.is_some() {
                Motion::Slide(i)
            } else {
                Motion::Still
            });
            continue;
        }
        let strike: V3 = {
            let n = norm(r.velocity).max(1e-300);
            r.velocity.map(|v| v / n)
        };
        let b = index(strike);
        let sign = strike[b].signum();
        let third = 3 - b - c;
        let up = if upright { third } else { c };
        let depth = (4.0 * radius).max(0.25 * size);
        let wide = (2.0 * radius).max(0.15 * size);
        let mut tris = rod_tris(point, c, radius, half);
        // From the edge's centre back, away from the way it strikes.
        let (mut a0, mut a1) = (point, point);
        a1[b] = point[b] - sign * (radius + depth);
        a0[c] -= half;
        a1[c] += half;
        a0[third] -= wide;
        a1[third] += wide;
        let head: (V3, V3) = (
            std::array::from_fn(|k| a0[k].min(a1[k])),
            std::array::from_fn(|k| a0[k].max(a1[k])),
        );
        tris.extend(box_tris(head.0, head.1));
        let mid: V3 = std::array::from_fn(|k| 0.5 * (head.0[k] + head.1[k]));
        let mut arm = (mid, mid);
        for k in 0..3 {
            let h = 0.15 * (head.1[k] - head.0[k]);
            arm.0[k] -= h;
            arm.1[k] += h;
        }
        arm.0[up] = head.1[up];
        arm.1[up] = head.1[up] + 1.5 * size;
        tris.extend(box_tris(arm.0, arm.1));
        // A real pendulum is about as long as a big Charpy machine's; the striker barely
        // rises over the few millimetres it travels.
        let reach = 0.8f64.max(15.0 * size);
        let mut e_up = [0.0; 3];
        e_up[up] = 1.0;
        let mut pivot = point;
        pivot[up] += reach;
        let axis = [
            strike[1] * e_up[2] - strike[2] * e_up[1],
            strike[2] * e_up[0] - strike[0] * e_up[2],
            strike[0] * e_up[1] - strike[1] * e_up[0],
        ];
        bodies.push(body("Hammer", tris));
        motion.push(Motion::Swing {
            rigid: i,
            pivot,
            axis,
            strike,
            reach,
        });
        if !x.held.is_empty() {
            let held: Vec<usize> = x.held.iter().map(|h| h.0).collect();
            if let Some((v0, v1)) = crate::rig::around(&x.x0, &held, 0.0) {
                let jaw = 0.2 * size;
                for (name, from, to) in [
                    ("Vice jaw", v0[b] - jaw, v0[b]),
                    ("Vice jaw", v1[b], v1[b] + jaw),
                ] {
                    let (mut j0, mut j1) = (v0, v1);
                    j0[b] = from;
                    j1[b] = to;
                    j0[c] -= 0.1 * jaw;
                    j1[c] += 0.1 * jaw;
                    j0[up] -= jaw;
                    bodies.push(body(name, box_tris(j0, j1)));
                    motion.push(Motion::Still);
                }
            }
        }
    }
    (bodies, motion)
}

/// Snapshots as frames on the final picture's mesh, within the memory allowed.
fn play(view: &mut View, rec: Recorder, bodies: Vec<Body>) {
    let model = view.model.clone();
    let per = 24 * model.points.len().max(1);
    let cap = (FRAME_BYTES / per).clamp(24, MAX_FRAMES);
    let mut shots = rec.shots;
    if shots.len() > cap {
        let n = shots.len();
        let keep: Vec<usize> = (0..cap)
            .map(|i| (i as f64 * (n - 1) as f64 / (cap - 1) as f64).round() as usize)
            .collect();
        let mut i = 0;
        shots.retain(|_| {
            i += 1;
            keep.contains(&(i - 1))
        });
    }
    let mut frames: Vec<Frame> = shots
        .into_iter()
        .map(|s| Frame {
            t: s.t,
            displacement: spread(&model, |i| s.u[i].map(|v| v as f64)),
            values: None,
            alive: s.alive,
            poses: s.poses,
        })
        .collect();
    if let Some(f) = frames.last_mut() {
        f.displacement.clone_from(&view.displacement);
    }
    view.frames = Arc::new(frames);
    view.bodies = Arc::new(bodies);
    view.timeline = rec.timeline;
}

/// The part drawn with its movement, stress and plastic strain. The model keeps every element,
/// broken or not, so frames from before the break can show the whole part (each frame says
/// which elements are left); the surface is that of the living elements, so the result shows
/// the break.
fn view_of(x: &Explicit) -> View {
    let all = TetMesh {
        points: x.x0.clone(),
        tets: x.tets.clone(),
        spacing: 0.0,
    };
    let mesh = TetMesh {
        points: x.x0.clone(),
        tets: x
            .tets
            .iter()
            .zip(&x.alive)
            .filter(|(_, a)| **a)
            .map(|(t, _)| *t)
            .collect(),
        spacing: 0.0,
    };
    let model = Model::new(&all);
    let d = spread(&model, |i| x.u[i]);
    let stress: Vec<Sym> = corner_average(
        x,
        |e| x.stress[e],
        |a, b, w| std::array::from_fn(|k| a[k] + w * b[k]),
        |s, k| s.map(|v| v * k),
    );
    let plastic = corner_average(x, |e| x.points[e].p, |a, b, w| a + w * b, |s, k| s * k);
    view(&mesh, Arc::new(model), d, layers(&stress, Some(plastic)))
}

/// Energy rows, checks every impact result carries, and the picture.
fn finish(
    o: &mut Outcome,
    x: &Explicit,
    begin: &Energy,
    removed_volume: f64,
    rec: Recorder,
    bodies: Vec<Body>,
) {
    let e = &x.energy;
    o.row(
        "Work by contacts on the part",
        e.contact,
        Quantity::Energy,
        "floor, anvils, striker, with friction",
    );
    o.row("Spent in plastic flow", e.plastic, Quantity::Energy, "");
    o.row(
        "Spent in breaking",
        e.damage,
        Quantity::Energy,
        "energy held by removed elements",
    );
    o.row("Still stored (elastic)", e.elastic, Quantity::Energy, "");
    o.row(
        "Movement energy of the part",
        e.kinetic,
        Quantity::Energy,
        "at the end",
    );
    let miss = e.unexplained(begin);
    o.row(
        "Unexplained energy",
        miss,
        Quantity::Strain,
        "work put in that the material's own energies do not account for",
    );
    let broken = x.broken();
    o.row(
        "Removed elements",
        broken as f64,
        Quantity::Number,
        format!(
            "{} broken through, {} crushed; {:.3} cm3",
            broken - x.eroded,
            x.eroded,
            removed_volume * 1e6
        ),
    );
    let added = x.added_mass / x.total_mass();
    o.row(
        "Mass added for a usable step",
        added,
        Quantity::Strain,
        "to the smallest elements",
    );
    if x.blew_up {
        o.valid = false;
        o.warnings.push(
            "The run went unstable: a point moved faster than a tenth of the wave speed. Do not use these numbers."
                .into(),
        );
    } else if miss > 0.10 {
        o.valid = false;
        o.warnings.push(format!(
            "{:.0} % of the energy is unexplained. Do not use these numbers.",
            100.0 * miss
        ));
    } else if miss > 0.05 {
        o.warnings.push(format!(
            "{:.0} % of the energy is unexplained, more than the 5 % aimed for: large strains stretch the small-strain law. Treat the numbers as rough.",
            100.0 * miss
        ));
    }
    if added > 0.02 {
        o.valid = false;
        o.warnings.push(format!(
            "Mass added to tiny elements is {:.1} % of the part: too much. Use a different mesh.",
            100.0 * added
        ));
    } else if added > 0.005 {
        o.warnings.push(format!(
            "Mass added to tiny elements is {:.1} % of the part.",
            100.0 * added
        ));
    }
    if x.eroded > 0 {
        o.warnings.push(format!(
            "{} badly crushed element(s) were removed to keep the run going.",
            x.eroded
        ));
    }
    o.assumptions.extend([
        "Explicit dynamics on four-node tetrahedra that follow their own rotation; small-strain plasticity in each element's turned frame; pressure averaged over corners.".to_string(),
        "Breaking: after the strain at break, ln(1 + elongation), an element keeps its strength until it has used the fracture energy (1 - nu^2) K_IC^2 / E over its size, then it is removed.".to_string(),
        "Rigid floor, anvils and strikers; contact by penalty with friction 0.1. Pieces of the part do not collide with each other.".to_string(),
    ]);
    if x.stuff.rate.is_none() {
        o.assumptions
            .push("No strain-rate data: strength is the same at any speed.".into());
    }
    if let Some(e) = &rec.error {
        o.warnings.push(format!(
            "Some playback frames could not be read from the graphics card ({e}), so the playback skips those moments. The results are not affected."
        ));
    }
    let mut w = view_of(x);
    play(&mut w, rec, bodies);
    o.view = Some(w);
}

fn removed_volume(x: &Explicit) -> f64 {
    x.tets
        .iter()
        .zip(&x.alive)
        .filter(|(_, a)| !**a)
        .map(|(t, _)| volume(t.map(|i| x.x0[i as usize])))
        .sum()
}

fn rigid(name: &str, shape: Shape, velocity: V3, mass: Option<f64>) -> Rigid {
    Rigid {
        name: name.into(),
        shape,
        moved: [0.0; 3],
        velocity,
        mass,
        friction: 0.1,
        force: [0.0; 3],
    }
}

fn norm(a: V3) -> f64 {
    (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt()
}

/// Signed distance to a box, positive inside.
fn boxed(x: V3, lo: V3, hi: V3) -> f64 {
    (0..3)
        .map(|a| (x[a] - lo[a]).min(hi[a] - x[a]))
        .fold(f64::INFINITY, f64::min)
}

/// Distance outside a V-notch cut into a face: the notch runs along `cut` (the axis it
/// deepens along, pointing into the part from `mouth`), its root circle of `radius` is `depth`
/// from the face, `half` is half the included angle, and `across` is the axis along the part.
#[allow(clippy::too_many_arguments)]
fn notch(
    x: V3,
    cut: usize,
    inward: f64,
    face: f64,
    across: usize,
    at: f64,
    depth: f64,
    radius: f64,
    half: f64,
) -> f64 {
    // Depth into the part from the face, and offset along the part from the notch line.
    let w = (x[cut] - face) * inward;
    let u = (x[across] - at).abs();
    // The root circle's centre sits `radius` short of the full depth.
    let centre = depth - radius;
    // Distance to a sharp wedge opening towards the face from the centre, then grown by the
    // radius: that gives the rounded root.
    let (s, c) = half.sin_cos();
    let back = centre - w; // positive towards the mouth
    let along = back * c + u * s;
    let sharp = if along <= 0.0 {
        (u * u + back * back).sqrt()
    } else {
        u * c - back * s
    };
    sharp - radius
}

/// Notched bar in the shape of `field`, meshed at `h`.
fn specimen(size: V3, h: f64, field: impl Fn(V3) -> f64 + Sync) -> TetMesh {
    fill([0.0; 3], size, h, &field)
}

/// Runs a pendulum striker into a specimen. Returns absorbed energy, peak force, the
/// force-time and force-movement curves, and the run.
struct Swing {
    absorbed: f64,
    peak: f64,
    time_force: Vec<[f64; 2]>,
    move_force: Vec<[f64; 2]>,
    x: Explicit,
    begin: Energy,
    speed_after: f64,
    rec: Recorder,
    bodies: Vec<Body>,
}

/// Runs the engine on the graphics card when there is one worth using (a software renderer
/// is slower than the processor), otherwise on the processor.
/// `snap` sees the run now and then with a way to read every point's movement.
fn engine(
    x: &mut Explicit,
    limit: f64,
    ctl: &Ctl,
    mut each: impl FnMut(&Explicit) -> bool,
    mut snap: impl FnMut(&Explicit, &dyn Fn() -> Result<Snapshot, String>),
) -> Result<bool, String> {
    use topo_solver::gpu::AdapterKind;
    if let Some(g) = ctl
        .gpu
        .as_ref()
        .filter(|g| g.kind() != AdapterKind::Software)
    {
        return x
            .run_on_snapping(g, limit, ctl.cancel, &mut each, &mut snap)
            .map_err(|e| format!("The graphics card stopped during the impact: {e}"));
    }
    Ok(x.run(limit, ctl.cancel, |x| {
        if each(x) {
            return true;
        }
        snap(x, &|| Ok(x.snapshot()));
        false
    }))
}

#[allow(clippy::too_many_arguments)]
fn swing(
    mut x: Explicit,
    striker: usize,
    axis: usize,
    v0: f64,
    mass: f64,
    travel: f64,
    ctl: &Ctl,
    upright: bool,
) -> Result<Swing, String> {
    let begin = x.energy;
    let (bodies, motion) = pendulum_bodies(&x, striker, upright);
    let mut rec = Recorder::new(travel / v0 / 100.0, Timeline::Time);
    rec.keep(0.0, x.snapshot(), poses(&motion, &x));
    (ctl.live)(0, [0.0, 0.0]);
    (ctl.live)(1, [0.0, 0.0]);
    let mut peak = 0.0f64;
    let (mut time_force, mut move_force) = (vec![[0.0, 0.0]], vec![[0.0, 0.0]]);
    let mut count = 0usize;
    let mut quiet = 0usize;
    let limit = 3.0 * travel / v0;
    let ok = engine(
        &mut x,
        limit,
        ctl,
        |x| {
            count += 1;
            let f = norm(x.rigid[striker].force);
            peak = peak.max(f);
            if count.is_multiple_of(40) {
                let moved = x.rigid[striker].moved[axis].abs();
                time_force.push([x.time, f]);
                move_force.push([moved, f]);
                (ctl.live)(0, [x.time, f]);
                (ctl.live)(1, [moved, f]);
                (ctl.progress)("Swinging", 0.1 + 0.85 * (moved / travel).min(1.0) as f32);
            }
            // Done when the striker has gone its distance, or has met nothing for a while after
            // the part broke.
            quiet = if peak > 0.0 && f < 0.01 * peak {
                quiet + 1
            } else {
                0
            };
            x.rigid[striker].moved[axis].abs() >= travel || (x.broken() > 0 && quiet > 4000)
        },
        |x, get| rec.offer(x.time, get, || poses(&motion, x)),
    )?;
    if !ok {
        return Err("Cancelled.".into());
    }
    rec.last(x.time, x.snapshot(), poses(&motion, &x));
    let v = norm(x.rigid[striker].velocity);
    Ok(Swing {
        absorbed: 0.5 * mass * (v0 * v0 - v * v),
        peak,
        time_force,
        move_force,
        speed_after: v,
        begin,
        x,
        rec,
        bodies,
    })
}

fn swing_report(o: &mut Outcome, s: &Swing, coarse: Option<f64>, nominal: f64) {
    o.row(
        "Absorbed energy (estimate)",
        s.absorbed,
        Quantity::Energy,
        "striker energy lost",
    );
    if let Some(c) = coarse {
        o.row(
            "Absorbed on a coarser mesh",
            c,
            Quantity::Energy,
            "elements 1.5 times larger",
        );
        let change = (s.absorbed / c.max(1e-12) - 1.0).abs();
        o.row(
            "Change with the mesh",
            change,
            Quantity::Strain,
            "how much the answer still depends on element size",
        );
        if change > 0.25 {
            o.warnings.push(format!(
                "The absorbed energy changes by {:.0} % between the two meshes: it has not settled. Use it to compare parts tested the same way, not as a value.",
                100.0 * change
            ));
        }
    }
    o.row("Highest striker force", s.peak, Quantity::Force, "");
    o.row("Striker speed after", s.speed_after, Quantity::Speed, "");
    if s.absorbed > 0.8 * nominal {
        o.warnings.push(
            "The part took more than 80 % of the pendulum's energy; use a bigger pendulum.".into(),
        );
    }
    let broke = s.x.broken() > 0;
    o.text(
        "Broke",
        if broke { "yes" } else { "no (bent only)" },
        if broke {
            "elements broke through at the notch"
        } else {
            "no element reached its breaking point"
        },
    );
    let mut c = Curve::new(
        "Striker force",
        ("Time", Quantity::Time),
        ("Force", Quantity::Force),
    );
    c.lines.push(("Force".into(), s.time_force.clone()));
    o.curves.push(c);
    let mut c = Curve::new(
        "Force and striker movement",
        ("Movement", Quantity::Length),
        ("Force", Quantity::Force),
    );
    c.lines.push(("Force".into(), s.move_force.clone()));
    o.curves.push(c);
}

pub struct FreeFall;

impl Test for FreeFall {
    fn id(&self) -> &'static str {
        "free-fall"
    }
    fn name(&self) -> &'static str {
        "Free fall"
    }
    fn hint(&self) -> &'static str {
        "Drop the part onto a rigid floor: contact force, deceleration, stress, damage, rebound"
    }
    fn params(&self, _: &Design) -> Vec<Param> {
        vec![
            number(
                "height",
                "Drop height",
                Quantity::Length,
                1.0,
                "Height of the lowest point above the floor",
            ),
            choice(
                "down",
                "Down is",
                &["-x", "+x", "-y", "+y", "-z", "+z"],
                2,
                "Which way the part falls",
            ),
            mesh_choice(1),
        ]
    }
    fn missing(&self, d: &Design) -> Option<String> {
        needs_yield(d)
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let budget = [8_000, 25_000, 60_000][v.pick("detail").min(2)];
        let rig = Rig::new(input, budget, ctl)?;
        let mut x = Explicit::new(&rig.mesh, stuff(input, false)?);
        let d = v.pick("down").min(5);
        let (a, sign) = (d / 2, if d.is_multiple_of(2) { -1.0 } else { 1.0 });
        let g = 9.80665;
        let speed = (2.0 * g * v.get("height").max(0.0)).sqrt();
        let mut down = [0.0; 3];
        down[a] = sign;
        let lowest = if sign < 0.0 {
            (0..x.x0.len())
                .map(|i| x.x0[i][a])
                .fold(f64::INFINITY, f64::min)
        } else {
            (0..x.x0.len())
                .map(|i| x.x0[i][a])
                .fold(f64::NEG_INFINITY, f64::max)
        };
        let mut point = [0.0; 3];
        point[a] = lowest + sign * 1e-7;
        x.rigid.push(rigid(
            "Floor",
            Shape::Plane {
                point,
                normal: down.map(|v| -v),
            },
            [0.0; 3],
            None,
        ));
        x.gravity = down.map(|v| v * g);
        x.set_velocity(down.map(|v| v * speed));
        let mass = x.total_mass();
        let size = (0..3).map(|k| rig.hi[k] - rig.lo[k]).fold(0.0, f64::max);
        let wave = (x.stuff.law.e / x.stuff.density).sqrt();
        let begin = x.energy;
        let (mut peak, mut first, mut last, mut top_stress) = (0.0f64, None, 0.0, 0.0f64);
        let mut curve = vec![];
        let mut count = 0usize;
        // Contact, then free flight for twenty trips of a wave across the part.
        let settle = 20.0 * size / wave;
        // A slab under the floor plane, wider than the part.
        let (mut f0, mut f1) = (rig.lo, rig.hi);
        for k in (0..3).filter(|k| *k != a) {
            f0[k] -= 0.25 * size;
            f1[k] += 0.25 * size;
        }
        if sign < 0.0 {
            (f0[a], f1[a]) = (point[a] - 0.1 * size, point[a]);
        } else {
            (f0[a], f1[a]) = (point[a], point[a] + 0.1 * size);
        }
        let bodies = vec![body("Floor", box_tris(f0, f1))];
        let mut rec = Recorder::new(settle / 40.0, Timeline::Time);
        rec.keep(0.0, x.snapshot(), vec![REST]);
        let ok = engine(
            &mut x,
            0.01,
            ctl,
            |x| {
                count += 1;
                let f = norm(x.rigid[0].force);
                if f > 0.0 {
                    first.get_or_insert(x.time);
                    last = x.time;
                }
                peak = peak.max(f);
                if count.is_multiple_of(20) {
                    top_stress = top_stress.max(x.peak_von_mises());
                    curve.push([x.time, f]);
                    (ctl.live)(0, [x.time, f]);
                    (ctl.progress)("Falling", (0.1 + 0.85 * x.time / 0.01) as f32);
                }
                first.is_some() && x.time - last > settle
            },
            |x, get| rec.offer(x.time, get, || vec![REST]),
        )?;
        if !ok {
            return Err("Cancelled.".into());
        }
        rec.last(x.time, x.snapshot(), vec![REST]);
        let up: f64 = (0..x.x0.len())
            .map(|i| -x.mass[i] * (0..3).map(|k| x.v[i][k] * down[k]).sum::<f64>())
            .sum::<f64>()
            / x.mass.iter().sum::<f64>();
        let mut o = Outcome::new("Free fall");
        o.row(
            "Speed at impact",
            speed,
            Quantity::Speed,
            "sqrt(2 g h), no air",
        );
        o.row("Highest contact force", peak, Quantity::Force, "");
        o.row(
            "Highest deceleration",
            peak / mass / g,
            Quantity::Number,
            "times g, from the contact force over the mass",
        );
        if let Some(t0) = first {
            o.row("Time in contact", last - t0, Quantity::Time, "");
        }
        o.row(
            "Highest stress",
            top_stress,
            Quantity::Stress,
            "von Mises, any moment",
        );
        let p = x.points.iter().map(|p| p.p).fold(0.0, f64::max);
        o.row(
            "Largest plastic strain",
            p,
            Quantity::Strain,
            "mean over one element",
        );
        o.row(
            "Rebound speed",
            up.max(0.0),
            Quantity::Speed,
            "of the centre of mass",
        );
        o.row(
            "Rebound share",
            (up / speed.max(1e-12)).max(0.0),
            Quantity::Number,
            "rebound over impact speed (restitution)",
        );
        let mut c = Curve::new(
            "Contact force",
            ("Time", Quantity::Time),
            ("Force", Quantity::Force),
        );
        c.lines.push(("Floor".into(), curve));
        o.curves.push(c);
        if x.stuff.fracture.is_none() {
            o.assumptions
                .push("No elongation or toughness data: the part can yield but not break.".into());
        }
        if rig.dropped > 0 {
            o.warnings
                .push(format!("{} loose piece(s) were left out.", rig.dropped));
        }
        let removed = removed_volume(&x);
        finish(&mut o, &x, &begin, removed, rec, bodies);
        Ok(o)
    }
}

/// Runs a pendulum test on the drawn part, with the coarser check when asked, and reports it.
fn drawn_report(
    name: &str,
    input: &Input,
    v: &Values,
    ctl: &Ctl,
    one: impl Fn(usize, &Ctl) -> Result<Swing, String>,
    budget: usize,
) -> Result<Outcome, String> {
    let _ = input;
    let coarse = if v.get("compare") != 0.0 {
        let quiet = |_: &str, _: f32| {};
        let c = Ctl {
            cancel: ctl.cancel,
            progress: &quiet,
            gpu: ctl.gpu.clone(),
            live: &|_, _| {},
        };
        (ctl.progress)("Coarser mesh first", 0.02);
        // Elements 1.5 times larger: about a third as many.
        Some(one(budget * 10 / 34, &c)?.absorbed)
    } else {
        None
    };
    let s = one(budget, ctl)?;
    let mut o = Outcome::new(&format!("{name} (drawn part)"));
    swing_report(&mut o, &s, coarse, v.get("energy"));
    o.warnings.push(
        "Your own part on the test machine: compare parts tested the same way. A standard value needs the standard bar."
            .into(),
    );
    o.assumptions.push(if name == "Charpy" {
        "The part rests on two anvils 40/55 of its length apart (the ISO 148 ratio) and is struck in the middle of its length, across the chosen direction.".to_string()
    } else {
        "The low half of the part's length is clamped; the striker hits 0.55 of the free length above the clamp (the ISO 180 ratio).".to_string()
    });
    o.assumptions
        .push("Any notch is the one you drew; the part's own shape is tested as it is.".into());
    let removed = removed_volume(&s.x);
    finish(&mut o, &s.x, &s.begin, removed, s.rec, s.bodies);
    Ok(o)
}

pub struct Charpy;

impl Charpy {
    /// ISO 148:1983 test piece: 55 x 10 x 10 mm, 45 degree V-notch 2 mm deep with 0.25 mm
    /// root radius at mid-length. Along x; notch on the y = 0 face; struck on y = 10 mm.
    fn mesh(h: f64) -> TetMesh {
        let size = [0.055, 0.010, 0.010];
        specimen(size, h, move |x| {
            boxed(x, [0.0; 3], size).min(notch(
                x,
                1,
                1.0,
                0.0,
                0,
                0.0275,
                0.002,
                0.00025,
                22.5f64.to_radians(),
            ))
        })
    }
}

const DIRECTIONS: [&str; 6] = ["-x", "+x", "-y", "+y", "-z", "+z"];

/// How a pendulum test meets the drawn part: the length axis, and the way the striker moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Setup {
    pub along: usize,
    /// Axis the striker moves along, and its sign.
    pub strike: (usize, f64),
}

impl Setup {
    fn from(v: &Values) -> Result<Self, String> {
        let along = v.pick("along").min(2);
        let d = v.pick("struck").min(5);
        let strike = (d / 2, if d.is_multiple_of(2) { -1.0 } else { 1.0 });
        if strike.0 == along {
            return Err("The striker must move across the part's length, not along it.".into());
        }
        Ok(Self { along, strike })
    }
    /// The axis that is neither the length nor the strike direction: the cylinders' axis.
    fn across(&self) -> usize {
        3 - self.along - self.strike.0
    }
}

/// Charpy on any part: two anvils under the ends, 40/55 of the length apart as in ISO 148,
/// and the striker in the middle of the length on the face it meets first. Sizes in metres.
pub fn charpy_bodies(lo: V3, hi: V3, s: Setup, radius: f64, speed: f64, mass: f64) -> Vec<Rigid> {
    let (a, (b, sign), c) = (s.along, s.strike, s.across());
    let length = hi[a] - lo[a];
    let mid = 0.5 * (lo[a] + hi[a]);
    let anvil = 0.001 * (length / 0.055).max(0.2);
    let mut axis = [0.0; 3];
    axis[c] = 1.0;
    let at = |along: f64, across: f64| {
        let mut p = [0.0; 3];
        p[a] = along;
        p[b] = across;
        p[c] = 0.5 * (lo[c] + hi[c]);
        p
    };
    // The striker moves along `sign`; the anvils hold the far face.
    let (near, far) = if sign < 0.0 {
        (hi[b], lo[b])
    } else {
        (lo[b], hi[b])
    };
    let back = -sign; // from the part towards the striker's start
    let mut out = vec![];
    for (name, k) in [("Left anvil", -1.0), ("Right anvil", 1.0)] {
        out.push(rigid(
            name,
            Shape::Cylinder {
                point: at(
                    mid + k * 0.5 * length * 40.0 / 55.0,
                    far - back * (anvil + 1e-6),
                ),
                axis,
                radius: anvil,
            },
            [0.0; 3],
            None,
        ));
    }
    let mut v = [0.0; 3];
    v[b] = sign * speed;
    out.push(rigid(
        "Striker",
        Shape::Cylinder {
            point: at(mid, near + back * (radius + 1e-6)),
            axis,
            radius,
        },
        v,
        Some(mass),
    ));
    out
}

/// Izod on any part: the low half of its length clamped, the striker 0.55 of the free length
/// above the clamp (22 mm of 40 in ISO 180), on the face it meets first.
pub fn izod_setup(
    points: &[V3],
    lo: V3,
    hi: V3,
    s: Setup,
    radius: f64,
    speed: f64,
    mass: f64,
) -> (Vec<usize>, Rigid) {
    let (a, (b, sign), c) = (s.along, s.strike, s.across());
    let clamp = 0.5 * (lo[a] + hi[a]);
    let held = (0..points.len())
        .filter(|i| points[*i][a] < clamp - 1e-9)
        .collect();
    let mut p = [0.0; 3];
    p[a] = clamp + 0.55 * (hi[a] - clamp);
    let near = if sign < 0.0 { hi[b] } else { lo[b] };
    p[b] = near - sign * (radius + 1e-6);
    p[c] = 0.5 * (lo[c] + hi[c]);
    let mut axis = [0.0; 3];
    axis[c] = 1.0;
    let mut v = [0.0; 3];
    v[b] = sign * speed;
    let striker = rigid(
        "Striker",
        Shape::Cylinder {
            point: p,
            axis,
            radius,
        },
        v,
        Some(mass),
    );
    (held, striker)
}

/// The specimen choice and, for the drawn part, how it is set up.
fn specimen_params(design: &Design, upright: bool) -> Vec<Param> {
    let long = (0..3)
        .max_by(|a, b| design.size[*a].total_cmp(&design.size[*b]))
        .unwrap_or(0);
    vec![
        choice(
            "specimen",
            "Specimen",
            &["Standard ISO bar", "The drawn part"],
            0,
            "The standard notched bar, or your own part on the same machine",
        ),
        choice(
            "along",
            if upright {
                "Drawn part: upright along"
            } else {
                "Drawn part: length along"
            },
            &AXES,
            long,
            if upright {
                "The low half along this axis is clamped"
            } else {
                "The anvils hold the two ends along this axis"
            },
        ),
        choice(
            "struck",
            "Drawn part: striker moves",
            &DIRECTIONS,
            if long == 1 { 0 } else { 2 },
            "Which way the striker moves into the part",
        ),
    ]
}

fn pendulum_params(energy: f64, speed: f64, radii: &[&str], travel: f64) -> Vec<Param> {
    vec![
        number(
            "energy",
            "Pendulum energy",
            Quantity::Energy,
            energy,
            "Energy of the swinging hammer",
        ),
        number("speed", "Speed at impact", Quantity::Speed, speed, ""),
        choice("striker", "Striker edge", radii, 0, ""),
        mesh_choice(1),
        number(
            "travel",
            "Stop after the striker moves",
            Quantity::Length,
            travel,
            "Enough to push a bent bar through; shorter runs end sooner",
        ),
        Param {
            key: "compare",
            label: "Check on a coarser mesh",
            kind: Kind::Switch,
            default: 1.0,
            hint: "Runs again with larger elements to show how much the answer depends on them",
        },
    ]
}

impl Test for Charpy {
    fn id(&self) -> &'static str {
        "charpy"
    }
    fn name(&self) -> &'static str {
        "Charpy"
    }
    fn hint(&self) -> &'static str {
        "Standard V-notched bar broken by a pendulum: absorbed energy, force-time, crack"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let mut p = specimen_params(design, false);
        p.extend(pendulum_params(
            300.0,
            5.25,
            &["2 mm (ISO)", "8 mm (ASTM)"],
            0.016,
        ));
        p
    }
    fn missing(&self, d: &Design) -> Option<String> {
        needs_breaking(d)
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let h = [0.0018, 0.00125, 0.0009][v.pick("detail").min(2)];
        let radius = [0.002, 0.008][v.pick("striker").min(1)];
        let speed = v.get("speed").max(0.1);
        let mass = 2.0 * v.get("energy").max(1.0) / (speed * speed);
        let travel = v.get("travel").max(1e-4);
        let stuff = stuff(input, true)?;
        if v.pick("specimen") == 1 {
            let setup = Setup::from(v)?;
            let budget = [8_000, 25_000, 60_000][v.pick("detail").min(2)];
            let one = |budget: usize, ctl: &Ctl| -> Result<Swing, String> {
                let rig = Rig::new(input, budget, ctl)?;
                let mut x = Explicit::new(&rig.mesh, stuff.clone());
                x.rigid = charpy_bodies(rig.lo, rig.hi, setup, radius, speed, mass);
                swing(x, 2, setup.strike.0, speed, mass, travel, ctl, false)
            };
            return drawn_report("Charpy", input, v, ctl, one, budget);
        }
        let one = |h: f64, ctl: &Ctl| -> Result<Swing, String> {
            let mut x = Explicit::new(&Charpy::mesh(h), stuff.clone());
            // Anvils 40 mm apart under the notch face; radius 1 mm.
            for (name, at) in [("Left anvil", 0.0075), ("Right anvil", 0.0475)] {
                x.rigid.push(rigid(
                    name,
                    Shape::Cylinder {
                        point: [at, -0.001, 0.005],
                        axis: [0.0, 0.0, 1.0],
                        radius: 0.001,
                    },
                    [0.0; 3],
                    None,
                ));
            }
            x.rigid.push(rigid(
                "Striker",
                Shape::Cylinder {
                    point: [0.0275, 0.010 + radius + 1e-6, 0.005],
                    axis: [0.0, 0.0, 1.0],
                    radius,
                },
                [0.0, -speed, 0.0],
                Some(mass),
            ));
            swing(x, 2, 1, speed, mass, travel, ctl, false)
        };
        let coarse = if v.get("compare") != 0.0 {
            let quiet = |_: &str, _: f32| {};
            let c = Ctl {
                cancel: ctl.cancel,
                progress: &quiet,
                gpu: ctl.gpu.clone(),
                live: &|_, _| {},
            };
            (ctl.progress)("Coarser mesh first", 0.02);
            Some(one(1.5 * h, &c)?.absorbed)
        } else {
            None
        };
        let s = one(h, ctl)?;
        let mut o = Outcome::new("Charpy");
        swing_report(&mut o, &s, coarse, v.get("energy"));
        o.warnings.push(format!(
            "Absolute energy is an estimate. Elements are {:.2} mm, so the 0.25 mm notch root is not resolved; compare parts tested the same way.",
            h * 1e3
        ));
        o.assumptions.extend([
            "Test piece and machine from ISO 148:1983 (tables 1 and 3): 55 x 10 x 10 mm, 45 degree notch 2 mm deep, 0.25 mm root, anvils 40 mm apart with 1 mm radius, striker radius 2 mm. The current ISO 148-1:2016 could not be read.".to_string(),
            "The pendulum is a striker of mass 2E / v^2 moving in a straight line.".to_string(),
        ]);
        let removed = removed_volume(&s.x);
        finish(&mut o, &s.x, &s.begin, removed, s.rec, s.bodies);
        Ok(o)
    }
}

pub struct Izod;

impl Izod {
    /// ISO 180:1993 type 1 test piece with notch A: 80 x 10 x 4 mm, notch leaving 8 mm with a
    /// 0.25 mm base radius at mid-length. Length along y, width along x (struck on the notched
    /// x = 10 mm face), thickness along z.
    fn mesh(h: f64) -> TetMesh {
        let size = [0.010, 0.080, 0.004];
        specimen(size, h, move |x| {
            boxed(x, [0.0; 3], size).min(notch(
                x,
                0,
                -1.0,
                0.010,
                1,
                0.040,
                0.002,
                0.00025,
                22.5f64.to_radians(),
            ))
        })
    }
}

impl Test for Izod {
    fn id(&self) -> &'static str {
        "izod"
    }
    fn name(&self) -> &'static str {
        "Izod"
    }
    fn hint(&self) -> &'static str {
        "Notched bar clamped upright and struck by a pendulum: absorbed energy, force-time"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let mut p = specimen_params(design, true);
        p.extend(pendulum_params(5.5, 3.5, &["0.8 mm (ISO 180)"], 0.015));
        p
    }
    fn missing(&self, d: &Design) -> Option<String> {
        needs_breaking(d)
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let h = [0.0014, 0.001, 0.0007][v.pick("detail").min(2)];
        let speed = v.get("speed").max(0.1);
        let mass = 2.0 * v.get("energy").max(0.1) / (speed * speed);
        let travel = v.get("travel").max(1e-4);
        let stuff = stuff(input, true)?;
        if v.pick("specimen") == 1 {
            let setup = Setup::from(v)?;
            let budget = [8_000, 25_000, 60_000][v.pick("detail").min(2)];
            let one = |budget: usize, ctl: &Ctl| -> Result<Swing, String> {
                let rig = Rig::new(input, budget, ctl)?;
                let mut x = Explicit::new(&rig.mesh, stuff.clone());
                let (held, striker) = izod_setup(&x.x0, rig.lo, rig.hi, setup, 0.0008, speed, mass);
                if held.is_empty() {
                    return Err("Nothing of the part is in the clamp.".into());
                }
                x.held.extend(held.into_iter().map(|i| (i, [0.0; 3])));
                x.rigid.push(striker);
                swing(x, 0, setup.strike.0, speed, mass, travel, ctl, true)
            };
            return drawn_report("Izod", input, v, ctl, one, budget);
        }
        let one = |h: f64, ctl: &Ctl| -> Result<Swing, String> {
            let mut x = Explicit::new(&Izod::mesh(h), stuff.clone());
            // The vice holds everything below the notch.
            for i in 0..x.x0.len() {
                if x.x0[i][1] < 0.040 - 1e-9 {
                    x.held.push((i, [0.0; 3]));
                }
            }
            // Striking edge 22 mm above the vice, radius 0.8 mm.
            x.rigid.push(rigid(
                "Striker",
                Shape::Cylinder {
                    point: [0.010 + 0.0008 + 1e-6, 0.062, 0.002],
                    axis: [0.0, 0.0, 1.0],
                    radius: 0.0008,
                },
                [-speed, 0.0, 0.0],
                Some(mass),
            ));
            swing(x, 0, 0, speed, mass, travel, ctl, true)
        };
        let coarse = if v.get("compare") != 0.0 {
            let quiet = |_: &str, _: f32| {};
            let c = Ctl {
                cancel: ctl.cancel,
                progress: &quiet,
                gpu: ctl.gpu.clone(),
                live: &|_, _| {},
            };
            (ctl.progress)("Coarser mesh first", 0.02);
            Some(one(1.5 * h, &c)?.absorbed)
        } else {
            None
        };
        let s = one(h, ctl)?;
        let mut o = Outcome::new("Izod");
        swing_report(&mut o, &s, coarse, v.get("energy"));
        o.warnings.push(format!(
            "Absolute energy is an estimate. Elements are {:.2} mm, so the 0.25 mm notch base is not resolved; compare parts tested the same way.",
            h * 1e3
        ));
        o.assumptions.extend([
            "Test piece and machine from ISO 180:1993 (plastics): 80 x 10 x 4 mm, notch A leaving 8 mm with 0.25 mm base radius at the vice top, striking edge radius 0.8 mm 22 mm above the vice, 3.5 m/s. The notch angle (45 degrees) is in a figure that could not be read and is unverified.".to_string(),
            "The vice holds the lower half rigidly.".to_string(),
        ]);
        let removed = removed_volume(&s.x);
        finish(&mut o, &s.x, &s.begin, removed, s.rec, s.bodies);
        Ok(o)
    }
}

pub struct Failure;

impl Test for Failure {
    fn id(&self) -> &'static str {
        "failure"
    }
    fn name(&self) -> &'static str {
        "Test to Failure"
    }
    fn hint(&self) -> &'static str {
        "Pull the part apart until it breaks: load, movement, energy to break, where it breaks"
    }
    fn params(&self, design: &Design) -> Vec<Param> {
        let long = (0..3)
            .max_by(|a, b| design.size[*a].total_cmp(&design.size[*b]))
            .unwrap_or(0);
        vec![
            choice("axis", "Along", &AXES, long, ""),
            number(
                "grip",
                "Grip depth",
                Quantity::Length,
                0.08 * design.size[long],
                "Points this close to each end move with the grip",
            ),
            mesh_choice(1),
        ]
    }
    fn missing(&self, d: &Design) -> Option<String> {
        needs_breaking(d)
    }
    fn run(&self, input: &Input, v: &Values, ctl: &Ctl) -> Result<Outcome, String> {
        let budget = [8_000, 25_000, 60_000][v.pick("detail").min(2)];
        let rig = Rig::new(input, budget, ctl)?;
        let mut s = stuff(input, true)?;
        // A slow pull: strength does not depend on the speed of this run.
        s.rate = None;
        let mut x = Explicit::new(&rig.mesh, s);
        let axis = v.pick("axis").min(2);
        let grip = v.get("grip").max(1e-6);
        let (lo, hi) = (rig.lo[axis], rig.hi[axis]);
        let length = hi - lo - 2.0 * grip;
        if length <= 0.0 {
            return Err("The grips leave no free length. Make the grip depth smaller.".into());
        }
        let left: Vec<usize> = (0..x.x0.len())
            .filter(|i| x.x0[*i][axis] <= lo + grip)
            .collect();
        let right: Vec<usize> = (0..x.x0.len())
            .filter(|i| x.x0[*i][axis] >= hi - grip)
            .collect();
        // Quasi-static: the pull lasts about two hundred trips of a wave along the part, so
        // inertia stays small; the movement aimed for is twice the elongation at break.
        let wave = (x.stuff.law.e / x.stuff.density).sqrt();
        let elongation = input
            .material()
            .elongation
            .as_ref()
            .map_or(0.2, |e| e.value);
        let travel = 2.0 * elongation * length;
        let duration = 200.0 * (hi - lo) / wave;
        let speed = travel / duration;
        let begin = x.energy;
        let (mut peak, mut at_peak, mut work, mut last) = (0.0f64, 0.0, 0.0, [0.0, 0.0]);
        let mut curve = vec![[0.0, 0.0]];
        let mut kinetic_share = 0.0f64;
        let mut count = 0usize;
        // Speed ramps up over the first tenth to avoid a jolt.
        let mut pull = [0.0; 3];
        pull[axis] = speed;
        x.held.extend(left.iter().map(|i| (*i, [0.0; 3])));
        x.held.extend(right.iter().map(|i| (*i, pull)));
        x.ramp = Some(0.1 * duration);
        x.watch = Some((right.clone(), axis));
        x.log_energy = true;
        let bodies = grip_bodies(rig.lo, rig.hi, axis, grip);
        let motion = [Motion::Still, Motion::Pull(axis)];
        // Played back on the share of the pull, 0 to 1.
        let mut rec = Recorder::new(1.0 / 100.0, Timeline::Share);
        rec.keep(0.0, x.snapshot(), poses(&motion, &x));
        (ctl.live)(0, [0.0, 0.0]);
        let ok = engine(
            &mut x,
            duration,
            ctl,
            |x| {
                count += 1;
                let (f, moved) = x.watched;
                work += 0.5 * (f + last[1]) * (moved - last[0]);
                last = [moved, f];
                if f > peak {
                    peak = f;
                    at_peak = moved;
                }
                // Measured once the starting ramp is over and until the first break.
                if x.broken() == 0 && x.time > 0.1 * duration {
                    let inner = x.energy.elastic + x.energy.plastic;
                    if inner > 0.0 {
                        kinetic_share = kinetic_share.max(x.energy.kinetic / inner);
                    }
                }
                if count.is_multiple_of(50) {
                    curve.push(last);
                    (ctl.live)(0, last);
                    (ctl.progress)("Pulling", (0.1 + 0.85 * x.time / duration) as f32);
                }
                x.broken() > 0 && f < 0.02 * peak
            },
            |x, get| rec.offer(x.time / duration, get, || poses(&motion, x)),
        )?;
        if !ok {
            return Err("Cancelled.".into());
        }
        rec.last(x.time / duration, x.snapshot(), poses(&motion, &x));
        curve.push(last);
        (ctl.live)(0, last);
        let broke = x.broken() > 0 && last[1] < 0.02 * peak;
        let mut o = Outcome::new("Test to Failure");
        o.row("Highest load", peak, Quantity::Force, "");
        o.row(
            "Movement at the highest load",
            at_peak,
            Quantity::Length,
            "",
        );
        if broke {
            o.row("Movement at break", last[0], Quantity::Length, "");
            o.row(
                "Energy to break",
                work,
                Quantity::Energy,
                "load times movement, added up",
            );
            let removed: Vec<V3> = (0..x.tets.len())
                .filter(|e| !x.alive[*e])
                .map(|e| {
                    let t = x.tets[e];
                    std::array::from_fn(|k| {
                        t.iter().map(|i| x.x0[*i as usize][k]).sum::<f64>() / 4.0
                    })
                })
                .collect();
            let c: V3 = std::array::from_fn(|k| {
                removed.iter().map(|p| p[k]).sum::<f64>() / removed.len() as f64
            });
            o.text(
                "Broke at",
                format!("{:.1}, {:.1}, {:.1} mm", c[0] * 1e3, c[1] * 1e3, c[2] * 1e3),
                "middle of the removed elements",
            );
        } else {
            o.text(
                "Broke",
                "no",
                "did not break within twice the elongation at break",
            );
            o.row(
                "Energy taken",
                work,
                Quantity::Energy,
                "load times movement, added up",
            );
        }
        o.row(
            "Movement energy over stored energy",
            kinetic_share,
            Quantity::Strain,
            "largest before breaking; small means slow enough",
        );
        if kinetic_share > 0.05 {
            o.valid = false;
            o.warnings.push(format!(
                "Movement energy reached {:.0} % of the energy in the material before the break: the pull was too fast to count as slow. Do not use these numbers.",
                100.0 * kinetic_share
            ));
        }
        let mut c = Curve::new(
            "Load and movement",
            ("Movement", Quantity::Length),
            ("Load", Quantity::Force),
        );
        c.lines.push(("Part".into(), curve));
        o.curves.push(c);
        o.assumptions.push(format!(
            "Pulled at {:.3} m/s after a ramp, over about two hundred trips of a stress wave along the part, so it counts as slow.",
            speed
        ));
        o.assumptions.push(
            "The playback runs over the share of the pull done, from 0 to 1, not in seconds."
                .into(),
        );
        if rig.dropped > 0 {
            o.warnings
                .push(format!("{} loose piece(s) were left out.", rig.dropped));
        }
        let removed = removed_volume(&x);
        finish(&mut o, &x, &begin, removed, rec, bodies);
        Ok(o)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{block, go};

    fn aluminium(mut i: Input) -> Input {
        i.design.material = topo_core::library()
            .into_iter()
            .find(|m| m.name.contains("6061"))
            .unwrap();
        i
    }

    #[test]
    fn low_drop_bounces_back_elastically() {
        // 5 cm onto a rigid floor: about 1 m/s, far below yielding steel.
        let i = block([0.04, 0.02, 0.02], 10);
        let o = go(&FreeFall, &i, |v| {
            v.set("height", 0.05);
            v.set("detail", 0.0);
        })
        .unwrap();
        assert!(o.valid, "{:?}", o.warnings);
        let v = o.value("Speed at impact").unwrap();
        assert!((v - (2.0 * 9.80665 * 0.05f64).sqrt()).abs() < 1e-9);
        let share = o.value("Rebound share").unwrap();
        assert!(share > 0.6 && share < 1.05, "{share}");
        assert!(o.value("Largest plastic strain").unwrap() < 1e-4);
        assert!(o.value("Unexplained energy").unwrap() < 0.05);
    }

    #[test]
    fn charpy_bar_takes_some_of_the_pendulum() {
        let i = aluminium(block([0.1, 0.02, 0.02], 10));
        let o = go(&Charpy, &i, |v| {
            v.set("detail", 0.0);
            v.set("compare", 0.0);
            v.set("travel", 0.003);
        })
        .unwrap();
        let e = o.value("Absorbed energy (estimate)").unwrap();
        assert!(e > 1.0 && e < 300.0, "{e}");
        assert!(o.valid, "{:?}", o.warnings);
        assert!(o.view.is_some());
        // What the striker lost went into the bar through the contacts (the fixed anvils do no
        // work), apart from a little contact damping.
        let w = o.value("Work by contacts on the part").unwrap();
        assert!((w / e - 1.0).abs() < 0.1, "{e} {w}");
    }

    #[test]
    fn izod_bar_takes_some_of_the_pendulum() {
        let i = aluminium(block([0.1, 0.02, 0.02], 10));
        let o = go(&Izod, &i, |v| {
            v.set("detail", 0.0);
            v.set("compare", 0.0);
            v.set("travel", 0.003);
        })
        .unwrap();
        let e = o.value("Absorbed energy (estimate)").unwrap();
        assert!(e > 0.01 && e < 5.5, "{e}");
        assert!(o.valid, "{:?}", o.warnings);
    }

    #[test]
    fn charpy_hammer_moves() {
        let i = aluminium(block([0.1, 0.02, 0.02], 10));
        let o = go(&Charpy, &i, |v| {
            v.set("detail", 0.0);
            v.set("compare", 0.0);
            v.set("travel", 0.003);
        })
        .unwrap();
        let v = o.view.unwrap();
        assert_eq!(v.timeline, crate::Timeline::Time);
        assert!(v.frames.len() >= 2 && v.frames.len() <= crate::MAX_FRAMES);
        let hammer = v
            .bodies
            .iter()
            .position(|b| b.name == "Hammer")
            .expect("a hammer");
        assert!(v.bodies.iter().filter(|b| b.name.contains("anvil")).count() == 2);
        let (a, b) = (&v.frames[0], v.frames.last().unwrap());
        assert_eq!(a.t, 0.0);
        let d: f64 = (9..12)
            .map(|k| (b.poses[hammer][k] - a.poses[hammer][k]).powi(2))
            .sum::<f64>()
            .sqrt();
        assert!(d > 1e-3, "{d}");
        // The striker edge has moved about as far as the run says.
        let n = v.model.points.len();
        assert!(v.frames.iter().all(|f| f.displacement.len() == 3 * n));
        assert_eq!(b.displacement, v.displacement);
    }

    #[test]
    fn pull_frames_are_bounded_and_ordered() {
        let i = aluminium(block([0.06, 0.01, 0.01], 30));
        let o = go(&Failure, &i, |v| {
            v.set("detail", 0.0);
        })
        .unwrap();
        let v = o.view.as_ref().unwrap();
        assert_eq!(v.timeline, crate::Timeline::Share);
        assert!(
            v.frames.len() > 10 && v.frames.len() <= crate::MAX_FRAMES,
            "{}",
            v.frames.len()
        );
        assert!(v.frames.windows(2).all(|w| w[1].t > w[0].t));
        assert_eq!(v.frames[0].t, 0.0);
        assert!(v.frames.last().unwrap().t <= 1.0 + 1e-9);
        // The far grip follows the pull.
        assert_eq!(v.bodies.len(), 2);
        let last = v.frames.last().unwrap();
        assert!(last.poses[1][9] > 0.0 && last.poses[0] == crate::REST);
        // It broke: the part is whole at the start and the break opens later.
        assert!(o.value("Energy to break").is_some(), "{:?}", o.rows);
        assert!(v.frames[0].alive.is_none());
        let left = last.alive.as_ref().expect("elements were removed");
        assert_eq!(left.len(), v.model.tets.len());
        assert!(left.iter().any(|a| !a) && left.iter().filter(|a| **a).count() > left.len() / 2);
        let first_break = v.frames.iter().position(|f| f.alive.is_some()).unwrap();
        assert!(first_break > 1, "{first_break}");
        // The model keeps every element; the result's surface is that of what is left.
        assert_ne!(v.surface.triangles.len(), v.model.faces.len());
    }

    #[test]
    fn pulled_bar_breaks() {
        let i = aluminium(block([0.06, 0.01, 0.01], 30));
        let o = go(&Failure, &i, |v| {
            v.set("detail", 0.0);
        })
        .unwrap();
        assert!(o.value("Energy to break").is_some(), "{:?}", o.rows);
        assert!(o.valid, "{:?}", o.warnings);
    }
}

#[cfg(test)]
mod drawn {
    use super::*;

    fn cyl(r: &Rigid) -> (V3, V3, f64) {
        match r.shape {
            Shape::Cylinder {
                point,
                axis,
                radius,
            } => (point, axis, radius),
            _ => panic!("a cylinder"),
        }
    }

    #[test]
    fn charpy_on_a_drawn_bar_matches_the_standard_layout() {
        // The ISO bar: 55 x 10 x 10 mm along x, struck moving -y.
        let s = Setup {
            along: 0,
            strike: (1, -1.0),
        };
        let b = charpy_bodies([0.0; 3], [0.055, 0.01, 0.01], s, 0.002, 5.25, 21.8);
        let (left, right, striker) = (cyl(&b[0]), cyl(&b[1]), cyl(&b[2]));
        assert!((left.0[0] - 0.0075).abs() < 1e-9 && (right.0[0] - 0.0475).abs() < 1e-9);
        assert!((left.2 - 0.001).abs() < 1e-9, "anvil radius {}", left.2);
        // Anvils just below the bar, striker just above it, all along z.
        assert!((left.0[1] + left.2) < 1e-5 && left.0[1] + left.2 > -1e-5);
        assert!((striker.0[1] - (0.01 + 0.002)).abs() < 1e-5);
        assert_eq!(striker.1, [0.0, 0.0, 1.0]);
        assert_eq!(b[2].velocity, [0.0, -5.25, 0.0]);
        assert_eq!(b[2].mass, Some(21.8));
    }

    #[test]
    fn charpy_follows_the_chosen_directions() {
        // Length along z, striker moving +x: anvils on the high-x face, striker on the low.
        let s = Setup {
            along: 2,
            strike: (0, 1.0),
        };
        let b = charpy_bodies([0.0; 3], [0.01, 0.02, 0.1], s, 0.002, 5.0, 1.0);
        let (anvil, striker) = (cyl(&b[0]), cyl(&b[2]));
        assert!(anvil.0[0] > 0.01 && striker.0[0] < 0.0);
        assert_eq!(anvil.1, [0.0, 1.0, 0.0]);
        assert!((striker.0[2] - 0.05).abs() < 1e-9);
        assert_eq!(b[2].velocity, [5.0, 0.0, 0.0]);
    }

    #[test]
    fn izod_clamps_the_low_half_and_strikes_above_it() {
        let pts = vec![[0.0, 0.01, 0.0], [0.0, 0.05, 0.0], [0.0, 0.079, 0.0]];
        let s = Setup {
            along: 1,
            strike: (0, -1.0),
        };
        let (held, striker) = izod_setup(&pts, [0.0; 3], [0.01, 0.08, 0.004], s, 0.0008, 3.5, 0.9);
        assert_eq!(held, vec![0]);
        let (p, axis, _) = cyl(&striker);
        // 22 mm above the clamp, as ISO 180 puts it on the 80 mm bar.
        assert!((p[1] - 0.062).abs() < 1e-9, "{p:?}");
        assert!(p[0] > 0.01 && axis == [0.0, 0.0, 1.0]);
    }

    #[test]
    fn striking_along_the_length_is_refused() {
        let mut v = Values::default();
        v.set("along", 1.0);
        v.set("struck", 2.0);
        assert!(Setup::from(&v).is_err());
    }
}
