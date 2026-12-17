use bevy::app::{App, PostUpdate, Startup};
use bevy::asset::{Asset, AssetEvent, AssetEventSystems, Assets, Handle, RenderAssetUsages};
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::message::{MessageCursor, Messages};
use bevy::ecs::prelude::{Local, Res, ResMut, Resource};
use bevy::ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy::image::Image;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, StandardMaterial};
use bevy::render::storage::ShaderBuffer;
use crate::lighting::actor_light::HardwareLighting;
use crate::world::blended::OpaqueDecals;
use crate::world::lightmapped::BakedLight;
use crate::world::mesh_light::DynamicLit;
use crate::world::terrain_material::{TerrainLayer, TerrainLayers};


use super::book::{LampBuffers, SMALLEST_BUFFER};
use super::{LampAtlas, LampSky};

/// A material extension carrying the four lamp buffers as storage bindings 136-139.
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
                    bins: self.decal_bins.clone(),
                }
            }

            fn bind_lamp_buffers(&mut self, buffers: &crate::lighting::lamps::LampBuffers) {
                self.lamp_book.clone_from(&buffers.book);
                self.lamp_lists.clone_from(&buffers.lists);
                self.lamp_states.clone_from(&buffers.states);
                self.decal_bins.clone_from(&buffers.bins);
            }
        }
    };
}
pub(crate) use lamp_bound;

pub(crate) fn add_fallback(buffers: Option<ResMut<Assets<ShaderBuffer>>>) {
    let Some(mut buffers) = buffers else { return };
    let fallback = ShaderBuffer::new(vec![0u8; SMALLEST_BUFFER], RenderAssetUsages::RENDER_WORLD);
    let _ = buffers.insert(&Handle::<ShaderBuffer>::default(), fallback);
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct LampReads {
    pub(crate) lists: Handle<ShaderBuffer>,
    pub(crate) states: Handle<ShaderBuffer>,
    pub(crate) atlas: Option<Handle<Image>>,
}

pub(crate) trait LampReadsBound: Asset {
    fn lamp_reads(&self) -> LampReads;

    fn bind_lamp_reads(&mut self, reads: &LampReads);
}

fn rebind_lamp_reads<M: LampReadsBound>(atlas: Option<Res<LampAtlas>>, materials: Option<ResMut<Assets<M>>>, mut added: AddedMaterials<M>, mut held: Local<LampReads>) {
    let reads = atlas.map(|atlas| atlas.lamp_reads()).unwrap_or_default();
    let moved = *held != reads;
    *held = reads;
    let Some(mut materials) = materials else { return };
    added.refresh(moved, &mut materials, |material| material.lamp_reads() != *held, |material| material.bind_lamp_reads(&held));
}

pub(crate) fn follow_lamp_reads<M: LampReadsBound>(app: &mut App) {
    app.add_systems(Startup, add_fallback).add_systems(PostUpdate, rebind_lamp_reads::<M>.before(AssetEventSystems));
}

pub(crate) fn material_added<A: Asset>(events: Option<&Messages<AssetEvent<A>>>, cursor: &mut MessageCursor<AssetEvent<A>>) -> bool {
    events.is_some_and(|events| cursor.read(events).fold(false, |added, event| added | matches!(event, AssetEvent::Added { .. })))
}

#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct AddedMaterials<'w, 's, A: Asset> {
    events: Option<Res<'w, Messages<AssetEvent<A>>>>,
    cursor: Local<'s, MessageCursor<AssetEvent<A>>>,
    known: Local<'s, usize>,
}

impl<A: Asset> AddedMaterials<'_, '_, A> {
    pub(crate) fn refresh(&mut self, changed: bool, materials: &mut ResMut<Assets<A>>, stale: impl Fn(&A) -> bool, rewrite: impl Fn(&mut A)) {
        if !changed && materials.len() == *self.known && !material_added(self.events.as_deref(), &mut self.cursor) {
            return;
        }
        *self.known = materials.len();
        let ids: Vec<_> = materials.iter().filter(|&(_, material)| stale(material)).map(|(id, _)| id).collect();
        for id in ids {
            if let Some(mut material) = materials.get_mut(id) {
                rewrite(&mut *material);
            }
        }
    }
}

/// Our shaders replace Bevy's lighting, the only reader of these slots, so the atlas needs no new binding.
#[derive(Clone, Copy)]
pub(crate) enum MaterialSlot {
    Occlusion,
    NormalMap,
    SpecularTint,
}

impl MaterialSlot {
    fn of(self, material: &StandardMaterial) -> Option<&Handle<Image>> {
        match self {
            Self::Occlusion => material.occlusion_texture.as_ref(),
            Self::NormalMap => material.normal_map_texture.as_ref(),
            Self::SpecularTint => material.specular_tint_texture.as_ref(),
        }
    }

    fn of_mut(self, material: &mut StandardMaterial) -> &mut Option<Handle<Image>> {
        match self {
            Self::Occlusion => &mut material.occlusion_texture,
            Self::NormalMap => &mut material.normal_map_texture,
            Self::SpecularTint => &mut material.specular_tint_texture,
        }
    }
}

pub(crate) trait MaterialAtlas: Resource {
    const SLOT: MaterialSlot;

    fn wanted(&self) -> Option<Handle<Image>>;

    fn bound_buffers(&self) -> Option<LampBuffers> {
        None
    }
}

impl MaterialAtlas for LampAtlas {
    const SLOT: MaterialSlot = MaterialSlot::Occlusion;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.bake.as_ref().and_then(|_| self.image.clone())
    }

    fn bound_buffers(&self) -> Option<LampBuffers> {
        let book = self.book.clone().unwrap_or_default();
        Some(if self.lamps > 0 { book } else { LampBuffers { lists: book.lists, states: book.states, ..LampBuffers::default() } })
    }
}

impl MaterialAtlas for LampSky {
    const SLOT: MaterialSlot = MaterialSlot::SpecularTint;

    fn wanted(&self) -> Option<Handle<Image>> {
        self.image.clone()
    }
}

pub(super) fn follow_atlas_binding<A: MaterialAtlas, E: MaterialExtension + LampBound>(
    atlas: Res<A>,
    materials: Option<ResMut<Assets<ExtendedMaterial<StandardMaterial, E>>>>,
    mut added: AddedMaterials<ExtendedMaterial<StandardMaterial, E>>,
    mut bound: Local<(Option<Handle<Image>>, Option<LampBuffers>)>,
) {
    let moved = atlas.is_changed() && {
        let wanted = (atlas.wanted(), atlas.bound_buffers());
        let moved = wanted != *bound;
        *bound = wanted;
        moved
    };
    let Some(mut materials) = materials else { return };
    let (image, book) = &*bound;
    let stale = |material: &ExtendedMaterial<StandardMaterial, E>| A::SLOT.of(&material.base) != image.as_ref() || book.as_ref().is_some_and(|book| material.extension.lamp_buffers() != *book);
    added.refresh(moved, &mut materials, stale, |material| {
        A::SLOT.of_mut(&mut material.base).clone_from(image);
        if let Some(book) = book {
            material.extension.bind_lamp_buffers(book);
        }
    });
}

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct AtlasSizeSystems;

pub(crate) fn follow_atlas<A: MaterialAtlas>(app: &mut App) {
    app.add_systems(
        PostUpdate,
        (
            follow_atlas_binding::<A, BakedLight>,
            follow_atlas_binding::<A, DynamicLit>,
            follow_atlas_binding::<A, HardwareLighting>,
            follow_atlas_binding::<A, TerrainLayers>,
            follow_atlas_binding::<A, TerrainLayer>,
            follow_atlas_binding::<A, OpaqueDecals>,
        )
            .after(AtlasSizeSystems)
            .before(AssetEventSystems),
    );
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
}
