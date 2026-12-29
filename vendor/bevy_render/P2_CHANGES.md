# Changes to bevy_render 0.20.0

Plain copy of the crates.io `bevy_render-0.20.0` source (licenses kept), patched in through the root
`Cargo.toml` `[patch.crates-io]`. Upstream builds every pipeline with `cache: None`; this copy lets the
game hand it a Vulkan driver pipeline cache (`wgpu::PipelineCache`) that `p2-render` loads from and saves to disk,
so later runs build pipelines faster.

The driver cache changes are in `src/render_resource/pipeline_cache.rs`. The table uses the line numbers in this copy.

| Lines | Change | Why |
|---|---|---|
| 275 | field `driver_cache: Option<wgpu::PipelineCache>` on `PipelineCache` | holds the driver cache |
| 280 | `pub fn set_driver_cache` | the game installs the cache at render startup |
| 350 | `driver_cache: None` in `PipelineCache::new` | no cache until one is set |
| 640, 765, 830 | `let driver_cache = self.driver_cache.clone();` in `start_create_render_pipeline`, `start_create_compute_pipeline`, `start_create_mesh_pipeline` | moved into the async compile task |
| 746, 810, 946 | `cache: None` became `cache: driver_cache.as_ref()` | render, compute and mesh pipeline descriptors use the cache |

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

## Concurrent shader modules on 2026-12-28

The single admission mutex above is superseded. In `src/render_resource/shader_modules.rs` each
shader ID and ordered definition list stays with the least busy cache at first use. Each cache has its own async
admission mutex and synchronous guard. All receive the same source edits. A job that encounters
two source revisions retries before creating a pipeline. If only one cache discovered an inline
dependency, an edit can also retry failed variants of that shader in other caches. The module is exposed through
`src/render_resource/mod.rs` for the CPU tests with a substitute loader.

In `src/render_resource/pipeline_cache.rs` the render, compute and mesh paths use these jobs.
One successful attempt records task dispatch delay, module wait, module work and time in device
pipeline creation. The existing queue polls, retry states, driver cache and skip counts remain.

Keep `wgpu/std` in both manifests. With default features disabled, wgpu 30 shares one error
scope stack across native threads unless this feature is selected. Each worker opens and
closes its validation scope inside the synchronous `load_module` call. Overlapping workers
need separate stacks even when they share the same device. The renderer tests enable `wgpu/noop`
only for the CPU regression. When updating Bevy, reapply these changes and renumber the older entries.

[audited exceptions](../../docs/adr/0059-audited-unsafe-exceptions-and-mapped-packages.md).

## Pipeline workers on 2026-12-28

In `src/render_resource/pipeline_cache.rs` use the same process-wide task pool in
`PipelineCache::new` and `create_pipeline_task`. Size the module caches from that pool.
Blocking driver calls can otherwise occupy every async compute worker needed for imports.
Synchronous creation keeps one module slot and runs on the caller.

If `block_on_render_pipeline` requests an entry still in the new queue, start that
entry first on the caller. In `shader_modules.rs` take the same cache state lock without
waiting in the queue for asynchronous tasks. The caller already has to wait for this draw.
Keep the ordinary worker path for the rest of the batch and for retries. An existing task
keeps its original worker.

Wait for a free first-build permit before routing a new shader variant. Once a cache
has that variant, duplicates and retries use its original queue. Release the permit
with the reservation, including on cancellation.

## Equal mesh pipelines on 2026-12-28

A mesh material can remove a shader definition after its key has been chosen. Two distinct
keys then describe the same draw. Compiling a second copy can briefly hide a ready item.

In `src/render_resource/pipeline_specializer.rs` each `SpecializedMeshPipelines` instance keeps
one candidate ID per fingerprint of the descriptor. A new key reuses the candidate only when
the full descriptor in `PipelineCache` is equal. The fingerprint leaves out the label, bind
group layouts, immediate size, entry points, constants and workgroup memory flag. A collision
queues a pipeline as before and the new ID replaces the candidate. A candidate still waiting
for its first `process_queue` cannot be compared. Two different keys that first produce an
identical descriptor in the same frame can still make two pipelines. A cached key does no
extra work.

