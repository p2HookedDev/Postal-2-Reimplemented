use super::*;
use bevy::camera::visibility::RenderLayers;
use p2_render::world::components::UNSEEN_LAYER;

const AWAY_X: f32 = 50.0;

fn sized(mut item: AnimatedMesh, scale: f32, origin_x: f32) -> AnimatedMesh {
    let mesh = Arc::make_mut(&mut item.mesh);
    mesh.scale = [scale; 3].into();
    mesh.origin = [origin_x, 0.0, 0.0].into();
    item
}

fn moved(bone: &str, bone_id: NameId, change: impl FnOnce(&mut BoneAttachment)) -> ActorSnapshot {
    let mut snapshot = attached(bone, bone_id);
    change(snapshot.attachment.as_mut().unwrap());
    snapshot
}

struct Placed {
    body: Body,
    entity: Entity,
}

impl Placed {
    fn new(bone: &str, index: usize, item: AnimatedMesh) -> Self {
        let mut body = Body::new(bone, item);
        let world = body.app.world_mut();
        let (spawned, _) = world.query::<(Entity, &FollowActor)>().iter(world).find(|(_, follow)| follow.actor == KEPT).unwrap();
        world.entity_mut(spawned).despawn();
        let unit = Vector::new(1.0, 1.0, 1.0);
        let base_follow = FollowActor { skeletal: Some((unit, Vector::ZERO, Rotator::ZERO)), ..follow(BASE) };
        let placed = FollowBone {
            actor: KEPT,
            base: BASE,
            bone: index,
            tag: Mat4::IDENTITY,
            body: base_follow.mesh_matrix(Vector::ZERO, Rotator::ZERO).unwrap(),
            base_follow,
            relative_location: [OFFSET, 0.0, 0.0].into(),
            relative_rotation: Rotator::ZERO,
            scale: unit,
            pre_pivot: Vector::ZERO,
            mesh_scale: unit,
            origin: Vector::ZERO,
            rot_origin: Rotator::ZERO,
        };
        let entity = world.spawn((placed, Transform::default(), Visibility::default())).id();
        Self { body, entity }
    }

    fn swap(&mut self, item: AnimatedMesh) {
        let skeletal = Some((item.mesh.scale, item.mesh.origin, item.mesh.rot_origin));
        self.body.wear(item);
        let model = self.body.model.unwrap();
        self.body.app.world_mut().get_mut::<FollowActor>(model).unwrap().skeletal = skeletal;
    }

    fn set_actors(&mut self, kept: ActorSnapshot, late: ActorSnapshot) {
        let mut play = self.body.app.world_mut().resource_mut::<Play>();
        play.world_mut().unwrap().report_actors([(KEPT, kept), (LATE, late)]);
    }

    fn drawn(&self) -> Transform {
        *self.body.app.world().get::<Transform>(self.entity).unwrap()
    }

    fn place(&self) -> (Vector, Rotator) {
        self.body.app.world().resource::<Play>().world().unwrap().place(KEPT).unwrap()
    }

    #[track_caller]
    fn check(&mut self, pin: f32, expected: f32) {
        self.body.frame(pin);
        assert_eq!([self.drawn().translation.x, self.place().0.x, self.body.reported[&KEPT]], [expected; 3], "[drawn, placed, told to the game]");
    }
}

#[test]
fn an_attachment_from_the_map_follows_its_bone_to_another_place_in_the_new_mesh() {
    let mut placed = Placed::new(TIP, 1, skeleton([ROOT, TIP], None));
    placed.check(1.0, 1.0 + TIP_X + OFFSET);
    placed.swap(skeleton([TIP, ROOT], None));
    for pin in [4.0, 6.0] {
        placed.check(pin, pin + OFFSET);
    }
}

#[test]
fn an_attachment_from_the_map_takes_the_scale_and_origin_of_the_new_mesh() {
    const SCALE: f32 = 2.0;
    const ORIGIN_X: f32 = 1.0;
    let mut placed = Placed::new(TIP, 1, skeleton([ROOT, TIP], None));
    placed.check(1.0, 1.0 + TIP_X + OFFSET);
    placed.swap(sized(skeleton([ROOT, TIP], None), SCALE, ORIGIN_X));
    for pin in [4.0, 6.0] {
        placed.check(pin, SCALE * (pin + TIP_X + OFFSET - ORIGIN_X));
    }
}

#[test]
fn an_attachment_from_the_map_sits_on_its_socket_before_and_after_a_new_mesh() {
    let mut placed = Placed::new(SOCKET, 1, skeleton([ROOT, TIP], Some((1, 2.0))));
    placed.check(1.0, 1.0 + TIP_X + 2.0 + OFFSET);
    placed.swap(skeleton([ROOT, TIP], Some((0, 5.0))));
    placed.check(4.0, 4.0 + 5.0 + OFFSET);
}

#[test]
fn an_attachment_from_the_map_whose_bone_is_gone_stays_until_a_mesh_has_it_again() {
    const OTHER: &str = "b2";
    let mut placed = Placed::new(TIP, 1, skeleton([ROOT, TIP], None));
    placed.check(1.0, 1.0 + TIP_X + OFFSET);
    placed.swap(skeleton([ROOT, OTHER], None));
    placed.check(4.0, 1.0 + TIP_X + OFFSET);
    placed.swap(skeleton([TIP, ROOT], None));
    placed.check(6.0, 6.0 + OFFSET);
}

#[test]
fn the_game_is_told_the_bone_of_the_new_mesh_in_its_own_pose() {
    let mut placed = Placed::new(TIP, 1, skeleton([ROOT, TIP], None));
    placed.body.frame(1.0);
    placed.swap(skeleton([TIP, ROOT], None));
    placed.body.frame(4.0);
    placed.body.app.world_mut().resource_mut::<Poses>().animated.insert(BASE, vec![posed(20.0), posed(30.0)]);
    placed.body.frame(4.0);
    assert_eq!([placed.drawn().translation.x, placed.body.reported[&KEPT]], [4.0 + OFFSET, 20.0 + OFFSET]);
}

#[test]
fn an_attachment_from_the_map_takes_a_new_bone_offset_and_turn_on_the_same_base() {
    const NEW_OFFSET: f32 = 7.0;
    let mut placed = Placed::new(TIP, 1, skeleton([ROOT, TIP], None));
    placed.check(1.0, 1.0 + TIP_X + OFFSET);
    let before = placed.drawn().rotation;
    let kept = moved(ROOT, NameId(3), |attachment| {
        attachment.relative_location = [NEW_OFFSET, 0.0, 0.0].into();
        attachment.relative_rotation = [0, QUARTER, 0].into();
    });
    placed.set_actors(kept, attached(TIP, NameId(2)));
    placed.check(4.0, 4.0 + NEW_OFFSET);
    assert!((placed.place().1[1] - QUARTER).abs() <= 1, "{:?}", placed.place().1);
    assert!((before.angle_between(placed.drawn().rotation) - std::f32::consts::FRAC_PI_2).abs() < 0.001);
}

#[test]
fn an_attachment_from_the_map_let_go_becomes_a_free_actor_and_is_seen_again() {
    let mut placed = Placed::new(TIP, 1, skeleton([ROOT, TIP], None));
    placed.check(1.0, 1.0 + TIP_X + OFFSET);
    placed.body.app.world_mut().entity_mut(placed.entity).insert(RenderLayers::layer(UNSEEN_LAYER));
    placed.set_actors(ActorSnapshot::kept_at([AWAY_X, 0.0, 0.0], None), attached(TIP, NameId(2)));
    placed.body.frame(4.0);
    assert_eq!(placed.place().0.x, AWAY_X);
    let entity = placed.body.app.world().entity(placed.entity);
    assert!(!entity.contains::<FollowBone>());
    assert_eq!(entity.get::<FollowActor>().unwrap().skeletal, Some((Vector::new(1.0, 1.0, 1.0), Vector::ZERO, Rotator::ZERO)));
    let layers = entity.get::<RenderLayers>().unwrap();
    assert!(layers.intersects(&RenderLayers::layer(0)) && !layers.intersects(&RenderLayers::layer(UNSEEN_LAYER)), "{layers:?}");
}

#[test]
fn an_attachment_from_the_map_moved_to_another_base_is_placed_there_in_the_same_frame() {
    let mut placed = Placed::new(TIP, 1, skeleton([ROOT, TIP], None));
    placed.check(1.0, 1.0 + TIP_X + OFFSET);
    placed.set_actors(moved(TIP, NameId(1), |attachment| attachment.base = LATE), ActorSnapshot::kept_at([AWAY_X, 0.0, 0.0], None));
    let world = placed.body.app.world_mut();
    world.resource_mut::<Animated>().0.push(AnimatedMesh { actor: Some(LATE), ..skeleton([ROOT, TIP], None) });
    let skeletal = Some((Vector::new(1.0, 1.0, 1.0), Vector::ZERO, Rotator::ZERO));
    world.spawn((FollowActor { skeletal, ..follow(LATE) }, Transform::default()));
    world.resource_mut::<Play>().world_mut().unwrap().read_pose(LATE, None);
    placed.body.frame(4.0);
    assert!(!placed.body.app.world().entity(placed.entity).contains::<FollowBone>());
    assert_eq!([placed.drawn().translation.x, placed.place().0.x], [AWAY_X + TIP_X + OFFSET; 2]);
}

#[test]
fn the_map_reads_an_alias_before_the_first_live_pose() {
    let item = skeleton([ROOT, SOCKET], Some((0, 2.0)));
    let pose = [posed(4.0), posed(14.0)];
    let (index, tag, bone) = item.attachment_bone("SoCket", &pose).unwrap();
    assert_eq!((index, tag, bone), (0, posed(2.0), pose[0]));
    assert!(item.attachment_bone(TIP, &pose).is_none());
    assert!(item.attachment_bone(SOCKET, &[]).is_none());
    let placed = Placed::new(SOCKET, index, item);
    let mut follow = *placed.body.app.world().get::<FollowBone>(placed.entity).unwrap();
    follow.tag = tag;
    let initial = follow_transform(&follow, follow.body, bone);
    assert_eq!(initial.translation.x, 4.0 + 2.0 + OFFSET);
}

#[test]
fn a_live_base_and_part_resize_before_the_next_mesh_swap() {
    use p2_unreal::{classes::Actor, native::Field};

    let mut placed = Placed::new(TIP, 1, skeleton([ROOT, TIP], None));
    placed.check(1.0, 1.0 + TIP_X + OFFSET);
    for (actor, factor, pivot) in [(BASE, 2.0_f32, 5.0_f32), (KEPT, 3.0, 7.0)] {
        let mut play = placed.body.app.world_mut().resource_mut::<Play>();
        let mirror = &mut play.world_mut().unwrap().natives;
        mirror.put_word(actor, Actor::DrawScale, factor.to_bits());
        let axes = Actor::DrawScale3D;
        let (class, own) = axes.id();
        for axis in 0..3 {
            mirror.put_word(actor, Field::<f32>::new(class, own, axes.declared().word + axis), 1.0_f32.to_bits());
        }
        mirror.put_word(actor, Actor::PrePivot, pivot.to_bits());
    }
    placed.body.frame(4.0);
    let socket = 5.0 + 2.0 * (4.0 + TIP_X + OFFSET);
    assert_eq!([placed.place().0.x, placed.body.reported[&KEPT]], [socket; 2]);
    assert_eq!(placed.drawn().translation.x, socket + 7.0);
    assert_eq!(placed.drawn().scale, Vec3::splat(3.0));
}
