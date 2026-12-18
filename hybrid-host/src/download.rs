//! CPU download of D3D11 textures (development path only).
//!
//! The NVENC production path consumes the GPU texture directly and
//! never runs this code. Kept isolated so it cannot be mistaken for
//! the production pipeline.

use std::sync::Mutex;

use windows::Win32::Graphics::Direct3D11::{
    ID3D11Texture2D, D3D11_CPU_ACCESS_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::d3d::D3DDevice;

/// Reusable staging resources for one frame size.
pub struct Downloader {
    staging: Mutex<Option<(u32, u32, ID3D11Texture2D)>>,
}

impl Downloader {
    pub fn new() -> Self {
        Self {
            staging: Mutex::new(None),
        }
    }

    /// Download a texture as tightly packed BGRA8 rows.
    pub fn download_bgra(
        &self,
        gpu: &D3DDevice,
        texture: &ID3D11Texture2D,
        _width: u32,
        _height: u32,
    ) -> Result<Vec<u8>, String> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            texture.GetDesc(&mut desc);
        }

        let staging = {
            // Recover from poisoning: the contained data is just a
            // cached texture, always safe to keep using.
            let mut guard = match self.staging.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let needs_new = match guard.as_ref() {
                Some((w, h, _)) => *w != desc.Width || *h != desc.Height,
                None => true,
            };
            if needs_new {
                let staging_desc = D3D11_TEXTURE2D_DESC {
                    Width: desc.Width,
                    Height: desc.Height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut staging: Option<ID3D11Texture2D> = None;
                unsafe {
                    gpu.device
                        .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                        .map_err(|e| format!("CreateTexture2D(staging): {e}"))?;
                }
                *guard = Some((
                    desc.Width,
                    desc.Height,
                    staging.ok_or("staging texture not created")?,
                ));
            }
            guard
                .as_ref()
                .map(|(_, _, t)| t.clone())
                .ok_or("no staging")?
        };

        let mut out = vec![0u8; desc.Width as usize * desc.Height as usize * 4];
        gpu.with_context(|ctx| -> Result<(), String> {
            unsafe {
                ctx.CopyResource(&staging, texture);
                let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
                ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                    .map_err(|e| format!("Map: {e}"))?;

                let w_bytes = desc.Width as usize * 4;
                let row_pitch = mapped.RowPitch as usize;
                let src = std::slice::from_raw_parts(
                    mapped.pData as *const u8,
                    row_pitch * (desc.Height as usize - 1) + w_bytes,
                );
                for y in 0..desc.Height as usize {
                    let src_row = &src[y * row_pitch..y * row_pitch + w_bytes];
                    out[y * w_bytes..(y + 1) * w_bytes].copy_from_slice(src_row);
                }

                ctx.Unmap(&staging, 0);
            }
            Ok(())
        })??;
        Ok(out)
    }
}
