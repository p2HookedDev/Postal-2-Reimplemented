# Changes to bevy_render 0.20.0

Plain copy of the crates.io `bevy_render-0.20.0` source (licenses kept), patched in through the root
`Cargo.toml` `[patch.crates-io]`. Upstream builds every pipeline with `cache: None`; this copy lets the
game hand it a Vulkan driver pipeline cache (`wgpu::PipelineCache`) that `p2-render` loads from and saves to disk,
so later runs build pipelines faster.

All changes are in `src/render_resource/pipeline_cache.rs` (line numbers in this copy):

| Lines | Change | Why |
|---|---|---|
| 233 | field `driver_cache: Option<wgpu::PipelineCache>` on `PipelineCache` | holds the driver cache |
| 237-241 | `pub fn set_driver_cache` | the game installs the cache at render startup |
| 293 | `driver_cache: None` in `PipelineCache::new` | no cache until one is set |
| 549, 672, 735 | `let driver_cache = self.driver_cache.clone();` in `start_create_render_pipeline`, `start_create_compute_pipeline`, `start_create_mesh_pipeline` | moved into the async compile task |
| 655, 718, 857 | `cache: None` became `cache: driver_cache.as_ref()` | render, compute and mesh pipeline descriptors use the cache |

Upstream also uploads every multidraw batch set's three bin buffers every frame, changed or not. This copy uploads
them only after a change (2026-11-29; the bin unpacking and uniform allocation shaders bind them read-only):

| File, lines | Change | Why |
|---|---|---|
| `src/render_phase/mod.rs` 248, 269 | field `dirty: bool` on `RenderMultidrawableBatchSetGpuBuffers`, `true` in `new` | a new set uploads once |
| `src/render_phase/mod.rs` 282, 345, 668, 707 | `dirty = true` in `insert`, `remove`, `allocate_bin_metadata`, `remove_bin_if_empty` | the only writers of the three buffers |
| `src/batching/gpu_preprocessing.rs` 2960-2974 | the three `write_buffer` calls inside `if dirty`, then `dirty = false`; the fan buffer is still sized every frame | skips 36-45 uploads a frame on calm frames |

A system that recorded into an encoder of its own had to swap it into `RenderContext::command_encoder()`, which first
makes a fresh encoder only to drop it. This copy can queue an unfinished encoder directly (2026-12-05):

| File, lines | Change | Why |
|---|---|---|
| `src/renderer/render_context.rs` 291-299 | `pub fn push_encoder` on `RenderContext`: flushes the current encoder, then queues the given one as `PendingCommandBuffer::Encoder` | same queue place as the swap, no throwaway encoder; still finished in parallel |

A draw whose pipeline is still compiling is skipped for that frame, so a new object appears late. This copy can wait
instead (2026-12-16; the game calls it only once a map is shown, after its loading hold):

| File, lines | Change | Why |
|---|---|---|
| `src/render_resource/pipeline_cache.rs` 408-421 | `pub fn finish_compiling`: `process_queue`, then `block_on` every waiting pipeline still `Creating` | a stall instead of an object missing for frames |

To update Bevy: copy the new release over this folder, reapply the rows above, renumber them.

