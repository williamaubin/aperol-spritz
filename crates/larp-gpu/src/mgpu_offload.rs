//! Optional dynamic loader for `vodka_mgpu_offload.dll` (v4).
//! When `LARP_OFFLOAD_MODE` or `LARP_OFFLOAD_GPU_LUID` are unset/off, nothing
//! is loaded and the single-GPU path runs completely untouched.

use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_FLAG_NONE, D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT,
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT, D3D12_RESOURCE_DESC, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL, D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET,
    D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATES, D3D12_TEXTURE_COPY_LOCATION,
    D3D12_TEXTURE_COPY_LOCATION_0, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, ID3D12CommandQueue, ID3D12Device,
    ID3D12GraphicsCommandList, ID3D12Resource,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{DXGI_PRESENT, IDXGISwapChain3};
use windows::core::{HRESULT, Interface};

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
}

unsafe impl Send for Api {}
unsafe impl Sync for Api {}

static API: OnceLock<Option<Api>> = OnceLock::new();
static SECONDARY_SWAPCHAIN: AtomicBool = AtomicBool::new(false);
static OVERLAY_HOLD: Mutex<VecDeque<Vec<ID3D12Resource>>> = Mutex::new(VecDeque::new());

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
    let Some(host) = crate::host::host() else {
        return;
    };
    let meta = job.meta;
    let sr_meta = if secondary_sr_kind() == SecondarySrKind::XeSS {
        meta.as_ref().map(|m| SrFrameMeta {
            vectors_scale: m.vectors_scale,
            planes: m.planes,
            fov: m.fov,
            depth_inverted: m.depth_inverted,
            reset: m.reset,
        })
    } else {
        None
    };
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
    let Some(host) = crate::host::host() else {
        return;
    };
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
        dll = %dll_path.display(),
        "mgpu-offload v6: secondary GPU active (XeSS2/FSR3 temporal SR + FSR1 EASU/RCAS + COPY DMA + async worker)"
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
    })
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

fn output_res_override() -> Option<(u32, u32)> {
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
    match (sr, out, eff_sharp > 0.001) {
        (_, Some((w, h)), true) => Some(format!("{tag} {w}x{h} RCAS {:.0}%", eff_sharp * 100.0)),
        (_, Some((w, h)), false) => Some(format!("{tag} {w}x{h}")),
        (SecondarySrKind::XeSS | SecondarySrKind::Fsr, None, true) => {
            Some(format!("{tag} Native RCAS {:.0}%", eff_sharp * 100.0))
        }
        (SecondarySrKind::XeSS | SecondarySrKind::Fsr, None, false) => {
            Some(format!("{tag} Native"))
        }
        (SecondarySrKind::None, None, true) => Some(format!("RCAS {:.0}%", eff_sharp * 100.0)),
        (SecondarySrKind::None, None, false) => None,
    }
}

pub(crate) fn is_active() -> bool {
    API.get().and_then(|o| o.as_ref()).is_some()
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

pub(crate) fn xess_fg_active_now() -> bool {
    xess_fg_enabled() && presents_on_secondary() && crate::xefg::presents()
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
    // Drain the async GPU 2 present worker BEFORE waiting on GPU 2 or resizing swap-chain buffers.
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
