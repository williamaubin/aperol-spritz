# CaipiVodka MultiGPU v4.2.2 — Release Notes

This first CaipiVodka-branded release is **v4.2.2**, based on the existing MultiGPU v4.2.1 feature set. The patch increment is intentional so installs already reporting v4.2.1 can detect and receive the fork transition. It keeps the existing GPU rendering/offload pipeline and focuses on the fork identity, launcher presentation, and release/update ownership.

## Project rebrand

- New **CaipiVodka** launcher name, supplied logo, application icon, and favicon.
- Launcher default palette updated to Brazilian green and gold over deep navy, with cream text.
- Existing theme preset ID (`ember`) and Tauri application identifier (`app.skuza.vodka`) intentionally retained so saved theme preferences, user settings, and existing app data continue to resolve.
- The user-facing support link is now **GitHub CaipiVodka**, pointing to `https://github.com/williamaubin/caipi-vodka`.
- Fluxer and Ko-fi are removed from the visible launcher community/support area. The existing GPU troubleshooting and NVIDIA driver links are retained.

## CaipiVodka GitHub updater

- Release checks, version history, rollback selection, and asset downloads now use only `williamaubin/caipi-vodka` on GitHub.
- The old VODKA upstream and third-party mirror are no longer updater fallbacks.
- Existing HTTPS host validation, release asset-name validation, SHA-256 verification, ZIP path allowlist, size limits, and transactional installation are retained.
- Update payload continues to use the exact required asset names `vodka-win64.zip` and `SHA256SUMS.txt`.
- The ZIP contains `vodka.exe`, `vodka_mgpu_offload.dll`, and `CaipiVodka.exe`. The technical core/DLL filenames are intentionally unchanged to preserve compatibility.

## Build and release assets

Run `build-mgpu.ps1` on Windows to build the paired core and launcher with the same VODKA build stamp. It stages the normal test folder in `dist-mgpu-test` and creates:

- `dist-mgpu-test/vodka-win64.zip`
- `dist-mgpu-test/SHA256SUMS.txt`

Attach both files to the GitHub Release. Do not rename either asset.

## MultiGPU behavior

No intentional changes were made to the working D3D12/MultiGPU rendering pipeline, GPU 1 DMA copy queue, GPU 2 upscaling/frame generation/frame warp, frame pacing, or F9 telemetry logic. The build now packages the existing runtime DLL alongside the launcher/core for automatic updates.

## Known validation limitation

The project targets Windows/MSVC, D3D12, and Tauri. This environment does not include the Windows toolchain or Rust/pnpm build tools, so this source package has not been compiled here. Run the Windows build and tests before publishing the Release.
