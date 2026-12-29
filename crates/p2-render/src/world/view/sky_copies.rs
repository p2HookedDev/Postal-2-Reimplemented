use super::*;
use std::collections::hash_map::Entry;
use bevy::asset::{Asset, AssetEvent, AssetId};
use bevy::camera::visibility::{InheritedVisibility, NoFrustumCulling};
use bevy::ecs::message::MessageReader;
use bevy::ecs::prelude::Local;
use bevy::ecs::system::ParamSet;
use bevy::math::{Affine3A, Mat4};
use bevy::mesh::MeshTag;
use bevy::mesh::skinning::SkinnedMesh;
use bevy::pbr::Material;
use rustc_hash::FxHashSet;

use crate::lighting::actor_light::ActorLitMaterial;
use crate::effects::particle_material::ParticleMaterial;
use crate::world::translucent_order::TranslucentDraw;

#[derive(Component)]
pub(super) struct InSky;

#[derive(Component)]
#[relationship(relationship_target = SkyCopies)]
pub(super) struct SkyCopyOf(Entity);

#[derive(Component)]
#[relationship_target(relationship = SkyCopyOf, linked_spawn)]
pub(super) struct SkyCopies(Vec<Entity>);

type Draw = (
    Entity,
    &'static Mesh3d,
    &'static Visibility,
    &'static InheritedVisibility,
    Has<InSky>,
    Option<&'static SkyCopies>,
    Option<&'static MeshTag>,
    Option<&'static TranslucentDraw>,
    Option<&'static SkinnedMesh>,
    Has<NoFrustumCulling>,
);

#[derive(SystemParam)]
pub(super) struct SkyDraws<'w, 's> {
    draws: Query<'w, 's, Draw, (Or<(With<InSky>, With<SkyCopies>)>, Without<SkyCopyOf>)>,
    chain: Query<'w, 's, (&'static Transform, Option<&'static ChildOf>), Without<SkyCopyOf>>,
    copies: Query<'w, 's, (&'static mut Transform, &'static mut Visibility, &'static mut Mesh3d, Option<&'static mut MeshTag>), With<SkyCopyOf>>,
    root: Query<'w, 's, &'static Transform, (With<SkyRoot>, Without<SkyCopyOf>)>,
    joints: Query<'w, 's, (Entity, &'static SkyCopies), (Without<Mesh3d>, Without<SkyCopyOf>)>,
    joint_copies: Query<'w, 's, &'static mut Transform, (With<SkyCopyOf>, Without<Mesh3d>)>,
}

pub(super) fn show_sky(facts: Res<FrameFacts>, mut roots: Query<&mut Visibility, With<SkyRoot>>) {
    let shown = if p2_handoff::show_bit_on(facts.show_flags, p2_handoff::SHOW_SKY) { Visibility::Inherited } else { Visibility::Hidden };
    for mut root in &mut roots {
        root.set_if_neq(shown);
    }
}

pub(super) fn show_terrain(
    facts: Res<FrameFacts>,
    mut sections: Query<&mut Visibility, Or<(With<MeshMaterial3d<TerrainMaterial>>, With<MeshMaterial3d<TerrainLayerMaterial>>)>>,
) {
    let shown = if p2_handoff::show_bit_on(facts.show_flags, p2_handoff::SHOW_TERRAIN) { Visibility::Inherited } else { Visibility::Hidden };
    for mut section in &mut sections {
        section.set_if_neq(shown);
    }
}

pub(super) fn sky_copies(mut commands: Commands, shown: Res<ShownScene>, facts: Res<FrameFacts>, mut sky: SkyDraws) {
    let Ok(root) = sky.root.single() else { return };
    let sky_shown = p2_handoff::show_bit_on(facts.show_flags, p2_handoff::SHOW_SKY);
    let placement = root.compute_affine() * Affine3A::from_translation(-shown.origin);
    for (draw, mesh, visibility, inherited, in_sky, copies, tag, order, skin, unculled) in &sky.draws {
        let seen = sky_shown
            && in_sky
            && match visibility {
                Visibility::Hidden => false,
                Visibility::Visible => true,
                Visibility::Inherited => inherited.get(),
            };
        let shown_as = if seen { Visibility::Inherited } else { Visibility::Hidden };
        let transform = Transform::from_matrix(Mat4::from(placement * chain_of(draw, &sky.chain)));
        match copies.and_then(|copies| copies.0.first()).and_then(|&copy| sky.copies.get_mut(copy).ok()) {
            Some((mut at, mut drawn_as, mut drawn, drawn_tag)) => {
                at.set_if_neq(transform);
                drawn_as.set_if_neq(shown_as);
                if drawn.0 != mesh.0 {
                    drawn.0 = mesh.0.clone();
                }
                if let (Some(mut drawn_tag), Some(tag)) = (drawn_tag, tag) {
                    drawn_tag.set_if_neq(tag.clone());
                }
            }
            None => {
                let skin = skin.map(|skin| SkinnedMesh {
                    inverse_bindposes: skin.inverse_bindposes.clone(),
                    joints: skin.joints.iter().map(|&joint| commands.spawn((Transform::default(), SkyCopyOf(joint))).id()).collect(),
                });
                let mut copy = commands.spawn((mesh.clone(), transform, shown_as, RenderLayers::layer(SKY_LAYER), NoSunCast, SkyCopyOf(draw)));
                if let Some(tag) = tag {
                    copy.insert(tag.clone());
                }
                if let Some(order) = order {
                    copy.insert(*order);
                }
                if let Some(skin) = skin {
                    copy.insert(skin);
                }
                if unculled {
                    copy.insert(NoFrustumCulling);
                }
            }
        }
    }
    for (joint, copies) in &sky.joints {
        let placed = Transform::from_matrix(Mat4::from(placement * chain_of(joint, &sky.chain)));
        for &copy in &copies.0 {
            if let Ok(mut at) = sky.joint_copies.get_mut(copy) {
                at.set_if_neq(placed);
            }
        }
    }
}

fn chain_of(draw: Entity, chain: &Query<(&Transform, Option<&ChildOf>), Without<SkyCopyOf>>) -> Affine3A {
    let mut affine = Affine3A::IDENTITY;
    let mut at = Some(draw);
    while let Some((transform, parent)) = at.and_then(|entity| chain.get(entity).ok()) {
        affine = transform.compute_affine() * affine;
        at = parent.map(ChildOf::parent);
    }
    affine
}

pub(super) trait SkyLook: Material + Clone {
    type Sky: Material;

    fn sky_look(&self) -> Self::Sky;
}

impl SkyLook for StandardMaterial {
    type Sky = SkyStandardMaterial;

    fn sky_look(&self) -> SkyStandardMaterial {
        SkyStandardMaterial { base: self.clone(), extension: SkyStandard {} }
    }
}

impl SkyLook for MeshLitMaterial {
    type Sky = Self;

    fn sky_look(&self) -> Self {
        Self { extension: DynamicLit { sky: true, ..self.extension.clone() }, base: self.base.clone() }
    }
}

impl SkyLook for BlendedMaterial {
    type Sky = Self;

    fn sky_look(&self) -> Self {
        Self { extension: OpaqueDecals { sky: true, ..self.extension.clone() }, base: self.base.clone() }
    }
}

impl SkyLook for ActorLitMaterial {
    type Sky = Self;

    fn sky_look(&self) -> Self {
        Self { extension: crate::lighting::actor_light::HardwareLighting { sky: true, ..self.extension.clone() }, base: self.base.clone() }
    }
}

impl SkyLook for ParticleMaterial {
    type Sky = Self;

    fn sky_look(&self) -> Self {
        Self { sky: true, ..self.clone() }
    }
}

pub(super) struct SkyTwin<S: Asset> {
    material: Handle<S>,
    used: bool,
}

pub(super) fn follow_sky_material<M: SkyLook>(
    mut commands: Commands,
    copies: Query<(Entity, &SkyCopyOf, Option<&MeshMaterial3d<M::Sky>>)>,
    originals: Query<&MeshMaterial3d<M>, Without<SkyCopyOf>>,
    mut stores: ParamSet<(Option<Res<Assets<M>>>, Option<ResMut<Assets<M::Sky>>>)>,
    mut changes: MessageReader<AssetEvent<M>>,
    mut twins: Local<FxHashMap<AssetId<M>, SkyTwin<M::Sky>>>,
) {
    if copies.is_empty() {
        twins.clear();
        changes.clear();
        return;
    }
    if twins.is_empty() {
        changes.clear();
    }
    let mut looks: FxHashMap<AssetId<M>, M::Sky> = FxHashMap::default();
    {
        let Some(materials) = stores.p0() else { return };
        // A twin of the same type sends these events too. Only the originals' ids are keys.
        let mut changed = FxHashSet::default();
        for event in changes.read() {
            match event {
                AssetEvent::Modified { id } if twins.contains_key(id) => {
                    changed.insert(*id);
                }
                AssetEvent::Removed { id } => {
                    twins.remove(id);
                }
                _ => {}
            }
        }
        for (_, original, _) in &copies {
            let Ok(material) = originals.get(original.0) else { continue };
            let id = material.id();
            let current = twins.get_mut(&id).is_some_and(|twin| {
                twin.used = true;
                !changed.contains(&id)
            });
            if !current
                && let Entry::Vacant(look) = looks.entry(id)
                && let Some(material) = materials.get(id)
            {
                look.insert(material.sky_look());
            }
        }
    }
    twins.retain(|_, twin| std::mem::take(&mut twin.used));
    let Some(mut skies) = stores.p1() else { return };
    for (id, look) in looks {
        if let Some(twin) = twins.get(&id) {
            if let Some(mut sky) = skies.get_mut(&twin.material) {
                *sky = look;
            }
        } else {
            twins.insert(id, SkyTwin { material: skies.add(look), used: false });
        }
    }
    for (copy, original, now) in &copies {
        let twin = originals.get(original.0).ok().and_then(|material| twins.get(&material.id()));
        match twin {
            Some(twin) if now.is_none_or(|now| now.0 != twin.material) => {
                commands.entity(copy).insert(MeshMaterial3d(twin.material.clone()));
            }
            None if now.is_some() => {
                commands.entity(copy).remove::<MeshMaterial3d<M::Sky>>();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/view/sky_copies.rs"]
mod tests;
