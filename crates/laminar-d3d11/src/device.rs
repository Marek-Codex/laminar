//! D3D11 headless device creation and DXGI adapter LUID helpers.

use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;

/// Creates a standalone hardware D3D11.1+ device with BGRA support and returns
/// `(device, immediate_context, adapter_luid_i64)`.
pub fn create_headless_d3d11_device() -> Result<(ID3D11Device, ID3D11DeviceContext, i64), String> {
    let feature_levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
    let mut device: Option<ID3D11Device> = None;
    let mut context: Option<ID3D11DeviceContext> = None;
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&feature_levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .map_err(|e| format!("D3D11CreateDevice failed: {e}"))?;
    }
    let device = device.ok_or_else(|| "D3D11CreateDevice returned null device".to_string())?;
    let context = context.ok_or_else(|| "D3D11CreateDevice returned null context".to_string())?;
    let luid = device_adapter_luid(&device).unwrap_or(0);
    Ok((device, context, luid))
}

/// Queries the DXGI `AdapterLuid` packed as an `i64` for any `ID3D11Device`.
pub fn device_adapter_luid(device: &ID3D11Device) -> Option<i64> {
    let dxgi_dev: IDXGIDevice = device.cast().ok()?;
    let adapter = unsafe { dxgi_dev.GetAdapter().ok()? };
    let desc = unsafe { adapter.GetDesc().ok()? };
    let lo = desc.AdapterLuid.LowPart as u64;
    let hi = (desc.AdapterLuid.HighPart as u32) as u64;
    Some(((hi << 32) | lo) as i64)
}
