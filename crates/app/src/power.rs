//! Fits the app to the computer it runs on: how big a model may be, how often the screen
//! redraws while working, and whether effects run. A 7th-generation Core i5 laptop with Intel
//! HD 620 graphics and 8 GB of memory is the low end it is planned for.
use topo_solver::gpu::AdapterKind;

/// Bytes the graphics solver's largest single block needs per cell: the first coarse level
/// keeps a full 24 x 24 matrix (2,304 bytes) for every eight fine cells.
const BLOCK_BYTES_PER_CELL: u64 = 288;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Power {
    /// Most cells one model may have on this computer.
    pub max_cells: u64,
    /// Redraw at most this often while the solver works (milliseconds); 0 for every frame.
    pub busy_frame_ms: u64,
    /// Screen effects are allowed.
    pub effects: bool,
    /// The low-power profile is in use (chosen by the user or by the adapter).
    pub low: bool,
}

/// Total memory in this computer, in bytes, if Windows says.
pub fn system_memory() -> Option<u64> {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) != 0 {
            return Some(m.ullTotalPhys);
        }
    }
    None
}

/// Whether a computer should start in the low-power profile: graphics without their own
/// memory, or four or fewer processor threads.
pub fn starts_low(kind: AdapterKind, threads: usize) -> bool {
    kind != AdapterKind::Dedicated || threads <= 4
}

/// The profile for an adapter of `kind` whose largest block is `block` bytes, in a computer
/// with `memory` bytes. `low` is the user's Low power switch.
pub fn fit(kind: AdapterKind, block: u64, memory: Option<u64>, low: bool) -> Power {
    let base: u64 = match kind {
        // About 4 GB of graphics memory at 1,100 bytes a cell.
        AdapterKind::Dedicated => 4_000_000,
        // Shares system memory with everything else.
        AdapterKind::Integrated => 1_500_000,
        // Every step runs on the processor.
        AdapterKind::Software => 250_000,
    };
    let mut max = base.min(block / BLOCK_BYTES_PER_CELL);
    if kind != AdapterKind::Dedicated {
        // Graphics memory is system memory here: leave at least 60 % for Windows and the rest.
        if let Some(m) = memory {
            max = max.min(m * 2 / 5 / topo_core::design::BYTES_PER_CELL);
        }
    }
    if low {
        max = max.min(1_000_000);
    }
    Power {
        max_cells: max.max(20_000),
        busy_frame_ms: if low { 50 } else { 0 },
        effects: !low,
        low,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1 << 30;

    #[test]
    fn dedicated_card_keeps_the_full_limit() {
        let p = fit(AdapterKind::Dedicated, 2 * GB, Some(32 * GB), false);
        assert_eq!(p.max_cells, 4_000_000);
        assert!(p.effects && p.busy_frame_ms == 0 && !p.low);
    }

    /// An i5-7200U laptop: HD 620, 8 GB, 4 threads.
    #[test]
    fn seventh_gen_laptop_gets_a_safe_profile() {
        assert!(starts_low(AdapterKind::Integrated, 4));
        let p = fit(AdapterKind::Integrated, 2 * GB, Some(8 * GB), true);
        assert!(p.low && !p.effects && p.busy_frame_ms >= 33);
        // At most 40 % of 8 GB for the model.
        assert!(p.max_cells * topo_core::design::BYTES_PER_CELL <= 8 * GB * 2 / 5);
        assert!(p.max_cells >= 500_000, "{}", p.max_cells);
    }

    #[test]
    fn small_memory_and_small_blocks_cap_the_model() {
        // 2 GB of memory: the model may use 40 % of it, well under the 1.5 million cells
        // integrated graphics get otherwise.
        let p = fit(AdapterKind::Integrated, 2 * GB, Some(2 * GB), false);
        assert!(p.max_cells * topo_core::design::BYTES_PER_CELL <= 2 * GB * 2 / 5);
        assert!(p.max_cells < 1_000_000, "{}", p.max_cells);
        // A 128 MB block limit holds about 466,000 cells.
        let p = fit(AdapterKind::Dedicated, 128 << 20, None, false);
        assert_eq!(p.max_cells, (128 << 20) / BLOCK_BYTES_PER_CELL);
        assert!(fit(AdapterKind::Software, 2 * GB, Some(8 * GB), false).max_cells <= 250_000);
    }

    #[test]
    fn a_fast_computer_does_not_start_low() {
        assert!(!starts_low(AdapterKind::Dedicated, 16));
        assert!(starts_low(AdapterKind::Dedicated, 4));
        assert!(starts_low(AdapterKind::Software, 32));
    }

    #[test]
    fn memory_is_read() {
        let m = system_memory().expect("Windows reports memory");
        assert!(m > GB, "{m}");
    }
}
