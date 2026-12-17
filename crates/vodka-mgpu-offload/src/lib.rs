//! `vodka_mgpu_offload.dll` (v5)
//!
//! One-way asynchronous DirectX 12 secondary-GPU offload engine:
//! - Secondary GPU owns the DXGI SwapChain directly (zero copy-back over PCIe)
//! - 3-frame cross-adapter ring buffer (`CreateHeap` + `CreatePlacedResource`) +
//!   early direct cross-adapter pool for depth/motion-vectors (zero double copy on GPU 1)
//! - Dedicated `D3D12_COMMAND_LIST_TYPE_COPY` DMA engine on GPU 2 overlapping PCIe
//!   copies with 3D/Compute Frame Generation + per-ring local VRAM textures
//! - Native HLSL Compute **FSR 1.0 EASU + RCAS** Output Super Resolution on GPU 2
//!   (decouples GPU 1 scene resolution from GPU 2 swap-chain output resolution)
//! - `ENGINE` mutex unlocked across `swap_chain.Present()` for zero GPU 1 / pacer stall
//! - Live secondary GPU telemetry (`ID3D12QueryHeap` post-Present timestamp covering
//!   XeSS-FG inference + `IDXGIAdapter3` VRAM + PCIe MB/frame)

#![cfg(windows)]

use std::collections::HashMap;
use std::ffi::{CStr, c_char, c_void};
use std::mem::ManuallyDrop;
use std::ptr;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID, RECT};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::Win32::Graphics::Direct3D::{
    D3D_FEATURE_LEVEL_12_0, D3D_PRIMITIVE_TOPOLOGY, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D12::{
    D3D12_BLEND_DESC, D3D12_BLEND_INV_SRC_ALPHA, D3D12_BLEND_ONE, D3D12_BLEND_OP_ADD,
    D3D12_COLOR_WRITE_ENABLE_ALL, D3D12_COMMAND_LIST_TYPE, D3D12_COMMAND_LIST_TYPE_COPY,
    D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_QUEUE_DESC, D3D12_COMMAND_QUEUE_FLAG_NONE,
    D3D12_COMMAND_QUEUE_PRIORITY_NORMAL, D3D12_COMPARISON_FUNC_NEVER,
    D3D12_COMPUTE_PIPELINE_STATE_DESC, D3D12_CPU_DESCRIPTOR_HANDLE, D3D12_CULL_MODE_NONE,
    D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, D3D12_DESCRIPTOR_HEAP_DESC,
    D3D12_DESCRIPTOR_HEAP_FLAG_NONE, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
    D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
    D3D12_DESCRIPTOR_RANGE, D3D12_DESCRIPTOR_RANGE_OFFSET_APPEND, D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
    D3D12_DESCRIPTOR_RANGE_TYPE_UAV, D3D12_FENCE_FLAG_NONE, D3D12_FENCE_FLAG_SHARED,
    D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER, D3D12_FILL_MODE_SOLID, D3D12_FILTER_MIN_MAG_MIP_LINEAR,
    D3D12_GPU_DESCRIPTOR_HANDLE, D3D12_GRAPHICS_PIPELINE_STATE_DESC, D3D12_HEAP_DESC,
    D3D12_HEAP_FLAG_NONE, D3D12_HEAP_FLAG_SHARED, D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER,
    D3D12_HEAP_PROPERTIES, D3D12_HEAP_TYPE_DEFAULT, D3D12_HEAP_TYPE_READBACK,
    D3D12_LOGIC_OP_NOOP, D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, D3D12_QUERY_HEAP_DESC,
    D3D12_QUERY_HEAP_TYPE_TIMESTAMP, D3D12_QUERY_TYPE_TIMESTAMP, D3D12_RANGE,
    D3D12_RASTERIZER_DESC, D3D12_RENDER_TARGET_BLEND_DESC, D3D12_RESOURCE_BARRIER,
    D3D12_RESOURCE_BARRIER_0, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
    D3D12_RESOURCE_BARRIER_FLAG_NONE, D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, D3D12_RESOURCE_DESC,
    D3D12_RESOURCE_DIMENSION_BUFFER, D3D12_RESOURCE_DIMENSION_TEXTURE2D,
    D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER, D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
    D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, D3D12_RESOURCE_FLAG_NONE,
    D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST,
    D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
    D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_PRESENT,
    D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
    D3D12_RESOURCE_STATES, D3D12_RESOURCE_TRANSITION_BARRIER, D3D12_ROOT_CONSTANTS,
    D3D12_ROOT_DESCRIPTOR_TABLE, D3D12_ROOT_PARAMETER, D3D12_ROOT_PARAMETER_0,
    D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    D3D12_ROOT_SIGNATURE_DESC, D3D12_ROOT_SIGNATURE_FLAG_NONE, D3D12_SHADER_BYTECODE,
    D3D12_SHADER_RESOURCE_VIEW_DESC, D3D12_SHADER_RESOURCE_VIEW_DESC_0,
    D3D12_SHADER_VISIBILITY_ALL, D3D12_SHADER_VISIBILITY_PIXEL, D3D12_SRV_DIMENSION_TEXTURE2D,
    D3D12_STATIC_SAMPLER_DESC, D3D12_TEX2D_SRV, D3D12_TEX2D_UAV,
    D3D12_TEXTURE_ADDRESS_MODE_CLAMP, D3D12_TEXTURE_COPY_LOCATION,
    D3D12_TEXTURE_COPY_LOCATION_0, D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
    D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
    D3D12_TEXTURE_LAYOUT_UNKNOWN, D3D12_UAV_DIMENSION_TEXTURE2D,
    D3D12_UNORDERED_ACCESS_VIEW_DESC, D3D12_UNORDERED_ACCESS_VIEW_DESC_0, D3D12_VIEWPORT,
    D3D12CreateDevice, D3D12SerializeRootSignature, D3D_ROOT_SIGNATURE_VERSION_1,
    ID3D12CommandAllocator, ID3D12CommandList, ID3D12CommandQueue, ID3D12Device, ID3D12Fence,
    ID3D12GraphicsCommandList, ID3D12Heap, ID3D12PipelineState, ID3D12QueryHeap, ID3D12Resource,
    ID3D12RootSignature,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_D16_UNORM, DXGI_FORMAT_D32_FLOAT,
    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R16_TYPELESS, DXGI_FORMAT_R16_UNORM,
    DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32_TYPELESS, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_PRESENT,
    DXGI_QUERY_VIDEO_MEMORY_INFO, IDXGIAdapter1, IDXGIAdapter3, IDXGIFactory4, IDXGISwapChain3,
};
use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
use windows::core::{Interface, PCSTR, PCWSTR, s};

pub const ABI_VERSION: u32 = 6;
pub const MODE_OFF: u32 = 0;
pub const MODE_UPSCALING_FSR: u32 = 1 << 0;
pub const MODE_FRAMEGEN_FSR: u32 = 1 << 1;
pub const MODE_FRAMEGEN_XESS: u32 = 1 << 2;
pub const MODE_UPSCALING_XESS: u32 = 1 << 3;

const GENERIC_ALL_ACCESS: u32 = 0x1000_0000;
const RING_LEN: usize = 3;
const SLOTS_PER_FRAME: usize = 4; // 0=depth, 1=vectors, 2=picture, 3=ui
const COMP_SRV_SLOTS: u32 = 64;
const COMP_RTV_SLOTS: u32 = 8;
const FSR1_DESC_SLOTS: u32 = 128;

const COMPOSITE_HLSL: &str = r#"
Texture2D<float4> srcTex : register(t0);
SamplerState linSamp : register(s0);
cbuffer Params : register(b0) {
    float paper_white_nits;
    uint flags;
    float sharpen;
    float rcp_w;
    float rcp_h;
};
struct VSOut {
    float4 pos : SV_Position;
    float2 uv  : TEXCOORD0;
};
VSOut vs_main(uint i : SV_VertexID) {
    VSOut o;
    o.uv = float2(float(i & 1), float(i >> 1)) * 2.0;
    o.pos = float4(o.uv.x * 2.0 - 1.0, 1.0 - o.uv.y * 2.0, 0.0, 1.0);
    return o;
}
float3 linear_to_pq(float3 nits) {
    float3 y = saturate(nits / 10000.0);
    float3 p = pow(y, 0.1593017578125);
    return pow((0.8359375 + 18.8515625 * p) / (1.0 + 18.6875 * p), 78.84375);
}
float4 ps_main(VSOut v) : SV_Target {
    float4 c = srcTex.Sample(linSamp, v.uv);
    if ((flags & 2u) != 0u) {
        float alpha = saturate(c.a);
        float3 straight = c.rgb / max(alpha, 1e-4);
        float3 lin709 = pow(saturate(straight), 2.2);
        float3 lin2020 = float3(
            0.6274039 * lin709.r + 0.3292830 * lin709.g + 0.0433131 * lin709.b,
            0.0690973 * lin709.r + 0.9195404 * lin709.g + 0.0113623 * lin709.b,
            0.0163914 * lin709.r + 0.0880133 * lin709.g + 0.8955953 * lin709.b
        );
        c.rgb = linear_to_pq(lin2020 * paper_white_nits) * alpha;
        c.a = alpha;
        return c;
    }
    return c;
}
"#;

/// AMD FSR 1.0 EASU (Edge-Adaptive Spatial Upsampling) — 12-tap directional Lanczos-2 via Gather.
const FSR1_EASU_HLSL: &str = r#"
Texture2D<float4> srcTex : register(t0);
RWTexture2D<float4> dstTex : register(u0);
SamplerState linSamp : register(s0);
cbuffer FsrParams : register(b0) {
    float4 con0; // (srcW/outW, srcH/outH, 0.5*srcW/outW - 0.5, 0.5*srcH/outH - 0.5)
    float4 con1; // (1/srcW, 1/srcH, 1/srcW, 0.0)
    float4 con2; // (-1/srcW, 1/srcH, 1/srcW, 1/srcH)
    float4 con3; // (0.0, 2/srcH, outW, outH)
};

void easu_set(
    inout float2 dir, inout float len,
    float2 pp, bool biS, bool biT, bool biU, bool biV,
    float lA, float lB, float lC, float lD, float lE
) {
    float w = 0.0;
    if (biS) w = (1.0 - pp.x) * (1.0 - pp.y);
    if (biT) w = pp.x * (1.0 - pp.y);
    if (biU) w = (1.0 - pp.x) * pp.y;
    if (biV) w = pp.x * pp.y;
    float dc = lD - lC;
    float cb = lC - lB;
    float lenX = max(abs(dc), abs(cb));
    lenX = (lenX > 1e-5) ? rcp(lenX) : 0.0;
    float dirX = lD - lB;
    dir.x += dirX * w;
    lenX = saturate(abs(dirX) * lenX);
    lenX *= lenX;
    len += lenX * w;
    float ec = lE - lC;
    float ca = lC - lA;
    float lenY = max(abs(ec), abs(ca));
    lenY = (lenY > 1e-5) ? rcp(lenY) : 0.0;
    float dirY = lE - lA;
    dir.y += dirY * w;
    lenY = saturate(abs(dirY) * lenY);
    lenY *= lenY;
    len += lenY * w;
}

void easu_tap(
    inout float3 aC, inout float aW,
    float2 off, float2 dir, float2 len, float lob, float clp, float3 c
) {
    float2 v;
    v.x = (off.x * dir.x) + (off.y * dir.y);
    v.y = (off.x * (-dir.y)) + (off.y * dir.x);
    v *= len;
    float d2 = min(v.x * v.x + v.y * v.y, clp);
    float wB = 0.4 * d2 - 1.0;
    float wA = lob * d2 - 1.0;
    wB *= wB;
    wA *= wA;
    wB = 1.5625 * wB - 0.5625;
    float w = wB * wA;
    aC += c * w;
    aW += w;
}

[numthreads(8, 8, 1)]
void cs_easu(uint3 tid : SV_DispatchThreadID) {
    uint outW = (uint)con3.z;
    uint outH = (uint)con3.w;
    if (tid.x >= outW || tid.y >= outH) return;

    float2 pp = float2(tid.xy) * con0.xy + con0.zw;
    float2 fp = floor(pp);
    pp -= fp;

    // 4 Gather quads covering exact 12-tap cross around f=(fp.x, fp.y):
    // p0: w=b(0,-1), z=c(1,-1), x=f(0,0), y=g(1,0)
    // p1: w=e(-1,0), z=f(0,0),  x=i(-1,1), y=j(0,1)
    // p2: w=g(1,0),  z=h(2,0),  x=k(1,1),  y=l(2,1)
    // p3: w=j(0,1),  z=k(1,1),  x=n(0,2),  y=o(1,2)
    float2 p0 = fp * con1.xy + con1.zw;
    float2 p1 = p0 + con2.xy;
    float2 p2 = p0 + con2.zw;
    float2 p3 = p0 + con3.xy;

    float4 bczzR = srcTex.GatherRed(linSamp, p0);
    float4 bczzG = srcTex.GatherGreen(linSamp, p0);
    float4 bczzB = srcTex.GatherBlue(linSamp, p0);

    float4 ijfeR = srcTex.GatherRed(linSamp, p1);
    float4 ijfeG = srcTex.GatherGreen(linSamp, p1);
    float4 ijfeB = srcTex.GatherBlue(linSamp, p1);

    float4 klhgR = srcTex.GatherRed(linSamp, p2);
    float4 klhgG = srcTex.GatherGreen(linSamp, p2);
    float4 klhgB = srcTex.GatherBlue(linSamp, p2);

    float4 zzonR = srcTex.GatherRed(linSamp, p3);
    float4 zzonG = srcTex.GatherGreen(linSamp, p3);
    float4 zzonB = srcTex.GatherBlue(linSamp, p3);

    float3 b = float3(bczzR.w, bczzG.w, bczzB.w);
    float3 c = float3(bczzR.z, bczzG.z, bczzB.z);
    float3 e = float3(ijfeR.w, ijfeG.w, ijfeB.w);
    float3 f = float3(ijfeR.z, ijfeG.z, ijfeB.z);
    float3 g = float3(klhgR.w, klhgG.w, klhgB.w);
    float3 h = float3(klhgR.z, klhgG.z, klhgB.z);
    float3 i = float3(ijfeR.x, ijfeG.x, ijfeB.x);
    float3 j = float3(ijfeR.y, ijfeG.y, ijfeB.y);
    float3 k = float3(klhgR.x, klhgG.x, klhgB.x);
    float3 l = float3(klhgR.y, klhgG.y, klhgB.y);
    float3 n = float3(zzonR.x, zzonG.x, zzonB.x);
    float3 o = float3(zzonR.y, zzonG.y, zzonB.y);

    float bL = b.b * 0.5 + (b.r * 0.5 + b.g);
    float cL = c.b * 0.5 + (c.r * 0.5 + c.g);
    float eL = e.b * 0.5 + (e.r * 0.5 + e.g);
    float fL = f.b * 0.5 + (f.r * 0.5 + f.g);
    float gL = g.b * 0.5 + (g.r * 0.5 + g.g);
    float hL = h.b * 0.5 + (h.r * 0.5 + h.g);
    float iL = i.b * 0.5 + (i.r * 0.5 + i.g);
    float jL = j.b * 0.5 + (j.r * 0.5 + j.g);
    float kL = k.b * 0.5 + (k.r * 0.5 + k.g);
    float lL = l.b * 0.5 + (l.r * 0.5 + l.g);
    float nL = n.b * 0.5 + (n.r * 0.5 + n.g);
    float oL = o.b * 0.5 + (o.r * 0.5 + o.g);

    float2 dir = float2(0.0, 0.0);
    float len = 0.0;
    easu_set(dir, len, pp, true,  false, false, false, bL, eL, fL, gL, jL);
    easu_set(dir, len, pp, false, true,  false, false, cL, fL, gL, hL, kL);
    easu_set(dir, len, pp, false, false, true,  false, fL, iL, jL, kL, nL);
    easu_set(dir, len, pp, false, false, false, true,  gL, jL, kL, lL, oL);

    float2 dir2 = dir * dir;
    float dirR = dir2.x + dir2.y;
    bool zro = dirR < (1.0 / 32768.0);
    dirR = zro ? 1.0 : rsqrt(dirR);
    dir = zro ? float2(1.0, 0.0) : (dir * dirR);

    len = len * 0.5;
    len *= len;
    float stretch = (dir.x * dir.x + dir.y * dir.y) * rcp(max(abs(dir.x), abs(dir.y)));
    float2 len2 = float2(1.0 + (stretch - 1.0) * len, 1.0 - 0.5 * len);
    float lob = 0.5 + ((0.25 - 0.04) - 0.5) * len;
    float clp = rcp(lob);

    float3 min4 = min(min(f, g), min(j, k));
    float3 max4 = max(max(f, g), max(j, k));

    float3 aC = float3(0.0, 0.0, 0.0);
    float aW = 0.0;
    easu_tap(aC, aW, float2( 0.0, -1.0) - pp, dir, len2, lob, clp, b);
    easu_tap(aC, aW, float2( 1.0, -1.0) - pp, dir, len2, lob, clp, c);
    easu_tap(aC, aW, float2(-1.0,  0.0) - pp, dir, len2, lob, clp, e);
    easu_tap(aC, aW, float2( 0.0,  0.0) - pp, dir, len2, lob, clp, f);
    easu_tap(aC, aW, float2( 1.0,  0.0) - pp, dir, len2, lob, clp, g);
    easu_tap(aC, aW, float2( 2.0,  0.0) - pp, dir, len2, lob, clp, h);
    easu_tap(aC, aW, float2(-1.0,  1.0) - pp, dir, len2, lob, clp, i);
    easu_tap(aC, aW, float2( 0.0,  1.0) - pp, dir, len2, lob, clp, j);
    easu_tap(aC, aW, float2( 1.0,  1.0) - pp, dir, len2, lob, clp, k);
    easu_tap(aC, aW, float2( 2.0,  1.0) - pp, dir, len2, lob, clp, l);
    easu_tap(aC, aW, float2( 0.0,  2.0) - pp, dir, len2, lob, clp, n);
    easu_tap(aC, aW, float2( 1.0,  2.0) - pp, dir, len2, lob, clp, o);

    float3 pix = clamp(aC * rcp(max(aW, 1e-5)), min4, max4);
    dstTex[tid.xy] = float4(pix, 1.0);
}
"#;

/// AMD FSR 1.0 RCAS (Robust Contrast Adaptive Sharpening) with anti-ringing & noise guard.
const FSR1_RCAS_HLSL: &str = r#"
Texture2D<float4> srcTex : register(t0);
RWTexture2D<float4> dstTex : register(u0);
cbuffer FsrParams : register(b0) {
    float4 con0; // (sharpness_exp2, outW, outH, hdr_flag)
    float4 con1;
    float4 con2;
    float4 con3;
};

[numthreads(8, 8, 1)]
void cs_rcas(uint3 tid : SV_DispatchThreadID) {
    int outW = (int)con0.y;
    int outH = (int)con0.z;
    if ((int)tid.x >= outW || (int)tid.y >= outH) return;

    int2 p = int2(tid.xy);
    int2 hi = int2(outW - 1, outH - 1);

    float4 e4 = srcTex.Load(int3(p, 0));
    float3 e = e4.rgb;
    float3 b = srcTex.Load(int3(clamp(p + int2( 0, -1), int2(0, 0), hi), 0)).rgb;
    float3 d = srcTex.Load(int3(clamp(p + int2(-1,  0), int2(0, 0), hi), 0)).rgb;
    float3 f = srcTex.Load(int3(clamp(p + int2( 1,  0), int2(0, 0), hi), 0)).rgb;
    float3 h = srcTex.Load(int3(clamp(p + int2( 0,  1), int2(0, 0), hi), 0)).rgb;

    float bL = b.b * 0.5 + (b.r * 0.5 + b.g);
    float dL = d.b * 0.5 + (d.r * 0.5 + d.g);
    float eL = e.b * 0.5 + (e.r * 0.5 + e.g);
    float fL = f.b * 0.5 + (f.r * 0.5 + f.g);
    float hL = h.b * 0.5 + (h.r * 0.5 + h.g);

    // Noise detection to avoid amplifying film grain or dithering.
    float nz = 0.25 * (bL + dL + fL + hL) - eL;
    float mxL = max(max(bL, dL), max(max(fL, hL), eL));
    float mnL = min(min(bL, dL), min(min(fL, hL), eL));
    nz = saturate(abs(nz) * rcp(max(mxL - mnL, 1e-5)));
    nz = -0.5 * nz + 1.0;

    float3 mn4 = min(min(b, d), min(f, h));
    float3 mx4 = max(max(b, d), max(f, h));
    float3 peak = (con0.w > 0.5) ? max(float3(1.0, 1.0, 1.0), max(mx4, e)) : float3(1.0, 1.0, 1.0);
    float3 hitMin = min(mn4, e) * rcp(max(4.0 * mx4, 1e-5));
    float3 hitMax = (peak - max(mx4, e)) * rcp(min(4.0 * mn4 - 4.0 * peak, -1e-5));
    float3 lobeRGB = max(-hitMin, hitMax);
    float lobe = max(-0.1875, min(max(lobeRGB.r, max(lobeRGB.g, lobeRGB.b)), 0.0)) * con0.x * nz;

    float3 outRGB = (lobe * (b + d + f + h) + e) * rcp(4.0 * lobe + 1.0);
    dstTex[tid.xy] = float4(max(outRGB, float3(0.0, 0.0, 0.0)), e4.a);
}
"#;

/// GPU 2 nearest-neighbor depth resample so GPU 2 temporal SR (XeSS 2.0 / FSR 3.1.6)
/// receives exact-sized depth matching GPU 1's color output without silhouette bleeding.
const RESAMPLE_DEPTH_HLSL: &str = r#"
Texture2D<float> srcTex : register(t0);
RWTexture2D<float> dstTex : register(u0);
cbuffer ResampleParams : register(b0) {
    float4 con0; // (srcW, srcH, dstW, dstH)
    float4 con1;
    float4 con2;
    float4 con3;
};

[numthreads(8, 8, 1)]
void cs_resample_depth(uint3 tid : SV_DispatchThreadID) {
    uint dstW = (uint)con0.z;
    uint dstH = (uint)con0.w;
    if (tid.x >= dstW || tid.y >= dstH) return;
    int2 srcMax = int2(max((int)con0.x - 1, 0), max((int)con0.y - 1, 0));
    int2 srcP = clamp(int2((float2(tid.xy) + 0.5) * (con0.xy / max(con0.zw, float2(1.0, 1.0)))), int2(0, 0), srcMax);
    dstTex[tid.xy] = srcTex.Load(int3(srcP, 0));
}
"#;

/// GPU 2 bilinear motion-vector resample so GPU 2 temporal SR receives exact-sized MVs.
const RESAMPLE_MV_HLSL: &str = r#"
Texture2D<float4> srcTex : register(t0);
RWTexture2D<float2> dstTex : register(u0);
SamplerState linSamp : register(s0);
cbuffer ResampleParams : register(b0) {
    float4 con0; // (srcW, srcH, dstW, dstH)
    float4 con1;
    float4 con2;
    float4 con3;
};

[numthreads(8, 8, 1)]
void cs_resample_mv(uint3 tid : SV_DispatchThreadID) {
    uint dstW = (uint)con0.z;
    uint dstH = (uint)con0.w;
    if (tid.x >= dstW || tid.y >= dstH) return;
    float2 uv = (float2(tid.xy) + 0.5) / max(con0.zw, float2(1.0, 1.0));
    dstTex[tid.xy] = srcTex.SampleLevel(linSamp, uv, 0).xy;
}
"#;

/// Aperol Spritz v4.2 — GPU 2 Async Frame Warp (Depth-Aware Reprojection + Anti-Ringed 5-Tap Catmull-Rom).
/// Runs strictly on GPU 2's HUDless 3D scene so UI/HUD and F9/F10 overlays remain 100% crisp and unwarped.
const FRAME_WARP_HLSL: &str = r#"
Texture2D<float4> srcTex   : register(t0);
Texture2D<float>  depthTex : register(t1);
RWTexture2D<float4> dstTex : register(u0);
SamplerState linSamp       : register(s0);

cbuffer FwParams : register(b0) {
    float4 r0;
    float4 r1;
    float4 r2;
    float4 r3;
    uint   out_w;
    uint   out_h;
    uint   depth_inverted;
    uint   has_depth;
    float  rcp_w;
    float  rcp_h;
    float  rcp_dw;
    float  rcp_dh;
};

float2 project_uv(float2 ndc, float z_ndc) {
    float4 p = ndc.x * r0 + ndc.y * r1 + z_ndc * r2 + r3;
    float inv_w = (abs(p.w) > 1e-6) ? (1.0 / p.w) : 1.0;
    float2 o_ndc = p.xy * inv_w;
    return float2(o_ndc.x * 0.5 + 0.5, 0.5 - o_ndc.y * 0.5);
}

float4 sample_catmull_rom_5(float2 uv) {
    float2 tex_size = float2(out_w, out_h);
    float2 pos = uv * tex_size;
    float2 center = floor(pos - 0.5) + 0.5;
    float2 f = pos - center;
    float2 f2 = f * f;
    float2 f3 = f2 * f;

    float2 w0 = f2 - 0.5 * (f3 + f);
    float2 w1 = 1.5 * f3 - 2.5 * f2 + 1.0;
    float2 w3 = 0.5 * (f3 - f2);
    float2 w2 = 1.0 - w0 - w1 - w3;

    float2 w12 = w1 + w2;
    float2 tc0  = (center - 1.0) * float2(rcp_w, rcp_h);
    float2 tc3  = (center + 2.0) * float2(rcp_w, rcp_h);
    float2 tc12 = (center + w2 / max(w12, 1e-5)) * float2(rcp_w, rcp_h);

    float4 s0 = srcTex.SampleLevel(linSamp, float2(tc12.x, tc0.y),  0.0);
    float4 s1 = srcTex.SampleLevel(linSamp, float2(tc0.x,  tc12.y), 0.0);
    float4 s2 = srcTex.SampleLevel(linSamp, float2(tc12.x, tc12.y), 0.0);
    float4 s3 = srcTex.SampleLevel(linSamp, float2(tc3.x,  tc12.y), 0.0);
    float4 s4 = srcTex.SampleLevel(linSamp, float2(tc12.x, tc3.y),  0.0);

    float cw0 = w12.x * w0.y;
    float cw1 = w0.x  * w12.y;
    float cw2 = w12.x * w12.y;
    float cw3 = w3.x  * w12.y;
    float cw4 = w12.x * w3.y;
    float sum = cw0 + cw1 + cw2 + cw3 + cw4;
    float4 res = (s0 * cw0 + s1 * cw1 + s2 * cw2 + s3 * cw3 + s4 * cw4) / max(sum, 1e-5);

    float4 lo = min(s2, min(min(s0, s1), min(s3, s4)));
    float4 hi = max(s2, max(max(s0, s1), max(s3, s4)));
    return clamp(res, lo, hi);
}

[numthreads(8, 8, 1)]
void cs_frame_warp(uint3 tid : SV_DispatchThreadID) {
    if (tid.x >= out_w || tid.y >= out_h) return;

    float2 uv = (float2(tid.xy) + 0.5) * float2(rcp_w, rcp_h);
    float2 ndc = float2(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    float z_far = (depth_inverted != 0u) ? 0.0 : 1.0;

    float2 rot_uv = project_uv(ndc, z_far);
    float2 sample_uv = rot_uv;

    if (has_depth != 0u) {
        float2 d_min = float2(rcp_dw, rcp_dh);
        float2 d_max = 1.0 - d_min;
        float2 d_uv0 = clamp(uv, d_min, d_max);
        float2 d_uv1 = clamp(rot_uv, d_min, d_max);
        float d0 = depthTex.SampleLevel(linSamp, d_uv0, 0.0);
        float d1 = depthTex.SampleLevel(linSamp, d_uv1, 0.0);
        // Farther (background) depth across target & rotated UVs guards against 3P silhouette stretch.
        float d_bg = (depth_inverted != 0u) ? min(d0, d1) : max(d0, d1);
        if (!isnan(d_bg) && !isinf(d_bg) && d_bg >= 0.0 && d_bg <= 1.0) {
            float2 depth_uv = project_uv(ndc, d_bg);
            float diff_len = length(depth_uv - rot_uv);
            if (diff_len < 0.025) {
                sample_uv = depth_uv;
            } else if (diff_len < 0.08) {
                float t = saturate((0.08 - diff_len) / 0.055);
                sample_uv = lerp(rot_uv, depth_uv, t);
            }
        }
    }

    float2 half_px = 0.5 * float2(rcp_w, rcp_h);
    float2 safe_uv = clamp(sample_uv, half_px, 1.0 - half_px);
    float4 col = sample_catmull_rom_5(safe_uv);
    col.rgb = max(col.rgb, 0.0);
    dstTex[tid.xy] = col;
}
"#;

static LAST_ERROR: OnceLock<Mutex<String>> = OnceLock::new();

fn set_last_error(msg: impl Into<String>) {
    let slot = LAST_ERROR.get_or_init(|| Mutex::new(String::new()));
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = msg.into();
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct SlotInfo {
    pub primary_buffer: *mut c_void,
    pub footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SecondaryStats {
    pub active: u32,
    pub busy_pct: f32,
    pub pass_ms: f32,
    pub vram_used_bytes: u64,
    pub vram_budget_bytes: u64,
    pub frames_processed: u64,
    pub pcie_mb_per_frame: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FrameWarpParams {
    /// `1` = run GPU 2 Frame Warp on the next submission/present, `0` = bypass.
    pub enabled: u32,
    /// `1` = reversed-Z depth (1.0 near, 0.0 far), `0` = standard Z.
    pub depth_inverted: u32,
    /// `1` = sample GPU 2 depth buffer when available, `0` = pure rotational homography.
    pub use_depth: u32,
    /// Reserved flags.
    pub flags: u32,
    /// Row-major 4x4 reprojection matrix (`target_clip -> rendered_clip`):
    /// `p_old = ndc.x * r0 + ndc.y * r1 + z * r2 + r3`.
    pub reproj: [f32; 16],
}

static PENDING_FRAME_WARP: OnceLock<Mutex<FrameWarpParams>> = OnceLock::new();
static STAT_FW_US: AtomicU32 = AtomicU32::new(0);

fn take_pending_frame_warp() -> FrameWarpParams {
    let slot = PENDING_FRAME_WARP.get_or_init(|| Mutex::new(FrameWarpParams::default()));
    let mut g = slot.lock().unwrap_or_else(|e| e.into_inner());
    let cur = *g;
    g.enabled = 0;
    cur
}

pub type SrRecordCallback = unsafe extern "C" fn(
    secondary_list: *mut c_void,
    sec_color: *mut c_void,
    sec_depth: *mut c_void,
    sec_vectors: *mut c_void,
    sec_output: *mut c_void,
    in_w: u32,
    in_h: u32,
    out_w: u32,
    out_h: u32,
    mv_w: u32,
    mv_h: u32,
    color_fmt: u32,
    user_ctx: *mut c_void,
) -> i32;

pub type XessTagCallback = unsafe extern "C" fn(
    secondary_list: *mut c_void,
    sec_depth: *mut c_void,
    sec_vectors: *mut c_void,
    sec_hudless: *mut c_void,
    hudless_state: i32,
    width: u32,
    height: u32,
    user_ctx: *mut c_void,
) -> i32;

pub type XessPrePresentCallback = unsafe extern "C" fn(user_ctx: *mut c_void);

pub type FgRecordCallback = unsafe extern "C" fn(
    secondary_list: *mut c_void,
    sec_depth: *mut c_void,
    sec_vectors: *mut c_void,
    sec_picture: *mut c_void,
    sec_output: *mut c_void,
    user_ctx: *mut c_void,
) -> i32;

pub type OverlayRecordCallback = unsafe extern "C" fn(
    secondary_list: *mut c_void,
    back_buffer: *mut c_void,
    width: u32,
    height: u32,
    dxgi_format: u32,
    user_ctx: *mut c_void,
);

struct CrossBufferSlot {
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags_key: u32,
    total_bytes: u64,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    // Placed buffers must drop before backing heaps.
    primary_buffer: ID3D12Resource,
    secondary_buffer: ID3D12Resource,
    _primary_heap: ID3D12Heap,
    _secondary_heap: ID3D12Heap,
}

impl CrossBufferSlot {
    fn matches(&self, width: u32, height: u32, format: DXGI_FORMAT, flags_key: u32) -> bool {
        self.width == width
            && self.height == height
            && self.format == format
            && self.flags_key == flags_key
    }

    fn create(
        primary: &ID3D12Device,
        secondary: &ID3D12Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        flags_key: u32,
    ) -> Result<Self, String> {
        let mut tex_flags = D3D12_RESOURCE_FLAG_NONE;
        if flags_key & 1 != 0 {
            tex_flags |= D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        }
        if flags_key & 2 != 0 {
            tex_flags |= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
        }

        let tex_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Alignment: 0,
            Width: u64::from(width.max(1)),
            Height: height.max(1),
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: tex_flags,
        };

        let mut footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let mut total_bytes = 0u64;
        unsafe {
            primary.GetCopyableFootprints(
                &tex_desc,
                0,
                1,
                0,
                Some(&mut footprint),
                None,
                None,
                Some(&mut total_bytes),
            );
        }
        if total_bytes == 0 || total_bytes == u64::MAX {
            return Err(format!(
                "GetCopyableFootprints invalid for {width}x{height} fmt={} flags={flags_key}",
                format.0
            ));
        }
        let buf_size = total_bytes.max(65536).next_multiple_of(65536);
        let buf_desc = D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Alignment: 0,
            Width: buf_size,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT(0),
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_ALLOW_CROSS_ADAPTER,
        };

        let alloc = unsafe { primary.GetResourceAllocationInfo(0, &[buf_desc]) };
        let default_heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let heap_desc = D3D12_HEAP_DESC {
            SizeInBytes: alloc.SizeInBytes.max(buf_size),
            Properties: default_heap,
            Alignment: alloc.Alignment,
            Flags: D3D12_HEAP_FLAG_SHARED | D3D12_HEAP_FLAG_SHARED_CROSS_ADAPTER,
        };

        let mut primary_heap: Option<ID3D12Heap> = None;
        unsafe { primary.CreateHeap(&heap_desc, &mut primary_heap) }
            .map_err(|e| format!("primary CreateHeap({}B): {e}", heap_desc.SizeInBytes))?;
        let primary_heap = primary_heap.ok_or("primary cross-adapter heap null")?;

        let shared_handle = unsafe {
            primary.CreateSharedHandle(&primary_heap, None, GENERIC_ALL_ACCESS, PCWSTR::null())
        }
        .map_err(|e| format!("CreateSharedHandle(heap): {e}"))?;

        let mut secondary_heap: Option<ID3D12Heap> = None;
        let open_res = unsafe { secondary.OpenSharedHandle(shared_handle, &mut secondary_heap) };
        let _ = unsafe { CloseHandle(shared_handle) };
        open_res.map_err(|e| format!("OpenSharedHandle(heap): {e}"))?;
        let secondary_heap = secondary_heap.ok_or("secondary cross-adapter heap null")?;

        let mut primary_buffer: Option<ID3D12Resource> = None;
        unsafe {
            primary.CreatePlacedResource(
                &primary_heap,
                0,
                &buf_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut primary_buffer,
            )
        }
        .map_err(|e| format!("primary CreatePlacedResource: {e}"))?;
        let primary_buffer = primary_buffer.ok_or("primary buffer null")?;

        let mut secondary_buffer: Option<ID3D12Resource> = None;
        unsafe {
            secondary.CreatePlacedResource(
                &secondary_heap,
                0,
                &buf_desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut secondary_buffer,
            )
        }
        .map_err(|e| format!("secondary CreatePlacedResource: {e}"))?;
        let secondary_buffer = secondary_buffer.ok_or("secondary buffer null")?;

        Ok(Self {
            width,
            height,
            format,
            flags_key,
            total_bytes,
            footprint,
            primary_buffer,
            secondary_buffer,
            _primary_heap: primary_heap,
            _secondary_heap: secondary_heap,
        })
    }
}

struct SecTexture {
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
    flags_key: u32,
    resource: ID3D12Resource,
}

/// Maps single-plane depth formats to SRV/COPY-queue-safe formats without
/// `D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL` on GPU 2 (where depth is only ever
/// copied into and sampled as SRV). Multi-plane depth-stencil formats keep their
/// original format/flags and are copied on the `DIRECT` queue instead of `COPY`.
fn sec_depth_copy_target(
    format: DXGI_FORMAT,
    flags_key: u32,
    mut footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) -> (DXGI_FORMAT, u32, D3D12_PLACED_SUBRESOURCE_FOOTPRINT, bool) {
    if flags_key & 2 == 0 {
        return (format, flags_key, footprint, true);
    }
    match format {
        DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS | DXGI_FORMAT_R32_FLOAT => {
            footprint.Footprint.Format = DXGI_FORMAT_R32_FLOAT;
            (DXGI_FORMAT_R32_FLOAT, flags_key & !2, footprint, true)
        }
        DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_TYPELESS | DXGI_FORMAT_R16_UNORM => {
            footprint.Footprint.Format = DXGI_FORMAT_R16_UNORM;
            (DXGI_FORMAT_R16_UNORM, flags_key & !2, footprint, true)
        }
        _ => (format, flags_key, footprint, false),
    }
}

impl SecTexture {
    fn matches(&self, width: u32, height: u32, format: DXGI_FORMAT, flags_key: u32) -> bool {
        self.width == width
            && self.height == height
            && self.format == format
            && self.flags_key == flags_key
    }

    fn create(
        device: &ID3D12Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        flags_key: u32,
    ) -> Result<Self, String> {
        let mut tex_flags = D3D12_RESOURCE_FLAG_NONE;
        if flags_key & 1 != 0 {
            tex_flags |= D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
        }
        if flags_key & 2 != 0 {
            tex_flags |= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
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
            Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
            Flags: tex_flags,
        };
        let heap = D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_DEFAULT,
            ..Default::default()
        };
        let mut res: Option<ID3D12Resource> = None;
        unsafe {
            device.CreateCommittedResource(
                &heap,
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COMMON,
                None,
                &mut res,
            )
        }
        .map_err(|e| format!("SecTexture({width}x{height} fmt={} flags={flags_key}): {e}", format.0))?;
        Ok(Self {
            width,
            height,
            format,
            flags_key,
            resource: res.ok_or("SecTexture null")?,
        })
    }
}

struct CmdEntry {
    allocator: ID3D12CommandAllocator,
    list: ID3D12GraphicsCommandList,
    fence_val: u64,
}

struct RingFrame {
    copy_cmd: CmdEntry,
    cmd: CmdEntry,
    post_cmd: CmdEntry,
    slots: [Option<CrossBufferSlot>; SLOTS_PER_FRAME],
    // Per-ring secondary-local VRAM textures (resting in COMMON) so all 3 ring slots
    // can overlap DMA copies and 3D/FG execution without aliasing or stalling.
    sec_depth: Option<SecTexture>,
    sec_vectors: Option<SecTexture>,
    sec_depth_sr: Option<SecTexture>,
    sec_vectors_sr: Option<SecTexture>,
    sec_kept: Option<SecTexture>,
    sec_upscaled: Option<SecTexture>,
    sec_sharpened: Option<SecTexture>,
    sec_generated: Option<SecTexture>,
    sec_warped: Option<SecTexture>,
    sec_ui: Option<SecTexture>,
    // Cached post-FSR1 kept scene (`out_w x out_h`) for zero-cost `present_kept`.
    sec_kept_out: Option<(ID3D12Resource, DXGI_FORMAT)>,
    has_ui: bool,
}

fn compile_hlsl(source: &str, entry: PCSTR, target: PCSTR) -> Result<Vec<u8>, String> {
    let mut code: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let res = unsafe {
        D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            s!("mgpu_composite"),
            None,
            None,
            entry,
            target,
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    if let Err(e) = res {
        if let Some(err_blob) = errors {
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    err_blob.GetBufferPointer().cast::<u8>(),
                    err_blob.GetBufferSize(),
                )
            };
            return Err(format!(
                "D3DCompile failed: {e}: {}",
                String::from_utf8_lossy(bytes)
            ));
        }
        return Err(format!("D3DCompile failed: {e}"));
    }
    let blob = code.ok_or("D3DCompile returned null blob")?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    Ok(bytes.to_vec())
}

struct CompositePass {
    srv_heap: windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap,
    srv_cpu: usize,
    srv_gpu: u64,
    srv_step: u32,
    srv_next: AtomicU32,
    #[allow(dead_code)]
    rtv_heap: windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap,
    rtv_cpu: usize,
    rtv_step: u32,
    rtv_next: AtomicU32,
    root: ID3D12RootSignature,
    vs_bytes: Vec<u8>,
    ps_bytes: Vec<u8>,
    pipelines: Vec<(i32, bool, ID3D12PipelineState)>,
}

impl CompositePass {
    fn new(device: &ID3D12Device) -> Result<Self, String> {
        let range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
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
                        pDescriptorRanges: &range,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
            },
            D3D12_ROOT_PARAMETER {
                ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS,
                Anonymous: D3D12_ROOT_PARAMETER_0 {
                    Constants: D3D12_ROOT_CONSTANTS {
                        ShaderRegister: 0,
                        RegisterSpace: 0,
                        Num32BitValues: 5,
                    },
                },
                ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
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
            ShaderVisibility: D3D12_SHADER_VISIBILITY_PIXEL,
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
        .map_err(|e| format!("D3D12SerializeRootSignature: {e}"))?;
        let blob = blob.ok_or("root signature blob null")?;
        let root_bytes = unsafe {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
        };
        let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, root_bytes) }
            .map_err(|e| format!("CreateRootSignature: {e}"))?;

        let srv_heap = unsafe {
            device.CreateDescriptorHeap::<windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap>(
                &D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: COMP_SRV_SLOTS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                },
            )
        }
        .map_err(|e| format!("CreateDescriptorHeap(SRV): {e}"))?;
        let rtv_heap = unsafe {
            device.CreateDescriptorHeap::<windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap>(
                &D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV,
                    NumDescriptors: COMP_RTV_SLOTS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                    NodeMask: 0,
                },
            )
        }
        .map_err(|e| format!("CreateDescriptorHeap(RTV): {e}"))?;

        let vs_bytes = compile_hlsl(COMPOSITE_HLSL, s!("vs_main"), s!("vs_5_1"))?;
        let ps_bytes = compile_hlsl(COMPOSITE_HLSL, s!("ps_main"), s!("ps_5_1"))?;

        let srv_cpu = unsafe { srv_heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
        let srv_gpu = unsafe { srv_heap.GetGPUDescriptorHandleForHeapStart() }.ptr;
        let srv_step = unsafe {
            device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        };
        let rtv_cpu = unsafe { rtv_heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
        let rtv_step =
            unsafe { device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_RTV) };

        Ok(Self {
            srv_heap,
            srv_cpu,
            srv_gpu,
            srv_step,
            srv_next: AtomicU32::new(0),
            rtv_heap,
            rtv_cpu,
            rtv_step,
            rtv_next: AtomicU32::new(0),
            root,
            vs_bytes,
            ps_bytes,
            pipelines: Vec::new(),
        })
    }

    fn pipeline(
        &mut self,
        device: &ID3D12Device,
        format: DXGI_FORMAT,
        blend: bool,
    ) -> Result<ID3D12PipelineState, String> {
        if let Some((_, _, pso)) = self
            .pipelines
            .iter()
            .find(|(f, b, _)| *f == format.0 && *b == blend)
        {
            return Ok(pso.clone());
        }
        let mut blending = D3D12_BLEND_DESC::default();
        blending.RenderTarget[0] = D3D12_RENDER_TARGET_BLEND_DESC {
            BlendEnable: blend.into(),
            SrcBlend: D3D12_BLEND_ONE,
            DestBlend: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOp: D3D12_BLEND_OP_ADD,
            SrcBlendAlpha: D3D12_BLEND_ONE,
            DestBlendAlpha: D3D12_BLEND_INV_SRC_ALPHA,
            BlendOpAlpha: D3D12_BLEND_OP_ADD,
            LogicOp: D3D12_LOGIC_OP_NOOP,
            RenderTargetWriteMask: D3D12_COLOR_WRITE_ENABLE_ALL.0 as u8,
            ..Default::default()
        };
        let mut targets = [DXGI_FORMAT(0); 8];
        targets[0] = format;
        let desc = D3D12_GRAPHICS_PIPELINE_STATE_DESC {
            pRootSignature: unsafe { std::mem::transmute_copy(&self.root) },
            VS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: self.vs_bytes.as_ptr().cast(),
                BytecodeLength: self.vs_bytes.len(),
            },
            PS: D3D12_SHADER_BYTECODE {
                pShaderBytecode: self.ps_bytes.as_ptr().cast(),
                BytecodeLength: self.ps_bytes.len(),
            },
            BlendState: blending,
            SampleMask: u32::MAX,
            RasterizerState: D3D12_RASTERIZER_DESC {
                FillMode: D3D12_FILL_MODE_SOLID,
                CullMode: D3D12_CULL_MODE_NONE,
                DepthClipEnable: true.into(),
                ..Default::default()
            },
            PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE,
            NumRenderTargets: 1,
            RTVFormats: targets,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            ..Default::default()
        };
        let pso: ID3D12PipelineState = unsafe { device.CreateGraphicsPipelineState(&desc) }
            .map_err(|e| format!("CreateGraphicsPipelineState(fmt={}, blend={blend}): {e}", format.0))?;
        self.pipelines.push((format.0, blend, pso.clone()));
        Ok(pso)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        width: u32,
        height: u32,
        back_format: DXGI_FORMAT,
        src: &ID3D12Resource,
        src_format: DXGI_FORMAT,
        blend: bool,
        hdr_flags: u32,
        paper_white: f32,
        sharpen: f32,
    ) -> Result<(), String> {
        let pso = self.pipeline(device, back_format, blend)?;
        let srv_slot = self.srv_next.fetch_add(1, Ordering::Relaxed) % COMP_SRV_SLOTS;
        let rtv_slot = self.rtv_next.fetch_add(1, Ordering::Relaxed) % COMP_RTV_SLOTS;

        let srv_cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.srv_cpu + (srv_slot * self.srv_step) as usize,
        };
        let srv_gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: self.srv_gpu + u64::from(srv_slot * self.srv_step),
        };
        let rtv_cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.rtv_cpu + (rtv_slot * self.rtv_step) as usize,
        };
        let srv_desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: src_format,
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
        let mut flags = hdr_flags;
        if sharpen > 0.001 && !blend {
            flags |= 4;
        }
        let constants = [
            paper_white.to_bits(),
            flags,
            sharpen.to_bits(),
            (1.0f32 / width.max(1) as f32).to_bits(),
            (1.0f32 / height.max(1) as f32).to_bits(),
        ];
        unsafe {
            device.CreateShaderResourceView(src, Some(&srv_desc), srv_cpu);
            device.CreateRenderTargetView(back, None, rtv_cpu);
            list.SetDescriptorHeaps(&[Some(self.srv_heap.clone())]);
            list.SetGraphicsRootSignature(&self.root);
            list.SetPipelineState(&pso);
            list.SetGraphicsRootDescriptorTable(0, srv_gpu);
            list.SetGraphicsRoot32BitConstants(1, constants.len() as u32, constants.as_ptr().cast(), 0);
            list.OMSetRenderTargets(1, Some(&rtv_cpu), false, None);
            list.RSSetViewports(&[D3D12_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]);
            list.RSSetScissorRects(&[RECT {
                left: 0,
                top: 0,
                right: width as i32,
                bottom: height as i32,
            }]);
            list.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY(4));
            list.DrawInstanced(3, 1, 0, 0);
        }
        Ok(())
    }
}

fn uav_safe_format(fmt: DXGI_FORMAT) -> DXGI_FORMAT {
    // `B8G8R8A8_UNORM` typed UAV store is optional on some drivers; `R8G8B8A8_UNORM` is universal.
    if fmt == DXGI_FORMAT_B8G8R8A8_UNORM {
        DXGI_FORMAT_R8G8B8A8_UNORM
    } else {
        fmt
    }
}

fn depth_srv_format(fmt: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    use windows::Win32::Graphics::Dxgi::Common::*;
    match fmt {
        DXGI_FORMAT_R32_FLOAT | DXGI_FORMAT_D32_FLOAT | DXGI_FORMAT_R32_TYPELESS => {
            Some(DXGI_FORMAT_R32_FLOAT)
        }
        DXGI_FORMAT_R32G8X24_TYPELESS
        | DXGI_FORMAT_D32_FLOAT_S8X24_UINT
        | DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS => Some(DXGI_FORMAT_R32_FLOAT_X8X24_TYPELESS),
        DXGI_FORMAT_R24G8_TYPELESS
        | DXGI_FORMAT_D24_UNORM_S8_UINT
        | DXGI_FORMAT_R24_UNORM_X8_TYPELESS => Some(DXGI_FORMAT_R24_UNORM_X8_TYPELESS),
        DXGI_FORMAT_R16_UNORM | DXGI_FORMAT_D16_UNORM | DXGI_FORMAT_R16_TYPELESS => {
            Some(DXGI_FORMAT_R16_UNORM)
        }
        DXGI_FORMAT_R16_FLOAT => Some(DXGI_FORMAT_R16_FLOAT),
        _ => None,
    }
}

fn mv_srv_format(fmt: DXGI_FORMAT) -> Option<DXGI_FORMAT> {
    use windows::Win32::Graphics::Dxgi::Common::*;
    match fmt {
        DXGI_FORMAT_R16G16_FLOAT | DXGI_FORMAT_R16G16_TYPELESS => Some(DXGI_FORMAT_R16G16_FLOAT),
        DXGI_FORMAT_R32G32_FLOAT | DXGI_FORMAT_R32G32_TYPELESS => Some(DXGI_FORMAT_R32G32_FLOAT),
        DXGI_FORMAT_R16G16B16A16_FLOAT | DXGI_FORMAT_R16G16B16A16_TYPELESS => {
            Some(DXGI_FORMAT_R16G16B16A16_FLOAT)
        }
        DXGI_FORMAT_R32G32B32A32_FLOAT | DXGI_FORMAT_R32G32B32A32_TYPELESS => {
            Some(DXGI_FORMAT_R32G32B32A32_FLOAT)
        }
        _ => None,
    }
}

struct Fsr1Pass {
    desc_heap: windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap,
    desc_cpu: usize,
    desc_gpu: u64,
    desc_step: u32,
    desc_next: AtomicU32,
    root: ID3D12RootSignature,
    easu_pso: ID3D12PipelineState,
    rcas_pso: ID3D12PipelineState,
    resample_depth_pso: ID3D12PipelineState,
    resample_mv_pso: ID3D12PipelineState,
}

impl Fsr1Pass {
    fn new(device: &ID3D12Device) -> Result<Self, String> {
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
                        Num32BitValues: 16,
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
        .map_err(|e| format!("Fsr1 D3D12SerializeRootSignature: {e}"))?;
        let blob = blob.ok_or("Fsr1 root signature blob null")?;
        let root_bytes = unsafe {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
        };
        let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, root_bytes) }
            .map_err(|e| format!("Fsr1 CreateRootSignature: {e}"))?;

        let easu_bytes = compile_hlsl(FSR1_EASU_HLSL, s!("cs_easu"), s!("cs_5_1"))?;
        let rcas_bytes = compile_hlsl(FSR1_RCAS_HLSL, s!("cs_rcas"), s!("cs_5_1"))?;
        let depth_bytes = compile_hlsl(RESAMPLE_DEPTH_HLSL, s!("cs_resample_depth"), s!("cs_5_1"))?;
        let mv_bytes = compile_hlsl(RESAMPLE_MV_HLSL, s!("cs_resample_mv"), s!("cs_5_1"))?;

        let make_pso = |bytes: &[u8], tag: &str| -> Result<ID3D12PipelineState, String> {
            unsafe {
                device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                    pRootSignature: std::mem::transmute_copy(&root),
                    CS: D3D12_SHADER_BYTECODE {
                        pShaderBytecode: bytes.as_ptr().cast(),
                        BytecodeLength: bytes.len(),
                    },
                    ..Default::default()
                })
            }
            .map_err(|e| format!("Fsr1 CreateComputePipelineState({tag}): {e}"))
        };
        let easu_pso = make_pso(&easu_bytes, "EASU")?;
        let rcas_pso = make_pso(&rcas_bytes, "RCAS")?;
        let resample_depth_pso = make_pso(&depth_bytes, "RESAMPLE_DEPTH")?;
        let resample_mv_pso = make_pso(&mv_bytes, "RESAMPLE_MV")?;

        let desc_heap = unsafe {
            device.CreateDescriptorHeap::<windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap>(
                &D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: FSR1_DESC_SLOTS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                },
            )
        }
        .map_err(|e| format!("Fsr1 CreateDescriptorHeap: {e}"))?;

        let desc_cpu = unsafe { desc_heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
        let desc_gpu = unsafe { desc_heap.GetGPUDescriptorHandleForHeapStart() }.ptr;
        let desc_step = unsafe {
            device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        };

        Ok(Self {
            desc_heap,
            desc_cpu,
            desc_gpu,
            desc_step,
            desc_next: AtomicU32::new(0),
            root,
            easu_pso,
            rcas_pso,
            resample_depth_pso,
            resample_mv_pso,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_common(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        pso: &ID3D12PipelineState,
        src: &ID3D12Resource,
        src_format: DXGI_FORMAT,
        dst: &ID3D12Resource,
        dst_format: DXGI_FORMAT,
        out_w: u32,
        out_h: u32,
        constants: &[u32; 16],
    ) {
        // Reserve 2 adjacent descriptors (SRV + UAV) atomically from the ring heap.
        let base = (self.desc_next.fetch_add(2, Ordering::Relaxed) % (FSR1_DESC_SLOTS - 1)) & !1;
        let srv_cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.desc_cpu + (base * self.desc_step) as usize,
        };
        let srv_gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: self.desc_gpu + u64::from(base * self.desc_step),
        };
        let uav_cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.desc_cpu + ((base + 1) * self.desc_step) as usize,
        };
        let uav_gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: self.desc_gpu + u64::from((base + 1) * self.desc_step),
        };
        let srv_desc = D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: src_format,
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
            Format: dst_format,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV {
                    MipSlice: 0,
                    PlaneSlice: 0,
                },
            },
        };
        let gx = out_w.div_ceil(8);
        let gy = out_h.div_ceil(8);
        unsafe {
            device.CreateShaderResourceView(src, Some(&srv_desc), srv_cpu);
            device.CreateUnorderedAccessView(dst, None::<&ID3D12Resource>, Some(&uav_desc), uav_cpu);
            list.SetDescriptorHeaps(&[Some(self.desc_heap.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(pso);
            list.SetComputeRootDescriptorTable(0, srv_gpu);
            list.SetComputeRootDescriptorTable(1, uav_gpu);
            list.SetComputeRoot32BitConstants(2, 16, constants.as_ptr().cast(), 0);
            list.Dispatch(gx, gy, 1);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_easu(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        src: &ID3D12Resource,
        src_w: u32,
        src_h: u32,
        src_format: DXGI_FORMAT,
        dst: &ID3D12Resource,
        out_w: u32,
        out_h: u32,
        dst_format: DXGI_FORMAT,
    ) {
        let sw = src_w.max(1) as f32;
        let sh = src_h.max(1) as f32;
        let ow = out_w.max(1) as f32;
        let oh = out_h.max(1) as f32;
        let sx = sw / ow;
        let sy = sh / oh;
        let rx = 1.0f32 / sw;
        let ry = 1.0f32 / sh;
        let constants = [
            sx.to_bits(),
            sy.to_bits(),
            (0.5 * sx - 0.5).to_bits(),
            (0.5 * sy - 0.5).to_bits(),
            rx.to_bits(),
            ry.to_bits(),
            rx.to_bits(),
            0.0f32.to_bits(),
            (-rx).to_bits(),
            ry.to_bits(),
            rx.to_bits(),
            ry.to_bits(),
            0.0f32.to_bits(),
            (2.0 * ry).to_bits(),
            ow.to_bits(),
            oh.to_bits(),
        ];
        self.dispatch_common(
            device,
            list,
            &self.easu_pso,
            src,
            src_format,
            dst,
            dst_format,
            out_w,
            out_h,
            &constants,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_rcas(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        src: &ID3D12Resource,
        src_format: DXGI_FORMAT,
        dst: &ID3D12Resource,
        out_w: u32,
        out_h: u32,
        dst_format: DXGI_FORMAT,
        sharpen_01: f32,
        hdr_active: bool,
    ) {
        // Map user 0..1 sharpening smoothly to AMD RCAS stops (2.0..0.0 -> exp2(-stops) in 0.25..1.0).
        let s = sharpen_01.clamp(0.0, 1.0);
        let stops = (1.0 - s) * 2.0;
        let exp_sharp = (-stops).exp2();
        let constants = [
            exp_sharp.to_bits(),
            (out_w.max(1) as f32).to_bits(),
            (out_h.max(1) as f32).to_bits(),
            if hdr_active { 1.0f32 } else { 0.0f32 }.to_bits(),
            0, 0, 0, 0,
            0, 0, 0, 0,
            0, 0, 0, 0,
        ];
        self.dispatch_common(
            device,
            list,
            &self.rcas_pso,
            src,
            src_format,
            dst,
            dst_format,
            out_w,
            out_h,
            &constants,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_resample_depth(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        src: &ID3D12Resource,
        src_w: u32,
        src_h: u32,
        src_srv_format: DXGI_FORMAT,
        dst: &ID3D12Resource,
        dst_w: u32,
        dst_h: u32,
    ) {
        let constants = [
            (src_w.max(1) as f32).to_bits(),
            (src_h.max(1) as f32).to_bits(),
            (dst_w.max(1) as f32).to_bits(),
            (dst_h.max(1) as f32).to_bits(),
            0, 0, 0, 0,
            0, 0, 0, 0,
            0, 0, 0, 0,
        ];
        self.dispatch_common(
            device,
            list,
            &self.resample_depth_pso,
            src,
            src_srv_format,
            dst,
            DXGI_FORMAT_R32_FLOAT,
            dst_w,
            dst_h,
            &constants,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_resample_mv(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        src: &ID3D12Resource,
        src_w: u32,
        src_h: u32,
        src_srv_format: DXGI_FORMAT,
        dst: &ID3D12Resource,
        dst_w: u32,
        dst_h: u32,
    ) {
        let constants = [
            (src_w.max(1) as f32).to_bits(),
            (src_h.max(1) as f32).to_bits(),
            (dst_w.max(1) as f32).to_bits(),
            (dst_h.max(1) as f32).to_bits(),
            0, 0, 0, 0,
            0, 0, 0, 0,
            0, 0, 0, 0,
        ];
        self.dispatch_common(
            device,
            list,
            &self.resample_mv_pso,
            src,
            src_srv_format,
            dst,
            DXGI_FORMAT_R16G16_FLOAT,
            dst_w,
            dst_h,
            &constants,
        );
    }
}

const FW_DESC_SLOTS: u32 = 96; // 3 descriptors per dispatch (color SRV + depth SRV + warped UAV)
const FW_Q_START: u32 = (RING_LEN * 2) as u32;
const FW_Q_END: u32 = FW_Q_START + 1;

struct FrameWarpPass {
    desc_heap: windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap,
    desc_cpu: usize,
    desc_gpu: u64,
    desc_step: u32,
    desc_next: AtomicU32,
    root: ID3D12RootSignature,
    pso: ID3D12PipelineState,
}

impl FrameWarpPass {
    fn new(device: &ID3D12Device) -> Result<Self, String> {
        let srv_range = D3D12_DESCRIPTOR_RANGE {
            RangeType: D3D12_DESCRIPTOR_RANGE_TYPE_SRV,
            NumDescriptors: 2,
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
                        Num32BitValues: 24,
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
        .map_err(|e| format!("FrameWarp D3D12SerializeRootSignature: {e}"))?;
        let blob = blob.ok_or("FrameWarp root signature blob null")?;
        let root_bytes = unsafe {
            std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
        };
        let root: ID3D12RootSignature = unsafe { device.CreateRootSignature(0, root_bytes) }
            .map_err(|e| format!("FrameWarp CreateRootSignature: {e}"))?;

        let cs_bytes = compile_hlsl(FRAME_WARP_HLSL, s!("cs_frame_warp"), s!("cs_5_1"))?;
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
        .map_err(|e| format!("FrameWarp CreateComputePipelineState: {e}"))?;

        let desc_heap = unsafe {
            device.CreateDescriptorHeap::<windows::Win32::Graphics::Direct3D12::ID3D12DescriptorHeap>(
                &D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: FW_DESC_SLOTS,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE,
                    NodeMask: 0,
                },
            )
        }
        .map_err(|e| format!("FrameWarp CreateDescriptorHeap: {e}"))?;

        let desc_cpu = unsafe { desc_heap.GetCPUDescriptorHandleForHeapStart() }.ptr;
        let desc_gpu = unsafe { desc_heap.GetGPUDescriptorHandleForHeapStart() }.ptr;
        let desc_step = unsafe {
            device.GetDescriptorHandleIncrementSize(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV)
        };

        Ok(Self {
            desc_heap,
            desc_cpu,
            desc_gpu,
            desc_step,
            desc_next: AtomicU32::new(0),
            root,
            pso,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch(
        &self,
        device: &ID3D12Device,
        list: &ID3D12GraphicsCommandList,
        src: &ID3D12Resource,
        src_format: DXGI_FORMAT,
        depth: Option<(&ID3D12Resource, DXGI_FORMAT, u32, u32)>,
        dst: &ID3D12Resource,
        dst_format: DXGI_FORMAT,
        out_w: u32,
        out_h: u32,
        params: &FrameWarpParams,
    ) {
        let slots = FW_DESC_SLOTS / 3;
        let base = (self.desc_next.fetch_add(1, Ordering::Relaxed) % slots) * 3;
        let srv0_cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.desc_cpu + (base * self.desc_step) as usize,
        };
        let srv1_cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.desc_cpu + ((base + 1) * self.desc_step) as usize,
        };
        let srv_gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: self.desc_gpu + u64::from(base * self.desc_step),
        };
        let uav_cpu = D3D12_CPU_DESCRIPTOR_HANDLE {
            ptr: self.desc_cpu + ((base + 2) * self.desc_step) as usize,
        };
        let uav_gpu = D3D12_GPU_DESCRIPTOR_HANDLE {
            ptr: self.desc_gpu + u64::from((base + 2) * self.desc_step),
        };

        let make_srv = |fmt: DXGI_FORMAT| D3D12_SHADER_RESOURCE_VIEW_DESC {
            Format: fmt,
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
        let srv0_desc = make_srv(src_format);
        let (has_depth, dw, dh) = if let Some((d_res, d_fmt, dw, dh)) = depth
            && params.use_depth != 0
            && let Some(d_srv_fmt) = depth_srv_format(d_fmt)
        {
            let srv1_desc = make_srv(d_srv_fmt);
            unsafe { device.CreateShaderResourceView(d_res, Some(&srv1_desc), srv1_cpu) };
            (1u32, dw.max(1), dh.max(1))
        } else {
            // Bind `src` as benign placeholder on `t1` while `has_depth == 0`.
            unsafe { device.CreateShaderResourceView(src, Some(&srv0_desc), srv1_cpu) };
            (0u32, out_w.max(1), out_h.max(1))
        };
        let uav_desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
            Format: dst_format,
            ViewDimension: D3D12_UAV_DIMENSION_TEXTURE2D,
            Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
                Texture2D: D3D12_TEX2D_UAV {
                    MipSlice: 0,
                    PlaneSlice: 0,
                },
            },
        };

        let mut constants = [0u32; 24];
        for i in 0..16 {
            constants[i] = params.reproj[i].to_bits();
        }
        constants[16] = out_w.max(1);
        constants[17] = out_h.max(1);
        constants[18] = params.depth_inverted;
        constants[19] = has_depth;
        constants[20] = (1.0f32 / out_w.max(1) as f32).to_bits();
        constants[21] = (1.0f32 / out_h.max(1) as f32).to_bits();
        constants[22] = (1.0f32 / dw as f32).to_bits();
        constants[23] = (1.0f32 / dh as f32).to_bits();

        let gx = out_w.div_ceil(8);
        let gy = out_h.div_ceil(8);
        unsafe {
            device.CreateShaderResourceView(src, Some(&srv0_desc), srv0_cpu);
            device.CreateUnorderedAccessView(dst, None::<&ID3D12Resource>, Some(&uav_desc), uav_cpu);
            list.SetDescriptorHeaps(&[Some(self.desc_heap.clone())]);
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pso);
            list.SetComputeRootDescriptorTable(0, srv_gpu);
            list.SetComputeRootDescriptorTable(1, uav_gpu);
            list.SetComputeRoot32BitConstants(2, 24, constants.as_ptr().cast(), 0);
            list.Dispatch(gx, gy, 1);
        }
    }
}

fn record_barrier(
    list: &ID3D12GraphicsCommandList,
    resource: &ID3D12Resource,
    before: D3D12_RESOURCE_STATES,
    after: D3D12_RESOURCE_STATES,
) {
    if before == after {
        return;
    }
    let barrier = D3D12_RESOURCE_BARRIER {
        Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE,
        Anonymous: D3D12_RESOURCE_BARRIER_0 {
            Transition: ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER {
                pResource: unsafe { std::mem::transmute_copy(resource) },
                Subresource: D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                StateBefore: before,
                StateAfter: after,
            }),
        },
    };
    unsafe { list.ResourceBarrier(&[barrier]) };
}

fn loc_subresource(resource: &ID3D12Resource) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { std::mem::transmute_copy(resource) },
        Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
    }
}

fn loc_footprint(
    buffer: &ID3D12Resource,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) -> D3D12_TEXTURE_COPY_LOCATION {
    D3D12_TEXTURE_COPY_LOCATION {
        pResource: unsafe { std::mem::transmute_copy(buffer) },
        Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: footprint },
    }
}

fn make_cmd_entry(device: &ID3D12Device, kind: D3D12_COMMAND_LIST_TYPE) -> Result<CmdEntry, String> {
    let allocator: ID3D12CommandAllocator = unsafe { device.CreateCommandAllocator(kind) }
        .map_err(|e| format!("CreateCommandAllocator: {e}"))?;
    let list: ID3D12GraphicsCommandList =
        unsafe { device.CreateCommandList(0, kind, &allocator, None) }
            .map_err(|e| format!("CreateCommandList: {e}"))?;
    unsafe { list.Close() }.map_err(|e| format!("Close: {e}"))?;
    Ok(CmdEntry {
        allocator,
        list,
        fence_val: 0,
    })
}

struct OffloadEngine {
    mode: u32,
    adapter_name: String,
    secondary_adapter: Option<IDXGIAdapter3>,
    primary_device: ID3D12Device,
    secondary_device: ID3D12Device,
    secondary_queue: ID3D12CommandQueue,
    secondary_copy_queue: ID3D12CommandQueue,
    ring: Vec<RingFrame>,
    ring_cursor: usize,
    last_kept_ring: usize,
    present_ring: Vec<CmdEntry>,
    present_cursor: usize,
    present_warped: Option<SecTexture>,
    // Early direct cross-adapter pool for depth/motion-vectors copied directly in `dlssfg::dispatched`.
    cross_pool: HashMap<u64, CrossBufferSlot>,
    next_cross_handle: u64,
    compositor: Option<CompositePass>,
    fsr1: Option<Fsr1Pass>,
    frame_warp: Option<FrameWarpPass>,
    /// `< 0.0` = auto (0.4 when upscaling, 0.0 otherwise); `>= 0.0` = explicit RCAS strength `0.0..=1.0`.
    sharpen_override: f32,
    query_heap: Option<ID3D12QueryHeap>,
    query_readback: Option<ID3D12Resource>,
    timestamp_freq: u64,
    fw_timestamp_armed: bool,
    ema_fw_us: f32,
    p2s_primary: ID3D12Fence,
    p2s_secondary: ID3D12Fence,
    sec_copy_fence: ID3D12Fence,
    s2p_secondary: ID3D12Fence,
    p2s_fence_value: u64,
    sec_copy_fence_value: u64,
    fence_value: u64,
    cpu_event: HANDLE,
    frames_processed: u64,
    ema_pass_ms: f32,
    ema_interval_ms: f32,
    ema_pcie_mb: f32,
    last_pass_at: Option<Instant>,
}

unsafe impl Send for OffloadEngine {}

impl Drop for OffloadEngine {
    fn drop(&mut self) {
        if !self.cpu_event.is_invalid() {
            let _ = unsafe { CloseHandle(self.cpu_event) };
        }
    }
}

static ENGINE: OnceLock<Mutex<Option<OffloadEngine>>> = OnceLock::new();

// Lock-free snapshots so callbacks invoked while ENGINE is locked (such as
// overlay::prepare -> secondary_device_cloned() or F9 perf stats) never re-enter
// the ENGINE mutex and deadlock.
static ACTIVE_MODE: AtomicU32 = AtomicU32::new(MODE_OFF);
static SEC_DEVICE_RAW: AtomicUsize = AtomicUsize::new(0);
static SEC_QUEUE_RAW: AtomicUsize = AtomicUsize::new(0);
static STAT_ACTIVE: AtomicU32 = AtomicU32::new(0);
static STAT_BUSY_BITS: AtomicU32 = AtomicU32::new(0);
static STAT_PASS_MS_BITS: AtomicU32 = AtomicU32::new(0);
static STAT_PCIE_MB_BITS: AtomicU32 = AtomicU32::new(0);
static STAT_VRAM_USED: AtomicU64 = AtomicU64::new(0);
static STAT_VRAM_BUDGET: AtomicU64 = AtomicU64::new(0);
static STAT_FRAMES: AtomicU64 = AtomicU64::new(0);

fn engine_slot() -> &'static Mutex<Option<OffloadEngine>> {
    ENGINE.get_or_init(|| Mutex::new(None))
}

fn parse_luid(text: &str) -> Option<LUID> {
    let (high, low) = text.trim().split_once(':')?;
    let high = u32::from_str_radix(high, 16).ok()? as i32;
    let low = u32::from_str_radix(low, 16).ok()?;
    Some(LUID { LowPart: low, HighPart: high })
}

impl OffloadEngine {
    fn create(primary_device: ID3D12Device, target_luid: LUID, mode: u32) -> Result<Self, String> {
        let primary_luid = unsafe { primary_device.GetAdapterLuid() };
        if primary_luid.HighPart == target_luid.HighPart
            && primary_luid.LowPart == target_luid.LowPart
        {
            return Err("selected offload GPU matches primary render GPU".into());
        }
        let factory: IDXGIFactory4 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }
            .map_err(|e| format!("CreateDXGIFactory2: {e}"))?;
        let adapter: IDXGIAdapter1 = unsafe { factory.EnumAdapterByLuid(target_luid) }
            .map_err(|e| format!("EnumAdapterByLuid: {e}"))?;
        let desc = unsafe { adapter.GetDesc1() }.map_err(|e| format!("GetDesc1: {e}"))?;
        let adapter_name = String::from_utf16_lossy(&desc.Description)
            .trim_end_matches('\0')
            .to_owned();
        let secondary_adapter = adapter.cast::<IDXGIAdapter3>().ok();

        let mut secondary_device: Option<ID3D12Device> = None;
        unsafe { D3D12CreateDevice(&adapter, D3D_FEATURE_LEVEL_12_0, &mut secondary_device) }
            .map_err(|e| format!("D3D12CreateDevice({adapter_name}): {e}"))?;
        let secondary_device = secondary_device.ok_or("secondary device null")?;

        let queue_desc = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_DIRECT,
            Priority: D3D12_COMMAND_QUEUE_PRIORITY_NORMAL.0,
            Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
            NodeMask: 0,
        };
        let secondary_queue: ID3D12CommandQueue =
            unsafe { secondary_device.CreateCommandQueue(&queue_desc) }
                .map_err(|e| format!("CreateCommandQueue(DIRECT): {e}"))?;

        let copy_queue_desc = D3D12_COMMAND_QUEUE_DESC {
            Type: D3D12_COMMAND_LIST_TYPE_COPY,
            Priority: D3D12_COMMAND_QUEUE_PRIORITY_NORMAL.0,
            Flags: D3D12_COMMAND_QUEUE_FLAG_NONE,
            NodeMask: 0,
        };
        let secondary_copy_queue: ID3D12CommandQueue =
            unsafe { secondary_device.CreateCommandQueue(&copy_queue_desc) }
                .map_err(|e| format!("CreateCommandQueue(COPY): {e}"))?;

        let mut ring = Vec::with_capacity(RING_LEN);
        for _ in 0..RING_LEN {
            ring.push(RingFrame {
                copy_cmd: make_cmd_entry(&secondary_device, D3D12_COMMAND_LIST_TYPE_COPY)?,
                cmd: make_cmd_entry(&secondary_device, D3D12_COMMAND_LIST_TYPE_DIRECT)?,
                post_cmd: make_cmd_entry(&secondary_device, D3D12_COMMAND_LIST_TYPE_DIRECT)?,
                slots: Default::default(),
                sec_depth: None,
                sec_vectors: None,
                sec_depth_sr: None,
                sec_vectors_sr: None,
                sec_kept: None,
                sec_upscaled: None,
                sec_sharpened: None,
                sec_generated: None,
                sec_warped: None,
                sec_ui: None,
                sec_kept_out: None,
                has_ui: false,
            });
        }
        let mut present_ring = Vec::with_capacity(RING_LEN);
        for _ in 0..RING_LEN {
            present_ring.push(make_cmd_entry(&secondary_device, D3D12_COMMAND_LIST_TYPE_DIRECT)?);
        }

        let compositor = CompositePass::new(&secondary_device).ok();
        let fsr1 = Fsr1Pass::new(&secondary_device).ok();
        let frame_warp = FrameWarpPass::new(&secondary_device).ok();

        let timestamp_freq = unsafe { secondary_queue.GetTimestampFrequency() }.unwrap_or(0);
        let (query_heap, query_readback) = if timestamp_freq > 0 {
            let total_queries = (RING_LEN * 2 + 2) as u32;
            let qdesc = D3D12_QUERY_HEAP_DESC {
                Type: D3D12_QUERY_HEAP_TYPE_TIMESTAMP,
                Count: total_queries,
                NodeMask: 0,
            };
            let mut qh: Option<ID3D12QueryHeap> = None;
            let qh_ok = unsafe { secondary_device.CreateQueryHeap(&qdesc, &mut qh) }.is_ok();
            let rb_heap = D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_READBACK,
                ..Default::default()
            };
            let rb_desc = D3D12_RESOURCE_DESC {
                Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
                Alignment: 0,
                Width: (total_queries as usize * std::mem::size_of::<u64>()) as u64,
                Height: 1,
                DepthOrArraySize: 1,
                MipLevels: 1,
                Format: DXGI_FORMAT(0),
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
                Flags: D3D12_RESOURCE_FLAG_NONE,
            };
            let mut rb: Option<ID3D12Resource> = None;
            let rb_ok = unsafe {
                secondary_device.CreateCommittedResource(
                    &rb_heap,
                    D3D12_HEAP_FLAG_NONE,
                    &rb_desc,
                    D3D12_RESOURCE_STATE_COPY_DEST,
                    None,
                    &mut rb,
                )
            }
            .is_ok();
            if qh_ok && rb_ok { (qh, rb) } else { (None, None) }
        } else {
            (None, None)
        };

        let fflags = D3D12_FENCE_FLAG_SHARED | D3D12_FENCE_FLAG_SHARED_CROSS_ADAPTER;
        let p2s_primary: ID3D12Fence =
            unsafe { primary_device.CreateFence(0, fflags) }.map_err(|e| format!("p2s fence: {e}"))?;
        let h1 = unsafe {
            primary_device.CreateSharedHandle(&p2s_primary, None, GENERIC_ALL_ACCESS, PCWSTR::null())
        }
        .map_err(|e| format!("p2s handle: {e}"))?;
        let mut p2s_secondary: Option<ID3D12Fence> = None;
        let r1 = unsafe { secondary_device.OpenSharedHandle(h1, &mut p2s_secondary) };
        let _ = unsafe { CloseHandle(h1) };
        r1.map_err(|e| format!("p2s open: {e}"))?;
        let p2s_secondary = p2s_secondary.ok_or("p2s_secondary null")?;

        let sec_copy_fence: ID3D12Fence =
            unsafe { secondary_device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
                .map_err(|e| format!("sec copy fence: {e}"))?;
        let s2p_secondary: ID3D12Fence =
            unsafe { secondary_device.CreateFence(0, D3D12_FENCE_FLAG_NONE) }
                .map_err(|e| format!("sec fence: {e}"))?;

        let cpu_event = unsafe { CreateEventW(None, false, false, None) }
            .map_err(|e| format!("CreateEventW: {e}"))?;

        Ok(Self {
            mode,
            adapter_name,
            secondary_adapter,
            primary_device,
            secondary_device,
            secondary_queue,
            secondary_copy_queue,
            ring,
            ring_cursor: 0,
            last_kept_ring: 0,
            present_ring,
            present_cursor: 0,
            present_warped: None,
            cross_pool: HashMap::new(),
            next_cross_handle: 1,
            compositor,
            fsr1,
            frame_warp,
            sharpen_override: -1.0,
            query_heap,
            query_readback,
            timestamp_freq,
            fw_timestamp_armed: false,
            ema_fw_us: 0.0,
            p2s_primary,
            p2s_secondary,
            sec_copy_fence,
            s2p_secondary,
            p2s_fence_value: 0,
            sec_copy_fence_value: 0,
            fence_value: 0,
            cpu_event,
            frames_processed: 0,
            ema_pass_ms: 0.0,
            ema_interval_ms: 33.3,
            ema_pcie_mb: 0.0,
            last_pass_at: None,
        })
    }

    fn read_fw_timestamp_us(&mut self) {
        if !self.fw_timestamp_armed {
            return;
        }
        let (Some(rb), freq) = (self.query_readback.as_ref(), self.timestamp_freq) else {
            return;
        };
        if freq == 0 {
            return;
        }
        let byte_off = FW_Q_START as usize * std::mem::size_of::<u64>();
        let read_range = D3D12_RANGE {
            Begin: byte_off,
            End: byte_off + 2 * std::mem::size_of::<u64>(),
        };
        let mut mapped: *mut c_void = ptr::null_mut();
        if unsafe { rb.Map(0, Some(&read_range), Some(&mut mapped)) }.is_ok() && !mapped.is_null() {
            let pair = unsafe {
                let p = mapped.cast::<u8>().add(byte_off).cast::<u64>();
                [p.read(), p.add(1).read()]
            };
            let empty_write = D3D12_RANGE { Begin: 0, End: 0 };
            unsafe { rb.Unmap(0, Some(&empty_write)) };
            if pair[1] > pair[0] {
                let us = ((pair[1] - pair[0]) as f64 / freq as f64) * 1_000_000.0;
                if us.is_finite() && us > 0.0 && us < 25_000.0 {
                    let us = us as f32;
                    self.ema_fw_us = if self.ema_fw_us == 0.0 {
                        us
                    } else {
                        self.ema_fw_us * 0.8 + us * 0.2
                    };
                    STAT_FW_US.store(self.ema_fw_us.round() as u32, Ordering::Relaxed);
                }
            }
        }
    }

    /// Runs GPU 2 Async Frame Warp when `PENDING_FRAME_WARP` is enabled.
    /// Leaves `src` in `src_state_restore` and `depth` in its original `depth_state`,
    /// returning the warped output texture in `NON_PIXEL_SHADER_RESOURCE`.
    #[allow(clippy::too_many_arguments)]
    fn maybe_apply_frame_warp(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        ring_idx: Option<usize>,
        src: &ID3D12Resource,
        src_state_before: D3D12_RESOURCE_STATES,
        src_state_restore: D3D12_RESOURCE_STATES,
        src_fmt: DXGI_FORMAT,
        depth: Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, DXGI_FORMAT, u32, u32)>,
        out_w: u32,
        out_h: u32,
    ) -> Option<(ID3D12Resource, DXGI_FORMAT, D3D12_RESOURCE_STATES)> {
        let params = take_pending_frame_warp();
        if params.enabled == 0 {
            return None;
        }
        self.read_fw_timestamp_us();
        self.frame_warp.as_ref()?;
        let dst_fmt = uav_safe_format(src_fmt);
        let dst_slot = match ring_idx {
            Some(r) => &mut self.ring[r].sec_warped,
            None => &mut self.present_warped,
        };
        let dst = OffloadEngine::ensure_sec_tex(
            &self.secondary_device,
            dst_slot,
            out_w,
            out_h,
            dst_fmt,
            1,
        )
        .ok()?;

        record_barrier(list, src, src_state_before, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        if let Some((d_res, d_state, _, _, _)) = depth
            && params.use_depth != 0
        {
            record_barrier(list, d_res, d_state, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        }
        record_barrier(list, &dst, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);

        let can_time = self.query_heap.is_some() && self.query_readback.is_some();
        if can_time && let Some(qh) = self.query_heap.as_ref() {
            unsafe { list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, FW_Q_START) };
        }
        if let Some(fw) = self.frame_warp.as_ref() {
            let depth_arg = depth.map(|(r, _, f, w, h)| (r, f, w, h));
            fw.dispatch(
                &self.secondary_device,
                list,
                src,
                src_fmt,
                depth_arg,
                &dst,
                dst_fmt,
                out_w,
                out_h,
                &params,
            );
        }
        if can_time
            && let (Some(qh), Some(rb)) = (self.query_heap.as_ref(), self.query_readback.as_ref())
        {
            unsafe {
                list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, FW_Q_END);
                list.ResolveQueryData(
                    qh,
                    D3D12_QUERY_TYPE_TIMESTAMP,
                    FW_Q_START,
                    2,
                    rb,
                    u64::from(FW_Q_START) * std::mem::size_of::<u64>() as u64,
                );
            }
            self.fw_timestamp_armed = true;
        }

        record_barrier(list, &dst, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        if let Some((d_res, d_state, _, _, _)) = depth
            && params.use_depth != 0
        {
            record_barrier(list, d_res, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, d_state);
        }
        record_barrier(list, src, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, src_state_restore);

        Some((dst, dst_fmt, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE))
    }

    fn wait_fence_value(&self, target: u64) -> Result<(), String> {
        if target == 0 {
            return Ok(());
        }
        unsafe {
            if self.s2p_secondary.GetCompletedValue() < target {
                self.s2p_secondary
                    .SetEventOnCompletion(target, self.cpu_event)
                    .map_err(|e| format!("SetEventOnCompletion: {e}"))?;
                let _ = WaitForSingleObject(self.cpu_event, INFINITE);
            }
        }
        Ok(())
    }

    fn wait_copy_fence_value(&self, target: u64) -> Result<(), String> {
        if target == 0 {
            return Ok(());
        }
        unsafe {
            if self.sec_copy_fence.GetCompletedValue() < target {
                self.sec_copy_fence
                    .SetEventOnCompletion(target, self.cpu_event)
                    .map_err(|e| format!("SetEventOnCompletion(copy): {e}"))?;
                let _ = WaitForSingleObject(self.cpu_event, INFINITE);
            }
        }
        Ok(())
    }

    fn wait_secondary_idle(&mut self) -> Result<(), String> {
        self.sec_copy_fence_value += 1;
        let copy_target = self.sec_copy_fence_value;
        unsafe {
            self.secondary_copy_queue
                .Signal(&self.sec_copy_fence, copy_target)
                .map_err(|e| format!("Signal(copy): {e}"))?;
            self.secondary_queue
                .Wait(&self.sec_copy_fence, copy_target)
                .map_err(|e| format!("Wait(copy): {e}"))?;
        }
        self.fence_value += 1;
        let target = self.fence_value;
        unsafe {
            self.secondary_queue
                .Signal(&self.s2p_secondary, target)
                .map_err(|e| format!("Signal: {e}"))?;
        }
        self.wait_fence_value(target)
    }

    fn record_pcie_bytes(&mut self, bytes: u64) {
        let mb = bytes as f32 / (1024.0 * 1024.0);
        if mb.is_finite() && mb > 0.0 {
            self.ema_pcie_mb = if self.ema_pcie_mb == 0.0 {
                mb
            } else {
                self.ema_pcie_mb * 0.85 + mb * 0.15
            };
        }
    }

    fn refresh_atomic_stats(&self, poll_vram: bool) {
        let busy_pct = if self.ema_interval_ms > 0.5 && self.ema_pass_ms > 0.0 {
            ((self.ema_pass_ms / self.ema_interval_ms) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        STAT_BUSY_BITS.store(busy_pct.to_bits(), Ordering::Relaxed);
        STAT_PASS_MS_BITS.store(self.ema_pass_ms.to_bits(), Ordering::Relaxed);
        STAT_PCIE_MB_BITS.store(self.ema_pcie_mb.to_bits(), Ordering::Relaxed);
        STAT_FRAMES.store(self.frames_processed, Ordering::Relaxed);
        if poll_vram
            && let Some(adapter) = self.secondary_adapter.as_ref()
        {
            let mut mem = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            if unsafe {
                adapter.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut mem)
            }
            .is_ok()
            {
                STAT_VRAM_USED.store(mem.CurrentUsage, Ordering::Relaxed);
                STAT_VRAM_BUDGET.store(mem.Budget, Ordering::Relaxed);
            }
        }
    }

    fn read_ring_timestamp_ms(&mut self, ring_idx: usize) {
        let (Some(rb), freq) = (self.query_readback.as_ref(), self.timestamp_freq) else {
            return;
        };
        if freq == 0 {
            return;
        }
        let byte_off = ring_idx * 2 * std::mem::size_of::<u64>();
        let read_range = D3D12_RANGE {
            Begin: byte_off,
            End: byte_off + 2 * std::mem::size_of::<u64>(),
        };
        let mut mapped: *mut c_void = ptr::null_mut();
        if unsafe { rb.Map(0, Some(&read_range), Some(&mut mapped)) }.is_ok() && !mapped.is_null() {
            let pair = unsafe {
                let p = mapped.cast::<u8>().add(byte_off).cast::<u64>();
                [p.read(), p.add(1).read()]
            };
            let empty_write = D3D12_RANGE { Begin: 0, End: 0 };
            unsafe { rb.Unmap(0, Some(&empty_write)) };
            if pair[1] > pair[0] {
                let ms = ((pair[1] - pair[0]) as f64 / freq as f64) * 1000.0;
                if ms.is_finite() && ms > 0.0 && ms < 500.0 {
                    let ms = ms as f32;
                    self.ema_pass_ms = if self.ema_pass_ms == 0.0 {
                        ms
                    } else {
                        self.ema_pass_ms * 0.85 + ms * 0.15
                    };
                }
            }
        }
    }

    fn ensure_ring_slot(
        &mut self,
        ring_idx: usize,
        slot: usize,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        flags_key: u32,
    ) -> Result<&CrossBufferSlot, String> {
        let needs_new = self.ring[ring_idx].slots[slot]
            .as_ref()
            .is_none_or(|s| !s.matches(width, height, format, flags_key));
        if needs_new {
            let prev = self.ring[ring_idx].cmd.fence_val;
            if prev != 0 {
                self.wait_fence_value(prev)?;
            }
            self.ring[ring_idx].slots[slot] = Some(CrossBufferSlot::create(
                &self.primary_device,
                &self.secondary_device,
                width,
                height,
                format,
                flags_key,
            )?);
        }
        Ok(self.ring[ring_idx].slots[slot].as_ref().unwrap())
    }

    fn ensure_sec_tex(
        device: &ID3D12Device,
        target: &mut Option<SecTexture>,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        flags_key: u32,
    ) -> Result<ID3D12Resource, String> {
        if target
            .as_ref()
            .is_none_or(|t| !t.matches(width, height, format, flags_key))
        {
            *target = Some(SecTexture::create(device, width, height, format, flags_key)?);
        }
        Ok(target.as_ref().unwrap().resource.clone())
    }

    /// Runs GPU 2 Output Super Resolution on `sec_kept` (`src_w x src_h`, currently in `COMMON`):
    /// - When `sr_cb` and `sr_inputs` (depth + MV) are provided and `out >= src`, resamples depth/MV
    ///   to `(src_w, src_h)` if needed and runs temporal SR (**XeSS 2.0** or **FSR 3.1.6**) on GPU 2.
    /// - Otherwise (menus, FG-only mode, or SR failure), runs **FSR 1.0 EASU** when `src != out`.
    /// - Optionally runs **FSR 1.0 RCAS** sharpening uniformly afterwards.
    ///
    /// Leaves `sec_depth` and `sec_vectors` in `COMMON` and returns `(scene, format, state)`.
    #[allow(clippy::too_many_arguments)]
    fn prepare_scene_for_output(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        r: usize,
        sec_kept: &ID3D12Resource,
        src_w: u32,
        src_h: u32,
        src_fmt: DXGI_FORMAT,
        out_w: u32,
        out_h: u32,
        hdr_flags: u32,
        want_srv_state: bool,
        sr_inputs: Option<(
            &ID3D12Resource,
            u32,
            u32,
            DXGI_FORMAT,
            &ID3D12Resource,
            u32,
            u32,
            DXGI_FORMAT,
        )>,
        sr_cb: Option<SrRecordCallback>,
        sr_ctx: *mut c_void,
    ) -> Result<(ID3D12Resource, DXGI_FORMAT, D3D12_RESOURCE_STATES), String> {
        let out_w = if out_w > 0 { out_w } else { src_w };
        let out_h = if out_h > 0 { out_h } else { src_h };
        let need_upscale = src_w != out_w || src_h != out_h;
        let want_temporal_sr =
            sr_cb.is_some() && sr_inputs.is_some() && out_w >= src_w && out_h >= src_h;
        let sharpen = if self.sharpen_override >= 0.0 {
            self.sharpen_override.clamp(0.0, 1.0)
        } else if need_upscale {
            0.4
        } else {
            0.0
        };
        let need_sharpen = sharpen > 0.001 && self.fsr1.is_some();

        if !want_temporal_sr && (!need_upscale || self.fsr1.is_none()) && !need_sharpen {
            let final_state = if want_srv_state {
                record_barrier(
                    list,
                    sec_kept,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                );
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
            } else {
                D3D12_RESOURCE_STATE_COMMON
            };
            return Ok((sec_kept.clone(), src_fmt, final_state));
        }

        let uav_fmt = uav_safe_format(src_fmt);
        let hdr_active = (hdr_flags & 1) != 0;

        let mut cur_res = sec_kept.clone();
        let mut cur_fmt = src_fmt;
        record_barrier(
            list,
            &cur_res,
            D3D12_RESOURCE_STATE_COMMON,
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
        );

        let mut temporal_done = false;
        if want_temporal_sr
            && let (
                Some(cb),
                Some((sec_depth, d_w, d_h, d_fmt, sec_vecs, v_w, v_h, v_fmt)),
            ) = (sr_cb, sr_inputs)
        {
            let sr_depth_opt: Option<ID3D12Resource> = if d_w == src_w && d_h == src_h {
                record_barrier(
                    list,
                    sec_depth,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                );
                Some(sec_depth.clone())
            } else if let (Some(fsr1), Some(srv_fmt)) =
                (self.fsr1.as_ref(), depth_srv_format(d_fmt))
            {
                match OffloadEngine::ensure_sec_tex(
                    &self.secondary_device,
                    &mut self.ring[r].sec_depth_sr,
                    src_w,
                    src_h,
                    DXGI_FORMAT_R32_FLOAT,
                    1,
                ) {
                    Ok(dst) => {
                        record_barrier(
                            list,
                            sec_depth,
                            D3D12_RESOURCE_STATE_COMMON,
                            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        );
                        record_barrier(
                            list,
                            &dst,
                            D3D12_RESOURCE_STATE_COMMON,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        );
                        fsr1.dispatch_resample_depth(
                            &self.secondary_device,
                            list,
                            sec_depth,
                            d_w,
                            d_h,
                            srv_fmt,
                            &dst,
                            src_w,
                            src_h,
                        );
                        record_barrier(
                            list,
                            sec_depth,
                            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                            D3D12_RESOURCE_STATE_COMMON,
                        );
                        record_barrier(
                            list,
                            &dst,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        );
                        Some(dst)
                    }
                    Err(_) => None,
                }
            } else {
                None
            };

            let sr_vecs_opt: Option<ID3D12Resource> = if sr_depth_opt.is_none() {
                None
            } else if v_w == src_w && v_h == src_h {
                record_barrier(
                    list,
                    sec_vecs,
                    D3D12_RESOURCE_STATE_COMMON,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                );
                Some(sec_vecs.clone())
            } else if let (Some(fsr1), Some(srv_fmt)) = (self.fsr1.as_ref(), mv_srv_format(v_fmt)) {
                match OffloadEngine::ensure_sec_tex(
                    &self.secondary_device,
                    &mut self.ring[r].sec_vectors_sr,
                    src_w,
                    src_h,
                    DXGI_FORMAT_R16G16_FLOAT,
                    1,
                ) {
                    Ok(dst) => {
                        record_barrier(
                            list,
                            sec_vecs,
                            D3D12_RESOURCE_STATE_COMMON,
                            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        );
                        record_barrier(
                            list,
                            &dst,
                            D3D12_RESOURCE_STATE_COMMON,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                        );
                        fsr1.dispatch_resample_mv(
                            &self.secondary_device,
                            list,
                            sec_vecs,
                            v_w,
                            v_h,
                            srv_fmt,
                            &dst,
                            src_w,
                            src_h,
                        );
                        record_barrier(
                            list,
                            sec_vecs,
                            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                            D3D12_RESOURCE_STATE_COMMON,
                        );
                        record_barrier(
                            list,
                            &dst,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        );
                        Some(dst)
                    }
                    Err(_) => None,
                }
            } else {
                None
            };

            match (sr_depth_opt, sr_vecs_opt) {
                (Some(d_res), Some(v_res)) => {
                    let up_res = OffloadEngine::ensure_sec_tex(
                        &self.secondary_device,
                        &mut self.ring[r].sec_upscaled,
                        out_w,
                        out_h,
                        uav_fmt,
                        1, // ALLOW_UNORDERED_ACCESS
                    )?;
                    record_barrier(
                        list,
                        &up_res,
                        D3D12_RESOURCE_STATE_COMMON,
                        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    );
                    let sr_rc = unsafe {
                        cb(
                            list.as_raw(),
                            cur_res.as_raw(),
                            d_res.as_raw(),
                            v_res.as_raw(),
                            up_res.as_raw(),
                            src_w,
                            src_h,
                            out_w,
                            out_h,
                            v_w,
                            v_h,
                            cur_fmt.0 as u32,
                            sr_ctx,
                        )
                    };
                    record_barrier(
                        list,
                        &d_res,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COMMON,
                    );
                    record_barrier(
                        list,
                        &v_res,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COMMON,
                    );
                    if sr_rc == 0 {
                        record_barrier(
                            list,
                            &cur_res,
                            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                            D3D12_RESOURCE_STATE_COMMON,
                        );
                        if need_sharpen || want_srv_state {
                            record_barrier(
                                list,
                                &up_res,
                                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                            );
                        } else {
                            record_barrier(
                                list,
                                &up_res,
                                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                                D3D12_RESOURCE_STATE_COMMON,
                            );
                        }
                        cur_res = up_res;
                        cur_fmt = uav_fmt;
                        temporal_done = true;
                    } else {
                        record_barrier(
                            list,
                            &up_res,
                            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                            D3D12_RESOURCE_STATE_COMMON,
                        );
                    }
                }
                (Some(d_res), None) => {
                    record_barrier(
                        list,
                        &d_res,
                        D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                        D3D12_RESOURCE_STATE_COMMON,
                    );
                }
                _ => {}
            }
        }

        if !temporal_done && need_upscale && self.fsr1.is_some() {
            let up_res = OffloadEngine::ensure_sec_tex(
                &self.secondary_device,
                &mut self.ring[r].sec_upscaled,
                out_w,
                out_h,
                uav_fmt,
                1, // ALLOW_UNORDERED_ACCESS
            )?;
            record_barrier(
                list,
                &up_res,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            if let Some(fsr1) = self.fsr1.as_ref() {
                fsr1.dispatch_easu(
                    &self.secondary_device,
                    list,
                    &cur_res,
                    src_w,
                    src_h,
                    cur_fmt,
                    &up_res,
                    out_w,
                    out_h,
                    uav_fmt,
                );
            }
            record_barrier(
                list,
                &cur_res,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COMMON,
            );
            if need_sharpen || want_srv_state {
                record_barrier(
                    list,
                    &up_res,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                );
            } else {
                record_barrier(
                    list,
                    &up_res,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_COMMON,
                );
            }
            cur_res = up_res;
            cur_fmt = uav_fmt;
        } else if !temporal_done && !need_sharpen && !want_srv_state {
            // Temporal SR failed/skipped on a 1:1 no-sharpen frame; restore `cur_res` to COMMON.
            record_barrier(
                list,
                &cur_res,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COMMON,
            );
        }

        if need_sharpen {
            let sharp_res = OffloadEngine::ensure_sec_tex(
                &self.secondary_device,
                &mut self.ring[r].sec_sharpened,
                out_w,
                out_h,
                uav_fmt,
                1, // ALLOW_UNORDERED_ACCESS
            )?;
            record_barrier(
                list,
                &sharp_res,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            );
            if let Some(fsr1) = self.fsr1.as_ref() {
                fsr1.dispatch_rcas(
                    &self.secondary_device,
                    list,
                    &cur_res,
                    cur_fmt,
                    &sharp_res,
                    out_w,
                    out_h,
                    uav_fmt,
                    sharpen,
                    hdr_active,
                );
            }
            record_barrier(
                list,
                &cur_res,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COMMON,
            );
            let final_state = if want_srv_state {
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
            } else {
                D3D12_RESOURCE_STATE_COMMON
            };
            record_barrier(
                list,
                &sharp_res,
                D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                final_state,
            );
            return Ok((sharp_res, uav_fmt, final_state));
        }

        let final_state = if want_srv_state {
            D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE
        } else {
            D3D12_RESOURCE_STATE_COMMON
        };
        Ok((cur_res, cur_fmt, final_state))
    }

    #[allow(clippy::too_many_arguments)]
    fn composite_and_present(
        &mut self,
        list: &ID3D12GraphicsCommandList,
        swap_chain: &IDXGISwapChain3,
        scene_tex: &ID3D12Resource,
        scene_state_before: D3D12_RESOURCE_STATES,
        scene_format: DXGI_FORMAT,
        ui_tex: Option<(&ID3D12Resource, D3D12_RESOURCE_STATES, DXGI_FORMAT)>,
        width: u32,
        height: u32,
        back_format: DXGI_FORMAT,
        hdr_flags: u32,
        paper_white: f32,
        overlay_cb: Option<OverlayRecordCallback>,
        overlay_ctx: *mut c_void,
    ) -> Result<(), String> {
        let back_idx = unsafe { swap_chain.GetCurrentBackBufferIndex() };
        let back: ID3D12Resource = unsafe { swap_chain.GetBuffer(back_idx) }
            .map_err(|e| format!("swap_chain.GetBuffer({back_idx}): {e}"))?;
        let back_desc = unsafe { back.GetDesc() };
        let bw = back_desc.Width as u32;
        let bh = back_desc.Height;
        let scene_desc = unsafe { scene_tex.GetDesc() };
        let same_size = scene_desc.Width as u32 == bw && scene_desc.Height == bh;
        // EASU + RCAS compute already ran in `prepare_scene_for_output`; avoid duplicate PS sharpen.
        let need_draw_scene = !same_size || scene_format != back_format;

        let mut back_state = D3D12_RESOURCE_STATE_PRESENT;
        let to_back = |state: &mut D3D12_RESOURCE_STATES, next: D3D12_RESOURCE_STATES| {
            if *state != next {
                record_barrier(list, &back, *state, next);
                *state = next;
            }
        };

        if !need_draw_scene || self.compositor.is_none() {
            to_back(&mut back_state, D3D12_RESOURCE_STATE_COPY_DEST);
            record_barrier(list, scene_tex, scene_state_before, D3D12_RESOURCE_STATE_COPY_SOURCE);
            unsafe { list.CopyResource(&back, scene_tex) };
            record_barrier(list, scene_tex, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
        } else {
            to_back(&mut back_state, D3D12_RESOURCE_STATE_RENDER_TARGET);
            record_barrier(list, scene_tex, scene_state_before, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
            if let Some(comp) = self.compositor.as_mut() {
                comp.draw(
                    &self.secondary_device,
                    list,
                    &back,
                    bw,
                    bh,
                    back_format,
                    scene_tex,
                    scene_format,
                    false,
                    hdr_flags & 1,
                    paper_white,
                    0.0,
                )?;
            }
            record_barrier(list, scene_tex, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COMMON);
        }

        if let Some((ui, ui_state_before, ui_fmt)) = ui_tex {
            if let Some(comp) = self.compositor.as_mut() {
                to_back(&mut back_state, D3D12_RESOURCE_STATE_RENDER_TARGET);
                record_barrier(list, ui, ui_state_before, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
                comp.draw(
                    &self.secondary_device,
                    list,
                    &back,
                    bw,
                    bh,
                    back_format,
                    ui,
                    ui_fmt,
                    true,
                    hdr_flags,
                    paper_white,
                    0.0,
                )?;
                record_barrier(list, ui, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COMMON);
            } else {
                record_barrier(list, ui, ui_state_before, D3D12_RESOURCE_STATE_COMMON);
            }
        }

        if let Some(cb) = overlay_cb {
            to_back(&mut back_state, D3D12_RESOURCE_STATE_COPY_DEST);
            unsafe {
                cb(
                    list.as_raw(),
                    back.as_raw(),
                    width.min(bw),
                    height.min(bh),
                    back_format.0 as u32,
                    overlay_ctx,
                );
            }
        }

        to_back(&mut back_state, D3D12_RESOURCE_STATE_PRESENT);
        Ok(())
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn vodka_mgpu_abi_version() -> u32 {
    ABI_VERSION
}

/// Configures GPU 2 RCAS sharpening strength: `< 0.0` = auto (0.4 when upscaling, 0.0 otherwise),
/// `0.0` = off, `0.0..=1.0` = explicit RCAS strength.
#[unsafe(no_mangle)]
pub extern "C" fn vodka_mgpu_set_upscale(sharpen: f32) -> i32 {
    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    let Some(engine) = guard.as_mut() else {
        return -1;
    };
    engine.sharpen_override = if sharpen.is_finite() { sharpen } else { -1.0 };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_mgpu_set_frame_warp(params: *const FrameWarpParams) -> i32 {
    let slot = PENDING_FRAME_WARP.get_or_init(|| Mutex::new(FrameWarpParams::default()));
    let mut g = slot.lock().unwrap_or_else(|e| e.into_inner());
    if params.is_null() {
        g.enabled = 0;
    } else {
        *g = unsafe { *params };
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn vodka_mgpu_frame_warp_us() -> u32 {
    STAT_FW_US.load(Ordering::Relaxed)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_mgpu_last_error(out_buf: *mut c_char, cap: usize) -> usize {
    if out_buf.is_null() || cap == 0 {
        return 0;
    }
    let slot = LAST_ERROR.get_or_init(|| Mutex::new(String::new()));
    let guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    let bytes = guard.as_bytes();
    let n = bytes.len().min(cap - 1);
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), out_buf.cast::<u8>(), n);
        *out_buf.add(n) = 0;
    }
    n
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_mgpu_init(
    primary_device_raw: *mut c_void,
    luid_utf8: *const c_char,
    mode: u32,
    out_name: *mut c_char,
    out_name_cap: usize,
) -> i32 {
    if primary_device_raw.is_null() || luid_utf8.is_null() || mode == MODE_OFF {
        set_last_error("invalid arguments to vodka_mgpu_init");
        return -1;
    }
    let Ok(luid_str) = unsafe { CStr::from_ptr(luid_utf8) }.to_str() else {
        set_last_error("non-UTF8 LUID");
        return -2;
    };
    let Some(luid) = parse_luid(luid_str) else {
        set_last_error(format!("invalid LUID format: {luid_str}"));
        return -3;
    };
    let Some(primary_device) = (unsafe { ID3D12Device::from_raw_borrowed(&primary_device_raw) }) else {
        set_last_error("primary device pointer null");
        return -4;
    };
    let engine = match OffloadEngine::create(primary_device.clone(), luid, mode) {
        Ok(e) => e,
        Err(err) => {
            set_last_error(err);
            return -5;
        }
    };
    if !out_name.is_null() && out_name_cap > 1 {
        let bytes = engine.adapter_name.as_bytes();
        let n = bytes.len().min(out_name_cap - 1);
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), out_name.cast::<u8>(), n);
            *out_name.add(n) = 0;
        }
    }
    let mode_val = engine.mode;
    let dev_raw = engine.secondary_device.as_raw() as usize;
    let queue_raw = engine.secondary_queue.as_raw() as usize;
    engine.refresh_atomic_stats(true);
    *engine_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(engine);
    SEC_DEVICE_RAW.store(dev_raw, Ordering::Release);
    SEC_QUEUE_RAW.store(queue_raw, Ordering::Release);
    ACTIVE_MODE.store(mode_val, Ordering::Release);
    STAT_ACTIVE.store(1, Ordering::Release);
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn vodka_mgpu_mode() -> u32 {
    ACTIVE_MODE.load(Ordering::Acquire)
}

#[unsafe(no_mangle)]
pub extern "C" fn vodka_mgpu_secondary_device() -> *mut c_void {
    SEC_DEVICE_RAW.load(Ordering::Acquire) as *mut c_void
}

#[unsafe(no_mangle)]
pub extern "C" fn vodka_mgpu_secondary_queue() -> *mut c_void {
    SEC_QUEUE_RAW.load(Ordering::Acquire) as *mut c_void
}

#[unsafe(no_mangle)]
pub extern "C" fn vodka_mgpu_wait_idle() -> i32 {
    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    let Some(engine) = guard.as_mut() else {
        return 0;
    };
    match engine.wait_secondary_idle() {
        Ok(()) => 0,
        Err(e) => {
            set_last_error(e);
            -1
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_mgpu_stats(out: *mut SecondaryStats) -> i32 {
    if out.is_null() {
        return -1;
    }
    if STAT_ACTIVE.load(Ordering::Acquire) == 0 {
        unsafe { *out = SecondaryStats::default() };
        return 0;
    }
    unsafe {
        *out = SecondaryStats {
            active: 1,
            busy_pct: f32::from_bits(STAT_BUSY_BITS.load(Ordering::Relaxed)),
            pass_ms: f32::from_bits(STAT_PASS_MS_BITS.load(Ordering::Relaxed)),
            vram_used_bytes: STAT_VRAM_USED.load(Ordering::Relaxed),
            vram_budget_bytes: STAT_VRAM_BUDGET.load(Ordering::Relaxed),
            frames_processed: STAT_FRAMES.load(Ordering::Relaxed),
            pcie_mb_per_frame: f32::from_bits(STAT_PCIE_MB_BITS.load(Ordering::Relaxed)),
        };
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_mgpu_begin_frame(out_ring_idx: *mut u32) -> i32 {
    if out_ring_idx.is_null() {
        return -1;
    }
    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    let Some(engine) = guard.as_mut() else {
        return -2;
    };
    let idx = engine.ring_cursor;
    engine.ring_cursor = (engine.ring_cursor + 1) % RING_LEN;
    let prev = engine.ring[idx].cmd.fence_val;
    if prev != 0 {
        if let Err(err) = engine.wait_fence_value(prev) {
            set_last_error(format!("begin_frame ring wait: {err}"));
            return -3;
        }
        engine.read_ring_timestamp_ms(idx);
    }
    unsafe { *out_ring_idx = idx as u32 };
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_mgpu_acquire_ring_slot(
    ring_idx: u32,
    slot: u32,
    width: u32,
    height: u32,
    dxgi_format: u32,
    flags_key: u32,
    out_info: *mut SlotInfo,
) -> i32 {
    let r = ring_idx as usize;
    let s = slot as usize;
    if r >= RING_LEN || s >= SLOTS_PER_FRAME || out_info.is_null() {
        set_last_error("invalid ring/slot index");
        return -1;
    }
    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    let Some(engine) = guard.as_mut() else {
        set_last_error("offload engine not initialized");
        return -2;
    };
    let slot_ref = match engine.ensure_ring_slot(r, s, width, height, DXGI_FORMAT(dxgi_format as i32), flags_key) {
        Ok(x) => x,
        Err(err) => {
            set_last_error(format!("ring {r} slot {s}: {err}"));
            return -3;
        }
    };
    unsafe {
        *out_info = SlotInfo {
            primary_buffer: slot_ref.primary_buffer.as_raw(),
            footprint: slot_ref.footprint,
        };
    }
    0
}

/// Allocates a standalone cross-adapter staging buffer for early direct copies
/// (e.g. depth + motion vectors copied directly in `dlssfg::dispatched` on GPU 1).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_mgpu_alloc_cross_slot(
    width: u32,
    height: u32,
    dxgi_format: u32,
    flags_key: u32,
    out_handle: *mut u64,
    out_info: *mut SlotInfo,
) -> i32 {
    if out_handle.is_null() || out_info.is_null() {
        set_last_error("alloc_cross_slot: null out pointer");
        return -1;
    }
    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    let Some(engine) = guard.as_mut() else {
        set_last_error("offload engine not initialized");
        return -2;
    };
    let slot = match CrossBufferSlot::create(
        &engine.primary_device,
        &engine.secondary_device,
        width,
        height,
        DXGI_FORMAT(dxgi_format as i32),
        flags_key,
    ) {
        Ok(s) => s,
        Err(err) => {
            set_last_error(format!("alloc_cross_slot: {err}"));
            return -3;
        }
    };
    let handle = engine.next_cross_handle;
    engine.next_cross_handle = engine.next_cross_handle.wrapping_add(1).max(1);
    let info = SlotInfo {
        primary_buffer: slot.primary_buffer.as_raw(),
        footprint: slot.footprint,
    };
    engine.cross_pool.insert(handle, slot);
    unsafe {
        *out_handle = handle;
        *out_info = info;
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn vodka_mgpu_free_cross_slot(handle: u64) -> i32 {
    if handle == 0 {
        return 0;
    }
    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(engine) = guard.as_mut() {
        let _ = engine.cross_pool.remove(&handle);
    }
    0
}

/// Signals the cross-adapter `p2s_primary` fence on GPU 1's queue immediately after
/// GPU 1 submits its copy list, returning the fence value to pass into async GPU 2 submit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vodka_mgpu_signal_primary(
    primary_queue_raw: *mut c_void,
    out_p2s_val: *mut u64,
) -> i32 {
    if out_p2s_val.is_null() {
        return -1;
    }
    let Some(primary_queue) = (unsafe { ID3D12CommandQueue::from_raw_borrowed(&primary_queue_raw) }) else {
        return -2;
    };
    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    let Some(engine) = guard.as_mut() else {
        return -3;
    };
    engine.p2s_fence_value += 1;
    let val = engine.p2s_fence_value;
    if let Err(e) = unsafe { primary_queue.Signal(&engine.p2s_primary, val) } {
        set_last_error(format!("signal_primary: {e}"));
        return -4;
    }
    unsafe { *out_p2s_val = val };
    0
}

type ResolvedInput = (
    u32,
    u32,
    DXGI_FORMAT,
    u32,
    u64,
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
    ID3D12Resource,
);

fn resolve_input(engine: &OffloadEngine, r: usize, slot: usize, cross_handle: u64) -> Option<ResolvedInput> {
    let s = if cross_handle != 0 {
        engine.cross_pool.get(&cross_handle)?
    } else {
        engine.ring[r].slots[slot].as_ref()?
    };
    Some((
        s.width,
        s.height,
        s.format,
        s.flags_key,
        s.total_bytes,
        s.footprint,
        s.secondary_buffer.clone(),
    ))
}

fn ensure_p2s_val(
    engine: &mut OffloadEngine,
    primary_queue_raw: *mut c_void,
    p2s_val: u64,
) -> Result<u64, String> {
    if p2s_val != 0 {
        return Ok(p2s_val);
    }
    let primary_queue = unsafe { ID3D12CommandQueue::from_raw_borrowed(&primary_queue_raw) }
        .ok_or_else(|| "null primary queue with p2s_val=0".to_owned())?;
    engine.p2s_fence_value += 1;
    let val = engine.p2s_fence_value;
    unsafe { primary_queue.Signal(&engine.p2s_primary, val) }
        .map_err(|e| format!("primary Signal: {e}"))?;
    Ok(val)
}

/// Runs all cross-adapter -> GPU 2 local VRAM copies on GPU 2's dedicated `COPY` DMA queue
/// and chains `secondary_queue` (`DIRECT`) behind `sec_copy_fence`.
///
/// Every destination texture rests in `D3D12_RESOURCE_STATE_COMMON` and every source buffer
/// is a cross-adapter buffer in `COMMON`. Per the D3D12 Copy Queue state promotion/decay
/// specification, no explicit resource barriers are required on the COPY command list, and
/// all destination textures decay back to `COMMON` upon `ExecuteCommandLists` completion.
fn run_secondary_dma_copies(
    engine: &mut OffloadEngine,
    r: usize,
    p2s_val: u64,
    copies: &[(&ID3D12Resource, &ID3D12Resource, D3D12_PLACED_SUBRESOURCE_FOOTPRINT)],
) -> Result<(), String> {
    if copies.is_empty() {
        unsafe { engine.secondary_queue.Wait(&engine.p2s_secondary, p2s_val) }
            .map_err(|e| format!("secondary_queue Wait(p2s): {e}"))?;
        return Ok(());
    }
    let prev_copy = engine.ring[r].copy_cmd.fence_val;
    if prev_copy != 0 {
        engine.wait_copy_fence_value(prev_copy)?;
    }
    unsafe { engine.secondary_copy_queue.Wait(&engine.p2s_secondary, p2s_val) }
        .map_err(|e| format!("secondary_copy_queue Wait: {e}"))?;
    unsafe { engine.ring[r].copy_cmd.allocator.Reset() }
        .map_err(|e| format!("copy allocator Reset: {e}"))?;
    let copy_list = engine.ring[r].copy_cmd.list.clone();
    unsafe { copy_list.Reset(&engine.ring[r].copy_cmd.allocator, None) }
        .map_err(|e| format!("copy list Reset: {e}"))?;
    for &(dst_tex, src_buf, footprint) in copies {
        unsafe {
            copy_list.CopyTextureRegion(
                &loc_subresource(dst_tex),
                0,
                0,
                0,
                &loc_footprint(src_buf, footprint),
                None,
            );
        }
    }
    unsafe { copy_list.Close() }.map_err(|e| format!("copy list Close: {e}"))?;
    let cmd_list: ID3D12CommandList = copy_list.into();
    unsafe { engine.secondary_copy_queue.ExecuteCommandLists(&[Some(cmd_list)]) };

    engine.sec_copy_fence_value += 1;
    let copy_val = engine.sec_copy_fence_value;
    unsafe {
        engine
            .secondary_copy_queue
            .Signal(&engine.sec_copy_fence, copy_val)
            .map_err(|e| format!("secondary_copy_queue Signal: {e}"))?;
        engine
            .secondary_queue
            .Wait(&engine.sec_copy_fence, copy_val)
            .map_err(|e| format!("secondary_queue Wait(copy): {e}"))?;
    }
    engine.ring[r].copy_cmd.fence_val = copy_val;
    Ok(())
}

fn record_direct_depth_copy(
    list: &ID3D12GraphicsCommandList,
    dst_tex: &ID3D12Resource,
    src_buf: &ID3D12Resource,
    footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
) {
    record_barrier(
        list,
        dst_tex,
        D3D12_RESOURCE_STATE_COMMON,
        D3D12_RESOURCE_STATE_COPY_DEST,
    );
    unsafe {
        list.CopyTextureRegion(
            &loc_subresource(dst_tex),
            0,
            0,
            0,
            &loc_footprint(src_buf, footprint),
            None,
        );
    }
    record_barrier(
        list,
        dst_tex,
        D3D12_RESOURCE_STATE_COPY_DEST,
        D3D12_RESOURCE_STATE_COMMON,
    );
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn vodka_mgpu_submit_plain(
    ring_idx: u32,
    primary_queue_raw: *mut c_void,
    p2s_val_in: u64,
    swap_chain_raw: *mut c_void,
    width: u32,
    height: u32,
    dxgi_format: u32,
    sync_interval: u32,
    present_flags: u32,
    hdr_flags: u32,
    paper_white_nits: f32,
    overlay_cb: Option<OverlayRecordCallback>,
    overlay_ctx: *mut c_void,
    out_present_hr: *mut i32,
) -> i32 {
    let r = ring_idx as usize;
    if r >= RING_LEN {
        return -1;
    }
    let Some(swap_chain) = (unsafe { IDXGISwapChain3::from_raw_borrowed(&swap_chain_raw) }) else {
        return -3;
    };

    let pcie_bytes: u64;
    {
        let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
        let Some(engine) = guard.as_mut() else {
            return -4;
        };

        let now = Instant::now();
        if let Some(prev) = engine.last_pass_at.replace(now) {
            let dt_ms = (now.duration_since(prev).as_secs_f32() * 1000.0).clamp(4.0, 200.0);
            engine.ema_interval_ms = engine.ema_interval_ms * 0.85 + dt_ms * 0.15;
        }

        let Some(pic) = resolve_input(engine, r, 2, 0) else {
            set_last_error("submit_plain: picture slot 2 not acquired");
            return -5;
        };
        pcie_bytes = pic.4;

        let sec_kept = match OffloadEngine::ensure_sec_tex(
            &engine.secondary_device,
            &mut engine.ring[r].sec_kept,
            pic.0,
            pic.1,
            pic.2,
            0,
        ) {
            Ok(t) => t,
            Err(e) => {
                set_last_error(e);
                return -6;
            }
        };
        engine.ring[r].has_ui = false;

        let p2s_val = match ensure_p2s_val(engine, primary_queue_raw, p2s_val_in) {
            Ok(v) => v,
            Err(e) => {
                set_last_error(e);
                return -7;
            }
        };

        if let Err(e) = run_secondary_dma_copies(engine, r, p2s_val, &[(&sec_kept, &pic.6, pic.5)]) {
            set_last_error(e);
            return -8;
        }

        let list = engine.ring[r].cmd.list.clone();
        if let Err(e) = unsafe { engine.ring[r].cmd.allocator.Reset() } {
            set_last_error(format!("allocator Reset: {e}"));
            return -9;
        }
        if let Err(e) = unsafe { list.Reset(&engine.ring[r].cmd.allocator, None) } {
            set_last_error(format!("list Reset: {e}"));
            return -10;
        }

        let q_start = (r * 2) as u32;
        let q_end = q_start + 1;
        if let Some(qh) = engine.query_heap.as_ref() {
            unsafe { list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, q_start) };
        }

        let back_fmt = DXGI_FORMAT(dxgi_format as i32);
        let out_w = if width > 0 { width } else { pic.0 };
        let out_h = if height > 0 { height } else { pic.1 };
        let (scene_out, scene_fmt, scene_state) = match engine.prepare_scene_for_output(
            &list,
            r,
            &sec_kept,
            pic.0,
            pic.1,
            pic.2,
            out_w,
            out_h,
            hdr_flags,
            false,
            None,
            None,
            ptr::null_mut(),
        ) {
            Ok(v) => v,
            Err(e) => {
                set_last_error(e);
                let _ = unsafe { list.Close() };
                return -11;
            }
        };
        engine.ring[r].sec_kept_out = Some((scene_out.clone(), scene_fmt));

        if let Err(e) = engine.composite_and_present(
            &list,
            swap_chain,
            &scene_out,
            scene_state,
            scene_fmt,
            None,
            out_w,
            out_h,
            back_fmt,
            hdr_flags,
            paper_white_nits,
            overlay_cb,
            overlay_ctx,
        ) {
            set_last_error(e);
            let _ = unsafe { list.Close() };
            return -11;
        }

        if let (Some(qh), Some(rb)) = (engine.query_heap.as_ref(), engine.query_readback.as_ref()) {
            unsafe {
                list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, q_end);
                list.ResolveQueryData(
                    qh,
                    D3D12_QUERY_TYPE_TIMESTAMP,
                    q_start,
                    2,
                    rb,
                    u64::from(q_start) * std::mem::size_of::<u64>() as u64,
                );
            }
        }

        if let Err(e) = unsafe { list.Close() } {
            set_last_error(format!("list Close: {e}"));
            return -12;
        }
        let cmd_list: ID3D12CommandList = list.into();
        unsafe { engine.secondary_queue.ExecuteCommandLists(&[Some(cmd_list)]) };
        // Unlock `ENGINE` before `Present()` so GPU 1 never stalls on our mutex.
    }

    let hr = unsafe { swap_chain.Present(sync_interval, DXGI_PRESENT(present_flags)) };
    if !out_present_hr.is_null() {
        unsafe { *out_present_hr = hr.0 };
    }

    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(engine) = guard.as_mut() {
        engine.fence_value += 1;
        let done_val = engine.fence_value;
        let _ = unsafe { engine.secondary_queue.Signal(&engine.s2p_secondary, done_val) };
        engine.ring[r].cmd.fence_val = done_val;
        engine.record_pcie_bytes(pcie_bytes);
        engine.frames_processed = engine.frames_processed.wrapping_add(1);
        engine.refresh_atomic_stats(engine.frames_processed % 15 == 0);
    }
    0
}

/// GPU 2 temporal Upscaling-only submit (`xess_up` / `fsr_up`, no Frame Gen):
/// copies depth, motion vectors, scene, and separate UI plane over COPY DMA,
/// runs temporal SR (`sr_cb`, falling back to FSR 1.0 EASU on menus) + optional RCAS,
/// composites crisp HUD + overlay on GPU 2, and presents directly.
#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn vodka_mgpu_submit_upscale(
    ring_idx: u32,
    primary_queue_raw: *mut c_void,
    p2s_val_in: u64,
    depth_cross_handle: u64,
    vectors_cross_handle: u64,
    swap_chain_raw: *mut c_void,
    has_sr_inputs: u32,
    has_ui: u32,
    width: u32,
    height: u32,
    dxgi_format: u32,
    sync_interval: u32,
    present_flags: u32,
    hdr_flags: u32,
    paper_white_nits: f32,
    sr_cb: Option<SrRecordCallback>,
    sr_ctx: *mut c_void,
    overlay_cb: Option<OverlayRecordCallback>,
    overlay_ctx: *mut c_void,
    out_present_hr: *mut i32,
) -> i32 {
    let r = ring_idx as usize;
    if r >= RING_LEN {
        return -1;
    }
    let Some(swap_chain) = (unsafe { IDXGISwapChain3::from_raw_borrowed(&swap_chain_raw) }) else {
        return -3;
    };

    let pcie_bytes: u64;
    {
        let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
        let Some(engine) = guard.as_mut() else {
            return -4;
        };

        let now = Instant::now();
        if let Some(prev) = engine.last_pass_at.replace(now) {
            let dt_ms = (now.duration_since(prev).as_secs_f32() * 1000.0).clamp(4.0, 200.0);
            engine.ema_interval_ms = engine.ema_interval_ms * 0.85 + dt_ms * 0.15;
        }

        let Some(p_info) = resolve_input(engine, r, 2, 0) else {
            set_last_error("submit_upscale: picture slot 2 not acquired");
            return -5;
        };
        let (d_info, v_info) = if has_sr_inputs != 0 {
            (
                resolve_input(engine, r, 0, depth_cross_handle),
                resolve_input(engine, r, 1, vectors_cross_handle),
            )
        } else {
            (None, None)
        };
        let ui_info = if has_ui != 0 {
            resolve_input(engine, r, 3, 0)
        } else {
            None
        };
        pcie_bytes = d_info.as_ref().map_or(0, |d| d.4)
            + v_info.as_ref().map_or(0, |v| v.4)
            + p_info.4
            + ui_info.as_ref().map_or(0, |u| u.4);

        let mut depth_direct_copy = None;
        let (sec_depth_info, sec_depth_fmt) = if let Some(ref di) = d_info {
            let (d_fmt, d_flags, d_fp, on_copy_q) = sec_depth_copy_target(di.2, di.3, di.5);
            match OffloadEngine::ensure_sec_tex(
                &engine.secondary_device,
                &mut engine.ring[r].sec_depth,
                di.0,
                di.1,
                d_fmt,
                d_flags,
            ) {
                Ok(t) => {
                    if !on_copy_q {
                        depth_direct_copy = Some((t.clone(), di.6.clone(), d_fp));
                    }
                    (Some((t, d_fp, on_copy_q)), d_fmt)
                }
                Err(e) => { set_last_error(e); return -6; }
            }
        } else {
            (None, DXGI_FORMAT(0))
        };
        let sec_vectors_opt = if let Some(ref vi) = v_info {
            match OffloadEngine::ensure_sec_tex(
                &engine.secondary_device,
                &mut engine.ring[r].sec_vectors,
                vi.0,
                vi.1,
                vi.2,
                vi.3,
            ) {
                Ok(t) => Some(t),
                Err(e) => { set_last_error(e); return -7; }
            }
        } else {
            None
        };
        let sec_kept = match OffloadEngine::ensure_sec_tex(
            &engine.secondary_device,
            &mut engine.ring[r].sec_kept,
            p_info.0,
            p_info.1,
            p_info.2,
            0,
        ) {
            Ok(t) => t,
            Err(e) => { set_last_error(e); return -8; }
        };
        let sec_ui = if let Some(ref u) = ui_info {
            match OffloadEngine::ensure_sec_tex(
                &engine.secondary_device,
                &mut engine.ring[r].sec_ui,
                u.0,
                u.1,
                u.2,
                0,
            ) {
                Ok(t) => {
                    engine.ring[r].has_ui = true;
                    Some((t, u.2))
                }
                Err(e) => { set_last_error(e); return -9; }
            }
        } else {
            engine.ring[r].has_ui = false;
            None
        };

        let p2s_val = match ensure_p2s_val(engine, primary_queue_raw, p2s_val_in) {
            Ok(v) => v,
            Err(e) => { set_last_error(e); return -10; }
        };

        let mut dma_copies = Vec::with_capacity(4);
        if let (Some((sd, d_fp, true)), Some(di)) = (sec_depth_info.as_ref(), d_info.as_ref()) {
            dma_copies.push((sd, &di.6, *d_fp));
        }
        if let (Some(sv), Some(vi)) = (sec_vectors_opt.as_ref(), v_info.as_ref()) {
            dma_copies.push((sv, &vi.6, vi.5));
        }
        dma_copies.push((&sec_kept, &p_info.6, p_info.5));
        if let (Some((ui_res, _)), Some(u)) = (sec_ui.as_ref(), ui_info.as_ref()) {
            dma_copies.push((ui_res, &u.6, u.5));
        }
        if let Err(e) = run_secondary_dma_copies(engine, r, p2s_val, &dma_copies) {
            set_last_error(e);
            return -11;
        }

        let list = engine.ring[r].cmd.list.clone();
        if let Err(e) = unsafe { engine.ring[r].cmd.allocator.Reset() } {
            set_last_error(format!("allocator Reset: {e}"));
            return -12;
        }
        if let Err(e) = unsafe { list.Reset(&engine.ring[r].cmd.allocator, None) } {
            set_last_error(format!("list Reset: {e}"));
            return -13;
        }
        if let Some((ref sd, ref src_buf, fp)) = depth_direct_copy {
            record_direct_depth_copy(&list, sd, src_buf, fp);
        }
        let sec_depth_opt = sec_depth_info.map(|(t, _, _)| t);

        let q_start = (r * 2) as u32;
        let q_end = q_start + 1;
        if let Some(qh) = engine.query_heap.as_ref() {
            unsafe { list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, q_start) };
        }

        let back_fmt = DXGI_FORMAT(dxgi_format as i32);
        let out_w = if width > 0 { width } else { p_info.0 };
        let out_h = if height > 0 { height } else { p_info.1 };
        let sr_inputs = match (
            sec_depth_opt.as_ref(),
            d_info.as_ref(),
            sec_vectors_opt.as_ref(),
            v_info.as_ref(),
        ) {
            (Some(sd), Some(di), Some(sv), Some(vi)) => {
                Some((sd, di.0, di.1, sec_depth_fmt, sv, vi.0, vi.1, vi.2))
            }
            _ => None,
        };
        let (scene_out, scene_fmt, scene_state) = match engine.prepare_scene_for_output(
            &list,
            r,
            &sec_kept,
            p_info.0,
            p_info.1,
            p_info.2,
            out_w,
            out_h,
            hdr_flags,
            false,
            sr_inputs,
            sr_cb,
            sr_ctx,
        ) {
            Ok(v) => v,
            Err(e) => {
                set_last_error(e);
                let _ = unsafe { list.Close() };
                return -14;
            }
        };
        engine.ring[r].sec_kept_out = Some((scene_out.clone(), scene_fmt));

        let fw_depth = match (sec_depth_opt.as_ref(), d_info.as_ref()) {
            (Some(sd), Some(di)) => Some((sd, D3D12_RESOURCE_STATE_COMMON, sec_depth_fmt, di.0, di.1)),
            _ => None,
        };
        let (present_scene, present_fmt, present_state) = engine
            .maybe_apply_frame_warp(
                &list,
                Some(r),
                &scene_out,
                scene_state,
                D3D12_RESOURCE_STATE_COMMON,
                scene_fmt,
                fw_depth,
                out_w,
                out_h,
            )
            .unwrap_or((scene_out, scene_fmt, scene_state));

        let ui_arg = sec_ui
            .as_ref()
            .map(|(res, fmt)| (res, D3D12_RESOURCE_STATE_COMMON, *fmt));
        if let Err(e) = engine.composite_and_present(
            &list,
            swap_chain,
            &present_scene,
            present_state,
            present_fmt,
            ui_arg,
            out_w,
            out_h,
            back_fmt,
            hdr_flags,
            paper_white_nits,
            overlay_cb,
            overlay_ctx,
        ) {
            set_last_error(e);
            let _ = unsafe { list.Close() };
            return -15;
        }

        if let (Some(qh), Some(rb)) = (engine.query_heap.as_ref(), engine.query_readback.as_ref()) {
            unsafe {
                list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, q_end);
                list.ResolveQueryData(
                    qh,
                    D3D12_QUERY_TYPE_TIMESTAMP,
                    q_start,
                    2,
                    rb,
                    u64::from(q_start) * std::mem::size_of::<u64>() as u64,
                );
            }
        }

        if let Err(e) = unsafe { list.Close() } {
            set_last_error(format!("list Close: {e}"));
            return -16;
        }
        let cmd_list: ID3D12CommandList = list.into();
        unsafe { engine.secondary_queue.ExecuteCommandLists(&[Some(cmd_list)]) };
    }

    let hr = unsafe { swap_chain.Present(sync_interval, DXGI_PRESENT(present_flags)) };
    if !out_present_hr.is_null() {
        unsafe { *out_present_hr = hr.0 };
    }

    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(engine) = guard.as_mut() {
        engine.fence_value += 1;
        let done_val = engine.fence_value;
        let _ = unsafe { engine.secondary_queue.Signal(&engine.s2p_secondary, done_val) };
        engine.ring[r].cmd.fence_val = done_val;
        engine.record_pcie_bytes(pcie_bytes);
        engine.frames_processed = engine.frames_processed.wrapping_add(1);
        engine.refresh_atomic_stats(engine.frames_processed % 15 == 0);
    }
    0
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn vodka_mgpu_submit_fg(
    ring_idx: u32,
    primary_queue_raw: *mut c_void,
    p2s_val_in: u64,
    depth_cross_handle: u64,
    vectors_cross_handle: u64,
    swap_chain_raw: *mut c_void,
    has_ui: u32,
    width: u32,
    height: u32,
    dxgi_format: u32,
    sync_interval: u32,
    present_flags: u32,
    hdr_flags: u32,
    paper_white_nits: f32,
    sr_cb: Option<SrRecordCallback>,
    sr_ctx: *mut c_void,
    fg_cb: Option<FgRecordCallback>,
    fg_ctx: *mut c_void,
    overlay_cb: Option<OverlayRecordCallback>,
    overlay_ctx: *mut c_void,
    out_present_hr: *mut i32,
) -> i32 {
    let r = ring_idx as usize;
    if r >= RING_LEN {
        return -1;
    }
    let Some(fg_cb) = fg_cb else {
        set_last_error("submit_fg: null fg callback");
        return -2;
    };
    let Some(swap_chain) = (unsafe { IDXGISwapChain3::from_raw_borrowed(&swap_chain_raw) }) else {
        return -4;
    };

    let fg_rc: i32;
    let pcie_bytes: u64;
    {
        let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
        let Some(engine) = guard.as_mut() else {
            return -5;
        };

        let now = Instant::now();
        if let Some(prev) = engine.last_pass_at.replace(now) {
            let dt_ms = (now.duration_since(prev).as_secs_f32() * 1000.0).clamp(4.0, 200.0);
            engine.ema_interval_ms = engine.ema_interval_ms * 0.85 + dt_ms * 0.15;
        }

        let (Some(d_info), Some(v_info), Some(p_info)) = (
            resolve_input(engine, r, 0, depth_cross_handle),
            resolve_input(engine, r, 1, vectors_cross_handle),
            resolve_input(engine, r, 2, 0),
        ) else {
            set_last_error("submit_fg: missing depth/vectors/picture cross-adapter slots");
            return -6;
        };
        let ui_info = if has_ui != 0 {
            resolve_input(engine, r, 3, 0)
        } else {
            None
        };
        pcie_bytes = d_info.4 + v_info.4 + p_info.4 + ui_info.as_ref().map_or(0, |u| u.4);

        let (sec_depth_fmt, sec_depth_flags, sec_depth_fp, depth_on_copy_q) =
            sec_depth_copy_target(d_info.2, d_info.3, d_info.5);
        let sec_depth = match OffloadEngine::ensure_sec_tex(
            &engine.secondary_device,
            &mut engine.ring[r].sec_depth,
            d_info.0,
            d_info.1,
            sec_depth_fmt,
            sec_depth_flags,
        ) {
            Ok(t) => t,
            Err(e) => { set_last_error(e); return -7; }
        };
        let sec_vectors = match OffloadEngine::ensure_sec_tex(
            &engine.secondary_device,
            &mut engine.ring[r].sec_vectors,
            v_info.0,
            v_info.1,
            v_info.2,
            v_info.3,
        ) {
            Ok(t) => t,
            Err(e) => { set_last_error(e); return -8; }
        };
        let out_w = if width > 0 { width } else { p_info.0 };
        let out_h = if height > 0 { height } else { p_info.1 };
        let sec_kept = match OffloadEngine::ensure_sec_tex(
            &engine.secondary_device,
            &mut engine.ring[r].sec_kept,
            p_info.0,
            p_info.1,
            p_info.2,
            0,
        ) {
            Ok(t) => t,
            Err(e) => { set_last_error(e); return -9; }
        };
        let sec_ui = if let Some(ref u) = ui_info {
            match OffloadEngine::ensure_sec_tex(
                &engine.secondary_device,
                &mut engine.ring[r].sec_ui,
                u.0,
                u.1,
                u.2,
                0,
            ) {
                Ok(t) => {
                    engine.ring[r].has_ui = true;
                    Some((t, u.2))
                }
                Err(e) => { set_last_error(e); return -11; }
            }
        } else {
            engine.ring[r].has_ui = false;
            None
        };

        let p2s_val = match ensure_p2s_val(engine, primary_queue_raw, p2s_val_in) {
            Ok(v) => v,
            Err(e) => {
                set_last_error(e);
                return -12;
            }
        };

        let mut dma_copies = Vec::with_capacity(4);
        if depth_on_copy_q {
            dma_copies.push((&sec_depth, &d_info.6, sec_depth_fp));
        }
        dma_copies.push((&sec_vectors, &v_info.6, v_info.5));
        dma_copies.push((&sec_kept, &p_info.6, p_info.5));
        if let (Some((ui_res, _)), Some(u)) = (sec_ui.as_ref(), ui_info.as_ref()) {
            dma_copies.push((ui_res, &u.6, u.5));
        }
        if let Err(e) = run_secondary_dma_copies(engine, r, p2s_val, &dma_copies) {
            set_last_error(e);
            return -13;
        }

        let list = engine.ring[r].cmd.list.clone();
        if let Err(e) = unsafe { engine.ring[r].cmd.allocator.Reset() } {
            set_last_error(format!("allocator Reset: {e}"));
            return -14;
        }
        if let Err(e) = unsafe { list.Reset(&engine.ring[r].cmd.allocator, None) } {
            set_last_error(format!("list Reset: {e}"));
            return -15;
        }
        if !depth_on_copy_q {
            record_direct_depth_copy(&list, &sec_depth, &d_info.6, sec_depth_fp);
        }

        let q_start = (r * 2) as u32;
        let q_end = q_start + 1;
        if let Some(qh) = engine.query_heap.as_ref() {
            unsafe { list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, q_start) };
        }

        // Output Super Resolution (FSR 3.1.6 temporal SR or FSR 1.0 EASU + RCAS) before FSR Frame Generation.
        let (scene_out, scene_fmt, _) = match engine.prepare_scene_for_output(
            &list,
            r,
            &sec_kept,
            p_info.0,
            p_info.1,
            p_info.2,
            out_w,
            out_h,
            hdr_flags,
            true,
            Some((
                &sec_depth,
                d_info.0,
                d_info.1,
                sec_depth_fmt,
                &sec_vectors,
                v_info.0,
                v_info.1,
                v_info.2,
            )),
            sr_cb,
            sr_ctx,
        ) {
            Ok(v) => v,
            Err(e) => {
                set_last_error(e);
                let _ = unsafe { list.Close() };
                return -10;
            }
        };
        engine.ring[r].sec_kept_out = Some((scene_out.clone(), scene_fmt));

        let sec_gen = match OffloadEngine::ensure_sec_tex(
            &engine.secondary_device,
            &mut engine.ring[r].sec_generated,
            out_w,
            out_h,
            scene_fmt,
            1,
        ) {
            Ok(t) => t,
            Err(e) => {
                set_last_error(e);
                let _ = unsafe { list.Close() };
                return -10;
            }
        };

        // Prepare inputs for FSR Frame Generation (all textures decayed to COMMON after COPY queue;
        // `scene_out` is already in NON_PIXEL_SHADER_RESOURCE).
        record_barrier(&list, &sec_depth, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        record_barrier(&list, &sec_vectors, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        record_barrier(&list, &sec_gen, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);

        fg_rc = unsafe {
            fg_cb(
                list.as_raw(),
                sec_depth.as_raw(),
                sec_vectors.as_raw(),
                scene_out.as_raw(),
                sec_gen.as_raw(),
                fg_ctx,
            )
        };

        // Depth and vectors return to COMMON.
        record_barrier(&list, &sec_depth, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COMMON);
        record_barrier(&list, &sec_vectors, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COMMON);

        let back_fmt = DXGI_FORMAT(dxgi_format as i32);
        let ui_arg = sec_ui
            .as_ref()
            .map(|(res, fmt)| (res, D3D12_RESOURCE_STATE_COMMON, *fmt));

        let comp_res = if fg_rc == 0 {
            // Keep `scene_out` in COMMON for the pacer thread; present `sec_gen` now!
            record_barrier(&list, &scene_out, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COMMON);
            let (present_scene, present_fmt, present_state) = engine
                .maybe_apply_frame_warp(
                    &list,
                    Some(r),
                    &sec_gen,
                    D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                    D3D12_RESOURCE_STATE_COMMON,
                    scene_fmt,
                    None,
                    out_w,
                    out_h,
                )
                .unwrap_or((sec_gen, scene_fmt, D3D12_RESOURCE_STATE_UNORDERED_ACCESS));
            engine.composite_and_present(
                &list,
                swap_chain,
                &present_scene,
                present_state,
                present_fmt,
                ui_arg,
                out_w,
                out_h,
                back_fmt,
                hdr_flags,
                paper_white_nits,
                overlay_cb,
                overlay_ctx,
            )
        } else {
            // Fallback: present `scene_out` directly.
            record_barrier(&list, &sec_gen, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COMMON);
            let fw_depth = Some((&sec_depth, D3D12_RESOURCE_STATE_COMMON, sec_depth_fmt, d_info.0, d_info.1));
            let (present_scene, present_fmt, present_state) = engine
                .maybe_apply_frame_warp(
                    &list,
                    Some(r),
                    &scene_out,
                    D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                    D3D12_RESOURCE_STATE_COMMON,
                    scene_fmt,
                    fw_depth,
                    out_w,
                    out_h,
                )
                .unwrap_or((scene_out, scene_fmt, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE));
            engine.composite_and_present(
                &list,
                swap_chain,
                &present_scene,
                present_state,
                present_fmt,
                ui_arg,
                out_w,
                out_h,
                back_fmt,
                hdr_flags,
                paper_white_nits,
                overlay_cb,
                overlay_ctx,
            )
        };
        if let Err(e) = comp_res {
            set_last_error(e);
            let _ = unsafe { list.Close() };
            return -16;
        }

        if let (Some(qh), Some(rb)) = (engine.query_heap.as_ref(), engine.query_readback.as_ref()) {
            unsafe {
                list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, q_end);
                list.ResolveQueryData(
                    qh,
                    D3D12_QUERY_TYPE_TIMESTAMP,
                    q_start,
                    2,
                    rb,
                    u64::from(q_start) * std::mem::size_of::<u64>() as u64,
                );
            }
        }

        if let Err(e) = unsafe { list.Close() } {
            set_last_error(format!("list Close: {e}"));
            return -17;
        }
        let cmd_list: ID3D12CommandList = list.into();
        unsafe { engine.secondary_queue.ExecuteCommandLists(&[Some(cmd_list)]) };
        engine.last_kept_ring = r;
        // Unlock `ENGINE` before `Present()` so pacer / GPU 1 never stall on our mutex.
    }

    let hr = unsafe { swap_chain.Present(sync_interval, DXGI_PRESENT(present_flags)) };
    if !out_present_hr.is_null() {
        unsafe { *out_present_hr = hr.0 };
    }

    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(engine) = guard.as_mut() {
        engine.fence_value += 1;
        let done_val = engine.fence_value;
        let _ = unsafe { engine.secondary_queue.Signal(&engine.s2p_secondary, done_val) };
        engine.ring[r].cmd.fence_val = done_val;
        engine.record_pcie_bytes(pcie_bytes);
        engine.frames_processed = engine.frames_processed.wrapping_add(1);
        engine.refresh_atomic_stats(engine.frames_processed % 15 == 0);
    }
    fg_rc
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn vodka_mgpu_present_kept(
    swap_chain_raw: *mut c_void,
    width: u32,
    height: u32,
    dxgi_format: u32,
    sync_interval: u32,
    present_flags: u32,
    hdr_flags: u32,
    paper_white_nits: f32,
    overlay_cb: Option<OverlayRecordCallback>,
    overlay_ctx: *mut c_void,
    out_present_hr: *mut i32,
) -> i32 {
    let Some(swap_chain) = (unsafe { IDXGISwapChain3::from_raw_borrowed(&swap_chain_raw) }) else {
        return -1;
    };

    let p_idx: usize;
    let kr: usize;
    {
        let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
        let Some(engine) = guard.as_mut() else {
            return -2;
        };
        kr = engine.last_kept_ring.min(RING_LEN - 1);
        let Some((kept_res, kept_fmt)) = engine.ring[kr]
            .sec_kept_out
            .as_ref()
            .cloned()
            .or_else(|| engine.ring[kr].sec_kept.as_ref().map(|k| (k.resource.clone(), k.format)))
        else {
            return -3;
        };
        let ui_res = if engine.ring[kr].has_ui {
            engine.ring[kr].sec_ui.as_ref().map(|u| (u.resource.clone(), u.format))
        } else {
            None
        };

        p_idx = engine.present_cursor;
        engine.present_cursor = (engine.present_cursor + 1) % RING_LEN;
        let prev = engine.present_ring[p_idx].fence_val;
        if prev != 0 && engine.wait_fence_value(prev).is_err() {
            return -4;
        }

        let list = engine.present_ring[p_idx].list.clone();
        if unsafe { engine.present_ring[p_idx].allocator.Reset() }.is_err() {
            return -5;
        }
        if unsafe { list.Reset(&engine.present_ring[p_idx].allocator, None) }.is_err() {
            return -6;
        }

        let back_fmt = DXGI_FORMAT(dxgi_format as i32);
        let depth_res = engine.ring[kr]
            .sec_depth
            .as_ref()
            .map(|d| (d.resource.clone(), d.format, d.width, d.height));
        let fw_depth = depth_res
            .as_ref()
            .map(|(r, f, w, h)| (r, D3D12_RESOURCE_STATE_COMMON, *f, *w, *h));
        let (present_scene, present_fmt, present_state) = engine
            .maybe_apply_frame_warp(
                &list,
                None,
                &kept_res,
                D3D12_RESOURCE_STATE_COMMON,
                D3D12_RESOURCE_STATE_COMMON,
                kept_fmt,
                fw_depth,
                width,
                height,
            )
            .unwrap_or((kept_res, kept_fmt, D3D12_RESOURCE_STATE_COMMON));
        let ui_arg = ui_res
            .as_ref()
            .map(|(r, f)| (r, D3D12_RESOURCE_STATE_COMMON, *f));
        if let Err(e) = engine.composite_and_present(
            &list,
            swap_chain,
            &present_scene,
            present_state,
            present_fmt,
            ui_arg,
            width,
            height,
            back_fmt,
            hdr_flags,
            paper_white_nits,
            overlay_cb,
            overlay_ctx,
        ) {
            set_last_error(e);
            let _ = unsafe { list.Close() };
            return -7;
        }
        if unsafe { list.Close() }.is_err() {
            return -8;
        }
        let cmd_list: ID3D12CommandList = list.into();
        unsafe { engine.secondary_queue.ExecuteCommandLists(&[Some(cmd_list)]) };
        // Unlock `ENGINE` before `Present()`.
    }

    let hr = unsafe { swap_chain.Present(sync_interval, DXGI_PRESENT(present_flags)) };
    if !out_present_hr.is_null() {
        unsafe { *out_present_hr = hr.0 };
    }

    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(engine) = guard.as_mut() {
        engine.fence_value += 1;
        let done_val = engine.fence_value;
        let _ = unsafe { engine.secondary_queue.Signal(&engine.s2p_secondary, done_val) };
        engine.present_ring[p_idx].fence_val = done_val;
        // Ensure `begin_frame()` on `ring[kr]` waits until `present_kept` finishes reading
        // `sec_kept_out` and `sec_ui` on GPU 2 before GPU 1 can overwrite `ring[kr]`.
        engine.ring[kr].cmd.fence_val = engine.ring[kr].cmd.fence_val.max(done_val);
    }
    0
}

#[unsafe(no_mangle)]
#[allow(clippy::too_many_arguments)]
pub unsafe extern "C" fn vodka_mgpu_submit_xess(
    ring_idx: u32,
    primary_queue_raw: *mut c_void,
    p2s_val_in: u64,
    depth_cross_handle: u64,
    vectors_cross_handle: u64,
    swap_chain_raw: *mut c_void,
    has_fg_inputs: u32,
    has_ui: u32,
    width: u32,
    height: u32,
    dxgi_format: u32,
    sync_interval: u32,
    present_flags: u32,
    hdr_flags: u32,
    paper_white_nits: f32,
    sr_cb: Option<SrRecordCallback>,
    sr_ctx: *mut c_void,
    xess_tag_cb: Option<XessTagCallback>,
    xess_pre_present_cb: Option<XessPrePresentCallback>,
    xess_ctx: *mut c_void,
    overlay_cb: Option<OverlayRecordCallback>,
    overlay_ctx: *mut c_void,
    out_present_hr: *mut i32,
) -> i32 {
    let r = ring_idx as usize;
    if r >= RING_LEN {
        return -1;
    }
    let Some(tag_cb) = xess_tag_cb else {
        set_last_error("submit_xess: null tag callback");
        return -2;
    };
    let Some(swap_chain) = (unsafe { IDXGISwapChain3::from_raw_borrowed(&swap_chain_raw) }) else {
        return -4;
    };

    let q_start = (r * 2) as u32;
    let q_end = q_start + 1;
    let pcie_bytes: u64;
    let had_query_start: bool;

    {
        let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
        let Some(engine) = guard.as_mut() else {
            return -5;
        };

        let now = Instant::now();
        if let Some(prev) = engine.last_pass_at.replace(now) {
            let dt_ms = (now.duration_since(prev).as_secs_f32() * 1000.0).clamp(4.0, 200.0);
            engine.ema_interval_ms = engine.ema_interval_ms * 0.85 + dt_ms * 0.15;
        }

        let Some(p_info) = resolve_input(engine, r, 2, 0) else {
            set_last_error("submit_xess: missing picture cross-adapter slot 2");
            return -6;
        };
        let (d_info, v_info) = if has_fg_inputs != 0 {
            (
                resolve_input(engine, r, 0, depth_cross_handle),
                resolve_input(engine, r, 1, vectors_cross_handle),
            )
        } else {
            (None, None)
        };
        let ui_info = if has_ui != 0 {
            resolve_input(engine, r, 3, 0)
        } else {
            None
        };
        pcie_bytes = d_info.as_ref().map_or(0, |d| d.4)
            + v_info.as_ref().map_or(0, |v| v.4)
            + p_info.4
            + ui_info.as_ref().map_or(0, |u| u.4);

        let mut depth_direct_copy = None;
        let (sec_depth_info, sec_depth_fmt) = if let Some(ref di) = d_info {
            let (d_fmt, d_flags, d_fp, on_copy_q) = sec_depth_copy_target(di.2, di.3, di.5);
            match OffloadEngine::ensure_sec_tex(
                &engine.secondary_device,
                &mut engine.ring[r].sec_depth,
                di.0,
                di.1,
                d_fmt,
                d_flags,
            ) {
                Ok(t) => {
                    if !on_copy_q {
                        depth_direct_copy = Some((t.clone(), di.6.clone(), d_fp));
                    }
                    (Some((t, d_fp, on_copy_q)), d_fmt)
                }
                Err(e) => { set_last_error(e); return -7; }
            }
        } else {
            (None, DXGI_FORMAT(0))
        };
        let sec_vectors_opt = if let Some(ref vi) = v_info {
            match OffloadEngine::ensure_sec_tex(
                &engine.secondary_device,
                &mut engine.ring[r].sec_vectors,
                vi.0,
                vi.1,
                vi.2,
                vi.3,
            ) {
                Ok(t) => Some(t),
                Err(e) => { set_last_error(e); return -8; }
            }
        } else {
            None
        };
        let sec_kept = match OffloadEngine::ensure_sec_tex(
            &engine.secondary_device,
            &mut engine.ring[r].sec_kept,
            p_info.0,
            p_info.1,
            p_info.2,
            0,
        ) {
            Ok(t) => t,
            Err(e) => { set_last_error(e); return -9; }
        };
        let sec_ui = if let Some(ref u) = ui_info {
            match OffloadEngine::ensure_sec_tex(
                &engine.secondary_device,
                &mut engine.ring[r].sec_ui,
                u.0,
                u.1,
                u.2,
                0,
            ) {
                Ok(t) => {
                    engine.ring[r].has_ui = true;
                    Some((t, u.2))
                }
                Err(e) => { set_last_error(e); return -10; }
            }
        } else {
            engine.ring[r].has_ui = false;
            None
        };

        let p2s_val = match ensure_p2s_val(engine, primary_queue_raw, p2s_val_in) {
            Ok(v) => v,
            Err(e) => {
                set_last_error(e);
                return -11;
            }
        };

        // Run all cross-adapter -> GPU 2 local VRAM copies on GPU 2's dedicated COPY DMA engine.
        let mut dma_copies = Vec::with_capacity(4);
        if let (Some((sd, d_fp, true)), Some(di)) = (sec_depth_info.as_ref(), d_info.as_ref()) {
            dma_copies.push((sd, &di.6, *d_fp));
        }
        if let (Some(sv), Some(vi)) = (sec_vectors_opt.as_ref(), v_info.as_ref()) {
            dma_copies.push((sv, &vi.6, vi.5));
        }
        dma_copies.push((&sec_kept, &p_info.6, p_info.5));
        if let (Some((ui_res, _)), Some(u)) = (sec_ui.as_ref(), ui_info.as_ref()) {
            dma_copies.push((ui_res, &u.6, u.5));
        }
        if let Err(e) = run_secondary_dma_copies(engine, r, p2s_val, &dma_copies) {
            set_last_error(e);
            return -12;
        }

        let list = engine.ring[r].cmd.list.clone();
        if let Err(e) = unsafe { engine.ring[r].cmd.allocator.Reset() } {
            set_last_error(format!("allocator Reset: {e}"));
            return -13;
        }
        if let Err(e) = unsafe { list.Reset(&engine.ring[r].cmd.allocator, None) } {
            set_last_error(format!("list Reset: {e}"));
            return -14;
        }
        if let Some((ref sd, ref src_buf, fp)) = depth_direct_copy {
            record_direct_depth_copy(&list, sd, src_buf, fp);
        }
        let sec_depth_opt = sec_depth_info.map(|(t, _, _)| t);

        had_query_start = engine.query_heap.is_some() && engine.query_readback.is_some();
        if let Some(qh) = engine.query_heap.as_ref() {
            unsafe { list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, q_start) };
        }

        let out_w = if width > 0 { width } else { p_info.0 };
        let out_h = if height > 0 { height } else { p_info.1 };

        // Output Super Resolution (XeSS 2.0 temporal SR or FSR 1.0 EASU + RCAS) BEFORE XeSS-FG tagging
        // so `RES_HUDLESS_COLOR` matches the swap chain resolution (`out_w x out_h`).
        let sr_inputs = match (
            sec_depth_opt.as_ref(),
            d_info.as_ref(),
            sec_vectors_opt.as_ref(),
            v_info.as_ref(),
        ) {
            (Some(sd), Some(di), Some(sv), Some(vi)) => {
                Some((sd, di.0, di.1, sec_depth_fmt, sv, vi.0, vi.1, vi.2))
            }
            _ => None,
        };
        let (scene_out, scene_fmt, _) = match engine.prepare_scene_for_output(
            &list,
            r,
            &sec_kept,
            p_info.0,
            p_info.1,
            p_info.2,
            out_w,
            out_h,
            hdr_flags,
            true,
            sr_inputs,
            sr_cb,
            sr_ctx,
        ) {
            Ok(v) => v,
            Err(e) => {
                set_last_error(e);
                let _ = unsafe { list.Close() };
                return -15;
            }
        };
        engine.ring[r].sec_kept_out = Some((scene_out.clone(), scene_fmt));

        // Optional GPU 2 Async Frame Warp on the HUDless 3D scene BEFORE XeSS-FG tagging and
        // compositing so RES_HUDLESS_COLOR and the backbuffer match 1:1 (zero UI ghosting).
        let fw_depth = match (sec_depth_opt.as_ref(), d_info.as_ref()) {
            (Some(sd), Some(di)) => Some((sd, D3D12_RESOURCE_STATE_COMMON, sec_depth_fmt, di.0, di.1)),
            _ => None,
        };
        let (present_scene, present_fmt, present_state) = engine
            .maybe_apply_frame_warp(
                &list,
                Some(r),
                &scene_out,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
                D3D12_RESOURCE_STATE_COMMON,
                scene_fmt,
                fw_depth,
                out_w,
                out_h,
            )
            .unwrap_or((
                scene_out,
                scene_fmt,
                D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE,
            ));

        // All copied textures decayed back to COMMON after `secondary_copy_queue`;
        // `present_scene` is in NON_PIXEL_SHADER_RESOURCE.
        if let Some(sd) = sec_depth_opt.as_ref() {
            record_barrier(&list, sd, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        }
        if let Some(sv) = sec_vectors_opt.as_ref() {
            record_barrier(&list, sv, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE);
        }

        // Always invoke `tag_cb` (with null depth/vectors when `has_fg_inputs == 0`) so XeLL
        // simulation/submit markers stay ordered and XeSS-FG is cleanly paused during menus.
        let (sd_raw, sv_raw) = match (sec_depth_opt.as_ref(), sec_vectors_opt.as_ref()) {
            (Some(sd), Some(sv)) => (sd.as_raw(), sv.as_raw()),
            _ => (ptr::null_mut(), ptr::null_mut()),
        };
        let _ = unsafe {
            tag_cb(
                list.as_raw(),
                sd_raw,
                sv_raw,
                present_scene.as_raw(),
                present_state.0,
                out_w,
                out_h,
                xess_ctx,
            )
        };

        if let Some(sd) = sec_depth_opt.as_ref() {
            record_barrier(&list, sd, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COMMON);
        }
        if let Some(sv) = sec_vectors_opt.as_ref() {
            record_barrier(&list, sv, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COMMON);
        }

        let back_fmt = DXGI_FORMAT(dxgi_format as i32);
        let ui_arg = sec_ui
            .as_ref()
            .map(|(res, fmt)| (res, D3D12_RESOURCE_STATE_COMMON, *fmt));

        if let Err(e) = engine.composite_and_present(
            &list,
            swap_chain,
            &present_scene,
            present_state,
            present_fmt,
            ui_arg,
            out_w,
            out_h,
            back_fmt,
            hdr_flags,
            paper_white_nits,
            overlay_cb,
            overlay_ctx,
        ) {
            set_last_error(e);
            let _ = unsafe { list.Close() };
            return -15;
        }

        if let Err(e) = unsafe { list.Close() } {
            set_last_error(format!("list Close: {e}"));
            return -16;
        }
        let cmd_list: ID3D12CommandList = list.into();
        unsafe { engine.secondary_queue.ExecuteCommandLists(&[Some(cmd_list)]) };
        // Unlock `ENGINE` BEFORE `xess_pre_present_cb` + `swap_chain.Present()` so GPU 1
        // can call `begin_frame`, `alloc_cross_slot`, and `signal_primary` concurrently!
    }

    // Notify XeSS-FG (`xefgSwapChainSetPresentId` + XeLL `RENDERSUBMIT_END`/`PRESENT_START`)
    // strictly AFTER tagging + ExecuteCommandLists and BEFORE `swap_chain.Present`.
    if let Some(pre_cb) = xess_pre_present_cb {
        unsafe { pre_cb(xess_ctx) };
    }

    let hr = unsafe { swap_chain.Present(sync_interval, DXGI_PRESENT(present_flags)) };
    if !out_present_hr.is_null() {
        unsafe { *out_present_hr = hr.0 };
    }

    // Re-lock briefly to emit the post-Present timestamp query (capturing XeSS-FG's internal
    // neural inference work submitted inside `swap_chain.Present()`) and signal `s2p_secondary`.
    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(engine) = guard.as_mut() {
        if had_query_start
            && let (Some(qh), Some(rb)) = (engine.query_heap.as_ref(), engine.query_readback.as_ref())
            && unsafe { engine.ring[r].post_cmd.allocator.Reset() }.is_ok()
        {
            let post_list = engine.ring[r].post_cmd.list.clone();
            if unsafe { post_list.Reset(&engine.ring[r].post_cmd.allocator, None) }.is_ok() {
                unsafe {
                    post_list.EndQuery(qh, D3D12_QUERY_TYPE_TIMESTAMP, q_end);
                    post_list.ResolveQueryData(
                        qh,
                        D3D12_QUERY_TYPE_TIMESTAMP,
                        q_start,
                        2,
                        rb,
                        u64::from(q_start) * std::mem::size_of::<u64>() as u64,
                    );
                }
                if unsafe { post_list.Close() }.is_ok() {
                    let post_cmd: ID3D12CommandList = post_list.into();
                    unsafe { engine.secondary_queue.ExecuteCommandLists(&[Some(post_cmd)]) };
                }
            }
        }

        engine.fence_value += 1;
        let done_val = engine.fence_value;
        let _ = unsafe { engine.secondary_queue.Signal(&engine.s2p_secondary, done_val) };
        engine.ring[r].cmd.fence_val = done_val;
        engine.record_pcie_bytes(pcie_bytes);
        engine.frames_processed = engine.frames_processed.wrapping_add(1);
        engine.refresh_atomic_stats(engine.frames_processed % 15 == 0);
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn vodka_mgpu_shutdown() {
    STAT_ACTIVE.store(0, Ordering::Release);
    ACTIVE_MODE.store(MODE_OFF, Ordering::Release);
    SEC_DEVICE_RAW.store(0, Ordering::Release);
    SEC_QUEUE_RAW.store(0, Ordering::Release);
    let mut guard = engine_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut engine) = guard.take() {
        let _ = engine.wait_secondary_idle();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Dxgi::Common::{
        DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R16G16B16A16_FLOAT,
    };

    #[test]
    fn parse_luid_validates_hex_pairs() {
        let parsed = parse_luid("00000000:0001a2b3").unwrap();
        assert_eq!(parsed.HighPart, 0);
        assert_eq!(parsed.LowPart, 0x0001_a2b3);
        assert!(parse_luid("same").is_none());
        assert!(parse_luid("zzzzzzzz:00000001").is_none());
        assert!(parse_luid("00000000").is_none());
    }

    #[test]
    fn sec_depth_copy_target_strips_dsv_flag_for_single_plane_depth() {
        let fp = D3D12_PLACED_SUBRESOURCE_FOOTPRINT::default();
        let (fmt, flags, out_fp, copy_q) = sec_depth_copy_target(DXGI_FORMAT_D32_FLOAT, 2, fp);
        assert_eq!(fmt, DXGI_FORMAT_R32_FLOAT);
        assert_eq!(flags, 0);
        assert_eq!(out_fp.Footprint.Format, DXGI_FORMAT_R32_FLOAT);
        assert!(copy_q);

        let (fmt2, flags2, _, copy_q2) = sec_depth_copy_target(DXGI_FORMAT_D24_UNORM_S8_UINT, 2, fp);
        assert_eq!(fmt2, DXGI_FORMAT_D24_UNORM_S8_UINT);
        assert_eq!(flags2, 2);
        assert!(!copy_q2);
    }

    #[test]
    fn format_helpers_and_ffi_null_guards_are_safe() {
        assert_eq!(uav_safe_format(DXGI_FORMAT_B8G8R8A8_UNORM), DXGI_FORMAT_R8G8B8A8_UNORM);
        assert_eq!(
            uav_safe_format(DXGI_FORMAT_R16G16B16A16_FLOAT),
            DXGI_FORMAT_R16G16B16A16_FLOAT
        );
        assert_eq!(depth_srv_format(DXGI_FORMAT_D32_FLOAT), Some(DXGI_FORMAT_R32_FLOAT));
        assert_eq!(mv_srv_format(DXGI_FORMAT_R16G16_FLOAT), Some(DXGI_FORMAT_R16G16_FLOAT));
        assert_eq!(vodka_mgpu_abi_version(), ABI_VERSION);
        unsafe {
            assert_eq!(
                vodka_mgpu_init(ptr::null_mut(), ptr::null(), MODE_FRAMEGEN_FSR, ptr::null_mut(), 0),
                -1
            );
            assert_eq!(vodka_mgpu_stats(ptr::null_mut()), -1);
            assert_eq!(vodka_mgpu_begin_frame(ptr::null_mut()), -1);
            assert_eq!(vodka_mgpu_acquire_ring_slot(99, 0, 1, 1, 0, 0, ptr::null_mut()), -1);
            assert_eq!(vodka_mgpu_alloc_cross_slot(1, 1, 0, 0, ptr::null_mut(), ptr::null_mut()), -1);
            assert_eq!(vodka_mgpu_last_error(ptr::null_mut(), 0), 0);
        }
    }
}
