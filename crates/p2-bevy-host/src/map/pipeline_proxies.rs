use super::*;
use super::spawned::SpawnModel;
use bevy::camera::visibility::VisibilityRange;
use bevy::ecs::system::Local;
use p2_math::{Rotator, Vector};
use p2_render::gpu::compiling::LoadHold;
use p2_render::lighting::actor_light::{ActorFrame, ActorPlace};
use crate::play::PipelineProxy;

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
    mut made: Local<FxHashSet<spawned::ModelKey>>,
) {
    if !hold.0 {
        for root in &proxies {
            commands.entity(root).despawn();
        }
        made.clear();
        return;
    }
    let Some(shown) = shown.filter(|_| made.len() < spawned.spawn_models.len()) else { return };
    let place = ActorFrame { place: Some(ActorPlace { location: Vector::new(0.0, 0.0, PROXY_DEPTH), rotation: Rotator::default(), glow: 0 }), base: None };
    let below = Transform::from_translation(shown.origin + Vec3::Y * PROXY_DEPTH);
    for (key, model) in &spawned.spawn_models {
        if made.contains(key) {
            continue;
        }
        made.insert(key.clone());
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
        let root = commands.spawn((MapScoped, PipelineProxy, below, Visibility::default())).id();
        let look = (&mut materials, ActorLook::Spawned);
        spawn_actor_sections(&mut commands, root, sections.clone(), Transform::default(), (PROXY_ACTOR, follow), look, lit.clone(), (PipelineProxy, place));
        let look = (&mut materials, ActorLook::Spawned);
        spawn_actor_sections(&mut commands, root, sections, Transform::default(), (PROXY_ACTOR, follow), look, lit, (PipelineProxy, place, PROXY_FADE));
    }
}

fn static_proxy_sections(meshes: &mut Assets<Mesh>, sections: &[SectionView]) -> Vec<SectionView> {
    let mut copies = relit_sections(meshes, sections);
    for section in &mut copies {
        section.no_scene_lights = true;
        if let Some(mut mesh) = meshes.get_mut(&section.mesh) {
            let count = mesh.count_vertices();
            mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0f32; 4]; count]);
        }
    }
    copies
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn static_proxies_get_their_own_color_buffers_without_changing_spawn_meshes() {
        let mut meshes = Assets::<Mesh>::default();
        let originals = [713, 3380, 361].map(|count| {
            let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::all());
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; count]);
            SectionView::textured(meshes.add(mesh), None)
        });
        let copies = static_proxy_sections(&mut meshes, &originals);
        assert_eq!(copies.len(), originals.len());
        for (original, copy) in originals.iter().zip(copies) {
            let source = meshes.get(&original.mesh).expect("spawn mesh");
            let proxy = meshes.get(&copy.mesh).expect("proxy mesh");
            assert!(copy.no_scene_lights);
            assert!(source.attribute(Mesh::ATTRIBUTE_COLOR).is_none());
            assert_eq!(proxy.attribute(Mesh::ATTRIBUTE_COLOR).expect("lit layout").len(), source.count_vertices());
        }
    }
}
