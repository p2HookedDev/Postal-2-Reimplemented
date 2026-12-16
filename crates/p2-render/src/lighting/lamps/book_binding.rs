use bevy::app::{App, PostUpdate, Startup};
use bevy::asset::{Asset, AssetEventSystems, Assets, Handle, RenderAssetUsages};
use bevy::ecs::prelude::{Local, Res, ResMut};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::image::Image;
use bevy::render::storage::ShaderBuffer;

use super::book::{LampBuffers, SMALLEST_BUFFER};
use super::{AddedMaterials, LampAtlas};

/// A material extension carrying the six lamp buffers as storage bindings 136-141.
pub(crate) trait LampBound {
    fn lamp_buffers(&self) -> LampBuffers;

    fn bind_lamp_buffers(&mut self, buffers: &LampBuffers);
}

macro_rules! lamp_bound {
    ($name:ident) => {
        impl crate::lighting::lamps::LampBound for $name {
            fn lamp_buffers(&self) -> crate::lighting::lamps::LampBuffers {
                crate::lighting::lamps::LampBuffers {
                    book: self.lamp_book.clone(),
                    lists: self.lamp_lists.clone(),
                    states: self.lamp_states.clone(),
                    screen_tiles: self.screen_tiles.clone(),
                    screen_blocks: self.screen_blocks.clone(),
                    bins: self.decal_bins.clone(),
                }
            }

            fn bind_lamp_buffers(&mut self, buffers: &crate::lighting::lamps::LampBuffers) {
                self.lamp_book.clone_from(&buffers.book);
                self.lamp_lists.clone_from(&buffers.lists);
                self.lamp_states.clone_from(&buffers.states);
                self.screen_tiles.clone_from(&buffers.screen_tiles);
                self.screen_blocks.clone_from(&buffers.screen_blocks);
                self.decal_bins.clone_from(&buffers.bins);
            }
        }
    };
}
pub(crate) use lamp_bound;

/// Materials default every lamp buffer to `Handle::default()`; this asset makes that handle bindable.
pub(crate) fn add_fallback(buffers: Option<ResMut<Assets<ShaderBuffer>>>) {
    let Some(mut buffers) = buffers else { return };
    let fallback = ShaderBuffer::new(vec![0u8; SMALLEST_BUFFER], RenderAssetUsages::RENDER_WORLD);
    // Only an index id can be stale; this one is a uuid.
    let _ = buffers.insert(&Handle::<ShaderBuffer>::default(), fallback);
}

/// What the sun's lookup in the page pool reads: the page tables in the lists, the states and the pool's atlas.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct PoolReads {
    pub(crate) lists: Handle<ShaderBuffer>,
    pub(crate) states: Handle<ShaderBuffer>,
    pub(crate) atlas: Option<Handle<Image>>,
}

/// A material that looks the sun up in the page pool through bindings of its own, not the six lamp buffers.
pub(crate) trait PoolBound: Asset {
    fn pool_reads(&self) -> PoolReads;

    fn bind_pool(&mut self, reads: &PoolReads);
}

fn follow_pool_reads<M: PoolBound>(atlas: Option<Res<LampAtlas>>, materials: Option<ResMut<Assets<M>>>, mut added: AddedMaterials<M>, mut held: Local<PoolReads>) {
    let reads = atlas.map(|atlas| atlas.pool_reads()).unwrap_or_default();
    let moved = *held != reads;
    *held = reads;
    let Some(mut materials) = materials else { return };
    added.refresh(moved, &mut materials, |material| material.pool_reads() != *held, |material| material.bind_pool(&held));
}

/// Keeps a material on the map's pool, and on the fallback buffer where no lamps plugin or pool is.
pub(crate) fn follow_pool<M: PoolBound>(app: &mut App) {
    app.add_systems(Startup, add_fallback).add_systems(PostUpdate, follow_pool_reads::<M>.before(AssetEventSystems));
}

#[cfg(test)]
mod tests {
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
    fn a_map_without_lamps_binds_its_sun_squares_page_tables_and_states_but_no_lamp_book_screen_or_decal_bins() {
        let buffer = |id: u128| Handle::Uuid(Uuid::from_u128(id), PhantomData);
        let book = LampBuffers { book: buffer(1), lists: buffer(2), states: buffer(3), screen_tiles: buffer(4), screen_blocks: buffer(5), bins: buffer(6) };
        let atlas = LampAtlas { bake: Some(Arc::new(lamp_bake(&[], 0, &[], &[]))), book: Some(book), image: Some(Handle::Uuid(Uuid::from_u128(7), PhantomData)), ..LampAtlas::default() };
        let LampBuffers { lists, states, .. } = atlas.book.clone().unwrap_or_default();
        let reads = PoolReads { lists: lists.clone(), states: states.clone(), atlas: atlas.image.clone() };
        assert_eq!(atlas.pool_reads(), reads);
        assert_eq!(atlas.bound_buffers(), Some(LampBuffers { lists, states, ..LampBuffers::default() }));
        let lit = LampAtlas { lamps: 2, ..atlas.clone() };
        assert_eq!(lit.bound_buffers(), atlas.book);
        let mut world = World::new();
        world.insert_resource(atlas);
        world.init_resource::<Assets<ParticleMaterial>>();
        let handle = world.resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::sprite(Handle::default(), SpriteBlend::Alpha));
        world.run_system_once(follow_pool_reads::<ParticleMaterial>).expect("the pool follow runs");
        assert_eq!(world.resource::<Assets<ParticleMaterial>>().get(&handle).map(PoolBound::pool_reads), Some(reads));
    }
}
