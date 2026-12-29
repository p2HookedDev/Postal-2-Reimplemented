use std::collections::BTreeSet;
use std::future::Future;
use std::pin::pin;
use std::sync::{Arc, Mutex, mpsc};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use bevy::asset::{AssetId, uuid::Uuid};
use bevy::render::render_resource::shader_modules::ShaderModules;
use bevy::render::render_resource::{CachedComputePipelineId, CachedPipelineState, ComputePipelineDescriptor, PipelineCache, RenderPipelineDescriptor};
use bevy::shader::{Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal, ValidateShader};
use bevy::tasks::block_on;

const MAIN: AssetId<Shader> = AssetId::Uuid { uuid: Uuid::from_u128(10) };
const LIBRARY: AssetId<Shader> = AssetId::Uuid { uuid: Uuid::from_u128(11) };
const OTHER: AssetId<Shader> = AssetId::Uuid { uuid: Uuid::from_u128(12) };
const LIBRARY_PATH: &str = "probe/lamp.wesl";
const SCENE_PATH: &str = "probe/scene.wesl";

fn modules(workers: usize) -> ShaderModules<(usize, String), usize> {
    let mut count = 0;
    let mut caches = ShaderModules::new(workers, || {
        count += 1;
        ShaderCache::new(count, |index, source, _| {
            let ShaderCacheSource::Wgsl(source) = source else { panic!("expected WGSL") };
            Ok((*index, source))
        })
    });
    caches.set_shader(OTHER, Shader::from_wgsl("fn other() {}", "other.wgsl"));
    caches
}

#[test]
fn different_variants_share_a_bounded_set_of_compilers_and_reuse_only_identical_modules() {
    for (workers, limit) in [(0, 1), (1, 1), (2, 1), (3, 2), (4, 3), (16, 3)] {
        let mut caches = modules(workers);
        let mut seen = BTreeSet::new();
        let mut job = caches.job(1);
        for n in 0..48 {
            let defs = [ShaderDefVal::UInt("INDEX".into(), n), "ENABLED".into()];
            let original = block_on(job.get(OTHER, &defs)).unwrap();
            seen.insert(original.0);
            let reuse = block_on(caches.job(2).get(OTHER, &defs)).unwrap();
            assert!(Arc::ptr_eq(&original, &reuse));
            let reversed = [defs[1].clone(), defs[0].clone()];
            assert!(!Arc::ptr_eq(&original, &block_on(job.get(OTHER, &reversed)).unwrap()));
        }
        assert_eq!(seen.len(), limit);
        assert_eq!(caches.remove(OTHER), [1, 2]);
    }
}

#[test]
fn changing_an_import_rebuilds_every_affected_variant_and_retries_missing_sources() {
    let mut caches = modules(4);
    let source = "import package::probe::lamp::power; @fragment fn shade() -> @location(0) f32 { return power(); }";
    caches.set_shader(MAIN, Shader::from_wesl(source, SCENE_PATH));
    assert!(matches!(block_on(caches.job(1).get(MAIN, &[])), Err(ShaderCacheError::ShaderImportNotYetAvailable)));
    let untouched = block_on(caches.job(100).get(OTHER, &[])).unwrap();
    let library = |value| Shader::from_wesl(format!("fn power() -> f32 {{ return {value}.0; }}"), LIBRARY_PATH);
    caches.set_shader(LIBRARY, library(1));
    let variants = 1..=12;
    let compile = |caches: &ShaderModules<(usize, String), usize>, value: &str| {
        let mut seen = BTreeSet::new();
        for n in variants.clone() {
            let defs = [ShaderDefVal::UInt("LOOK".into(), n as u32)];
            let loaded = block_on(caches.job(n).get(MAIN, &defs)).unwrap();
            seen.insert(loaded.0);
            assert!(loaded.1.contains(value), "{}", loaded.1);
        }
        assert!(seen.len() > 1);
    };
    compile(&caches, "return 1");
    assert_eq!(caches.set_shader(LIBRARY, library(2)), variants.clone().collect::<Vec<_>>());
    compile(&caches, "return 2");
    assert_eq!(caches.remove(LIBRARY), variants.collect::<Vec<_>>());
    assert!(matches!(block_on(caches.job(2).get(MAIN, &[])), Err(ShaderCacheError::ShaderImportNotYetAvailable)));
    assert!(Arc::ptr_eq(&untouched, &block_on(caches.job(100).get(OTHER, &[])).unwrap()));
}

#[test]
fn an_inline_dependency_discovered_by_one_variant_retries_its_failed_siblings_only() {
    let mut caches = ShaderModules::new(4, || {
        ShaderCache::new((), |_, source, _| {
            let ShaderCacheSource::Wgsl(source) = source else { panic!("expected WGSL") };
            if source.contains("requires_new") && source.contains("old_power") {
                return Err(ShaderCacheError::CreateShaderModule("incompatible".into()));
            }
            Ok(source)
        })
    });
    let source = "
        @if(FEATURE) fn requires_new() -> f32 { return 1.0; }
        @fragment fn shade() -> @location(0) f32 {
            @if(FEATURE) let a = requires_new();
            return package::probe::lamp::power();
        }";
    let library = Shader::from_wesl("fn power() -> f32 { let old_power = 1.0; return old_power; }", LIBRARY_PATH);
    caches.set_shader(LIBRARY, library);
    caches.set_shader(MAIN, Shader::from_wesl(source, SCENE_PATH));
    caches.set_shader(OTHER, Shader::from_wgsl("requires_new old_power", "unrelated.wgsl"));
    assert!(matches!(block_on(caches.job(100).get(OTHER, &[])), Err(ShaderCacheError::CreateShaderModule(_))));
    block_on(caches.job(0).get(MAIN, &[])).unwrap();
    let defs = |n: usize| [ShaderDefVal::UInt("INDEX".into(), n as u32), "FEATURE".into()];
    for n in 1..=12 {
        assert!(matches!(block_on(caches.job(n).get(MAIN, &defs(n))), Err(ShaderCacheError::CreateShaderModule(_))));
    }
    let replacement = Shader::from_wesl("fn power() -> f32 { return 2.0; }", LIBRARY_PATH);
    assert_eq!(caches.set_shader(LIBRARY, replacement), (0..=12).collect::<Vec<_>>());
    for n in 1..=12 {
        block_on(caches.job(n).get(MAIN, &defs(n))).unwrap();
    }
    assert_eq!(caches.remove(OTHER), [100]);
}

#[test]
fn an_edit_between_stages_requires_one_consistent_retry() {
    let mut caches = modules(4);
    let mut first = caches.job(1);
    block_on(first.get(OTHER, &[])).unwrap();
    caches.set_shader(MAIN, Shader::from_wgsl("fn changed() {}", "new.wgsl"));
    assert!(matches!(block_on(first.get(MAIN, &[])), Err(ShaderCacheError::ShaderImportNotYetAvailable)));
    let mut retry = caches.job(1);
    block_on(retry.get(OTHER, &[])).unwrap();
    assert!(block_on(retry.get(MAIN, &[])).unwrap().1.contains("changed"));
    caches.remove(MAIN);
    assert!(matches!(block_on(caches.job(1).get(MAIN, &[])), Err(ShaderCacheError::ShaderNotLoaded(id)) if id == MAIN));
}

struct Gate {
    started: mpsc::Sender<()>,
    resume: Mutex<mpsc::Receiver<()>>,
}

fn pause_first(gate: &Arc<Gate>, source: ShaderCacheSource, _: &ValidateShader) -> Result<String, ShaderCacheError> {
    let ShaderCacheSource::Wgsl(text) = source else { return Err(ShaderCacheError::CreateShaderModule("expected WGSL".into())) };
    if text == "paused" {
        gate.started.send(()).unwrap();
        gate.resume.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
    }
    Ok(text)
}

fn paused_compilers(started: mpsc::Sender<()>, unlock: mpsc::Receiver<()>) -> ShaderModules<String, Arc<Gate>> {
    let gate = Arc::new(Gate { started, resume: Mutex::new(unlock) });
    let mut caches = ShaderModules::new(3, || ShaderCache::new(Arc::clone(&gate), pause_first));
    caches.set_shader(MAIN, Shader::from_wgsl("paused", "one.wgsl"));
    caches.set_shader(LIBRARY, Shader::from_wgsl("paused", "two.wgsl"));
    caches.set_shader(OTHER, Shader::from_wgsl("free", "other.wgsl"));
    caches
}

#[test]
fn a_busy_compiler_suspends_duplicate_jobs_and_leaves_independent_modules_runnable() {
    let (started, wait) = mpsc::channel();
    let (resume, unlock) = mpsc::channel();
    let caches = paused_compilers(started, unlock);
    std::thread::scope(|scope| {
        let mut first = caches.job(5);
        let active = scope.spawn(move || block_on(first.get(MAIN, &[])).unwrap());
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut cx = Context::from_waker(Waker::noop());
        let mut next = caches.job(6);
        let mut same = pin!(next.get(MAIN, &[]));
        assert!(same.as_mut().poll(&mut cx).is_pending());
        let mut independent = caches.job(7);
        let runnable = matches!(pin!(independent.get(OTHER, &[])).poll(&mut cx), Poll::Ready(Ok(_)));
        resume.send(()).unwrap();
        let original = active.join().unwrap();
        assert!(runnable);
        assert!(Arc::ptr_eq(&block_on(same).unwrap(), &original));
    });
}

#[test]
fn queued_variants_use_the_first_free_compiler() {
    let (started, wait) = mpsc::channel();
    let (resume, unlock) = mpsc::channel();
    let caches = paused_compilers(started, unlock);
    std::thread::scope(|scope| {
        let (done, finished) = mpsc::channel();
        for (index, shader) in [MAIN, LIBRARY].into_iter().enumerate() {
            let mut active = caches.job(index);
            let done = done.clone();
            scope.spawn(move || {
                block_on(active.get(shader, &[])).unwrap();
                done.send(()).unwrap();
            });
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
        }

        let mut cx = Context::from_waker(Waker::noop());
        let [mut cancelled, mut first, mut second, mut duplicate] = [2, 3, 4, 5].map(|id| caches.job(id));
        let unused = [ShaderDefVal::from("UNUSED")];
        let variant = [ShaderDefVal::from("SECOND")];
        let mut abandon = Box::pin(cancelled.get(OTHER, &unused));
        let mut a = pin!(first.get(OTHER, &[]));
        let mut b = pin!(second.get(OTHER, &variant));
        let mut same = pin!(duplicate.get(OTHER, &[]));
        assert!(a.as_mut().poll(&mut cx).is_pending());
        assert!(same.as_mut().poll(&mut cx).is_pending());
        assert!(b.as_mut().poll(&mut cx).is_pending());
        assert!(abandon.as_mut().poll(&mut cx).is_pending());
        drop(abandon);

        resume.send(()).unwrap();
        finished.recv_timeout(Duration::from_secs(5)).unwrap();
        let first = a.as_mut().poll(&mut cx);
        let reused = same.as_mut().poll(&mut cx);
        let second = b.as_mut().poll(&mut cx);
        resume.send(()).unwrap();
        finished.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(matches!((&first, &reused), (Poll::Ready(Ok(a)), Poll::Ready(Ok(b))) if Arc::ptr_eq(a, b)), "duplicate work: {first:?}, {reused:?}");
        assert!(matches!(second, Poll::Ready(Ok(_))), "a free compiler sat idle: {second:?}");
    });
}

fn queue_test_compute_pipeline(cache: &mut PipelineCache) -> CachedComputePipelineId {
    let descriptor = ComputePipelineDescriptor::default();
    cache.set_shader(descriptor.shader.id(), Shader::from_wgsl("@compute @workgroup_size(1) fn work() {}", "work.wgsl"));
    cache.queue_compute_pipeline(descriptor)
}

#[test]
fn synchronous_creation_still_finishes_in_one_poll() {
    let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
    let mut cache = PipelineCache::new(device.into(), true);
    let id = queue_test_compute_pipeline(&mut cache);
    cache.process_queue();
    assert_eq!(cache.shader_module_slots(), 1);
    assert!(cache.get_compute_pipeline(id).is_some());
}

#[cfg(not(any(target_arch = "wasm32", target_os = "macos")))]
#[test]
fn pipeline_creation_progresses_while_the_asset_workers_are_busy() {
    use bevy::tasks::{AsyncComputeTaskPool, TaskPool};
    use std::time::Instant;

    let workers = AsyncComputeTaskPool::get_or_init(TaskPool::default);
    let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
    let mut cache = PipelineCache::new(device.into(), false);
    let id = queue_test_compute_pipeline(&mut cache);

    let (started, ready) = mpsc::channel();
    let mut gates = Vec::new();
    for _ in 0..workers.thread_num() {
        let started = started.clone();
        let (resume, wait) = mpsc::channel::<()>();
        let job = workers.spawn(async move {
            started.send(()).unwrap();
            let _ = wait.recv();
        });
        gates.push((resume, job));
    }
    for _ in &gates {
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    cache.process_queue();
    assert!(matches!(cache.get_compute_pipeline_state(id), CachedPipelineState::Creating(_)));
    let start = Instant::now();
    while cache.get_compute_pipeline(id).is_none() && start.elapsed() < Duration::from_secs(3) {
        std::thread::yield_now();
        cache.process_queue();
    }
    let completed = cache.get_compute_pipeline(id).is_some();
    for (resume, job) in gates {
        drop(resume);
        block_on(job);
    }
    assert!(completed, "a pipeline depended on releasing an asset worker");
}

fn test_draw() -> (RenderPipelineDescriptor, Shader) {
    use bevy::render::render_resource::{FragmentState, TextureFormat};

    let draw = RenderPipelineDescriptor {
        fragment: Some(FragmentState { targets: vec![Some(TextureFormat::Rgba8Unorm.into())], ..Default::default() }),
        ..Default::default()
    };
    let source = "
        @vertex fn vertex() -> @builtin(position) vec4f { return vec4f(0.0, 0.0, 0.0, 1.0); }
        @fragment fn fragment() -> @location(0) vec4f { return vec4f(1.0); }";
    (draw, Shader::from_wgsl(source, "draw.wgsl"))
}

#[test]
fn mesh_keys_share_only_identical_draws_and_follow_the_same_shader_reload() {
    use bevy::mesh::{MeshAttributeCompressionFlags, MeshVertexBufferLayout, MeshVertexBufferLayoutRef};
    use bevy::render::render_resource::{SpecializedMeshPipeline, SpecializedMeshPipelineError, SpecializedMeshPipelines};

    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    enum Look {
        Plain,
        BoundScreen,
        NormalMap,
        OtherWinding,
        OtherInitialization,
        Labelled,
    }

    struct Draw(RenderPipelineDescriptor);

    impl SpecializedMeshPipeline for Draw {
        type Key = Look;

        fn specialize(&self, key: Look, layout: &MeshVertexBufferLayoutRef) -> Result<RenderPipelineDescriptor, SpecializedMeshPipelineError> {
            let mut draw = self.0.clone();
            draw.vertex.buffers.push(layout.0.layout().clone());
            match key {
                Look::Plain | Look::BoundScreen => {}
                Look::NormalMap => draw.fragment.as_mut().unwrap().shader_defs.push("STANDARD_MATERIAL_NORMAL_MAP".into()),
                Look::OtherWinding => draw.primitive.front_face = wgpu::FrontFace::Cw,
                Look::OtherInitialization => draw.zero_initialize_workgroup_memory = !draw.zero_initialize_workgroup_memory,
                Look::Labelled => draw.label = Some("labelled draw".into()),
            }
            Ok(draw)
        }
    }

    let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
    let mut cache = PipelineCache::new(device.into(), true);
    let (descriptor, shader) = test_draw();
    let source = descriptor.vertex.shader.id();
    cache.set_shader(source, shader.clone());
    let draw = Draw(descriptor);
    let layout = MeshVertexBufferLayoutRef(Arc::new(MeshVertexBufferLayout::new(Vec::new(), Default::default(), MeshAttributeCompressionFlags::empty())));
    let mut variants = SpecializedMeshPipelines::default();
    let plain = variants.specialize(&cache, &draw, Look::Plain, &layout).unwrap();
    cache.process_queue();
    assert!(cache.get_render_pipeline(plain).is_some());
    let bound = variants.specialize(&cache, &draw, Look::BoundScreen, &layout).unwrap();
    assert_eq!(bound, plain);
    let other = [Look::NormalMap, Look::OtherWinding, Look::OtherInitialization, Look::Labelled].map(|key| variants.specialize(&cache, &draw, key, &layout).unwrap());
    cache.process_queue();
    assert_eq!(cache.pipelines().count(), 5);
    for id in other {
        assert_ne!(id, plain);
        assert!(cache.get_render_pipeline(id).is_some());
    }
    assert_eq!(variants.get_pipeline(&Look::BoundScreen, &layout), Some(plain));
    cache.set_shader(source, shader);
    assert!(matches!(cache.get_render_pipeline_state(bound), CachedPipelineState::Queued));
    cache.process_queue();
    assert!(cache.get_render_pipeline(bound).is_some());
    assert_eq!(variants.specialize(&cache, &draw, Look::Plain, &layout).unwrap(), bound);
}

#[test]
fn a_blocking_request_retries_a_missing_shader_and_tracks_later_edits() {
    let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
    let mut cache = PipelineCache::new(device.into(), false);
    let (draw, shader) = test_draw();
    let source = draw.vertex.shader.id();
    let id = cache.queue_render_pipeline(draw.clone());
    cache.block_on_render_pipeline(id);
    assert!(matches!(cache.get_render_pipeline_state(id), CachedPipelineState::Err(ShaderCacheError::ShaderNotLoaded(missing)) if *missing == source));
    cache.set_shader(source, shader.clone());
    cache.process_queue();
    cache.process_queue();
    cache.block_on_render_pipeline(id);
    assert!(cache.get_render_pipeline(id).is_some());

    let immediate = cache.queue_render_pipeline(draw);
    cache.block_on_render_pipeline(immediate);
    assert!(cache.get_render_pipeline(immediate).is_some());
    cache.set_shader(source, shader);
    for draw in [id, immediate] {
        assert!(matches!(cache.get_render_pipeline_state(draw), CachedPipelineState::Queued));
    }
}

#[cfg(not(any(target_arch = "wasm32", target_os = "macos")))]
#[test]
fn only_the_render_pipeline_needed_now_uses_the_callers_validation_scope() {
    let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
    let (report, errors) = mpsc::channel();
    device.on_uncaptured_error(Arc::new(move |error| report.send(error).unwrap()));
    let mut cache = PipelineCache::new(device.clone().into(), false);
    let (draw, shader) = test_draw();
    cache.set_shader(draw.vertex.shader.id(), shader);
    let first = cache.queue_render_pipeline(draw.clone());
    let mut missing = draw.clone();
    missing.vertex.entry_point = Some("missing".into());
    let required = cache.queue_render_pipeline(missing);
    let last = cache.queue_render_pipeline(draw);

    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    cache.block_on_render_pipeline(required);
    let result = block_on(scope.pop());
    assert!(matches!(result, Some(wgpu::Error::Validation { .. })), "validation escaped to a worker: {:?}", errors.try_recv());
    for id in [first, last] {
        assert!(matches!(cache.get_render_pipeline_state(id), CachedPipelineState::Creating(_)));
        cache.block_on_render_pipeline(id);
        assert!(cache.get_render_pipeline(id).is_some());
    }
    assert!(errors.try_recv().is_err());
}

#[test]
fn overlapping_shader_loaders_capture_only_their_own_validation_errors() {
    let (device, _queue) = wgpu::Device::noop(&wgpu::DeviceDescriptor::default());
    let device = &device;
    std::thread::scope(|scope| {
        let first = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let (opened, wait) = mpsc::channel();
        let (resume, release) = mpsc::channel();
        let worker = scope.spawn(move || {
            let second = device.push_error_scope(wgpu::ErrorFilter::Validation);
            opened.send(()).unwrap();
            let _ = release.recv();
            block_on(second.pop())
        });
        wait.recv().unwrap();
        let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl("fn broken(".into()),
        });
        let error = block_on(first.pop());
        resume.send(()).unwrap();
        assert!(matches!(error, Some(wgpu::Error::Validation { .. })));
        assert!(worker.join().unwrap().is_none());
    });
}
