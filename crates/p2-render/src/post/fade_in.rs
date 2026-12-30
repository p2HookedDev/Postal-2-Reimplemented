use std::ops::Range;
use std::sync::{Mutex, PoisonError};

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::VisibilityRange;
use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::ecs::entity::EntityHashSet;
use bevy::material::AlphaMode;
use bevy::mesh::{MeshVertexAttribute, PrimitiveTopology};
use bevy::pbr::{MeshPipelineKey, alpha_mode_pipeline_key};
use bevy::prelude::*;
use bevy::render::mesh::RenderMesh;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{AsBindGroup, Face};
use bevy::render::view::Msaa;
use bevy::render::{Extract, ExtractSchedule, RenderApp};
use rustc_hash::FxHashSet;

use crate::gpu::compiling::{LoadHold, LoadProxies, PROXY_FADE};
use crate::world::components::ActorModel;
use p2_host::settings::{ModernLevel, Settings};
use crate::world::frame_facts::FrameFacts;
use crate::world::mesh_light::MeshLitMaterial;

const SHARE_PER_LEVEL: f32 = 0.025;
const MAX_EYE_OFFSET: f32 = 96.0;
const EYE_OFFSET_STEP: f32 = 16.0;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct FadeInSystems;

pub(crate) struct FadeInPlugin;

impl Plugin for FadeInPlugin {
    fn build(&self, app: &mut App) {
        app.configure_sets(Update, FadeInSystems.after(crate::world::view::SceneViewSystems::Zones).after(crate::modern::ModernGraphicsSystems::Apply))
            .init_resource::<DistantLooks>()
            .add_systems(Update, (fade_by_cull_distance, normals_for_the_dither, prepare_distant_looks).chain().in_set(FadeInSystems));
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render.add_systems(ExtractSchedule, find_distant_looks);
        }
    }
}

#[derive(Component)]
struct Faded;

/// The game measures cull distance from the view target, Bevy's range from the eye; `eye_offset` is the gap.
fn fade_band(cull_distance: f32, level: u8, eye_offset: f32) -> Option<Range<f32>> {
    let share = f32::from(level.min(10)) * SHARE_PER_LEVEL;
    (cull_distance > 0.0 && level > 0).then(|| {
        let band = (cull_distance * share).max(4.0 * eye_offset);
        (cull_distance - band).max(0.0)..cull_distance + eye_offset
    })
}

fn stepped_eye_offset(offset: f32) -> Option<f32> {
    let stepped = (offset / EYE_OFFSET_STEP).ceil() * EYE_OFFSET_STEP;
    (stepped <= MAX_EYE_OFFSET).then_some(stepped)
}

#[derive(Component)]
struct FadeApplied(Option<Range<f32>>);

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
fn fade_by_cull_distance(
    mut commands: Commands,
    settings: Res<Settings>,
    facts: Res<FrameFacts>,
    models: Query<(Entity, &ActorModel, Option<&FadeApplied>)>,
    children: Query<&Children>,
    parents: Query<&ChildOf>,
    joined: Query<Entity, Or<(Changed<ChildOf>, Added<Mesh3d>)>>,
    draws: Query<Option<&VisibilityRange>, With<Mesh3d>>,
    faded: Query<Entity, With<Faded>>,
    applied: Query<Entity, With<FadeApplied>>,
    added: Query<Entity, Added<ActorModel>>,
    mut last: Local<Option<(u8, u32, u32)>>,
) {
    let level = settings.modern_level(ModernLevel::FadeIn);
    let eye_to_view_target = (facts.in_play && level > 0).then(|| facts.eye_to_view_target.unwrap_or(MAX_EYE_OFFSET));
    let Some(eye_offset) = eye_to_view_target.and_then(stepped_eye_offset) else {
        *last = None;
        for entity in &faded {
            commands.entity(entity).remove::<(VisibilityRange, Faded)>();
        }
        for root in &applied {
            commands.entity(root).remove::<FadeApplied>();
        }
        return;
    };
    let joined: EntityHashSet = joined.iter().flat_map(|entity| parents.iter_ancestors(entity)).filter(|&root| models.contains(root)).collect();
    let inputs = (level, eye_offset.to_bits(), facts.cull_version);
    let every_root = last.replace(inputs) != Some(inputs);
    let mut fade = |(root, model, applied): (Entity, &ActorModel, Option<&FadeApplied>)| {
        let cull_distance = facts.cull_distances.get(&model.0).copied().unwrap_or(0.0);
        let band = fade_band(cull_distance, level, eye_offset);
        if applied.is_some_and(|applied| applied.0 == band) && !joined.contains(&root) {
            return;
        }
        commands.entity(root).insert(FadeApplied(band.clone()));
        let wanted = band.map(|end_margin| VisibilityRange { start_margin: 0.0..0.0, end_margin, use_aabb: false });
        for draw in children.iter_descendants(root) {
            let Ok(now) = draws.get(draw) else { continue };
            match &wanted {
                Some(range) if now != Some(range) => {
                    commands.entity(draw).insert((range.clone(), Faded));
                }
                None if faded.contains(draw) => {
                    commands.entity(draw).remove::<(VisibilityRange, Faded)>();
                }
                _ => {}
            }
        }
    };
    if every_root {
        models.iter().for_each(&mut fade);
    } else {
        models.iter_many(joined.iter().copied().chain(&added)).matched().for_each(&mut fade);
    }
}

fn normals_for_the_dither(mut commands: Commands, faded: Query<(), With<Faded>>, cameras: Query<Entity, (With<Camera3d>, With<DepthPrepass>, Without<NormalPrepass>)>) {
    if faded.is_empty() {
        return;
    }
    for camera in &cameras {
        commands.entity(camera).insert(NormalPrepass);
    }
}

const PLAIN_LAYOUT: [MeshVertexAttribute; 3] = [Mesh::ATTRIBUTE_POSITION, Mesh::ATTRIBUTE_NORMAL, Mesh::ATTRIBUTE_UV_0];
const COLORED_LAYOUT: [MeshVertexAttribute; 4] = [Mesh::ATTRIBUTE_POSITION, Mesh::ATTRIBUTE_NORMAL, Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_COLOR];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DistantLayout {
    Plain,
    Colored,
}

impl DistantLayout {
    fn attributes(self) -> &'static [MeshVertexAttribute] {
        match self {
            Self::Plain => &PLAIN_LAYOUT,
            Self::Colored => &COLORED_LAYOUT,
        }
    }

    fn of(mesh: &RenderMesh) -> Option<Self> {
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return None;
        }
        let buffer = &mesh.layout.0;
        [Self::Plain, Self::Colored].into_iter().find(|layout| {
            let expected = layout.attributes();
            buffer.attribute_ids().iter().copied().eq(expected.iter().map(|a| a.id))
                && buffer.layout().attributes.iter().map(|a| a.format).eq(expected.iter().map(|a| a.format))
        })
    }
}

// Only the render world still has the layout after a render-only mesh gives up its vertices.
#[derive(Resource, Default)]
struct DistantLooks(Mutex<Vec<(DistantLayout, Handle<MeshLitMaterial>)>>);

type DistantLookKey = (DistantLayout, <MeshLitMaterial as AsBindGroup>::Data, MeshPipelineKey);

fn distant_look(layout: DistantLayout, material: &MeshLitMaterial) -> Option<DistantLookKey> {
    let (alpha_mode, extension) = (material.base.alpha_mode, &material.extension);
    let measured = match (layout, alpha_mode, material.base.cull_mode) {
        (DistantLayout::Plain, AlphaMode::Opaque | AlphaMode::Premultiplied, Some(Face::Back)) => true,
        (DistantLayout::Plain | DistantLayout::Colored, AlphaMode::Mask(cutoff), None) => cutoff <= 1.0,
        _ => false,
    };
    let supported = measured
        && !extension.sky
        && extension.pass.blend.is_none()
        && !extension.pass.no_depth_test
        && !extension.pass.wire
        && extension.layers.stage_role().is_none();
    supported.then(|| (layout, material.bind_group_data(), alpha_mode_pipeline_key(alpha_mode, &Msaa::Off)))
}

fn find_distant_looks(
    hold: Extract<Option<Res<LoadHold>>>,
    settings: Extract<Option<Res<Settings>>>,
    looks: Extract<Res<DistantLooks>>,
    props: Extract<Query<(&Mesh3d, &MeshMaterial3d<MeshLitMaterial>), With<Faded>>>,
    materials: Extract<Option<Res<Assets<MeshLitMaterial>>>>,
    meshes: Option<Res<RenderAssets<RenderMesh>>>,
    mut seen: Local<FxHashSet<DistantLookKey>>,
) {
    if hold.as_ref().is_none_or(|hold| !hold.fades(settings.as_deref())) {
        seen.clear();
        return;
    }
    let (Some(materials), Some(meshes)) = (materials.as_ref(), meshes) else { return };
    for (mesh, material) in props.iter() {
        let Some(layout) = meshes.get(&mesh.0).and_then(DistantLayout::of) else { continue };
        if materials.get(&material.0).and_then(|material| distant_look(layout, material)).is_some_and(|look| seen.insert(look)) {
            looks.0.lock().unwrap_or_else(PoisonError::into_inner).push((layout, material.0.clone()));
        }
    }
}

fn prepare_distant_looks(
    mut commands: Commands,
    hold: Option<Res<LoadHold>>,
    settings: Option<Res<Settings>>,
    mut looks: ResMut<DistantLooks>,
    mut proxies: Local<LoadProxies>,
    meshes: Option<ResMut<Assets<Mesh>>>,
) {
    let fading = hold.is_some_and(|hold| hold.fades(settings.as_deref()));
    proxies.needed(&mut commands, fading);
    let found = std::mem::take(looks.0.get_mut().unwrap_or_else(PoisonError::into_inner));
    let Some(mut meshes) = meshes.filter(|_| fading) else { return };
    for (layout, material) in found {
        let mut triangle = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]])
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 1.0, 0.0]])
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0f32; 2]]);
        if layout == DistantLayout::Colored {
            triangle.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]]);
        }
        let proxy = proxies.add(&mut commands, &mut meshes, triangle, material);
        commands.entity(proxy).insert(PROXY_FADE);
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/post/fade_in.rs"]
mod tests;
