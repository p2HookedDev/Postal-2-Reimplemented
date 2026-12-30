use super::*;

impl Places {
    pub(crate) fn reports_for(&mut self, visible: ObjectId) -> Vec<(ObjectId, BoneFrame)> {
        let mut reports = Vec::new();
        self.tell(&FxHashSet::from_iter([visible]), &mut reports);
        reports
    }
}

const NEWEST: Glide = Glide { to_mid: 1.0, to_newest: 1.0 };

fn id(index: u32) -> ObjectId {
    ObjectId::from_index(index)
}

fn bone_frame(location: [f32; 3]) -> BoneFrame {
    BoneFrame { location: location.into(), axes: [[1.0, 0.0, 0.0].into(), [0.0, 1.0, 0.0].into(), [0.0, 0.0, 1.0].into()] }
}

#[test]
fn a_severed_mesh_interpolates_from_its_own_launch_until_an_impact() {
    let mut places = Places::default();
    let now = ActorSnapshot::kept_at([8.0, 0.0, 0.0], None);
    let mut limb = p2_unreal::SeveredLimb {
        actor: id(1), at: now.location, velocity: Vector::ZERO, launch: Some((Vector::ZERO, now.rotation)), impacted: false,
    };
    assert!(places.limb_transition(&limb, &now));
    let half = Glide { to_mid: 1.0, to_newest: 0.5 };
    assert_eq!(places.shown(limb.actor, &now, half).unwrap().0.x, 4.0);
    limb.impacted = true;
    assert!(places.limb_transition(&limb, &now));
    assert_eq!(places.shown(limb.actor, &now, half).unwrap().0.x, 8.0);
    limb.impacted = false;
    assert!(!places.limb_transition(&limb, &ActorSnapshot::kept_at([90.0, 0.0, 0.0], None)));
}

#[test]
fn a_thing_on_a_bone_is_never_drawn_where_the_game_keeps_it() {
    let (flash, weapon) = (id(1), id(2));
    let spawned_at = [5.0, 0.0, 0.0];
    let now = ActorSnapshot::kept_at(spawned_at, Some(weapon));
    let mut places = Places::default();
    places.changed(flash, None, &now);
    assert_eq!(places.shown(flash, &now, NEWEST), None);
    assert_eq!(places.newest(flash, &now), None);
    places.put_on_bone(flash, weapon, bone_frame([5.0, 0.0, 98.0]), bone_frame([5.0, 0.0, 98.0]));
    let muzzle = Vector::from([5.0, 0.0, 98.0]);
    assert_eq!(places.shown(flash, &now, NEWEST).map(|(location, _)| location), Some(muzzle));
    assert_eq!(places.newest(flash, &now).map(|(location, _)| location), Some(muzzle));
}

#[test]
fn a_bone_place_stands_after_the_game_was_told_it() {
    let (flash, weapon) = (id(1), id(2));
    let now = ActorSnapshot::kept_at([5.0, 0.0, 0.0], Some(weapon));
    let mut places = Places::default();
    places.put_on_bone(flash, weapon, bone_frame([5.0, 0.0, 98.0]), bone_frame([5.0, 0.0, 98.0]));
    let (seen, mut told) = (FxHashSet::from_iter([weapon]), Vec::new());
    places.tell(&seen, &mut told);
    assert_eq!(told.len(), 1);
    told.clear();
    places.put_on_bone(flash, weapon, bone_frame([5.0, 0.0, 98.0]), bone_frame([5.0, 0.0, 98.0]));
    places.tell(&seen, &mut told);
    assert!(told.is_empty());
    for _ in 0..3 {
        places.tick(NEWEST, &FxHashMap::default(), &mut FxHashSet::default());
        assert!(places.shown(flash, &now, NEWEST).is_some());
    }
}

#[test]
fn the_game_is_told_only_of_bases_a_camera_drew() {
    let mut places = Places::default();
    places.put_on_bone(id(1), id(2), bone_frame([0.0; 3]), bone_frame([0.0; 3]));
    places.put_on_bone(id(3), id(4), bone_frame([0.0; 3]), bone_frame([0.0; 3]));
    let mut told = Vec::new();
    places.tell(&FxHashSet::from_iter([id(4)]), &mut told);
    assert_eq!(told.iter().map(|&(actor, _)| actor).collect::<Vec<_>>(), [id(3)]);
}

#[test]
fn off_its_bone_gone_or_on_another_base_the_bone_place_is_dropped() {
    let (hat, head, other) = (id(1), id(2), id(3));
    let worn = ActorSnapshot::kept_at([0.0; 3], Some(head));
    let mut places = Places::default();
    places.put_on_bone(hat, head, bone_frame([0.0, 0.0, 70.0]), bone_frame([0.0, 0.0, 70.0]));
    let moved = ActorSnapshot::kept_at([1.0, 0.0, 0.0], Some(head));
    places.changed(hat, Some(&worn), &moved);
    assert!(places.shown(hat, &moved, NEWEST).is_some());
    let elsewhere = ActorSnapshot::kept_at([1.0, 0.0, 0.0], Some(other));
    places.changed(hat, Some(&moved), &elsewhere);
    assert_eq!(places.shown(hat, &elsewhere, NEWEST), None);
    places.put_on_bone(hat, other, bone_frame([0.0, 0.0, 70.0]), bone_frame([0.0, 0.0, 70.0]));
    let fallen = ActorSnapshot::kept_at([9.0, 0.0, 0.0], None);
    places.changed(hat, Some(&elsewhere), &fallen);
    assert_eq!(places.shown(hat, &fallen, NEWEST).map(|(location, _)| location), Some(Vector::from([9.0, 0.0, 0.0])));
    assert_eq!(places.bone_frame(hat).map(|frame| frame.location), None);
    places.put_on_bone(hat, head, bone_frame([0.0; 3]), bone_frame([0.0; 3]));
    let destroyed = ActorSnapshot { gone: true, ..ActorSnapshot::kept_at([0.0; 3], Some(head)) };
    places.changed(hat, Some(&worn), &destroyed);
    assert_eq!(places.bone_frame(hat).map(|frame| frame.location), None);
}

#[test]
fn an_actor_on_no_bone_is_drawn_on_its_way_between_the_ticks() {
    let mover = id(1);
    let (before, now) = (ActorSnapshot::kept_at([0.0; 3], None), ActorSnapshot::kept_at([10.0, 0.0, 0.0], None));
    let mut places = Places::default();
    places.changed(mover, Some(&before), &now);
    assert!(places.glides(mover));
    let halfway = Glide { to_mid: 1.0, to_newest: 0.5 };
    assert_eq!(places.shown(mover, &now, halfway).map(|(location, _)| location), Some(Vector::from([5.0, 0.0, 0.0])));
    assert_eq!(places.newest(mover, &now).map(|(location, _)| location), Some(Vector::from([10.0, 0.0, 0.0])));
}

#[test]
fn an_actor_whose_glide_ends_at_a_tick_is_named_to_be_placed_once_more() {
    let mover = id(1);
    let (before, now) = (ActorSnapshot::kept_at([0.0; 3], None), ActorSnapshot::kept_at([10.0, 0.0, 0.0], None));
    let mut places = Places::default();
    places.changed(mover, Some(&before), &now);
    let (actors, mut landed) = (FxHashMap::from_iter([(mover, now)]), FxHashSet::default());
    places.tick(Glide { to_mid: 1.0, to_newest: 0.5 }, &actors, &mut landed);
    assert!(landed.is_empty() && places.glides(mover));
    places.tick(NEWEST, &actors, &mut landed);
    assert!(landed.contains(&mover) && !places.glides(mover));
}
