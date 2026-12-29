use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::color::Color;
use bevy::ecs::hierarchy::ChildOf;
use bevy::ecs::prelude::{Add, Changed, Commands, Component, Entity, On, Query, ResMut};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::math::Vec3;
use bevy::mesh::{Indices, Mesh, Mesh3d, PrimitiveTopology, VertexAttributeValues};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::transform::components::Transform;
use p2_bevy_assets::to_bevy;
use p2_math::Vector;
use p2_particles::FluidVertex;
use crate::world::scene::{MaterialImages, SectionView};
use crate::world::view::{ActorLook, ActorMaterials};

#[derive(Component)]
pub struct FluidDrawn {
    pub images: MaterialImages,
    pub vertices: Vec<FluidVertex>,
    pub indices: Vec<u32>,
    pub seconds: f32,
    pub bounding_box: Option<(Vector, Vector)>,
}

#[derive(Component)]
struct FluidDraw {
    mesh: Handle<Mesh>,
    bounding_box: Option<Entity>,
}

#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FluidSystems;

pub(crate) struct FluidPlugin;

impl Plugin for FluidPlugin {
    fn build(&self, app: &mut App) {
        app.add_observer(add_fluid_draw).add_systems(PostUpdate, refill_fluids.in_set(FluidSystems));
    }
}

fn add_fluid_draw(
    add: On<Add<FluidDrawn>>,
    mut commands: Commands,
    fluids: Query<(&FluidDrawn, Option<&FluidDraw>)>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ActorMaterials,
) {
    let entity = add.event().entity;
    let Ok((fluid, old)) = fluids.get(entity) else { return };
    if let Some(lines) = old.and_then(|old| old.bounding_box) {
        commands.entity(lines).try_despawn();
    }
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    fill_fluid(&mut mesh, &fluid.vertices, &fluid.indices);
    let mesh = meshes.add(mesh);
    let mut section = SectionView::textured(mesh.clone(), Some(fluid.images.clone()));
    section.no_scene_lights = true;
    section.two_sided = true;
    let material = materials.material(ActorLook::Fluid, &section);
    let bounding_box = fluid.bounding_box.map(|(min, max)| {
        let lines = StandardMaterial { base_color: Color::WHITE, unlit: true, ..StandardMaterial::default() };
        commands.spawn((Mesh3d(meshes.add(box_lines(min, max))), MeshMaterial3d(materials.materials.add(lines)), Transform::default(), ChildOf(entity))).id()
    });
    let mut draw = commands.entity(entity);
    draw.insert((Mesh3d(mesh.clone()), NoFrustumCulling, FluidDraw { mesh, bounding_box }));
    material.insert(&mut draw);
}

fn box_lines(min: Vector, max: Vector) -> Mesh {
    let corners: Vec<[f32; 3]> = (0..8).map(|i| to_bevy([if i & 1 == 0 { min.x } else { max.x }, if i & 2 == 0 { min.y } else { max.y }, if i & 4 == 0 { min.z } else { max.z }])).collect();
    let edges: Vec<u32> = (0..8u32).flat_map(|i| [1, 2, 4].into_iter().filter(move |bit| i & bit == 0).flat_map(move |bit| [i, i | bit])).collect();
    let mut mesh = Mesh::new(PrimitiveTopology::LineList, RenderAssetUsages::default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; corners.len()]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, corners);
    mesh.insert_indices(Indices::U32(edges));
    mesh
}

/// No water skin reads the simulation's height alpha; retail's use of it is (unverified).
fn fill_fluid(mesh: &mut Mesh, vertices: &[FluidVertex], indices: &[u32]) {
    let (positions, normals, colors, uvs, indices): (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 4]>, Vec<[f32; 2]>, Vec<u32>) = if vertices.is_empty() || indices.is_empty() {
        (vec![[0.0; 3]], vec![[0.0, 1.0, 0.0]], vec![[0.0; 4]], vec![[0.0; 2]], vec![0, 0, 0])
    } else {
        (
            vertices.iter().map(|v| to_bevy(v.position)).collect(),
            vertices.iter().map(|v| Vec3::from(to_bevy(v.normal)).normalize_or_zero().to_array()).collect(),
            vec![[1.0; 4]; vertices.len()],
            vertices.iter().map(|v| v.uv).collect(),
            indices.to_vec(),
        )
    };
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, uvs.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32(indices));
}

fn refill_fluid(mesh: &mut Mesh, vertices: &[FluidVertex], indices: &[u32]) {
    if mesh.count_vertices() != vertices.len() {
        fill_fluid(mesh, vertices, indices);
        return;
    }
    if let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION) {
        for (position, v) in positions.iter_mut().zip(vertices) {
            *position = to_bevy(v.position);
        }
    }
    if let Some(VertexAttributeValues::Float32x3(normals)) = mesh.attribute_mut(Mesh::ATTRIBUTE_NORMAL) {
        for (normal, v) in normals.iter_mut().zip(vertices) {
            *normal = Vec3::from(to_bevy(v.normal)).normalize_or_zero().to_array();
        }
    }
}

fn refill_fluids(changed: Query<(&FluidDrawn, &FluidDraw), Changed<FluidDrawn>>, mut meshes: ResMut<Assets<Mesh>>) {
    for (fluid, draw) in &changed {
        if let Some(mut mesh) = meshes.get_mut(&draw.mesh) {
            p2_host::frame_times::mesh_written(p2_host::frame_times::MeshWrite::Fluid);
            refill_fluid(&mut mesh, &fluid.vertices, &fluid.indices);
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/effects/fluids.rs"]
mod tests;
