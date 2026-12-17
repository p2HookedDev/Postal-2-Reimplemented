use super::*;
use super::spawned::SpawnModel;
use bevy::camera::visibility::VisibilityRange;
use bevy::ecs::prelude::Component;
use bevy::ecs::system::Local;
use p2_math::{Rotator, Vector};
use p2_render::gpu::compiling::LoadHold;
use p2_render::lighting::actor_light::{ActorFrame, ActorPlace};

#[derive(Component, Clone)]
pub(crate) struct PipelineProxy;

const PROXY_ACTOR: ObjectId = ObjectId::from_index(u32::MAX);
const UNIT_SCALE: Vector = Vector::new(1.0, 1.0, 1.0);
const PROXY_DEPTH: f32 = -1.0e6;
const PROXY_LIGHTING: ActorLighting = ActorLighting { unlit: false, glow: 0, max_lights: DEFAULT_MAX_LIGHTS };
const PROXY_FADE: VisibilityRange = VisibilityRange { start_margin: 0.0..0.0, end_margin: 1.0e6..1.0e6 + 1.0, use_aabb: false };

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn follow_pipeline_proxies(
    mut commands: Commands,
    hold: Res<LoadHold>,
    spawned: Res<SpawnedActors>,
    shown: Option<Res<p2_render::world::view::ShownScene>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ActorMaterials,
    proxies: Query<Entity, (With<PipelineProxy>, With<MapScoped>)>,
    mut made: Local<bool>,
) {
    if !hold.0 {
        for root in &proxies {
            commands.entity(root).despawn();
        }
        *made = false;
        return;
    }
    let Some(shown) = shown.filter(|_| !*made && !spawned.spawn_models.is_empty()) else { return };
    *made = true;
    let place = ActorFrame { place: Some(ActorPlace { location: Vector::new(0.0, 0.0, PROXY_DEPTH), rotation: Rotator::default(), glow: 0 }), base: None };
    let below = Transform::from_translation(shown.origin + Vec3::Y * PROXY_DEPTH);
    for model in spawned.spawn_models.values().flatten() {
        let (sections, lit, skeletal) = match model {
            SpawnModel::Static { mesh, sections } => {
                let mut sections = relit_sections(&mut meshes, sections);
                for section in &mut sections {
                    section.no_scene_lights = true;
                }
                (sections, Some(ActorLit::static_mesh(PROXY_ACTOR, Arc::clone(mesh), UNIT_SCALE, Vector::ZERO)), None)
            }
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
        let root = commands.spawn((MapScoped, PipelineProxy, below, Visibility::default())).id();
        let look = (&mut materials, ActorLook::Spawned);
        spawn_actor_sections(&mut commands, root, sections.clone(), Transform::default(), (PROXY_ACTOR, follow), look, lit.clone(), (PipelineProxy, place));
        let look = (&mut materials, ActorLook::Spawned);
        spawn_actor_sections(&mut commands, root, sections, Transform::default(), (PROXY_ACTOR, follow), look, lit, (PipelineProxy, place, PROXY_FADE));
    }
}
