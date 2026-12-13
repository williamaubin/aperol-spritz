use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuAdapter {
    pub index: u32,
    pub name: String,
    pub luid: String,
    pub vram_bytes: usize,
    pub vendor_id: u32,
    pub device_id: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub gpu: Option<String>,
    pub vendor_id: Option<u32>,
    vram_bytes: Option<usize>,
    pub gpus: Vec<GpuAdapter>,
    logical_cores: usize,
    os: String,
}

#[cfg(windows)]
pub fn detect() -> Hardware {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Graphics::Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIFactory1, IDXGIFactory6,
            },
            System::SystemInformation::OSVERSIONINFOW,
        },
        core::Interface,
    };

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };

    let gpus: Vec<GpuAdapter> = unsafe {
        CreateDXGIFactory1::<IDXGIFactory1>()
            .ok()
            .map(|factory| {
                let preferred = factory.cast::<IDXGIFactory6>().ok();
                let mut list = Vec::new();
                for index in 0u32.. {
                    let adapter = preferred.as_ref().map_or_else(
                        || factory.EnumAdapters1(index),
                        |f6| {
                            f6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                                index,
                                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                            )
                        },
                    );
                    let Ok(adapter) = adapter else {
                        break;
                    };
                    let Ok(desc) = adapter.GetDesc1() else {
                        continue;
                    };
                    if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                        continue;
                    }
                    if desc.DedicatedVideoMemory == 0
                        && !matches!(desc.VendorId, 0x10de | 0x1002 | 0x8086)
                    {
                        continue;
                    }
                    let luid = format!(
                        "{:08x}:{:08x}",
                        desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart
                    );
                    if list.iter().any(|existing: &GpuAdapter| existing.luid == luid) {
                        continue;
                    }
                    let name = String::from_utf16_lossy(&desc.Description)
                        .trim_end_matches('\0')
                        .to_owned();
                    list.push(GpuAdapter {
                        index: list.len() as u32,
                        name,
                        luid,
                        vram_bytes: desc.DedicatedVideoMemory,
                        vendor_id: desc.VendorId,
                        device_id: desc.DeviceId,
                    });
                }
                list
            })
            .unwrap_or_default()
    };

    let os = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
        let name = if version.dwBuildNumber >= 22000 {
            "Windows 11"
        } else {
            "Windows"
        };
        format!(
            "{name} · {}.{}.{}",
            version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber
        )
    } else {
        "Windows".into()
    };

    let primary = gpus.first();
    Hardware {
        gpu: primary.map(|a| a.name.clone()),
        vendor_id: primary.map(|a| a.vendor_id),
        vram_bytes: primary.map(|a| a.vram_bytes),
        gpus,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os,
    }
}

#[cfg(not(windows))]
pub fn detect() -> Hardware {
    Hardware {
        gpu: None,
        vendor_id: None,
        vram_bytes: None,
        gpus: Vec::new(),
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os: std::env::consts::OS.to_owned(),
    }
}
