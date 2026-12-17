//! Optional dynamic loader for `vodka_mgpu_offload.dll` (v4).
//! When `LARP_OFFLOAD_MODE` or `LARP_OFFLOAD_GPU_LUID` are unset/off, nothing
//! is loaded and the single-GPU path runs completely untouched.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D12::{
    D3D_ROOT_SIGNATURE_VERSION_1, D3D12_COMMAND_LIST_TYPE_COPY, D3D12_COMMAND_QUEUE_DESC,
    D3D12_COMMAND_QUEUE_FLAG_NONE, D3D12_COMMAND_QUEUE_PRIORITY_HIGH,
    D3D12_COMPARISON_FUNC_NEVER, D3D12_COMPUTE_PIPELINE_STATE_DESC,
    D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
    D3D12_DESCRIPTOR_HEAP_DESC, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_DESCRIPTOR_RANGE,
    D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND, D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
    D3D12_DESCRIPTOR_RANGE_TYPE_UAV, D3D12_FENCE_FLAG_NONE, D3D12_FILTER_MIN_MAG_MIP_LINEAR,
    D3D12_GPU_DESCRIPTOR_HANDLE, D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RESOURCE_BARRIER,
    D3D12_RESOURCE_BARRIER_0, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
    D3D12_RESOURCE_BARRIER_FLAG_NONE, D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
    D3D12_RESOURCE_BARRIER_TYPE_UAV, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_FLAG_NONE, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATES, D3D12_RESOURCE_TRANSITION_BARRIER, D3D12_RESOURCE_UAV_BARRIER,
    D3D12_ROOT_CONSTANTS,
    D3D12_ROOT_DESCRIPTOR_TABLE, D3D12_ROOT_PARAMETER, D3D12_ROOT_PARAMETER_0,
    D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    D3D12_ROOT_SIGNATURE_DESC, D3D12_ROOT_SIGNATURE_FLAG_NONE, D3D12_SHADER_BYTECODE,
    D3D12_SHADER_RESOURCE_VIEW_DESC, D3D12_SHADER_RESOURCE_VIEW_DESC_0,
    D3D12_SHADER_VISIBILITY_ALL, D3D12_SRV_DIMENSION_TEXTURE2D, D3D12_STATIC_SAMPLER_DESC,
    D3D12_TEX2D_SRV, D3D12_TEX2D_UAV, D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
    D3D12_TEXTURE_COPY_LOCATION, D3D12_TEXTURE_COPY_LOCATION_0,
    D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
    D3D12_UAV_DIMENSION_TEXTURE2D, D3D12_UNORDERED_ACCESS_VIEW_DESC,
    D3D12_UNORDERED_ACCESS_VIEW_DESC_0, D3D12SerializeRootSignature, ID3D12CommandAllocator,
    ID3D12CommandList, ID3D12CommandQueue, ID3D12DescriptorHeap, ID3D12Device, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12PipelineState, ID3D12Resource, ID3D12RootSignature,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_TYPELESS, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_R8G8B8A8_TYPELESS, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R10G10B10A2_TYPELESS,
    DXGI_FORMAT_R10G10B10A2_UNORM, DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R16G16_TYPELESS,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16G16B16A16_TYPELESS, DXGI_FORMAT_R32_FLOAT,
    DXGI_FORMAT_R32_TYPELESS, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_FORMAT_R32G32B32A32_TYPELESS,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, IDXGISwapChain3};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::{HRESULT, Interface, s};

pub const MODE_UPSCALING_FSR: u32 = 1 << 0;
pub const MODE_FRAMEGEN_FSR: u32 = 1 << 1;
pub const MODE_FRAMEGEN_XESS: u32 = 1 << 2;
pub const MODE_UPSCALING_XESS: u32 = 1 << 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SecondarySrKind {
    None,
    XeSS,
    Fsr,
}

#[derive(Clone, Copy)]
pub(crate) struct SrFrameMeta {
    pub(crate) vectors_scale: [f32; 2],
    pub(crate) jitter: [f32; 2],
    pub(crate) vectors_jittered: bool,
    pub(crate) planes: [f32; 2],
    pub(crate) fov: f32,
    pub(crate) depth_inverted: bool,
    pub(crate) reset: bool,
}

static XESS_FG_REQUESTED: AtomicBool = AtomicBool::new(false);

const EXPECTED_ABI: u32 = 6;
const RING_LEN: usize = 3;
/// Strict cap `< RING_LEN` so the async GPU 2 present worker can never alias a ring slot
/// that `begin_frame()` is about to acquire on GPU 1.
const MAX_ASYNC_IN_FLIGHT: usize = 2;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SlotInfo {
    pub primary_buffer: *mut c_void,
    pub footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct SecondaryStats {
    pub active: u32,
    pub busy_pct: f32,
    pub pass_ms: f32,
    pub vram_used_bytes: u64,
    pub vram_budget_bytes: u64,
    pub frames_processed: u64,
    pub pcie_mb_per_frame: f32,
}

type SrRecordCb = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    *mut c_void,
) -> i32;

type FgRecordCb = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
) -> i32;

type OverlayRecordCb =
    unsafe extern "C" fn(*mut c_void, *mut c_void, u32, u32, u32, *mut c_void);

type FnAbi = extern "C" fn() -> u32;
type FnSetUpscale = extern "C" fn(f32) -> i32;
type FnLastErr = unsafe extern "C" fn(*mut c_char, usize) -> usize;
type FnInit = unsafe extern "C" fn(*mut c_void, *const c_char, u32, *mut c_char, usize) -> i32;
type FnMode = extern "C" fn() -> u32;
type FnSecDev = extern "C" fn() -> *mut c_void;
type FnSecQueue = extern "C" fn() -> *mut c_void;
type FnWaitIdle = extern "C" fn() -> i32;
type FnStats = unsafe extern "C" fn(*mut SecondaryStats) -> i32;
type FnBeginFrame = unsafe extern "C" fn(*mut u32) -> i32;
type FnAcquireRing = unsafe extern "C" fn(u32, u32, u32, u32, u32, u32, *mut SlotInfo) -> i32;
type FnAllocCross = unsafe extern "C" fn(u32, u32, u32, u32, *mut u64, *mut SlotInfo) -> i32;
type FnFreeCross = extern "C" fn(u64) -> i32;
type FnSignalPrimary = unsafe extern "C" fn(*mut c_void, *mut u64) -> i32;
type FnSubmitPlain = unsafe extern "C" fn(
    u32,
    *mut c_void,
    u64,
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    f32,
    Option<OverlayRecordCb>,
    *mut c_void,
    *mut i32,
) -> i32;
type FnSubmitUpscale = unsafe extern "C" fn(
    u32,
    *mut c_void,
    u64,
    u64,
    u64,
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    f32,
    Option<SrRecordCb>,
    *mut c_void,
    Option<OverlayRecordCb>,
    *mut c_void,
    *mut i32,
) -> i32;
type FnSubmitFg = unsafe extern "C" fn(
    u32,
    *mut c_void,
    u64,
    u64,
    u64,
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    f32,
    Option<SrRecordCb>,
    *mut c_void,
    Option<FgRecordCb>,
    *mut c_void,
    Option<OverlayRecordCb>,
    *mut c_void,
    *mut i32,
) -> i32;
type XessTagCb = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut c_void,
    *mut c_void,
    i32,
    u32,
    u32,
    *mut c_void,
) -> i32;
type XessPrePresentCb = unsafe extern "C" fn(*mut c_void);
type FnSubmitXess = unsafe extern "C" fn(
    u32,
    *mut c_void,
    u64,
    u64,
    u64,
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    f32,
    Option<SrRecordCb>,
    *mut c_void,
    Option<XessTagCb>,
    Option<XessPrePresentCb>,
    *mut c_void,
    Option<OverlayRecordCb>,
    *mut c_void,
    *mut i32,
) -> i32;
type FnPresentKept = unsafe extern "C" fn(
    *mut c_void,
    u32,
    u32,
    u32,
    u32,
    u32,
    u32,
    f32,
    Option<OverlayRecordCb>,
    *mut c_void,
    *mut i32,
) -> i32;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct FrameWarpParams {
    pub(crate) enabled: u32,
    pub(crate) depth_inverted: u32,
    pub(crate) use_depth: u32,
    pub(crate) flags: u32,
    pub(crate) reproj: [f32; 16],
}

type FnSetFrameWarp = unsafe extern "C" fn(*const FrameWarpParams) -> i32;
type FnFrameWarpUs = extern "C" fn() -> u32;
type FnShutdown = extern "C" fn();

struct Api {
    mode: u32,
    last_error: Option<FnLastErr>,
    secondary_device: FnSecDev,
    secondary_queue: FnSecQueue,
    wait_idle: FnWaitIdle,
    stats_fn: Option<FnStats>,
    begin_frame: FnBeginFrame,
    acquire_ring_slot: FnAcquireRing,
    alloc_cross_slot: FnAllocCross,
    free_cross_slot: FnFreeCross,
    signal_primary: FnSignalPrimary,
    submit_plain: FnSubmitPlain,
    submit_upscale: Option<FnSubmitUpscale>,
    submit_fg: FnSubmitFg,
    submit_xess: Option<FnSubmitXess>,
    present_kept: FnPresentKept,
    set_frame_warp: Option<FnSetFrameWarp>,
    frame_warp_us: Option<FnFrameWarpUs>,
    shutdown_fn: Option<FnShutdown>,
}

unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Option<Api>> = OnceLock::new();
static SECONDARY_SWAPCHAIN: AtomicBool = AtomicBool::new(false);
static LAST_GAME_RES: AtomicU64 = AtomicU64::new(0);
static EVER_HAD_DEPTH_MV: AtomicBool = AtomicBool::new(false);
static OVERLAY_HOLD: Mutex<VecDeque<Vec<ID3D12Resource>>> = Mutex::new(VecDeque::new());
static LAST_KEPT_WARP: Mutex<Option<crate::framewarp::MgpuWarpFrame>> = Mutex::new(None);

/// Lifetime holds attached to each of the 3 GPU 2 ring slots (e.g. `Arc<CrossInputCopies>`).
/// Released inside `begin_frame()` only AFTER GPU 2's fence for that ring slot completes.
static RING_HOLDS: Mutex<[Option<Box<dyn std::any::Any + Send>>; RING_LEN]> =
    Mutex::new([const { None }; RING_LEN]);

struct PrimaryScratch {
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    resource: ID3D12Resource,
}

// Per-ring scratch RTs on GPU 1 so frames in flight (`p.ahead`) never overwrite each other's UI RT.
static PRIMARY_SCRATCH_RING: Mutex<[Option<PrimaryScratch>; RING_LEN]> =
    Mutex::new([const { None }; RING_LEN]);

fn hold_overlay(buffers: Vec<ID3D12Resource>) {
    let mut ring = OVERLAY_HOLD.lock().unwrap_or_else(|e| e.into_inner());
    ring.push_back(buffers);
    while ring.len() > 8 {
        ring.pop_front();
    }
}

pub(crate) fn hold_ring(ring_idx: u32, hold: Box<dyn std::any::Any + Send>) {
    let r = (ring_idx as usize) % RING_LEN;
    let mut guard = RING_HOLDS.lock().unwrap_or_else(|e| e.into_inner());
    guard[r] = Some(hold);
}

fn release_ring_hold(ring_idx: u32) {
    let r = (ring_idx as usize) % RING_LEN;
    let old = {
        let mut guard = RING_HOLDS.lock().unwrap_or_else(|e| e.into_inner());
        guard[r].take()
    };
    drop(old);
}

fn ensure_primary_rt_ring(
    ring_idx: u32,
    device: &ID3D12Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Option<ID3D12Resource> {
    let r = (ring_idx as usize) % RING_LEN;
    let mut guard = PRIMARY_SCRATCH_RING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = guard[r].as_ref()
        && existing.width == width
        && existing.height == height
        && existing.format == format
    {
        return Some(existing.resource.clone());
    }
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: u64::from(width.max(1)),
        Height: height.max(1),
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut res: Option<ID3D12Resource> = None;
    unsafe {
        device
            .CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut res,
            )
            .ok()?;
    }
    let resource = res?;
    guard[r] = Some(PrimaryScratch {
        width,
        height,
        format,
        resource: resource.clone(),
    });
    Some(resource)
}

pub(crate) fn primary_ui_target(
    ring_idx: u32,
    device: &ID3D12Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Option<ID3D12Resource> {
    ensure_primary_rt_ring(ring_idx, device, width, height, format)
}

pub(crate) fn primary_plain_target(
    ring_idx: u32,
    device: &ID3D12Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Option<ID3D12Resource> {
    ensure_primary_rt_ring(ring_idx, device, width, height, format)
}

// --- Dedicated async GPU 2 present worker (XeSS-FG, FSR-FG, PresentKept, Plain) ---

struct SendSwapChain(IDXGISwapChain3);
// SAFETY: DXGI swap chains are free-threaded COM objects; serialized on our single worker thread
// and drained before `ResizeBuffers` in `wait_idle()`.
unsafe impl Send for SendSwapChain {}

static LAST_FSR_FG_OK: AtomicBool = AtomicBool::new(true);

pub(crate) type AsyncFgRecordFn = Box<
    dyn FnOnce(
            *mut c_void,
            &ID3D12GraphicsCommandList,
            &ID3D12Resource,
            &ID3D12Resource,
            &ID3D12Resource,
            &ID3D12Resource,
        ) -> Result<(), String>
        + Send,
>;

enum Gpu2Job {
    Xess(XessAsyncJob),
    FsrFg(FsrFgAsyncJob),
    PresentKept(PresentKeptAsyncJob),
    Upscale(UpscaleAsyncJob),
    Plain(PlainAsyncJob),
}

struct WorkerState {
    queue: VecDeque<Gpu2Job>,
    /// Number of ring-slot permits currently held (`Xess`, `FsrFg`, `Upscale`, `Plain`), strictly `< RING_LEN`.
    in_flight_ring: usize,
    /// Total jobs queued or currently executing on the worker thread (including `PresentKept`).
    active_jobs: usize,
}

struct Gpu2Worker {
    state: Mutex<WorkerState>,
    has_work: Condvar,
    slot_freed: Condvar,
}

static GPU2_WORKER: OnceLock<Gpu2Worker> = OnceLock::new();
static GPU2_WORKER_SPAWNED: OnceLock<()> = OnceLock::new();

pub(crate) struct WorkerPermit {
    armed: bool,
}

impl Drop for WorkerPermit {
    fn drop(&mut self) {
        if self.armed
            && let Some(w) = GPU2_WORKER.get()
        {
            let mut s = w.state.lock().unwrap_or_else(|e| e.into_inner());
            s.in_flight_ring = s.in_flight_ring.saturating_sub(1);
            w.slot_freed.notify_all();
        }
    }
}

pub(crate) struct XessAsyncJob {
    pub(crate) permit: Option<WorkerPermit>,
    pub(crate) ring_idx: u32,
    pub(crate) p2s_val: u64,
    pub(crate) depth_cross_handle: u64,
    pub(crate) vectors_cross_handle: u64,
    swap_chain: SendSwapChain,
    pub(crate) has_fg_inputs: bool,
    pub(crate) has_ui: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: DXGI_FORMAT,
    pub(crate) sync_interval: u32,
    pub(crate) present_flags: DXGI_PRESENT,
    pub(crate) meta: Option<crate::dlssfg::XefgFrameMeta>,
    pub(crate) warp: Option<crate::framewarp::MgpuWarpFrame>,
}

impl XessAsyncJob {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        permit: Option<WorkerPermit>,
        ring_idx: u32,
        p2s_val: u64,
        depth_cross_handle: u64,
        vectors_cross_handle: u64,
        swap_chain: &IDXGISwapChain3,
        has_fg_inputs: bool,
        has_ui: bool,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        sync_interval: u32,
        present_flags: DXGI_PRESENT,
        meta: Option<crate::dlssfg::XefgFrameMeta>,
    ) -> Self {
        Self {
            permit,
            ring_idx,
            p2s_val,
            depth_cross_handle,
            vectors_cross_handle,
            swap_chain: SendSwapChain(swap_chain.clone()),
            has_fg_inputs,
            has_ui,
            width,
            height,
            format,
            sync_interval,
            present_flags,
            meta,
            warp: if has_fg_inputs {
                crate::dlssfg::take_for_mgpu_warp()
            } else {
                None
            },
        }
    }
}

pub(crate) struct FsrFgAsyncJob {
    pub(crate) permit: Option<WorkerPermit>,
    pub(crate) ring_idx: u32,
    pub(crate) p2s_val: u64,
    pub(crate) depth_cross_handle: u64,
    pub(crate) vectors_cross_handle: u64,
    swap_chain: SendSwapChain,
    pub(crate) has_ui: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: DXGI_FORMAT,
    pub(crate) sync_interval: u32,
    pub(crate) present_flags: DXGI_PRESENT,
    pub(crate) sr_meta: Option<SrFrameMeta>,
    pub(crate) warp: Option<crate::framewarp::MgpuWarpFrame>,
    record_fg: AsyncFgRecordFn,
}

impl FsrFgAsyncJob {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        permit: Option<WorkerPermit>,
        ring_idx: u32,
        p2s_val: u64,
        depth_cross_handle: u64,
        vectors_cross_handle: u64,
        swap_chain: &IDXGISwapChain3,
        has_ui: bool,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        sync_interval: u32,
        present_flags: DXGI_PRESENT,
        sr_meta: Option<SrFrameMeta>,
        record_fg: AsyncFgRecordFn,
    ) -> Self {
        Self {
            permit,
            ring_idx,
            p2s_val,
            depth_cross_handle,
            vectors_cross_handle,
            swap_chain: SendSwapChain(swap_chain.clone()),
            has_ui,
            width,
            height,
            format,
            sync_interval,
            present_flags,
            sr_meta,
            warp: crate::dlssfg::take_for_mgpu_warp(),
            record_fg,
        }
    }
}

struct PresentKeptAsyncJob {
    swap_chain: SendSwapChain,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    sync_interval: u32,
    present_flags: DXGI_PRESENT,
}

pub(crate) struct UpscaleAsyncJob {
    pub(crate) permit: Option<WorkerPermit>,
    pub(crate) ring_idx: u32,
    pub(crate) p2s_val: u64,
    pub(crate) depth_cross_handle: u64,
    pub(crate) vectors_cross_handle: u64,
    swap_chain: SendSwapChain,
    pub(crate) has_sr_inputs: bool,
    pub(crate) has_ui: bool,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: DXGI_FORMAT,
    pub(crate) sync_interval: u32,
    pub(crate) present_flags: DXGI_PRESENT,
    pub(crate) sr_meta: Option<SrFrameMeta>,
    pub(crate) warp: Option<crate::framewarp::MgpuWarpFrame>,
}

impl UpscaleAsyncJob {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        permit: Option<WorkerPermit>,
        ring_idx: u32,
        p2s_val: u64,
        depth_cross_handle: u64,
        vectors_cross_handle: u64,
        swap_chain: &IDXGISwapChain3,
        has_sr_inputs: bool,
        has_ui: bool,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        sync_interval: u32,
        present_flags: DXGI_PRESENT,
        sr_meta: Option<SrFrameMeta>,
    ) -> Self {
        Self {
            permit,
            ring_idx,
            p2s_val,
            depth_cross_handle,
            vectors_cross_handle,
            swap_chain: SendSwapChain(swap_chain.clone()),
            has_sr_inputs,
            has_ui,
            width,
            height,
            format,
            sync_interval,
            present_flags,
            sr_meta,
            warp: if has_sr_inputs {
                crate::dlssfg::take_for_mgpu_warp()
            } else {
                None
            },
        }
    }
}

pub(crate) struct PlainAsyncJob {
    pub(crate) permit: Option<WorkerPermit>,
    pub(crate) ring_idx: u32,
    pub(crate) p2s_val: u64,
    swap_chain: SendSwapChain,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: DXGI_FORMAT,
    pub(crate) sync_interval: u32,
    pub(crate) present_flags: DXGI_PRESENT,
}

impl PlainAsyncJob {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        permit: Option<WorkerPermit>,
        ring_idx: u32,
        p2s_val: u64,
        swap_chain: &IDXGISwapChain3,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        sync_interval: u32,
        present_flags: DXGI_PRESENT,
    ) -> Self {
        Self {
            permit,
            ring_idx,
            p2s_val,
            swap_chain: SendSwapChain(swap_chain.clone()),
            width,
            height,
            format,
            sync_interval,
            present_flags,
        }
    }
}

pub(crate) fn async_present_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        !matches!(
            std::env::var("LARP_MGPU_ASYNC_PRESENT")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "false" | "off" | "no"
        )
    })
}

pub(crate) fn early_cross_copy_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        !matches!(
            std::env::var("LARP_MGPU_EARLY_COPY")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "false" | "off" | "no"
        )
    })
}

static BYPASS_LIVE: AtomicBool = AtomicBool::new(false);

pub(crate) fn bypass_upscaler_requested() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        matches!(
            std::env::var("LARP_MGPU_BYPASS_UPSCALER")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

pub(crate) fn bypass_upscaler_active() -> bool {
    bypass_upscaler_requested() && is_active()
}

/// Power-user override (`LARP_MGPU_BYPASS_ALLOW_SCALED=1`) to permit GPU 1 Bypass even when
/// `render != upscale` (bilinear stretch). Defaults to `false` so scaled modes (Quality / Balanced /
/// Performance) automatically keep GPU 1's neural upscaler active and preserve crispness.
pub(crate) fn bypass_allow_scaled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        matches!(
            std::env::var("LARP_MGPU_BYPASS_ALLOW_SCALED")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "1" | "true" | "on" | "yes"
        )
    })
}

/// Returns `true` only when GPU 1 Bypass is requested, Multi-GPU is active, and the title is
/// rendering 1:1 Native (`render == upscale`, zero bilinear blur) unless `LARP_MGPU_BYPASS_ALLOW_SCALED=1`.
pub(crate) fn bypass_applies_to(render: [u32; 2], upscale: [u32; 2]) -> bool {
    bypass_upscaler_active() && (render == upscale || bypass_allow_scaled())
}

pub(crate) fn set_bypass_live(live: bool) {
    BYPASS_LIVE.store(live, Relaxed);
}

pub(crate) fn bypass_live() -> bool {
    BYPASS_LIVE.load(Relaxed) && is_active()
}

/// Whether GPU 1 Bypass keeps real Halton sub-pixel camera jitter and forwards it to GPU 2
/// temporal SR (XeSS 2.0 / FSR 3.1). Defaults to `true` whenever GPU 2 runs temporal SR so GPU 2
/// resolves full temporal anti-aliasing + dithered hair/foliage/reflections. Automatically `false`
/// in FG-only modes (no GPU 2 temporal SR) so the image never shakes; set `LARP_MGPU_BYPASS_JITTER=0`
/// to force zero jitter.
pub(crate) fn bypass_forwards_jitter() -> bool {
    if secondary_sr_kind() == SecondarySrKind::None {
        return false;
    }
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        !matches!(
            std::env::var("LARP_MGPU_BYPASS_JITTER")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "false" | "off" | "no"
        )
    })
}

/// Returns the camera jitter to feed into GPU 2 temporal SR: real Halton jitter when GPU 1 Bypass
/// passed jittered 1:1 pixels straight through, or `[0.0, 0.0]` when GPU 1 already de-jittered.
pub(crate) fn secondary_sr_jitter(jitter: [f32; 2]) -> [f32; 2] {
    if bypass_live() && bypass_forwards_jitter() {
        jitter
    } else {
        [0.0, 0.0]
    }
}

pub(crate) fn dma_copy_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        !matches!(
            std::env::var("LARP_MGPU_DMA_COPY")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "false" | "off" | "no"
        )
    })
}

// --- v4.1.1: GPU 1 Upscaler Bypass (Pass-through Compute Blit + HDR NaN/Inf Sanitizer) ---

const BYPASS_DESC_SLOTS: u32 = 64;

const BYPASS_BLIT_HLSL: &str = r#"
cbuffer Params : register(b0) {
    uint render_w;
    uint render_h;
    uint out_w;
    uint out_h;
    uint src_w;
    uint src_h;
};
Texture2D<float4> srcTex : register(t0);
RWTexture2D<float4> dstTex : register(u0);
SamplerState linClamp : register(s0);

float sanitize_chan(float v, float hi) {
    return (isnan(v) || isinf(v)) ? 0.0 : clamp(v, 0.0, hi);
}

float4 sanitize_hdr(float4 c) {
    return float4(
        sanitize_chan(c.r, 65000.0),
        sanitize_chan(c.g, 65000.0),
        sanitize_chan(c.b, 65000.0),
        (isnan(c.a) || isinf(c.a)) ? 1.0 : clamp(c.a, 0.0, 1.0)
    );
}

[numthreads(8, 8, 1)]
void cs_main(uint3 tid : SV_DispatchThreadID) {
    if (tid.x >= out_w || tid.y >= out_h) return;
    float4 c;
    if (render_w == out_w && render_h == out_h) {
        c = srcTex.Load(int3(tid.xy, 0));
    } else {
        float2 uv = (float2(tid.xy) + 0.5) / float2(out_w, out_h);
        float2 src_px = uv * float2(render_w, render_h);
        float2 max_px = max(float2(render_w, render_h) - 0.5, float2(0.5, 0.5));
        float2 clamped = clamp(src_px, float2(0.5, 0.5), max_px);
        float2 src_uv = clamped / max(float2(src_w, src_h), float2(1.0, 1.0));
        c = srcTex.SampleLevel(linClamp, src_uv, 0);
    }
    dstTex[tid.xy] = sanitize_hdr(c);
}
"#;

struct BypassBlit {
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
    desc_heap: ID3D12DescriptorHeap,
    desc_cpu: usize,
    desc_gpu: u64,
    desc_step: u32,
    desc_next: AtomicU32,
}

unsafe impl Send for BypassBlit {}
unsafe impl Sync for BypassBlit {}

static BYPASS_BLIT: OnceLock<Option<BypassBlit>> = OnceLock::new();

fn typeless_to_float_format(fmt: DXGI_FORMAT) -> DXGI_FORMAT {
    match fmt {
        DXGI_FORMAT_R16G16B16A16_TYPELESS => DXGI_FORMAT_R16G16B16A16_FLOAT,
        DXGI_FORMAT_R10G10B10A2_TYPELESS => DXGI_FORMAT_R10G10B10A2_UNORM,
        DXGI_FORMAT_R8G8B8A8_TYPELESS => DXGI_FORMAT_R8G8B8A8_UNORM,
        DXGI_FORMAT_B8G8R8A8_TYPELESS => DXGI_FORMAT_B8G8R8A8_UNORM,
        DXGI_FORMAT_R32G32B32A32_TYPELESS => DXGI_FORMAT_R32G32B32A32_FLOAT,
        DXGI_FORMAT_R16G16_TYPELESS => DXGI_FORMAT_R16G16_FLOAT,
        DXGI_FORMAT_R32_TYPELESS => DXGI_FORMAT_R32_FLOAT,
        other => other,
    }
}

impl BypassBlit {
    fn create(device: &ID3D12Device) -> Result<Self, String> {
        let srv_range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        };
        let uav_range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_UAV,
            NumDescriptors: 1,
            BaseShaderRegister: 0,
            RegisterSpace: 0,
            OffsetInDescriptorsFromTableStart: D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND,
        };
        let params = [
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 1,
                        pDescriptorRanges: &srv_range,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    DescriptorTable: D3D12_ROOT_DESCRIPTOR_TABLE {
                        NumDescriptorRanges: 1,
                        pDescriptorRanges: &uav_range,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 6,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            },
        ];
        let sampler = D3D12_STATIC_SAMPLER_DESC {
            Filter: D3D12_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressV: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            AddressW: D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
            ComparisonFunc: D3D12_COMPARISON_FUNC_NEVER,
            MaxLOD: f32::MAX,
            ShaderRegister: 0,
            RegisterSpace: 0,
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
            ..Default::default()
        };
        let root_desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            NumStaticSamplers: 1,
            pStaticSamplers: &sampler,
            Flags: D3D12_ROOT_SIGNATURE_FLAG_NONE,
        };
        let mut blob: Option<ID3DBlob> = None;
        unsafe {
            D3D12SerializeRootSignature(&root_desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)
        }
        .map_err(|e| format!("BypassBlit D3D12SerializeRootSignature: {e}"))?;
        let blob = blob.ok_or("BypassBlit root signature blob null")?;
        let root_bytes = unsafe {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
        };
        let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, root_bytes) }
            .map_err(|e| format!("BypassBlit CreateRootSignature: {e}"))?;

        let cs_bytes = crate::host::compile(BYPASS_BLIT_HLSL, s!("cs_main"), s!("cs_5_1"))
            .map_err(|e| format!("BypassBlit compile: {e}"))?;
        let pso: ID3D12PipelineState = unsafe {
            device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                pRootSignature: std::mem::transmute_copy(&root),
                CS: D3D12_SHADER_BYTECODE {
                    pShaderBytecode: cs_bytes.as_ptr().cast(),
                    BytecodeLength: cs_bytes.len(),
                },
                ..Default::default()
            })
        }
        .map_err(|e| format!("BypassBlit CreateComputePipelineState: {e}"))?;

        let desc_heap: ID3D12DescriptorHeap = unsafe {
            device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                NumDescriptors: BYPASS_DESC_SLOTS,
                Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                NodeMask: 0,
            })
        }
        .map_err(|e| format!("BypassBlit CreateDescriptorHeap: {e}"))?;
        let desc_cpu = unsafe { desc_heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
        let desc_gpu = unsafe { desc_heap.GetGPUDescriptorHandleForHeapStart() }.ptr;
        let desc_step = unsafe {
            device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        };
        Ok(Self {
            root,
            pso,
            desc_heap,
            desc_cpu,
            desc_gpu,
            desc_step,
            desc_next: AtomicU32::new(0),
        })
    }
}

/// Records an ultra-fast (<0.1 ms) pass-through compute blit on GPU 1 (`color` SRV -> `output` UAV)
/// so the title's upscaler neural network can be skipped when GPU 2 performs temporal SR.
pub(crate) fn record_bypass_blit(
    list: &crate::host::HostList,
    src: &ID3D12Resource,
    dst: &ID3D12Resource,
    render: [u32; 2],
    upscale: [u32; 2],
) -> Result<(), String> {
    let host = crate::host::host().ok_or("host device not ready")?;
    let blit = BYPASS_BLIT
        .get_or_init(|| match BypassBlit::create(&host.device) {
            Ok(b) => Some(b),
            Err(why) => {
                tracing::warn!(%why, "mgpu-offload: GPU 1 bypass blit init failed; falling back to normal upscaler");
                None
            }
        })
        .as_ref()
        .ok_or("BypassBlit unavailable")?;

    let src_desc = unsafe { src.GetDesc() };
    let dst_desc = unsafe { dst.GetDesc() };
    let out_w = upscale[0].min(dst_desc.Width as u32).max(1);
    let out_h = upscale[1].min(dst_desc.Height).max(1);
    let ren_w = render[0].min(src_desc.Width as u32).max(1);
    let ren_h = render[1].min(src_desc.Height).max(1);

    let base = blit.desc_next.fetch_add(2, Relaxed) & (BYPASS_DESC_SLOTS - 1);
    let srv_cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
        ptr: blit.desc_cpu + (base * blit.desc_step) as usize,
    };
    let srv_gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
        ptr: blit.desc_gpu + u64::from(base * blit.desc_step),
    };
    let uav_cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
        ptr: blit.desc_cpu + ((base + 1) * blit.desc_step) as usize,
    };
    let uav_gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
        ptr: blit.desc_gpu + u64::from((base + 1) * blit.desc_step),
    };
    let srv_desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
        Format: typeless_to_float_format(src_desc.Format),
        ViewDimension: D3D12_SRV_DIMENSION_TEXTURE2D,
        Shader4ComponentMapping: D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        Anonymous: D3D12_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
                ..Default::default()
            },
        },
    };
    let uav_desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: typeless_to_float_format(dst_desc.Format),
        ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture2D: D3D12_TEX2D_UAV {
                MipSlice: 0,
                PlaneSlice: 0,
            },
        },
    };
    let constants = [
        ren_w,
        ren_h,
        out_w,
        out_h,
        (src_desc.Width as u32).max(1),
        src_desc.Height.max(1),
    ];
    unsafe {
        host.device.CreateShaderResourceView(src, Some(&srv_desc), srv_cpu);
        host.device.CreateUnorderedAccessView(
            dst,
            None::<&ID3D12Resource>,
            Some(&uav_desc),
            uav_cpu,
        );
        list.list.SetDescriptorHeaps(&[Some(blit.desc_heap.clone())]);
        list.list.SetComputeRootSignature(&blit.root);
        list.list.SetPipelineState(&blit.pso);
        list.list.SetComputeRootDescriptorTable(0, srv_gpu);
        list.list.SetComputeRootDescriptorTable(1, uav_gpu);
        list.list.SetComputeRoot32BitConstants(2, 6, constants.as_ptr().cast(), 0);
        list.list.Dispatch(out_w.div_ceil(8), out_h.div_ceil(8), 1);
        let uav_barrier = D3D12_RESOURCE_BARRIER {
            Type: D3D12_RESOURCE_BARRIER_TYPE_UAV,
            Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
            Anonymous: D3D12_RESOURCE_BARRIER_0 {
                UAV: std::mem::ManuallyDrop::new(D3D12_RESOURCE_UAV_BARRIER {
                    pResource: std::mem::transmute_copy(dst),
                }),
            },
        };
        list.list.ResourceBarrier(&[uav_barrier]);
    }
    Ok(())
}

// --- v4.1: Dedicated GPU 1 DMA Copy Queue (`D3D12_COMMAND_LIST_TYPE_COPY`) ---
// Moves PCIe cross-adapter copies (`Color` + `UI`) off GPU 1's 3D Direct Queue onto
// a dedicated hardware Copy Engine with a 3-slot VRAM staging ring (~15 us on 3D queue).

struct DmaRingSlot {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence_val: u64,
    color_stage: Option<PrimaryScratch>,
}

struct PrimaryDmaCopier {
    queue: ID3D12CommandQueue,
    direct_fence: ID3D12Fence,
    direct_val: u64,
    dma_fence: ID3D12Fence,
    dma_val: u64,
    cpu_event: HANDLE,
    ring: Vec<DmaRingSlot>,
}

unsafe impl Send for PrimaryDmaCopier {}

static PRIMARY_DMA: OnceLock<Option<Mutex<PrimaryDmaCopier>>> = OnceLock::new();

impl PrimaryDmaCopier {
    fn create(device: &ID3D12Device) -> Result<Self, String> {
        let queue_desc = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_COPY,
            Priority: D3D12_COMMAND_QUEUE_PRIORITY_HIGH.0,
            Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
            NodeMask: 0,
        };
        let queue: ID3D12CommandQueue = unsafe { device.CreateCommandQueue(&queue_desc) }
            .map_err(|e| format!("PrimaryDma CreateCommandQueue(COPY): {e}"))?;
        let direct_fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(|e| format!("PrimaryDma CreateFence(direct): {e}"))?;
        let dma_fence: ID3D12Fence = unsafe { device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
            .map_err(|e| format!("PrimaryDma CreateFence(dma): {e}"))?;
        let cpu_event = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|e| format!("PrimaryDma CreateEventW: {e}"))?;
        let mut ring = Vec::with_capacity(RING_LEN);
        for _ in 0..RING_LEN {
            let allocator: ID3D12CommandAllocator =
                unsafe { device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COPY) }
                    .map_err(|e| format!("PrimaryDma CreateCommandAllocator: {e}"))?;
            let list: ID3D12GraphicsCommandList = unsafe {
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COPY, &allocator, None)
            }
            .map_err(|e| format!("PrimaryDma CreateCommandList: {e}"))?;
            let _ = unsafe { list.Close() };
            ring.push(DmaRingSlot {
                allocator,
                list,
                fence_val: 0,
                color_stage: None,
            });
        }
        tracing::info!("mgpu-offload v4.1: dedicated GPU 1 DMA copy queue active (D3D12_COMMAND_LIST_TYPE_COPY)");
        Ok(Self {
            queue,
            direct_fence,
            direct_val: 0,
            dma_fence,
            dma_val: 0,
            cpu_event,
            ring,
        })
    }

    fn wait_dma_value(&self, target: u64) {
        if target == 0 {
            return;
        }
        unsafe {
            if self.dma_fence.GetCompletedValue() < target
                && self.dma_fence.SetEventOnCompletion(target, self.cpu_event).is_ok()
            {
                let _ = WaitForSingleObject(self.cpu_event, INFINITE);
            }
        }
    }
}

fn primary_dma(device: &ID3D12Device) -> Option<&'static Mutex<PrimaryDmaCopier>> {
    if !dma_copy_enabled() {
        return None;
    }
    PRIMARY_DMA
        .get_or_init(|| match PrimaryDmaCopier::create(device) {
            Ok(c) => Some(Mutex::new(c)),
            Err(why) => {
                tracing::warn!(%why, "mgpu-offload: dedicated GPU 1 DMA copy queue unavailable; using graphics queue");
                None
            }
        })
        .as_ref()
}

pub(crate) fn primary_color_stage(
    ring_idx: u32,
    device: &ID3D12Device,
    src: &ID3D12Resource,
) -> Option<ID3D12Resource> {
    let lock = primary_dma(device)?;
    let desc = unsafe { src.GetDesc() };
    if desc.Dimension != D3D12_RESOURCE_DIMENSION_TEXTURE2D
        || desc.SampleDesc.Count > 1
        || desc.Width == 0
        || desc.Height == 0
    {
        return None;
    }
    let w = desc.Width as u32;
    let h = desc.Height;
    let fmt = desc.Format;
    let r = (ring_idx as usize) % RING_LEN;
    let mut dma = lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(existing) = dma.ring[r].color_stage.as_ref()
        && existing.width == w
        && existing.height == h
        && existing.format == fmt
    {
        return Some(existing.resource.clone());
    }
    let prev = dma.ring[r].fence_val;
    dma.wait_dma_value(prev);
    let stage_desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: u64::from(w),
        Height: h,
        DepthOrArraySize: 1,
        MipLevels: 1,
        Format: fmt,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Flags: D3D12_RESOURCE_FLAG_NONE,
        ..Default::default()
    };
    let heap = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        ..Default::default()
    };
    let mut res: Option<ID3D12Resource> = None;
    unsafe {
        device
            .CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &stage_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut res,
            )
            .ok()?;
    }
    let resource = res?;
    dma.ring[r].color_stage = Some(PrimaryScratch {
        width: w,
        height: h,
        format: fmt,
        resource: resource.clone(),
    });
    Some(resource)
}

pub(crate) fn stage_tex_to_vram(
    list: &ID3D12GraphicsCommandList,
    src_tex: &ID3D12Resource,
    dst_stage: &ID3D12Resource,
) {
    let to_dst = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(dst_stage) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: D3D12_RESOURCE_STATE_COMMON,
                StateAfter: D3D12_RESOURCE_STATE_COPY_DEST,
            }),
        },
    };
    let to_common = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(dst_stage) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: D3D12_RESOURCE_STATE_COPY_DEST,
                StateAfter: D3D12_RESOURCE_STATE_COMMON,
            }),
        },
    };
    let dst_loc = D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { std::mem::transmute_copy(dst_stage) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    let src_loc = D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { std::mem::transmute_copy(src_tex) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    unsafe {
        list.ResourceBarrier(&[to_dst]);
        list.CopyTextureRegion(&dst_loc, 0, 0, 0, &src_loc, None);
        list.ResourceBarrier(&[to_common]);
    }
}

/// Submits cross-adapter PCIe copies (`color_tex` and optional `ui_tex`, both in `COMMON` state)
/// on GPU 1's dedicated `COPY` queue strictly behind the current Direct Queue work, and signals
/// the cross-adapter `p2s_primary` fence from the `COPY` queue so GPU 1's 3D engine can start
/// Frame N+1 immediately without waiting on PCIe transfer.
pub(crate) fn submit_primary_dma_and_signal(
    host: &crate::host::Host,
    ring_idx: u32,
    color_tex: &ID3D12Resource,
    color_slot: &SlotInfo,
    ui: Option<(&ID3D12Resource, &SlotInfo)>,
) -> Option<u64> {
    let api = API.get()?.as_ref()?;
    let Some(lock) = primary_dma(&host.device) else {
        return signal_primary(host);
    };
    let r = (ring_idx as usize) % RING_LEN;
    let mut dma = lock.lock().unwrap_or_else(|e| e.into_inner());
    dma.direct_val += 1;
    let wait_val = dma.direct_val;
    if unsafe { host.graphics_queue().Signal(&dma.direct_fence, wait_val) }.is_err() {
        return signal_primary(host);
    }
    if unsafe { dma.queue.Wait(&dma.direct_fence, wait_val) }.is_err() {
        return signal_primary(host);
    }
    let prev = dma.ring[r].fence_val;
    dma.wait_dma_value(prev);

    let list = dma.ring[r].list.clone();
    if unsafe { dma.ring[r].allocator.Reset() }.is_err()
        || unsafe { list.Reset(&dma.ring[r].allocator, None) }.is_err()
    {
        return signal_primary(host);
    }
    let _ = copy_tex_to_shared(&list, color_tex, color_slot);
    if let Some((ui_tex, ui_slot)) = ui {
        let _ = copy_tex_to_shared(&list, ui_tex, ui_slot);
    }
    if unsafe { list.Close() }.is_err() {
        return signal_primary(host);
    }
    let cmd_list: ID3D12CommandList = list.into();
    unsafe { dma.queue.ExecuteCommandLists(&[Some(cmd_list)]) };
    dma.dma_val += 1;
    let done_val = dma.dma_val;
    let _ = unsafe { dma.queue.Signal(&dma.dma_fence, done_val) };
    dma.ring[r].fence_val = done_val;

    let mut p2s_val = 0u64;
    let rc = unsafe { (api.signal_primary)(dma.queue.as_raw(), &mut p2s_val) };
    (rc == 0 && p2s_val != 0).then_some(p2s_val)
}

fn wait_primary_dma_idle() {
    if let Some(Some(lock)) = PRIMARY_DMA.get() {
        let dma = lock.lock().unwrap_or_else(|e| e.into_inner());
        dma.wait_dma_value(dma.dma_val);
    }
}

fn gpu2_worker_state() -> &'static Gpu2Worker {
    GPU2_WORKER.get_or_init(|| Gpu2Worker {
        state: Mutex::new(WorkerState {
            queue: VecDeque::new(),
            in_flight_ring: 0,
            active_jobs: 0,
        }),
        has_work: Condvar::new(),
        slot_freed: Condvar::new(),
    })
}

fn gpu2_worker() -> &'static Gpu2Worker {
    let w = gpu2_worker_state();
    GPU2_WORKER_SPAWNED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("mgpu-present-worker".into())
            .spawn(gpu2_worker_loop);
    });
    w
}

fn gpu2_worker_loop() {
    crate::host::frame_thread();
    let w = gpu2_worker_state();
    loop {
        let job = {
            let mut s = w.state.lock().unwrap_or_else(|e| e.into_inner());
            while s.queue.is_empty() {
                s = w.has_work.wait(s).unwrap_or_else(|e| e.into_inner());
            }
            s.queue.pop_front()
        };
        if let Some(job) = job {
            match job {
                Gpu2Job::Xess(j) => run_xess_job(j),
                Gpu2Job::FsrFg(j) => run_fsrfg_job(j),
                Gpu2Job::PresentKept(j) => run_present_kept_job(j),
                Gpu2Job::Upscale(j) => run_upscale_job(j),
                Gpu2Job::Plain(j) => run_plain_job(j),
            }
            let mut s = w.state.lock().unwrap_or_else(|e| e.into_inner());
            s.active_jobs = s.active_jobs.saturating_sub(1);
            w.slot_freed.notify_all();
        }
    }
}

fn run_xess_job(job: XessAsyncJob) {
    if job.has_fg_inputs {
        EVER_HAD_DEPTH_MV.store(true, Relaxed);
    }
    let Some(host) = crate::host::host() else {
        return;
    };
    let meta = job.meta;
    let sr_meta = if secondary_sr_kind() == SecondarySrKind::XeSS {
        meta.as_ref().map(|m| SrFrameMeta {
            vectors_scale: m.vectors_scale,
            jitter: secondary_sr_jitter(m.jitter),
            vectors_jittered: m.vectors_jittered,
            planes: m.planes,
            fov: m.fov,
            depth_inverted: m.depth_inverted,
            reset: m.reset,
        })
    } else {
        None
    };
    let fw_params = job
        .warp
        .as_ref()
        .and_then(|w| crate::framewarp::compute_mgpu_warp(w, 1.0, true));
    set_frame_warp(fw_params.as_ref());
    let res = submit_xess(
        host,
        job.ring_idx,
        job.p2s_val,
        job.depth_cross_handle,
        job.vectors_cross_handle,
        &job.swap_chain.0,
        job.has_fg_inputs,
        job.has_ui,
        job.width,
        job.height,
        job.format,
        job.sync_interval,
        job.present_flags,
        sr_meta,
        |sec_list, sec_d, sec_v, sec_h, h_state, h_size| {
            crate::xefg::tag_secondary_with_meta(
                sec_list,
                sec_d,
                sec_v,
                sec_h,
                h_state,
                h_size,
                meta.as_ref(),
            )
        },
        || {
            crate::xefg::before_present();
        },
    );
    match res {
        Ok(hr) => {
            crate::host::presented(hr);
            crate::xefg::after_present();
        }
        Err(e) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(error = %e, "mgpu-offload: secondary XeSS-FG present failed (said once)");
            }
        }
    }
    drop(job.permit);
}

fn run_fsrfg_job(job: FsrFgAsyncJob) {
    EVER_HAD_DEPTH_MV.store(true, Relaxed);
    let Some(host) = crate::host::host() else {
        return;
    };
    let swap_chain_raw = job.swap_chain.0.as_raw();
    let mut record = Some(job.record_fg);
    let sr_meta = if secondary_sr_kind() == SecondarySrKind::Fsr {
        job.sr_meta
    } else {
        None
    };
    *LAST_KEPT_WARP.lock().unwrap_or_else(|e| e.into_inner()) = job.warp;
    // Half-step pure rotational warp on the interpolated frame `N - 0.5`; the real kept
    // frame presented ~20 ms later queries fresh live input with full depth reprojection.
    let fw_params = job
        .warp
        .as_ref()
        .and_then(|w| crate::framewarp::compute_mgpu_warp(w, 0.5, false));
    set_frame_warp(fw_params.as_ref());
    let (fg_res, hr) = submit_fg(
        host,
        job.ring_idx,
        job.p2s_val,
        job.depth_cross_handle,
        job.vectors_cross_handle,
        &job.swap_chain.0,
        job.has_ui,
        job.width,
        job.height,
        job.format,
        job.sync_interval,
        job.present_flags,
        sr_meta,
        |sec_list, sec_depth, sec_vectors, sec_picture, sec_output| {
            if let Some(f) = record.take() {
                f(
                    swap_chain_raw,
                    sec_list,
                    sec_depth,
                    sec_vectors,
                    sec_picture,
                    sec_output,
                )
            } else {
                Err("fsrfg record closure invoked twice".into())
            }
        },
    );
    LAST_FSR_FG_OK.store(fg_res.is_ok(), Relaxed);
    crate::host::presented(hr);
    crate::dlssfg::on_async_fsr_result(fg_res);
    drop(job.permit);
}

fn run_present_kept_job(job: PresentKeptAsyncJob) {
    if !LAST_FSR_FG_OK.load(Relaxed) {
        // The preceding `submit_fg` failed and already presented the real fallback frame.
        return;
    }
    let Some(host) = crate::host::host() else {
        return;
    };
    let kept_warp = *LAST_KEPT_WARP.lock().unwrap_or_else(|e| e.into_inner());
    let fw_params = kept_warp
        .as_ref()
        .and_then(|w| crate::framewarp::compute_mgpu_warp_residual(w, 1.0, true));
    set_frame_warp(fw_params.as_ref());
    if let Ok(hr) = present_kept(
        host,
        &job.swap_chain.0,
        job.width,
        job.height,
        job.format,
        job.sync_interval,
        job.present_flags,
    ) {
        crate::host::presented(hr);
        crate::dlssfg::note_async_presented();
    }
}

fn run_upscale_job(job: UpscaleAsyncJob) {
    if job.has_sr_inputs {
        EVER_HAD_DEPTH_MV.store(true, Relaxed);
    }
    let Some(host) = crate::host::host() else {
        return;
    };
    let fw_params = job
        .warp
        .as_ref()
        .and_then(|w| crate::framewarp::compute_mgpu_warp(w, 1.0, true));
    set_frame_warp(fw_params.as_ref());
    match submit_upscale(
        host,
        job.ring_idx,
        job.p2s_val,
        job.depth_cross_handle,
        job.vectors_cross_handle,
        &job.swap_chain.0,
        job.has_sr_inputs,
        job.has_ui,
        job.width,
        job.height,
        job.format,
        job.sync_interval,
        job.present_flags,
        job.sr_meta,
    ) {
        Ok(hr) => crate::host::presented(hr),
        Err(e) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(error = %e, "mgpu-offload: secondary GPU upscale present failed (said once)");
            }
        }
    }
    drop(job.permit);
}

fn run_plain_job(job: PlainAsyncJob) {
    let Some(host) = crate::host::host() else {
        return;
    };
    match submit_plain(
        host,
        job.ring_idx,
        job.p2s_val,
        &job.swap_chain.0,
        job.width,
        job.height,
        job.format,
        job.sync_interval,
        job.present_flags,
    ) {
        Ok(hr) => crate::host::presented(hr),
        Err(e) => {
            static SAID: AtomicBool = AtomicBool::new(false);
            if !SAID.swap(true, Relaxed) {
                tracing::warn!(error = %e, "mgpu-offload: plain secondary present failed (said once)");
            }
        }
    }
    drop(job.permit);
}

/// Acquires a bounded async present slot (`< RING_LEN`) BEFORE calling `begin_frame()`.
/// Returns `None` when `LARP_MGPU_ASYNC_PRESENT=0` (synchronous mode).
pub(crate) fn acquire_worker_permit() -> Option<WorkerPermit> {
    if !async_present_enabled() {
        return None;
    }
    let w = gpu2_worker();
    let mut s = w.state.lock().unwrap_or_else(|e| e.into_inner());
    while s.in_flight_ring >= MAX_ASYNC_IN_FLIGHT {
        s = w.slot_freed.wait(s).unwrap_or_else(|e| e.into_inner());
    }
    s.in_flight_ring += 1;
    Some(WorkerPermit { armed: true })
}

fn enqueue_job(job: Gpu2Job) {
    let w = gpu2_worker();
    let mut s = w.state.lock().unwrap_or_else(|e| e.into_inner());
    s.active_jobs += 1;
    s.queue.push_back(job);
    w.has_work.notify_one();
}

/// Dispatches a prepared XeSS-FG job to the dedicated GPU 2 present worker (or runs inline
/// when `LARP_MGPU_ASYNC_PRESENT=0`).
pub(crate) fn dispatch_xess_job(job: XessAsyncJob) {
    if job.permit.is_some() {
        enqueue_job(Gpu2Job::Xess(job));
    } else {
        run_xess_job(job);
    }
}

/// Dispatches a prepared FSR-FG job to the dedicated GPU 2 present worker (or runs inline
/// when `LARP_MGPU_ASYNC_PRESENT=0`).
pub(crate) fn dispatch_fsrfg_job(job: FsrFgAsyncJob) {
    if job.permit.is_some() {
        enqueue_job(Gpu2Job::FsrFg(job));
    } else {
        run_fsrfg_job(job);
    }
}

/// Dispatches a `present_kept` job for the pacer/catch-up on the SAME FIFO GPU 2 worker
/// thread as `FsrFg` so kept frames always present strictly after their generated pair.
pub(crate) fn dispatch_present_kept(
    swap_chain: &IDXGISwapChain3,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    sync_interval: u32,
    present_flags: DXGI_PRESENT,
) {
    let job = PresentKeptAsyncJob {
        swap_chain: SendSwapChain(swap_chain.clone()),
        width,
        height,
        format,
        sync_interval,
        present_flags,
    };
    if async_present_enabled() {
        enqueue_job(Gpu2Job::PresentKept(job));
    } else {
        run_present_kept_job(job);
    }
}

/// Dispatches a prepared GPU 2 temporal Upscaling-only job (`xess_up` / `fsr_up`)
/// to the dedicated GPU 2 present worker (or runs inline when `LARP_MGPU_ASYNC_PRESENT=0`).
pub(crate) fn dispatch_upscale_job(job: UpscaleAsyncJob) {
    if job.permit.is_some() {
        enqueue_job(Gpu2Job::Upscale(job));
    } else {
        run_upscale_job(job);
    }
}

/// Dispatches a prepared plain secondary-GPU present job to the dedicated GPU 2 present
/// worker (or runs inline when `LARP_MGPU_ASYNC_PRESENT=0`).
pub(crate) fn dispatch_plain_job(job: PlainAsyncJob) {
    if job.permit.is_some() {
        enqueue_job(Gpu2Job::Plain(job));
    } else {
        run_plain_job(job);
    }
}

fn drain_worker() {
    let Some(w) = GPU2_WORKER.get() else {
        return;
    };
    let mut s = w.state.lock().unwrap_or_else(|e| e.into_inner());
    while s.in_flight_ring > 0 || s.active_jobs > 0 || !s.queue.is_empty() {
        s = w.slot_freed.wait(s).unwrap_or_else(|e| e.into_inner());
    }
}

fn read_err(func: Option<FnLastErr>) -> String {
    let Some(f) = func else {
        return String::new();
    };
    let mut buf = [0i8; 512];
    let n = unsafe { f(buf.as_mut_ptr(), buf.len()) };
    if n == 0 {
        return String::new();
    }
    unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

fn parse_mode(text: &str) -> u32 {
    match text.trim().to_ascii_lowercase().as_str() {
        "fsr_up" | "upscaling" => MODE_UPSCALING_FSR,
        "framegen" => MODE_FRAMEGEN_FSR,
        "fsr_up_fg" | "both" => MODE_UPSCALING_FSR | MODE_FRAMEGEN_FSR,
        "xess_up" => MODE_UPSCALING_XESS,
        "xessfg" | "xess" => {
            XESS_FG_REQUESTED.store(true, Relaxed);
            MODE_FRAMEGEN_XESS
        }
        "xess_up_fg" => {
            XESS_FG_REQUESTED.store(true, Relaxed);
            MODE_UPSCALING_XESS | MODE_FRAMEGEN_XESS
        }
        _ => 0,
    }
}

fn find_dll() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("LARP_OFFLOAD_DLL").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(p);
        if path.is_file() {
            return Some(path);
        }
    }
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [
        dir.join("vodka_mgpu_offload.dll"),
        dir.join("offload").join("vodka_mgpu_offload.dll"),
    ]
    .into_iter()
    .find(|p| p.is_file())
}

pub(crate) fn init(primary_device: &ID3D12Device) {
    let _ = API.get_or_init(|| init_inner(primary_device));
}

fn init_inner(primary_device: &ID3D12Device) -> Option<Api> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    let mode = std::env::var("LARP_OFFLOAD_MODE")
        .ok()
        .map(|v| parse_mode(&v))
        .unwrap_or(0);
    let luid = std::env::var("LARP_OFFLOAD_GPU_LUID").ok().unwrap_or_default();
    if mode == 0 || luid.is_empty() || luid.eq_ignore_ascii_case("same") {
        return None;
    }
    let Some(dll_path) = find_dll() else {
        tracing::warn!("mgpu-offload: vodka_mgpu_offload.dll not found; falling back to primary GPU");
        return None;
    };
    let wide: Vec<u16> = dll_path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() {
        tracing::warn!(path = %dll_path.display(), "mgpu-offload: failed to load DLL; falling back");
        return None;
    }

    let load_sym = |name: &CStr| -> Option<usize> {
        unsafe { GetProcAddress(module, name.as_ptr().cast()) }.map(|f| f as usize)
    };
    let abi: FnAbi =
        unsafe { std::mem::transmute::<usize, FnAbi>(load_sym(c"vodka_mgpu_abi_version")?) };
    if abi() != EXPECTED_ABI {
        tracing::warn!(
            got = abi(),
            expected = EXPECTED_ABI,
            "mgpu-offload: DLL ABI mismatch (rebuild vodka_mgpu_offload.dll); falling back to primary GPU"
        );
        return None;
    }
    let last_error: Option<FnLastErr> = load_sym(c"vodka_mgpu_last_error")
        .map(|p| unsafe { std::mem::transmute::<usize, FnLastErr>(p) });
    let init_fn: FnInit =
        unsafe { std::mem::transmute::<usize, FnInit>(load_sym(c"vodka_mgpu_init")?) };
    let mode_fn: FnMode =
        unsafe { std::mem::transmute::<usize, FnMode>(load_sym(c"vodka_mgpu_mode")?) };
    let sec_dev: FnSecDev =
        unsafe { std::mem::transmute::<usize, FnSecDev>(load_sym(c"vodka_mgpu_secondary_device")?) };
    let sec_queue: FnSecQueue = unsafe {
        std::mem::transmute::<usize, FnSecQueue>(load_sym(c"vodka_mgpu_secondary_queue")?)
    };
    let wait_idle: FnWaitIdle =
        unsafe { std::mem::transmute::<usize, FnWaitIdle>(load_sym(c"vodka_mgpu_wait_idle")?) };
    let stats_fn: Option<FnStats> =
        load_sym(c"vodka_mgpu_stats").map(|p| unsafe { std::mem::transmute::<usize, FnStats>(p) });
    let begin_frame: FnBeginFrame =
        unsafe { std::mem::transmute::<usize, FnBeginFrame>(load_sym(c"vodka_mgpu_begin_frame")?) };
    let acquire_ring_slot: FnAcquireRing = unsafe {
        std::mem::transmute::<usize, FnAcquireRing>(load_sym(c"vodka_mgpu_acquire_ring_slot")?)
    };
    let alloc_cross_slot: FnAllocCross = unsafe {
        std::mem::transmute::<usize, FnAllocCross>(load_sym(c"vodka_mgpu_alloc_cross_slot")?)
    };
    let free_cross_slot: FnFreeCross = unsafe {
        std::mem::transmute::<usize, FnFreeCross>(load_sym(c"vodka_mgpu_free_cross_slot")?)
    };
    let signal_primary: FnSignalPrimary = unsafe {
        std::mem::transmute::<usize, FnSignalPrimary>(load_sym(c"vodka_mgpu_signal_primary")?)
    };
    let submit_plain: FnSubmitPlain = unsafe {
        std::mem::transmute::<usize, FnSubmitPlain>(load_sym(c"vodka_mgpu_submit_plain")?)
    };
    let submit_upscale: Option<FnSubmitUpscale> = load_sym(c"vodka_mgpu_submit_upscale")
        .map(|p| unsafe { std::mem::transmute::<usize, FnSubmitUpscale>(p) });
    let submit_fg: FnSubmitFg =
        unsafe { std::mem::transmute::<usize, FnSubmitFg>(load_sym(c"vodka_mgpu_submit_fg")?) };
    let submit_xess: Option<FnSubmitXess> = load_sym(c"vodka_mgpu_submit_xess")
        .map(|p| unsafe { std::mem::transmute::<usize, FnSubmitXess>(p) });
    let present_kept: FnPresentKept = unsafe {
        std::mem::transmute::<usize, FnPresentKept>(load_sym(c"vodka_mgpu_present_kept")?)
    };
    let set_upscale: Option<FnSetUpscale> = load_sym(c"vodka_mgpu_set_upscale")
        .map(|p| unsafe { std::mem::transmute::<usize, FnSetUpscale>(p) });
    let set_frame_warp_fn: Option<FnSetFrameWarp> = load_sym(c"vodka_mgpu_set_frame_warp")
        .map(|p| unsafe { std::mem::transmute::<usize, FnSetFrameWarp>(p) });
    let frame_warp_us_fn: Option<FnFrameWarpUs> = load_sym(c"vodka_mgpu_frame_warp_us")
        .map(|p| unsafe { std::mem::transmute::<usize, FnFrameWarpUs>(p) });
    let shutdown_fn: Option<FnShutdown> = load_sym(c"vodka_mgpu_shutdown")
        .map(|p| unsafe { std::mem::transmute::<usize, FnShutdown>(p) });

    let luid_c = CString::new(luid.as_str()).ok()?;
    let mut name_buf = [0i8; 256];
    let rc = unsafe {
        init_fn(
            primary_device.as_raw(),
            luid_c.as_ptr(),
            mode,
            name_buf.as_mut_ptr(),
            name_buf.len(),
        )
    };
    if rc != 0 {
        let detail = read_err(last_error);
        tracing::warn!(
            rc,
            luid = %luid,
            detail = %detail,
            "mgpu-offload: secondary GPU init failed; falling back to primary GPU"
        );
        return None;
    }
    let sharp_val = sharpen_setting();
    if let Some(f) = set_upscale {
        let _ = f(sharp_val);
    }
    let name = unsafe { CStr::from_ptr(name_buf.as_ptr()) }
        .to_string_lossy()
        .into_owned();
    let active_mode = mode_fn();
    let has_sec_sr = (active_mode & (MODE_UPSCALING_XESS | MODE_UPSCALING_FSR)) != 0;
    let bypass_jitter_effective = has_sec_sr
        && !matches!(
            std::env::var("LARP_MGPU_BYPASS_JITTER")
                .unwrap_or_default()
                .trim()
                .to_ascii_lowercase()
                .as_str(),
            "0" | "false" | "off" | "no"
        );
    let out_res_desc = match output_res_override() {
        Some((w, h)) => format!("{w}x{h}"),
        None => "same".to_owned(),
    };
    let sharp_desc = if sharp_val < 0.0 {
        "auto".to_owned()
    } else if sharp_val <= 0.001 {
        "off".to_owned()
    } else {
        format!("{:.0}%", sharp_val * 100.0)
    };
    let mode_label = match active_mode {
        m if m == MODE_UPSCALING_XESS => "xess_up",
        m if m == MODE_FRAMEGEN_XESS => "xessfg",
        m if m == (MODE_UPSCALING_XESS | MODE_FRAMEGEN_XESS) => "xess_up_fg",
        m if m == MODE_UPSCALING_FSR => "fsr_up",
        m if m == MODE_FRAMEGEN_FSR => "framegen",
        m if m == (MODE_UPSCALING_FSR | MODE_FRAMEGEN_FSR) => "fsr_up_fg",
        _ => "custom",
    };
    tracing::info!(
        gpu = %name,
        luid = %luid,
        mode = mode_label,
        mode_bits = active_mode,
        output_res = %out_res_desc,
        rcas_sharpen = %sharp_desc,
        async_present = async_present_enabled(),
        early_copy = early_cross_copy_enabled(),
        bypass_upscaler = bypass_upscaler_requested(),
        bypass_jitter = bypass_jitter_effective,
        dma_copy = dma_copy_enabled(),
        frame_warp = crate::framewarp::mgpu_enabled(),
        dll = %dll_path.display(),
        "mgpu-offload v7 (Aperol v4.2): secondary GPU active (XeSS2/FSR3 temporal SR + Halton jitter + GPU 2 Async Frame Warp + FSR1 EASU/RCAS + GPU 1/2 COPY DMA)"
    );
    Some(Api {
        mode: active_mode,
        last_error,
        secondary_device: sec_dev,
        secondary_queue: sec_queue,
        wait_idle,
        stats_fn,
        begin_frame,
        acquire_ring_slot,
        alloc_cross_slot,
        free_cross_slot,
        signal_primary,
        submit_plain,
        submit_upscale,
        submit_fg,
        submit_xess,
        present_kept,
        set_frame_warp: set_frame_warp_fn,
        frame_warp_us: frame_warp_us_fn,
        shutdown_fn,
    })
}

pub(crate) fn set_frame_warp(params: Option<&FrameWarpParams>) {
    let Some(Some(api)) = API.get() else {
        return;
    };
    let Some(f) = api.set_frame_warp else {
        return;
    };
    let ptr = match params {
        Some(p) => p as *const FrameWarpParams,
        None => std::ptr::null(),
    };
    unsafe {
        let _ = f(ptr);
    }
}

pub(crate) fn frame_warp_us() -> u32 {
    let Some(Some(api)) = API.get() else {
        return 0;
    };
    api.frame_warp_us.map_or(0, |f| f())
}

fn parse_res_pair(raw: &str) -> Option<(u32, u32)> {
    let clean = raw.trim().to_ascii_lowercase();
    if clean.is_empty() || matches!(clean.as_str(), "same" | "off" | "default" | "auto") {
        return None;
    }
    let (w, h) = clean.split_once('x')?;
    let w: u32 = w.trim().parse().ok()?;
    let h: u32 = h.trim().parse().ok()?;
    if (640..=7680).contains(&w) && (360..=4320).contains(&h) {
        Some((w & !1, h & !1))
    } else {
        None
    }
}

pub(crate) fn output_res_override() -> Option<(u32, u32)> {
    static RES: OnceLock<Option<(u32, u32)>> = OnceLock::new();
    *RES.get_or_init(|| {
        std::env::var("LARP_MGPU_OUTPUT_RES")
            .ok()
            .and_then(|v| parse_res_pair(&v))
    })
}

/// Returns `< 0.0` for auto (0.4 when upscaling, 0.0 otherwise), or explicit `0.0..=1.0`.
pub(crate) fn sharpen_setting() -> f32 {
    static SHARP: OnceLock<f32> = OnceLock::new();
    *SHARP.get_or_init(|| {
        let Ok(raw) = std::env::var("LARP_MGPU_SHARPEN") else {
            return -1.0;
        };
        let clean = raw.trim().to_ascii_lowercase();
        if clean.is_empty() || clean == "auto" || clean == "default" {
            return -1.0;
        }
        if matches!(clean.as_str(), "off" | "false" | "no" | "0" | "0.0") {
            return 0.0;
        }
        clean
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
            .map_or(-1.0, |v| {
                // Accept both 0.0..=1.0 and 0..=100 percentage inputs cleanly.
                let norm = if v > 1.0 && v <= 100.0 { v / 100.0 } else { v };
                norm.clamp(0.0, 1.0)
            })
    })
}

/// Target swap chain dimensions on GPU 2 (`LARP_MGPU_OUTPUT_RES`), or `(src_w, src_h)` when
/// Multi-GPU offload is inactive or set to `same`.
pub(crate) fn output_size_for(src_w: u32, src_h: u32) -> (u32, u32) {
    if !is_active() {
        return (src_w, src_h);
    }
    LAST_GAME_RES.store((u64::from(src_w) << 32) | u64::from(src_h), Relaxed);
    let sr = secondary_sr_kind();
    let Some((out_w, out_h)) = output_res_override() else {
        static LOGGED_NATIVE: AtomicBool = AtomicBool::new(false);
        if sr != SecondarySrKind::None && !LOGGED_NATIVE.swap(true, Relaxed) {
            let sr_name = match sr {
                SecondarySrKind::XeSS => "Intel XeSS 2.0 Native AA",
                SecondarySrKind::Fsr => "AMD FSR 3.1.6 Native AA",
                SecondarySrKind::None => "FSR1",
            };
            tracing::info!(
                game_res = format_args!("{src_w}x{src_h}"),
                upscaler = sr_name,
                "mgpu-offload: GPU 2 temporal SR active at 1:1 Native AA"
            );
        }
        return (src_w, src_h);
    };
    static LOGGED: AtomicBool = AtomicBool::new(false);
    if !LOGGED.swap(true, Relaxed) {
        let sr_name = match sr {
            SecondarySrKind::XeSS => "Intel XeSS 2.0 SR",
            SecondarySrKind::Fsr => "AMD FSR 3.1.6 SR",
            SecondarySrKind::None => "FSR1 EASU",
        };
        if out_w == src_w && out_h == src_h {
            tracing::info!(
                game_res = format_args!("{src_w}x{src_h}"),
                output_res = format_args!("{out_w}x{out_h}"),
                upscaler = sr_name,
                "mgpu-offload: GPU 2 output matches game resolution (1:1)"
            );
        } else if out_w < src_w || out_h < src_h {
            tracing::warn!(
                game_res = format_args!("{src_w}x{src_h}"),
                output_res = format_args!("{out_w}x{out_h}"),
                upscaler = sr_name,
                "mgpu-offload: GPU 2 output_res is smaller than game_res (accidental downscale; lower game resolution or raise LARP_MGPU_OUTPUT_RES)"
            );
        } else {
            tracing::info!(
                game_res = format_args!("{src_w}x{src_h}"),
                output_res = format_args!("{out_w}x{out_h}"),
                upscaler = sr_name,
                "mgpu-offload: GPU 2 output upscaling active"
            );
        }
    }
    (out_w, out_h)
}

/// Short telemetry label for the full F9 overlay when GPU 2 temporal SR, EASU, or RCAS is active.
pub(crate) fn output_sr_label() -> Option<String> {
    if !presents_on_secondary() {
        return None;
    }
    let sr = secondary_sr_kind();
    let out = output_res_override();
    let sharp = sharpen_setting();
    let eff_sharp = if sharp >= 0.0 {
        sharp
    } else if out.is_some() {
        0.4
    } else {
        0.0
    };
    let tag = match sr {
        SecondarySrKind::XeSS => "XeSS2",
        SecondarySrKind::Fsr => "FSR3",
        SecondarySrKind::None => "FSR1",
    };
    let bp = bypass_live();
    match (sr, out, eff_sharp > 0.001, bp) {
        (_, Some((w, h)), true, true) => Some(format!("{tag} {w}x{h} BP {:.0}%", eff_sharp * 100.0)),
        (_, Some((w, h)), false, true) => Some(format!("{tag} {w}x{h} BP")),
        (_, Some((w, h)), true, false) => Some(format!("{tag} {w}x{h} RCAS {:.0}%", eff_sharp * 100.0)),
        (_, Some((w, h)), false, false) => Some(format!("{tag} {w}x{h}")),
        (SecondarySrKind::XeSS | SecondarySrKind::Fsr, None, true, true) => {
            Some(format!("{tag} Native BP {:.0}%", eff_sharp * 100.0))
        }
        (SecondarySrKind::XeSS | SecondarySrKind::Fsr, None, false, true) => {
            Some(format!("{tag} Native BP"))
        }
        (SecondarySrKind::XeSS | SecondarySrKind::Fsr, None, true, false) => {
            Some(format!("{tag} Native RCAS {:.0}%", eff_sharp * 100.0))
        }
        (SecondarySrKind::XeSS | SecondarySrKind::Fsr, None, false, false) => {
            Some(format!("{tag} Native"))
        }
        (SecondarySrKind::None, None, true, true) => Some(format!("BP RCAS {:.0}%", eff_sharp * 100.0)),
        (SecondarySrKind::None, None, true, false) => Some(format!("RCAS {:.0}%", eff_sharp * 100.0)),
        (SecondarySrKind::None, None, false, true) => Some("GPU1 Bypass".to_owned()),
        (SecondarySrKind::None, None, false, false) => None,
    }
}

pub(crate) fn is_active() -> bool {
    API.get().and_then(|o| o.as_ref()).is_some()
}

/// Returns `true` when the active Multi-GPU mode expects Depth + Motion Vectors for SR/FG/FW.
pub(crate) fn expects_depth_mv() -> bool {
    API.get().and_then(|o| o.as_ref()).is_some_and(|a| {
        (a.mode & (MODE_UPSCALING_FSR | MODE_FRAMEGEN_FSR | MODE_FRAMEGEN_XESS | MODE_UPSCALING_XESS)) != 0
    })
}

/// Returns `true` once GPU 2 has received Depth + Motion Vectors from the title's upscaler hook.
pub(crate) fn ever_had_inputs() -> bool {
    EVER_HAD_DEPTH_MV.load(Relaxed)
}

/// Logs a one-time diagnostic warning when GPU 2 expects Depth/MV but none arrived (e.g. TAAU active).
pub(crate) fn warn_missing_inputs_once() {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Relaxed) {
        tracing::warn!(
            "mgpu-offload: GPU 2 has not received Depth/Motion Vectors (upscaler may be set to Game Default/TAAU; select DLSS, FSR, or XeSS in settings for GPU 2 FG/SR/Frame Warp)"
        );
    }
}

/// Returns `Some((game_w, game_h, out_w, out_h))` if Multi-GPU output resolution is smaller than game resolution.
pub(crate) fn downscale_warning() -> Option<(u32, u32, u32, u32)> {
    if !is_active() {
        return None;
    }
    let packed = LAST_GAME_RES.load(Relaxed);
    let gw = (packed >> 32) as u32;
    let gh = (packed & 0xFFFF_FFFF) as u32;
    let (ow, oh) = output_res_override()?;
    if gw > 0 && gh > 0 && (ow < gw || oh < gh) {
        Some((gw, gh, ow, oh))
    } else {
        None
    }
}

pub(crate) fn framegen_active() -> bool {
    API.get()
        .and_then(|o| o.as_ref())
        .is_some_and(|a| a.mode & MODE_FRAMEGEN_FSR != 0)
}

pub(crate) fn secondary_sr_kind() -> SecondarySrKind {
    let Some(api) = API.get().and_then(|o| o.as_ref()) else {
        return SecondarySrKind::None;
    };
    if api.mode & MODE_UPSCALING_XESS != 0 {
        SecondarySrKind::XeSS
    } else if api.mode & MODE_UPSCALING_FSR != 0 {
        SecondarySrKind::Fsr
    } else {
        SecondarySrKind::None
    }
}

pub(crate) fn upscaling_active() -> bool {
    secondary_sr_kind() != SecondarySrKind::None
}

pub(crate) fn xess_fg_enabled() -> bool {
    XESS_FG_REQUESTED.load(Relaxed) && is_active()
}

#[allow(dead_code)]
pub(crate) fn xess_fg_active_now() -> bool {
    xess_fg_enabled() && presents_on_secondary() && crate::xefg::presents()
}

/// Drains GPU 1 DMA + GPU 2 worker and releases secondary GPU resources cleanly.
pub fn shutdown() {
    wait_idle();
    if let Some(api) = API.get().and_then(|o| o.as_ref())
        && let Some(f) = api.shutdown_fn
    {
        f();
    }
}

pub(crate) fn set_secondary_swapchain(active: bool) {
    SECONDARY_SWAPCHAIN.store(active, Relaxed);
}

pub(crate) fn presents_on_secondary() -> bool {
    is_active() && SECONDARY_SWAPCHAIN.load(Relaxed)
}

pub(crate) fn secondary_device_raw() -> Option<*mut c_void> {
    let api = API.get()?.as_ref()?;
    let ptr = (api.secondary_device)();
    (!ptr.is_null()).then_some(ptr)
}

pub(crate) fn secondary_device_cloned() -> Option<ID3D12Device> {
    let raw = secondary_device_raw()?;
    let dev = unsafe { ID3D12Device::from_raw_borrowed(&raw) }?;
    Some(dev.clone())
}

pub(crate) fn secondary_queue_cloned() -> Option<ID3D12CommandQueue> {
    let api = API.get()?.as_ref()?;
    let raw = (api.secondary_queue)();
    if raw.is_null() {
        return None;
    }
    let queue = unsafe { ID3D12CommandQueue::from_raw_borrowed(&raw) }?;
    Some(queue.clone())
}

pub(crate) fn wait_idle() {
    // Drain GPU 1's dedicated DMA copy queue and the async GPU 2 present worker BEFORE
    // waiting on GPU 2 or resizing swap-chain buffers.
    wait_primary_dma_idle();
    drain_worker();
    if let Some(api) = API.get().and_then(|o| o.as_ref()) {
        let _ = (api.wait_idle)();
    }
    let old = {
        let mut guard = RING_HOLDS.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::replace(&mut *guard, [const { None }; RING_LEN])
    };
    drop(old);
}

pub(crate) fn stats() -> Option<SecondaryStats> {
    let api = API.get()?.as_ref()?;
    let f = api.stats_fn?;
    let mut out = SecondaryStats::default();
    if unsafe { f(&mut out) } == 0 && out.active != 0 {
        Some(out)
    } else {
        None
    }
}

pub(crate) fn begin_frame() -> Option<u32> {
    let api = API.get()?.as_ref()?;
    let mut idx = 0u32;
    let rc = unsafe { (api.begin_frame)(&mut idx) };
    if rc == 0 {
        // GPU 2's fence for `idx` has completed inside `vodka_mgpu_begin_frame`; safe to release holds.
        release_ring_hold(idx);
        Some(idx)
    } else {
        None
    }
}

pub(crate) fn acquire_ring_like(
    ring_idx: u32,
    slot: u32,
    tex: &ID3D12Resource,
    format_override: Option<DXGI_FORMAT>,
    uav_on_secondary: bool,
) -> Option<SlotInfo> {
    let api = API.get()?.as_ref()?;
    let desc = unsafe { tex.GetDesc() };
    let fmt = format_override.unwrap_or(desc.Format);
    let mut flags_key = u32::from(uav_on_secondary);
    if (desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL).0 != 0 {
        flags_key |= 2;
    }
    let mut info = std::mem::MaybeUninit::<SlotInfo>::zeroed();
    let rc = unsafe {
        (api.acquire_ring_slot)(
            ring_idx,
            slot,
            desc.Width as u32,
            desc.Height,
            fmt.0 as u32,
            flags_key,
            info.as_mut_ptr(),
        )
    };
    if rc != 0 {
        static SAID: AtomicBool = AtomicBool::new(false);
        if !SAID.swap(true, Relaxed) {
            let detail = read_err(api.last_error);
            tracing::error!(
                ring_idx,
                slot,
                rc,
                width = desc.Width,
                height = desc.Height,
                format = fmt.0,
                flags_key,
                detail = %detail,
                "mgpu-offload: acquire_ring_slot failed"
            );
        }
        return None;
    }
    Some(unsafe { info.assume_init() })
}

pub(crate) fn alloc_cross_slot_like(tex: &ID3D12Resource) -> Option<(u64, SlotInfo, (u64, u32, i32, u32))> {
    let api = API.get()?.as_ref()?;
    let desc = unsafe { tex.GetDesc() };
    let mut flags_key = 0u32;
    if (desc.Flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL).0 != 0 {
        flags_key |= 2;
    }
    let mut handle = 0u64;
    let mut info = std::mem::MaybeUninit::<SlotInfo>::zeroed();
    let rc = unsafe {
        (api.alloc_cross_slot)(
            desc.Width as u32,
            desc.Height,
            desc.Format.0 as u32,
            flags_key,
            &mut handle,
            info.as_mut_ptr(),
        )
    };
    if rc != 0 || handle == 0 {
        return None;
    }
    let key = (desc.Width, desc.Height, desc.Format.0, flags_key);
    Some((handle, unsafe { info.assume_init() }, key))
}

pub(crate) fn free_cross_slot(handle: u64) {
    if handle == 0 {
        return;
    }
    if let Some(api) = API.get().and_then(|o| o.as_ref()) {
        let _ = (api.free_cross_slot)(handle);
    }
}

pub(crate) fn signal_primary(host: &crate::host::Host) -> Option<u64> {
    let api = API.get()?.as_ref()?;
    let mut p2s_val = 0u64;
    let rc = unsafe { (api.signal_primary)(host.graphics_queue().as_raw(), &mut p2s_val) };
    (rc == 0 && p2s_val != 0).then_some(p2s_val)
}

pub(crate) fn copy_tex_to_shared(
    list: &ID3D12GraphicsCommandList,
    src_tex: &ID3D12Resource,
    slot: &SlotInfo,
) -> bool {
    let Some(dst_buf) = (unsafe { ID3D12Resource::from_raw_borrowed(&slot.primary_buffer) }) else {
        return false;
    };
    let dst = D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { std::mem::transmute_copy(dst_buf) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 {
            PlacedFootprint: slot.footprint,
        },
    };
    let src = D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { std::mem::transmute_copy(src_tex) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    };
    unsafe { list.CopyTextureRegion(&dst, 0, 0, 0, &src, None) };
    true
}

unsafe extern "C" fn overlay_trampoline(
    list_raw: *mut c_void,
    back_raw: *mut c_void,
    width: u32,
    height: u32,
    dxgi_format: u32,
    user: *mut c_void,
) {
    if !crate::overlay::shown() || user.is_null() {
        return;
    }
    let host = unsafe { &*user.cast::<crate::host::Host>() };
    let Some(list) = (unsafe { ID3D12GraphicsCommandList::from_raw_borrowed(&list_raw) }) else {
        return;
    };
    let Some(back) = (unsafe { ID3D12Resource::from_raw_borrowed(&back_raw) }) else {
        return;
    };
    if let Some(bufs) = crate::overlay::record(
        host,
        list,
        back,
        DXGI_FORMAT(dxgi_format as i32),
        width,
        height,
    ) {
        hold_overlay(bufs);
    }
}

fn hdr_params() -> (u32, f32) {
    let hdr = crate::hdr::hdr_active();
    let flags = if hdr { 3 } else { 0 };
    (flags, crate::hdr::paper_white())
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn submit_plain(
    host: &crate::host::Host,
    ring_idx: u32,
    p2s_val: u64,
    swap_chain: &IDXGISwapChain3,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    sync_interval: u32,
    present_flags: DXGI_PRESENT,
) -> Result<HRESULT, String> {
    let api = API
        .get()
        .and_then(|o| o.as_ref())
        .ok_or("mgpu offload not active")?;
    let (hdr_flags, paper_white) = hdr_params();
    let mut hr = 0i32;
    let rc = unsafe {
        (api.submit_plain)(
            ring_idx,
            host.graphics_queue().as_raw(),
            p2s_val,
            swap_chain.as_raw(),
            width,
            height,
            format.0 as u32,
            sync_interval,
            present_flags.0,
            hdr_flags,
            paper_white,
            Some(overlay_trampoline),
            (host as *const crate::host::Host).cast_mut().cast(),
            &mut hr,
        )
    };
    if rc != 0 {
        let detail = read_err(api.last_error);
        return Err(if detail.is_empty() {
            format!("vodka_mgpu_submit_plain failed ({rc})")
        } else {
            format!("vodka_mgpu_submit_plain failed ({rc}): {detail}")
        });
    }
    Ok(HRESULT(hr))
}

struct SrCallbackState {
    kind: SecondarySrKind,
    meta: SrFrameMeta,
}

unsafe extern "C" fn sr_trampoline(
    list_raw: *mut c_void,
    color_raw: *mut c_void,
    depth_raw: *mut c_void,
    vec_raw: *mut c_void,
    out_raw: *mut c_void,
    in_w: u32,
    in_h: u32,
    out_w: u32,
    out_h: u32,
    mv_w: u32,
    mv_h: u32,
    color_fmt: u32,
    user: *mut c_void,
) -> i32 {
    if user.is_null() {
        return -1;
    }
    let st = unsafe { &*user.cast::<SrCallbackState>() };
    let (Some(list), Some(color), Some(depth), Some(vecs), Some(out)) = (
        unsafe { ID3D12GraphicsCommandList::from_raw_borrowed(&list_raw) },
        unsafe { ID3D12Resource::from_raw_borrowed(&color_raw) },
        unsafe { ID3D12Resource::from_raw_borrowed(&depth_raw) },
        unsafe { ID3D12Resource::from_raw_borrowed(&vec_raw) },
        unsafe { ID3D12Resource::from_raw_borrowed(&out_raw) },
    ) else {
        return -1;
    };
    let sx = in_w.max(1) as f32 / mv_w.max(1) as f32;
    let sy = in_h.max(1) as f32 / mv_h.max(1) as f32;
    let base_vx = if st.meta.vectors_scale[0] == 0.0 || !st.meta.vectors_scale[0].is_finite() {
        1.0
    } else {
        st.meta.vectors_scale[0]
    };
    let base_vy = if st.meta.vectors_scale[1] == 0.0 || !st.meta.vectors_scale[1].is_finite() {
        1.0
    } else {
        st.meta.vectors_scale[1]
    };
    let eff_scale = [base_vx * sx, base_vy * sy];
    let hdr_linear = DXGI_FORMAT(color_fmt as i32)
        == windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_R16G16B16A16_FLOAT;
    let res = match st.kind {
        SecondarySrKind::XeSS => crate::xess::execute_secondary(
            list,
            color,
            depth,
            vecs,
            out,
            [in_w, in_h],
            [out_w, out_h],
            eff_scale,
            st.meta.jitter,
            st.meta.vectors_jittered,
            st.meta.depth_inverted,
            hdr_linear,
            st.meta.reset,
        ),
        SecondarySrKind::Fsr => crate::fsr::execute_secondary(
            list,
            color,
            depth,
            vecs,
            out,
            [in_w, in_h],
            [out_w, out_h],
            eff_scale,
            st.meta.jitter,
            st.meta.vectors_jittered,
            st.meta.planes,
            st.meta.fov,
            st.meta.depth_inverted,
            hdr_linear,
            st.meta.reset,
        ),
        SecondarySrKind::None => Err("no GPU 2 temporal SR selected".into()),
    };
    if res.is_ok() { 0 } else { -2 }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn submit_upscale(
    host: &crate::host::Host,
    ring_idx: u32,
    p2s_val: u64,
    depth_cross_handle: u64,
    vectors_cross_handle: u64,
    swap_chain: &IDXGISwapChain3,
    has_sr_inputs: bool,
    has_ui: bool,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    sync_interval: u32,
    present_flags: DXGI_PRESENT,
    sr_meta: Option<SrFrameMeta>,
) -> Result<HRESULT, String> {
    let api = API
        .get()
        .and_then(|o| o.as_ref())
        .ok_or("mgpu offload not active")?;
    let func = api
        .submit_upscale
        .ok_or("vodka_mgpu_submit_upscale symbol missing")?;
    let (hdr_flags, paper_white) = hdr_params();
    let kind = secondary_sr_kind();
    let mut sr_state = sr_meta.map(|meta| SrCallbackState { kind, meta });
    let (sr_cb, sr_ctx): (Option<SrRecordCb>, *mut c_void) = match sr_state.as_mut() {
        Some(st) if kind != SecondarySrKind::None && has_sr_inputs => {
            (Some(sr_trampoline), (st as *mut SrCallbackState).cast())
        }
        _ => (None, std::ptr::null_mut()),
    };
    let mut hr = 0i32;
    let rc = unsafe {
        func(
            ring_idx,
            host.graphics_queue().as_raw(),
            p2s_val,
            depth_cross_handle,
            vectors_cross_handle,
            swap_chain.as_raw(),
            u32::from(has_sr_inputs),
            u32::from(has_ui),
            width,
            height,
            format.0 as u32,
            sync_interval,
            present_flags.0,
            hdr_flags,
            paper_white,
            sr_cb,
            sr_ctx,
            Some(overlay_trampoline),
            (host as *const crate::host::Host).cast_mut().cast(),
            &mut hr,
        )
    };
    if rc != 0 {
        let detail = read_err(api.last_error);
        return Err(if detail.is_empty() {
            format!("vodka_mgpu_submit_upscale failed ({rc})")
        } else {
            format!("vodka_mgpu_submit_upscale failed ({rc}): {detail}")
        });
    }
    Ok(HRESULT(hr))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn submit_fg<F>(
    host: &crate::host::Host,
    ring_idx: u32,
    p2s_val: u64,
    depth_cross_handle: u64,
    vectors_cross_handle: u64,
    swap_chain: &IDXGISwapChain3,
    has_ui: bool,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    sync_interval: u32,
    present_flags: DXGI_PRESENT,
    sr_meta: Option<SrFrameMeta>,
    mut record_fg: F,
) -> (Result<(), String>, HRESULT)
where
    F: FnMut(
        &ID3D12GraphicsCommandList,
        &ID3D12Resource,
        &ID3D12Resource,
        &ID3D12Resource,
        &ID3D12Resource,
    ) -> Result<(), String>,
{
    struct Ctx<'a, F> {
        record: &'a mut F,
        err: Option<String>,
    }
    unsafe extern "C" fn trampoline<F>(
        list_raw: *mut c_void,
        depth_raw: *mut c_void,
        vec_raw: *mut c_void,
        pic_raw: *mut c_void,
        out_raw: *mut c_void,
        user: *mut c_void,
    ) -> i32
    where
        F: FnMut(
            &ID3D12GraphicsCommandList,
            &ID3D12Resource,
            &ID3D12Resource,
            &ID3D12Resource,
            &ID3D12Resource,
        ) -> Result<(), String>,
    {
        let ctx = unsafe { &mut *user.cast::<Ctx<'_, F>>() };
        let (Some(list), Some(depth), Some(vecs), Some(pic), Some(out)) = (
            unsafe { ID3D12GraphicsCommandList::from_raw_borrowed(&list_raw) },
            unsafe { ID3D12Resource::from_raw_borrowed(&depth_raw) },
            unsafe { ID3D12Resource::from_raw_borrowed(&vec_raw) },
            unsafe { ID3D12Resource::from_raw_borrowed(&pic_raw) },
            unsafe { ID3D12Resource::from_raw_borrowed(&out_raw) },
        ) else {
            ctx.err = Some("secondary resource null in fg trampoline".into());
            return -1;
        };
        match (ctx.record)(list, depth, vecs, pic, out) {
            Ok(()) => 0,
            Err(e) => {
                ctx.err = Some(e);
                -2
            }
        }
    }

    let Some(api) = API.get().and_then(|o| o.as_ref()) else {
        return (Err("mgpu offload not active".into()), HRESULT(0));
    };
    let (hdr_flags, paper_white) = hdr_params();
    let kind = secondary_sr_kind();
    let mut sr_state = sr_meta.map(|meta| SrCallbackState { kind, meta });
    let (sr_cb, sr_ctx): (Option<SrRecordCb>, *mut c_void) = match sr_state.as_mut() {
        Some(st) if kind != SecondarySrKind::None => {
            (Some(sr_trampoline), (st as *mut SrCallbackState).cast())
        }
        _ => (None, std::ptr::null_mut()),
    };
    let mut ctx = Ctx {
        record: &mut record_fg,
        err: None,
    };
    let mut hr = 0i32;
    let rc = unsafe {
        (api.submit_fg)(
            ring_idx,
            host.graphics_queue().as_raw(),
            p2s_val,
            depth_cross_handle,
            vectors_cross_handle,
            swap_chain.as_raw(),
            u32::from(has_ui),
            width,
            height,
            format.0 as u32,
            sync_interval,
            present_flags.0,
            hdr_flags,
            paper_white,
            sr_cb,
            sr_ctx,
            Some(trampoline::<F>),
            (&raw mut ctx).cast(),
            Some(overlay_trampoline),
            (host as *const crate::host::Host).cast_mut().cast(),
            &mut hr,
        )
    };
    if let Some(err) = ctx.err {
        return (Err(err), HRESULT(hr));
    }
    if rc != 0 {
        let detail = read_err(api.last_error);
        let msg = if detail.is_empty() {
            format!("vodka_mgpu_submit_fg failed ({rc})")
        } else {
            format!("vodka_mgpu_submit_fg failed ({rc}): {detail}")
        };
        return (Err(msg), HRESULT(hr));
    }
    (Ok(()), HRESULT(hr))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn submit_xess<F, P>(
    host: &crate::host::Host,
    ring_idx: u32,
    p2s_val: u64,
    depth_cross_handle: u64,
    vectors_cross_handle: u64,
    swap_chain: &IDXGISwapChain3,
    has_fg_inputs: bool,
    has_ui: bool,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    sync_interval: u32,
    present_flags: DXGI_PRESENT,
    sr_meta: Option<SrFrameMeta>,
    mut tag_fn: F,
    mut pre_present_fn: P,
) -> Result<HRESULT, String>
where
    F: FnMut(
        &ID3D12GraphicsCommandList,
        Option<&ID3D12Resource>,
        Option<&ID3D12Resource>,
        &ID3D12Resource,
        D3D12_RESOURCE_STATES,
        [u32; 2],
    ) -> bool,
    P: FnMut(),
{
    struct Ctx<'a, F, P> {
        tag_fn: &'a mut F,
        pre_present_fn: &'a mut P,
        tagged: bool,
    }
    unsafe extern "C" fn tag_trampoline<F, P>(
        list_raw: *mut c_void,
        depth_raw: *mut c_void,
        vec_raw: *mut c_void,
        hudless_raw: *mut c_void,
        hudless_state: i32,
        w: u32,
        h: u32,
        user: *mut c_void,
    ) -> i32
    where
        F: FnMut(
            &ID3D12GraphicsCommandList,
            Option<&ID3D12Resource>,
            Option<&ID3D12Resource>,
            &ID3D12Resource,
            D3D12_RESOURCE_STATES,
            [u32; 2],
        ) -> bool,
        P: FnMut(),
    {
        let ctx = unsafe { &mut *user.cast::<Ctx<'_, F, P>>() };
        let (Some(list), Some(hudless)) = (
            unsafe { ID3D12GraphicsCommandList::from_raw_borrowed(&list_raw) },
            unsafe { ID3D12Resource::from_raw_borrowed(&hudless_raw) },
        ) else {
            return -1;
        };
        let depth = (!depth_raw.is_null())
            .then(|| unsafe { ID3D12Resource::from_raw_borrowed(&depth_raw) })
            .flatten();
        let vecs = (!vec_raw.is_null())
            .then(|| unsafe { ID3D12Resource::from_raw_borrowed(&vec_raw) })
            .flatten();
        ctx.tagged = (ctx.tag_fn)(list, depth, vecs, hudless, D3D12_RESOURCE_STATES(hudless_state), [w, h]);
        if ctx.tagged { 0 } else { 1 }
    }
    unsafe extern "C" fn pre_present_trampoline<F, P>(user: *mut c_void)
    where
        F: FnMut(
            &ID3D12GraphicsCommandList,
            Option<&ID3D12Resource>,
            Option<&ID3D12Resource>,
            &ID3D12Resource,
            D3D12_RESOURCE_STATES,
            [u32; 2],
        ) -> bool,
        P: FnMut(),
    {
        let ctx = unsafe { &mut *user.cast::<Ctx<'_, F, P>>() };
        (ctx.pre_present_fn)();
    }

    let api = API
        .get()
        .and_then(|o| o.as_ref())
        .ok_or("mgpu offload not active")?;
    let func = api.submit_xess.ok_or("vodka_mgpu_submit_xess symbol missing")?;
    let (hdr_flags, paper_white) = hdr_params();
    let kind = secondary_sr_kind();
    let mut sr_state = sr_meta.map(|meta| SrCallbackState { kind, meta });
    let (sr_cb, sr_ctx): (Option<SrRecordCb>, *mut c_void) = match sr_state.as_mut() {
        Some(st) if kind != SecondarySrKind::None && has_fg_inputs => {
            (Some(sr_trampoline), (st as *mut SrCallbackState).cast())
        }
        _ => (None, std::ptr::null_mut()),
    };
    let mut ctx = Ctx {
        tag_fn: &mut tag_fn,
        pre_present_fn: &mut pre_present_fn,
        tagged: false,
    };
    let mut hr = 0i32;
    let rc = unsafe {
        func(
            ring_idx,
            host.graphics_queue().as_raw(),
            p2s_val,
            depth_cross_handle,
            vectors_cross_handle,
            swap_chain.as_raw(),
            u32::from(has_fg_inputs),
            u32::from(has_ui),
            width,
            height,
            format.0 as u32,
            sync_interval,
            present_flags.0,
            hdr_flags,
            paper_white,
            sr_cb,
            sr_ctx,
            Some(tag_trampoline::<F, P>),
            Some(pre_present_trampoline::<F, P>),
            (&raw mut ctx).cast(),
            Some(overlay_trampoline),
            (host as *const crate::host::Host).cast_mut().cast(),
            &mut hr,
        )
    };
    if rc != 0 {
        let detail = read_err(api.last_error);
        return Err(if detail.is_empty() {
            format!("vodka_mgpu_submit_xess failed ({rc})")
        } else {
            format!("vodka_mgpu_submit_xess failed ({rc}): {detail}")
        });
    }
    Ok(HRESULT(hr))
}

pub(crate) fn present_kept(
    host: &crate::host::Host,
    swap_chain: &IDXGISwapChain3,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    sync_interval: u32,
    present_flags: DXGI_PRESENT,
) -> Result<HRESULT, String> {
    let api = API
        .get()
        .and_then(|o| o.as_ref())
        .ok_or("mgpu offload not active")?;
    let (hdr_flags, paper_white) = hdr_params();
    let mut hr = 0i32;
    let rc = unsafe {
        (api.present_kept)(
            swap_chain.as_raw(),
            width,
            height,
            format.0 as u32,
            sync_interval,
            present_flags.0,
            hdr_flags,
            paper_white,
            Some(overlay_trampoline),
            (host as *const crate::host::Host).cast_mut().cast(),
            &mut hr,
        )
    };
    if rc != 0 {
        let detail = read_err(api.last_error);
        return Err(if detail.is_empty() {
            format!("vodka_mgpu_present_kept failed ({rc})")
        } else {
            format!("vodka_mgpu_present_kept failed ({rc}): {detail}")
        });
    }
    Ok(HRESULT(hr))
}
