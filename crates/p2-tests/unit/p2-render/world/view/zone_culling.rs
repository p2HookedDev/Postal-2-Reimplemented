use super::*;

#[test]
fn portal_walk_requires_the_same_map_eye_zone_and_planes() {
    let map = || Arc::new(ZonePortals::new(&two_zone_model(), Vec::new()));
    let portals = map();
    let planes = vec![Plane::from([1.0, 0.0, 0.0, 1.0])];
    let key = WalkKey { portals: Arc::downgrade(&portals), eye: [0.0; 3], zone: 1, planes: planes.clone() };
    assert!(key.matches(&portals, [0.0; 3], 1, &planes));
    assert!(!key.matches(&portals, [1.0; 3], 1, &planes));
    assert!(!key.matches(&portals, [0.0; 3], 2, &planes));
    assert!(!key.matches(&portals, [0.0; 3], 1, &[]));
    drop(portals);
    assert!(!key.matches(&map(), [0.0; 3], 1, &planes));
}

#[test]
fn child_walk_rejects_a_moved_portal_and_a_replaced_level() {
    let map = || Arc::new(ZonePortals::new(&two_zone_model(), Vec::new()));
    let mut walk = PortalWalk::default();
    let portals = map();
    let through = || vec![Plane::from([1.0, 0.0, 0.0, 1.0])];
    assert!(walk.update(&portals, [0.0; 3], 1, through()));
    assert!(!walk.update(&portals, [0.0; 3], 1, through()));
    assert!(walk.update(&portals, [0.0; 3], 1, Vec::new()));
    assert!(walk.update(&portals, [0.0; 3], 2, Vec::new()));
    assert!(walk.update(&portals, [1.0; 3], 2, Vec::new()));
    assert!(walk.update(&map(), [1.0; 3], 2, Vec::new()));
}

#[test]
fn reach_is_measured_to_the_middle_of_the_box() {
    let zone = ZoneCulled { zones: Vec::new(), min: [90.0, 0.0, 0.0], max: [110.0, 0.0, 0.0], only_from: None };
    assert!(in_reach([0.0; 3], &zone, 100.0));
    assert!(!in_reach([0.0; 3], &zone, 99.0));
}

fn two_zone_collision() -> LevelCollision {
    use crate::world::level_collision::StaticCollision;
    let collision = StaticCollision {
        model: two_zone_model(),
        terrains: Vec::new(),
        meshes: Vec::new(),
        mesh_set: p2_collision::MeshSet::default(),
        solid_meshes: Vec::new(),
        solid_set: p2_collision::MeshSet::default(),
        lamp_casters: Vec::new(),
        bsp_opaque: Default::default(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    };
    LevelCollision(Some(Arc::new(collision)))
}

#[test]
fn affine_extents_include_every_corner_of_a_rotated_piece_under_scaled_parents() {
    let local = Transform::from_xyz(8.0, -3.0, 9.0).with_rotation(Quat::from_rotation_z(0.7)).with_scale(Vec3::new(1.0, 5.0, 0.4));
    let parent = Transform::from_xyz(-12.0, 33.0, 2.0).with_scale(Vec3::new(-8.0, 1.0, 3.0)).with_rotation(Quat::from_rotation_y(0.7));
    let bounds = Aabb::from_min_max(Vec3::new(-3.0, -1.0, 4.0), Vec3::new(1.0, 8.0, 13.0));
    let [lo, hi] = affine_box(parent.compute_affine() * local.compute_affine(), bounds.center, bounds.half_extents);
    let mut exact = (Vec3::MAX, Vec3::MIN);
    for i in 0..8 {
        let sign = Vec3::new([-1.0, 1.0][i & 1], [-1.0, 1.0][(i >> 1) & 1], [-1.0, 1.0][i >> 2]);
        let p = parent.transform_point(local.transform_point(Vec3::from(bounds.center) + Vec3::from(bounds.half_extents) * sign));
        exact = (exact.0.min(p), exact.1.max(p));
    }
    assert!(lo.abs_diff_eq(exact.0, 0.0001) && hi.abs_diff_eq(exact.1, 0.0001));
    let [lo, hi] = billboard_extents(&parent, &bounds);
    let reach = (Vec3::new(-3.0, 8.0, 13.0) * parent.scale).length();
    assert_eq!(lo, parent.translation - Vec3::splat(reach));
    assert_eq!(hi, parent.translation + Vec3::splat(reach));
}

#[test]
fn reparenting_a_stationary_section_updates_both_actor_boxes() {
    let mut app = App::new();
    app.insert_resource(two_zone_collision()).add_systems(Update, follower_zones);
    let follow = FollowActor { actor: ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let [first, second] = [1, 2].map(|i| app.world_mut().spawn(ActorModel(ObjectId::from_index(i))).id());
    let aabb = Aabb::from_min_max(Vec3::splat(-5.0), Vec3::splat(5.0));
    for root in [first, second] {
        app.world_mut().spawn((follow, Transform::from_xyz(0.0, 50.0, 0.0), aabb, ChildOf(root)));
    }
    let piece = app.world_mut().spawn((follow, Transform::from_xyz(0.0, -50.0, 0.0), aabb, ChildOf(first))).id();
    let zones = |app: &App| [first, second].map(|e| app.world().get::<ZoneCulled>(e).unwrap().zones.len());
    app.update();
    assert_eq!(zones(&app), [2, 1]);
    app.world_mut().entity_mut(piece).insert(ChildOf(second));
    app.update();
    assert_eq!(zones(&app), [1, 2]);
}

#[test]
fn a_box_moving_within_its_zones_leaves_them_unchanged() {
    let mut app = App::new();
    app.insert_resource(two_zone_collision());
    app.add_systems(Update, follower_zones);
    let follow = FollowActor { actor: ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let root = app.world_mut().spawn(ActorModel(follow.actor)).id();
    let aabb = Aabb::from_min_max(Vec3::splat(-10.0), Vec3::splat(10.0));
    let section = app.world_mut().spawn((follow, Transform::from_xyz(0.0, 50.0, 0.0), aabb, ChildOf(root))).id();
    let move_to = |app: &mut App, y: f32| {
        if let Some(mut transform) = app.world_mut().get_mut::<Transform>(section) {
            transform.translation.y = y;
        }
        app.update();
    };
    let changed = |app: &App| app.world().entity(root).get_change_ticks::<ZoneCulled>().map(|ticks| ticks.changed);
    let held = |app: &App| app.world().get::<ZoneCulled>(root).map(|zone| (zone.zones.clone(), zone.max));
    app.update();
    let (first, before) = (changed(&app), held(&app));
    move_to(&mut app, 51.0);
    let after = held(&app);
    assert_eq!(changed(&app), first);
    assert_eq!(after.as_ref().map(|(zones, _)| zones), before.as_ref().map(|(zones, _)| zones));
    assert_ne!(after.map(|(_, max)| max), before.map(|(_, max)| max), "the box follows");
    move_to(&mut app, -50.0);
    assert_ne!(changed(&app), first);
}

#[test]
fn a_decal_takes_the_zones_of_its_grown_box_and_keeps_them_while_inside_it() {
    let mut app = App::new();
    app.insert_resource(two_zone_collision()).insert_resource(ShownScene::default()).add_systems(Update, decal_zones);
    let decal = app.world_mut().spawn((ClusteredDecal::default(), Transform::from_xyz(0.0, 200.0, 0.0).with_scale(Vec3::splat(20.0)))).id();
    let place = |app: &mut App, y: f32| {
        if let Some(mut transform) = app.world_mut().get_mut::<Transform>(decal) {
            transform.translation.y = y;
        }
        app.update();
    };
    let held = |app: &App| app.world().get::<ZoneCulled>(decal).map(|zone| (zone.zones.clone(), zone.min));
    app.update();
    let first = held(&app).expect("the decal is zoned");
    assert_eq!(first.0.len(), 1);
    place(&mut app, 220.0);
    assert_eq!(held(&app), Some(first.clone()));
    place(&mut app, -200.0);
    let below = held(&app).expect("still zoned");
    assert_eq!(below.0.len(), 1);
    assert_ne!(below.0, first.0);
    place(&mut app, 0.0);
    assert_eq!(held(&app).map(|(zones, _)| zones.len()), Some(2));
}

#[test]
fn a_projectors_pieces_widen_its_zones() {
    let mut app = App::new();
    app.insert_resource(two_zone_collision()).insert_resource(ShownScene::default()).add_systems(Update, decal_zones);
    let projector = app.world_mut().spawn((ClusteredDecal::default(), Transform::from_xyz(0.0, 200.0, 0.0).with_scale(Vec3::splat(20.0)))).id();
    let piece = app.world_mut().spawn((ClusteredDecal::default(), Transform::default(), ChildOf(projector))).id();
    let zones = |app: &App| app.world().get::<ZoneCulled>(projector).unwrap().zones.len();
    app.update();
    assert_eq!(zones(&app), 1);
    app.world_mut().get_mut::<Transform>(piece).unwrap().translation.y = -20.0;
    app.update();
    assert_eq!(zones(&app), 2);
    app.world_mut().entity_mut(piece).despawn();
    app.update();
    assert_eq!(zones(&app), 1);
}

#[test]
fn a_backdrop_is_reached_from_its_front_unless_two_sided_or_zoneless() {
    let surface = Backdrop { plane: Plane::from([1.0, 0.0, 0.0, 0.0]), zones: [2, 1], from_behind: false, min: Vector::new(0.0, -1.0, -1.0), max: Vector::new(0.0, 1.0, 1.0) };
    let unwalked = VisibleZones::default();
    let [front, behind] = [10.0, -10.0].map(|x| Vector::new(x, 0.0, 0.0));
    assert!(surface.reached(front, Some(1), &unwalked));
    assert!(!surface.reached(behind, Some(2), &unwalked));
    assert!(surface.reached(behind, Some(0), &unwalked));
    assert!(Backdrop { from_behind: true, ..surface }.reached(behind, Some(2), &unwalked));
}

#[test]
fn a_forced_zone_restriction_outlasts_every_change_to_its_actors_box() {
    bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    let mut collision = two_zone_collision();
    let level = collision.0.as_mut().and_then(Arc::get_mut).unwrap();
    level.model.zones = vec![p2_assets::Zone { actor: 0, connectivity: [0; 4], last_render_time: 0.0 }; 3];
    let mut app = App::new();
    app.insert_resource(collision).init_resource::<ShownScene>().init_resource::<ShadowOnly>().init_resource::<WorldSeenZones>();
    app.add_systems(Update, (follower_zones, zone_visibility).chain());
    let camera = app.world_mut().spawn((SceneView::default(), Transform::default(), Projection::default())).id();

    let bounds = |half: f32| Aabb::from_min_max(Vec3::splat(-half), Vec3::splat(half));
    let at = |y: f32| Transform::from_xyz(0.0, y, 0.0);
    let follow = |actor| FollowActor { actor, scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let restrictions = [None, Some(vec![1]), Some(vec![2]), Some(Vec::new())];
    let actors = [1, 2, 3, 4].map(ObjectId::from_index);
    let roots: Vec<_> = actors
        .into_iter()
        .zip(&restrictions)
        .map(|(actor, only_from)| {
            let root = app.world_mut().spawn((ActorModel(actor), Visibility::default())).id();
            restrict_actor_view(&mut app.world_mut().commands(), root, only_from.clone());
            app.world_mut().flush();
            let first = if only_from.is_some() { Visibility::Hidden } else { Visibility::Inherited };
            assert_eq!(app.world().get::<Visibility>(root), Some(&first));
            (root, app.world_mut().spawn((follow(actor), at(50.0), bounds(10.0), ChildOf(root))).id())
        })
        .collect();
    let check = |app: &mut App, zones: &[u8], change: &str| {
        for (y, seen_from) in [(-50.0, 1), (50.0, 2)] {
            *app.world_mut().get_mut::<Transform>(camera).unwrap() = at(y);
            app.update();
            for (&(root, _), only_from) in roots.iter().zip(&restrictions) {
                let culled = app.world().get::<ZoneCulled>(root).unwrap();
                assert_eq!((culled.zones.as_slice(), &culled.only_from), (zones, only_from), "{change}");
                let drawn = only_from.as_ref().is_none_or(|from| from.contains(&seen_from));
                let expected = if drawn { Visibility::Inherited } else { Visibility::Hidden };
                assert_eq!(app.world().get::<Visibility>(root), Some(&expected), "{change}: {only_from:?} seen from zone {seen_from}");
            }
        }
    };
    check(&mut app, &[2], "first box");

    let changes = [
        ("moved within its zone", at(51.0), 10.0, vec![2]),
        ("moved across the portal", at(0.0), 10.0, vec![1, 2]),
        ("moved into the other zone", at(-50.0), 10.0, vec![1]),
        ("scaled into both zones", at(-50.0).with_scale(Vec3::splat(6.0)), 10.0, vec![1, 2]),
        ("scaled back", at(-50.0), 10.0, vec![1]),
        ("given a larger mesh", at(-50.0), 60.0, vec![1, 2]),
        ("given a smaller mesh", at(-50.0), 10.0, vec![1]),
    ];
    for (change, place, half, zones) in changes {
        for &(_, section) in &roots {
            app.world_mut().entity_mut(section).insert((place, bounds(half)));
        }
        check(&mut app, &zones, change);
    }

    for (actor, &(root, _)) in actors.into_iter().zip(&roots) {
        app.world_mut().spawn((follow(actor), at(50.0), bounds(10.0), ChildOf(root)));
    }
    check(&mut app, &[1, 2], "a section added");
    for &(_, section) in &roots {
        app.world_mut().entity_mut(section).despawn();
    }
    check(&mut app, &[2], "its first section removed");
}

#[test]
fn without_bsp_leaves_a_tag_does_not_wait_forever_for_a_box() {
    let mut app = App::new();
    let mut collision = two_zone_collision();
    Arc::get_mut(collision.0.as_mut().unwrap()).unwrap().model.leaves.clear();
    app.insert_resource(collision);
    let world = app.world_mut();
    let root = world.spawn(Visibility::Inherited).id();
    restrict_actor_view(&mut world.commands(), root, Some(vec![1]));
    world.flush();
    assert!(world.get::<ZoneCulled>(root).is_none());
    assert_eq!(world.get::<Visibility>(root), Some(&Visibility::Inherited));
}
