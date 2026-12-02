use bytemuck::Pod;
use std::fmt;
use std::sync::{Arc, Mutex};
use wgpu::util::DeviceExt;

#[derive(Clone, Debug)]
pub enum GpuError {
    NoGpu(Vec<String>),
    Device(String),
    TooLarge { need: u64, limit: u64 },
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoGpu(found) => write!(
                f,
                "No graphics adapter could run the solver. Tried: {}.",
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

/// What kind of adapter the solver runs on. Decides default mesh sizes and power use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdapterKind {
    /// A graphics card with its own memory.
    Dedicated,
    /// Graphics built into the processor (for example Intel HD 620), sharing system memory.
    Integrated,
    /// Windows' software renderer (WARP): works with no graphics driver at all, slowly.
    Software,
}

impl AdapterKind {
    pub fn of(t: wgpu::DeviceType) -> Self {
        match t {
            wgpu::DeviceType::DiscreteGpu => Self::Dedicated,
            wgpu::DeviceType::Cpu => Self::Software,
            _ => Self::Integrated,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Dedicated => "dedicated",
            Self::Integrated => "integrated",
            Self::Software => "software",
        }
    }
}

/// Which adapter to use. `TOPO_GPU` (dedicated, integrated, software, or part of a name)
/// overrides the default.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum Choice {
    /// Dedicated first, then integrated, then software.
    #[default]
    Best,
    Kind(AdapterKind),
    /// The first adapter whose name contains this text (any case).
    Named(String),
}

impl Choice {
    pub fn from_env() -> Self {
        match std::env::var("TOPO_GPU") {
            Ok(v) => Self::parse(&v),
            Err(_) => Self::Best,
        }
    }
    pub fn parse(v: &str) -> Self {
        match v.trim().to_lowercase().as_str() {
            "" | "best" | "auto" => Self::Best,
            "dedicated" | "discrete" => Self::Kind(AdapterKind::Dedicated),
            "integrated" => Self::Kind(AdapterKind::Integrated),
            "software" | "cpu" | "warp" => Self::Kind(AdapterKind::Software),
            other => Self::Named(other.into()),
        }
    }
}

/// Candidate order for a choice: an asked-for adapter first, then every other one by rank
/// (dedicated, integrated, software; Vulkan before DX12 for the same card).
fn order(found: &[(String, AdapterKind, bool)], choice: &Choice) -> Vec<usize> {
    let rank = |k: AdapterKind| match k {
        AdapterKind::Dedicated => 0,
        AdapterKind::Integrated => 1,
        AdapterKind::Software => 2,
    };
    let wanted = |i: usize| {
        let (name, kind, _) = &found[i];
        match choice {
            Choice::Best => true,
            Choice::Kind(k) => kind == k,
            Choice::Named(n) => name.to_lowercase().contains(n),
        }
    };
    let mut idx: Vec<usize> = (0..found.len()).collect();
    idx.sort_by_key(|&i| (!wanted(i), rank(found[i].1), !found[i].2, i));
    idx
}

/// The workgroup grid for `items` invocations of 64: rows of at most `row` groups.
/// The minimum every adapter allows is 65,535 groups along one side; a 4-million-element
/// mesh needs about 66,000, so long dispatches wrap onto more rows.
pub(super) fn grid_for(items: u32, row: u32) -> [u32; 3] {
    let groups = items.div_ceil(64).max(1);
    let y = groups.div_ceil(row.max(1));
    [groups.div_ceil(y), y, 1]
}

/// Rewrites a 64-wide program so its index runs across a two-dimensional dispatch:
/// `id.x` and the workgroup number `g.x` become flat counts.
fn flatten(wgsl: &str) -> String {
    const ID: &str = "@builtin(global_invocation_id) id: vec3<u32>";
    const GROUP: &str = "@builtin(workgroup_id) g: vec3<u32>";
    if !wgsl.contains("@workgroup_size(64)") || !wgsl.contains(ID) {
        return wgsl.into();
    }
    let mut s = wgsl.replace(
        ID,
        "@builtin(global_invocation_id) gid_: vec3<u32>, @builtin(num_workgroups) nw_: vec3<u32>",
    );
    let group = s.contains(GROUP);
    s = s.replace(GROUP, "@builtin(workgroup_id) wg_: vec3<u32>");
    let start = s.find("fn main(").expect("compute entry point");
    let at = start + s[start..].find('{').expect("body") + 1;
    let mut lets = String::from("\n  let id = vec3<u32>(gid_.x + gid_.y * nw_.x * 64u, 0u, 0u);");
    if group {
        lets += "\n  let g = vec3<u32>(wg_.x + wg_.y * nw_.x, 0u, 0u);";
    }
    s.insert_str(at, &lets);
    s
}

pub struct GpuContext {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    info: wgpu::AdapterInfo,
    error: Arc<Mutex<Option<String>>>,
    row: u32,
}

impl GpuContext {
    /// The best adapter, or the one `TOPO_GPU` asks for.
    pub fn new() -> Result<Self, GpuError> {
        Self::with(&Choice::from_env())
    }

    /// Tries adapters in the order the choice gives until one opens.
    pub fn with(choice: &Choice) -> Result<Self, GpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        // `TOPO_BACKEND=dx12` or `vulkan` keeps to one driver kind, for a computer whose other
        // driver misbehaves.
        let backends = match std::env::var("TOPO_BACKEND").as_deref() {
            Ok("dx12") => wgpu::Backends::DX12,
            Ok("vulkan") => wgpu::Backends::VULKAN,
            _ => wgpu::Backends::VULKAN | wgpu::Backends::DX12,
        };
        let adapters = pollster::block_on(instance.enumerate_adapters(backends));
        let found: Vec<(String, AdapterKind, bool)> = adapters
            .iter()
            .map(|a| {
                let i = a.get_info();
                let vulkan = i.backend == wgpu::Backend::Vulkan;
                (i.name, AdapterKind::of(i.device_type), vulkan)
            })
            .collect();
        let mut tried = vec![];
        for i in order(&found, choice) {
            let adapter = &adapters[i];
            let info = adapter.get_info();
            // The adapter's own limits: an integrated chip allows less than a dedicated card,
            // and asking for more than it has fails.
            let r = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("toposimlite solver"),
                required_limits: adapter.limits(),
                ..Default::default()
            }));
            match r {
                Ok((device, queue)) => {
                    let error = Arc::new(Mutex::new(None));
                    let sink = error.clone();
                    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
                        sink.lock().unwrap().get_or_insert(e.to_string());
                    }));
                    let row = device
                        .limits()
                        .max_compute_workgroups_per_dimension
                        .min(65_535);
                    return Ok(Self {
                        device,
                        queue,
                        info,
                        error,
                        row,
                    });
                }
                Err(e) => tried.push(format!("{} ({e})", info.name)),
            }
        }
        if tried.is_empty() {
            tried = found.into_iter().map(|f| f.0).collect();
        }
        Err(GpuError::NoGpu(tried))
    }

    /// Caps dispatch rows, to test the many-row path on any adapter.
    #[cfg(test)]
    pub(crate) fn cap_row(&mut self, row: u32) {
        self.row = row;
    }

    pub fn kind(&self) -> AdapterKind {
        AdapterKind::of(self.info.device_type)
    }

    /// Bytes in the largest single block the adapter allows.
    pub fn largest_block(&self) -> u64 {
        let l = self.device.limits();
        l.max_buffer_size.min(l.max_storage_buffer_binding_size)
    }

    pub(crate) fn groups(&self, items: u32) -> [u32; 3] {
        grid_for(items, self.row)
    }

    pub fn adapter_name(&self) -> &str {
        &self.info.name
    }
    pub fn is_discrete(&self) -> bool {
        self.kind() == AdapterKind::Dedicated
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

    pub(crate) fn zeroed(&self, bytes: u64) -> Result<wgpu::Buffer, GpuError> {
        let limit = self.largest_block();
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

    pub(crate) fn filled<T: Pod>(&self, data: &[T]) -> wgpu::Buffer {
        self.init(data, wgpu::BufferUsages::STORAGE)
    }
    pub(crate) fn uniform<T: Pod>(&self, data: &[T]) -> wgpu::Buffer {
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

    pub(crate) fn pipeline(&self, wgsl: &str) -> wgpu::ComputePipeline {
        let module = self
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: None,
                source: wgpu::ShaderSource::Wgsl(flatten(wgsl).into()),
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

    pub(crate) fn bind(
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
    pub(crate) fn read<T: Pod>(&self, from: &wgpu::Buffer) -> Result<Vec<T>, GpuError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_covers_every_item_within_the_row_limit() {
        let many = [
            1u32,
            63,
            64,
            65,
            64 * 65_535,
            64 * 65_535 + 1,
            12_000_000,
            u32::MAX / 2,
        ];
        for items in many {
            for row in [7u32, 65_535] {
                let [x, y, z] = grid_for(items, row);
                assert!(x <= row && z == 1, "{items} {row}: {x} {y}");
                assert!(x as u64 * y as u64 * 64 >= items as u64, "{items} {row}");
                // No more than one idle group per row.
                assert!((x as u64 * y as u64) < items.div_ceil(64) as u64 + y as u64);
            }
        }
    }

    #[test]
    fn flatten_rewrites_only_wide_programs() {
        let wide = "@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3<u32>, @builtin(workgroup_id) g: vec3<u32>) {\n  x[id.x] = g.x;\n}";
        let f = flatten(wide);
        assert!(
            f.contains("let id = vec3<u32>(gid_.x + gid_.y * nw_.x * 64u"),
            "{f}"
        );
        assert!(f.contains("let g = vec3<u32>(wg_.x + wg_.y * nw_.x"), "{f}");
        let one =
            "@compute @workgroup_size(1)\nfn main(@builtin(global_invocation_id) id: vec3<u32>) {}";
        assert_eq!(flatten(one), one);
    }

    #[test]
    fn order_prefers_the_asked_kind_then_rank() {
        let found = vec![
            (
                "Microsoft Basic Render Driver".to_string(),
                AdapterKind::Software,
                false,
            ),
            (
                "Intel(R) HD Graphics 620".to_string(),
                AdapterKind::Integrated,
                false,
            ),
            (
                "Intel(R) HD Graphics 620".to_string(),
                AdapterKind::Integrated,
                true,
            ),
            (
                "NVIDIA GeForce RTX 5050".to_string(),
                AdapterKind::Dedicated,
                false,
            ),
        ];
        assert_eq!(order(&found, &Choice::Best), vec![3, 2, 1, 0]);
        assert_eq!(order(&found, &Choice::Kind(AdapterKind::Software))[0], 0);
        assert_eq!(order(&found, &Choice::parse("hd graphics"))[..2], [2, 1]);
        // Without a dedicated card, the integrated chip leads and software is the last resort.
        assert_eq!(order(&found[..3], &Choice::Best), vec![2, 1, 0]);
    }

    #[test]
    fn choice_reads_plain_words() {
        assert_eq!(
            Choice::parse("Integrated"),
            Choice::Kind(AdapterKind::Integrated)
        );
        assert_eq!(Choice::parse("warp"), Choice::Kind(AdapterKind::Software));
        assert_eq!(Choice::parse(""), Choice::Best);
        assert_eq!(Choice::parse("RTX"), Choice::Named("rtx".into()));
    }
}
