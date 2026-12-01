use bytemuck::Pod;
use std::fmt;
use std::sync::{Arc, Mutex};
use wgpu::util::DeviceExt;

#[derive(Clone, Debug)]
pub enum GpuError {
    NoDiscreteGpu(Vec<String>),
    Device(String),
    TooLarge { need: u64, limit: u64 },
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoDiscreteGpu(found) => write!(
                f,
                "No dedicated graphics card found. Available: {}.",
                if found.is_empty() { "none".into() } else { found.join(", ") }
            ),
            Self::Device(m) => write!(f, "The graphics card reported: {m}"),
            Self::TooLarge { need, limit } => write!(
                f,
                "This mesh needs a {} MB block of graphics memory; the limit is {} MB. Use a coarser mesh.",
                need >> 20,
                limit >> 20
            ),
        }
    }
}
impl std::error::Error for GpuError {}

pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    info: wgpu::AdapterInfo,
    error: Arc<Mutex<Option<String>>>,
}

impl GpuContext {
    pub fn new() -> Result<Self, GpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let adapters = pollster::block_on(
            instance.enumerate_adapters(wgpu::Backends::VULKAN | wgpu::Backends::DX12),
        );
        let names = adapters.iter().map(|a| a.get_info().name).collect();
        let adapter = adapters
            .into_iter()
            .filter(|a| a.get_info().device_type == wgpu::DeviceType::DiscreteGpu)
            .min_by_key(|a| a.get_info().backend != wgpu::Backend::Vulkan)
            .ok_or(GpuError::NoDiscreteGpu(names))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("toposimlite solver"),
            required_limits: adapter.limits(),
            ..Default::default()
        }))
        .map_err(|e| GpuError::Device(e.to_string()))?;
        let error = Arc::new(Mutex::new(None));
        let sink = error.clone();
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            sink.lock().unwrap().get_or_insert(e.to_string());
        }));
        Ok(Self {
            device,
            queue,
            info: adapter.get_info(),
            error,
        })
    }

    pub fn adapter_name(&self) -> &str {
        &self.info.name
    }
    pub fn is_discrete(&self) -> bool {
        self.info.device_type == wgpu::DeviceType::DiscreteGpu
    }
    pub fn backend(&self) -> String {
        format!("{:?}", self.info.backend)
    }

    /// Fails if the card has reported any error since the last check.
    pub fn check(&self) -> Result<(), GpuError> {
        match self.error.lock().unwrap().take() {
            Some(m) => Err(GpuError::Device(m)),
            None => Ok(()),
        }
    }

    pub(super) fn zeroed(&self, bytes: u64) -> Result<wgpu::Buffer, GpuError> {
        let l = self.device.limits();
        let limit = l
            .max_buffer_size
            .min(l.max_storage_buffer_binding_size as u64);
        if bytes > limit {
            return Err(GpuError::TooLarge { need: bytes, limit });
        }
        Ok(self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }))
    }

    pub(super) fn filled<T: Pod>(&self, data: &[T]) -> wgpu::Buffer {
        self.init(data, wgpu::BufferUsages::STORAGE)
    }
    pub(super) fn uniform<T: Pod>(&self, data: &[T]) -> wgpu::Buffer {
        self.init(data, wgpu::BufferUsages::UNIFORM)
    }
    fn init<T: Pod>(&self, data: &[T], usage: wgpu::BufferUsages) -> wgpu::Buffer {
        self.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(data),
                usage: usage | wgpu::BufferUsages::COPY_DST,
            })
    }

    pub(super) fn pipeline(&self, wgsl: &str) -> wgpu::ComputePipeline {
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(wgsl.into()),
            });
        self.device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            })
    }

    pub(super) fn bind(
        &self,
        pipeline: &wgpu::ComputePipeline,
        buffers: &[(u32, &wgpu::Buffer)],
    ) -> wgpu::BindGroup {
        let entries: Vec<_> = buffers
            .iter()
            .map(|(binding, b)| wgpu::BindGroupEntry {
                binding: *binding,
                resource: b.as_entire_binding(),
            })
            .collect();
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    /// Copies a buffer back to the CPU and waits for it.
    pub(super) fn read<T: Pod>(&self, from: &wgpu::Buffer) -> Result<Vec<T>, GpuError> {
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: from.size(),
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(from, 0, &staging, 0, from.size());
        self.queue.submit([enc.finish()]);
        staging.map_async(wgpu::MapMode::Read, .., |_| {});
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| GpuError::Device(e.to_string()))?;
        self.check()?;
        let view = staging
            .get_mapped_range(..)
            .map_err(|e| GpuError::Device(format!("{e:?}")))?;
        Ok(bytemuck::pod_collect_to_vec(&view))
    }
}
