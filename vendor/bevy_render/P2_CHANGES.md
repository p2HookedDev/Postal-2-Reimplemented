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

## Camera and pipeline changes on 2026-12-21

- In `src/view/mod.rs` preserve the chosen clear color for an explicit offscreen target using skipped output. The scaled world view uses the zone fog clear color. See ADR 0215.
- In `src/render_resource/pipeline_cache.rs` an `async-lock` mutex admits one compiler job to the shader cache at a time. Waiting compiler jobs yield to other async work. Shader edits retain the existing synchronous mutex. Release the module guards before looking up the pipeline layout. The driver call still happens outside all three locks. Reuse the processing vector and waiting set across queue polls. Keep the dependency in both manifests.
- The same cache and `src/render_resource/pipeline_specializer.rs` propagate the request location. The cache counts only the failed `SetItemPipeline` lookups in `src/render_phase/mod.rs`. Successful lookups do no extra atomic work. See ADR 0218.

When updating Bevy, reapply the changes above and renumber the older entries.

