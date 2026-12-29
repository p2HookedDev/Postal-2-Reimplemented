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

pub(super) fn prepare_world_views(
    mut commands: Commands,
    mut pass: ResMut<WorldPass>,
    queue: Res<RenderQueue>,
    cameras: Query<(Entity, &ExtractedView, Option<&WorldCullSlot>, bevy::ecs::query::Has<crate::world::view::ChildCamera>), With<WorldCamera>>,
    seen_zones: Option<Res<WorldSeenZones>>,
    zone_volumes: Option<Res<WorldZoneVolumes>>,
    mut uploaded: Local<Uploaded>,
) {
    let pass = &mut *pass;
    let Some(built) = pass.built.as_mut() else { return };
    let seen_zones = seen_zones.map_or(WorldSeenZones::default().0, |seen| seen.0);
    let zones_changed = zone_volumes.as_ref().is_some_and(DetectChanges::is_changed);
    let main_test = match zone_volumes.as_deref().filter(|volumes| !volumes.sets.is_empty()) {
        Some(volumes) => {
            let zones = (built.zone_sets.id(), built.zone_planes.id());
            if zones_changed || uploaded.zones != Some(zones) {
                let replace = uploaded.zones != Some(zones);
                upload(&queue, &built.zone_sets, &mut uploaded.sets, bytemuck::cast_slice(&volumes.sets), replace);
                upload(&queue, &built.zone_planes, &mut uploaded.planes, bytemuck::cast_slice(&volumes.planes), replace);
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
    let mut slot = 0u32;
    let mut add = |entity: Entity, had: Option<&WorldCullSlot>, planes: [Vec4; 6], zones: [u32; 8], test: ZoneTest| {
        if slot as usize >= MAX_VIEWS {
            return;
        }
        let start = bytes.len();
        bytes.extend(planes.iter().flat_map(|plane| plane.to_array()).flat_map(|value: f32| value.to_le_bytes()));
        push_u32s(&mut bytes, &[slot * built.chunk_count, slot * built.buckets.len() as u32, u32::from(matches!(test, ZoneTest::ViewVolumes)), 0]);
        push_u32s(&mut bytes, &zones);
        bytes.resize(start + VIEW_STRIDE as usize, 0);
        if had != Some(&WorldCullSlot(slot)) {
            commands.entity(entity).insert(WorldCullSlot(slot));
        }
        slot += 1;
    };
    for (entity, view, had, _) in cameras.iter().filter(|camera| !camera.3) {
        add(entity, had, view_planes(clip_from_world(view)), seen_zones, main_test);
    }
    for (entity, view, had, _) in cameras.iter().filter(|camera| camera.3) {
        add(entity, had, view_planes(clip_from_world(view)), seen_zones, ZoneTest::Reached);
    }
    built.live_views = slot;
    let views = built.views.id();
    let replace = uploaded.views != Some(views);
    upload(&queue, &built.views, &mut uploaded.previous, &bytes, replace);
    uploaded.views = Some(views);
    uploaded.scratch = bytes;
}

fn upload(queue: &RenderQueue, buffer: &Buffer, old: &mut Vec<u8>, new: &[u8], replace: bool) {
    use p2_host::frame_stats::{Stat, add};
    let range = changed_records(if replace { &[] } else { old }, new);
    add(Stat::CullSaved, (new.len() - range.len()) as u64);
    old.resize(new.len(), 0);
    if !range.is_empty() {
        queue.write_buffer(buffer, range.start as u64, &new[range.clone()]);
        add(Stat::WorldCullBytes, range.len() as u64);
        old[range.clone()].copy_from_slice(&new[range]);
    }
}

pub(super) fn cull_views(
    _view: ViewQuery<Entity, With<WorldCamera>>,
    pass: Res<WorldPass>,
    cache: Res<PipelineCache>,
    frame: Res<FrameCount>,
    mut culled: Local<Option<u32>>,
    mut context: RenderContext,
) {
    if culled.replace(frame.0) == Some(frame.0) {
        return;
    }
    cull_world(&pass, &cache, &mut context);
}

fn cull_world(pass: &WorldPass, cache: &PipelineCache, context: &mut RenderContext<'_, '_>) {
    let (Some(built), Some((_, pipeline))) = (&pass.built, &pass.pipeline) else { return };
    let Some(pipeline) = cache.get_compute_pipeline(*pipeline) else { return };
    let diagnostics = context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let span = bevy::render::diagnostic::RecordDiagnostics::time_span(&diagnostics, context.command_encoder(), "world_cull");
    let encoder = context.command_encoder();
    encoder.clear_buffer(&built.counts, 0, None);
    let mut compute = encoder.begin_compute_pass(&ComputePassDescriptor { label: Some(CULL_LABEL), timestamp_writes: None });
    compute.set_pipeline(pipeline);
    let groups = built.chunk_count.div_ceil(WORKGROUP);
    for slot in 0..built.live_views {
        compute.set_bind_group(0, &built.cull_group, &[slot * VIEW_STRIDE as u32]);
        compute.dispatch_workgroups(groups, 1, 1);
    }
    drop(compute);
    span.end(context.command_encoder());
}

#[cfg(test)]
mod tests {
    use super::changed_records;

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
