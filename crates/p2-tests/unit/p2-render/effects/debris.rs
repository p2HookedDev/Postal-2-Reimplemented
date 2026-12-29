use super::*;

const FLOOR: [[[f32; 3]; 3]; 2] =
    [[[-1000.0, -1000.0, 0.0], [1000.0, -1000.0, 0.0], [1000.0, 1000.0, 0.0]], [[-1000.0, -1000.0, 0.0], [-1000.0, 1000.0, 0.0], [1000.0, 1000.0, 0.0]]];

fn lying_group(kind: PieceKind, place: Vector, seconds: f32) -> Group {
    let piece = Piece {
        entity: Entity::PLACEHOLDER,
        body: None,
        place,
        rotation: [0.0, 0.0, 0.0, 1.0],
        velocity: Vector::ZERO,
        half: 4.0,
        tint: Vec3::ONE,
        sun: Vec4::ZERO,
        slot: 0,
        woke: 0.0,
        stirred: false,
    };
    Group { parent: Entity::PLACEHOLDER, kind, pieces: vec![piece], age: 0.0, seconds, ending: false }
}

#[test]
fn a_shard_a_lump_and_a_chunk_land_on_a_floor_and_fall_asleep() {
    for kind in [PieceKind::Flat, PieceKind::Lump, PieceKind::Chunk] {
        let mut world = world_around(FLOOR.to_vec());
        let group = lying_group(kind, Vector::new(0.0, 0.0, 80.0), 30.0);
        let body = add_piece(&mut world, kind, &group.pieces[0], Vector::new(150.0, 0.0, 300.0), Vector::new(5.0, 3.0, 0.0));
        let asleep = (0..(AWAKE_MOST * 60.0) as usize).position(|_| {
            world.step(1.0 / 60.0);
            world.is_sleeping(body)
        });
        assert!(asleep.is_some(), "{kind:?} still awake after {AWAKE_MOST} seconds");
        let (at, _) = world.pose(body).unwrap();
        assert!(at.z > 0.0 && at.z < 4.0 * THICKNESS + 4.0, "{kind:?} lies at {at:?}");
    }
}

#[test]
fn a_lump_is_drawn_on_three_planes() {
    assert_eq!(crossed_quads([0.0, 0.0, 1.0, 1.0]).count_vertices(), 12);
}

#[test]
fn a_chunk_is_a_closed_lump_whose_bottom_meets_its_box() {
    let mesh = chunk([2.0, 0.0, 0.0, 0.0]);
    assert_eq!(mesh.count_vertices(), CHUNK_SIDES * 4 * 3);
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("no positions") };
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(normals)) = mesh.attribute(Mesh::ATTRIBUTE_NORMAL) else { panic!("no normals") };
    for (corners, normal) in positions.chunks(3).zip(normals.chunks(3)) {
        let middle = corners.iter().map(|&at| Vec3::from(at)).sum::<Vec3>();
        assert!(Vec3::from(normal[0]).dot(middle) > 0.0, "a facet faces in");
    }
    assert!(positions.iter().all(|at| at[1] >= -CHUNK_BOTTOM && at[1] <= CHUNK_TOP));
    let piece = lying_group(PieceKind::Chunk, Vector::ZERO, 1.0).pieces[0];
    let low = piece_transform(&piece, PieceKind::Chunk, Vec3::ZERO).transform_point(Vec3::new(0.0, -CHUNK_BOTTOM, 0.0));
    assert!((low.y + chunk_height(piece.half)).abs() < 1e-4, "{low}");
}

#[test]
fn a_blast_wakes_a_lying_piece_that_lies_again_farther_off() {
    let mut loose = Loose::default();
    let before = Vector::new(0.0, 0.0, THICKNESS);
    let far = Vector::new(500.0, 0.0, THICKNESS);
    loose.lying.push(lying_group(PieceKind::Flat, before, 30.0));
    loose.lying.push(lying_group(PieceKind::Flat, far, 30.0));
    let blast = Blast { at: Vector::new(-20.0, 0.0, 0.0), radius: 48.0, push: 220.0, way: Vector::ZERO };
    loose.blast(&blast, |_| FLOOR.to_vec());
    assert!(loose.lying[0].pieces[0].body.is_some(), "the near piece has a body again");
    assert!(loose.lying[1].pieces[0].body.is_none() && loose.lying[1].pieces[0].place == far, "the far piece stays as it lay");
    assert_eq!(loose.worlds.len(), 1);
    let frozen = (0..240).position(|_| {
        loose.advance(1.0 / 60.0);
        loose.lying[0].pieces[0].body.is_none()
    });
    assert!(frozen.is_some(), "still awake after four seconds");
    let after = loose.lying[0].pieces[0].place;
    assert!((after - blast.at).size() > (before - blast.at).size(), "lies at {after:?}");
    assert!(loose.worlds.is_empty(), "a world with no body left is dropped");
    assert_eq!(loose.lying[1].pieces[0].place, far);
}

#[test]
fn a_blast_with_nothing_near_makes_no_world() {
    let mut loose = Loose::default();
    loose.lying.push(lying_group(PieceKind::Flat, Vector::new(500.0, 0.0, THICKNESS), 30.0));
    loose.blast(&Blast { at: Vector::ZERO, radius: 48.0, push: 220.0, way: Vector::ZERO }, |_| FLOOR.to_vec());
    assert!(loose.worlds.is_empty());
    assert!(loose.lying[0].pieces[0].body.is_none());
}

#[test]
fn a_spark_is_gone_when_its_life_is_over() {
    let mut loose = Loose::default();
    let mut group = lying_group(PieceKind::Spark, Vector::new(0.0, 0.0, 200.0), 1.0);
    let id = loose.world_holding(group.pieces[0].place, |_| FLOOR.to_vec());
    let body = add_piece(&mut loose.worlds[0].world, PieceKind::Spark, &group.pieces[0], Vector::new(100.0, 0.0, 0.0), Vector::ZERO);
    group.pieces[0].body = Some((id, body));
    loose.sparks.push(group);
    for _ in 0..30 {
        loose.advance(1.0 / 60.0);
    }
    assert_eq!(loose.sparks.len(), 1, "alive at half its life");
    for _ in 0..40 {
        loose.advance(1.0 / 60.0);
    }
    assert!(loose.sparks.is_empty());
    assert_eq!(loose.gone, vec![Entity::PLACEHOLDER]);
    assert!(loose.worlds.is_empty());
}

#[test]
fn pieces_near_each_other_share_a_world() {
    let mut loose = Loose::default();
    let first = loose.world_holding(Vector::ZERO, |_| FLOOR.to_vec());
    assert_eq!(loose.world_holding(Vector::new(50.0, 0.0, 0.0), |_| FLOOR.to_vec()), first);
    let far = loose.world_holding(Vector::new(5000.0, 0.0, 0.0), |_| FLOOR.to_vec());
    assert_ne!(far, first);
    assert_eq!(loose.worlds.len(), 2);
    for k in 2..=WORLDS {
        loose.world_holding(Vector::new(0.0, 5000.0 * k as f32, 0.0), |_| Vec::new());
    }
    assert_eq!(loose.worlds.len(), WORLDS);
    assert!(loose.worlds.iter().all(|place| place.id != first), "past the cap the oldest world goes");
}

#[test]
fn a_world_retired_in_flight_takes_its_flying_pieces_and_leaves_the_lying_ones() {
    let mut entities = bevy::ecs::world::World::new();
    let mut loose = Loose::default();
    for k in 0..WORLDS {
        let mut group = lying_group(PieceKind::Flat, Vector::new(5000.0 * k as f32, 0.0, 200.0), 30.0);
        group.pieces[0].entity = entities.spawn_empty().id();
        let id = loose.world_holding(group.pieces[0].place, |_| FLOOR.to_vec());
        let place = loose.worlds.iter_mut().find(|place| place.id == id).unwrap();
        group.pieces[0].body = Some((id, add_piece(&mut place.world, PieceKind::Flat, &group.pieces[0], Vector::ZERO, Vector::ZERO)));
        loose.lying.push(group);
    }
    let lying = Piece { entity: entities.spawn_empty().id(), body: None, ..loose.lying[0].pieces[0] };
    loose.lying[0].pieces.push(lying);
    let flier = loose.lying[0].pieces[0].entity;
    loose.world_holding(Vector::new(0.0, 90_000.0, 0.0), |_| Vec::new());
    assert_eq!(loose.worlds.len(), WORLDS);
    assert_eq!(loose.gone, vec![flier], "the oldest world's flying shard goes rather than hang");
    assert_eq!(loose.lying[0].pieces.len(), 1);
    assert_eq!(loose.lying[0].pieces[0].entity, lying.entity, "a lying piece of the same group stays");
    assert!(loose.lying[1..].iter().all(|group| group.pieces[0].body.is_some()), "the other worlds keep their pieces");
}

fn thrown_by(parent: Entity, kind: PieceKind, pieces: usize, age: f32) -> Group {
    let mut group = lying_group(kind, Vector::ZERO, 30.0);
    group.pieces = vec![group.pieces[0]; pieces];
    (group.parent, group.age) = (parent, age);
    group
}

#[test]
fn a_full_cap_fades_the_oldest_lying_pieces_and_sparks_never_take_their_place() {
    let mut world = bevy::ecs::world::World::new();
    let [first, second, third, shot] = [(); 4].map(|()| world.spawn_empty().id());
    let mut loose = Loose::default();
    loose.lying.push(thrown_by(first, PieceKind::Flat, 20, 10.0));
    loose.lying.push(thrown_by(second, PieceKind::Flat, 20, 5.0));
    assert!(loose.make_room(third, PieceKind::Flat, 64), "a third break is thrown under the cap");
    assert!(loose.lying.iter().all(|held| !held.ending));

    assert!(loose.make_room(third, PieceKind::Flat, 40), "at the cap the oldest makes room");
    assert!(loose.lying[0].ending && !loose.lying[1].ending);
    assert_eq!((loose.lying.len(), loose.lying[0].seconds), (2, 10.0 + FADE), "it fades, it is not taken away at once");
    assert!(loose.make_room(third, PieceKind::Flat, 40), "and no longer counts");
    assert!(!loose.lying[1].ending);

    for _ in 0..40 {
        assert!(loose.make_room(shot, PieceKind::Spark, 40), "sparks have a cap of their own");
    }
    assert!(!loose.lying[1].ending, "a burst of sparks fades no lying piece");
    loose.sparks.push(thrown_by(shot, PieceKind::Spark, 40, 0.5));
    assert!(loose.make_room(third, PieceKind::Spark, 40));
    assert!(loose.sparks.is_empty() && loose.lying.len() == 2, "the oldest sparks go at once");
    assert_eq!(loose.gone.len(), 40);
}

#[test]
fn one_break_takes_a_share_of_the_cap_only() {
    let mut world = bevy::ecs::world::World::new();
    let [window, other] = [(); 2].map(|()| world.spawn_empty().id());
    let mut loose = Loose::default();
    loose.lying.push(thrown_by(window, PieceKind::Flat, 64 / BREAK_SHARE, 0.1));
    assert!(!loose.make_room(window, PieceKind::Flat, 64), "the same break throws no more");
    assert!(loose.make_room(other, PieceKind::Flat, 64), "another break does");
    assert!(loose.make_room(window, PieceKind::Spark, 64), "a spark is no part of a break's share");
}

#[test]
fn pieces_are_capped() {
    assert_eq!(piece_cap(0), 0);
    assert_eq!(piece_cap(1), 64);
    assert_eq!(piece_cap(10), 640);
    assert_eq!(piece_cap(20), 640);
    assert_eq!(groups_to_drop(&[10, 10, 10], None, 32), Some(0));
    assert_eq!(groups_to_drop(&[10, 10, 12], None, 32), Some(1));
    assert_eq!(groups_to_drop(&[20, 10, 12], Some(2), 32), Some(1), "the oldest go first");
    assert_eq!(groups_to_drop(&[32], Some(0), 32), None, "a group never drops itself");
    assert_eq!(groups_to_drop(&[], None, 0), None);
}
