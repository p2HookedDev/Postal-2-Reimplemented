use super::*;
use super::spawned::SpawnModel;
use bevy::ecs::prelude::Component;
use bevy::ecs::system::Local;
use p2_host::settings::Settings;
use p2_math::{Rotator, Vector};
use p2_render::gpu::compiling::{LoadHold, PROXY_FADE};
use p2_render::lighting::actor_light::{ActorFrame, ActorPlace};
use crate::play::PipelineProxy;

const PROXY_ACTOR: ObjectId = ObjectId::from_index(u32::MAX);
const UNIT_SCALE: Vector = Vector::new(1.0, 1.0, 1.0);
const PROXY_DEPTH: f32 = -1.0e6;
const PROXY_LIGHTING: ActorLighting = ActorLighting { unlit: false, glow: 0, max_lights: DEFAULT_MAX_LIGHTS };

#[derive(Component)]
pub(super) struct FadingProxy;

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn follow_pipeline_proxies(
    mut commands: Commands,
    hold: Res<LoadHold>,
    settings: Option<Res<Settings>>,
    spawned: Res<SpawnedActors>,
    shown: Option<Res<p2_render::world::view::ShownScene>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ActorMaterials,
    proxies: Query<Entity, (With<PipelineProxy>, With<MapScoped>)>,
    fading_proxies: Query<Entity, With<FadingProxy>>,
    mut made: Local<FxHashSet<spawned::ModelKey>>,
    mut had_fade: Local<bool>,
) {
    if !hold.0 {
        for root in &proxies {
            commands.entity(root).despawn();
        }
        made.clear();
        *had_fade = false;
        return;
    }
    let fades = hold.fades(settings.as_deref());
    if !fades && *had_fade {
        for root in &fading_proxies {
            commands.entity(root).despawn();
        }
        *had_fade = false;
    }
    let add_fades = fades && !*had_fade;
    let Some(shown) = shown.filter(|_| add_fades || made.len() < spawned.spawn_models.len()) else { return };
    *had_fade = fades;
    let place = ActorFrame { place: Some(ActorPlace { location: Vector::new(0.0, 0.0, PROXY_DEPTH), rotation: Rotator::default(), glow: 0 }), base: None };
    let below = Transform::from_translation(shown.origin + Vec3::Y * PROXY_DEPTH);
    for (key, model) in &spawned.spawn_models {
        let plain = !made.contains(key);
        if !plain && !add_fades {
            continue;
        }
        if plain {
            made.insert(key.clone());
        }
        let Some(model) = model else { continue };
        let (sections, lit, skeletal) = match model {
            SpawnModel::Static { sections, .. } => (static_proxy_sections(&mut meshes, sections), None, None),
            SpawnModel::Skeletal { mesh, sections, .. } => {
                let frame = (mesh.scale, mesh.origin, mesh.rot_origin);
                (sections.clone(), ActorLit::mesh_points(PROXY_ACTOR, &mesh.positions, frame, UNIT_SCALE, &PROXY_LIGHTING), Some(frame))
            }
            SpawnModel::Vertex(model) => {
                let (sections, _) = model.instance(|mesh| meshes.add(mesh));
                (sections, ActorLit::mesh_points(PROXY_ACTOR, &model.mesh.positions, model.mesh_frame(), UNIT_SCALE, &PROXY_LIGHTING), Some(model.mesh_frame()))
            }
        };
        let follow = FollowActor { actor: PROXY_ACTOR, scale: UNIT_SCALE, pre_pivot: Vector::ZERO, skeletal };
        if fades {
            let root = commands.spawn((MapScoped, PipelineProxy, FadingProxy, below, Visibility::default())).id();
            let look = (&mut materials, ActorLook::Spawned);
            spawn_actor_sections(&mut commands, root, sections.clone(), Transform::default(), (PROXY_ACTOR, follow), look, lit.clone(), (PipelineProxy, place, PROXY_FADE));
        }
        if plain {
            let root = commands.spawn((MapScoped, PipelineProxy, below, Visibility::default())).id();
            let look = (&mut materials, ActorLook::Spawned);
            spawn_actor_sections(&mut commands, root, sections, Transform::default(), (PROXY_ACTOR, follow), look, lit, (PipelineProxy, place));
        }
    }
}

fn static_proxy_sections(meshes: &mut Assets<Mesh>, sections: &[SectionView]) -> Vec<SectionView> {
    let mut copies = spawned::lit_static_sections(meshes, sections);
    for section in &mut copies {
        section.no_scene_lights = true;
    }
    copies
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/map/pipeline_proxies.rs"]
mod tests;
