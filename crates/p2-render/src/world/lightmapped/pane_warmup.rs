use std::any::TypeId;
use std::collections::hash_map::Entry;
use std::sync::Arc;

use bevy::app::App;
use bevy::asset::Assets;
use bevy::camera::visibility::{RenderLayers, VisibilityRange};
use bevy::core_pipeline::core_3d::Transparent3d;
use bevy::ecs::change_detection::{DetectChanges, Mut};
use bevy::ecs::prelude::{Entity, IntoScheduleConfigs, Query, QueryState, Res, ResMut, Resource, With, World};
use bevy::material::key::{ErasedMaterialKey, ErasedMaterialPipelineKey, ErasedMeshPipelineKey};
use bevy::material::{AlphaMode, MaterialProperties};
use bevy::mesh::{Mesh3d, MeshVertexBufferLayoutRef};
use bevy::pbr::{Lightmap, MeshMaterial3d, MeshPipelineKey, PreparedMaterial, ViewKeyCache, alpha_mode_pipeline_key, base_specialize};
use bevy::render::camera::ExtractedCamera;
use bevy::render::erased_render_asset::ErasedRenderAssets;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_phase::ViewSortedRenderPhases;
use bevy::render::render_resource::AsBindGroup;
use bevy::render::view::{ExtractedView, Msaa};
use bevy::render::{Extract, ExtractSchedule, GpuResourceAppExt, Render, RenderApp, RenderSystems};
use p2_host::settings::Settings;
use rustc_hash::FxHashMap;

use super::LightmappedMaterial;
use crate::hud::menu_background::MenuBackground;

#[derive(PartialEq, Eq, Hash)]
struct PaneVariant {
    layout: MeshVertexBufferLayoutRef,
    mesh: MeshPipelineKey,
    material: ErasedMaterialKey,
}

struct Pane {
    layers: RenderLayers,
    properties: Arc<MaterialProperties>,
}

#[derive(Resource, Default)]
struct PaneWarmup {
    panes: FxHashMap<PaneVariant, Pane>,
    warmed: Vec<(MeshPipelineKey, RenderLayers)>,
    unready: Vec<Entity>,
}

pub(super) fn build(app: &mut App) {
    let Some(render) = app.get_sub_app_mut(RenderApp) else { return };
    render
        .init_gpu_resource::<PaneWarmup>()
        .add_systems(ExtractSchedule, gather_panes)
        .add_systems(Render, warm_panes.in_set(RenderSystems::Queue).run_if(|warmup: Res<PaneWarmup>| !warmup.panes.is_empty()));
}

type Surface<'a> = (Entity, &'a Mesh3d, &'a MeshMaterial3d<LightmappedMaterial>, &'a Lightmap, Option<&'a VisibilityRange>, Option<&'a RenderLayers>);

/// Bevy specializes a surface once a view sees it, so after a mode switch an unseen pane would miss its first frames.
fn gather_panes(
    background: Extract<Option<Res<MenuBackground>>>,
    settings: Extract<Option<Res<Settings>>>,
    surfaces: Extract<Query<Surface<'static>>>,
    materials: Extract<Res<Assets<LightmappedMaterial>>>,
    meshes: Res<RenderAssets<RenderMesh>>,
    prepared: Res<ErasedRenderAssets<PreparedMaterial>>,
    mut warmup: ResMut<PaneWarmup>,
) {
    if !matches!(background.as_deref(), Some(MenuBackground::Hold { .. })) {
        if !warmup.panes.is_empty() || !warmup.unready.is_empty() {
            *warmup = PaneWarmup::default();
        }
        return;
    }
    let scan = background.as_ref().is_some_and(DetectChanges::is_changed) || settings.as_ref().is_some_and(DetectChanges::is_changed);
    if scan {
        *warmup = PaneWarmup::default();
    } else if warmup.unready.is_empty() {
        return;
    }
    let PaneWarmup { panes, warmed, unready } = &mut *warmup;
    let pending = std::mem::take(unready);
    let mut gather = |(entity, mesh, material, lightmap, range, layers): Surface<'_>| {
        let Some(look) = materials.get(&material.0) else {
            unready.push(entity);
            return;
        };
        let alpha_mode = look.base.alpha_mode;
        if !matches!(alpha_mode, AlphaMode::Blend | AlphaMode::Premultiplied | AlphaMode::Add | AlphaMode::Multiply) {
            return;
        }
        let (Some(mesh), Some(ready)) = (meshes.get(&mesh.0), prepared.get(material.0.id())) else {
            unready.push(entity);
            return;
        };
        let mut key = MeshPipelineKey::from_bits_retain(mesh.key_bits.bits()) | alpha_mode_pipeline_key(alpha_mode, &Msaa::Off) | MeshPipelineKey::LIGHTMAPPED;
        key.set(MeshPipelineKey::LIGHTMAP_BICUBIC_SAMPLING, lightmap.bicubic_sampling);
        key.set(MeshPipelineKey::VISIBILITY_RANGE_DITHER, range.is_some_and(|range| !range.is_abrupt()));
        let variant = PaneVariant { layout: mesh.layout.clone(), mesh: key, material: ErasedMaterialKey::new(look.bind_group_data()) };
        let layers = layers.cloned().unwrap_or_default();
        match panes.entry(variant) {
            Entry::Occupied(mut known) => {
                let joined = known.get().layers.union(&layers);
                if joined == known.get().layers {
                    return;
                }
                known.get_mut().layers = joined;
            }
            Entry::Vacant(free) => {
                free.insert(Pane { layers, properties: ready.properties.clone() });
            }
        }
        warmed.clear();
    };
    if scan {
        surfaces.iter().for_each(gather);
    } else {
        for entity in pending {
            if let Ok(surface) = surfaces.get(entity) {
                gather(surface);
            }
        }
    }
}

fn warm_panes(world: &mut World, views: &mut QueryState<(&ExtractedView, Option<&RenderLayers>), With<ExtractedCamera>>) {
    world.resource_scope(|world, mut warmup: Mut<PaneWarmup>| {
        let PaneWarmup { panes, warmed, .. } = &mut *warmup;
        let (Some(keys), Some(phases)) = (world.get_resource::<ViewKeyCache>(), world.get_resource::<ViewSortedRenderPhases<Transparent3d>>()) else { return };
        // Some view features reach the key a frame after the switch, so each new key is warmed as it appears.
        let fresh: Vec<_> = views
            .iter(world)
            .filter(|(view, _)| phases.contains_key(&view.retained_view_entity))
            .filter_map(|(view, layers)| Some((*keys.get(&view.retained_view_entity)?, layers.cloned().unwrap_or_default())))
            .filter(|view| !warmed.contains(view))
            .collect();
        for (view_key, layers) in &fresh {
            for (variant, pane) in panes.iter().filter(|(_, pane)| pane.layers.intersects(layers)) {
                let key = ErasedMaterialPipelineKey {
                    type_id: TypeId::of::<LightmappedMaterial>(),
                    mesh_key: ErasedMeshPipelineKey::new(*view_key | variant.mesh),
                    material_key: variant.material.clone(),
                };
                if let Err(error) = base_specialize(world, key, &variant.layout, &pane.properties) {
                    bevy::log::error!("see-through lightmapped surface: {error}");
                }
            }
        }
        warmed.extend(fresh);
    });
}
