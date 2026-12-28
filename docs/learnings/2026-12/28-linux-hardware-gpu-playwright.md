# 2026-12-28: Auto-enable hardware Vulkan/WebGPU in Linux Playwright when `/dev/dri/renderD128` is present

## Finding

On headless Linux with a hardware DRM render node (`/dev/dri/renderD128`) and the hardware Vulkan ICD pinned (`VK_DRIVER_FILES`), plain headless Chromium already gets hardware WebGL2, but does **not** expose a hardware WebGPU adapter (`navigator.gpu.requestAdapter()` returns `null`) without explicit ANGLE/Vulkan + WebGPU launch flags. Meanwhile, `app/e2e-hosted/mapSurface.spec.ts`, `app/e2e-hosted/rustmap.spec.ts`, and `tools/perf/rustmap-frames.cjs` gated WebGPU launch flags strictly on macOS (`darwin` / `--use-angle=metal`).

**Important 2D canvas caveat:** Passing `--use-gl=angle --use-angle=vulkan --enable-features=Vulkan` also changes 2D canvas rasterization/anti-aliasing pixels relative to software 2D drawing. Pixel-sensitive art and golden-reference scripts (`tools/art/launch-chromium.mjs` used by `distinctness.py --check`, and `tools/render-golden/web-*.cjs`) **must not** switch to hardware ANGLE/Vulkan flags, or they produce false distinctness failures and driver-dependent golden dumps.

## Fix

Added a shared detector (`app/e2e/chromiumGpu.ts`) and wired it into `app/playwright.config.ts`, `app/e2e-hosted/playwright.config.ts`, `app/e2e-hosted/mapSurface.spec.ts`, `app/e2e-hosted/rustmap.spec.ts`, and `tools/perf/rustmap-frames.cjs` (leaving `tools/art/launch-chromium.mjs` and `tools/render-golden/web-*.cjs` untouched):
- On Linux hosts where `/dev/dri/renderD128` is readable and writable (and `LEGATUM_SOFTWARE !== '1'`), Chromium launches with `--use-gl=angle --use-angle=vulkan --enable-features=Vulkan --enable-unsafe-webgpu --ignore-gpu-blocklist --disable-software-rasterizer`.
- `LEGATUM_SOFTWARE=1` consistently opts out across all configs and specs (taking precedence over `LEGATUM_WEBGPU=1`).
- On headless Linux CI runners without `/dev/dri/renderD128`, behavior is unchanged (zero CI impact).
- Verified on Linux with Intel UHD Graphics 770 (Mesa Vulkan 1.4): Playwright gets hardware WebGPU (`gen-12lp`) + WebGL2 (`ANGLE Vulkan`), renders 60 full 1440×900 shader frames in ~174 ms (~345 FPS), and passes `mapSurface` (37 passed, 2 skipped).
