use super::*;

#[test]
fn portal_walk_requires_the_same_map_eye_zone_and_planes() {
    let map = || Arc::new(ZonePortals::new(&two_zone_model(), Vec::new()));
    let portals = map();
    let planes = vec![Plane::from([1.0, 0.0, 0.0, 1.0])];
    let key = WalkKey { portals: Arc::downgrade(&portals), eye: [0.0; 3], zone: 1, planes: planes.clone(), filtered: vec![ObjectId::from_index(1)] };
    let filtered = [ObjectId::from_index(1)];
    assert!(key.matches(&portals, [0.0; 3], 1, &planes, &filtered));
    assert!(!key.matches(&portals, [1.0; 3], 1, &planes, &filtered));
    assert!(!key.matches(&portals, [0.0; 3], 2, &planes, &filtered));
    assert!(!key.matches(&portals, [0.0; 3], 1, &[], &filtered));
    assert!(!key.matches(&portals, [0.0; 3], 1, &planes, &[]));
    drop(portals);
    assert!(!key.matches(&map(), [0.0; 3], 1, &planes, &filtered));
}

#[test]
fn child_walk_rejects_a_moved_portal_and_a_replaced_level() {
    let map = || Arc::new(ZonePortals::new(&two_zone_model(), Vec::new()));
    let mut walk = PortalWalk::default();
    let portals = map();
    let through = || vec![Plane::from([1.0, 0.0, 0.0, 1.0])];
    assert!(walk.update(&portals, [0.0; 3], 1, through(), &[]));
    assert!(!walk.update(&portals, [0.0; 3], 1, through(), &[]));
    assert!(walk.update(&portals, [0.0; 3], 1, Vec::new(), &[]));
    assert!(walk.update(&portals, [0.0; 3], 2, Vec::new(), &[]));
    assert!(walk.update(&portals, [1.0; 3], 2, Vec::new(), &[]));
    assert!(walk.update(&map(), [1.0; 3], 2, Vec::new(), &[]));
}

#[test]
fn a_still_eye_walks_again_only_when_the_filtered_antiportals_change() {
    let portals = Arc::new(ZonePortals::new(&two_zone_model(), Vec::new()));
    let ids = [1, 2].map(ObjectId::from_index);
    let mut walk = PortalWalk::default();
    for (filtered, walks) in [(&ids[..1], true), (&ids[..1], false), (&ids[..], true), (&ids[..], false), (&ids[1..], true), (&ids[..0], true), (&ids[..0], false)] {
        assert_eq!(walk.update(&portals, [0.0; 3], 1, Vec::new(), filtered), walks, "{filtered:?}");
    }
}

fn box_volume() -> p2_assets::ConvexVolume {
    let face = |axis: usize, side: f32| {
        let vertices = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|[a, b]| {
            let mut corner = [side; 3];
            (corner[(axis + 1) % 3], corner[(axis + 2) % 3]) = (a, b);
            corner
        });
        p2_assets::ConvexFace { plane: [0.0; 4], vertices: vertices.to_vec() }
    };
    p2_assets::ConvexVolume { faces: (0..3).flat_map(|axis| [face(axis, -1.0), face(axis, 1.0)]).collect(), edges: Vec::new() }
}

const DOWN: f32 = -std::f32::consts::FRAC_PI_2;
const UP: f32 = std::f32::consts::FRAC_PI_2;

fn door_level() -> LevelCollision {
    let mut collision = two_zone_collision();
    let model = &mut collision.0.as_mut().and_then(Arc::get_mut).unwrap().model;
    model.zones = vec![p2_assets::Zone { actor: 0, connectivity: [0; 4], last_render_time: 0.0 }; 3];
    model.points = vec![[-20.0, -20.0, 0.0], [20.0, -20.0, 0.0], [20.0, 20.0, 0.0], [-20.0, 20.0, 0.0]];
    model.verts = (0..4).map(|point| p2_assets::Vert { point, side: None }).collect();
    model.nodes[0].num_vertices = 4;
    model.surfaces = vec![p2_assets::BspSurface {
        material: 0, poly_flags: p2_assets::poly_flags::PORTAL, base: 0, normal: 0, texture_u: 0, texture_v: 0,
        brush_poly: None, actor: 0, plane: [0.0, 0.0, 1.0, 0.0], light_map_scale: 1.0,
    }];
    collision
}

fn covered_door(level: &LevelCollision, antiportal: ObjectId) -> Arc<ZonePortals> {
    let placement = p2_render_cpu::MeshPlacement { location: [0.0, 0.0, 20.0].into(), rotation: [0; 3].into(), scale: [10.0; 3].into(), pre_pivot: [0.0; 3].into() };
    let actor = p2_render_cpu::AntiportalActor::new(antiportal, &box_volume(), &placement, |_, _| vec![1, 2]).unwrap();
    Arc::new(ZonePortals::new(level.model().unwrap(), vec![actor]))
}

fn eye_over_door(antiportal: ObjectId, turn: f32, far: Vec<PortalView>) -> App {
    bevy::tasks::ComputeTaskPool::get_or_init(bevy::tasks::TaskPool::default);
    let level = door_level();
    let mut app = App::new();
    app.insert_resource(ShownScene { portals: Some(covered_door(&level, antiportal)), ..Default::default() }).insert_resource(level);
    app.init_resource::<ShadowOnly>().init_resource::<WorldSeenZones>().insert_resource(PortalViews(far));
    app.insert_resource(MainView { viewport: Some((UVec2::ZERO, UVec2::new(800, 800))), ..Default::default() });
    app.add_systems(Update, zone_visibility);
    app.world_mut().spawn((SceneView::default(), Transform::from_xyz(0.0, 50.0, 0.0).with_rotation(Quat::from_rotation_x(turn)), Projection::default()));
    app
}

fn far_view_down() -> PortalView {
    PortalView { rect: [0.0, 0.0, 1.0, 1.0], location: [0.0, 0.0, 50.0].into(), rotation: Rotator { pitch: -16384, yaw: 0, roll: 0 }, fov: 45.0 }
}

fn filter(app: &mut App, main: &[ObjectId], child: &[ObjectId]) {
    app.world_mut().resource_mut::<FrameFacts>().filtered_antiportals = FilteredAntiportals { main: main.to_vec(), child: child.to_vec() };
}

#[test]
fn main_and_far_views_follow_their_own_filtered_antiportals_from_a_still_eye() {
    use crate::gpu::compiling::LoadHold;
    let [antiportal, other] = [1, 2].map(ObjectId::from_index);
    for (name, turn, far) in [("main view", DOWN, Vec::new()), ("far view", UP, vec![far_view_down()])] {
        let main_only = far.is_empty();
        let filter_own = |app: &mut App, own: &[ObjectId], unused: &[ObjectId]| {
            let (main, child) = if main_only { (own, unused) } else { (unused, own) };
            filter(app, main, child);
        };
        let mut app = eye_over_door(antiportal, turn, far);
        let room = ZoneCulled { zones: vec![1], min: [-2.0, -2.0, -12.0], max: [2.0, 2.0, -10.0], only_from: None };
        let root = app.world_mut().spawn((room, Visibility::default())).id();
        let shown = |app: &mut App| {
            app.update();
            *app.world().get::<Visibility>(root).unwrap() == Visibility::Inherited
        };
        assert!(!shown(&mut app), "{name}: without a running game every antiportal hides");
        app.init_resource::<FrameFacts>();
        for (own, expected) in [(vec![], false), (vec![antiportal], true), (vec![antiportal], true), (vec![other], false), (vec![other, antiportal], true)] {
            for unused in [&[][..], &[antiportal]] {
                filter_own(&mut app, &own, unused);
                assert_eq!(shown(&mut app), expected, "{name}: {own:?}, the other view {unused:?}");
            }
        }
        let next = covered_door(app.world().resource::<LevelCollision>(), antiportal);
        app.world_mut().resource_mut::<ShownScene>().portals = Some(next);
        filter_own(&mut app, &[], &[]);
        assert!(!shown(&mut app), "{name}: the next map starts with its own list");
        app.insert_resource(LoadHold(true));
        assert!(shown(&mut app), "{name}: a load hold shows all");
        filter_own(&mut app, &[antiportal], &[]);
        app.insert_resource(LoadHold(false));
        assert!(shown(&mut app), "{name}: the list that changed during the hold applies");
        filter_own(&mut app, &[], &[]);
        assert!(!shown(&mut app), "{name}: active again");
    }
}

#[test]
fn an_antiportal_filtered_in_one_view_still_blocks_the_other_in_the_same_frame() {
    let antiportal = ObjectId::from_index(1);
    let mut app = eye_over_door(antiportal, DOWN, vec![far_view_down()]);
    app.init_resource::<FrameFacts>().init_resource::<WorldZoneVolumes>().init_resource::<ChildZoneVolumes>();
    let ids = [antiportal];
    let (off, on) = (&ids[..], &ids[..0]);
    for (main, child) in [(on, on), (off, on), (on, off), (off, off), (off, on), (on, on)] {
        filter(&mut app, main, child);
        app.update();
        let [child_volumes] = app.world().resource::<ChildZoneVolumes>().0.as_slice() else { panic!("one far view") };
        let opened = [app.world().resource::<WorldZoneVolumes>(), child_volumes].map(|volumes| {
            let [_, lower_room_volumes, ..] = volumes.sets[1];
            lower_room_volumes > 0
        });
        assert_eq!(opened, [!main.is_empty(), !child.is_empty()], "main {main:?}, child {child:?}");
    }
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
