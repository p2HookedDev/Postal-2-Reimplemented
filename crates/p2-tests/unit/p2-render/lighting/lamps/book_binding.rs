use std::marker::PhantomData;
use std::sync::Arc;

use bevy::asset::uuid::Uuid;
use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;

use super::*;
use crate::effects::particle_material::{ParticleMaterial, SpriteBlend};
use crate::lighting::lamps::MaterialAtlas;
use crate::lighting::lamps::atlas::lamp_bake;

#[test]
fn a_map_without_lamps_binds_its_lists_and_states_but_no_lamp_book_or_decal_bins() {
    let buffer = |id: u128| Handle::Uuid(Uuid::from_u128(id), PhantomData);
    let book = LampBuffers { book: buffer(1), lists: buffer(2), states: buffer(3), bins: buffer(6) };
    let atlas = LampAtlas { bake: Some(Arc::new(lamp_bake(&[], 0, &[], &[]))), book: Some(book), image: Some(Handle::Uuid(Uuid::from_u128(7), PhantomData)), ..LampAtlas::default() };
    let LampBuffers { lists, states, .. } = atlas.book.clone().unwrap_or_default();
    let reads = LampReads { lists: lists.clone(), states: states.clone(), atlas: atlas.image.clone() };
    assert_eq!(atlas.lamp_reads(), reads);
    assert_eq!(atlas.bound_buffers(), Some(LampBuffers { lists, states, ..LampBuffers::default() }));
    let lit = LampAtlas { lamps: 2, ..atlas.clone() };
    assert_eq!(lit.bound_buffers(), atlas.book);
    let mut world = World::new();
    world.insert_resource(atlas);
    world.init_resource::<Assets<ParticleMaterial>>();
    let handle = world.resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::sprite(Handle::default(), SpriteBlend::Alpha));
    world.run_system_once(rebind_lamp_reads::<ParticleMaterial>).expect("the lamp reads follow runs");
    assert_eq!(world.resource::<Assets<ParticleMaterial>>().get(&handle).map(LampReadsBound::lamp_reads), Some(reads));
}
