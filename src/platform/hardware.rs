//! Layer 4 hardware probe: RAM totals, live free VRAM, iGPU detection, and
//! a pure model-sizing recommendation.
//!
//! Strict isolation: this module imports only `std` and `tokio` — never the
//! UI, application, service, database, or integrations layers.

use std::path::Path;
use std::time::Duration;

/// Short timeout for GPU query subprocesses so a missing or hung driver tool
/// never blocks the probe.
const GPU_QUERY_TIMEOUT: Duration = Duration::from_secs(2);

/// One detected GPU with live (current) free VRAM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GpuInfo {
    /// Human-readable GPU name (nvidia-smi query field or sysfs card id).
    pub name: String,
    /// Vendor identifier (`"NVIDIA"`, `"AMD"`, ...).
    pub vendor: String,
    /// Total VRAM in MiB.
    pub total_vram_mb: u64,
    /// Currently FREE VRAM in MiB (live reading, not total minus startup).
    pub free_vram_mb: u64,
    /// True for integrated graphics (APUs / shared-memory GPUs).
    pub integrated: bool,
}

/// Snapshot of machine memory and GPU capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SystemHardware {
    /// Total physical RAM in MiB.
    pub total_ram_mb: u64,
    /// Currently available RAM in MiB (Linux `MemAvailable`).
    pub available_ram_mb: u64,
    /// Detected GPUs (empty when none are visible).
    pub gpus: Vec<GpuInfo>,
}

impl SystemHardware {
    /// Highest live free VRAM across discrete GPUs; 0 when no discrete GPU
    /// reported usable memory.
    pub fn best_free_vram_mb(&self) -> u64 {
        self.gpus
            .iter()
            .filter(|gpu| !gpu.integrated)
            .map(|gpu| gpu.free_vram_mb)
            .max()
            .unwrap_or(0)
    }

    /// True when at least one non-integrated GPU was detected.
    pub fn has_discrete_gpu(&self) -> bool {
        self.gpus.iter().any(|gpu| !gpu.integrated)
    }
}

/// Coarse capability tier derived from RAM + live free VRAM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HardwareTier {
    /// Very little RAM: smallest models only, everything serialized.
    UltraLowRam,
    /// Usable RAM but no (or busy) GPU VRAM: CPU/RAM inference, `-ngl 0`.
    Constrained,
    /// Some free VRAM: partial offload only.
    TightVram,
    /// Plenty of free VRAM (or a large unified-memory machine): full offload.
    HighSpec,
}

/// Model preset + runtime knobs recommended for the probed machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardwareRecommendation {
    /// The detected capability tier.
    pub tier: HardwareTier,
    /// Catalog preset id to install (`"lite"`, `"balanced"`, `"quality"`).
    pub suggested_preset_id: &'static str,
    /// `llama-server -ngl` value (0 = CPU/RAM fallback, 99 = full offload).
    pub effective_ngl: u32,
    /// Run LLM and Whisper sequentially instead of concurrently.
    pub sequential_execution: bool,
    /// Human-readable explanation of the decision.
    pub reason: String,
}

/// Parse `/proc/meminfo` content into `(total_ram_mb, available_ram_mb)`.
///
/// Values are stored as kB and converted to MiB; missing fields yield 0.
pub fn parse_proc_meminfo(text: &str) -> (u64, u64) {
    let mut total_kb = 0_u64;
    let mut available_kb = 0_u64;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        match parts.next() {
            Some("MemTotal:") => total_kb = parts.next().unwrap_or("0").parse().unwrap_or(0),
            Some("MemAvailable:") => {
                available_kb = parts.next().unwrap_or("0").parse().unwrap_or(0)
            }
            _ => {}
        }
    }
    (total_kb / 1024, available_kb / 1024)
}

/// Parse `nvidia-smi --query-gpu=name,memory.total,memory.free
/// --format=csv,noheader,nounits` output into [`GpuInfo`] entries.
///
/// The GPU name may itself contain commas, so the two trailing numeric
/// fields are taken from the right; malformed lines are skipped.
pub fn parse_nvidia_smi_csv(text: &str) -> Vec<GpuInfo> {
    let mut gpus = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split(',').collect();
        if fields.len() < 3 {
            continue;
        }
        let Ok(total) = fields[fields.len() - 2].trim().parse::<u64>() else {
            continue;
        };
        let Ok(free) = fields[fields.len() - 1].trim().parse::<u64>() else {
            continue;
        };
        let name = fields[..fields.len() - 2].join(",").trim().to_owned();
        if name.is_empty() {
            continue;
        }
        gpus.push(GpuInfo {
            name,
            vendor: "NVIDIA".to_owned(),
            total_vram_mb: total,
            free_vram_mb: free.min(total),
            // nvidia-smi only reports discrete dGPUs on desktop hosts;
            // NVIDIA iGPUs (SoC parts) never appear in this query.
            integrated: false,
        });
    }
    gpus
}

/// Recommend a model preset and runtime knobs from a hardware snapshot.
///
/// Pure and fully unit-tested: busy-VRAM discrete GPUs (e.g. another agent
/// holding most VRAM) fall back to CPU/RAM inference with `-ngl 0`.
pub fn recommend_hardware(hw: &SystemHardware) -> HardwareRecommendation {
    if hw.total_ram_mb <= 4_500 || hw.available_ram_mb < 2_000 {
        return HardwareRecommendation {
            tier: HardwareTier::UltraLowRam,
            suggested_preset_id: "lite",
            effective_ngl: 0,
            sequential_execution: true,
            reason: format!("Low RAM ({} MB free) · CPU mode", hw.available_ram_mb),
        };
    }

    let free_vram = hw.best_free_vram_mb();
    if free_vram >= 8_000 {
        return HardwareRecommendation {
            tier: HardwareTier::HighSpec,
            suggested_preset_id: "quality",
            effective_ngl: 99,
            sequential_execution: false,
            reason: format!(
                "{:.1} GB free VRAM · GPU offload",
                free_vram as f32 / 1024.0
            ),
        };
    }
    if cfg!(target_os = "macos") && !hw.has_discrete_gpu() && hw.total_ram_mb >= 24_000 {
        return HardwareRecommendation {
            tier: HardwareTier::HighSpec,
            suggested_preset_id: "balanced",
            effective_ngl: 99,
            sequential_execution: false,
            reason: format!(
                "{:.0} GB unified memory · GPU offload",
                hw.total_ram_mb as f32 / 1024.0
            ),
        };
    }
    if free_vram >= 3_500 {
        return HardwareRecommendation {
            tier: HardwareTier::TightVram,
            suggested_preset_id: "balanced",
            effective_ngl: 20,
            sequential_execution: true,
            reason: format!(
                "{:.1} GB free VRAM · partial GPU offload",
                free_vram as f32 / 1024.0
            ),
        };
    }

    let preset = if hw.available_ram_mb >= 6_000 {
        "balanced"
    } else {
        "lite"
    };
    let reason = if hw.has_discrete_gpu() {
        format!("GPU VRAM busy ({free_vram} MB free) · CPU mode")
    } else {
        format!("{:.0} GB RAM · CPU mode", hw.total_ram_mb as f32 / 1024.0)
    };
    HardwareRecommendation {
        tier: HardwareTier::Constrained,
        suggested_preset_id: preset,
        effective_ngl: 0,
        sequential_execution: true,
        reason,
    }
}

/// Probe the machine: RAM totals plus live free VRAM from `nvidia-smi` and
/// AMD sysfs. Missing tools are silently ignored (their fields stay 0).
pub async fn probe_hardware() -> SystemHardware {
    let mut hw = SystemHardware::default();
    match std::env::consts::OS {
        "macos" => probe_macos_memory(&mut hw).await,
        "linux" => probe_linux_memory(&mut hw).await,
        _ => {}
    }
    hw.gpus.extend(probe_nvidia().await);
    hw.gpus.extend(probe_amd_sysfs());
    hw
}

async fn probe_linux_memory(hw: &mut SystemHardware) {
    if let Ok(text) = tokio::fs::read_to_string("/proc/meminfo").await {
        let (total, available) = parse_proc_meminfo(&text);
        hw.total_ram_mb = total;
        hw.available_ram_mb = available;
    }
}

async fn probe_macos_memory(hw: &mut SystemHardware) {
    if let Some(text) = run_capped("sysctl", ["-n", "hw.memsize"]).await {
        hw.total_ram_mb = text.trim().parse::<u64>().unwrap_or(0) / (1024 * 1024);
    }
    if let Some(text) = run_capped("sysctl", ["-n", "vm.page_free_count", "vm.page_size"]).await {
        let mut values = text
            .lines()
            .filter_map(|line| line.trim().parse::<u64>().ok());
        if let (Some(free_pages), Some(page_size)) = (values.next(), values.next()) {
            hw.available_ram_mb = free_pages.saturating_mul(page_size) / (1024 * 1024);
        }
    }
}

/// Run a short-lived helper binary with a hard timeout, returning stdout on
/// success. A missing binary, non-zero exit, or timeout all yield `None`.
async fn run_capped<const N: usize>(bin: &str, args: [&str; N]) -> Option<String> {
    let child = tokio::process::Command::new(bin)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let output = tokio::time::timeout(GPU_QUERY_TIMEOUT, child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    if output.status.success() {
        String::from_utf8(output.stdout).ok()
    } else {
        None
    }
}

async fn probe_nvidia() -> Vec<GpuInfo> {
    run_capped(
        "nvidia-smi",
        [
            "--query-gpu=name,memory.total,memory.free",
            "--format=csv,noheader,nounits",
        ],
    )
    .await
    .map(|text| parse_nvidia_smi_csv(&text))
    .unwrap_or_default()
}

/// Detect AMD GPUs through `/sys/class/drm/card*/device/mem_info_vram_*`.
///
/// AMD APUs report a small VRAM carveout while sharing system RAM, so cards
/// under 4 GiB are classified as integrated; free VRAM is total minus used.
fn probe_amd_sysfs() -> Vec<GpuInfo> {
    let mut gpus = Vec::new();
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        return gpus;
    };
    for entry in entries.flatten() {
        let card = entry.path();
        if card
            .file_name()
            .is_none_or(|name| !name.to_string_lossy().starts_with("card"))
        {
            continue;
        }
        let device = card.join("device");
        let Ok(total_bytes) = read_sysfs_u64(&device.join("mem_info_vram_total")) else {
            continue;
        };
        let used_bytes = read_sysfs_u64(&device.join("mem_info_vram_used")).unwrap_or(0);
        let total_mb = total_bytes / (1024 * 1024);
        if total_mb == 0 {
            continue;
        }
        let vendor = std::fs::read_to_string(device.join("vendor"))
            .map(|v| v.trim().to_owned())
            .unwrap_or_default();
        gpus.push(GpuInfo {
            name: format!("AMD GPU ({})", card.display()),
            vendor: if vendor == "0x1002" {
                "AMD".to_owned()
            } else {
                vendor
            },
            total_vram_mb: total_mb,
            free_vram_mb: total_mb.saturating_sub(used_bytes / (1024 * 1024)),
            integrated: total_mb < 4_096,
        });
    }
    gpus
}

fn read_sysfs_u64(path: &Path) -> Result<u64, std::io::Error> {
    let text = std::fs::read_to_string(path)?;
    let value = text
        .trim()
        .parse::<u64>()
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()))?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(vendor: &str, total: u64, free: u64, integrated: bool) -> GpuInfo {
        GpuInfo {
            name: format!("{vendor} test gpu"),
            vendor: vendor.to_owned(),
            total_vram_mb: total,
            free_vram_mb: free,
            integrated,
        }
    }

    #[test]
    fn parses_proc_meminfo_kib_into_mib() {
        let text = "MemTotal:       16377132 kB\n\
                    MemFree:          800000 kB\n\
                    MemAvailable:    9500000 kB\n";
        assert_eq!(parse_proc_meminfo(text), (15993, 9277));
        assert_eq!(parse_proc_meminfo("nothing useful here"), (0, 0));
    }

    #[test]
    fn parses_nvidia_smi_csv_with_names_and_skips_junk() {
        let text = "NVIDIA GeForce RTX 4060 Ti, 8118, 2244\n\
                    NVIDIA GeForce GTX 1080, 8192, 7000\n\
                    garbage line\n\
                    \n";
        let gpus = parse_nvidia_smi_csv(text);
        assert_eq!(gpus.len(), 2);
        assert_eq!(gpus[0].name, "NVIDIA GeForce RTX 4060 Ti");
        assert_eq!(gpus[0].total_vram_mb, 8118);
        assert_eq!(gpus[0].free_vram_mb, 2244);
        assert!(!gpus[0].integrated);
        assert_eq!(parse_nvidia_smi_csv(""), vec![]);
    }

    #[test]
    fn best_free_vram_ignores_integrated_gpus() {
        let hw = SystemHardware {
            total_ram_mb: 32_000,
            available_ram_mb: 20_000,
            gpus: vec![
                gpu("AMD", 512, 400, true),
                gpu("NVIDIA", 8_192, 1_900, false),
            ],
        };
        assert_eq!(hw.best_free_vram_mb(), 1_900);
        assert!(hw.has_discrete_gpu());
        assert_eq!(SystemHardware::default().best_free_vram_mb(), 0);
    }

    #[test]
    fn ultra_low_ram_picks_lite_with_zero_offload() {
        let rec = recommend_hardware(&SystemHardware {
            total_ram_mb: 4_000,
            available_ram_mb: 3_000,
            gpus: vec![],
        });
        assert_eq!(rec.tier, HardwareTier::UltraLowRam);
        assert_eq!(rec.suggested_preset_id, "lite");
        assert_eq!(rec.effective_ngl, 0);
        assert!(rec.sequential_execution);

        let tight_avail = recommend_hardware(&SystemHardware {
            total_ram_mb: 32_000,
            available_ram_mb: 1_999,
            gpus: vec![],
        });
        assert_eq!(tight_avail.tier, HardwareTier::UltraLowRam);
    }

    #[test]
    fn busy_dgpu_drops_to_cpu_fallback() {
        // Hermes/another process holds most of the GPU VRAM: free < 2500
        // while RAM is ample -> Constrained with -ngl 0.
        let rec = recommend_hardware(&SystemHardware {
            total_ram_mb: 16_000,
            available_ram_mb: 9_000,
            gpus: vec![gpu("NVIDIA", 8_192, 1_900, false)],
        });
        assert_eq!(rec.tier, HardwareTier::Constrained);
        assert_eq!(rec.suggested_preset_id, "balanced");
        assert_eq!(rec.effective_ngl, 0);
        assert!(rec.sequential_execution);

        let low_avail = recommend_hardware(&SystemHardware {
            total_ram_mb: 16_000,
            available_ram_mb: 5_000,
            gpus: vec![gpu("NVIDIA", 8_192, 100, false)],
        });
        assert_eq!(low_avail.suggested_preset_id, "lite");
        assert_eq!(low_avail.effective_ngl, 0);
    }

    #[test]
    fn tight_vram_offloads_partially() {
        let rec = recommend_hardware(&SystemHardware {
            total_ram_mb: 16_000,
            available_ram_mb: 12_000,
            gpus: vec![gpu("AMD", 6_144, 4_000, false)],
        });
        assert_eq!(rec.tier, HardwareTier::TightVram);
        assert_eq!(rec.suggested_preset_id, "balanced");
        assert_eq!(rec.effective_ngl, 20);
        assert!(rec.sequential_execution);
    }

    #[test]
    fn high_spec_covers_both_vram_and_unified_ram() {
        let vram = recommend_hardware(&SystemHardware {
            total_ram_mb: 32_000,
            available_ram_mb: 20_000,
            gpus: vec![gpu("NVIDIA", 24_000, 22_000, false)],
        });
        assert_eq!(vram.tier, HardwareTier::HighSpec);
        assert_eq!(vram.suggested_preset_id, "quality");
        assert_eq!(vram.effective_ngl, 99);
        assert!(!vram.sequential_execution);

        let unified = recommend_hardware(&SystemHardware {
            total_ram_mb: 24_576,
            available_ram_mb: 18_000,
            gpus: vec![],
        });
        assert_eq!(unified.suggested_preset_id, "balanced");
        if cfg!(target_os = "macos") {
            assert_eq!(unified.tier, HardwareTier::HighSpec);
            assert_eq!(unified.effective_ngl, 99);
        } else {
            // Linux/Windows systems with >=24 GB system RAM and no GPU are
            // CPU-only machines, not unified-memory Apple Silicon.
            assert_eq!(unified.tier, HardwareTier::Constrained);
            assert_eq!(unified.effective_ngl, 0);
        }

        // Regression: a desktop with >=24 GB system RAM AND a discrete GPU
        // whose VRAM is busy (e.g. 603 MB free on an RTX 2080 Ti) is NOT a
        // unified-memory machine and must fall back to CPU (-ngl 0).
        let busy_desktop = recommend_hardware(&SystemHardware {
            total_ram_mb: 32_768,
            available_ram_mb: 16_000,
            gpus: vec![gpu("NVIDIA GeForce RTX 2080 Ti", 11_264, 603, false)],
        });
        assert_eq!(busy_desktop.tier, HardwareTier::Constrained);
        assert_eq!(busy_desktop.effective_ngl, 0);
        assert_eq!(busy_desktop.suggested_preset_id, "balanced");
    }

    #[tokio::test]
    async fn run_capped_captures_stdout_from_spawned_child() {
        // Regression: Command::spawn inherits stdout unless Stdio::piped() is
        // set, which silently broke nvidia-smi probing.
        let out = run_capped("echo", ["rtx-probe-ok"]).await;
        assert_eq!(out.as_deref().map(str::trim), Some("rtx-probe-ok"));
    }
}
