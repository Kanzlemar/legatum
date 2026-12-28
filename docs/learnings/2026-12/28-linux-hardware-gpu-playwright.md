# 2026-12-28: Auto-enable hardware Vulkan/WebGPU in Linux Playwright when `/dev/dri/renderD128` is present

## Finding

Headless Chromium on Linux (with no display server) does not expose a hardware WebGL2 or WebGPU adapter by default even when a hardware DRM render node (`/dev/dri/renderD128`) and Mesa Vulkan ICD are active: plain `--headless=new` returns no WebGPU adapter (`navigator.gpu.requestAdapter() == null`), and several Legatum test/tooling entry points (`app/e2e-hosted/mapSurface.spec.ts`, `app/e2e-hosted/rustmap.spec.ts`, `tools/perf/rustmap-frames.cjs`, `tools/render-golden/web-*.cjs`) either gated GPU tests on `darwin` / `--use-angle=metal` or hardcoded SwiftShader software flags.

## Fix

Added a small shared detector (`app/e2e/chromiumGpu.ts`) and wired it into `app/playwright.config.ts`, `app/e2e-hosted/playwright.config.ts`, `app/e2e-hosted/mapSurface.spec.ts`, `app/e2e-hosted/rustmap.spec.ts`, `tools/art/launch-chromium.mjs`, `tools/perf/rustmap-frames.cjs`, and `tools/render-golden/web-*.cjs`:
- On Linux hosts where `/dev/dri/renderD128` is readable and writable (and `LEGATUM_SOFTWARE !== '1'`), Chromium launches with `--use-gl=angle --use-angle=vulkan --enable-features=Vulkan --enable-unsafe-webgpu --ignore-gpu-blocklist --disable-software-rasterizer`.
- On headless Linux CI runners without `/dev/dri/renderD128`, behavior is unchanged (zero CI impact).
- Verified on Linux with Intel UHD Graphics 770 (Mesa Vulkan 1.4): both Playwright's default headless shell and `channel: "chromium"` obtain a hardware WebGPU (`gen-12lp`) + WebGL2 (`ANGLE Vulkan`) adapter and render 60 full 1440×900 shader frames in ~174 ms (~345 FPS).
