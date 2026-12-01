//! The background tube: faint phosphor, scanlines and a dot mesh that lights up under the
//! pointer. A port of the Amber Aura theme's shader with the same numbers.
use crate::theme::{rgb, Theme};
use eframe::egui::{Pos2, Rect};
use eframe::egui_wgpu::{self, wgpu, CallbackResources, CallbackTrait, ScreenDescriptor};
use std::sync::Arc;

const SHADER: &str = "
struct U {
  size: vec4<f32>,      // points: width, height, pixels per point, time
  ring: vec4<f32>,      // x, y, age
  pointer: vec4<f32>,   // x, y, present
  phosphor: vec4<f32>,
  back: vec4<f32>,
  fx: vec4<f32>,        // scanlines, mesh, glow, band
  grid: vec4<f32>,      // trail width, height, origin x, origin y (pixels)
  more: vec4<f32>,      // tube
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var<storage, read> trail: array<f32>;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
  return vec4(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}
fn cell(x: i32, y: i32) -> f32 {
  let w = i32(u.grid.x); let h = i32(u.grid.y);
  return trail[clamp(y, 0, h - 1) * w + clamp(x, 0, w - 1)];
}
fn lit(uv: vec2<f32>) -> f32 {
  let p = uv * u.grid.xy - 0.5; let f = fract(p); let i = vec2<i32>(floor(p));
  return mix(mix(cell(i.x, i.y), cell(i.x + 1, i.y), f.x),
             mix(cell(i.x, i.y + 1), cell(i.x + 1, i.y + 1), f.x), f.y);
}
@fragment fn fs(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
  let point = (frag.xy - u.grid.zw) / u.size.z;
  let uv = point / u.size.xy;
  let tau = 6.2831853;
  var glow = lit(uv);
  if (u.pointer.z > 0.5) {
    let d = length(point - u.pointer.xy);
    glow = max(glow, exp(-d * d / 4200.0));
  }
  glow *= u.fx.z;
  let gap = (length(point - u.ring.xy) - u.ring.z * 700.0) / 34.0;
  let wave = exp(-gap * gap) * clamp(1.0 - u.ring.z / 0.8, 0.0, 1.0) * u.fx.z;
  let scan = mix(1.0, mix(0.45, 1.0, 0.5 + 0.5 * cos(point.y * tau / 4.0)), u.fx.x);
  let c = 0.5 - 0.5 * cos(point * tau / 12.0);
  let dots = smoothstep(0.55, 0.95, c.x * c.y) * u.fx.y;
  let mid = uv - 0.5;
  let tube = clamp(1.0 - dot(mid, mid) * 1.9, 0.0, 1.0) * u.more.x;
  let band = 0.5 + 0.5 * cos(uv.y * tau + u.size.w * 0.4);
  let energy = 0.15 * tube * tube + 0.025 * band * tube * u.fx.w + glow * 0.24 + wave * 0.26;
  let light = energy * scan + dots * (0.035 * tube + glow * 0.4 + wave * 0.38);
  return vec4(u.back.rgb + u.phosphor.rgb * light, 1.0);
}
";

/// Cells of the afterglow grid, in points.
const CELL: f32 = 12.0;

#[derive(Default)]
pub struct Tube {
    trail: Vec<f32>,
    dims: [usize; 2],
    was: Option<Pos2>,
    ring: ([f32; 2], f32),
}

impl Tube {
    /// Moves the afterglow on by `dt` seconds.
    pub fn step(&mut self, rect: Rect, pointer: Option<Pos2>, pressed: bool, dt: f32) {
        let dims = [
            (rect.width() / CELL).ceil().max(1.0) as usize,
            (rect.height() / CELL).ceil().max(1.0) as usize,
        ];
        if dims != self.dims {
            self.dims = dims;
            self.trail = vec![0.0; dims[0] * dims[1]];
            self.ring.1 = 9.0;
        }
        let fade = (-dt * 1.4).exp();
        self.trail.iter_mut().for_each(|v| *v *= fade);
        self.ring.1 += dt;
        if let Some(at) = pointer {
            let at = (at - rect.min).to_pos2();
            let from = self.was.unwrap_or(at);
            let b = at - from;
            let reach = 180.0; // beyond this the light is under 1/2000
            let range = |lo: f32, hi: f32, n: usize| {
                let a = ((lo - reach) / CELL).floor().max(0.0) as usize;
                a..(((hi + reach) / CELL).ceil().max(0.0) as usize).min(n)
            };
            for y in range(from.y.min(at.y), from.y.max(at.y), dims[1]) {
                for x in range(from.x.min(at.x), from.x.max(at.x), dims[0]) {
                    let p = Pos2::new((x as f32 + 0.5) * CELL, (y as f32 + 0.5) * CELL);
                    let a = p - from;
                    let h = (a.dot(b) / b.length_sq().max(0.01)).clamp(0.0, 1.0);
                    let d = (a - b * h).length_sq();
                    let v = &mut self.trail[y * dims[0] + x];
                    *v = v.max((-d / 4200.0).exp());
                }
            }
            if pressed && self.ring.1 > 0.9 {
                self.ring = ([at.x, at.y], 0.0);
            }
            self.was = Some(at);
        } else {
            self.was = None;
        }
    }

    /// True while something visible is still moving quickly.
    pub fn lively(&self) -> bool {
        self.ring.1 < 0.9 || self.trail.iter().any(|v| *v > 0.02)
    }

    pub fn draw(
        &self,
        rect: Rect,
        ppp: f32,
        time: f32,
        pointer: Option<Pos2>,
        theme: &Theme,
    ) -> Background {
        let (f, e) = (rgb(&theme.phosphor), &theme.effects);
        let b = rgb(&theme.background);
        let p = pointer.map(|p| p - rect.min);
        #[rustfmt::skip]
        let uniform = [
            rect.width(), rect.height(), ppp, time,
            self.ring.0[0], self.ring.0[1], self.ring.1, 0.0,
            p.map_or(0.0, |p| p.x), p.map_or(0.0, |p| p.y), p.is_some() as u8 as f32, 0.0,
            f[0], f[1], f[2], 0.0,
            b[0], b[1], b[2], 0.0,
            e.scanlines, e.mesh, e.glow, e.band,
            self.dims[0] as f32, self.dims[1] as f32, rect.left() * ppp, rect.top() * ppp,
            e.tube, 0.0, 0.0, 0.0,
        ];
        Background {
            uniform,
            trail: Arc::new(self.trail.clone()),
        }
    }
}

pub struct Background {
    uniform: [f32; 32],
    trail: Arc<Vec<f32>>,
}

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    trail: wgpu::Buffer,
    group: wgpu::BindGroup,
}

pub fn install(rs: &egui_wgpu::RenderState) {
    let d = &rs.device;
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("crt"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("crt"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(rs.target_format.into())],
        }),
        multiview_mask: None,
        cache: None,
    });
    let uniform = d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 128,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let trail = trail_buffer(d, 4096);
    let group = bind(d, &pipeline, &uniform, &trail);
    rs.renderer.write().callback_resources.insert(Gpu {
        pipeline,
        uniform,
        trail,
        group,
    });
}

fn trail_buffer(d: &wgpu::Device, bytes: u64) -> wgpu::Buffer {
    d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn bind(
    d: &wgpu::Device,
    p: &wgpu::RenderPipeline,
    uniform: &wgpu::Buffer,
    trail: &wgpu::Buffer,
) -> wgpu::BindGroup {
    d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &p.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: trail.as_entire_binding(),
            },
        ],
    })
}

impl CallbackTrait for Background {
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
        queue.write_buffer(&g.uniform, 0, bytemuck::cast_slice(&self.uniform));
        let bytes: &[u8] = bytemuck::cast_slice(&self.trail);
        if bytes.len() as u64 > g.trail.size() {
            g.trail = trail_buffer(device, (bytes.len() as u64).next_power_of_two());
            g.group = bind(device, &g.pipeline, &g.uniform, &g.trail);
        }
        queue.write_buffer(&g.trail, 0, bytes);
        vec![]
    }

    fn paint(
        &self,
        _: eframe::egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &CallbackResources,
    ) {
        let Some(g) = res.get::<Gpu>() else { return };
        pass.set_pipeline(&g.pipeline);
        pass.set_bind_group(0, &g.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glow_lights_at_once_and_fades() {
        let r = Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(600.0, 400.0));
        let mut t = Tube::default();
        t.step(r, Some(Pos2::new(300.0, 200.0)), false, 0.0);
        let peak = t.trail.iter().fold(0.0f32, |m, v| m.max(*v));
        assert!(peak > 0.95 && t.lively());
        t.step(r, None, false, 1.0);
        let later = t.trail.iter().fold(0.0f32, |m, v| m.max(*v));
        assert!((later / peak - (-1.4f32).exp()).abs() < 1e-3);
        t.step(r, None, false, 10.0);
        assert!(!t.lively());
    }

    #[test]
    fn one_ring_at_a_time() {
        let r = Rect::from_min_size(Pos2::ZERO, eframe::egui::vec2(600.0, 400.0));
        let mut t = Tube::default();
        t.step(r, Some(Pos2::new(10.0, 10.0)), true, 0.0);
        t.step(r, Some(Pos2::new(500.0, 10.0)), true, 0.1);
        assert_eq!(t.ring.0, [10.0, 10.0]);
        t.step(r, Some(Pos2::new(500.0, 10.0)), true, 1.0);
        assert_eq!(t.ring.0, [500.0, 10.0]);
    }
}
