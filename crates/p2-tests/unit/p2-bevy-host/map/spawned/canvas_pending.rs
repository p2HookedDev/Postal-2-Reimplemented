use super::*;
use crate::map::hud::canvas_actors::present_canvas_actors;
use crate::play::{ActorPose, CanvasChild, CanvasDraw, CanvasDraws, CanvasEffect, CanvasMesh, DrawKey};
use bevy::app::App;
use bevy::ecs::system::RunSystemOnce;
use bevy::mesh::skinning::SkinnedMesh;
use p2_math::{Rotator, Vector};
use p2_render::world::scene::Skin;

const WEAPON: ObjectId = ObjectId::from_index(1);
const PART: ObjectId = ObjectId::from_index(2);
const FLASH: ObjectId = ObjectId::from_index(3);
const ONE_HAND: &str = "Hands.One";
const TWO_HANDS: &str = "Hands.Two";
const PART_MESH: &str = "Hands.Part";
const SHELL: &str = "Hands.Shell";
const HIDDEN_SHELL: &str = "Hands.HiddenShell";
const MUZZLE: &str = "b1";
const MUZZLE_X: f32 = 10.0;
const PART_X: f32 = 3.0;
const FLASH_X: f32 = 5.0;

struct Hands {
    app: App,
    part: Arc<CanvasMesh>,
}

#[derive(Clone, Debug, PartialEq)]
struct Shown {
    weapon: Entity,
    look: Handle<Mesh>,
    pin: f32,
    parts: Vec<(Entity, f32)>,
    flashes: Vec<f32>,
}

impl Shown {
    fn moved(&self, pin: f32, muzzle: f32) -> Self {
        let at = pin + muzzle;
        Self { pin, parts: self.parts.iter().map(|&(part, _)| (part, at + PART_X)).collect(), flashes: vec![at + FLASH_X], ..self.clone() }
    }
}

fn canvas_mesh(path: &str, skins: Vec<Option<SkinMaterial>>) -> Arc<CanvasMesh> {
    Arc::new(CanvasMesh { path: path.into(), skins, static_mesh: false, unlit: true })
}

fn weapon(path: &str, shell: &str) -> Arc<CanvasMesh> {
    canvas_mesh(path, vec![None, None, Some(SkinMaterial::Path(shell.into()))])
}

fn muzzle_first() -> AnimatedMesh {
    let AnimatedMesh { mesh, animation, .. } = AnimatedMesh::two_bones();
    let name = |bone: usize| format!("b{}", 1 - bone);
    AnimatedMesh::new(Vec::new(), mesh, animation, 0, name, name)
}

fn key(model: &CanvasMesh) -> ModelKey {
    ModelKey::Skeletal { path: model.path.clone(), skins: model.skins.clone() }
}

fn draw(root: Option<DrawKey>, model: Option<&Arc<CanvasMesh>>, pin: f32) -> CanvasDraw {
    let pose = ActorPose { base: None, blends: vec![], scales: vec![], controls: vec![], directions: vec![], root_pin: Some([pin, 0.0, 0.0]), vertex: None };
    let place = p2_render::lighting::actor_light::ActorPlace { location: Vector::ZERO, rotation: Rotator::ZERO, glow: 0 };
    CanvasDraw { root, children: Vec::new(), place, model: model.cloned(), effect: None, pre_pivot: Vector::ZERO, pose: Some(Box::new(pose)), ragdoll: None }
}

fn on_muzzle(actor: ObjectId, x: f32) -> CanvasChild {
    let attachment = crate::actors::BoneAttachment {
        base: WEAPON,
        bone: Arc::from(MUZZLE),
        bone_id: p2_unreal::NameId::NONE,
        relative_location: [x, 0.0, 0.0].into(),
        relative_rotation: Rotator::ZERO,
    };
    CanvasChild { key: (actor, 0), scale: [1.0; 3].into(), attachment }
}

impl Hands {
    fn new() -> Self {
        let mut app = load::tests::host();
        app.world_mut().resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
        let mut hands = Self { app, part: canvas_mesh(PART_MESH, Vec::new()) };
        let part = Arc::clone(&hands.part);
        hands.build(&part, AnimatedMesh::two_bones());
        hands
    }

    fn build(&mut self, model: &CanvasMesh, animated: AnimatedMesh) -> Handle<Mesh> {
        let world = self.app.world_mut();
        let (look, _) = triangle(&mut world.resource_mut::<Assets<Mesh>>());
        let mut section = SectionView::textured(look.clone(), None);
        section.skin = Some(Skin { inverse_bindposes: Handle::default(), bind: Arc::from([Transform::IDENTITY; 2]) });
        let built = SpawnModel::Skeletal { mesh: Arc::clone(&animated.mesh), sections: vec![section], animated };
        world.resource_mut::<SpawnedActors>().spawn_models.insert(key(model), Some(built));
        look
    }

    fn hold(&mut self, model: &CanvasMesh) {
        let task = AsyncComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default).spawn(std::future::pending());
        self.app.world_mut().resource_mut::<SpawnedActors>().spawn_builds.insert(key(model), ModelBuild { task });
    }

    fn finish(&mut self, model: &CanvasMesh, animated: AnimatedMesh) -> Handle<Mesh> {
        assert!(self.app.world_mut().resource_mut::<SpawnedActors>().spawn_builds.shift_remove(&key(model)).is_some());
        self.build(model, animated)
    }

    #[track_caller]
    fn present(&mut self, model: &Arc<CanvasMesh>, pin: f32) -> Shown {
        let root = Some((WEAPON, 0));
        let weapon = CanvasDraw { children: vec![on_muzzle(PART, PART_X), on_muzzle(FLASH, FLASH_X)], ..draw(None, Some(model), pin) };
        let flash = CanvasDraw { effect: Some(CanvasEffect::Particle { shown: Some(true) }), pose: None, ..draw(root, None, 0.0) };
        let draws: CanvasDraws = [((WEAPON, 0), weapon), ((PART, 0), draw(root, Some(&self.part), 0.0)), ((FLASH, 0), flash)].into_iter().collect();
        let item = CanvasItem::Actor {
            actor: WEAPON, wireframe: false, clear_z: true, fov: 90.0, location: Vector::ZERO, rotation: Rotator::ZERO, scale: [1.0; 3].into(), view: None,
        };
        let world = self.app.world_mut();
        world.resource_mut::<Play>().world_mut().unwrap().show_canvas(vec![item], draws);
        world.run_system_once(present_canvas_actors).unwrap();

        let hud = world.resource::<Hud>();
        let held: Vec<_> = hud.canvas_actors.iter().filter(|shown| shown.actor == WEAPON).map(|shown| shown.entity).collect();
        let flashes = hud.canvas_emitters(FLASH).iter().map(|flash| flash.place.0.x).collect();
        let (mut weapons, mut parts) = (Vec::new(), Vec::new());
        for (mesh, follow, place, skin, parent) in world.query::<(&Mesh3d, &FollowActor, &Transform, &SkinnedMesh, &ChildOf)>().iter(world) {
            let parent = parent.parent();
            if world.get::<Visibility>(parent) == Some(&Visibility::Hidden) {
                continue;
            }
            if follow.actor == WEAPON {
                weapons.push((parent, mesh.0.clone(), world.get::<Transform>(skin.joints[0]).unwrap().translation.x));
            } else {
                parts.push((parent, place.translation.x));
            }
        }
        assert_eq!(weapons.len(), 1, "one weapon is drawn");
        let (weapon, look, pin) = weapons.remove(0);
        assert_eq!(held, [weapon]);
        Shown { weapon, look, pin, parts, flashes }
    }
}

#[test]
fn a_weapon_keeps_its_motion_part_and_flash_while_its_new_skin_is_built() {
    let mut hands = Hands::new();
    let [old, new] = [SHELL, HIDDEN_SHELL].map(|shell| weapon(ONE_HAND, shell));
    let old_look = hands.build(&old, AnimatedMesh::two_bones());
    let before = hands.present(&old, 1.0);
    assert_eq!((&before.look, before.parts.len()), (&old_look, 1));
    assert_eq!(before, before.moved(1.0, MUZZLE_X));

    hands.hold(&new);
    for pin in [4.0, 6.0] {
        assert_eq!(hands.present(&new, pin), before.moved(pin, MUZZLE_X));
    }

    let new_look = hands.finish(&new, AnimatedMesh::two_bones());
    let after = hands.present(&new, 9.0);
    assert_ne!(after.weapon, before.weapon);
    assert_eq!(after, Shown { weapon: after.weapon, look: new_look, ..before.moved(9.0, MUZZLE_X) });
    assert!(hands.app.world().get_entity(before.weapon).is_err());
    assert_eq!(hands.present(&new, 11.0), after.moved(11.0, MUZZLE_X));
}

#[test]
fn a_weapon_waiting_for_another_mesh_never_poses_or_attaches_to_the_old_bones() {
    let mut hands = Hands::new();
    let [old, new] = [ONE_HAND, TWO_HANDS].map(|path| weapon(path, SHELL));
    hands.build(&old, AnimatedMesh::two_bones());
    let before = hands.present(&old, 1.0);
    assert_eq!(before.parts.len(), 1);

    hands.hold(&new);
    for pin in [4.0, 6.0] {
        assert_eq!(hands.present(&new, pin), Shown { parts: Vec::new(), flashes: Vec::new(), ..before.clone() });
    }

    let new_look = hands.finish(&new, muzzle_first());
    let after = hands.present(&new, 9.0);
    assert_ne!(after.weapon, before.weapon);
    assert_eq!(after, Shown { weapon: after.weapon, look: new_look, ..before.moved(9.0, 0.0) });
    assert!(hands.app.world().get_entity(before.weapon).is_err());
}
