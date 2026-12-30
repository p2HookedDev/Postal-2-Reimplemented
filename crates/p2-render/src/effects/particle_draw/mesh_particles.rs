use bevy::asset::Handle;
use bevy::color::Color;
use bevy::camera::visibility::Visibility;
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::entity::Entity;
use bevy::ecs::prelude::{ChildOf, Commands, Component, Query, With, Without};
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
use crate::world::shader_layers::SkinColor;
use crate::world::translucent_order::TranslucentDraw;
use crate::world::view::{MaterialId, SceneLights, SectionMaterial, flat_material, section_standard};
use super::ParticleAssets;

#[derive(Component)]
pub struct PoolSlot;

pub(super) struct MeshPool {
    sections: Vec<(Handle<Mesh>, SectionMaterial)>,
    slots: Vec<Vec<Entity>>,
    shown: usize,
    tints: Option<Vec<Vec<SectionMaterial>>>,
}

fn modulated(base: Color, [r, g, b, a]: [u8; 4]) -> Color {
    let (base, particle) = (base.to_linear(), Color::srgba_u8(r, g, b, a).to_linear());
    Color::linear_rgba(base.red * particle.red, base.green * particle.green, base.blue * particle.blue, base.alpha * particle.alpha)
}

fn tinted_copy(base: &SectionMaterial, assets: &mut ParticleAssets) -> SectionMaterial {
    let copy = match base {
        SectionMaterial::Standard(handle) => assets.standard_materials.get(handle).cloned().map(|material| SectionMaterial::Standard(assets.standard_materials.add(material))),
        SectionMaterial::Blended(handle) => assets.blended.get(handle).cloned().map(|material| SectionMaterial::Blended(assets.blended.add(material))),
        _ => None,
    };
    let Some(copy) = copy else { return base.clone() };
    assets.animated.alias(MaterialId::from(base), MaterialId::from(&copy));
    copy
}

fn base_color(material: &SectionMaterial, assets: &ParticleAssets) -> Option<Color> {
    match material {
        SectionMaterial::Standard(handle) => assets.standard_materials.get(handle).map(|material| material.base_color),
        SectionMaterial::Blended(handle) => assets.blended.get(handle).map(|material| material.base.base_color),
        _ => None,
    }
}

fn set_base_color(material: &SectionMaterial, color: Color, assets: &mut ParticleAssets) {
    match material {
        SectionMaterial::Standard(handle) => {
            if let Some(mut material) = assets.standard_materials.get_mut(handle) {
                material.base_color = color;
            }
        }
        SectionMaterial::Blended(handle) => {
            if let Some(mut material) = assets.blended.get_mut(handle) {
                material.base.base_color = color;
            }
        }
        _ => {}
    }
}

fn mesh_transform(particle: &MeshParticle) -> Transform {
    let turn = rotator_matrix(particle.frame) * rotator_matrix(particle.spin);
    unreal_to_bevy(Mat4::from_translation(Vec3::from_array(particle.location.into())) * turn * Mat4::from_scale(Vec3::from_array(particle.size.into())))
}

impl MeshPool {
    pub(super) fn new(sections: &[SectionView], props: &EmitterProperties, assets: &mut ParticleAssets, own: &mut FxHashMap<(String, bool, bool), SectionMaterial>) -> Self {
        let sections = sections
            .iter()
            .map(|section| {
                if !props.use_mesh_blend_mode {
                    return (section.mesh.clone(), assets.shared.section(&mut assets.materials, &mut assets.animated, section, props));
                }
                // The saved section identifies the pool. The switch may already show another pass.
                let material = own.entry((section.material_key(), props.use_particle_color, props.disable_fogging)).or_insert_with(|| {
                    let current = assets.animated.switched_section(section);
                    let modifier = props.use_particle_color.then_some(SkinColor::DEFAULT_MODIFIER);
                    let section = current.as_ref().unwrap_or(section).under_skin(modifier);
                    let standard = StandardMaterial { fog_enabled: !props.disable_fogging, ..section_standard(&section, SceneLights::Ignored) };
                    let material = flat_material(&section, standard, &mut assets.standard_materials, &mut assets.blended);
                    assets.animated.watch(&material, &section, section.texture.as_ref());
                    material
                });
                (section.mesh.clone(), material.clone())
            })
            .collect();
        Self { sections, slots: Vec::new(), shown: 0, tints: (props.use_mesh_blend_mode && props.use_particle_color).then(Vec::new) }
    }

    pub(super) fn matches(&self, source: &Self) -> bool {
        self.tints.is_some() == source.tints.is_some() && self.sections == source.sections
    }

    pub(super) fn unplaced(&self) -> Self {
        Self { sections: self.sections.clone(), slots: Vec::new(), shown: 0, tints: self.tints.as_ref().map(|_| Vec::new()) }
    }

    pub(super) fn slots(&self) -> impl Iterator<Item = Entity> {
        self.slots.iter().flatten().copied()
    }

    pub(super) fn place(&mut self, commands: &mut Commands, placed: &mut Query<&mut Transform, (With<PoolSlot>, Without<Lamp>)>, actor: &DrawnActor, order: u32, particles: &[MeshParticle], assets: &mut ParticleAssets) {
        let shown = particles.len();
        while self.slots.len() < shown {
            let layer = OverlaySlot(actor.overlay);
            let at = particles.get(self.slots.len()).map_or_else(Transform::default, mesh_transform);
            let tinted = self.tints.is_some();
            let materials: Vec<SectionMaterial> = self.sections.iter().map(|(_, base)| if tinted { tinted_copy(base, assets) } else { base.clone() }).collect();
            let slot: Vec<Entity> = (self.sections.iter().zip(&materials))
                .map(|((mesh, _), material)| {
                    let section = (Mesh3d(mesh.clone()), at, Visibility::Hidden, PoolSlot);
                    let mut entity = commands.spawn((section, layer, TranslucentDraw::Part { actor: actor.parent, order }, ChildOf(actor.parent)));
                    material.insert(&mut entity);
                    entity.id()
                })
                .collect();
            if let Some(tints) = &mut self.tints {
                tints.push(materials);
            }
            self.slots.push(slot);
        }
        for (copies, particle) in self.tints.iter().flatten().zip(particles) {
            for ((_, base), copy) in self.sections.iter().zip(copies) {
                let Some(color) = base_color(base, assets).map(|base| modulated(base, particle.color)) else { continue };
                if copy != base && base_color(copy, assets) != Some(color) {
                    set_base_color(copy, color, assets);
                }
            }
        }
        for (index, slot) in self.slots.iter().take(shown.max(self.shown)).enumerate() {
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
