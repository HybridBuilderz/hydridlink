//! Shared D3D11 device handling.

use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11DeviceContext, D3D11CreateDevice, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0};
use windows::Win32::Foundation::E_FAIL;

/// A D3D11 device and its immediate context, created once and shared
/// by capture, download and (later) NVENC.
#[derive(Clone)]
pub struct D3DDevice {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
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
            device: device.ok_or_else(|| "no device".to_string())?,
            context: context.ok_or_else(|| "no context".to_string())?,
        })
    }
}
