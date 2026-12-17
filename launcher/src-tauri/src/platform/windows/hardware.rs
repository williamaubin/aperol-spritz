use crate::hardware::{GpuAdapter, Hardware};
#[cfg(test)]
#[path = "../linux/hardware.rs"]
mod linux_tests;

pub fn detect() -> Hardware {
    use windows::{
        Wdk::System::SystemServices::RtlGetVersion,
        Win32::{
            Graphics::Dxgi::{
                CreateDXGIFactory1, DXGI_ADAPTER_DESC1, DXGI_ADAPTER_FLAG_SOFTWARE,
                DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, IDXGIAdapter1, IDXGIDevice,
                IDXGIFactory1, IDXGIFactory6,
            },
            System::SystemInformation::OSVERSIONINFOW,
        },
        core::Interface,
    };

    let mut version = OSVERSIONINFOW {
        dwOSVersionInfoSize: std::mem::size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // Enumerate every real hardware adapter so the launcher can identify a distinct
    // secondary display GPU. Keep the preferred high-performance adapter first.
    let adapters = unsafe {
        CreateDXGIFactory1::<IDXGIFactory1>()
            .ok()
            .map(|factory| {
                let preferred = factory.cast::<IDXGIFactory6>().ok();
                // Keep the adapter and its descriptor together; the explicit type is
                // needed because the duplicate check reads fields before the first push.
                let mut list: Vec<(IDXGIAdapter1, DXGI_ADAPTER_DESC1)> = Vec::new();
                for index in 0u32.. {
                    let adapter = preferred.as_ref().map_or_else(
                        || factory.EnumAdapters1(index),
                        |f6| f6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                            index,
                            DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                        ),
                    );
                    let Ok(adapter) = adapter else { break };
                    let Ok(desc) = adapter.GetDesc1() else { continue };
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
                    if list.iter().any(|(_, existing)| {
                        format!(
                            "{:08x}:{:08x}",
                            existing.AdapterLuid.HighPart as u32,
                            existing.AdapterLuid.LowPart
                        ) == luid
                    }) {
                        continue;
                    }
                    list.push((adapter, desc));
                }
                list
            })
            .unwrap_or_default()
    };

    let os = if unsafe { RtlGetVersion(&mut version) }.is_ok() {
        let name = if version.dwBuildNumber >= 22000 { "Windows 11" } else { "Windows" };
        format!("{name} · {}.{}.{}", version.dwMajorVersion, version.dwMinorVersion, version.dwBuildNumber)
    } else {
        "Windows".into()
    };

    let driver = adapters.first().and_then(|(device, desc)| {
        let version = unsafe { device.CheckInterfaceSupport(&IDXGIDevice::IID) }.ok()? as u64;
        (version != 0).then(|| driver_version(desc.VendorId, version))
    });
    let gpus: Vec<GpuAdapter> = adapters
        .iter()
        .enumerate()
        .map(|(index, (_, desc))| GpuAdapter {
            index: index as u32,
            name: String::from_utf16_lossy(&desc.Description).trim_end_matches('\0').to_owned(),
            luid: format!("{:08x}:{:08x}", desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart),
            vram_bytes: desc.DedicatedVideoMemory,
            vendor_id: desc.VendorId,
            device_id: desc.DeviceId,
        })
        .collect();
    let primary = gpus.first();
    Hardware {
        arch: crate::hardware::architecture(primary.map(|a| a.name.as_str())),
        gpu: primary.map(|a| a.name.clone()),
        vendor_id: primary.map(|a| a.vendor_id),
        vram_bytes: primary.map(|a| a.vram_bytes),
        gpus,
        logical_cores: std::thread::available_parallelism().map_or(1, usize::from),
        os,
        driver,
    }
}

#[cfg(any(windows, test))]
fn driver_version(vendor: u32, version: u64) -> String {
    if vendor == 0x10de {
        let (major, minor) = crate::pcsetup::nvidia_version(version);
        return format!("{major}.{minor:02}");
    }
    let [a, b, c, d] = [48, 32, 16, 0].map(|shift| (version >> shift) & 0xffffu64);
    format!("UMD {a}.{b}.{c}.{d}")
}

#[test]
fn only_nvidia_uses_marketing_driver_numbers() {
    let version = (32u64 << 48) | (15 << 16) | 7216;
    assert_eq!(driver_version(0x10de, version), "572.16");
    assert_eq!(driver_version(0x1002, version), "UMD 32.0.15.7216");
}
