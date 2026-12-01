//! 3D viewport: orbit camera and one instanced quad per visible voxel face.
use crate::mesh::Faces;
use eframe::egui_wgpu::{self, wgpu, CallbackResources, CallbackTrait, ScreenDescriptor};
use std::sync::Arc;

const SHADER: &str = "
struct View { m: mat4x4<f32>, center: vec4<f32> }
@group(0) @binding(0) var<uniform> view: View;
struct Out { @builtin(position) pos: vec4<f32>, @location(0) color: vec3<f32> }
@vertex
fn vs(@builtin(vertex_index) vi: u32, @location(0) face: vec2<u32>) -> Out {
  let base = vec3(f32(face.x & 1023u), f32((face.x >> 10u) & 1023u), f32(face.x >> 20u));
  let dir = face.y & 7u;
  let axis = dir / 2u;
  let rho = f32(face.y >> 3u) / 255.0;
  var corners = array<vec2<f32>, 6>(vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(1.0, 1.0),
                                    vec2(0.0, 0.0), vec2(1.0, 1.0), vec2(0.0, 1.0));
  let c = corners[vi];
  var p = base;
  p[axis] += f32(dir & 1u);
  p[(axis + 1u) % 3u] += c.x;
  p[(axis + 2u) % 3u] += c.y;
  var n = vec3<f32>(0.0);
  n[axis] = select(-1.0, 1.0, (dir & 1u) == 1u);
  let light = 0.45 + 0.4 * max(dot(n, normalize(vec3(0.4, 0.9, 0.5))), 0.0) + 0.15 * abs(n.x);
  var o: Out;
  o.pos = view.m * vec4((p - view.center.xyz) * view.center.w, 1.0);
  o.color = mix(vec3(0.30, 0.18, 0.04), vec3(1.0, 0.68, 0.20), rho) * light;
  return o;
}
@fragment
fn fs(i: Out) -> @location(0) vec4<f32> { return vec4(i.color, 1.0); }
";

pub struct Camera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
}

impl Camera {
    /// Column-major view-projection; the part is scaled to a unit-sized box.
    fn matrix(&self, aspect: f32) -> [[f32; 4]; 4] {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        let forward = [-cp * sy, -sp, -cp * cy];
        let right = [cy, 0.0, -sy];
        let up = [-sp * sy, cp, -sp * cy];
        let f = 1.0 / (0.35f32).tan();
        let (near, far) = (0.01, 50.0);
        let (a, b) = (far / (far - near), -near * far / (far - near));
        let mut m = [[0.0; 4]; 4];
        for i in 0..3 {
            m[i] = [right[i] * f / aspect, up[i] * f, forward[i] * a, forward[i]];
        }
        m[3] = [0.0, 0.0, self.distance * a + b, self.distance];
        m
    }
}

struct Gpu {
    pipeline: wgpu::RenderPipeline,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    count: u32,
    version: u64,
}

pub fn install(rs: &egui_wgpu::RenderState) {
    let d = &rs.device;
    let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let pipeline = d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("voxel faces"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: 8,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &wgpu::vertex_attr_array![0 => Uint32x2],
            })],
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: wgpu::TextureFormat::Depth32Float,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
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
        size: 80,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let group = d.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: uniform.as_entire_binding(),
        }],
    });
    let instances = instance_buffer(d, 1 << 16);
    rs.renderer.write().callback_resources.insert(Gpu {
        pipeline,
        uniform,
        group,
        instances,
        count: 0,
        version: 0,
    });
}

fn instance_buffer(d: &wgpu::Device, bytes: u64) -> wgpu::Buffer {
    d.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: bytes,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

pub struct Draw {
    pub faces: Arc<Faces>,
    pub uniform: [f32; 20],
}

impl Draw {
    pub fn new(faces: Arc<Faces>, camera: &Camera, aspect: f32) -> Self {
        let g = faces.grid;
        let n = [g.nx as f32, g.ny as f32, g.nz as f32];
        let mut uniform = [0.0; 20];
        for (i, col) in camera.matrix(aspect).iter().enumerate() {
            uniform[4 * i..4 * i + 4].copy_from_slice(col);
        }
        for a in 0..3 {
            uniform[16 + a] = n[a] / 2.0;
        }
        uniform[19] = 1.0 / n.iter().fold(1.0f32, |m, v| m.max(*v));
        Self { faces, uniform }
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
        let Some(gpu) = res.get_mut::<Gpu>() else {
            return vec![];
        };
        queue.write_buffer(&gpu.uniform, 0, bytemuck::cast_slice(&self.uniform));
        if gpu.version != self.faces.version {
            let bytes: &[u8] = bytemuck::cast_slice(&self.faces.data);
            if bytes.len() as u64 > gpu.instances.size() {
                gpu.instances = instance_buffer(device, (bytes.len() as u64).next_power_of_two());
            }
            queue.write_buffer(&gpu.instances, 0, bytes);
            gpu.count = self.faces.data.len() as u32;
            gpu.version = self.faces.version;
        }
        vec![]
    }

    fn paint(
        &self,
        _: eframe::egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        res: &CallbackResources,
    ) {
        let Some(gpu) = res.get::<Gpu>() else { return };
        if gpu.count == 0 {
            return;
        }
        pass.set_pipeline(&gpu.pipeline);
        pass.set_bind_group(0, &gpu.group, &[]);
        pass.set_vertex_buffer(0, gpu.instances.slice(..));
        pass.draw(0..6, 0..gpu.count);
    }
}
