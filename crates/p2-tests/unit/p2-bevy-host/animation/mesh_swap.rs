use super::*;

#[path = "mesh_swap/placed.rs"]
mod placed;
use crate::actors::BoneAttachment;
use crate::play::ActorSnapshot;
use p2_unreal::NameId;

const BASE: ObjectId = ObjectId::from_index(1);
const KEPT: ObjectId = ObjectId::from_index(2);
const LATE: ObjectId = ObjectId::from_index(3);
const ROOT: &str = "b0";
const TIP: &str = "b1";
const SOCKET: &str = "socket";
const TIP_X: f32 = 10.0;
const OFFSET: f32 = 3.0;

fn skeleton(names: [&str; 2], socket: Option<(usize, f32)>) -> AnimatedMesh {
    let AnimatedMesh { mut mesh, animation, .. } = AnimatedMesh::two_bones();
    let coords = |x| [[x, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    Arc::make_mut(&mut mesh).attach_aliases = socket.map(|(bone, x)| p2_assets::AttachAlias { alias: names.len(), bone, coords: coords(x) }).into_iter().collect();
    let name = |index: usize| names.get(index).copied().unwrap_or(SOCKET).to_owned();
    AnimatedMesh::new(Vec::new(), mesh, animation, 0, name, name).with_aliases(name)
}

fn attached(bone: &str, bone_id: NameId) -> ActorSnapshot {
    let mut snapshot = ActorSnapshot::kept_at([0.0; 3], None);
    snapshot.attachment = Some(BoneAttachment { base: BASE, bone: bone.into(), bone_id, relative_location: [OFFSET, 0.0, 0.0].into(), relative_rotation: Rotator::ZERO });
    snapshot
}

fn follow(actor: ObjectId) -> FollowActor {
    FollowActor { actor, scale: [1.0; 3].into(), pre_pivot: Vector::ZERO, skeletal: None }
}

struct Body {
    app: App,
    model: Option<Entity>,
    reported: FxHashMap<ObjectId, f32>,
}

impl Body {
    fn new(bone: &str, item: AnimatedMesh) -> Self {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Animated>()
            .init_resource::<Poses>()
            .init_resource::<FrameTimes>()
            .init_resource::<Play>()
            .init_resource::<foot_placement::Feet>()
            .init_resource::<hit_reaction::Flinches>()
            .add_systems(Update, (animate, drawn_pose::apply_layers, pose_joints, follow_bones, place_attached).chain());
        let actors = [(BASE, ActorSnapshot::kept_at([0.0; 3], None)), (KEPT, attached(bone, NameId(1))), (LATE, attached(bone, NameId(2)))];
        let world = app.world_mut();
        world.resource_mut::<Play>().set(Some(PlayWorld::with_actors(actors)));
        world.spawn((follow(KEPT), Transform::default()));
        let mut body = Self { app, model: None, reported: FxHashMap::default() };
        body.wear(item);
        body
    }

    fn wear(&mut self, item: AnimatedMesh) -> [Entity; 2] {
        let world = self.app.world_mut();
        if let Some(old) = self.model.take() {
            world.entity_mut(old).despawn();
        }
        let mut animated = world.resource_mut::<Animated>();
        animated.0.retain(|item| item.actor != Some(BASE));
        animated.0.push(AnimatedMesh { actor: Some(BASE), ..item });
        let skeletal = Some(([1.0; 3].into(), Vector::ZERO, Rotator::ZERO));
        let model = world.spawn((FollowActor { skeletal, ..follow(BASE) }, Transform::default())).id();
        self.model = Some(model);
        [0, 1].map(|bone| world.spawn((SkinJoint { actor: BASE, bone }, Transform::default(), ChildOf(model))).id())
    }

    fn frame(&mut self, pin: f32) {
        let pose = ActorPose { base: None, blends: vec![], scales: vec![], controls: vec![], directions: vec![], root_pin: Some([pin, 0.0, 0.0]), vertex: None };
        self.app.world_mut().resource_mut::<Play>().world_mut().unwrap().read_pose(BASE, Some(pose));
        self.app.update();
        let mut play = self.app.world_mut().resource_mut::<Play>();
        let reports = play.world_mut().unwrap().shown.places.reports_for(BASE);
        self.reported.extend(reports.into_iter().map(|(actor, frame)| (actor, frame.location.x)));
    }

    fn drawn_and_reported(&mut self, actor: ObjectId) -> [f32; 2] {
        let world = self.app.world_mut();
        let drawn = world.query::<(&FollowActor, &Transform)>().iter(world).find(|(follow, _)| follow.actor == actor).unwrap().1.translation.x;
        assert_eq!(drawn, world.resource::<Play>().world().unwrap().place(actor).unwrap().0.x);
        [drawn, self.reported[&actor]]
    }
}

#[track_caller]
fn check_swap(bone: &str, (old, from): (AnimatedMesh, f32), (new, to): (AnimatedMesh, f32)) {
    let mut body = Body::new(bone, old);
    body.frame(1.0);
    assert_eq!(body.drawn_and_reported(KEPT), [1.0 + from + OFFSET; 2]);
    body.wear(new);
    body.app.world_mut().spawn((follow(LATE), Transform::default()));
    for pin in [4.0, 6.0] {
        body.frame(pin);
        let shown = [KEPT, LATE].map(|actor| body.drawn_and_reported(actor));
        assert_eq!(shown, [[pin + to + OFFSET; 2]; 2], "[kept through the swap, first placed after it]");
    }
}

#[test]
fn an_attachment_follows_its_bone_to_another_place_in_the_new_mesh() {
    check_swap(TIP, (skeleton([ROOT, TIP], None), TIP_X), (skeleton([TIP, ROOT], None), 0.0));
}

#[test]
fn an_attachment_takes_the_new_offset_of_a_socket_on_the_same_bone() {
    check_swap(SOCKET, (skeleton([ROOT, TIP], Some((1, 2.0))), TIP_X + 2.0), (skeleton([ROOT, TIP], Some((1, 5.0))), TIP_X + 5.0));
}

#[test]
fn an_attachment_follows_its_socket_to_another_bone() {
    check_swap(SOCKET, (skeleton([ROOT, TIP], Some((1, 2.0))), TIP_X + 2.0), (skeleton([ROOT, TIP], Some((0, 2.0))), 2.0));
}

#[test]
fn an_attachment_whose_socket_is_gone_stays_until_a_mesh_has_it_again() {
    let mut body = Body::new(SOCKET, skeleton([ROOT, TIP], Some((1, 2.0))));
    body.frame(1.0);
    let last = body.drawn_and_reported(KEPT);
    assert_eq!(last, [1.0 + TIP_X + 2.0 + OFFSET; 2]);
    body.wear(skeleton([ROOT, TIP], None));
    body.frame(4.0);
    assert_eq!(body.drawn_and_reported(KEPT), last);
    body.wear(skeleton([ROOT, TIP], Some((0, 5.0))));
    body.frame(6.0);
    assert_eq!(body.drawn_and_reported(KEPT), [6.0 + 5.0 + OFFSET; 2]);
}

#[test]
fn a_new_mesh_poses_its_own_joints_and_drops_the_old_pose_kept_for_the_game() {
    let mut body = Body::new(TIP, skeleton([ROOT, TIP], None));
    body.frame(1.0);
    body.app.world_mut().resource_mut::<Poses>().animated.insert(BASE, vec![posed(99.0); 2]);
    let joints = body.wear(skeleton([TIP, ROOT], None));
    body.frame(4.0);
    let world = body.app.world();
    assert_eq!(joints.map(|joint| joint_at(world, joint).unwrap().x), [4.0, 4.0 + TIP_X]);
    let poses = world.resource::<Poses>();
    assert_eq!(poses.joints[&BASE].len(), 2);
    for (bone, joint) in joints.into_iter().enumerate() {
        assert!(poses.joints[&BASE].contains(&(bone, joint)));
    }
    let bones = &poses.bones[&BASE];
    let told: Vec<_> = bones.iter().enumerate().map(|(bone, &drawn)| drawn_pose::told_bone(&poses.animated, BASE, bone, drawn)).collect();
    assert_eq!(&told, bones);
}
