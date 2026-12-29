use super::*;
use crate::gpu::records::changed_records;
use bevy::diagnostic::FrameCount;
use bevy::ecs::change_detection::DetectChanges;

pub(super) fn view_planes(clip_from_world: Mat4) -> [Vec4; 6] {
    let row = |index: usize| clip_from_world.row(index);
    let plane = |raw: Vec4| {
        let length = raw.truncate().length();
        if length > 1e-6 { raw / length } else { Vec4::W }
    };
    let sides = [plane(row(3) + row(0)), plane(row(3) - row(0)), plane(row(3) + row(1)), plane(row(3) - row(1))];
    [sides[0], sides[1], sides[2], sides[3], plane(row(3) - row(2)), plane(row(2))]
}

#[derive(Clone, Copy)]
enum ZoneTest {
    Reached,
    ViewVolumes,
}

#[derive(Default)]
pub(super) struct Uploaded {
    zones: Option<(BufferId, BufferId)>,
    views: Option<BufferId>,
    sets: Vec<u8>,
    planes: Vec<u8>,
    previous: Vec<u8>,
    scratch: Vec<u8>,
}

impl Built {
    fn ensure_views(&mut self, device: &RenderDevice, active: usize) {
        let current = self.outputs.as_ref().map_or(0, |out| out.capacity);
        if active > current {
            let limits = device.limits();
            let capacity = buffers::view_capacity(active, self.chunk_count, self.buckets.len(), limits.max_storage_buffer_binding_size, limits.max_buffer_size);
            if capacity < active {
                bevy::log::warn_once!("world draws fit only {capacity} of {active} views on this device");
            }
            if capacity > current {
                self.outputs = Some(self.cull.allocate_views(device, capacity, self.chunk_count, self.buckets.len()));
            }
        }
        // Growing again after retirement must never reuse the old occupant's output.
        if let Some(outputs) = &mut self.outputs {
            outputs.pending.resize(active.min(outputs.capacity), true);
        }
    }
}

fn recull(test: ZoneTest, volumes_changed: bool, previous: &[u8], start: usize, view: &[u8]) -> bool {
    (matches!(test, ZoneTest::ViewVolumes) && volumes_changed) || previous.get(start..start + view.len()) != Some(view)
}

pub(super) fn prepare_world_views(
    mut commands: Commands,
    mut pass: ResMut<WorldPass>,
    (queue, device): (Res<RenderQueue>, Res<RenderDevice>),
    cameras: Query<(Entity, &ExtractedView, Option<&WorldCullSlot>, bevy::ecs::query::Has<crate::world::view::ChildCamera>), With<WorldCamera>>,
    seen_zones: Option<Res<WorldSeenZones>>,
    zone_volumes: Option<Res<WorldZoneVolumes>>,
    mut uploaded: Local<Uploaded>,
) {
    let pass = &mut *pass;
    pass.audit.reset();
    let Some(built) = pass.built.as_mut() else { return };
    let active = cameras.iter().len();
    built.ensure_views(&device, active);
    let Some(outputs) = &mut built.outputs else { return };
    if active == 0 {
        uploaded.previous.clear();
        uploaded.zones = None;
        return;
    }
    let mut volumes_changed = false;
    let seen_zones = seen_zones.map_or(WorldSeenZones::default().0, |seen| seen.0);
    let zones_changed = zone_volumes.as_ref().is_some_and(DetectChanges::is_changed);
    let main_test = match zone_volumes.as_deref().filter(|volumes| !volumes.sets.is_empty()) {
        Some(volumes) => {
            let zones = (built.cull.zone_sets.id(), built.cull.zone_planes.id());
            if zones_changed || uploaded.zones != Some(zones) {
                let replace = uploaded.zones != Some(zones);
                volumes_changed |= upload(&queue, &built.cull.zone_sets, &mut uploaded.sets, bytemuck::cast_slice(&volumes.sets), replace);
                volumes_changed |= upload(&queue, &built.cull.zone_planes, &mut uploaded.planes, bytemuck::cast_slice(&volumes.planes), replace);
                uploaded.zones = Some(zones);
            }
            ZoneTest::ViewVolumes
        }
        None => {
            uploaded.zones = None;
            ZoneTest::Reached
        }
    };
    let clip_from_world = |view: &ExtractedView| view.clip_from_world.unwrap_or_else(|| view.clip_from_view * view.world_from_view.to_matrix().inverse());
    let mut bytes = std::mem::take(&mut uploaded.scratch);
    bytes.clear();
    let mut sample = pass.audit.begin(&built.sections, seen_zones, zone_volumes.as_deref());
    let mut slot = 0u32;
    let mut add = |entity: Entity, had: Option<&WorldCullSlot>, planes: [Vec4; 6], child: bool| {
        let Some(pending) = outputs.pending.get_mut(slot as usize) else {
            if had != Some(&WorldCullSlot(u32::MAX)) {
                commands.entity(entity).insert(WorldCullSlot(u32::MAX));
            }
            return;
        };
        let test = if child { ZoneTest::Reached } else { main_test };
        if let Some(sample) = sample.as_mut() {
            sample.view(entity, child, planes);
        }
        let start = bytes.len();
        bytes.extend(planes.iter().flat_map(|plane| plane.to_array()).flat_map(|value: f32| value.to_le_bytes()));
        push_u32s(&mut bytes, &[slot * built.chunk_count, slot * built.buckets.len() as u32, u32::from(matches!(test, ZoneTest::ViewVolumes)), 0]);
        push_u32s(&mut bytes, &seen_zones);
        bytes.resize(start + VIEW_STRIDE as usize, 0);
        *pending |= recull(test, volumes_changed, &uploaded.previous, start, &bytes[start..]);
        if had != Some(&WorldCullSlot(slot)) {
            commands.entity(entity).insert(WorldCullSlot(slot));
        }
        slot += 1;
    };
    for (entity, view, had, _) in cameras.iter().filter(|camera| !camera.3) {
        add(entity, had, view_planes(clip_from_world(view)), false);
    }
    for (entity, view, had, _) in cameras.iter().filter(|camera| camera.3) {
        add(entity, had, view_planes(clip_from_world(view)), true);
    }
    let views = outputs.views.id();
    let replace = uploaded.views != Some(views);
    upload(&queue, &outputs.views, &mut uploaded.previous, &bytes, replace);
    uploaded.views = Some(views);
    uploaded.scratch = bytes;
}

fn upload(queue: &RenderQueue, buffer: &Buffer, old: &mut Vec<u8>, new: &[u8], replace: bool) -> bool {
    use p2_host::frame_stats::{Stat, add};
    let range = changed_records(if replace { &[] } else { old }, new);
    add(Stat::CullSaved, (new.len() - range.len()) as u64);
    let changed = replace || old.len() != new.len() || !range.is_empty();
    old.resize(new.len(), 0);
    if !range.is_empty() {
        queue.write_buffer(buffer, range.start as u64, &new[range.clone()]);
        add(Stat::WorldCullBytes, range.len() as u64);
        old[range.clone()].copy_from_slice(&new[range]);
    }
    changed
}

fn dirty_runs(pending: &[bool]) -> impl Iterator<Item = std::ops::Range<usize>> {
    let mut cursor = 0;
    std::iter::from_fn(move || {
        let start = cursor + pending[cursor..].iter().position(|&dirty| dirty)?;
        cursor = start + pending[start..].iter().take_while(|&&dirty| dirty).count();
        Some(start..cursor)
    })
}

pub(super) fn cull_views(
    _view: ViewQuery<Entity, With<WorldCamera>>,
    mut pass: ResMut<WorldPass>,
    cache: Res<PipelineCache>,
    frame: Res<FrameCount>,
    mut culled: Local<Option<u32>>,
    mut context: RenderContext,
) {
    if culled.replace(frame.0) == Some(frame.0) {
        return;
    }
    cull_world(&mut pass, &cache, &mut context);
    let pass = &mut *pass;
    if let Some(built) = &pass.built
        && let Some(outputs) = &built.outputs
    {
        pass.audit.read_counts(&mut context, frame.0, outputs, built.buckets.len());
    }
}

fn cull_world(pass: &mut WorldPass, cache: &PipelineCache, context: &mut RenderContext<'_, '_>) {
    use p2_host::frame_stats::{Stat, add};
    let (Some(built), Some((_, pipeline))) = (&mut pass.built, &pass.pipeline) else { return };
    let Some(outputs) = &mut built.outputs else { return };
    let Some(pipeline) = cache.get_compute_pipeline(*pipeline) else {
        outputs.pending.fill(true);
        outputs.pipeline = None;
        return;
    };
    if outputs.pipeline.replace(pipeline.id()) != Some(pipeline.id()) {
        outputs.pending.fill(true);
    }
    let dispatches = outputs.pending.iter().filter(|&&dirty| dirty).count();
    add(Stat::WorldCullHits, (outputs.pending.len() - dispatches) as u64);
    if dispatches == 0 {
        return;
    }
    add(Stat::WorldCullDispatches, dispatches as u64);
    add(Stat::WorldCullCandidates, dispatches as u64 * u64::from(built.chunk_count));
    let diagnostics = context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = bevy::render::diagnostic::RecordDiagnostics::time_span(&diagnostics, context.command_encoder(), "world_cull");
    let encoder = context.command_encoder();
    let stride = built.buckets.len() as u64 * COUNT_SIZE;
    for run in dirty_runs(&outputs.pending) {
        encoder.clear_buffer(&outputs.counts, run.start as u64 * stride, Some(run.len() as u64 * stride));
    }
    let mut compute = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(CULL_LABEL), timestamp_writes: None });
    compute.set_pipeline(pipeline);
    let groups = built.chunk_count.div_ceil(WORKGROUP);
    for (slot, dirty) in outputs.pending.iter_mut().enumerate() {
        if *dirty {
            compute.set_bind_group(0, &outputs.group, &[slot as u32 * VIEW_STRIDE as u32]);
            compute.dispatch_workgroups(groups, 1, 1);
            *dirty = false;
        }
    }
    drop(compute);
    span.end(context.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::{ZoneTest, buffers::view_capacity, changed_records, dirty_runs, recull};

    #[test]
    fn one_eye_through_sixteen_portals_and_mirrors_respects_device_limits() {
        let fit = |views| view_capacity(views, 40_000, 32, 128 << 20, 256 << 20);
        assert_eq!(fit(0), 0);
        assert_eq!(fit(1), 1);
        assert_eq!(fit(10), 16);
        assert_eq!(fit(17), 32);
        assert_eq!(view_capacity(17, 40_000, 32, 10 * 800_000, 256 << 20), 10);
        assert_eq!(view_capacity(17, 40_000, 32, 128 << 20, 799_999), 0);
        assert_eq!(view_capacity(17, 1, 1, 128 << 20, 3 * 256), 3);
        assert_eq!(view_capacity(1, 0, 0, 128 << 20, 256 << 20), 0);
    }

    #[test]
    fn unchanged_views_only_follow_the_portal_planes_they_read() {
        let mut previous = [0; 512];
        previous[256] = 3;
        let mut view = [0; 256];
        assert!(!recull(ZoneTest::ViewVolumes, false, &previous, 0, &view));
        assert!(recull(ZoneTest::ViewVolumes, true, &previous, 0, &view));
        assert!(recull(ZoneTest::Reached, false, &previous, 256, &view));
        view[0] = 3;
        assert!(!recull(ZoneTest::Reached, true, &previous, 256, &view));
        assert!(recull(ZoneTest::Reached, false, &previous, 512, &view));
        view[140] = 1;
        assert!(recull(ZoneTest::Reached, false, &previous, 256, &view));
    }

    #[test]
    fn clearing_changed_views_preserves_all_unchanged_counts() {
        for mask in 0..256 {
            let slots: [bool; 8] = std::array::from_fn(|i| (mask & (1 << i)) != 0);
            let mut cleared = [0; 8];
            let mut previous = None;
            for run in dirty_runs(&slots) {
                assert!(previous.is_none_or(|end| end < run.start));
                previous = Some(run.end);
                for slot in run {
                    cleared[slot] += 1;
                }
            }
            assert_eq!(cleared, slots.map(i32::from));
        }
    }

    #[test]
    #[ignore = "CPU upload preparation probe"]
    fn cull_upload_probe() {
        use std::{hint::black_box, time::Instant};
        let sets = vec![[1u32, 2, 3, 4]; 512];
        let mut previous = bytemuck::cast_slice::<_, u8>(&sets).to_vec();
        previous[2048] ^= 1;
        let start = Instant::now();
        for _ in 0..10_000 {
            let mut bytes = Vec::with_capacity(sets.len() * 16);
            for set in black_box(&sets) {
                super::push_u32s(&mut bytes, set);
            }
            black_box(bytes);
        }
        let old = start.elapsed();
        let start = Instant::now();
        for _ in 0..10_000 {
            let range = changed_records(black_box(&previous), bytemuck::cast_slice(black_box(&sets)));
            assert_eq!(range, 2048..2064);
        }
        eprintln!("10k cull preparations, 512 zone records, one edit: {old:?} -> {:?}, 8192 -> 16 bytes", start.elapsed());
    }

    #[test]
    fn upload_covers_every_changed_record_and_replaced_buffer() {
        let old = [0; 128];
        for mask in 0..256 {
            let mut new = old;
            for i in 0..8 {
                new[i * 16 + 7] = ((mask >> i) & 1) as u8;
            }
            let span = changed_records(&old, &new);
            let mut result = old;
            result[span.clone()].copy_from_slice(&new[span.clone()]);
            assert_eq!(result, new);
            assert_eq!(span.is_empty(), mask == 0);
        }
        assert_eq!(changed_records(&[], &old), 0..128);
        assert_eq!(changed_records(&old, &old[..64]), 0..64);
        assert_eq!(changed_records(&old, &[]), 0..0);
    }
}
