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

To update Bevy: copy the new release over this folder, reapply the rows above, renumber them.

