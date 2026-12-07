use super::*;
use bevy::ecs::change_detection::DetectChanges;

#[derive(Clone, Copy)]
pub(super) enum Planes {
    Frustum,
    Sides,
}

pub(super) fn view_planes(clip_from_world: Mat4, planes: Planes) -> [Vec4; 6] {
    let row = |index: usize| clip_from_world.row(index);
    let plane = |raw: Vec4| {
        let length = raw.truncate().length();
        if length > 1e-6 { raw / length } else { Vec4::W }
    };
    let sides = [plane(row(3) + row(0)), plane(row(3) - row(0)), plane(row(3) + row(1)), plane(row(3) - row(1))];
    let (near, far) = match planes {
        Planes::Frustum => (plane(row(3) - row(2)), plane(row(2))),
        Planes::Sides => (Vec4::W, Vec4::W),
    };
    [sides[0], sides[1], sides[2], sides[3], near, far]
}

#[derive(Clone, Copy)]
enum Chunks {
    All,
    CastersOnly,
}

#[derive(Clone, Copy)]
enum ZoneTest {
    Reached,
    ViewVolumes,
}

#[derive(Default)]
pub(super) struct Uploaded {
    zones: Option<(BufferId, BufferId)>,
    views: Option<(BufferId, Vec<u8>)>,
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn prepare_world_views(
    mut commands: Commands,
    mut pass: ResMut<WorldPass>,
    queue: Res<RenderQueue>,
    cameras: Query<(Entity, &ExtractedView, Option<&WorldCullSlot>, bevy::ecs::query::Has<crate::world::view::ChildCamera>), With<WorldCamera>>,
    seen_zones: Option<Res<WorldSeenZones>>,
    zone_volumes: Option<Res<WorldZoneVolumes>>,
    casts: Option<Res<WorldCasts>>,
    frame: Option<Res<SunLevelFrame>>,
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
                let mut set_bytes = Vec::with_capacity(volumes.sets.len() * 16);
                volumes.sets.iter().for_each(|set| push_u32s(&mut set_bytes, set));
                queue.write_buffer(&built.zone_sets, 0, &set_bytes);
                let plane_bytes: Vec<u8> = volumes.planes.iter().flat_map(|plane| plane.to_array()).flat_map(f32::to_le_bytes).collect();
                queue.write_buffer(&built.zone_planes, 0, &plane_bytes);
                uploaded.zones = Some(zones);
            }
            ZoneTest::ViewVolumes
        }
        None => ZoneTest::Reached,
    };
    let clip_from_world = |view: &ExtractedView| view.clip_from_world.unwrap_or_else(|| view.clip_from_view * view.world_from_view.to_matrix().inverse());
    let mut bytes = Vec::with_capacity(MAX_VIEWS * VIEW_STRIDE as usize);
    let mut slot = 0u32;
    let mut add = |entity: Option<(Entity, Option<&WorldCullSlot>)>, planes: [Vec4; 6], chunks: Chunks, zones: [u32; 8], test: ZoneTest| {
        if slot as usize >= MAX_VIEWS {
            return None;
        }
        let start = bytes.len();
        bytes.extend(planes.iter().flat_map(|plane| plane.to_array()).flat_map(|value: f32| value.to_le_bytes()));
        push_u32s(&mut bytes, &[slot * built.chunk_count, slot * built.buckets.len() as u32, u32::from(matches!(chunks, Chunks::CastersOnly)), u32::from(matches!(test, ZoneTest::ViewVolumes))]);
        push_u32s(&mut bytes, &zones);
        bytes.resize(start + VIEW_STRIDE as usize, 0);
        if let Some((entity, had)) = entity
            && had != Some(&WorldCullSlot(slot))
        {
            commands.entity(entity).insert(WorldCullSlot(slot));
        }
        slot += 1;
        Some(slot - 1)
    };
    for (entity, view, had, _) in cameras.iter().filter(|camera| !camera.3) {
        add(Some((entity, had)), view_planes(clip_from_world(view), Planes::Frustum), Chunks::All, seen_zones, main_test);
    }
    let casts = casts.is_some_and(|casts| casts.0);
    let level = frame
        .as_deref()
        .filter(|_| casts)
        .and_then(|frame| frame.records.get(frame.drawing?))
        .and_then(|record| add(None, view_planes(record.clip_from_world, Planes::Sides), Chunks::CastersOnly, [u32::MAX; 8], ZoneTest::Reached));
    for (entity, view, had, _) in cameras.iter().filter(|camera| camera.3) {
        add(Some((entity, had)), view_planes(clip_from_world(view), Planes::Frustum), Chunks::All, seen_zones, ZoneTest::Reached);
    }
    built.live_views = slot;
    let views = built.views.id();
    if !bytes.is_empty() && uploaded.views.as_ref().is_none_or(|(held, held_bytes)| *held != views || *held_bytes != bytes) {
        queue.write_buffer(&built.views, 0, &bytes);
        uploaded.views = Some((views, bytes));
    }
    pass.level.slot = level;
}

pub(super) fn cull_world(pass: &WorldPass, cache: &PipelineCache, context: &mut RenderContext<'_, '_>) {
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
