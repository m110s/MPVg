//! Direct3D 11 target for mpv's render API (Windows; mpv ≥ 0.42, `render_d3d11.h`).
//!
//! The first choice on Windows: GPUI itself draws with Direct3D 11, so it works
//! wherever the app's window works — also in virtual machines and over Remote Desktop,
//! where the only OpenGL is Microsoft's 1.1 software one (mpv needs 2.1 → "not
//! supported"). There D3D11 runs on WARP (software), elsewhere on the GPU, with direct
//! d3d11va hardware decoding on the same device.
//!
//! mpv renders into a texture the size of the video area; it is copied to a staging
//! texture and read back (BGRA, rows top to bottom), like the GL path does with
//! glReadPixels.

use std::ffi::c_void;
use std::ptr::null_mut;
use winapi::shared::dxgi::{IDXGIAdapter, IDXGIDevice, DXGI_ADAPTER_DESC};
use winapi::shared::dxgiformat::DXGI_FORMAT_B8G8R8A8_UNORM;
use winapi::shared::dxgitype::DXGI_SAMPLE_DESC;
use winapi::shared::winerror::{FAILED, SUCCEEDED};
use winapi::um::d3d11::*;
use winapi::um::d3dcommon::{D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use winapi::Interface as _;

pub struct D3d11 {
    device: *mut ID3D11Device,
    context: *mut ID3D11DeviceContext,
    /// Render target (mpv draws here) and its CPU-readable copy
    target: *mut ID3D11Texture2D,
    staging: *mut ID3D11Texture2D,
    size: (u32, u32),
    /// "NVIDIA GeForce …" or "Microsoft Basic Render Driver" (WARP), for the log
    pub adapter: String,
}

unsafe fn release<T>(p: &mut *mut T) {
    if !p.is_null() {
        (*(*p as *mut winapi::um::unknwnbase::IUnknown)).Release();
        *p = null_mut();
    }
}

impl D3d11 {
    /// GPU device, or WARP (software) when there is no usable GPU driver
    pub fn new() -> Result<Self, String> {
        let mut last = 0;
        for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            match unsafe { Self::create(driver) } {
                Ok(d) => return Ok(d),
                Err(hr) => last = hr,
            }
        }
        Err(format!("D3D11CreateDevice failed (0x{:08x})", last as u32))
    }

    unsafe fn create(driver: D3D_DRIVER_TYPE) -> Result<Self, i32> {
        let mut device = null_mut();
        let mut context = null_mut();
        // Not SINGLETHREADED: mpv decodes with d3d11va on this device from its own thread
        let hr = D3D11CreateDevice(
            null_mut(),
            driver,
            null_mut(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            std::ptr::null(),
            0,
            D3D11_SDK_VERSION,
            &mut device,
            null_mut(),
            &mut context,
        );
        if FAILED(hr) || device.is_null() || context.is_null() {
            return Err(hr);
        }
        let adapter = adapter_name(device).unwrap_or_else(|| {
            if driver == D3D_DRIVER_TYPE_WARP { "WARP (software)".into() } else { "unknown adapter".into() }
        });
        Ok(Self { device, context, target: null_mut(), staging: null_mut(), size: (0, 0), adapter })
    }

    /// `ID3D11Device*` for `mpv_d3d11_init_params`
    pub fn device_ptr(&self) -> *mut c_void {
        self.device as *mut c_void
    }

    /// Texture mpv renders into, (re)created for this size
    pub fn target(&mut self, w: u32, h: u32) -> Result<*mut c_void, String> {
        if self.size != (w, h) || self.target.is_null() {
            unsafe {
                release(&mut self.target);
                release(&mut self.staging);
                let mut desc = D3D11_TEXTURE2D_DESC {
                    Width: w,
                    Height: h,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    Usage: D3D11_USAGE_DEFAULT,
                    BindFlags: D3D11_BIND_RENDER_TARGET,
                    CPUAccessFlags: 0,
                    MiscFlags: 0,
                };
                let hr = (*self.device).CreateTexture2D(&desc, std::ptr::null(), &mut self.target);
                if FAILED(hr) {
                    return Err(format!("CreateTexture2D (target) failed (0x{:08x})", hr as u32));
                }
                desc.Usage = D3D11_USAGE_STAGING;
                desc.BindFlags = 0;
                desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
                let hr = (*self.device).CreateTexture2D(&desc, std::ptr::null(), &mut self.staging);
                if FAILED(hr) {
                    release(&mut self.target);
                    return Err(format!("CreateTexture2D (staging) failed (0x{:08x})", hr as u32));
                }
            }
            self.size = (w, h);
        }
        Ok(self.target as *mut c_void)
    }

    /// Copies the rendered texture into `bgra` (w × h × 4, rows top to bottom)
    pub fn read(&mut self, bgra: &mut [u8]) -> Result<(), String> {
        let (w, h) = self.size;
        let row = w as usize * 4;
        unsafe {
            (*self.context).CopyResource(self.staging as *mut ID3D11Resource, self.target as *mut ID3D11Resource);
            let mut mapped: D3D11_MAPPED_SUBRESOURCE = std::mem::zeroed();
            // Waits for the GPU to finish the copy
            let hr = (*self.context).Map(self.staging as *mut ID3D11Resource, 0, D3D11_MAP_READ, 0, &mut mapped);
            if FAILED(hr) {
                return Err(format!("Map failed (0x{:08x})", hr as u32));
            }
            let src = mapped.pData as *const u8;
            let pitch = mapped.RowPitch as usize;
            for y in 0..h as usize {
                std::ptr::copy_nonoverlapping(src.add(y * pitch), bgra.as_mut_ptr().add(y * row), row);
            }
            (*self.context).Unmap(self.staging as *mut ID3D11Resource, 0);
        }
        Ok(())
    }
}

impl Drop for D3d11 {
    fn drop(&mut self) {
        unsafe {
            release(&mut self.staging);
            release(&mut self.target);
            release(&mut self.context);
            release(&mut self.device);
        }
    }
}

unsafe fn adapter_name(device: *mut ID3D11Device) -> Option<String> {
    let mut dxgi: *mut IDXGIDevice = null_mut();
    let hr = (*device).QueryInterface(&IDXGIDevice::uuidof(), &mut dxgi as *mut _ as *mut *mut winapi::ctypes::c_void);
    if !SUCCEEDED(hr) || dxgi.is_null() {
        return None;
    }
    let mut adapter: *mut IDXGIAdapter = null_mut();
    let hr = (*dxgi).GetAdapter(&mut adapter);
    release(&mut dxgi);
    if !SUCCEEDED(hr) || adapter.is_null() {
        return None;
    }
    let mut desc: DXGI_ADAPTER_DESC = std::mem::zeroed();
    let hr = (*adapter).GetDesc(&mut desc);
    release(&mut adapter);
    if !SUCCEEDED(hr) {
        return None;
    }
    let len = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
    Some(String::from_utf16_lossy(&desc.Description[..len]))
}
