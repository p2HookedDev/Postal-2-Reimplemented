use bevy::app::{App, Plugin, Update};
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::ecs::prelude::{Commands, Component, Insert, On, Query, ResMut};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::ecs::system::Local;
use bevy::image::Image;
use bevy::math::{Quat, Vec3};
use bevy::mesh::{Indices, Mesh, Mesh3d, PrimitiveTopology};
use bevy::pbr::MeshMaterial3d;
use bevy::transform::components::Transform;
use p2_assets::Blending;
use p2_math::Vector;
use p2_handoff::ERenderStyle;
use crate::world::components::{FollowActor, SceneView};
use crate::effects::particle_material::{ParticleMaterial, ParticleMaterials, sprite_blend};

#[derive(Component, Clone, PartialEq)]
pub struct SpriteLook {
    pub image: Handle<Image>,
    pub blending: Option<Blending>,
    pub style: Option<ERenderStyle>,
    pub texels: f32,
}

impl SpriteLook {
    pub fn faced(&self, translation: Vec3, rotation: Quat, scale: Vector) -> Transform {
        Transform { translation, rotation, scale: Vec3::new(self.texels * scale.x, self.texels * scale.y, 1.0) }
    }
}

#[derive(bevy::ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SpriteSystems;

pub(crate) struct SpritePlugin;

impl Plugin for SpritePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ParticleMaterials>().add_observer(add_sprite_quad).add_systems(Update, face_sprites.in_set(SpriteSystems));
    }
}

fn add_sprite_quad(
    insert: On<Insert<SpriteLook>>,
    mut commands: Commands,
    looks: Query<&SpriteLook>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ParticleMaterial>>,
    mut shared: ResMut<ParticleMaterials>,
    mut quad: Local<Option<Handle<Mesh>>>,
) {
    let entity = insert.event().entity;
    let Ok(look) = looks.get(entity) else { return };
    let quad = quad.get_or_insert_with(|| meshes.add(sprite_quad())).clone();
    let material = shared.get_or_add(&mut materials, ParticleMaterial::sprite(look.image.clone(), sprite_blend(look.blending, look.style)));
    commands.entity(entity).insert((Mesh3d(quad), MeshMaterial3d(material)));
}

/// Corners are `Location +/- X +/- Y`; which camera axis is up is (unverified).
pub(crate) fn sprite_quad() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    let uvs = vec![[0.0f32, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[-0.5f32, 0.5, 0.0], [0.5, 0.5, 0.0], [0.5, -0.5, 0.0], [-0.5, -0.5, 0.0]]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0f32, 0.0, 1.0]; 4]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; 4]);
    mesh.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
    mesh
}

fn face_sprites(views: Query<&SceneView>, mut sprites: Query<(&SpriteLook, &FollowActor, &mut Transform)>) {
    let Some(view) = views.iter().next() else { return };
    for (look, follow, mut transform) in &mut sprites {
        let faced = look.faced(transform.translation, view.rotation, follow.scale);
        if *transform != faced {
            *transform = faced;
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/effects/sprites.rs"]
mod tests;
