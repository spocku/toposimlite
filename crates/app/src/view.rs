//! 3D drawing: shaded surface, thick lines and an orbit camera.
use crate::scene::{Scene, Segment};
use crate::theme::{rgb, Theme};
use eframe::egui_wgpu::{self, wgpu, CallbackResources, CallbackTrait, ScreenDescriptor};
use std::sync::Arc;

const SHADER: &str = "
struct View {
  m: mat4x4<f32>,
  center: vec4<f32>,       // middle of the part, scale
  eye: vec4<f32>,          // direction towards the camera, aspect in w
  ramp: array<vec4<f32>, 5>,
  cold: vec4<f32>,         // compression colour, signed flag
  solid: vec4<f32>,        // plain colour, use-values flag
  clip: vec4<f32>,         // axis weights, position
  screen: vec4<f32>,       // width, height in pixels, line width, x-ray
  neon: vec4<f32>,         // line colour, on
  style: vec4<f32>,        // bands (0 smooth), signed along the ramp, plain white faces
  warm: vec4<f32>,         // tension colour when not along the ramp
  body: vec4<f32>,         // test machine colour, share of the deformation drawn
}
@group(0) @binding(0) var<uniform> u: View;
fn ramp(t: f32) -> vec3<f32> {
  var x = clamp(t, 0.0, 1.0);
  let n = u.style.x;
  if (n > 0.5) { x = (min(floor(x * n), n - 1.0) + 0.5) / n; }
  let s = x * 4.0;
  let i = min(u32(floor(s)), 3u);
  return mix(u.ramp[i].rgb, u.ramp[i + 1u].rgb, s - f32(i));
}
fn signed_color(v: f32) -> vec3<f32> {       // -1 compression .. +1 tension
  if (u.style.y > 0.5) { return ramp(v * 0.5 + 0.5); }
  let mid = u.ramp[0].rgb;
  if (v < 0.0) { return mix(mid, u.cold.rgb, -v); }
  return mix(mid, u.warm.rgb, v);
}
struct S { @builtin(position) pos: vec4<f32>, @location(0) n: vec3<f32>,
           @location(1) v: f32, @location(2) w: vec3<f32> }
@vertex fn vs(@location(0) p0: vec3<f32>, @location(1) n: vec3<f32>, @location(2) v: f32,
              @location(3) off: vec3<f32>) -> S {
  var o: S;
  let p = p0 + off * u.body.w;
  o.pos = u.m * vec4((p - u.center.xyz) * u.center.w, 1.0);
  o.n = n; o.v = v; o.w = p;
  return o;
}
@fragment fn fs(i: S, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
  if (dot(i.w, u.clip.xyz) > u.clip.w) { discard; }
  var n = normalize(i.n);
  if (!front) { n = -n; }
  let key = max(dot(n, normalize(u.eye.xyz + vec3(0.3, 0.7, 0.2))), 0.0);
  let rim = pow(1.0 - max(dot(n, u.eye.xyz), 0.0), 3.0);
  var c = u.solid.rgb;
  if (i.v < -5.0) {
    c = u.body.rgb;
  } else if (u.solid.w > 0.5) {
    if (u.cold.w > 0.5) { c = signed_color(i.v * 2.0 - 1.0); } else { c = ramp(i.v); }
  }
  if (u.style.z > 0.5 && u.solid.w < 0.5) {
    // Hidden lines removed: plain paper-white faces under the edges.
    return vec4(vec3(0.97) * (0.93 + 0.07 * key), 1.0);
  }
  if (u.neon.w > 0.5 && u.solid.w < 0.5) {
    // Unlit black body: only its outline glows.
    let face = max(dot(n, u.eye.xyz), 0.0);
    return vec4(u.neon.rgb * pow(1.0 - face, 4.0) * 0.9, select(1.0, 0.28, u.screen.w > 0.5));
  }
  let lit = c * (0.42 + 0.58 * key) + u.solid.rgb * rim * 0.18;
  return vec4(lit, select(1.0, 0.28, u.screen.w > 0.5));
}
struct L { @builtin(position) pos: vec4<f32>, @location(0) c: vec3<f32>, @location(1) w: vec3<f32>, @location(2) s: f32 }
@vertex fn line_vs(@builtin(vertex_index) i: u32, @location(0) a: vec3<f32>, @location(1) b: vec3<f32>,
                   @location(2) v: f32, @location(3) c: vec3<f32>) -> L {
  let pa = u.m * vec4((a - u.center.xyz) * u.center.w, 1.0);
  let pb = u.m * vec4((b - u.center.xyz) * u.center.w, 1.0);
  let half = u.screen.xy * 0.5;
  let sa = pa.xy / pa.w * half; let sb = pb.xy / pb.w * half;
  var d = sb - sa;
  let len = length(d);
  d = select(vec2(1.0, 0.0), d / len, len > 1e-4);
  let side = vec2(-d.y, d.x) * u.screen.z * select(0.5, 1.8, u.neon.w > 0.5);
  var ends = array<u32, 6>(0u, 1u, 1u, 0u, 1u, 0u);
  var sides = array<f32, 6>(-1.0, -1.0, 1.0, -1.0, 1.0, 1.0);
  let end = ends[i];
  var p = select(pa, pb, end == 1u);
  // Pulled towards the camera by half a percent of the part: enough to sit on its own faces,
  // too little to show edges hidden behind them. (In clip space, depth moves by near * eps / w.)
  p = vec4(p.xy + side * sides[i] / half * p.w, p.z - 0.00005 / max(p.w, 0.05), p.w);
  var o: L;
  o.pos = p;
  o.c = select(c, signed_color(clamp(v, -1.0, 1.0) * 0.8 + sign(v) * 0.2), c.x < 0.0);
  o.w = select(a, b, end == 1u);
  o.s = sides[i];
  return o;
}
@fragment fn line_fs(i: L) -> @location(0) vec4<f32> {
  if (dot(i.w, u.clip.xyz) > u.clip.w) { discard; }
  if (u.neon.w > 0.5) {
    let d = abs(i.s);
    let core = 1.0 - smoothstep(0.16, 0.34, d);
    let halo = exp(-d * d * 5.0) * 0.34;
    return vec4(mix(i.c, vec3(1.0), core * 0.25), clamp(core + halo, 0.0, 1.0));
  }
  return vec4(i.c, 1.0);
}
";

#[derive(Clone)]
pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub pan: [f32; 2],
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            yaw: 0.6,
            pitch: 0.42,
            distance: 2.4,
            pan: [0.0; 2],
        }
    }
}

impl Camera {
    pub fn look(&mut self, yaw: f32, pitch: f32) {
        *self = Self {
            yaw,
            pitch,
            ..Default::default()
        };
    }

    pub fn axes(&self) -> [[f32; 3]; 3] {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        [
            [cy, 0.0, -sy],
            [-sp * sy, cp, -sp * cy],
            [-cp * sy, -sp, -cp * cy],
        ]
    }

    /// Column-major view-projection; the part is scaled to a unit-sized box.
    pub fn matrix(&self, aspect: f32) -> [[f32; 4]; 4] {
        let [right, up, forward] = self.axes();
        let f = 1.0 / 0.35f32.tan();
        // A tall window needs a wider view, or the part is cut off at the sides.
        let f = f * aspect.min(1.0);
        let (near, far) = (0.01, 50.0);
        let (a, b) = (far / (far - near), -near * far / (far - near));
        let mut m = [[0.0; 4]; 4];
        for i in 0..3 {
            m[i] = [right[i] * f / aspect, up[i] * f, forward[i] * a, forward[i]];
        }
        m[3] = [
            self.pan[0] * f / aspect,
            self.pan[1] * f,
            self.distance * a + b,
            self.distance,
        ];
        m
    }
}

/// Supports, loads and outlines: start, end, colour.
#[derive(Clone, Copy)]
pub struct Mark {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub color: [f32; 3],
}

/// How the part is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    ShadedEdges,
    Shaded,
    Wireframe,
    HiddenLines,
}

impl Style {
    pub const ALL: [Style; 4] = [
        Style::ShadedEdges,
        Style::Shaded,
        Style::Wireframe,
        Style::HiddenLines,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Style::ShadedEdges => "Shaded with edges",
            Style::Shaded => "Shaded",
            Style::Wireframe => "Wireframe",
            Style::HiddenLines => "Hidden lines removed",
        }
    }
}

pub struct Look<'a> {
    pub camera: &'a Camera,
    pub theme: &'a Theme,
    /// Pixels.
    pub size: [f32; 2],
    pub xray: bool,
    /// Axis and position in 0..1.
    pub section: Option<(usize, f32)>,
    pub style: Style,
    /// Share of the scene's deformation drawn (1 normally; 0..1 while animating).
    pub deform: f32,
}

struct Gpu {
    solid: wgpu::RenderPipeline,
    xray: wgpu::RenderPipeline,
    line: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    groups: [wgpu::BindGroup; 3],
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    lines: wgpu::Buffer,
    count: u32,
    line_count: u32,
    version: u64,
    use_xray: bool,
}

fn buffer(d: &wgpu::Device, bytes: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes.max(64),
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub fn install(rs: &egui_wgpu::RenderState) {
    let d = &rs.device;
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("view"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let mesh_layout = wgpu::VertexBufferLayout {
        array_stride: 40,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32, 3 => Float32x3],
    };
    let line_layout = wgpu::VertexBufferLayout {
        array_stride: 40,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32, 3 => Float32x3],
    };
    let make = |vs: &str, fs: &str, layout: &wgpu::VertexBufferLayout<'_>, see_through: bool| {
        d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some(vs),
                compilation_options: Default::default(),
                buffers: &[Some(layout.clone())],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(!see_through),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some(fs),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: rs.target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let solid = make("vs", "fs", &mesh_layout, false);
    let xray = make("vs", "fs", &mesh_layout, true);
    let line = make("line_vs", "line_fs", &line_layout, true);
    let uniform = buffer(d, (UNIFORM * 4) as u64, wgpu::BufferUsages::UNIFORM);
    let groups = [&solid, &xray, &line].map(|p| {
        d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &p.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        })
    });
    rs.renderer.write().callback_resources.insert(Gpu {
        solid,
        xray,
        line,
        uniform,
        groups,
        vertices: buffer(d, 1 << 16, wgpu::BufferUsages::VERTEX),
        indices: buffer(d, 1 << 16, wgpu::BufferUsages::INDEX),
        lines: buffer(d, 1 << 14, wgpu::BufferUsages::VERTEX),
        count: 0,
        line_count: 0,
        version: u64::MAX,
        use_xray: false,
    });
}

/// The colour of the part's edge lines, if they are drawn.
pub fn edge_color(t: &Theme, style: Style) -> Option<[f32; 3]> {
    match (&t.neon, &t.edges) {
        (Some(n), _) => Some(rgb(n)),
        (None, _) if style == Style::Shaded => None,
        (None, Some(e)) => Some(rgb(e)),
        // Themes without an edge colour: plain shading keeps its old look, the line styles
        // need lines.
        (None, None) if style == Style::ShadedEdges => None,
        // Hidden lines draws white faces, so its lines are dark in any theme.
        (None, None) if style == Style::HiddenLines => Some([0.12, 0.13, 0.16]),
        (None, None) => Some(rgb(&t.text)),
    }
}

/// The test machine's steel: a neutral grey that stands apart from the results colours.
pub fn body_color(t: &Theme) -> [f32; 3] {
    let d = rgb(&t.text_dim);
    let grey = (d[0] + d[1] + d[2]) / 3.0;
    [grey * 0.82, grey * 0.85, grey * 0.9]
}

/// Floats in the shader's `View`.
const UNIFORM: usize = 76;

pub struct Draw {
    scene: Arc<Scene>,
    uniform: [f32; UNIFORM],
    lines: Vec<[f32; 10]>,
    xray: bool,
}

impl Draw {
    pub fn new(scene: Arc<Scene>, marks: &[Mark], look: &Look<'_>) -> Self {
        let s = scene.size;
        let aspect = look.size[0] / look.size[1].max(1.0);
        let mut u = [0.0f32; UNIFORM];
        for (i, col) in look.camera.matrix(aspect).iter().enumerate() {
            u[4 * i..4 * i + 4].copy_from_slice(col);
        }
        for a in 0..3 {
            u[16 + a] = s[a] / 2.0;
        }
        u[19] = 1.0 / s.iter().fold(1e-9f32, |m, v| m.max(*v));
        let back = look.camera.axes()[2].map(|v| -v);
        u[20..23].copy_from_slice(&back);
        u[23] = aspect;
        let t = look.theme;
        for (i, c) in t.result_stops().iter().enumerate() {
            u[24 + 4 * i..27 + 4 * i].copy_from_slice(c);
        }
        u[44..47].copy_from_slice(&rgb(&t.info));
        u[47] = scene.legend.signed as u8 as f32;
        u[48..51].copy_from_slice(&rgb(t.part.as_ref().unwrap_or(&t.accent)));
        // With load paths the part itself steps back so the lines stand out.
        let plain = !scene.legend.present || !scene.segments.is_empty();
        u[51] = !plain as u8 as f32;
        u[55] = f32::MAX;
        if let Some((axis, at)) = look.section {
            u[52 + axis] = 1.0;
            u[55] = at * s[axis];
        }
        if let Some(n) = &t.neon {
            u[60..63].copy_from_slice(&rgb(n));
            u[63] = 1.0;
        }
        let xray = look.xray || look.style == Style::Wireframe || !scene.segments.is_empty();
        u[56..60].copy_from_slice(&[look.size[0], look.size[1], 2.5, xray as u8 as f32]);
        u[64] = t.bands() as f32;
        u[65] = (t.results_ramp == crate::theme::ResultsRamp::Rainbow) as u8 as f32;
        // A neon theme already draws its bodies as glowing outlines; hidden lines keep that.
        u[66] = (look.style == Style::HiddenLines && t.neon.is_none()) as u8 as f32;
        // The tension end of a signed plot in theme colours, as in version 1.2.
        u[68..71].copy_from_slice(&rgb(&t.ramp[2]));
        u[72..75].copy_from_slice(&body_color(t));
        u[75] = look.deform;
        let from = |q: &Segment| [q[0], q[1], q[2], q[3], q[4], q[5], q[6], -1.0, 0.0, 0.0];
        let mut lines: Vec<[f32; 10]> = scene.segments.iter().map(from).collect();
        let edge_color = edge_color(t, look.style);
        if let Some(c) = edge_color {
            let edge = |e: &[f32; 6]| [e[0], e[1], e[2], e[3], e[4], e[5], 0.0, c[0], c[1], c[2]];
            lines.extend(scene.edges.iter().map(edge));
        }
        lines.extend(marks.iter().map(|m| {
            let (a, b, c) = (m.a, m.b, m.color);
            [a[0], a[1], a[2], b[0], b[1], b[2], 0.0, c[0], c[1], c[2]]
        }));
        Self {
            scene,
            uniform: u,
            lines,
            xray,
        }
    }
}

impl CallbackTrait for Draw {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        _: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        res: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(g) = res.get_mut::<Gpu>() else {
            return vec![];
        };
        let put = |b: &mut wgpu::Buffer, bytes: &[u8], usage| {
            if bytes.len() as u64 > b.size() {
                *b = buffer(device, (bytes.len() as u64).next_power_of_two(), usage);
            }
            if !bytes.is_empty() {
                queue.write_buffer(b, 0, bytes);
            }
        };
        queue.write_buffer(&g.uniform, 0, bytemuck::cast_slice(&self.uniform));
        if g.version != self.scene.version {
            let (v, i) = (&self.scene.vertices, &self.scene.indices);
            put(
                &mut g.vertices,
                bytemuck::cast_slice(v),
                wgpu::BufferUsages::VERTEX,
            );
            put(
                &mut g.indices,
                bytemuck::cast_slice(i),
                wgpu::BufferUsages::INDEX,
            );
            g.count = i.len() as u32;
            g.version = self.scene.version;
        }
        put(
            &mut g.lines,
            bytemuck::cast_slice(&self.lines),
            wgpu::BufferUsages::VERTEX,
        );
        g.line_count = self.lines.len() as u32;
        g.use_xray = self.xray;
        vec![]
    }

    fn paint(
        &self,
        _: eframe::egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &CallbackResources,
    ) {
        let Some(g) = res.get::<Gpu>() else { return };
        let mesh = |pass: &mut wgpu::RenderPass<'static>| {
            if g.count > 0 {
                let (p, b) = if g.use_xray {
                    (&g.xray, &g.groups[1])
                } else {
                    (&g.solid, &g.groups[0])
                };
                pass.set_pipeline(p);
                pass.set_bind_group(0, b, &[]);
                pass.set_vertex_buffer(0, g.vertices.slice(..));
                pass.set_index_buffer(g.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..g.count, 0, 0..1);
            }
        };
        if !g.use_xray {
            mesh(pass);
        }
        if g.line_count > 0 {
            pass.set_pipeline(&g.line);
            pass.set_bind_group(0, &g.groups[2], &[]);
            pass.set_vertex_buffer(0, g.lines.slice(..));
            pass.draw(0..6, 0..g.line_count);
        }
        if g.use_xray {
            mesh(pass);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_is_in_front_of_the_camera_and_centred() {
        let m = Camera::default().matrix(1.5);
        let w = m[3][3];
        assert!(w > 0.0 && m[3][0] == 0.0 && m[3][1] == 0.0);
        let z = m[3][2] / w;
        assert!((0.0..1.0).contains(&z));
    }

    #[test]
    fn line_styles_draw_edges_in_every_theme() {
        for t in crate::theme::load().0 {
            for s in [Style::Wireframe, Style::HiddenLines] {
                assert!(edge_color(&t, s).is_some(), "{} {s:?}", t.name);
            }
            if t.neon.is_none() {
                assert!(edge_color(&t, Style::Shaded).is_none());
            }
        }
    }

    #[test]
    fn front_view_shows_x_right_and_y_up() {
        let mut c = Camera::default();
        c.look(0.0, 0.0);
        let m = c.matrix(1.0);
        assert!(m[0][0] > 0.0 && m[0][1].abs() < 1e-6);
        assert!(m[1][1] > 0.0 && m[1][0].abs() < 1e-6);
    }
}
