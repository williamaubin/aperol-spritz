# CHANGES v4.2.2 — CaipiVodka rebrand

## Branding
- `launcher/src/assets/caipi-logo.png`, `caipi-icon.png` (new), `launcher/src-tauri/icons/{icon.ico,32x32.png,128x128.png,128x128@2x.png,icon.png}` regenerated from the CaipiVodka pack (the supplied icon is 64 px native; 128/256/512 are Lanczos upscales).
- `launcher/src/main.ts`: imports/alt texts, badge `v4.2.2`, "CaipiVodka Multi-GPU Active" callout, update-button tooltips.
- `launcher/src-tauri/src/config.rs`: `is_launcher_exe` also recognises `CaipiVodka.exe` / `caipi-vodka.exe` (old names kept).
- `crates/larp-gpu/src/host.rs`: presentation window title / class text `CaipiVodka(MultiGPU)` (string literals only).
- `crates/larp-gpu/src/mgpu_offload.rs`: log banner `CaipiVodka v4.2.2`.

## Palette (orange -> lime)
- `scripts/caipi-recolor.mjs`: hue-aware recolor (hex/rgb/hsl, orange hue 12-34 deg -> logo lime hue 83 deg; gold/amber warn & reds untouched), also patches `productName`/window title in `tauri.conf.json`. Idempotent, `--dry` supported.
- `crates/larp-gpu/src/overlay.rs`: default overlay accent `#87d011`; `overlay/perf.rs`: `Pool::Streamed` colour `#87d011`.

## Repo / scripts
- `build-mgpu.ps1`: outputs `CaipiVodka.exe` (falls back to the old exe name if present).
- `scripts/init-aperol-fork.ps1` -> `scripts/init-caipi-fork.ps1`; `scripts/sync-upstream.ps1` default branch `caipi-mgpu`; `FORK-WORKFLOW.md` updated.
- `scripts/caipi-release.ps1`: recolor + build + bins zip, and `-Publish` to rename branch/remote, commit, tag, push and create the GitHub release.
- `README.md`, `RELEASE-NOTES-v4.2.2.md`, `docs/caipi-logo*.png`.
