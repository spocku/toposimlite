//! The background tube: faint phosphor, scanlines and a dot mesh that lights up under the
//! pointer. A port of the Amber Aura theme's shader with the same numbers.
use crate::theme::{rgb, Theme};
use eframe::egui::{Pos2, Rect};
use eframe::egui_wgpu::{self, wgpu, CallbackResources, CallbackTrait, ScreenDescriptor};

const SHADER: &str = "
struct U {
  size: vec4<f32>,      // points: width, height, pixels per point, time
  ring: vec4<f32>,      // x, y, age
  pointer: vec4<f32>,   // x, y, present
  phosphor: vec4<f32>,
  back: vec4<f32>,
  fx: vec4<f32>,        // scanlines, mesh, glow, band
  grid: vec4<f32>,      // trail width, height, origin x, origin y (pixels)
  more: vec4<f32>,      // tube, floor, grain, sweep
  over: vec4<f32>,      // vignette, fine scan, flicker
  floor_c: vec4<f32>,
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var smooth_s: sampler;
@group(0) @binding(2) var map: texture_2d<f32>;       // light under scanlines, light on dots, floor
@group(0) @binding(3) var tile: texture_2d<f32>;      // scanline, dot; 12 points across
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
  return vec4(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
  let point = (frag.xy - u.grid.zw) / u.size.z;
  let m = textureSampleLevel(map, smooth_s, point / u.size.xy, 0.0).rgb;
  let t = textureSampleLevel(tile, smooth_s, point / 12.0, 0.0).rg;
  let scan = mix(1.0, mix(0.45, 1.0, t.x), u.fx.x);
  let light = m.r * scan + m.g * t.y;
  // A dot every 48 points, as on the console's dot-grid backdrop.
  let q = (fract(point / 48.0) - 0.5) * 48.0;
  let grid = (1.0 - smoothstep(1.0, 1.6, length(q))) * 0.10 * u.more.y;
  return vec4(u.back.rgb + u.phosphor.rgb * (light + grid) + u.floor_c.rgb * m.b, 1.0);
}
fn hash(p: vec2<f32>) -> f32 {
  let k = fract(vec3(p.x * 0.1031, p.y * 0.1030, (p.x + p.y) * 0.0973));
  let d = dot(k, k.yzx + 33.33);
  return fract((k.x + k.y + 2.0 * d) * (k.z + d));
}
@fragment fn fs_over(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
  let point = (frag.xy - u.grid.zw) / u.size.z;
  let uv = point / u.size.xy;
  let t = u.size.w;
  // Scanlines: the third of every three points is darker.
  let scan = step(2.0, point.y % 3.0) * 0.07 * u.over.y;
  let e = min(min(point.x, point.y), min(u.size.x - point.x, u.size.y - point.y));
  let edge = pow(clamp(1.0 - e / 150.0, 0.0, 1.0), 2.0) * 0.65 * u.over.x;
  // Two slight dips in brightness every six seconds.
  let c = fract(t / 6.0);
  let dip = (step(0.47, c) * step(c, 0.48) * 0.015 + step(0.83, c) * step(c, 0.84) * 0.022) * u.over.z;
  let dark = clamp(scan + edge + dip, 0.0, 1.0);
  // Film grain changes six times a second.
  let n = hash(floor(point) + (floor(t * 6.0) % 64.0) * 17.0) * u.more.z;
  // A soft band moves down the screen every eight seconds.
  let s = (uv.y - (fract(t / 8.0) * 1.24 - 0.12)) / 0.12;
  let sweep = clamp(1.0 - abs(s * 2.0 + 1.0), 0.0, 1.0) * 0.018 * u.more.w;
  let add = vec3(n) + vec3(0.30, 1.0, 0.42) * sweep;
  return vec4(add * (1.0 - edge), dark);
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

    pub fn draw(&self, rect: Rect, ppp: f32, time: f32, theme: &Theme) -> Background {
        let (f, e) = (rgb(&theme.phosphor), &theme.effects);
        let b = rgb(&theme.background);
        let g = theme.floor_glow.as_deref().map_or([0.0; 3], rgb);
        #[rustfmt::skip]
        let uniform = [
            rect.width(), rect.height(), ppp, time,
            0.0, 0.0, 0.0, 0.0,
            0.0, 0.0, 0.0, 0.0,
            f[0], f[1], f[2], 0.0,
            b[0], b[1], b[2], 0.0,
            e.scanlines, e.mesh, e.glow, e.band,
            0.0, 0.0, rect.left() * ppp, rect.top() * ppp,
            e.tube, e.floor, e.grain, e.sweep,
            e.vignette, e.fine_scan, e.flicker, 0.0,
            g[0], g[1], g[2], 0.0,
        ];
        let [w, h] = self.dims;
        let mut map = Vec::with_capacity(4 * w * h);
        let ring_on = (1.0 - self.ring.1 / 0.8).clamp(0.0, 1.0) * e.glow;
        for y in 0..h {
            let v = (y as f32 + 0.5) / h as f32;
            let band = 0.5 + 0.5 * (v * std::f32::consts::TAU + time * 0.4).cos();
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32;
                let mid = (u - 0.5).powi(2) + (v - 0.5).powi(2);
                let tube = (1.0 - mid * 1.9).clamp(0.0, 1.0) * e.tube;
                let glow = self.trail[y * w + x] * e.glow;
                let wave = if ring_on > 0.0 {
                    let (dx, dy) = (
                        u * rect.width() - self.ring.0[0],
                        v * rect.height() - self.ring.0[1],
                    );
                    let gap = (dx.hypot(dy) - self.ring.1 * 700.0) / 34.0;
                    (-gap * gap).exp() * ring_on
                } else {
                    0.0
                };
                let under =
                    0.15 * tube * tube + 0.025 * band * tube * e.band + glow * 0.24 + wave * 0.26;
                let dots = (0.035 * tube + glow * 0.4 + wave * 0.38) * e.mesh;
                let r = ((u - 0.5) / 1.2).hypot((v - 1.15) / 0.7);
                let floor = (1.0 - r / 0.7).clamp(0.0, 1.0) * e.floor * 0.22;
                map.extend([under, dots, floor, 0.0].map(half));
            }
        }
        Background {
            uniform,
            map,
            dims: [w as u32, h as u32],
        }
    }
}

/// A small non-negative number as a 16-bit float.
fn half(v: f32) -> u16 {
    if v < 6.2e-5 {
        return 0;
    }
    let b = v.min(60000.0).to_bits();
    ((((b >> 23) as i32 - 127 + 15) as u32) << 10 | (b >> 13 & 0x3ff)) as u16
}

pub struct Background {
    uniform: [f32; 40],
    map: Vec<u16>,
    dims: [u32; 2],
}

/// The same frame's film grain, sweep, vignette and scanlines, over everything else.
pub struct Overlay;

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    over: wgpu::RenderPipeline,
    over_group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    tile: wgpu::TextureView,
    map: wgpu::Texture,
    group: wgpu::BindGroup,
}

pub fn install(rs: &egui_wgpu::RenderState) {
    let d = &rs.device;
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("crt"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let make = |entry: &str, blend: Option<wgpu::BlendState>| {
        d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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
                entry_point: Some(entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: rs.target_format,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
    };
    let pipeline = make("fs", None);
    let over = make(
        "fs_over",
        Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
    );
    let uniform = d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 160,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        ..Default::default()
    });
    let tile = tile(d, &rs.queue);
    let map = map_texture(d, [1, 1]);
    let group = bind(d, &pipeline, &uniform, &sampler, &map, &tile);
    let over_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &over.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }],
    });
    rs.renderer.write().callback_resources.insert(Gpu {
        pipeline,
        over,
        over_group,
        uniform,
        sampler,
        tile,
        map,
        group,
    });
}

fn texture(d: &wgpu::Device, size: [u32; 2], format: wgpu::TextureFormat) -> wgpu::Texture {
    d.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn map_texture(d: &wgpu::Device, size: [u32; 2]) -> wgpu::Texture {
    texture(d, size, wgpu::TextureFormat::Rgba16Float)
}

fn upload(q: &wgpu::Queue, t: &wgpu::Texture, bytes: &[u8], row: u32) {
    q.write_texture(
        t.as_image_copy(),
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row),
            rows_per_image: None,
        },
        t.size(),
    );
}

/// Scanline brightness and phosphor dot for one 12 x 12 point cell.
fn tile(d: &wgpu::Device, q: &wgpu::Queue) -> wgpu::TextureView {
    const N: u32 = 96;
    let wave = |p: f32, period: f32| 0.5 + 0.5 * (p * std::f32::consts::TAU / period).cos();
    let mut data = Vec::with_capacity((2 * N * N) as usize);
    for y in 0..N {
        for x in 0..N {
            let [px, py] = [x, y].map(|v| (v as f32 + 0.5) * 12.0 / N as f32);
            let c = (1.0 - wave(px, 12.0)) * (1.0 - wave(py, 12.0));
            let t = ((c - 0.55) / 0.4).clamp(0.0, 1.0);
            let dot = t * t * (3.0 - 2.0 * t);
            data.extend([wave(py, 4.0), dot].map(|v| (v * 255.0).round() as u8));
        }
    }
    let t = texture(d, [N, N], wgpu::TextureFormat::Rg8Unorm);
    upload(q, &t, &data, 2 * N);
    t.create_view(&Default::default())
}

fn bind(
    d: &wgpu::Device,
    p: &wgpu::RenderPipeline,
    uniform: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    map: &wgpu::Texture,
    tile: &wgpu::TextureView,
) -> wgpu::BindGroup {
    let map = map.create_view(&Default::default());
    let entry = |binding, resource| wgpu::BindGroupEntry { binding, resource };
    d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &p.get_bind_group_layout(0),
        entries: &[
            entry(0, uniform.as_entire_binding()),
            entry(1, wgpu::BindingResource::Sampler(sampler)),
            entry(2, wgpu::BindingResource::TextureView(&map)),
            entry(3, wgpu::BindingResource::TextureView(tile)),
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
        let size = g.map.size();
        if [size.width, size.height] != self.dims {
            g.map = map_texture(device, self.dims);
            g.group = bind(device, &g.pipeline, &g.uniform, &g.sampler, &g.map, &g.tile);
        }
        upload(
            queue,
            &g.map,
            bytemuck::cast_slice(&self.map),
            8 * self.dims[0],
        );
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

impl CallbackTrait for Overlay {
    fn paint(
        &self,
        _: eframe::egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &CallbackResources,
    ) {
        let Some(g) = res.get::<Gpu>() else { return };
        pass.set_pipeline(&g.over);
        pass.set_bind_group(0, &g.over_group, &[]);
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
    fn half_floats_are_right() {
        for (v, want) in [
            (0.0, 0u16),
            (1.0, 0x3c00),
            (0.5, 0x3800),
            (2.0, 0x4000),
            (0.15, 0x30cc),
        ] {
            assert_eq!(half(v), want, "{v}");
        }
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
