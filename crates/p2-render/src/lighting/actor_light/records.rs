use bevy::app::{App, PostUpdate, Startup};
use bevy::asset::{AssetEventSystems, Assets, Handle, RenderAssetUsages, uuid_handle};
use bevy::ecs::entity::EntityHashMap;
use bevy::ecs::prelude::{Commands, Component, Entity, Query, RemovedComponents, Res, ResMut, Resource, SystemSet, Without};
use bevy::ecs::query::Changed;
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::mesh::MeshTag;
use bevy::render::extract_resource::{ExtractResource, ExtractResourcePlugin};
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::ShaderType;
use bevy::render::renderer::RenderQueue;
use bevy::render::storage::{GpuShaderBuffer, ShaderBuffer};
use bevy::render::{Render, RenderApp, RenderSystems};

use super::{ActorLitMaterial, SkinnedLighting};
use crate::lighting::lamps::AddedMaterials;
use crate::gpu::screen_pass::shader_bytes;

/// Every lit actor's light, one record a slot; each actor material binds it at 130.
pub(crate) const ACTOR_LIGHTS: Handle<ShaderBuffer> = uuid_handle!("be7a1284-94cc-42b0-9844-129e13796695");
const FIRST_SLOTS: u32 = 256;
/// The slot sits in the tag's top half, plus one so an untagged mesh reads no record; the bottom half is the projectors'.
pub(crate) const SLOT_TAG_SHIFT: u32 = 16;

#[derive(Component, ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub struct ActorLightRecord {
    pub lighting: SkinnedLighting,
    pub overlay: u32,
    pub reach: f32,
    pub free: f32,
    pub glow: f32,
}

#[derive(Component)]
struct LightSlot(u32);

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ActorLightRecordSystems;

#[derive(Resource, Default)]
struct LightSlots {
    free: Vec<u32>,
    used: u32,
    capacity: u32,
    owners: EntityHashMap<u32>,
}

impl LightSlots {
    fn take(&mut self, owner: Entity) -> u32 {
        let slot = self.free.pop().unwrap_or_else(|| {
            self.used += 1;
            self.used - 1
        });
        self.owners.insert(owner, slot);
        slot
    }
}

#[derive(Resource, ExtractResource, Clone, Default)]
#[extract_app(RenderApp)]
struct RecordWrites {
    writes: Vec<(u32, ActorLightRecord)>,
    capacity: u32,
}

pub(super) fn add_light_records(app: &mut App) {
    app.init_resource::<LightSlots>()
        .init_resource::<RecordWrites>()
        .add_plugins(ExtractResourcePlugin::<RecordWrites>::default())
        .add_systems(Startup, add_records_buffer)
        .add_systems(PostUpdate, (free_light_slots, give_light_slots, gather_record_writes).chain().in_set(ActorLightRecordSystems).before(AssetEventSystems))
        .add_systems(PostUpdate, bind_actor_lights.before(AssetEventSystems));
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app.add_systems(Render, write_light_records.in_set(RenderSystems::PrepareResources));
    }
}

fn bind_actor_lights(materials: Option<ResMut<Assets<ActorLitMaterial>>>, mut added: AddedMaterials<ActorLitMaterial>, mut started: bevy::ecs::prelude::Local<bool>) {
    let Some(mut materials) = materials else { return };
    let first = !std::mem::replace(&mut *started, true);
    added.refresh(first, &mut materials, |material| material.extension.actor_lights != ACTOR_LIGHTS, |material| material.extension.actor_lights = ACTOR_LIGHTS);
}

fn records_buffer(slots: u32) -> ShaderBuffer {
    ShaderBuffer::new(vec![0u8; (slots as usize).max(1) * record_bytes()], RenderAssetUsages::RENDER_WORLD)
}

fn record_bytes() -> usize {
    ActorLightRecord::min_size().get() as usize
}

fn add_records_buffer(buffers: Option<ResMut<Assets<ShaderBuffer>>>, mut slots: ResMut<LightSlots>) {
    if let Some(mut buffers) = buffers {
        slots.capacity = FIRST_SLOTS;
        let _ = buffers.insert(&ACTOR_LIGHTS, records_buffer(FIRST_SLOTS));
    }
}

fn free_light_slots(mut gone: RemovedComponents<ActorLightRecord>, mut slots: ResMut<LightSlots>) {
    for entity in gone.read() {
        if let Some(slot) = slots.owners.remove(&entity) {
            slots.free.push(slot);
        }
    }
}

fn give_light_slots(mut commands: Commands, mut slots: ResMut<LightSlots>, new: Query<(Entity, Option<&mut MeshTag>), (bevy::ecs::query::With<ActorLightRecord>, Without<LightSlot>)>) {
    for (entity, tag) in new {
        let slot = slots.take(entity);
        let bits = (slot + 1) << SLOT_TAG_SHIFT;
        match tag {
            Some(mut tag) => tag.value = (tag.value & !(u32::MAX << SLOT_TAG_SHIFT)) | bits,
            None => {
                commands.entity(entity).insert(MeshTag::new(bits));
            }
        }
        commands.entity(entity).insert(LightSlot(slot));
    }
}

fn gather_record_writes(
    mut slots: ResMut<LightSlots>,
    mut buffers: Option<ResMut<Assets<ShaderBuffer>>>,
    mut writes: ResMut<RecordWrites>,
    changed: Query<(&ActorLightRecord, &LightSlot), Changed<ActorLightRecord>>,
    all: Query<(&ActorLightRecord, &LightSlot)>,
) {
    writes.writes.clear();
    let grown = slots.used > slots.capacity;
    if grown {
        slots.capacity = slots.used.next_power_of_two();
        if let Some(buffers) = buffers.as_mut() {
            let _ = buffers.insert(&ACTOR_LIGHTS, records_buffer(slots.capacity));
        }
    }
    let records = if grown { all.iter().collect::<Vec<_>>() } else { changed.iter().collect() };
    writes.writes.extend(records.into_iter().map(|(record, slot)| (slot.0, *record)));
    writes.capacity = slots.capacity;
}

fn write_light_records(writes: Res<RecordWrites>, storage: Res<RenderAssets<GpuShaderBuffer>>, queue: Res<RenderQueue>) {
    let Some(gpu) = storage.get(&ACTOR_LIGHTS).filter(|gpu| gpu.buffer.size() as usize >= writes.capacity as usize * record_bytes()) else { return };
    for (slot, record) in &writes.writes {
        queue.write_buffer(&gpu.buffer, (*slot as usize * record_bytes()) as u64, &shader_bytes(record));
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::ecs::world::World;

    use super::*;

    #[test]
    fn a_record_fills_whole_array_strides() {
        assert_eq!(record_bytes() % 16, 0);
    }

    #[test]
    fn a_lit_actor_gets_a_slot_beside_its_projector_bits_and_gives_it_back() {
        let mut world = World::new();
        world.init_resource::<LightSlots>();
        world.init_resource::<RecordWrites>();
        let tagged = world.spawn((ActorLightRecord::default(), MeshTag::new(5))).id();
        let bare = world.spawn(ActorLightRecord::default()).id();
        world.run_system_once(give_light_slots).expect("slots are given");
        let tag = |world: &World, entity| world.get::<MeshTag>(entity).map(|tag| tag.value);
        assert_eq!(tag(&world, tagged), Some((1 << SLOT_TAG_SHIFT) | 5));
        assert_eq!(tag(&world, bare), Some(2 << SLOT_TAG_SHIFT));
        world.run_system_once(gather_record_writes).expect("writes are gathered");
        assert_eq!(world.resource::<RecordWrites>().writes.len(), 2, "new records are written");
        world.entity_mut(tagged).remove::<ActorLightRecord>();
        world.run_system_once(free_light_slots).expect("slots are freed");
        let again = world.spawn(ActorLightRecord::default()).id();
        world.run_system_once(give_light_slots).expect("slots are given");
        assert_eq!(tag(&world, again), Some(1 << SLOT_TAG_SHIFT), "the freed slot is taken first");
    }
}
