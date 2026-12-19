//! Portable Linux hardware encoder & DRM render-node selection logic (`EXP-P0-3`).
//!
//! Kept free of `#[cfg(target_os = "linux")]` and FFI calls so every probe order,
//! vendor-matching DRM sort, NVIDIA NVENC vs VAAPI precedence, H.264/H.265 codec
//! mapping, CPU-backend bypass, and `OPENSCREEN_EXPORT_ENCODER` override is
//! directly unit-tested on all three platforms (Windows, macOS, Linux).

use std::path::Path;

/// PCI vendor ID for NVIDIA GPUs (`0x10de`).
pub const PCI_VENDOR_NVIDIA: u32 = 0x10de;
/// PCI vendor ID for AMD GPUs (`0x1002`).
pub const PCI_VENDOR_AMD: u32 = 0x1002;
/// PCI vendor ID for Intel GPUs (`0x8086`).
pub const PCI_VENDOR_INTEL: u32 = 0x8086;

/// One encoder candidate in the Linux export probe plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinuxEncoderCandidate {
    /// Zero-copy Vulkan dmabuf -> DRM -> VAAPI hardware encode (`h264_vaapi` / `hevc_vaapi`).
    Vaapi(String),
    /// Hardware NVENC encode fed from the GPU readback ring on `EncodeWorker` (`h264_nvenc` / `hevc_nvenc`).
    Nvenc(String),
    /// Software (or custom forced) encoder fed from the GPU readback ring (`libopenh264` / `libkvazaar`).
    Software(String),
}

impl LinuxEncoderCandidate {
    pub fn name(&self) -> &str {
        match self {
            Self::Vaapi(n) | Self::Nvenc(n) | Self::Software(n) => n.as_str(),
        }
    }

    pub fn is_vaapi(&self) -> bool {
        matches!(self, Self::Vaapi(_))
    }

    pub fn is_nvenc(&self) -> bool {
        matches!(self, Self::Nvenc(_))
    }
}

/// Extract the numeric index from a DRM render node filename (`"renderD128"` -> `Some(128)`).
pub fn parse_drm_render_node_index(file_name: &str) -> Option<u32> {
    let suffix = file_name.strip_prefix("renderD")?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    suffix.parse::<u32>().ok()
}

/// Parse a Linux sysfs PCI vendor string (e.g. `"0x1002\n"` or `"0x8086"`).
pub fn parse_sysfs_pci_vendor(raw: &str) -> Option<u32> {
    let trimmed = raw.trim();
    let hex = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.is_empty() {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

/// Sort discovered `(node_path, optional_pci_vendor)` entries so that:
/// 1. Nodes matching `preferred_vendor` (the active Vulkan adapter's PCI vendor) come first,
///    avoiding cross-GPU dmabuf import failures on hybrid laptops (`renderD129` AMD/Intel vs
///    `renderD128` other GPU).
/// 2. Ties are broken by numeric `renderD<N>` index ascending (`renderD128` before `renderD129`),
///    then lexicographically.
pub fn order_drm_render_nodes(
    mut nodes: Vec<(String, Option<u32>)>,
    preferred_vendor: Option<u32>,
) -> Vec<String> {
    nodes.sort_by(|(path_a, vendor_a), (path_b, vendor_b)| {
        let match_a = preferred_vendor.is_some() && *vendor_a == preferred_vendor;
        let match_b = preferred_vendor.is_some() && *vendor_b == preferred_vendor;
        let idx_a = Path::new(path_a)
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(parse_drm_render_node_index)
            .unwrap_or(u32::MAX);
        let idx_b = Path::new(path_b)
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(parse_drm_render_node_index)
            .unwrap_or(u32::MAX);
        // `true` sorts before `false` (`!match_a` vs `!match_b`).
        (!match_a)
            .cmp(&(!match_b))
            .then_with(|| idx_a.cmp(&idx_b))
            .then_with(|| path_a.cmp(path_b))
    });
    nodes.into_iter().map(|(path, _)| path).collect()
}

/// Enumerate `renderD*` nodes under `dri_dir` (normally `/dev/dri`) and read their PCI
/// vendor IDs from `sys_drm_dir/<name>/device/vendor` (normally `/sys/class/drm`).
///
/// Falls back to `["/dev/dri/renderD128"]` only when `dri_dir` cannot be read at all
/// (e.g. restricted sandbox where directory listing fails while direct open succeeds).
pub fn enumerate_drm_render_nodes_in(
    dri_dir: &Path,
    sys_drm_dir: &Path,
    preferred_vendor: Option<u32>,
) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dri_dir) else {
        return vec!["/dev/dri/renderD128".to_string()];
    };
    let mut nodes: Vec<(String, Option<u32>)> = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if parse_drm_render_node_index(name).is_none() {
            continue;
        }
        let vendor_path = sys_drm_dir.join(name).join("device").join("vendor");
        let vendor = std::fs::read_to_string(vendor_path)
            .ok()
            .and_then(|raw| parse_sysfs_pci_vendor(&raw));
        let full = format!("{}/{name}", dri_dir.to_string_lossy().trim_end_matches('/'));
        nodes.push((full, vendor));
    }
    order_drm_render_nodes(nodes, preferred_vendor)
}

/// Enumerate `/dev/dri/renderD*` nodes on Linux, prioritizing nodes whose PCI vendor
/// matches `preferred_vendor`.
pub fn enumerate_drm_render_nodes(preferred_vendor: Option<u32>) -> Vec<String> {
    enumerate_drm_render_nodes_in(
        Path::new("/dev/dri"),
        Path::new("/sys/class/drm"),
        preferred_vendor,
    )
}

/// Build the ordered Linux encoder probe plan for an export.
///
/// - When `forced` (`OPENSCREEN_EXPORT_ENCODER`) is set, ONLY that exact encoder is tried
///   (no silent fallback that would hide diagnostic intent).
/// - When `gpu_is_cpu` (Mesa lavapipe / software rasterizer), hardware encoders are skipped
///   in favor of the LGPL software encoder (`libopenh264` / `libkvazaar`), matching Windows WARP.
/// - When the active Vulkan adapter is NVIDIA (`0x10de`), `h264_nvenc` / `hevc_nvenc` is probed
///   FIRST before VAAPI -> software (eliminating the 4–8x `libopenh264` fallback on Linux NVIDIA).
/// - Otherwise (AMD/Intel VAAPI hosts), zero-copy VAAPI (`h264_vaapi` / `hevc_vaapi`) is probed
///   first; if `nvidia_present` (e.g. hybrid system with `/dev/nvidiactl`), NVENC is tried next,
///   before falling back cleanly to software (`libopenh264` / `libkvazaar`).
pub fn linux_encoder_probe_order(
    codec_is_h265: bool,
    gpu_is_cpu: bool,
    adapter_vendor: Option<u32>,
    nvidia_present: bool,
    forced: Option<&str>,
) -> Vec<LinuxEncoderCandidate> {
    if let Some(raw) = forced.map(str::trim).filter(|s| !s.is_empty()) {
        return vec![classify_encoder_name(raw)];
    }

    let (vaapi_name, nvenc_name, sw_name) = if codec_is_h265 {
        ("hevc_vaapi", "hevc_nvenc", "libkvazaar")
    } else {
        ("h264_vaapi", "h264_nvenc", "libopenh264")
    };

    if gpu_is_cpu {
        return vec![LinuxEncoderCandidate::Software(sw_name.to_string())];
    }

    let adapter_is_nvidia = adapter_vendor == Some(PCI_VENDOR_NVIDIA);
    let mut plan = Vec::with_capacity(3);
    if adapter_is_nvidia {
        plan.push(LinuxEncoderCandidate::Nvenc(nvenc_name.to_string()));
        plan.push(LinuxEncoderCandidate::Vaapi(vaapi_name.to_string()));
    } else {
        plan.push(LinuxEncoderCandidate::Vaapi(vaapi_name.to_string()));
        if nvidia_present {
            plan.push(LinuxEncoderCandidate::Nvenc(nvenc_name.to_string()));
        }
    }
    plan.push(LinuxEncoderCandidate::Software(sw_name.to_string()));
    plan
}

fn classify_encoder_name(name: &str) -> LinuxEncoderCandidate {
    if name.ends_with("_vaapi") {
        LinuxEncoderCandidate::Vaapi(name.to_string())
    } else if name.ends_with("_nvenc") {
        LinuxEncoderCandidate::Nvenc(name.to_string())
    } else {
        LinuxEncoderCandidate::Software(name.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_drm_render_nodes_and_rejects_cards_or_junk() {
        assert_eq!(parse_drm_render_node_index("renderD128"), Some(128));
        assert_eq!(parse_drm_render_node_index("renderD129"), Some(129));
        assert_eq!(parse_drm_render_node_index("renderD135"), Some(135));
        assert_eq!(parse_drm_render_node_index("card0"), None);
        assert_eq!(parse_drm_render_node_index("renderD"), None);
        assert_eq!(parse_drm_render_node_index("renderD12a"), None);
        assert_eq!(parse_drm_render_node_index("by-path"), None);
    }

    #[test]
    fn parses_sysfs_hex_vendor_ids() {
        assert_eq!(parse_sysfs_pci_vendor("0x10de\n"), Some(PCI_VENDOR_NVIDIA));
        assert_eq!(parse_sysfs_pci_vendor("0x1002"), Some(PCI_VENDOR_AMD));
        assert_eq!(parse_sysfs_pci_vendor("0X8086\r\n"), Some(PCI_VENDOR_INTEL));
        assert_eq!(parse_sysfs_pci_vendor(""), None);
        assert_eq!(parse_sysfs_pci_vendor("invalid"), None);
    }

    #[test]
    fn orders_matching_vulkan_vendor_render_node_before_renderd128() {
        // Hybrid laptop: Intel on renderD128, AMD on renderD129, Vulkan selected AMD.
        let ordered = order_drm_render_nodes(
            vec![
                ("/dev/dri/renderD128".into(), Some(PCI_VENDOR_INTEL)),
                ("/dev/dri/renderD129".into(), Some(PCI_VENDOR_AMD)),
                ("/dev/dri/renderD130".into(), Some(PCI_VENDOR_NVIDIA)),
            ],
            Some(PCI_VENDOR_AMD),
        );
        assert_eq!(
            ordered,
            vec![
                "/dev/dri/renderD129",
                "/dev/dri/renderD128",
                "/dev/dri/renderD130",
            ]
        );
    }

    #[test]
    fn enumerates_render_nodes_from_filesystem_with_sysfs_vendor_priority() {
        let base = std::env::temp_dir().join(format!(
            "openscreen-drm-probe-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let dri = base.join("dri");
        let sys = base.join("sys_drm");
        std::fs::create_dir_all(&dri).unwrap();
        std::fs::create_dir_all(sys.join("renderD128").join("device")).unwrap();
        std::fs::create_dir_all(sys.join("renderD129").join("device")).unwrap();
        std::fs::write(dri.join("card0"), b"").unwrap();
        std::fs::write(dri.join("renderD128"), b"").unwrap();
        std::fs::write(dri.join("renderD129"), b"").unwrap();
        std::fs::write(dri.join("controlD64"), b"").unwrap();
        std::fs::write(sys.join("renderD128").join("device").join("vendor"), "0x10de\n").unwrap();
        std::fs::write(sys.join("renderD129").join("device").join("vendor"), "0x8086\n").unwrap();

        let intel_first = enumerate_drm_render_nodes_in(&dri, &sys, Some(PCI_VENDOR_INTEL));
        assert_eq!(intel_first.len(), 2);
        assert!(intel_first[0].ends_with("/renderD129"));
        assert!(intel_first[1].ends_with("/renderD128"));

        let default_order = enumerate_drm_render_nodes_in(&dri, &sys, None);
        assert!(default_order[0].ends_with("/renderD128"));
        assert!(default_order[1].ends_with("/renderD129"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn linux_probe_prefers_nvenc_on_nvidia_vaapi_on_amd_intel_and_software_on_cpu() {
        // NVIDIA primary adapter -> NVENC first for both H.264 and H.265.
        assert_eq!(
            linux_encoder_probe_order(false, false, Some(PCI_VENDOR_NVIDIA), true, None),
            vec![
                LinuxEncoderCandidate::Nvenc("h264_nvenc".into()),
                LinuxEncoderCandidate::Vaapi("h264_vaapi".into()),
                LinuxEncoderCandidate::Software("libopenh264".into()),
            ]
        );
        assert_eq!(
            linux_encoder_probe_order(true, false, Some(PCI_VENDOR_NVIDIA), true, None),
            vec![
                LinuxEncoderCandidate::Nvenc("hevc_nvenc".into()),
                LinuxEncoderCandidate::Vaapi("hevc_vaapi".into()),
                LinuxEncoderCandidate::Software("libkvazaar".into()),
            ]
        );

        // AMD/Intel primary adapter without NVIDIA -> VAAPI -> software.
        assert_eq!(
            linux_encoder_probe_order(false, false, Some(PCI_VENDOR_AMD), false, None),
            vec![
                LinuxEncoderCandidate::Vaapi("h264_vaapi".into()),
                LinuxEncoderCandidate::Software("libopenh264".into()),
            ]
        );
        assert_eq!(
            linux_encoder_probe_order(true, false, Some(PCI_VENDOR_INTEL), false, None),
            vec![
                LinuxEncoderCandidate::Vaapi("hevc_vaapi".into()),
                LinuxEncoderCandidate::Software("libkvazaar".into()),
            ]
        );

        // Hybrid Intel/AMD primary + secondary NVIDIA -> VAAPI -> NVENC -> software.
        assert_eq!(
            linux_encoder_probe_order(false, false, Some(PCI_VENDOR_INTEL), true, None),
            vec![
                LinuxEncoderCandidate::Vaapi("h264_vaapi".into()),
                LinuxEncoderCandidate::Nvenc("h264_nvenc".into()),
                LinuxEncoderCandidate::Software("libopenh264".into()),
            ]
        );

        // CPU / lavapipe backend skips HW encoders completely.
        assert_eq!(
            linux_encoder_probe_order(false, true, None, true, None),
            vec![LinuxEncoderCandidate::Software("libopenh264".into())]
        );
        assert_eq!(
            linux_encoder_probe_order(true, true, None, false, None),
            vec![LinuxEncoderCandidate::Software("libkvazaar".into())]
        );

        // Explicit OPENSCREEN_EXPORT_ENCODER override tries ONLY the requested encoder.
        assert_eq!(
            linux_encoder_probe_order(false, false, Some(PCI_VENDOR_AMD), false, Some("h264_nvenc")),
            vec![LinuxEncoderCandidate::Nvenc("h264_nvenc".into())]
        );
        assert_eq!(
            linux_encoder_probe_order(true, true, None, false, Some("hevc_vaapi")),
            vec![LinuxEncoderCandidate::Vaapi("hevc_vaapi".into())]
        );
        assert_eq!(
            linux_encoder_probe_order(false, false, Some(PCI_VENDOR_NVIDIA), true, Some("libopenh264")),
            vec![LinuxEncoderCandidate::Software("libopenh264".into())]
        );
    }
}
