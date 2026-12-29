//! Which models suit this computer.
//!
//! Names and download sizes were read from ollama.com/library/qwen3.5 in December 2026. The
//! memory needs are estimates: download size, plus room for the text being worked on, plus
//! Windows and the browser.

const GIB: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModelSize {
    Small,
    Medium,
    Large,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelChoice {
    pub size: ModelSize,
    /// The name to give Ollama.
    pub name: &'static str,
    pub download_bytes: u64,
    /// Computer memory needed to run it without a graphics card.
    pub needs_ram: u64,
    /// A description for the person choosing.
    pub words: &'static str,
}

/// All three choices, smallest first. Nominal memory sizes are lowered a little, because a
/// computer sold with 8 GB reports somewhat less.
pub fn catalogue() -> Vec<ModelChoice> {
    vec![
        ModelChoice {
            size: ModelSize::Small,
            name: "qwen3.5:2b",
            download_bytes: 2_700_000_000,
            needs_ram: 7 * GIB,
            words: "Small and quick. Good for short summaries and simple questions. It makes \
                    more mistakes than the larger ones. Needs about 8 GB of memory.",
        },
        ModelChoice {
            size: ModelSize::Medium,
            name: "qwen3.5:4b",
            download_bytes: 3_400_000_000,
            needs_ram: 11 * GIB,
            words: "A good balance for most computers. Better at explaining, translating and \
                    comparing pages. Needs about 12 GB of memory.",
        },
        ModelChoice {
            size: ModelSize::Large,
            name: "qwen3.5:9b",
            download_bytes: 6_600_000_000,
            needs_ram: 15 * GIB,
            words: "The most capable, and the slowest. Best for long pages and for the \
                    step-by-step assistant. Needs about 16 GB of memory.",
        },
    ]
}

/// The choices this computer can run, smallest first; empty if it can run none. `vram` is
/// the memory of a separate graphics card: a model that fits there needs less of the rest.
pub fn recommend(total_ram_bytes: u64, vram: Option<u64>) -> Vec<ModelChoice> {
    catalogue()
        .into_iter()
        .filter(|choice| {
            let on_card = vram.is_some_and(|v| v >= choice.download_bytes + 3 * GIB / 2);
            total_ram_bytes >= choice.needs_ram || (on_card && total_ram_bytes >= 7 * GIB)
        })
        .collect()
}

/// The memory of this computer in bytes, if the system says.
#[cfg(windows)]
pub fn total_ram() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: the structure is plain numbers, so all zeros is a valid value.
    let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    status.dwLength = u32::try_from(std::mem::size_of::<MEMORYSTATUSEX>()).ok()?;
    // SAFETY: `status` is a live structure with its length filled in, as the call requires.
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    (ok != 0).then_some(status.ullTotalPhys)
}

/// The memory of this computer in bytes, if the system says.
#[cfg(not(windows))]
pub fn total_ram() -> Option<u64> {
    let info = std::fs::read_to_string("/proc/meminfo").ok()?;
    let line = info.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
    let kib: u64 = line.split_whitespace().next()?.parse().ok()?;
    kib.checked_mul(1024)
}
