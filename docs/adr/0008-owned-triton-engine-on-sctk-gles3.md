# 0008. Owned UI engine on SCTK and GLES3

Status: accepted, November 2026.

## Context

Earlier prototypes used `iced` (first tiny-skia, then wgpu with MSAA ×4). That carried two compounding costs:

- **Footprint:** the bar alone used ~100 MB (47 MB PSS + 54 MB GPU memory) under Vulkan with MSAA ×4. Each additional shell process (`triton-lock`, `triton-greeter`) paid the same baseline.
- **Framework friction:** iced's retained widget tree and redraw model fought the shell's motion and surface design. Spring-animated corner morphs, per-surface shadow gutters, exit animations on unmounting panels, and continuous 90–144 Hz motion all required working around iced rather than expressing them directly.

Two spikes compared alternatives (`t3/spike-custom-sdf-engine` vs `t3/spike-gpui-glass-bar`). An owned Wayland engine built on Smithay's Client Toolkit (SCTK 0.21), calloop, and a GLES3 SDF uber-quad renderer delivered razor-sharp fractional-scale smoothed corners, glass highlights, shadows, and sub-millisecond frames at a fraction of the memory footprint, with no framework impedance mismatch.

## Decision

- **`crates/triton-engine` is Triton's owned UI engine.** It combines:
  - Wayland / layer-shell via SCTK 0.21 and `calloop`.
  - Dynamic EGL + GLES3 SDF rendering via `glow`.
  - Flexbox/grid layout via Taffy.
  - Text shaping and rasterization via `cosmic-text` and `swash`.
  - Design tokens from `triton-design` (ADR-0006 still stands).
- **`unsafe` is quarantined to FFI.** It lives only in the engine's `platform/` (EGL, `wl_egl`), `gpu/` and GL texture uploads in `text/`. Each such module carries a scoped `#![allow(unsafe_code)]` with `// SAFETY:` comments. Everything else is safe Rust, and `triton-kit` and `triton` are `#![forbid(unsafe_code)]`.
- **First-class animation:**
  - An `Animator` registry keyed by `NodeKey` tracks animated values across frames.
  - `Presence` handles enter and exit transitions without dropping unmounting subtrees prematurely.
  - `layout_rect` interpolates layout changes cleanly.
  - Time is passed deterministically via `ctx.now`.
  - Frame pacing binds automatically to `wl_surface.frame` callbacks while animations are active and drops to 0% idle CPU once settled.
  - Springs, eased tweens, staggered delays, keyframes and clocks share one generic `Animator` API.
  - Global `reduce_motion` turns every transition into a 120 ms fade and stops loops.
- **Vector graphics without a second renderer:** Bézier paths rasterize on the CPU (`zeno`, already a `swash` dependency) into the shared R8 coverage atlas and are colored on the GPU, cached by geometry, scale and subpixel phase. Rotation is a GPU-side property of every instance rather than a general affine matrix, so SDF shapes, glyphs, masks and images keep analytic anti-aliasing at any angle. Gradients sample a small premultiplied ramp texture. This keeps "Quickshell-plus" visuals (draw-on rings, morphing icons, conic gauges, tilted cards) at one quad per primitive, with no tessellator and no MSAA.
- **Headless testing:** `HeadlessSession` (layout, paint, animation and input on a virtual clock) and `HeadlessRenderer` (real shaders to pixels/PNG on displayless EGL) verify engine behavior and widgets without a Wayland session.

## Consequences

- Full control over every shell-specific visual primitive: Figma smoothed corners (256×256 LUT), 9-lobe wave SDF/clip, translucent shadow cutouts, FBO layers, `EGL_BUFFER_AGE_KHR` partial damage, and niri `ext-background-effect-v1` blur regions.
- Triton owns its shared component library in `crates/triton-kit` (keeping `triton-engine` strictly shell-agnostic), while `triton-design` remains the single source of truth for colors, materials, shapes, typography, and motion (ADR-0006).
- Memory and startup overhead drop sharply compared to iced + wgpu + MSAA ×4, and no external UI framework upgrade cycle can break layer-shell or animation behavior.
