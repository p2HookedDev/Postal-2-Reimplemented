use bevy::app::{App, Plugin, PostUpdate, Startup};
use bevy::asset::{AssetEventSystems, Assets, Handle, RenderAssetUsages};
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::prelude::{Local, Res, ResMut};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::pbr::{ExtendedMaterial, MaterialExtension, StandardMaterial};
use bevy::render::storage::ShaderBuffer;

use super::book::{LampBuffers, SMALLEST_BUFFER};
use super::{AddedMaterials, AtlasSizeSystems, LampBook};
use crate::lighting::actor_light::HardwareLighting;
use crate::world::blended::OpaqueDecals;
use crate::world::lightmapped::BakedLight;
use crate::world::mesh_light::DynamicLit;
use crate::world::terrain_material::{TerrainLayer, TerrainLayers};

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
                    tiles: self.mover_tiles.clone(),
                    cells: self.direction_cells.clone(),
                    bins: self.decal_bins.clone(),
                }
            }

            fn bind_lamp_buffers(&mut self, buffers: &crate::lighting::lamps::LampBuffers) {
                self.lamp_book.clone_from(&buffers.book);
                self.lamp_lists.clone_from(&buffers.lists);
                self.lamp_states.clone_from(&buffers.states);
                self.mover_tiles.clone_from(&buffers.tiles);
                self.direction_cells.clone_from(&buffers.cells);
                self.decal_bins.clone_from(&buffers.bins);
            }
        }
    };
}
pub(crate) use lamp_bound;

/// Materials default every lamp buffer to `Handle::default()`; this asset makes that handle bindable.
fn add_fallback(buffers: Option<ResMut<Assets<ShaderBuffer>>>) {
    let Some(mut buffers) = buffers else { return };
    let fallback = ShaderBuffer::new(vec![0u8; SMALLEST_BUFFER], RenderAssetUsages::RENDER_WORLD);
    // Only an index id can be stale; this one is a uuid.
    let _ = buffers.insert(&Handle::<ShaderBuffer>::default(), fallback);
}

fn follow_book<E: MaterialExtension + LampBound>(
    book: Res<LampBook>,
    materials: Option<ResMut<Assets<ExtendedMaterial<StandardMaterial, E>>>>,
    mut added: AddedMaterials<ExtendedMaterial<StandardMaterial, E>>,
    mut bound: Local<Option<LampBuffers>>,
) {
    let wanted = book.buffers.clone().filter(|_| book.lamps > 0).unwrap_or_default();
    let moved = book.is_changed() && bound.as_ref() != Some(&wanted);
    let Some(mut materials) = materials else { return };
    added.refresh(moved, &mut materials, |material| material.extension.lamp_buffers() != wanted, |material| material.extension.bind_lamp_buffers(&wanted));
    *bound = Some(wanted);
}

/// The lamp buffers on every lamp-reading material, and the zero buffer they start on.
pub(super) struct LampBuffersPlugin;

impl Plugin for LampBuffersPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Startup, add_fallback);
        app.add_systems(
            PostUpdate,
            (
                follow_book::<BakedLight>,
                follow_book::<DynamicLit>,
                follow_book::<HardwareLighting>,
                follow_book::<TerrainLayers>,
                follow_book::<TerrainLayer>,
                follow_book::<OpaqueDecals>,
            )
                .after(AtlasSizeSystems)
                .before(AssetEventSystems),
        );
    }
}
