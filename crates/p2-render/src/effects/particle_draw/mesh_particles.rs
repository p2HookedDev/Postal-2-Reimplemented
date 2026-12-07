use bevy::asset::Handle;
use bevy::camera::visibility::Visibility;
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{ChildOf, Commands, Component, Query, With, Without};
use bevy::material::AlphaMode;
use bevy::math::{Mat4, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::StandardMaterial;
use bevy::transform::components::Transform;
use p2_bevy_assets::{rotator_matrix, unreal_to_bevy};
use p2_particles::{EmitterProperties, MeshParticle};
use rustc_hash::FxHashMap;

use crate::world::components::OverlaySlot;
use crate::lighting::lamps::Lamp;
use crate::effects::particle_frame::DrawnActor;
use crate::world::scene::SectionView;
use crate::world::translucent_order::TranslucentDraw;
use crate::world::view::{SectionMaterial, alpha_key, cull_for};
use super::ParticleAssets;

#[derive(Component)]
pub struct PoolSlot;

#[derive(PartialEq, Eq, Hash)]
pub(super) struct PoolMaterialKey {
    material: String,
    alpha: (std::mem::Discriminant<AlphaMode>, u32),
    two_sided: bool,
}

pub(super) struct MeshPool {
    sections: Vec<(Handle<Mesh>, SectionMaterial)>,
    slots: Vec<Vec<Entity>>,
    shown: usize,
}

fn mesh_transform(particle: &MeshParticle) -> Transform {
    let turn = rotator_matrix(particle.frame) * rotator_matrix(particle.spin);
    unreal_to_bevy(Mat4::from_translation(Vec3::from_array(particle.location.into())) * turn * Mat4::from_scale(Vec3::from_array(particle.size.into())))
}

impl MeshPool {
    pub(super) fn new(sections: &[SectionView], props: &EmitterProperties, assets: &mut ParticleAssets, own: &mut FxHashMap<PoolMaterialKey, SectionMaterial>) -> Self {
        let sections = sections
            .iter()
            .map(|section| {
                if !props.use_mesh_blend_mode {
                    return (section.mesh.clone(), assets.shared.section(&mut assets.materials, &mut assets.animated, section, props));
                }
                let two_sided = section.two_sided || props.render_two_sided;
                let alpha_mode = section.alpha_mode;
                let key = PoolMaterialKey { material: section.material_key(), alpha: alpha_key(alpha_mode), two_sided };
                let material = own.entry(key).or_insert_with(|| {
                    let material = SectionMaterial::Standard(assets.standard_materials.add(StandardMaterial {
                        base_color_texture: section.texture.clone(),
                        alpha_mode,
                        unlit: true,
                        double_sided: two_sided,
                        cull_mode: cull_for(two_sided),
                        ..Default::default()
                    }));
                    assets.animated.watch(&material, section, section.texture.as_ref().map(Handle::id));
                    material
                });
                (section.mesh.clone(), material.clone())
            })
            .collect();
        Self { sections, slots: Vec::new(), shown: 0 }
    }

    pub(super) fn slots(&self) -> impl Iterator<Item = Entity> {
        self.slots.iter().flatten().copied()
    }

    pub(super) fn place(&mut self, commands: &mut Commands, placed: &mut Query<&mut Transform, (With<PoolSlot>, Without<Lamp>)>, actor: &DrawnActor, order: u32, particles: &[MeshParticle]) {
        let shown = particles.len();
        while self.slots.len() < shown {
            let layer = OverlaySlot(actor.overlay);
            let at = particles.get(self.slots.len()).map_or_else(Transform::default, mesh_transform);
            let slot: Vec<Entity> = (self.sections.iter())
                .map(|(mesh, material)| {
                    let section = (Mesh3d(mesh.clone()), at, Visibility::Hidden, PoolSlot);
                    let mut entity = commands.spawn((section, layer, TranslucentDraw::Part { actor: actor.parent, order }, ChildOf(actor.parent)));
                    material.insert(&mut entity);
                    entity.id()
                })
                .collect();
            self.slots.push(slot);
        }
        for (index, slot) in self.slots.iter().enumerate() {
            let now = index < shown;
            let visibility = (now != (index < self.shown)).then_some(if now { Visibility::Inherited } else { Visibility::Hidden });
            let transform = particles.get(index).filter(|_| now).map(mesh_transform);
            for &entity in slot {
                if let Some(transform) = transform
                    && let Ok(mut at) = placed.get_mut(entity)
                {
                    at.set_if_neq(transform);
                }
                if let Some(visibility) = visibility {
                    commands.entity(entity).insert(visibility);
                }
            }
        }
        self.shown = shown;
    }
}
