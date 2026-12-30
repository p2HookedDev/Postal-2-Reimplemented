use super::*;

#[test]
fn resting_lod_tracks_skin_overrides_on_the_original_section() {
    use bevy::asset::{AssetId, Assets};
    use bevy::ecs::world::World;
    use bevy::image::Image;
    use bevy::material::AlphaMode;
    use bevy::pbr::{MeshMaterial3d, StandardMaterial};

    let mut world = World::new();
    world.init_resource::<LampAtlas>();
    world.init_resource::<RestingProps>();
    world.init_resource::<Time<Real>>();
    let mut images = Assets::<Image>::default();
    let mut materials = Assets::<StandardMaterial>::default();
    let [original, replacement] = [(); 2].map(|()| images.add(Image::default()));
    let [first, second, glass] = [(original.clone(), AlphaMode::Mask(0.25)), (replacement.clone(), AlphaMode::Mask(0.75)), (original.clone(), AlphaMode::Blend)]
        .map(|(image, alpha_mode)| materials.add(StandardMaterial { base_color_texture: Some(image), alpha_mode, ..Default::default() }));
    world.insert_resource(materials);
    let follow = FollowActor { actor: p2_handoff::ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let [near, far] = [0, 1].map(|level| world.spawn((
        Mesh3d::default(), MeshMaterial3d(first.clone()), follow, Aabb::default(), GlobalTransform::default(),
        RenderLayers::layer(RESTING_PROP_LAYER), StaticMeshLod { entries: [(500.0, 1)].into(), level },
    )).id());
    let system = world.register_system(list_resting_props);
    let mut check = |distance: f32, skin, expected: Option<(AssetId<Image>, f32)>| {
        for entity in [near, far] {
            let drawn = world.get::<StaticMeshLod>(entity).unwrap().drawn_at(Some(distance));
            let visibility = if drawn { Visibility::Inherited } else { Visibility::Hidden };
            if world.get::<Visibility>(entity) != Some(&visibility) {
                world.entity_mut(entity).insert(visibility);
            }
        }
        world.entity_mut(near).insert(MeshMaterial3d::<StandardMaterial>(skin));
        world.run_system(system).unwrap();
        let held = &world.resource::<RestingProps>().0;
        assert_eq!(held.iter().map(|prop| (prop.entity, prop.caster.cut.map(|cut| (cut.image, cut.cutoff)))).collect::<Vec<_>>(), expected.map(|cut| (near, Some(cut))).into_iter().collect::<Vec<_>>());
    };
    check(499.0, first.clone(), Some((original.id(), 0.25)));
    check(500.0, second, Some((replacement.id(), 0.75)));
    check(501.0, glass, None);
    check(499.0, first, Some((original.id(), 0.25)));
}

#[test]
fn a_stationary_prop_recasts_at_its_new_scale_and_keeps_its_offset() {
    use bevy::ecs::world::World;
    use bevy::math::Vec3A;

    let mut world = World::new();
    world.init_resource::<LampAtlas>();
    world.init_resource::<RestingProps>();
    world.init_resource::<Time<Real>>();
    let follow = FollowActor { actor: p2_handoff::ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let bounds = Aabb { center: Vec3A::X, half_extents: Vec3A::ONE };
    let prop = world.spawn((Mesh3d::default(), follow, bounds, RenderLayers::layer(RESTING_PROP_LAYER))).id();
    let system = world.register_system(list_resting_props);
    for x in [1.0, 3.0, -3.0, 0.0, 1.0] {
        let scale = Vec3::new(x, 2.0, 0.5);
        let pose = GlobalTransform::from(Transform::from_scale(scale));
        world.entity_mut(prop).insert(pose);
        world.run_system(system).unwrap();
        let held = &world.resource::<RestingProps>().0;
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].center, Vec3::X * x);
        assert_eq!(held[0].half, scale.abs());
        assert_eq!(held[0].caster.world_from_mesh, pose.to_matrix());
    }
}

#[test]
fn a_model_with_lod_levels_casts_from_its_own_mesh_while_any_level_is_shown() {
    assert!(casts_at_rest(None, false, false) && !casts_at_rest(None, true, false));
    assert!(casts_at_rest(Some(0), true, true), "its own mesh casts while the eye's distance shows a coarser level");
    assert!(!casts_at_rest(Some(1), false, true), "a coarser level never casts");
    assert!(!casts_at_rest(Some(0), true, false), "a hidden actor casts nothing");
}

#[test]
fn a_prop_jittering_under_the_wake_distance_stays_where_it_was_listed() {
    use bevy::math::Quat;
    let listed = GlobalTransform::from_xyz(100.0, 0.0, 0.0);
    let jittered = GlobalTransform::from(Transform::from_xyz(100.0 + PROP_WAKE_UNITS * 0.5, 0.0, 0.0).with_rotation(Quat::from_rotation_y(PROP_WAKE_RADIANS * 0.5)));
    assert!(at_rest(&listed, &jittered));
    assert!(!at_rest(&listed, &GlobalTransform::from_xyz(100.0 + PROP_WAKE_UNITS * 2.0, 0.0, 0.0)));
    assert!(!at_rest(&listed, &GlobalTransform::from(Transform::from_xyz(100.0, 0.0, 0.0).with_rotation(Quat::from_rotation_y(PROP_WAKE_RADIANS * 2.0)))));
    let rotated = |angle| GlobalTransform::from(Transform::from_scale(Vec3::new(-48.0, 0.125, 3.0)).with_rotation(Quat::from_rotation_y(angle)));
    assert!(at_rest(&rotated(1.0), &rotated(1.0 + PROP_WAKE_RADIANS * 0.5)));
}
