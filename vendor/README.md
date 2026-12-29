# Vendored GPUI

GPUI 0.3.0 from crates.io (Apache-2.0, by Zed Industries), patched in for
the root `Cargo.toml`'s `[patch.crates-io]`, with two changes: a **backdrop
blur**, so glass panels show what's behind them frosted, as CSS
`backdrop-filter: blur() saturate()` does; and a `list` scrolled to a negative
offset shows the items above in the same layout, so nothing jumps a frame
later.

| Crate | What changed |
| --- | --- |
| `gpui` | `Style::backdrop` and `Styled::backdrop_blur(blur, saturation)`; `Window::paint_backdrop`; a `Backdrop` primitive and `PrimitiveBatch::Backdrops` in the scene; `Shadow::cutout`, so an element's own drop shadows aren't drawn under it (`Window::paint_drop_shadows_cut`); in `elements/list.rs`, `layout_items` walks up from a negative offset |
| `gpui_renderer_wgpu` | Draws backdrops (Linux, FreeBSD): `backdrop.rs`, `shaders_blur.wgsl`, `shaders_backdrop.wgsl`; the shadow cutout in `shaders.wgsl` |
| `gpui_platform_apple` | Backdrop batches skipped: Metal doesn't blur yet |
| `gpui_renderer_d3d11` | Backdrop batches skipped: Direct3D doesn't blur yet; `Shadow` in `shaders.hlsl` given the new field so records line up |

`backdrop.patch` is every change against the crates.io sources, except
`gpui/Cargo.toml`, whose `[[example]]` entries were removed along with the
`examples/` folder (5 MB nobody builds here).

## How the blur is drawn

The scene places a backdrop after everything within three blur radii of it
(`Primitive::clipped_bounds`), in its own part of a layer as native views
are, so all it should show is drawn first. The wgpu renderer then, at each
batch of backdrops:

1. ends the render pass and copies the frame (the surface asks for
   `COPY_SRC` where the platform offers it; without it, nothing is blurred),
2. blurs the copy with the dual Kawase filter, down a chain of half-size
   textures and back up to half the frame's size, more steps for a wider blur,
3. starts the pass again and draws each backdrop from that, saturated, within
   its rounded corners.

A frame with backdrops skips the opaque-quad pass (`FLAG_NO_OPAQUE_PASS`),
since it draws opaque rectangles ahead of their place in the order, where
they would end up in the blur.

## Upgrading GPUI

Copy the new crates.io sources of these four crates over these folders
(leaving out `examples/`, and the `[[example]]` entries from
`gpui/Cargo.toml`), then apply `backdrop.patch` with `patch -p1` from here and
resolve what no longer applies. The other GPUI crates come from crates.io
unchanged; all of them must stay on the same version.

## Not done yet

- Metal (macOS) and Direct3D 11 (Windows): backdrops aren't drawn, and drop
  shadows ignore `cutout`. `memoire-gpui` gives glass a solid tint there
  (`ui::BACKDROP_BLUR`). The Metal and HLSL edits haven't been compiled: this
  was written on Linux.
- WebGL (texture instance data): backdrops aren't drawn.

# Vendored epub-builder

epub-builder 0.8.3 from crates.io (MPL-2.0, by Lizzie Crowdagger and
contributors), moved from `zip` 6, which has published security holes, to
`zip` 9: the version in `Cargo.toml` and a `?` in `zip_library.rs`. Its
`[[example]]` entries went with the `examples/` folder. No release or branch upstream had moved on
from 6 in December 2026. Once one has, delete this folder and its line in
`[patch.crates-io]`.
