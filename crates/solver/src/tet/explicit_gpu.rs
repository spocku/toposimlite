//! The explicit engine of `explicit` on the graphics card: the same steps, the same law and
//! the same energy bookkeeping, in 32-bit numbers. Positions are kept as start plus
//! displacement, and long sums (time, rigid-body travel, energies) are compensated, so the
//! precision lost against the 64-bit processor engine stays small.
//!
//! The card runs a batch of steps with no waiting and writes one log line per step: time,
//! step size, broken elements, peak stress and each rigid body's force, travel and speed.
//! `run` replays the caller's per-step check on those lines, then copies the whole state
//! back, so a test reads the result exactly as after a processor run.
use super::explicit::{Explicit, Shape, Snapshot};
use crate::gpu::{GpuContext, GpuError};
use std::sync::atomic::{AtomicBool, Ordering};
use wgpu::Buffer;

/// Steps per batch. The run can stop up to this many steps after the check said so.
pub const BATCH: usize = 32;
const MAX_BODIES: usize = 4;
const NODE_VEC4: usize = 13;
const ELEM_VEC4: usize = 18;

const COMMON: &str = r#"
struct Node {
  x0: vec4<f32>,     // w: mass
  u: vec4<f32>,
  v: vec4<f32>,      // w: 1 when held
  du: vec4<f32>,
  f: vec4<f32>,
  f_old: vec4<f32>,
  c: vec4<f32>,
  c_old: vec4<f32>,
  hv: vec4<f32>,     // held velocity; w: contact stiffness on the surface
  need: vec4<f32>,   // force a held point needed at the last step
  work: vec4<f32>,   // internal work (sum, error), contact work (sum, error)
  nodal: vec4<f32>,  // external work (sum, error), mean volume strain, weight
  spare: vec4<f32>,
}
struct Elem {
  tet: vec4<u32>,
  inv0: vec4<f32>,   // w: volume
  inv1: vec4<f32>,   // w: size
  inv2: vec4<f32>,   // w: wave speed
  turn: vec4<f32>,   // quaternion (w, x, y, z)
  sa: vec4<f32>,     // strain 0..3
  sb: vec4<f32>,     // strain 4, 5; det F
  pa: vec4<f32>,     // plastic strain 0..3
  pb: vec4<f32>,     // plastic strain 4, 5; equivalent plastic strain
  ta: vec4<f32>,     // stress 0..3
  tb: vec4<f32>,     // stress 4, 5
  state: vec4<f32>,  // damage, flow stress at damage start, plastic rate, alive
  en: vec4<f32>,     // plastic work (sum, error), breaking work (sum, error)
  misc: vec4<f32>,   // elastic energy now, stable step
  f0: vec4<f32>,
  f1: vec4<f32>,
  f2: vec4<f32>,
  f3: vec4<f32>,
}
struct Params {
  a: vec4<f32>,  // E, nu, bulk, shear
  b: vec4<f32>,  // cone a, cone share, flow A, flow B
  c: vec4<f32>,  // flow n, rate C, rate reference, density
  d: vec4<f32>,  // fracture start, fracture energy, dt0, smallest step
  e: vec4<f32>,  // gravity, slowest wave
  n: vec4<u32>,  // nodes, elements, surface nodes, bodies
  m: vec4<u32>,  // surface workgroups, log line length, has rate, has fracture
  r: vec4<f32>,  // ramp time of held speeds (0: none), watched axis, watched points, log energies
  k: vec4<u32>,  // node workgroups, element workgroups
}
struct Body {
  point: vec4<f32>,   // w: 0 plane, 1 cylinder
  dir: vec4<f32>,     // normal or axis; w: radius
  moved: vec4<f32>,
  moved_c: vec4<f32>, // compensation for `moved`
  vel: vec4<f32>,     // w: mass, 0 when it moves at its speed whatever happens
  force: vec4<f32>,   // w: friction
}
struct Scalars {
  dt: f32,
  next: f32,
  h: f32,
  time: f32,
  time_c: f32,
  line: u32,
  blew: u32,
  pad: u32,
  stable: atomic<u32>,
  vmax: atomic<u32>,
  vm: atomic<u32>,
  broken: atomic<u32>,
  eroded: atomic<u32>,
  watch_f: f32,
  watch_u: f32,
}
// Compensated sum: returns the new (sum, error).
fn kahan(s: vec2<f32>, x: f32) -> vec2<f32> {
  let y = x - s.y;
  let t = s.x + y;
  return vec2(t, (t - s.x) - y);
}
"#;

fn shader(body: &str) -> String {
    format!("{COMMON}{body}")
}

const BEGIN: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(5) var<storage, read_write> S: Scalars;
@group(0) @binding(6) var<storage, read_write> B: array<Body>;
@compute @workgroup_size(1)
fn main() {
  let dt = S.dt;
  let t = kahan(vec2(S.time, S.time_c), dt);
  S.time = t.x; S.time_c = t.y;
  for (var b = 0u; b < 4u; b++) {
    if (b < P.n.w) {
      // Compensated sum, three directions at once.
      let s = B[b].moved; let c = B[b].moved_c;
      let y = dt * B[b].vel - c;
      let total = s + y;
      B[b].moved = vec4(total.xyz, 0.0);
      B[b].moved_c = vec4(((total - s) - y).xyz, 0.0);
    }
  }
  atomicStore(&S.stable, 0x7f800000u);
  atomicStore(&S.vmax, 0u);
  atomicStore(&S.vm, 0u);
}
"#;

const MOVE: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> N: array<Node>;
@group(0) @binding(5) var<storage, read_write> S: Scalars;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x;
  if (i >= P.n.x) { return; }
  let du = S.dt * N[i].v.xyz;
  N[i].du = vec4(du, 0.0);
  N[i].u = vec4(N[i].u.xyz + du, 0.0);
}
"#;

const KIN: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> N: array<Node>;
@group(0) @binding(2) var<storage, read_write> E: array<Elem>;
fn quat_matrix(q: vec4<f32>) -> mat3x3<f32> {
  let w = q.x; let x = q.y; let y = q.z; let z = q.w;
  // Columns.
  return mat3x3<f32>(
    vec3(1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)),
    vec3(2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)),
    vec3(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)));
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let e = id.x;
  if (e >= P.n.y) { return; }
  let t = E[e].tet;
  let x0 = N[t.x].x0.xyz; let u0 = N[t.x].u.xyz;
  // Edges from the start shape plus the change, to keep the small change exact.
  let d1 = (N[t.y].x0.xyz - x0) + (N[t.y].u.xyz - u0);
  let d2 = (N[t.z].x0.xyz - x0) + (N[t.z].u.xyz - u0);
  let d3 = (N[t.w].x0.xyz - x0) + (N[t.w].u.xyz - u0);
  let ds = mat3x3<f32>(d1, d2, d3);                 // columns are edges
  let inv = transpose(mat3x3<f32>(E[e].inv0.xyz, E[e].inv1.xyz, E[e].inv2.xyz)); // rows given
  let f = ds * inv;
  let j = determinant(f);
  var q = E[e].turn;
  if (E[e].state.w > 0.5 && j > 0.0) {
    for (var it = 0; it < 3; it++) {
      let r = quat_matrix(q);
      let d = dot(r[0], f[0]) + dot(r[1], f[1]) + dot(r[2], f[2]);
      let omega = (cross(r[0], f[0]) + cross(r[1], f[1]) + cross(r[2], f[2])) / (abs(d) + 1e-12);
      let angle = length(omega);
      if (angle < 1e-9) { break; }
      let axis = omega / angle;
      let s = sin(0.5 * angle); let co = cos(0.5 * angle);
      let dq = vec4(co, s * axis);
      let p = q;
      var n = vec4(
        dq.x * p.x - dq.y * p.y - dq.z * p.z - dq.w * p.w,
        dq.x * p.y + dq.y * p.x + dq.z * p.w - dq.w * p.z,
        dq.x * p.z - dq.y * p.w + dq.z * p.x + dq.w * p.y,
        dq.x * p.w + dq.y * p.z - dq.z * p.y + dq.w * p.x);
      q = n / length(n);
    }
  }
  let r = quat_matrix(q);
  let uu = transpose(r) * f;
  E[e].turn = q;
  // uu[c][r] is row r, column c.
  E[e].sa = vec4(uu[0][0] - 1.0, uu[1][1] - 1.0, uu[2][2] - 1.0, uu[1][0] + uu[0][1]);
  E[e].sb = vec4(uu[2][1] + uu[1][2], uu[2][0] + uu[0][2], j, 0.0);
}
"#;

const NODAL: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> N: array<Node>;
@group(0) @binding(2) var<storage, read_write> E: array<Elem>;
@group(0) @binding(3) var<storage, read> O: array<u32>;
@group(0) @binding(4) var<storage, read> A: array<u32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x;
  if (i >= P.n.x) { return; }
  var s = 0.0; var w = 0.0;
  for (var k = O[i]; k < O[i + 1u]; k++) {
    let e = A[k] >> 2u;
    if (E[e].state.w > 0.5) {
      let v = E[e].inv0.w;
      s += v * (E[e].sa.x + E[e].sa.y + E[e].sa.z);
      w += v;
    }
  }
  var nd = N[i].nodal;
  if (w > 0.0) { nd.z = s / w; nd.w = 0.25 * w; } else { nd.z = 0.0; nd.w = 0.0; }
  N[i].nodal = nd;
}
"#;

const ELEMENT: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> N: array<Node>;
@group(0) @binding(2) var<storage, read_write> E: array<Elem>;
@group(0) @binding(5) var<storage, read_write> S: Scalars;
fn flow(x: f32) -> f32 { return P.b.z + P.b.w * pow(max(x, 0.0) + 1e-30, P.c.x); }
fn slope(x: f32) -> f32 { return P.b.w * P.c.x * pow(max(x, 0.0) + 1e-6, P.c.x - 1.0); }
// Stress and strain as normal (xx, yy, zz) and shear (xy, yz, xz) parts: vectors, not arrays,
// which some shader compilers (DX12's) cannot index in loops.
fn mises(n: vec3<f32>, s: vec3<f32>) -> f32 {
  let d = (n.x - n.y) * (n.x - n.y) + (n.y - n.z) * (n.y - n.z) + (n.z - n.x) * (n.z - n.x);
  return sqrt(0.5 * d + 3.0 * dot(s, s));
}
fn kill(e: u32) {
  E[e].f0 = vec4(0.0); E[e].f1 = vec4(0.0); E[e].f2 = vec4(0.0); E[e].f3 = vec4(0.0);
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let e = id.x;
  if (e >= P.n.y) { return; }
  var st = E[e].state;
  if (st.w < 0.5) { kill(e); return; }
  let t = E[e].tet;
  let j = E[e].sb.z;
  let vol = E[e].inv0.w;
  // The current smallest height decides this element's stable step.
  let p0 = N[t.x].x0.xyz + N[t.x].u.xyz; let p1 = N[t.y].x0.xyz + N[t.y].u.xyz;
  let p2 = N[t.z].x0.xyz + N[t.z].u.xyz; let p3 = N[t.w].x0.xyz + N[t.w].u.xyz;
  let a0 = 0.5 * length(cross(p2 - p1, p3 - p1));
  let a1 = 0.5 * length(cross(p2 - p0, p3 - p0));
  let a2 = 0.5 * length(cross(p1 - p0, p3 - p0));
  let a3 = 0.5 * length(cross(p1 - p0, p2 - p0));
  let biggest = max(max(a0, a1), max(a2, a3));
  let height = 3.0 * j * vol / max(biggest, 1e-30);
  let step = 0.8 * height / E[e].inv2.w;
  if (j <= 0.0 || step < P.d.w) {
    // Crushed or turned inside out: its stored energy leaves with it.
    var en = E[e].en;
    let r = kahan(en.zw, E[e].misc.x);
    en = vec4(en.xy, r);
    E[e].en = en;
    E[e].misc.x = 0.0;
    st.w = 0.0;
    E[e].state = st;
    kill(e);
    atomicAdd(&S.broken, 1u);
    atomicAdd(&S.eroded, 1u);
    return;
  }
  var scale = 1.0;
  if (P.m.z != 0u) { scale = 1.0 + P.c.y * log(max(st.z / P.c.z, 1.0)); }
  let g = P.a.w; let k = P.a.z;
  let sn = E[e].sa.xyz;
  let ss = vec3(E[e].sa.w, E[e].sb.x, E[e].sb.y);
  var pn = E[e].pa.xyz;
  var ps = vec3(E[e].pa.w, E[e].pb.x, E[e].pb.y);
  let old_p = E[e].pb.z;
  let old_pn = pn; let old_ps = ps;
  let en_ = sn - pn; let es = ss - ps;
  let vol_strain = en_.x + en_.y + en_.z;
  let pr = k * vol_strain;
  let s_n = 2.0 * g * (en_ - vec3(vol_strain / 3.0));
  let s_s = g * es;
  let norm2 = dot(s_n, s_n) + 2.0 * dot(s_s, s_s);
  let q = sqrt(1.5 * norm2);
  let ca = P.b.x; let share = P.b.y;
  var tn = s_n; var ts = s_s;
  var new_p = old_p;
  if (q > share * scale * flow(old_p) - ca * pr) {
    // q - 3 G d = limit(p + d), bracketed Newton.
    var lo = 0.0; var hi = q / (3.0 * g); var d = 0.5 * hi;
    for (var it = 0; it < 40; it++) {
      let v = q - 3.0 * g * d - max(share * scale * flow(old_p + d) - ca * pr, 0.0);
      if (v > 0.0) { lo = d; } else { hi = d; }
      let sl = -3.0 * g - share * scale * slope(old_p + d);
      var nx = d - v / sl;
      if (!(nx > lo && nx < hi)) { nx = 0.5 * (lo + hi); }
      if (abs(nx - d) <= 1e-12 + 1e-6 * nx) { d = nx; break; }
      d = nx;
    }
    let theta = 1.0 - 3.0 * g * d / q;
    tn = s_n * theta; ts = s_s * theta;
    pn += 1.5 * s_n / q * d;
    ps += 3.0 * s_s / q * d;
    new_p = old_p + d;
  }
  tn += vec3(pr);
  let dp = new_p - old_p;
  // Shape-changing elastic energy; the volume part is kept at the corners.
  let psi = 0.5 * (dot(tn, sn - pn) + dot(ts, ss - ps)) - 0.5 * k * vol_strain * vol_strain;
  var dmg = st.x;
  var start = st.y;
  if (P.m.w != 0u && new_p >= P.d.x) {
    if (start == 0.0) { start = scale * flow(P.d.x); }
    let reach = P.d.y / max(start, 1.0);
    let opened = E[e].inv1.w * (new_p - P.d.x);
    dmg = clamp(opened / reach, dmg, 1.0);
  }
  let plastic = (dot(tn, pn - old_pn) + dot(ts, ps - old_ps)) * vol;
  let mean = (tn.x + tn.y + tn.z) / 3.0;
  let corner_p = k * (N[t.x].nodal.z + N[t.y].nodal.z + N[t.z].nodal.z + N[t.w].nodal.z) / 4.0;
  tn += vec3(corner_p - mean);
  // Forces in the turned frame from the reference gradients, then turned back.
  let i0 = E[e].inv0.xyz; let i1 = E[e].inv1.xyz; let i2 = E[e].inv2.xyz;
  let g0 = -(i0 + i1 + i2);
  let sigma = mat3x3<f32>(
    vec3(tn.x, ts.x, ts.z),
    vec3(ts.x, tn.y, ts.y),
    vec3(ts.z, ts.y, tn.z));
  let q4 = E[e].turn;
  let w = q4.x; let x = q4.y; let y = q4.z; let z = q4.w;
  let r = mat3x3<f32>(
    vec3(1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + w * z), 2.0 * (x * z - w * y)),
    vec3(2.0 * (x * y - w * z), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + w * x)),
    vec3(2.0 * (x * z + w * y), 2.0 * (y * z - w * x), 1.0 - 2.0 * (x * x + y * y)));
  // sigma is symmetric, so sigma * g is the row-wise product.
  E[e].f0 = vec4(r * (-vol * (sigma * g0)), 0.0);
  E[e].f1 = vec4(r * (-vol * (sigma * i0)), 0.0);
  E[e].f2 = vec4(r * (-vol * (sigma * i1)), 0.0);
  E[e].f3 = vec4(r * (-vol * (sigma * i2)), 0.0);
  E[e].ta = vec4(tn, ts.x);
  E[e].tb = vec4(ts.y, ts.z, 0.0, 0.0);
  E[e].pa = vec4(pn, ps.x);
  E[e].pb = vec4(ps.y, ps.z, new_p, 0.0);
  var en = E[e].en;
  en = vec4(kahan(en.xy, plastic), en.zw);
  let elastic = psi * vol;
  if (dmg < 1.0) {
    E[e].misc = vec4(elastic, step, 0.0, 0.0);
    st = vec4(dmg, start, dp / S.dt, 1.0);
    atomicMin(&S.stable, bitcast<u32>(step));
    atomicMax(&S.vm, bitcast<u32>(mises(tn, ts)));
  } else {
    // Broken through: what it still held is spent in the break.
    en = vec4(en.xy, kahan(en.zw, elastic));
    E[e].misc = vec4(0.0, step, 0.0, 0.0);
    st = vec4(dmg, start, dp / S.dt, 0.0);
    kill(e);
    atomicAdd(&S.broken, 1u);
  }
  E[e].en = en;
  E[e].state = st;
}
"#;

const GATHER: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> N: array<Node>;
@group(0) @binding(2) var<storage, read_write> E: array<Elem>;
@group(0) @binding(3) var<storage, read> O: array<u32>;
@group(0) @binding(4) var<storage, read> A: array<u32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x;
  if (i >= P.n.x) { return; }
  var f = vec3<f32>(0.0);
  for (var k = O[i]; k < O[i + 1u]; k++) {
    let e = A[k] >> 2u;
    switch (A[k] & 3u) {
      case 0u: { f += E[e].f0.xyz; }
      case 1u: { f += E[e].f1.xyz; }
      case 2u: { f += E[e].f2.xyz; }
      default: { f += E[e].f3.xyz; }
    }
  }
  N[i].f_old = N[i].f;
  N[i].f = vec4(f, 0.0);
  N[i].c_old = N[i].c;
  N[i].c = vec4(0.0);
}
"#;

const CONTACTS: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> N: array<Node>;
@group(0) @binding(5) var<storage, read_write> S: Scalars;
@group(0) @binding(6) var<storage, read_write> B: array<Body>;
@group(0) @binding(7) var<storage, read_write> Q: array<vec4<f32>>;
@group(0) @binding(9) var<storage, read> F: array<u32>;
var<workgroup> W: array<vec4<f32>, 256>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) l: u32,
        @builtin(workgroup_id) g: vec3<u32>) {
  let s = id.x;
  for (var b = 0u; b < 4u; b++) { W[l * 4u + b] = vec4(0.0); }
  if (s < P.n.z) {
    let i = F[s];
    let x = N[i].x0.xyz + N[i].u.xyz;
    let v = N[i].v.xyz;
    let k = N[i].hv.w;
    let m = N[i].x0.w;
    var total = vec3<f32>(0.0);
    // A fixed count, so every shader compiler can unroll it; unused bodies give nothing.
    for (var b = 0u; b < 4u; b++) {
      var fc = vec3<f32>(0.0);
      if (b < P.n.w) {
        let pt = B[b].point.xyz + B[b].moved.xyz;
        var gap = 0.0; var n = vec3<f32>(0.0);
        if (B[b].point.w < 0.5) {
          n = B[b].dir.xyz; gap = dot(x - pt, n);
        } else {
          let d = x - pt; let ax = B[b].dir.xyz;
          let r = d - dot(d, ax) * ax;
          let len = max(length(r), 1e-30);
          gap = len - B[b].dir.w; n = r / len;
        }
        if (gap < 0.0) {
          let rel = v - B[b].vel.xyz;
          let vn = dot(rel, n);
          let damping = 0.2 * sqrt(k * m);
          let fn_ = max(-k * gap - damping * vn, 0.0);
          let vt = rel - vn * n;
          let st = length(vt);
          var ft = vec3<f32>(0.0);
          if (st > 1e-12) {
            let limit = B[b].force.w * fn_;
            let soft = min(m * st / S.dt, limit);
            ft = -soft * vt / st;
          }
          fc = fn_ * n + ft;
        }
      }
      total += fc;
      W[l * 4u + b] = vec4(fc, 0.0);
    }
    N[i].c = vec4(total, 0.0);
  }
  workgroupBarrier();
  if (l == 0u && g.x < P.m.x) {
    for (var b = 0u; b < 4u; b++) {
      var sum = vec4<f32>(0.0);
      for (var t = 0u; t < 64u; t++) { sum += W[t * 4u + b]; }
      Q[g.x * 4u + b] = sum;
    }
  }
}
"#;

const FINISH: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(5) var<storage, read_write> S: Scalars;
@group(0) @binding(6) var<storage, read_write> B: array<Body>;
@group(0) @binding(7) var<storage, read_write> Q: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main() {
  let stable = bitcast<f32>(atomicLoad(&S.stable));
  let next = min(P.d.z, stable);
  let h = 0.5 * (S.dt + next);
  S.next = next; S.h = h;
  for (var b = 0u; b < P.n.w; b++) {
    var f = vec3<f32>(0.0);
    for (var gi = 0u; gi < P.m.x; gi++) { f += Q[gi * 4u + b].xyz; }
    let fr = B[b].force.w;
    B[b].force = vec4(-f, fr);
    let m = B[b].vel.w;
    if (m > 0.0) {
      B[b].vel = vec4(B[b].vel.xyz + h * (-f) / m, m);
    }
  }
}
"#;

const VELOCITY: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> N: array<Node>;
@group(0) @binding(5) var<storage, read_write> S: Scalars;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x;
  if (i >= P.n.x) { return; }
  let du = N[i].du.xyz;
  let f = N[i].f.xyz; let c = N[i].c.xyz;
  var w = N[i].work;
  w = vec4(kahan(w.xy, -0.5 * dot(N[i].f_old.xyz + f, du)), kahan(w.zw, 0.5 * dot(N[i].c_old.xyz + c, du)));
  N[i].work = w;
  let m = N[i].x0.w;
  let g = P.e.xyz;
  var nd = N[i].nodal;
  var ext = kahan(nd.xy, m * dot(g, du));
  let h = S.h;
  var v = N[i].v;
  if (v.w > 0.5) {
    // Held speeds grow over the ramp time, from the time this step began.
    var fac = 1.0;
    if (P.r.x > 0.0) { fac = min(((S.time - S.time_c) - S.dt) / P.r.x, 1.0); }
    let aim = N[i].hv.xyz * fac;
    let need = m * (aim - v.xyz) / h - f - c - m * g;
    ext = kahan(ext, 0.5 * dot(need + N[i].need.xyz, du));
    N[i].need = vec4(need, 0.0);
    v = vec4(aim, 1.0);
  } else {
    let mm = max(m, 1e-30);
    v = vec4(v.xyz + h * ((f + c) / mm + g), 0.0);
  }
  N[i].v = v;
  N[i].nodal = vec4(ext, nd.zw);
  atomicMax(&S.vmax, bitcast<u32>(dot(v.xyz, v.xyz)));
}
"#;

// Force the watched points need along the watched axis, and their mean movement.
const WATCH: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> N: array<Node>;
@group(0) @binding(5) var<storage, read_write> S: Scalars;
@group(0) @binding(10) var<storage, read> X: array<u32>;
var<workgroup> W: array<vec2<f32>, 64>;
@compute @workgroup_size(64)
fn main(@builtin(local_invocation_index) l: u32) {
  let a = u32(P.r.y);
  let count = u32(P.r.z);
  var s = vec2<f32>(0.0);
  for (var k = l; k < count; k += 64u) {
    let i = X[k];
    let fc = N[i].f.xyz + N[i].c.xyz;
    var fa = fc.x; var ua = N[i].u.x;
    if (a == 1u) { fa = fc.y; ua = N[i].u.y; }
    if (a == 2u) { fa = fc.z; ua = N[i].u.z; }
    s += vec2(-fa, ua);
  }
  W[l] = s;
  workgroupBarrier();
  if (l == 0u) {
    var t = vec2<f32>(0.0);
    for (var q = 0u; q < 64u; q++) { t += W[q]; }
    S.watch_f = t.x;
    S.watch_u = t.y / max(f32(count), 1.0);
  }
}
"#;

// Movement energy and the volume part of the stored energy, per workgroup of points.
const ENERGY_N: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> N: array<Node>;
@group(0) @binding(11) var<storage, read_write> QN: array<vec4<f32>>;
var<workgroup> W: array<vec2<f32>, 64>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) l: u32,
        @builtin(workgroup_id) g: vec3<u32>) {
  var c = vec2<f32>(0.0);
  if (id.x < P.n.x) {
    let i = id.x;
    let v = N[i].v.xyz;
    let nd = N[i].nodal;
    c = vec2(0.5 * N[i].x0.w * dot(v, v), 0.5 * P.a.z * nd.z * nd.z * nd.w);
  }
  W[l] = c;
  workgroupBarrier();
  if (l == 0u && g.x < P.k.x) {
    var s = vec2<f32>(0.0);
    for (var q = 0u; q < 64u; q++) { s += W[q]; }
    QN[g.x] = vec4(s, 0.0, 0.0);
  }
}
"#;

// Stored shape-changing energy and plastic work so far, per workgroup of elements.
const ENERGY_E: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(2) var<storage, read_write> E: array<Elem>;
@group(0) @binding(12) var<storage, read_write> QE: array<vec4<f32>>;
var<workgroup> W: array<vec2<f32>, 64>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) l: u32,
        @builtin(workgroup_id) g: vec3<u32>) {
  var c = vec2<f32>(0.0);
  if (id.x < P.n.y) {
    let e = id.x;
    c = vec2(E[e].misc.x, E[e].en.x - E[e].en.y);
  }
  W[l] = c;
  workgroupBarrier();
  if (l == 0u && g.x < P.k.y) {
    var s = vec2<f32>(0.0);
    for (var q = 0u; q < 64u; q++) { s += W[q]; }
    QE[g.x] = vec4(s, 0.0, 0.0);
  }
}
"#;

const LOG: &str = r#"
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(5) var<storage, read_write> S: Scalars;
@group(0) @binding(6) var<storage, read_write> B: array<Body>;
@group(0) @binding(8) var<storage, read_write> L: array<f32>;
@group(0) @binding(11) var<storage, read_write> QN: array<vec4<f32>>;
@group(0) @binding(12) var<storage, read_write> QE: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main() {
  S.dt = S.next;
  let fastest = sqrt(bitcast<f32>(atomicLoad(&S.vmax)));
  if (fastest > 0.1 * P.e.w) { S.blew = 1u; }
  let o = S.line * P.m.y;
  L[o] = S.time; L[o + 1u] = S.time_c; L[o + 2u] = S.dt;
  L[o + 3u] = f32(atomicLoad(&S.broken));
  L[o + 4u] = bitcast<f32>(atomicLoad(&S.vm));
  L[o + 5u] = f32(S.blew);
  L[o + 6u] = S.watch_f;
  L[o + 7u] = S.watch_u;
  var kin = 0.0; var vol = 0.0; var el = 0.0; var pl = 0.0;
  if (P.r.w > 0.5) {
    for (var q = 0u; q < P.k.x; q++) { kin += QN[q].x; vol += QN[q].y; }
    for (var q = 0u; q < P.k.y; q++) { el += QE[q].x; pl += QE[q].y; }
  }
  L[o + 8u] = kin; L[o + 9u] = el + vol; L[o + 10u] = pl;
  for (var b = 0u; b < P.n.w; b++) {
    let q = o + 11u + 9u * b;
    L[q] = B[b].force.x; L[q + 1u] = B[b].force.y; L[q + 2u] = B[b].force.z;
    let mv = B[b].moved.xyz - B[b].moved_c.xyz;
    L[q + 3u] = mv.x; L[q + 4u] = mv.y; L[q + 5u] = mv.z;
    L[q + 6u] = B[b].vel.x; L[q + 7u] = B[b].vel.y; L[q + 8u] = B[b].vel.z;
  }
  S.line = S.line + 1u;
}
"#;

/// Buffers and programs for one engine on the card.
pub struct GpuExplicit {
    nodes: Buffer,
    elems: Buffer,
    scalars: Buffer,
    bodies: Buffer,
    log: Buffer,
    line_len: usize,
    steps: Vec<(wgpu::ComputePipeline, wgpu::BindGroup, [u32; 3])>,
    n_bodies: usize,
}

fn v4(a: [f64; 3], w: f64) -> [f32; 4] {
    [a[0] as f32, a[1] as f32, a[2] as f32, w as f32]
}

impl GpuExplicit {
    /// Puts the engine's state on the card.
    pub fn new(gpu: &GpuContext, x: &Explicit) -> Result<Self, GpuError> {
        let n = x.x0.len();
        let ne = x.tets.len();
        let nb = x.rigid.len();
        if nb > MAX_BODIES {
            return Err(GpuError::Device(format!(
                "at most {MAX_BODIES} rigid bodies on the graphics card"
            )));
        }
        let law = &x.stuff.law;
        let bulk = law.e / (3.0 * (1.0 - 2.0 * law.nu));
        let shear = law.e / (2.0 * (1.0 + law.nu));
        let cone_a = 3.0 * (law.ratio - 1.0) / (law.ratio + 1.0);
        let share = 2.0 * law.ratio / (law.ratio + 1.0);
        let (rate_c, rate_ref) = x.stuff.rate.unwrap_or((0.0, 1.0));
        let (fr_start, fr_energy) = x.stuff.fracture.map_or((0.0, 0.0), |f| (f.start, f.energy));
        let ns = x.surface_nodes().len();
        let surface_groups = ns.div_ceil(64).max(1) as u32;
        let line_len = 11 + 9 * nb;
        let slowest = x
            .wave_speeds()
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min);
        let pf = |v: [f64; 4]| v.map(|x| x as f32);
        let params: Vec<[f32; 4]> = vec![
            pf([law.e, law.nu, bulk, shear]),
            pf([cone_a, share, law.flow.a, law.flow.b]),
            pf([law.flow.n, rate_c, rate_ref, x.stuff.density]),
            pf([fr_start, fr_energy, x.dt0, 0.25 * x.dt0]),
            v4(x.gravity, slowest),
        ];
        let mut raw: Vec<u32> = params.iter().flatten().map(|f| f.to_bits()).collect();
        raw.extend([n as u32, ne as u32, ns as u32, nb as u32]);
        raw.extend([
            surface_groups,
            line_len as u32,
            x.stuff.rate.is_some() as u32,
            x.stuff.fracture.is_some() as u32,
        ]);
        let (watch_axis, watch_list) = match &x.watch {
            Some((nodes, axis)) => (*axis, nodes.iter().map(|&i| i as u32).collect()),
            None => (0, vec![]),
        };
        raw.extend(
            [
                x.ramp.unwrap_or(0.0) as f32,
                watch_axis as f32,
                watch_list.len() as f32,
                x.log_energy as u8 as f32,
            ]
            .map(f32::to_bits),
        );
        let node_groups = n.div_ceil(64) as u32;
        let elem_groups = ne.div_ceil(64) as u32;
        raw.extend([node_groups, elem_groups, 0, 0]);
        let params = gpu.uniform(&raw);

        // Nodes.
        let held: std::collections::HashMap<usize, [f64; 3]> = x.held.iter().copied().collect();
        let stiffness = x.surface_stiffness();
        let mut node = vec![[0.0f32; 4]; n * NODE_VEC4];
        for i in 0..n {
            let o = i * NODE_VEC4;
            node[o] = v4(x.x0[i], x.mass[i]);
            node[o + 1] = v4(x.u[i], 0.0);
            let hv = held.get(&i);
            node[o + 2] = v4(x.v[i], hv.is_some() as u8 as f64);
            node[o + 4] = v4(x.force_now()[i], 0.0);
            node[o + 6] = v4(x.contact_now()[i], 0.0);
            node[o + 8] = v4(hv.copied().unwrap_or([0.0; 3]), 0.0);
        }
        for (s, &i) in x.surface_nodes().iter().enumerate() {
            node[i * NODE_VEC4 + 8][3] = stiffness[s] as f32;
        }
        for (k, (i, _)) in x.held.iter().enumerate() {
            if let Some(need) = x.held_need_now().get(k) {
                node[i * NODE_VEC4 + 9] = v4(*need, 0.0);
            }
        }
        let nodes = gpu.zeroed((node.len() * 16) as u64)?;
        gpu.queue
            .write_buffer(&nodes, 0, bytemuck::cast_slice(&node));

        // Elements.
        let mut elem = vec![[0.0f32; 4]; ne * ELEM_VEC4];
        let (inverse, volume, size, speed) = x.element_constants();
        for e in 0..ne {
            let o = e * ELEM_VEC4;
            let t = x.tets[e];
            elem[o] = t.map(f32::from_bits);
            elem[o + 1] = v4(inverse[e][0], volume[e]);
            elem[o + 2] = v4(inverse[e][1], size[e]);
            elem[o + 3] = v4(inverse[e][2], speed[e]);
            let q = x.turn_now()[e];
            elem[o + 4] = q.map(|v| v as f32);
            let p = &x.points[e];
            elem[o + 7] =
                [p.plastic[0], p.plastic[1], p.plastic[2], p.plastic[3]].map(|v| v as f32);
            elem[o + 8] = [p.plastic[4], p.plastic[5], p.p, 0.0].map(|v| v as f32);
            let s = &x.stress[e];
            elem[o + 9] = [s[0], s[1], s[2], s[3]].map(|v| v as f32);
            elem[o + 10] = [s[4], s[5], 0.0, 0.0].map(|v| v as f32);
            let (rate, start, elastic) = x.element_state(e);
            elem[o + 11] = [x.damage[e], start, rate, x.alive[e] as u8 as f64].map(|v| v as f32);
            elem[o + 13] = [elastic as f32, 0.0, 0.0, 0.0];
        }
        let elems = gpu.zeroed((elem.len() * 16) as u64)?;
        gpu.queue
            .write_buffer(&elems, 0, bytemuck::cast_slice(&elem));

        // Elements around each node, as offsets and (element << 2 | corner).
        let (offsets, entries) = x.around_lists();
        let offsets = gpu.filled(&offsets);
        let entries = gpu.filled(&entries);
        let surface: Vec<u32> = x.surface_nodes().iter().map(|&i| i as u32).collect();
        let surface = gpu.filled(if surface.is_empty() {
            &[0u32][..]
        } else {
            &surface
        });

        // Scalars: dt, next, h, time, time error, line, blew, pad, then the counters.
        let mut sc = [0u32; 13];
        sc[0] = (x.dt as f32).to_bits();
        sc[3] = (x.time as f32).to_bits();
        sc[4] = ((x.time - (x.time as f32) as f64) as f32).to_bits();
        sc[11] = x.broken() as u32;
        let scalars = gpu.zeroed(96)?;
        gpu.queue
            .write_buffer(&scalars, 0, bytemuck::cast_slice(&sc));

        let mut body = vec![[0.0f32; 4]; MAX_BODIES * 6];
        for (b, r) in x.rigid.iter().enumerate() {
            let o = b * 6;
            match r.shape {
                Shape::Plane { point, normal } => {
                    body[o] = v4(point, 0.0);
                    body[o + 1] = v4(normal, 0.0);
                }
                Shape::Cylinder {
                    point,
                    axis,
                    radius,
                } => {
                    body[o] = v4(point, 1.0);
                    body[o + 1] = v4(axis, radius);
                }
            }
            body[o + 2] = v4(r.moved, 0.0);
            body[o + 4] = v4(r.velocity, r.mass.unwrap_or(0.0));
            body[o + 5] = v4(r.force, r.friction);
        }
        let bodies = gpu.zeroed((body.len() * 16) as u64)?;
        gpu.queue
            .write_buffer(&bodies, 0, bytemuck::cast_slice(&body));
        let partials = gpu.zeroed(surface_groups as u64 * MAX_BODIES as u64 * 16)?;
        let log = gpu.zeroed((BATCH * line_len * 4) as u64)?;
        let watched = gpu.filled(if watch_list.is_empty() {
            &[0u32][..]
        } else {
            &watch_list
        });
        let qn = gpu.zeroed(node_groups.max(1) as u64 * 16)?;
        let qe = gpu.zeroed(elem_groups.max(1) as u64 * 16)?;

        let one = [1, 1, 1];
        let per_node = gpu.groups(n as u32);
        let per_elem = gpu.groups(ne as u32);
        let per_surface = gpu.groups(ns.max(1) as u32);
        let make = |src: &str, size: [u32; 3], b: &[(u32, &Buffer)]| {
            let pl = gpu.pipeline(&shader(src));
            let bg = gpu.bind(&pl, b);
            (pl, bg, size)
        };
        let mut steps = vec![
            make(BEGIN, one, &[(0, &params), (5, &scalars), (6, &bodies)]),
            make(MOVE, per_node, &[(0, &params), (1, &nodes), (5, &scalars)]),
            make(KIN, per_elem, &[(0, &params), (1, &nodes), (2, &elems)]),
            make(
                NODAL,
                per_node,
                &[
                    (0, &params),
                    (1, &nodes),
                    (2, &elems),
                    (3, &offsets),
                    (4, &entries),
                ],
            ),
            make(
                ELEMENT,
                per_elem,
                &[(0, &params), (1, &nodes), (2, &elems), (5, &scalars)],
            ),
            make(
                GATHER,
                per_node,
                &[
                    (0, &params),
                    (1, &nodes),
                    (2, &elems),
                    (3, &offsets),
                    (4, &entries),
                ],
            ),
            make(
                CONTACTS,
                per_surface,
                &[
                    (0, &params),
                    (1, &nodes),
                    (5, &scalars),
                    (6, &bodies),
                    (7, &partials),
                    (9, &surface),
                ],
            ),
            make(
                FINISH,
                one,
                &[(0, &params), (5, &scalars), (6, &bodies), (7, &partials)],
            ),
            make(
                VELOCITY,
                per_node,
                &[(0, &params), (1, &nodes), (5, &scalars)],
            ),
        ];
        if x.watch.is_some() {
            let b = [(0, &params), (1, &nodes), (5, &scalars), (10, &watched)];
            steps.push(make(WATCH, one, &b));
        }
        if x.log_energy {
            steps.push(make(
                ENERGY_N,
                per_node,
                &[(0, &params), (1, &nodes), (11, &qn)],
            ));
            steps.push(make(
                ENERGY_E,
                per_elem,
                &[(0, &params), (2, &elems), (12, &qe)],
            ));
        }
        steps.push(make(
            LOG,
            one,
            &[
                (0, &params),
                (5, &scalars),
                (6, &bodies),
                (8, &log),
                (11, &qn),
                (12, &qe),
            ],
        ));
        gpu.check()?;
        Ok(Self {
            nodes,
            elems,
            scalars,
            bodies,
            log,
            line_len,
            steps,
            n_bodies: nb,
        })
    }

    /// Runs `count` steps and returns their log lines.
    fn batch(&self, gpu: &GpuContext, count: usize) -> Result<Vec<f32>, GpuError> {
        // The log starts again at line 0.
        gpu.queue
            .write_buffer(&self.scalars, 20, bytemuck::cast_slice(&[0u32]));
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            for _ in 0..count {
                for (pl, bg, size) in &self.steps {
                    pass.set_pipeline(pl);
                    pass.set_bind_group(0, bg, &[]);
                    pass.dispatch_workgroups(size[0], size[1], size[2]);
                }
            }
        }
        gpu.queue.submit([enc.finish()]);
        let all = gpu.read::<f32>(&self.log)?;
        Ok(all[..count * self.line_len].to_vec())
    }
}

impl Explicit {
    /// As `run`, on the graphics card. Falls back to nothing: the caller decides what to do
    /// with an error (the processor engine is untouched until the end of a run).
    pub fn run_on(
        &mut self,
        gpu: &GpuContext,
        limit: f64,
        cancel: &AtomicBool,
        each: impl FnMut(&Explicit) -> bool,
    ) -> Result<bool, GpuError> {
        self.run_on_snapping(gpu, limit, cancel, each, |_, _| {})
    }

    /// As `run_on`; after every batch the card finishes, `snap` sees the run with a way to read
    /// the movement of every point (and, once something has broken, which elements are left)
    /// at that moment. Reading costs a copy from the card, so `snap` reads only when it keeps a
    /// snapshot.
    pub fn run_on_snapping(
        &mut self,
        gpu: &GpuContext,
        limit: f64,
        cancel: &AtomicBool,
        mut each: impl FnMut(&Explicit) -> bool,
        mut snap: impl FnMut(&Explicit, &dyn Fn() -> Result<Snapshot, String>),
    ) -> Result<bool, GpuError> {
        let g = GpuExplicit::new(gpu, self)?;
        let (n, ne) = (self.x0.len(), self.tets.len());
        let read = |broken: bool| -> Result<Snapshot, String> {
            let node: Vec<[f32; 4]> = gpu.read(&g.nodes).map_err(|e| e.to_string())?;
            let u = (0..n)
                .map(|i| {
                    let v = node[i * NODE_VEC4 + 1];
                    [v[0] as f64, v[1] as f64, v[2] as f64]
                })
                .collect();
            let alive = if broken {
                let elem: Vec<[f32; 4]> = gpu.read(&g.elems).map_err(|e| e.to_string())?;
                Some((0..ne).map(|e| elem[e * ELEM_VEC4 + 11][3] > 0.5).collect())
            } else {
                None
            };
            Ok(Snapshot { u, alive })
        };
        let start = self.energy;
        let mut finished = true;
        'outer: while self.time < limit {
            if cancel.load(Ordering::Relaxed) {
                finished = false;
                break;
            }
            let lines = g.batch(gpu, BATCH)?;
            for line in lines.chunks_exact(g.line_len) {
                self.time = line[0] as f64 - line[1] as f64;
                self.dt = line[2] as f64;
                self.gpu_broken = Some(line[3] as usize);
                self.peak_stress = line[4] as f64;
                if self.watch.is_some() {
                    self.watched = (line[6] as f64, line[7] as f64);
                }
                if self.log_energy {
                    self.energy.kinetic = line[8] as f64;
                    self.energy.elastic = line[9] as f64;
                    self.energy.plastic = start.plastic + line[10] as f64;
                }
                for b in 0..g.n_bodies {
                    let q = &line[11 + 9 * b..20 + 9 * b];
                    let r = &mut self.rigid[b];
                    r.force = [q[0], q[1], q[2]].map(|v| v as f64);
                    r.moved = [q[3], q[4], q[5]].map(|v| v as f64);
                    r.velocity = [q[6], q[7], q[8]].map(|v| v as f64);
                }
                if line[5] > 0.5 {
                    self.blew_up = true;
                    break 'outer;
                }
                if each(self) || self.time >= limit {
                    break 'outer;
                }
            }
            // The card's state is that of the batch's last line, which `self` now holds.
            let broken = self.broken() > 0;
            snap(self, &|| read(broken));
        }
        self.download(gpu, &g, start)?;
        Ok(finished)
    }

    /// Copies the card's state back, so the run reads as if the processor had made it.
    fn download(
        &mut self,
        gpu: &GpuContext,
        g: &GpuExplicit,
        start: super::explicit::Energy,
    ) -> Result<(), GpuError> {
        let node: Vec<[f32; 4]> = gpu.read(&g.nodes)?;
        let elem: Vec<[f32; 4]> = gpu.read(&g.elems)?;
        let sc: Vec<u32> = gpu.read(&g.scalars)?;
        let body: Vec<[f32; 4]> = gpu.read(&g.bodies)?;
        let d3 = |v: [f32; 4]| [v[0] as f64, v[1] as f64, v[2] as f64];
        let n = self.x0.len();
        let (mut internal, mut contact, mut external, mut volume_energy) = (0.0, 0.0, 0.0, 0.0);
        let bulk = self.stuff.law.e / (3.0 * (1.0 - 2.0 * self.stuff.law.nu));
        let mut force = vec![[0.0; 3]; n];
        let mut contact_force = vec![[0.0; 3]; n];
        for i in 0..n {
            let o = i * NODE_VEC4;
            self.u[i] = d3(node[o + 1]);
            self.v[i] = d3(node[o + 2]);
            force[i] = d3(node[o + 4]);
            contact_force[i] = d3(node[o + 6]);
            let w = node[o + 10];
            internal += w[0] as f64 - w[1] as f64;
            contact += w[2] as f64 - w[3] as f64;
            let nd = node[o + 11];
            external += nd[0] as f64 - nd[1] as f64;
            volume_energy += 0.5 * bulk * (nd[2] as f64).powi(2) * nd[3] as f64;
        }
        self.set_forces(force, contact_force);
        let need: Vec<[f64; 3]> = self
            .held
            .iter()
            .map(|(i, _)| d3(node[i * NODE_VEC4 + 9]))
            .collect();
        self.set_held_need(need);
        let ne = self.tets.len();
        let (mut plastic, mut damage, mut elastic) = (0.0, 0.0, 0.0);
        let mut turn = vec![[1.0, 0.0, 0.0, 0.0]; ne];
        let mut state = vec![(0.0, 0.0, 0.0); ne];
        for e in 0..ne {
            let o = e * ELEM_VEC4;
            turn[e] = elem[o + 4].map(|v| v as f64);
            let (pa, pb) = (elem[o + 7], elem[o + 8]);
            self.points[e].plastic = [pa[0], pa[1], pa[2], pa[3], pb[0], pb[1]].map(|v| v as f64);
            self.points[e].p = pb[2] as f64;
            let (ta, tb) = (elem[o + 9], elem[o + 10]);
            self.stress[e] = [ta[0], ta[1], ta[2], ta[3], tb[0], tb[1]].map(|v| v as f64);
            let st = elem[o + 11];
            self.damage[e] = st[0] as f64;
            self.alive[e] = st[3] > 0.5;
            let en = elem[o + 12];
            plastic += en[0] as f64 - en[1] as f64;
            damage += en[2] as f64 - en[3] as f64;
            let el = elem[o + 13][0] as f64;
            elastic += el;
            state[e] = (st[2] as f64, st[1] as f64, el);
        }
        self.set_element_state(turn, state);
        self.eroded += sc[12] as usize;
        self.gpu_broken = None;
        for (b, r) in self.rigid.iter_mut().enumerate() {
            let o = b * 6;
            r.moved = [0, 1, 2].map(|k| body[o + 2][k] as f64 - body[o + 3][k] as f64);
            r.velocity = d3(body[o + 4]);
            r.force = d3(body[o + 5]);
        }
        let e = &mut self.energy;
        e.internal = start.internal + internal;
        e.contact = start.contact + contact;
        e.external = start.external + external;
        e.plastic = start.plastic + plastic;
        e.damage = start.damage + damage;
        e.elastic = elastic + volume_energy;
        self.energy.kinetic = self.kinetic();
        self.energy.rigid = self
            .rigid
            .iter()
            .filter_map(|r| {
                r.mass
                    .map(|m| 0.5 * m * r.velocity.iter().map(|v| v * v).sum::<f64>())
            })
            .sum();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::explicit::tests::{block, steel};
    use super::super::explicit::{Fracture, Rigid};
    use super::*;
    use crate::tet::mesh::fill;
    use std::sync::Arc;

    fn gpu() -> Arc<GpuContext> {
        Arc::new(GpuContext::new().unwrap())
    }
    fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    #[test]
    fn spinning_part_carries_no_stress_on_the_card() {
        let m = block([0.1, 0.05, 0.05], 0.0125);
        let mut x = Explicit::new(&m, steel(0.3, 250e6));
        let c = [0.05, 0.025, 0.025];
        for i in 0..x.x0.len() {
            let d = sub(x.x0[i], c);
            x.v[i] = [-100.0 * d[1], 100.0 * d[0], 0.0];
        }
        x.energy.kinetic = x.kinetic();
        let begin = x.energy;
        x.run_on(&gpu(), 0.005, &AtomicBool::new(false), |_| false)
            .unwrap();
        assert!(
            !x.blew_up && x.time >= 0.005 - x.dt0,
            "stopped at {}",
            x.time
        );
        assert_eq!(x.broken(), 0);
        let top = x
            .stress
            .iter()
            .map(super::super::explicit::von_mises)
            .fold(0.0, f64::max);
        assert!(top < 3e6, "{top}");
        for i in 0..x.x0.len() {
            let (a, b) = (sub(x.x0[i], c), sub(x.position(i), c));
            let (ra, rb) = (a[0].hypot(a[1]), b[0].hypot(b[1]));
            assert!((rb - ra).abs() < 1e-3 * 0.06, "radius {ra} became {rb}");
        }
        assert!(x.energy.unexplained(&begin) < 0.01, "{:?}", x.energy);
    }

    fn wall() -> Rigid {
        Rigid {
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
        }
    }

    /// The card and the processor give the same contact time, rebound and force.
    #[test]
    fn bar_hitting_a_wall_matches_the_processor() {
        let (l, w) = (0.2, 0.02);
        let m = block([l, w, w], 0.005);
        let c = (200e9f64 / 7800.0).sqrt();
        let go = |on_card: bool| {
            let mut x = Explicit::new(&m, steel(0.0, 1e12));
            x.rigid.push(wall());
            x.set_velocity([-1.0, 0.0, 0.0]);
            let begin = x.energy;
            let (mut first, mut last, mut peak) = (None, 0.0, 0.0f64);
            let check = |x: &Explicit| {
                let f = x.rigid[0].force[0].abs();
                if f > 0.0 {
                    first.get_or_insert(x.time);
                    last = x.time;
                }
                peak = peak.max(f);
                false
            };
            if on_card {
                x.run_on(&gpu(), 4.0 * l / c, &AtomicBool::new(false), check)
                    .unwrap();
            } else {
                x.run(4.0 * l / c, &AtomicBool::new(false), check);
            }
            let p: f64 =
                (0..x.x0.len()).map(|i| x.mass[i] * x.v[i][0]).sum::<f64>() / x.total_mass();
            (
                last - first.unwrap(),
                p,
                peak,
                x.energy.unexplained(&begin),
                x.blew_up,
                x.energy.contact / begin.kinetic,
            )
        };
        let cpu = go(false);
        let card = go(true);
        assert!(!card.4, "unstable");
        assert!((card.0 / (2.0 * l / c) - 1.0).abs() < 0.1, "{card:?}");
        assert!((card.0 / cpu.0 - 1.0).abs() < 0.02, "{card:?} {cpu:?}");
        assert!((card.1 - cpu.1).abs() < 0.01, "{card:?} {cpu:?}");
        assert!((card.2 / cpu.2 - 1.0).abs() < 0.05, "{card:?} {cpu:?}");
        assert!(card.3 < 0.03, "{card:?}");
        // Work done by the wall (its damping takes a little energy): same on both.
        eprintln!(
            "contact work share: card {:.5} processor {:.5}",
            card.5, cpu.5
        );
        assert!(
            (card.5 - cpu.5).abs() < 0.2 * cpu.5.abs() + 1e-4,
            "{card:?} {cpu:?}"
        );
    }

    #[test]
    fn slowly_pulled_bar_follows_the_flow_curve_on_the_card() {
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
        x.run_on(&gpu(), 0.002, &AtomicBool::new(false), |_| false)
            .unwrap();
        assert!(!x.blew_up, "unstable");
        assert_eq!(x.broken(), 0);
        let stress = x.reaction(&right, 0) / (w * w);
        let p = x.points.iter().map(|p| p.p).sum::<f64>() / x.points.len() as f64;
        let want = flow.flow(p);
        assert!((stress / want - 1.0).abs() < 0.06, "{stress} {want} at {p}");
    }

    /// Breaking on the card: in the neck, with the energy balance kept.
    #[test]
    fn pulled_bar_breaks_in_its_neck_on_the_card() {
        let (l, w, g, h) = (0.06, 0.01, 0.006, 0.002);
        let boxed = |x: [f64; 3], lo: [f64; 3], hi: [f64; 3]| {
            (0..3)
                .map(|a| (x[a] - lo[a]).min(hi[a] - x[a]))
                .fold(f64::INFINITY, f64::min)
        };
        let f = move |x: [f64; 3]| {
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
            energy: 2e5,
        });
        let make = || {
            let mut x = Explicit::new(&m, stuff.clone());
            for i in (0..x.x0.len()).filter(|i| x.x0[*i][0] < 1e-9) {
                x.held.push((i, [0.0; 3]));
            }
            for i in (0..x.x0.len()).filter(|i| x.x0[*i][0] > l - 1e-9) {
                x.held.push((i, [4.0, 0.0, 0.0]));
            }
            x
        };
        // Stops half a millisecond after breaking started: through the neck.
        let stop = || {
            let mut began = None;
            move |x: &Explicit| {
                if x.broken() > 20 {
                    began.get_or_insert(x.time);
                }
                began.is_some_and(|t| x.time > t + 5e-4)
            }
        };
        let mut x = make();
        let begin = x.energy;
        x.run_on(&gpu(), 0.01, &AtomicBool::new(false), stop())
            .unwrap();
        let mut cpu = make();
        cpu.run(0.01, &AtomicBool::new(false), stop());
        assert!(!x.blew_up);
        assert!(
            x.broken() > x.eroded + 150,
            "it must break through: {}",
            x.broken()
        );
        for e in (0..x.tets.len()).filter(|e| !x.alive[*e]) {
            let c = x.tets[e].iter().map(|i| x.x0[*i as usize][0]).sum::<f64>() / 4.0;
            // The pull starts with a jolt at the moving grip, which breaks a few elements
            // there (on the processor too); every other break is in the neck.
            let at_grip = c > l - 2.0 * h;
            assert!(
                at_grip || (c - l / 2.0).abs() < g / 2.0 + h,
                "broke outside the neck at {c}"
            );
        }
        // Breaking itself leaves part of the balance unexplained on both engines at this
        // moment (about 15 %); the card must not add to it.
        let (miss, cpu_miss) = (x.energy.unexplained(&begin), cpu.energy.unexplained(&begin));
        assert!(
            miss < cpu_miss + 0.05,
            "{miss} vs {cpu_miss}: {:?}",
            x.energy
        );
        let work = |x: &Explicit| x.energy.external;
        assert!(
            (work(&x) / work(&cpu) - 1.0).abs() < 0.02,
            "{:?} {:?}",
            x.energy,
            cpu.energy
        );
    }
}

#[cfg(test)]
mod grips {
    use super::super::explicit::tests::steel;
    use super::super::explicit::Fracture;
    use super::*;
    use crate::tet::mesh::fill;

    /// A pull to failure as the test runs it: the moving grip speeds up over a ramp, its force
    /// and movement are read every step, and so are the energies. Card and processor agree.
    #[test]
    fn ramped_pull_with_a_watched_grip_matches_the_processor() {
        let (l, w, g, h) = (0.06, 0.01, 0.006, 0.002);
        let boxed = |x: [f64; 3], lo: [f64; 3], hi: [f64; 3]| {
            (0..3)
                .map(|a| (x[a] - lo[a]).min(hi[a] - x[a]))
                .fold(f64::INFINITY, f64::min)
        };
        let f = move |x: [f64; 3]| {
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
        let run = |card: bool| {
            let mut stuff = steel(0.3, 250e6);
            stuff.fracture = Some(Fracture {
                start: 0.05,
                energy: 2e5,
            });
            let mut x = Explicit::new(&m, stuff);
            let right: Vec<usize> = (0..x.x0.len()).filter(|i| x.x0[*i][0] > l - 1e-9).collect();
            for i in (0..x.x0.len()).filter(|i| x.x0[*i][0] < 1e-9) {
                x.held.push((i, [0.0; 3]));
            }
            for i in &right {
                x.held.push((*i, [4.0, 0.0, 0.0]));
            }
            x.ramp = Some(5e-4);
            x.watch = Some((right, 0));
            x.log_energy = true;
            let (mut peak, mut at_peak, mut share) = (0.0f64, 0.0, 0.0f64);
            let check = |x: &Explicit| {
                let (f, moved) = x.watched;
                if f > peak {
                    peak = f;
                    at_peak = moved;
                }
                if x.broken() == 0 && x.time > 5e-4 {
                    let inner = x.energy.elastic + x.energy.plastic;
                    share = share.max(x.energy.kinetic / inner.max(1e-300));
                }
                x.broken() > 20 && f < 0.02 * peak
            };
            if card {
                let gpu = GpuContext::new().unwrap();
                x.run_on(&gpu, 0.01, &AtomicBool::new(false), check)
                    .unwrap();
            } else {
                x.run(0.01, &AtomicBool::new(false), check);
            }
            (peak, at_peak, share, x.time)
        };
        let cpu = run(false);
        let card = run(true);
        eprintln!(
            "processor {cpu:?}
card {card:?}"
        );
        assert!((card.0 / cpu.0 - 1.0).abs() < 0.02, "peak {card:?} {cpu:?}");
        assert!(
            (card.1 / cpu.1 - 1.0).abs() < 0.05,
            "movement {card:?} {cpu:?}"
        );
        assert!(
            (card.2 - cpu.2).abs() < 0.2 * cpu.2 + 1e-3,
            "kinetic share {card:?} {cpu:?}"
        );
        assert!(
            (card.3 / cpu.3 - 1.0).abs() < 0.1,
            "time to break {card:?} {cpu:?}"
        );
    }
}

#[cfg(test)]
mod compare {
    use super::super::explicit::tests::steel;
    use super::super::explicit::Fracture;
    use super::*;
    use crate::tet::mesh::fill;

    #[test]
    #[ignore]
    fn neck_states_side_by_side() {
        let (l, w, g, h) = (0.06, 0.01, 0.006, 0.002);
        let boxed = |x: [f64; 3], lo: [f64; 3], hi: [f64; 3]| {
            (0..3)
                .map(|a| (x[a] - lo[a]).min(hi[a] - x[a]))
                .fold(f64::INFINITY, f64::min)
        };
        let f = move |x: [f64; 3]| {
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
        let make = || {
            let mut stuff = steel(0.3, 250e6);
            stuff.fracture = Some(Fracture {
                start: 0.05,
                energy: 2e5,
            });
            let mut x = Explicit::new(&m, stuff);
            for i in (0..x.x0.len()).filter(|i| x.x0[*i][0] < 1e-9) {
                x.held.push((i, [0.0; 3]));
            }
            for i in (0..x.x0.len()).filter(|i| x.x0[*i][0] > l - 1e-9) {
                x.held.push((i, [4.0, 0.0, 0.0]));
            }
            x
        };
        let gpu = GpuContext::new().unwrap();
        for t in [0.0002, 0.0006, 0.002] {
            let mut a = make();
            let begin = a.energy;
            a.run(t, &AtomicBool::new(false), |_| false);
            let mut b = make();
            b.run_on(&gpu, t, &AtomicBool::new(false), |_| false)
                .unwrap();
            eprintln!("cpu {:.4} {:?}", a.energy.unexplained(&begin), a.energy);
            eprintln!("gpu {:.4} {:?}", b.energy.unexplained(&begin), b.energy);
            let top = |x: &Explicit| {
                (0..x.tets.len())
                    .map(|e| (x.points[e].p, e))
                    .fold((0.0, 0), |m, v| if v.0 > m.0 { v } else { m })
            };
            let du = (0..a.x0.len())
                .map(|i| {
                    (0..3)
                        .map(|k| (a.u[i][k] - b.u[i][k]).abs())
                        .fold(0.0, f64::max)
                })
                .fold(0.0, f64::max);
            let umax = a.u.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
            eprintln!(
                "t {t}: steps cpu dt {:.3e} gpu dt {:.3e}; top p cpu {:?} gpu {:?}; p1344 {:.5} vs {:.5}; max |du| {du:.3e} of {umax:.3e}; broken {} {}",
                a.dt, b.dt, top(&a), top(&b), a.points[1344].p, b.points[1344].p, a.broken(), b.broken()
            );
        }
    }
}

/// `cargo test --release bench_card -- --ignored --nocapture`: steps per second on the card
/// against the processor, on a Charpy-sized bar (TOPO_GPU picks the adapter).
#[cfg(test)]
mod bench {
    use super::super::explicit::tests::{block, steel};
    use super::*;

    #[test]
    #[ignore]
    fn bench_card() {
        let m = block([0.055, 0.01, 0.01], 0.001);
        let gpu = GpuContext::new().unwrap();
        let mut cpu = Explicit::new(&m, steel(0.3, 250e6));
        cpu.set_velocity([0.0, -5.0, 0.0]);
        let t = std::time::Instant::now();
        for _ in 0..300 {
            cpu.step();
        }
        let per_cpu = t.elapsed().as_secs_f64() / 300.0;
        let mut x = Explicit::new(&m, steel(0.3, 250e6));
        x.set_velocity([0.0, -5.0, 0.0]);
        // Warm up (pipelines), then time 3000 steps.
        x.run_on(&gpu, x.time + 10.0 * x.dt0, &AtomicBool::new(false), |_| {
            false
        })
        .unwrap();
        let mut steps = 0;
        let t = std::time::Instant::now();
        x.run_on(&gpu, 1.0, &AtomicBool::new(false), |_| {
            steps += 1;
            steps >= 3000
        })
        .unwrap();
        let per_gpu = t.elapsed().as_secs_f64() / steps as f64;
        eprintln!(
            "BENCH {} tets on {}: processor {:.3} ms/step ({} threads), card {:.3} ms/step, {:.1}x",
            x.tets.len(),
            gpu.adapter_name(),
            per_cpu * 1e3,
            rayon::current_num_threads(),
            per_gpu * 1e3,
            per_cpu / per_gpu
        );
    }
}

#[cfg(test)]
mod each_shader {
    use super::*;
    use crate::gpu::{AdapterKind, Choice};

    /// Every program compiles on Windows' software renderer, whose DX12 compiler is the
    /// strictest one in use.
    #[test]
    fn every_program_compiles_on_the_software_renderer() {
        let Ok(gpu) = GpuContext::with(&Choice::Kind(AdapterKind::Software)) else {
            return;
        };
        let mut bad = vec![];
        for (name, src) in [
            ("begin", BEGIN),
            ("move", MOVE),
            ("kin", KIN),
            ("nodal", NODAL),
            ("element", ELEMENT),
            ("gather", GATHER),
            ("contacts", CONTACTS),
            ("finish", FINISH),
            ("velocity", VELOCITY),
            ("log", LOG),
        ] {
            let _ = gpu.pipeline(&shader(src));
            if let Err(e) = gpu.check() {
                bad.push(format!(
                    "{name}: {}",
                    e.to_string().chars().take(300).collect::<String>()
                ));
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
    }
}
