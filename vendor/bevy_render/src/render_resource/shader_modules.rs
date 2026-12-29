use alloc::{boxed::Box, sync::Arc};
use bevy_asset::AssetId;
use bevy_platform::{
    collections::{HashMap, HashSet},
    hash::fixed_hash_one,
    time::Instant,
};
use bevy_shader::{CachedPipelineId, Shader, ShaderCache, ShaderCacheError, ShaderDefVal};
use core::{iter::repeat_n, time::Duration};
use std::sync::{Mutex, PoisonError};

const MAX_SHARDS: usize = 3;

struct Shard<M, D> {
    // Taken before `state`, so jobs waiting for a compiler suspend instead of blocking a worker.
    admission: async_lock::Mutex<()>,
    state: Mutex<ShardState<M, D>>,
}

struct ShardState<M, D> {
    cache: ShaderCache<M, D>,
    revision: u64,
}

struct Compilers<M, D> {
    shards: Box<[Shard<M, D>]>,
    // Wait to choose a cache until a compiler can start another new variant.
    capacity: async_lock::Semaphore,
    routes: Mutex<Routes>,
}

#[derive(Default)]
struct Routes {
    by_variant: HashMap<u64, usize>,
    first_builds: [usize; MAX_SHARDS],
    pending: [usize; MAX_SHARDS],
    clients: HashMap<AssetId<Shader>, Clients>,
}

#[derive(Default)]
struct Clients {
    pipelines: HashSet<CachedPipelineId>,
    failed: Vec<CachedPipelineId>,
}

struct Reservation<'a> {
    routes: &'a Mutex<Routes>,
    index: usize,
    first_build: Option<async_lock::SemaphoreGuard<'a>>,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        let mut routes = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
        routes.pending[self.index] -= 1;
        if self.first_build.is_some() {
            routes.first_builds[self.index] -= 1;
        }
    }
}

impl<M, D> Compilers<M, D> {
    async fn first_build_permit(&self, fingerprint: u64) -> Option<async_lock::SemaphoreGuard<'_>> {
        let routed = self
            .routes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .by_variant
            .contains_key(&fingerprint);
        if routed {
            None
        } else {
            Some(self.capacity.acquire().await)
        }
    }

    fn reserve<'a>(
        &'a self,
        pipeline: CachedPipelineId,
        shader: AssetId<Shader>,
        fingerprint: u64,
        mut permit: Option<async_lock::SemaphoreGuard<'a>>,
    ) -> Reservation<'a> {
        let mut routes = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
        let Routes {
            by_variant,
            first_builds,
            pending,
            clients,
        } = &mut *routes;
        // Another job may have routed this variant while this one waited for the permit.
        let first_build = permit.take_if(|_| !by_variant.contains_key(&fingerprint));
        let index = *by_variant.entry(fingerprint).or_insert_with(|| {
            let count = self.shards.len();
            let first = fingerprint as usize % count;
            (0..count)
                .map(|offset| (first + offset) % count)
                .min_by_key(|&slot| (first_builds[slot], pending[slot]))
                .unwrap_or(first)
        });
        pending[index] += 1;
        if first_build.is_some() {
            first_builds[index] += 1;
        }
        clients
            .entry(shader)
            .or_default()
            .pipelines
            .insert(pipeline);
        Reservation {
            routes: &self.routes,
            index,
            first_build,
        }
    }

    fn retry_failed_siblings(&self, dirty: &mut Vec<CachedPipelineId>) {
        let initial = dirty.len();
        if initial == 0 || self.shards.len() == 1 {
            return;
        }
        // Only a successful compilation discovers inline WESL dependencies. A failed
        // variant of the same shader may have run in a cache without that link.
        let mut routes = self.routes.lock().unwrap_or_else(PoisonError::into_inner);
        for clients in routes.clients.values_mut() {
            if !clients.failed.is_empty()
                && dirty[..initial]
                    .iter()
                    .any(|id| clients.pipelines.contains(id))
            {
                dirty.append(&mut clients.failed);
            }
        }
    }
}

/// Independent [`ShaderCache`]s that compile different shader variants concurrently.
///
/// Every cache holds all shader sources, but each variant is only ever compiled by one of them.
#[doc(hidden)]
pub struct ShaderModules<M, D> {
    compilers: Arc<Compilers<M, D>>,
}

impl<M, D> ShaderModules<M, D> {
    /// Limits concurrent module builds to fewer than `async_workers` where possible.
    /// Pass 1 if pipelines are compiled synchronously.
    pub fn new(async_workers: usize, mut empty_cache: impl FnMut() -> ShaderCache<M, D>) -> Self {
        let count = async_workers.saturating_sub(1).clamp(1, MAX_SHARDS);
        let shards = (0..count)
            .map(|_| Shard {
                admission: async_lock::Mutex::new(()),
                state: Mutex::new(ShardState {
                    cache: empty_cache(),
                    revision: 0,
                }),
            })
            .collect();
        Self {
            compilers: Arc::new(Compilers {
                shards,
                capacity: async_lock::Semaphore::new(count),
                routes: Mutex::default(),
            }),
        }
    }

    /// The number of modules that can compile at the same time.
    pub fn slots(&self) -> usize {
        self.compilers.shards.len()
    }

    /// Starts one attempt at fetching all the modules of `pipeline`.
    pub fn job(&self, pipeline: CachedPipelineId) -> ShaderModuleJob<M, D> {
        ShaderModuleJob {
            compilers: self.compilers.clone(),
            pipeline,
            revision: None,
            skips_admission: false,
            wait: Duration::ZERO,
            active: Duration::ZERO,
        }
    }

    /// Returns the pipelines to recompile, without duplicates. See [`ShaderCache::set_shader`].
    pub fn set_shader(&mut self, id: AssetId<Shader>, shader: Shader) -> Vec<CachedPipelineId> {
        self.edit(shader, |cache, shader| cache.set_shader(id, shader))
    }

    /// Returns the pipelines to recompile, without duplicates. See [`ShaderCache::remove`].
    pub fn remove(&mut self, id: AssetId<Shader>) -> Vec<CachedPipelineId> {
        self.edit(id, ShaderCache::remove)
    }

    // Equal revisions only mean equal sources if all shards see the same order of edits.
    // `&mut self` guarantees that, as this type cannot be cloned.
    fn edit<T: Clone>(
        &mut self,
        input: T,
        apply: impl Fn(&mut ShaderCache<M, D>, T) -> Vec<CachedPipelineId>,
    ) -> Vec<CachedPipelineId> {
        let mut pipelines = Vec::new();
        let shards = &self.compilers.shards;
        for (shard, input) in shards.iter().zip(repeat_n(input, shards.len())) {
            let mut state = shard.state.lock().unwrap_or_else(PoisonError::into_inner);
            pipelines.extend(apply(&mut state.cache, input));
            state.revision += 1;
        }
        self.compilers.retry_failed_siblings(&mut pipelines);
        pipelines.sort_unstable();
        pipelines.dedup();
        pipelines
    }
}

/// Fetches the shader modules of one pipeline, all from the same revision of the shader sources.
#[doc(hidden)]
pub struct ShaderModuleJob<M, D> {
    compilers: Arc<Compilers<M, D>>,
    pipeline: CachedPipelineId,
    revision: Option<u64>,
    // The caller already waits for this draw. A suspended job may need a busy worker to
    // pass admission on, while the cache lock covers just one active module.
    pub(super) skips_admission: bool,
    wait: Duration,
    active: Duration,
}

impl<M, D> ShaderModuleJob<M, D> {
    /// Like [`ShaderCache::get`]. If a source changed between stages, retry
    /// [`ShaderCacheError::ShaderImportNotYetAvailable`] with a fresh job.
    pub async fn get(
        &mut self,
        shader: AssetId<Shader>,
        shader_defs: &[ShaderDefVal],
    ) -> Result<Arc<M>, ShaderCacheError> {
        let requested = Instant::now();
        let compilers = &self.compilers;
        let reservation = if compilers.shards.len() > 1 {
            // A collision only shares a queue. ShaderCache still compares the full key.
            let fingerprint = fixed_hash_one((shader, shader_defs));
            let permit = if self.skips_admission {
                None
            } else {
                compilers.first_build_permit(fingerprint).await
            };
            Some(compilers.reserve(self.pipeline, shader, fingerprint, permit))
        } else {
            None
        };
        let shard = &compilers.shards[reservation.as_ref().map_or(0, |slot| slot.index)];
        let _admission = if self.skips_admission {
            None
        } else {
            Some(shard.admission.lock().await)
        };
        let mut state = shard.state.lock().unwrap_or_else(PoisonError::into_inner);
        let admitted = Instant::now();
        self.wait += admitted - requested;

        if *self.revision.get_or_insert(state.revision) != state.revision {
            return Err(ShaderCacheError::ShaderImportNotYetAvailable);
        }
        let module = state.cache.get(self.pipeline, shader, shader_defs);
        self.active += admitted.elapsed();
        if reservation.is_some()
            && matches!(
                module,
                Err(ShaderCacheError::ProcessShaderError(_)
                    | ShaderCacheError::CreateShaderModule(_))
            )
        {
            let mut routes = compilers
                .routes
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            routes
                .clients
                .entry(shader)
                .or_default()
                .failed
                .push(self.pipeline);
        }
        module
    }

    /// Total time spent waiting for a cache, over all calls to [`Self::get`].
    pub fn wait(&self) -> Duration {
        self.wait
    }

    /// Total time spent inside [`ShaderCache::get`], over all calls to [`Self::get`].
    pub fn active(&self) -> Duration {
        self.active
    }
}
