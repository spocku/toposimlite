//! GPU programs. Vectors are one vec4 per node (w unused). All 32-bit; accuracy is
//! restored by the 64-bit correction loop in `mgcg.rs`.

const COMMON: &str = "
struct Dims { n: vec4<u32>, c: vec4<u32> }   // elements on this level, and on the next coarser
fn nodes(n: vec3<u32>) -> u32 { return (n.x + 1u) * (n.y + 1u) * (n.z + 1u); }
fn node_at(i: u32, n: vec3<u32>) -> vec3<u32> {
  let a = n.x + 1u; let b = n.y + 1u;
  return vec3(i % a, (i / a) % b, i / (a * b));
}
fn node_id(p: vec3<u32>, n: vec3<u32>) -> u32 { return p.x + (n.x + 1u) * (p.y + (n.y + 1u) * p.z); }
fn elem_id(p: vec3<u32>, n: vec3<u32>) -> u32 { return p.x + n.x * (p.y + n.y * p.z); }
fn corner(c: u32) -> vec3<u32> { return vec3(c & 1u, (c >> 1u) & 1u, c >> 2u); }
fn free(m: u32) -> vec3<f32> {
  return vec3(f32(1u - (m & 1u)), f32(1u - ((m >> 1u) & 1u)), f32(1u - ((m >> 2u) & 1u)));
}
";

const APPLY: &str = "
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> stiff: array<f32>;
@group(0) @binding(2) var<storage, read> mask: array<u32>;
@group(0) @binding(3) var<storage, read> x: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> y: array<vec4<f32>>;
//EXTRA
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let n = dims.n.xyz;
  if (id.x >= nodes(n)) { return; }
  let p = node_at(id.x, n);
  // Neighbours are read where they are used: a private array of them is slow on integrated
  // graphics, which keep it in memory rather than registers.
  var s = vec3<f32>(0.0);
  for (var c = 0u; c < 8u; c++) {
    let o = corner(c);
    if (any(p < o) || any(p - o >= n)) { continue; }
    let base = p - o;
    let e = elem_id(base, n);
    for (var m = 0u; m < 8u; m++) {
      let k = node_id(base + corner(m), n);
      s += block(e, c, m, x[k].xyz * free(mask[k]));
    }
  }
  s *= free(mask[id.x]);
  y[id.x] = vec4(b[id.x].xyz * free(mask[id.x]) - s, 0.0);
}
";

/// Fine-level `y = A x` (or `y = b - A x`), fully unrolled with the element matrix `ke`
/// (node pair, row, column) built in as constants.
pub fn apply_fine(ke: &[f32], residual: bool) -> String {
    use std::fmt::Write;
    let mut w = String::from(COMMON);
    w += "
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> stiff: array<f32>;
@group(0) @binding(2) var<storage, read> mask: array<u32>;
@group(0) @binding(3) var<storage, read> x: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> y: array<vec4<f32>>;
";
    if residual {
        w += "@group(0) @binding(6) var<storage, read> b: array<vec4<f32>>;
";
    }
    for (i, m) in ke.chunks(9).enumerate() {
        let col = |c: usize| format!("{:e}, {:e}, {:e}", m[c], m[3 + c], m[6 + c]);
        let (a, b, c) = (col(0), col(1), col(2));
        writeln!(w, "const K{i} = mat3x3<f32>({a}, {b}, {c});").unwrap();
    }
    w += "
fn at(q: vec3<u32>, n: vec3<u32>) -> vec3<f32> {          // q is offset by +1
  if (any(q < vec3(1u)) || any(q > n + vec3(1u))) { return vec3(0.0); }
  let m = node_id(q - vec3(1u), n);
  return x[m].xyz * free(mask[m]);
}
fn el(q: vec3<u32>, n: vec3<u32>) -> f32 {                // q is offset by +1
  if (any(q < vec3(1u)) || any(q > n)) { return 0.0; }
  return stiff[elem_id(q - vec3(1u), n)];
}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let n = dims.n.xyz;
  if (id.x >= nodes(n)) { return; }
  let p = node_at(id.x, n);
";
    for k in 0..27 {
        let (i, j, l) = (k % 3, k / 3 % 3, k / 9);
        writeln!(w, "let v{k} = at(p + vec3({i}u, {j}u, {l}u), n);").unwrap();
    }
    w += "var s = vec3<f32>(0.0);
";
    for c in 0..8usize {
        let o = [c & 1, c >> 1 & 1, c >> 2];
        write!(
            w,
            "s += el(p + vec3({}u, {}u, {}u), n) * (",
            1 - o[0],
            1 - o[1],
            1 - o[2]
        )
        .unwrap();
        for m in 0..8usize {
            let q = [0, 1, 2].map(|t| 1 - o[t] + (m >> t & 1));
            let near = q[0] + 3 * q[1] + 9 * q[2];
            let plus = if m > 0 { " + " } else { "" };
            write!(w, "{plus}K{} * v{near}", c * 8 + m).unwrap();
        }
        w += ");
";
    }
    w += "s *= free(mask[id.x]);
";
    w += if residual {
        "y[id.x] = vec4(b[id.x].xyz * free(mask[id.x]) - s, 0.0);
}"
    } else {
        "y[id.x] = vec4(s, 0.0);
}"
    };
    w
}

/// Coarse-level `y = b - A x` with one stored matrix per element.
pub fn residual_coarse() -> String {
    let extra = "
@group(0) @binding(6) var<storage, read> b: array<vec4<f32>>;
fn block(e: u32, c: u32, m: u32, v: vec3<f32>) -> vec3<f32> {
  let i = e * 576u + (c * 8u + m) * 9u;
  return vec3(stiff[i] * v.x + stiff[i + 1u] * v.y + stiff[i + 2u] * v.z,
              stiff[i + 3u] * v.x + stiff[i + 4u] * v.y + stiff[i + 5u] * v.z,
              stiff[i + 6u] * v.x + stiff[i + 7u] * v.y + stiff[i + 8u] * v.z);
}";
    format!("{COMMON}{}", APPLY.replace("//EXTRA", extra))
}

/// Inverse diagonal, scaled so every eigenvalue of `dinv * A` is at most 1.
/// Fine: exact diagonal times a proven bound. Coarse: sum of absolute row values.
pub fn diagonal(fine: bool) -> String {
    let (extra, term) = if fine {
        (
            "@group(0) @binding(4) var<storage, read> ke: array<mat3x3<f32>>;
             @group(0) @binding(5) var<uniform> bound: vec4<f32>;",
            "let k = ke[c * 9u]; s += stiff[e] * bound.x * vec3(k[0][0], k[1][1], k[2][2]);",
        )
    } else {
        (
            "",
            "for (var m = 0u; m < 8u; m++) { for (var q = 0u; q < 3u; q++) {
               let i = e * 576u + (c * 8u + m) * 9u;
               s += abs(vec3(stiff[i + q], stiff[i + 3u + q], stiff[i + 6u + q]));
             } }",
        )
    };
    format!(
        "{COMMON}
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> stiff: array<f32>;
@group(0) @binding(2) var<storage, read> mask: array<u32>;
@group(0) @binding(3) var<storage, read_write> dinv: array<vec4<f32>>;
{extra}
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
  let n = dims.n.xyz;
  if (id.x >= nodes(n)) {{ return; }}
  let p = node_at(id.x, n);
  var s = vec3<f32>(0.0);
  for (var c = 0u; c < 8u; c++) {{
    let o = corner(c);
    if (any(p < o) || any(p - o >= n)) {{ continue; }}
    let e = elem_id(p - o, n);
    {term}
  }}
  let ok = s > vec3(0.0);
  dinv[id.x] = vec4(select(vec3(0.0), 1.0 / max(s, vec3(1e-30)), ok) * free(mask[id.x]), 0.0);
}}"
    )
}

/// First coarse level: each matrix is a weighted sum of eight fixed child matrices.
/// One thread per stored number (576 per coarse element).
pub fn coarsen_fine() -> String {
    format!(
        "{COMMON}
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> fine: array<f32>;
@group(0) @binding(2) var<storage, read> child: array<f32>;
@group(0) @binding(3) var<storage, read_write> coarse: array<f32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
  let n = dims.n.xyz; let c = dims.c.xyz;
  let e = id.x / 576u; let i = id.x % 576u;
  if (e >= c.x * c.y * c.z) {{ return; }}
  let cp = vec3(e % c.x, (e / c.x) % c.y, e / (c.x * c.y));
  var s = 0.0;
  for (var k = 0u; k < 8u; k++) {{
    let q = 2u * cp + corner(k);
    if (all(q < n)) {{ s += fine[elem_id(q, n)] * child[k * 576u + i]; }}
  }}
  coarse[id.x] = s;
}}"
    )
}

/// Deeper levels: Galerkin product of the eight child matrices. One thread per 3 x 3 block
/// (64 per coarse element), so a workgroup shares one element's children in its cache.
pub fn coarsen_coarse() -> String {
    format!(
        "{COMMON}
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> fine: array<f32>;
@group(0) @binding(2) var<storage, read> weight: array<f32>;   // child, child node, coarse node
@group(0) @binding(3) var<storage, read_write> coarse: array<f32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
  let n = dims.n.xyz; let c = dims.c.xyz;
  let e = id.x / 64u; let ij = id.x % 64u;
  if (e >= c.x * c.y * c.z) {{ return; }}
  let i = ij / 8u; let j = ij % 8u;
  let cp = vec3(e % c.x, (e / c.x) % c.y, e / (c.x * c.y));
  var out: mat3x3<f32>;
  for (var k = 0u; k < 8u; k++) {{
    let q = 2u * cp + corner(k);
    if (any(q >= n)) {{ continue; }}
    let f = elem_id(q, n) * 576u;
    for (var a = 0u; a < 8u; a++) {{
      let wi = weight[k * 64u + a * 8u + i];
      if (wi == 0.0) {{ continue; }}
      for (var b = 0u; b < 8u; b++) {{
        let w = wi * weight[k * 64u + b * 8u + j];
        if (w == 0.0) {{ continue; }}
        let o = f + (a * 8u + b) * 9u;
        out[0] += w * vec3(fine[o], fine[o + 1u], fine[o + 2u]);
        out[1] += w * vec3(fine[o + 3u], fine[o + 4u], fine[o + 5u]);
        out[2] += w * vec3(fine[o + 6u], fine[o + 7u], fine[o + 8u]);
      }}
    }}
  }}
  let o = e * 576u + ij * 9u;
  for (var r = 0u; r < 3u; r++) {{
    coarse[o + 3u * r] = out[r].x; coarse[o + 3u * r + 1u] = out[r].y; coarse[o + 3u * r + 2u] = out[r].z;
  }}
}}"
    )
}

/// Chebyshev step. coef = (a, c, start, zero): d = a d + c dinv r; x += d.
pub fn chebyshev() -> String {
    "
@group(0) @binding(0) var<uniform> coef: vec4<f32>;
@group(0) @binding(1) var<storage, read> dinv: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> r: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> d: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> x: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  let i = id.x;
  if (i >= arrayLength(&x)) { return; }
  var v = coef.y * dinv[i] * r[i];
  if (coef.z == 0.0) { v += coef.x * d[i]; }
  d[i] = v;
  if (coef.w != 0.0) { x[i] = v; } else { x[i] += v; }
}"
    .into()
}

pub fn restrict() -> String {
    format!(
        "{COMMON}
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> r: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> mask: array<u32>;      // coarse
@group(0) @binding(3) var<storage, read_write> b: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
  let n = dims.n.xyz; let c = dims.c.xyz;
  if (id.x >= nodes(c)) {{ return; }}
  let p = 2u * node_at(id.x, c);
  var s = vec3<f32>(0.0);
  for (var k = 0u; k < 27u; k++) {{
    let o = vec3(k % 3u, (k / 3u) % 3u, k / 9u);
    let q = p + o;
    if (any(q < vec3(1u)) || any(q > n + vec3(1u))) {{ continue; }}
    let w = select(vec3(0.5), vec3(1.0), o == vec3(1u));
    s += w.x * w.y * w.z * r[node_id(q - vec3(1u), n)].xyz;
  }}
  b[id.x] = vec4(s * free(mask[id.x]), 0.0);
}}"
    )
}

pub fn prolong() -> String {
    format!(
        "{COMMON}
@group(0) @binding(0) var<uniform> dims: Dims;
@group(0) @binding(1) var<storage, read> xc: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> mask: array<u32>;      // fine
@group(0) @binding(3) var<storage, read_write> x: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {{
  let n = dims.n.xyz; let c = dims.c.xyz;
  if (id.x >= nodes(n)) {{ return; }}
  let p = node_at(id.x, n);
  let lo = p / 2u; let hi = (p + vec3(1u)) / 2u;
  var s = vec3<f32>(0.0);
  for (var k = 0u; k < 8u; k++) {{
    let q = select(lo, hi, corner(k) == vec3(1u));
    s += 0.125 * xc[node_id(q, c)].xyz;
  }}
  x[id.x] += vec4(s * free(mask[id.x]), 0.0);
}}"
    )
}

/// Sums one chunk of 64 nodes per workgroup.
pub fn dot_chunks() -> String {
    "
@group(0) @binding(0) var<storage, read> a: array<vec4<f32>>;
@group(0) @binding(1) var<storage, read> b: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> part: array<f32>;
var<workgroup> w: array<f32, 64>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(local_invocation_index) l: u32,
        @builtin(workgroup_id) g: vec3<u32>) {
  w[l] = 0.0;
  if (id.x < arrayLength(&a)) { w[l] = dot(a[id.x].xyz, b[id.x].xyz); }
  workgroupBarrier();
  if (l == 0u && g.x < arrayLength(&part)) {
    var s = 0.0;
    for (var i = 0u; i < 64u; i++) { s += w[i]; }
    part[g.x] = s;
  }
}"
    .into()
}

/// Scalars: 0 rz, 1 pq, 2 alpha, 3 beta, 4 rr, 5 new rz.
pub fn dot_total() -> String {
    "
@group(0) @binding(0) var<uniform> slot: vec4<u32>;             // scalar index, chunk count
@group(0) @binding(1) var<storage, read> part: array<f32>;
@group(0) @binding(2) var<storage, read_write> s: array<f32>;
var<workgroup> w: array<f32, 64>;
@compute @workgroup_size(64)
fn main(@builtin(local_invocation_index) l: u32) {
  var t = 0.0;
  for (var i = l; i < slot.y; i += 64u) { t += part[i]; }
  w[l] = t;
  workgroupBarrier();
  if (l == 0u) {
    var u = 0.0;
    for (var i = 0u; i < 64u; i++) { u += w[i]; }
    s[slot.x] = u;
    if (slot.x == 1u) { s[2] = select(0.0, s[0] / u, u > 0.0); }
    if (slot.x == 5u) { s[3] = select(0.0, u / s[0], s[0] > 0.0); s[0] = u; }
  }
}"
    .into()
}

pub fn update_x_r() -> String {
    "
@group(0) @binding(0) var<storage, read> s: array<f32>;
@group(0) @binding(1) var<storage, read> p: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> q: array<vec4<f32>>;
@group(0) @binding(3) var<storage, read_write> x: array<vec4<f32>>;
@group(0) @binding(4) var<storage, read_write> r: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  if (id.x >= arrayLength(&x)) { return; }
  x[id.x] += s[2] * p[id.x];
  r[id.x] -= s[2] * q[id.x];
}"
    .into()
}

/// p = z + beta p. Beta is zero on the first call, which makes p = z.
pub fn update_p() -> String {
    "
@group(0) @binding(0) var<storage, read> s: array<f32>;
@group(0) @binding(1) var<storage, read> z: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> p: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
  if (id.x >= arrayLength(&p)) { return; }
  p[id.x] = z[id.x] + s[3] * p[id.x];
}"
    .into()
}
