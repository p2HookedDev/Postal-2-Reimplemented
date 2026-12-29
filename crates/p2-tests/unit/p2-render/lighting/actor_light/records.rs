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
