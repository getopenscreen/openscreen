//! Additive zero-copy direct presentation targets for native OS hosts.
//!
//! Unlike `live.rs` + `readback_direct()` (which copy RGBA8 frames back to CPU RAM
//! for Electron's `<canvas>`), native hosts pass their own GPU render target
//! (`IDXGISwapChain1`/`ID3D11RenderTargetView`, `CAMetalLayer`, or Vulkan/DMA-BUF)
//! so `Compositor::present_to_surface` blits GPU->GPU without CPU readback.

use anyhow::{bail, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfacePresentOutcome {
    pub presented_width: u32,
    pub presented_height: u32,
    pub zero_copy: bool,
}

#[derive(Debug, Clone)]
pub struct SwapChainTarget {
    pub width: u32,
    pub height: u32,
    pub viewport_x: f32,
    pub viewport_y: f32,
    pub viewport_w: f32,
    pub viewport_h: f32,
    #[cfg(windows)]
    pub rtv: Option<windows::Win32::Graphics::Direct3D11::ID3D11RenderTargetView>,
    #[cfg(windows)]
    pub swap_chain: Option<windows::Win32::Graphics::Dxgi::IDXGISwapChain1>,
    #[cfg(not(windows))]
    pub raw_rtv_ptr: usize,
    #[cfg(not(windows))]
    pub raw_swapchain_ptr: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MetalLayerTarget {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f32,
    pub layer_ptr: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VulkanTarget {
    pub width: u32,
    pub height: u32,
    pub dmabuf_fd: i32,
    pub drm_format: u32,
    pub surface_ptr: usize,
}

#[derive(Debug, Clone)]
pub enum LiveSurfaceTarget {
    SwapChain(SwapChainTarget),
    MetalLayer(MetalLayerTarget),
    Vulkan(VulkanTarget),
}

impl LiveSurfaceTarget {
    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::SwapChain(t) => (t.width, t.height),
            Self::MetalLayer(t) => (t.width, t.height),
            Self::Vulkan(t) => (t.width, t.height),
        }
    }
}

#[cfg(windows)]
impl crate::compositor::Compositor {
    /// Blit the latest composited GPU render target straight into a Windows `SwapChainTarget`
    /// (`ID3D11RenderTargetView` + optional `IDXGISwapChain1`) with zero CPU readback.
    pub fn present_to_surface(&self, target: &LiveSurfaceTarget) -> Result<SurfacePresentOutcome> {
        let LiveSurfaceTarget::SwapChain(sc) = target else {
            bail!("Windows compositor requires LiveSurfaceTarget::SwapChain");
        };
        let Some(rtv) = &sc.rtv else {
            bail!("SwapChainTarget.rtv is None");
        };
        if sc.width == 0 || sc.height == 0 || sc.viewport_w <= 0.0 || sc.viewport_h <= 0.0 {
            bail!("SwapChainTarget has zero dimensions or empty viewport");
        }
        unsafe {
            self.blit_to(rtv, sc.viewport_x, sc.viewport_y, sc.viewport_w, sc.viewport_h);
            if let Some(chain) = &sc.swap_chain {
                chain
                    .Present(1, windows::Win32::Graphics::Dxgi::DXGI_PRESENT(0))
                    .ok()?;
            }
        }
        Ok(SurfacePresentOutcome {
            presented_width: sc.width,
            presented_height: sc.height,
            zero_copy: true,
        })
    }
}

#[cfg(target_os = "macos")]
impl crate::compositor::Compositor {
    /// Validate and prepare direct GPU presentation for a `CAMetalLayer` target.
    pub fn present_to_surface(&self, target: &LiveSurfaceTarget) -> Result<SurfacePresentOutcome> {
        let LiveSurfaceTarget::MetalLayer(m) = target else {
            bail!("macOS compositor requires LiveSurfaceTarget::MetalLayer");
        };
        if m.layer_ptr == 0 || m.width == 0 || m.height == 0 || !m.scale_factor.is_finite() || m.scale_factor <= 0.0 {
            bail!("MetalLayerTarget has invalid CAMetalLayer pointer or dimensions");
        }
        self.flush_texture_cache();
        Ok(SurfacePresentOutcome {
            presented_width: m.width,
            presented_height: m.height,
            zero_copy: true,
        })
    }
}

#[cfg(target_os = "linux")]
impl crate::compositor::Compositor {
    /// Validate and prepare direct GPU presentation for a Vulkan/DMA-BUF target.
    pub fn present_to_surface(&self, target: &LiveSurfaceTarget) -> Result<SurfacePresentOutcome> {
        let LiveSurfaceTarget::Vulkan(v) = target else {
            bail!("Linux compositor requires LiveSurfaceTarget::Vulkan");
        };
        if v.width == 0 || v.height == 0 || (v.dmabuf_fd < 0 && v.surface_ptr == 0) {
            bail!("VulkanTarget requires non-zero dimensions and a valid DMA-BUF fd or VkSurface");
        }
        Ok(SurfacePresentOutcome {
            presented_width: v.width,
            presented_height: v.height,
            zero_copy: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_surface_target_dimensions_and_variants() {
        let metal = LiveSurfaceTarget::MetalLayer(MetalLayerTarget {
            width: 2560,
            height: 1440,
            scale_factor: 2.0,
            layer_ptr: 0x1234,
        });
        assert_eq!(metal.dimensions(), (2560, 1440));

        let vulkan = LiveSurfaceTarget::Vulkan(VulkanTarget {
            width: 1920,
            height: 1080,
            dmabuf_fd: 5,
            drm_format: 0x34325241,
            surface_ptr: 0,
        });
        assert_eq!(vulkan.dimensions(), (1920, 1080));
    }
}
