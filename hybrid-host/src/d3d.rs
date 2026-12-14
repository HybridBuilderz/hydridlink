//! Shared D3D11 device handling.
//!
//! The immediate context is NOT thread-safe, so all context access
//! goes through `with_context`, which serialises it behind a mutex.

use std::sync::Mutex;

use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};

/// A D3D11 device and its immediate context, created once and shared
/// by capture, download and (later) NVENC.
pub struct D3DDevice {
    pub device: ID3D11Device,
    context: Mutex<Option<ID3D11DeviceContext>>,
}

impl D3DDevice {
    pub fn new() -> Result<Self, String> {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
            .map_err(|e| format!("D3D11CreateDevice: {e}"))?;
        }
        Ok(Self {
            device: device.ok_or("D3D11CreateDevice returned no device")?,
            context: Mutex::new(Some(
                context.ok_or("D3D11CreateDevice returned no context")?,
            )),
        })
    }

    /// Run `f` with the immediate context. Panics inside `f` poison the
    /// mutex; we recover from poisoning because the context itself is
    /// still perfectly usable.
    pub fn with_context<T>(
        &self,
        f: impl FnOnce(&ID3D11DeviceContext) -> T,
    ) -> Result<T, String> {
        match self.context.lock() {
            Ok(guard) => match guard.as_ref() {
                Some(ctx) => Ok(f(ctx)),
                None => Err("D3D11 context is unavailable".into()),
            },
            Err(poisoned) => match poisoned.into_inner().as_ref() {
                Some(ctx) => Ok(f(ctx)),
                None => Err("D3D11 context is unavailable".into()),
            },
        }
    }
}
