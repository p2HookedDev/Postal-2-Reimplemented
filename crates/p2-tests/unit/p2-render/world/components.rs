use super::*;

#[test]
fn mesh_motion_followed_vertices_match_refitted_collision_through_turns_and_translation() {
    use p2_bevy_assets::{from_bevy, mirrors, to_bevy};
    use p2_collision::MeshCollision;

    let local = [
        [[176.0, -16.0, 0.0], [208.0, -16.0, 0.0], [192.0, 16.0, 0.0]],
        [[2160.0, -16.0, 0.0], [2192.0, -16.0, 0.0], [2176.0, 16.0, 0.0]],
    ];
    let pivot = Vector::new(128.0, 0.0, 0.0);
    let origin = Vector::ZERO;
    let translated = Vector::new(4096.0, -256.0, 96.0);
    let yaw = Rotator::new(0, 16384, 0);
    let pitch = Rotator::new(16384, 0, 0);
    let mut follow = FollowActor { actor: ObjectId::from_index(1), scale: [-1.0, 2.0, 1.0].into(), pre_pivot: pivot, skeletal: None };
    let mut collision = MeshCollision::placed(local, origin, Rotator::ZERO, follow.scale, pivot);
    for (at, turn, scale) in [
        (origin, yaw, [-1.0, 2.0, 1.0]),
        (Vector::new(-512.0, 2048.0, -32.0), yaw, [-1.0, 2.0, 1.0]),
        (translated, yaw, [-1.0, 2.0, 1.0]),
        (Vector::new(0.0, 512.0, 0.0), Rotator::new(0, 32768, 0), [-1.0, 2.0, 1.0]),
        (origin, pitch, [-1.0, 2.0, 1.0]),
        (origin, Rotator::ZERO, [-1.0, 2.0, 1.0]),
        (translated, Rotator::new(3000, -12000, 7000), [1.5, -0.75, -2.0]),
        (translated, yaw, [0.0; 3]),
        (translated, yaw, [0.0, 2.0, 1.0]),
        (translated, pitch, [-1.0, 0.0, 1.0]),
        (translated, yaw, [-1.0, 2.0, 0.0]),
        (translated, yaw, [-1.0, 2.0, 1.0]),
    ] {
        follow.scale = scale.into();
        collision.place_again(local, at, turn, follow.scale, pivot);
        let transform = follow.transform(at, turn);
        let draw = |point| from_bevy(transform.transform_point(Vec3::from_array(to_bevy(point))).to_array());
        assert!(transform.rotation.is_finite(), "rotation for {scale:?}");
        assert_eq!(mirrors(&transform), scale.iter().product::<f32>() < 0.0);
        assert!((Vector::from(draw(pivot.into())) - at).size() < 0.002);
        for (point, expected) in local.iter().flatten().zip(collision.triangles().iter().flatten()) {
            let drawn = Vector::from(draw(*point));
            assert!((drawn - Vector::from(*expected)).size() < 0.002, "{at:?} {turn:?} {scale:?} {drawn:?} {expected:?}");
        }
    }
}

#[test]
fn the_largest_distance_not_beyond_the_view_picks_the_mesh() {
    let entries = [(1000.0, 1), (500.0, 2), (0.0, 3), (500.0, 4), (2000.0, 0)];
    let level = |distance| lod_level(&entries, distance);
    assert_eq!([level(499.0), level(500.0), level(999.0), level(1000.0), level(5000.0)], [0, 2, 2, 1, 0]);
}

#[test]
fn without_a_view_actor_the_own_mesh_draws() {
    let entries: Arc<[(f32, usize)]> = Arc::from([(100.0, 1)]);
    let own = StaticMeshLod { entries: Arc::clone(&entries), level: 0 };
    let near = StaticMeshLod { entries, level: 1 };
    assert!(own.drawn_at(None) && !near.drawn_at(None));
    assert!(!own.drawn_at(Some(150.0)) && near.drawn_at(Some(150.0)) && own.drawn_at(Some(50.0)));
}
