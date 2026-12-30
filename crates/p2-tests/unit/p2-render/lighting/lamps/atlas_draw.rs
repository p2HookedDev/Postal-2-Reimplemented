use bevy::math::{Mat4, Vec2, Vec4};

use super::*;
#[test]
fn a_giant_window_holds_a_mover_inside_it_and_not_one_off_it() {
    let (at, mover, half) = (Vec3::new(-760.7, -13393.5, -14153.4), Vec3::new(8401.0, -20449.7, -9153.2), Vec3::splat(70.0));
    let window = |center: Vec2, width: f32| TileView::Window { at, radius: 250_025.0, face: 0, center, width, depths: Vec2::new(5243.0, 16384.0) };
    assert!(window(Vec2::new(0.3086, 0.8216), 0.25).rect(0, mover, half).is_some(), "the widest window holds the mover");
    assert!(window(Vec2::new(0.3086, 0.8216), 0.015_625).rect(0, mover, half).is_none(), "the finest window is far off it");
    assert!(window(Vec2::new(0.227, 0.885), 0.015_625).rect(0, mover, half).is_some(), "a fine window over it holds it");
}    use crate::lighting::lamps::sun_squares::{SQUARE_DEPTH_UNITS, eye_over, low_sun, place_squares, sun_of};
use crate::gpu::shaders::shader_const;

const SHADER: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/mover_caster.wesl"));

#[test]
fn the_static_pipelines_step_over_the_bakes_vertices() {
    let layout = BindGroupLayoutDescriptor::new("test", &[]);
    for placing in [Placing::Viewports, Placing::ClipDistances] {
        let [_, solid, masked] = tile_pipelines(placing, [&layout; 3]);
        assert_eq!([solid, masked].map(|pipeline| pipeline.vertex.buffers[0].array_stride), [size_of::<[f32; 3]>() as u64, size_of::<[f32; 6]>() as u64]);
    }
}

#[test]
fn a_tile_record_holds_the_faces_view_and_its_placing_and_a_body_record_the_casters_transform_cutoff_first_joint_and_uv_rows() {
    let tile_at = tile_record(TileView::Lamp { at: Vec3::new(1.0, 2.0, 3.0), radius: 108.0 }, 4, [0.25, 0.5, -0.75, 0.125]);
    assert_eq!(size_of_val(&tile_at), TILE_RECORD_SIZE as usize);
    let tile_at = tile_at.as_flattened();
    assert_eq!(&tile_at[..12], FACE_AXES[4].map(|[a, b, c]| [a, b, c, 0.0]).as_flattened());
    assert_eq!(tile_at[12..16], [1.0, 2.0, 3.0, 1.0 / 108.0]);
    assert_eq!(tile_at[20..24], [0.25, 0.5, -0.75, 0.125]);
    let uv = [Vec4::new(1.0, -2.0, 3.0, -4.0), Vec4::new(5.0, 6.0, -7.0, 8.0)];
    let cut = Some(CasterCut { image: AssetId::default(), cutoff: 0.5, uv });
    let caster = MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::from_translation(Vec3::new(4.0, 5.0, 6.0)), joints: Some(7..9), mover: 0, cut };
    let body = body_record(&caster, 3);
    assert_eq!(size_of_val(&body), BODY_SIZE as usize);
    assert_eq!(body[12..15], [4.0, 5.0, 6.0]);
    assert_eq!(body[16..18], [0.5, 3.0]);
    assert_eq!(body[20..], [1.0, -2.0, 3.0, -4.0, 5.0, 6.0, -7.0, 8.0]);
    assert_eq!(body_record(&MoverCaster { cut: None, ..caster }, 3)[16..18], [0.0, 3.0]);
}

#[test]
fn fixed_masks_use_the_drawn_image_size_and_keep_the_divisor() {
    use p2_assets::{TexCoordCount, UvModifier};

    let mut mask = FixedCut { switch: None, image: Handle::default(), cutoff: 0.25, uv: Vec::new(), stage_size: None };
    let plain = fixed_record(&mask, 0.0, [128.0, 64.0]);
    assert_eq!(size_of_val(&plain) as f64, shader_const(SHADER, "MASK_BYTES"));
    assert_eq!(plain, [[0.25, 0.0, 0.0, 0.0], Vec4::X.to_array(), Vec4::Y.to_array()]);
    mask.uv.push(UvModifier::Scaler { scale: [2.0, 4.0], offset: [16.0, -8.0] });
    let flat = fixed_record(&mask, 0.0, [128.0, 64.0]);
    assert_eq!(flat[1..], [[0.5, 0.0, 0.125, 0.0], [0.0, 0.25, -0.125, 0.0]]);
    mask.stage_size = Some([32.0, 16.0]);
    let staged = fixed_record(&mask, 0.0, [128.0, 64.0]);
    assert_eq!(staged[1..], [[0.5, 0.0, 0.5, 0.0], [0.0, 0.25, -0.5, 0.0]]);

    let mut planes = Mat4::IDENTITY.to_cols_array_2d();
    planes[0][2] = 0.5;
    planes[1][2] = -0.25;
    mask.uv = vec![UvModifier::Matrix { planes }, UvModifier::Projected { count: TexCoordCount::Three }];
    let projected = fixed_record(&mask, 0.0, [128.0, 64.0]);
    assert_eq!(projected[1..], [[1.0, 0.0, 0.0, 0.5], [0.0, 1.0, 0.0, -0.25]]);
}

#[test]
fn resting_membership_tracks_the_view_lamp_and_prop_indices() {
    let mut cache = SquareProps::default();
    let prop = RestingProp {
        entity: bevy::ecs::prelude::Entity::PLACEHOLDER,
        caster: MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::IDENTITY, joints: None, mover: 0, cut: None },
        center: Vec3::ZERO, half: Vec3::ONE, light: super::super::resting::PropLight { lamp: Some(7), sun: false },
    };
    let props = [prop];
    let view = TileView::Lamp { at: Vec3::ZERO, radius: 100.0 };
    assert!(cache.update(view, Some(7), &props));
    assert_eq!(cache.indices, [0]);
    assert!(!cache.update(view, Some(7), &props));
    let shifted = TileView::Lamp { at: Vec3::from(FACE_AXES[0][2]) * 10.0, radius: 100.0 };
    assert!(cache.update(shifted, Some(7), &props));
    assert!(cache.indices.is_empty());
    assert!(cache.update(view, Some(7), &props));
    assert!(cache.update(view, Some(8), &props));
    assert!(cache.indices.is_empty());
    assert!(cache.update(view, Some(7), &props));
    let mut unrelated = props[0].clone();
    unrelated.light.lamp = Some(8);
    cache.invalidate(false, &[unrelated]);
    assert!(!cache.update(view, Some(7), &props));
    cache.invalidate(false, &props);
    assert!(cache.update(view, Some(7), &props));
    cache.invalidate(true, &[]);
    assert!(cache.update(view, Some(7), &[]));
    assert!(cache.indices.is_empty());
}

#[test]
fn atlas_restart_drops_square_membership_even_when_the_new_map_is_empty() {
    let mut cube = CubeAtlasState::default();
    let view = TileView::Lamp { at: Vec3::ZERO, radius: 100.0 };
    cube.square_props[0].key = Some((view, None));
    cube.square_props[0].indices.push(42);
    cube.start(1, (0, 2048, 2048), SMALLEST_SIDE);
    assert!(cube.square_props[0].update(view, None, &[]));
    assert!(cube.square_props[0].indices.is_empty());
}

#[test]
fn restored_fixed_masks_reapply_the_live_switch_and_the_placed_skin() {
    use bevy::asset::Assets;
    use bevy::material::AlphaMode;
    use crate::world::level_collision::FixedSwitch;
    use crate::world::scene::SectionView;
    use crate::world::shader_layers::SkinColor;
    use crate::world::view::SwitchedLook;
    use super::super::atlas::lamp_bake;

    let mut images = Assets::<Image>::default();
    let [base, initial] = [(); 2].map(|()| images.add(Image::default()));
    let initial_mode = AlphaMode::Mask(0.25);
    let coat = SkinColor { color: [255, 255, 255, 128], ..Default::default() };
    let mut bake = lamp_bake(&[], 0, &[], &[]);
    bake.masks = [None, Some(coat)].map(|skin| FixedCut {
        image: initial.clone(), cutoff: 0.25, uv: Vec::new(), stage_size: Some([4.0, 2.0]),
        switch: Some(FixedSwitch { base: base.clone(), mode: initial_mode, skin }),
    }).into();
    let bake = Arc::new(bake);
    let mut inputs = MaskInputs::default();
    let mut animated = AnimatedMaterials::default();
    inputs.extract(&bake, Some(&animated));
    assert_eq!(inputs.cuts, bake.masks);
    assert!(inputs.pending.is_empty());

    let section = |alpha_mode| SectionView { alpha_mode, ..SectionView::textured(Handle::default(), None) };
    for (mode, expected) in [
        (AlphaMode::Mask(0.375), [0.375, 0.375 * 255.0 / 128.0]),
        (AlphaMode::Blend, [2.0; 2]),
        (AlphaMode::Opaque, [0.0; 2]),
        (AlphaMode::Mask(0.75), [0.75, 2.0]),
    ] {
        animated.switched.insert(base.id(), SwitchedLook { was: section(initial_mode), now: section(mode) });
        animated.switch_revision += 1;
        inputs.extract(&bake, Some(&animated));
        assert_eq!(inputs.pending, [0, 1].map(|index| (index, MaskRefresh::Compare)).into_iter().collect());
        for (cut, cutoff) in inputs.cuts.iter().zip(expected) {
            assert_eq!(cut.image, base);
            assert!((cut.cutoff - cutoff).abs() < 1e-6, "{mode:?} {cut:?}");
            assert!(cut.stage_size.is_none());
        }
        inputs.pending.clear();
        inputs.extract(&bake, Some(&animated));
        assert!(inputs.pending.is_empty());
        let replacement = Arc::new((*bake).clone());
        let mut restored = MaskInputs::default();
        restored.extract(&bake, None);
        restored.extract(&replacement, Some(&animated));
        assert_eq!(restored.cuts, inputs.cuts);
    }
    inputs.extract(&bake, None);
    assert_eq!(inputs.cuts, bake.masks);
}

#[test]
fn one_changed_group_leaves_other_casts_of_the_same_image_alone() {
    use ShadowTile::{Lamp, Movers, Still};

    let mut cube = CubeAtlasState::default();
    let tile = Tile { corner: Default::default(), side: SMALLEST_SIDE };
    cube.held.push((7, tile));
    cube.sun_movers = 3;
    let view = TileView::Lamp { at: Vec3::ZERO, radius: 100.0 };
    cube.sun[..2].fill(Some(view));
    let tiles = [Lamp(7, 0), Lamp(7, 1), Still(0), Still(1), Movers(0), Movers(1)];
    let masks = [Some(1), Some(0), Some(1), Some(0), Some(1), None];
    cube.record_masks(&tiles, (0..).zip(masks.map(|fixed| MaskUse { image: AssetId::default(), fixed })));
    cube.invalidate_masks(|used| used.fixed == Some(1));
    assert_eq!(cube.retry, [(7, 0, tile)]);
    assert_eq!(cube.sun[..2], [None, Some(view)]);
    assert_eq!(cube.sun_retry, 1);
}

#[test]
fn rewriting_a_mask_redraws_only_the_tiles_still_using_it() {
    use bevy::asset::Assets;
    use bevy::ecs::world::World;
    use bevy::render::MainWorld;
    use crate::effects::animated_images::AnimatedImages;
    use ShadowTile::{Lamp, Movers, Still};

    let mut images = Assets::<Image>::default();
    let [a, b] = [(); 2].map(|()| images.add(Image::default()));
    let mut main = MainWorld::default();
    main.init_resource::<AnimatedImages>();
    main.init_resource::<Messages<AssetEvent<Image>>>();
    let tile = Tile { corner: Default::default(), side: SMALLEST_SIDE };
    let mut cube = CubeAtlasState::default();
    cube.held.push((7, tile));
    let view = TileView::Lamp { at: Vec3::ZERO, radius: 100.0 };
    cube.sun[0] = Some(view);
    cube.sun[1] = Some(view);
    cube.sun_movers = 3;
    let draws = [Lamp(7, 0), Lamp(7, 1), Still(0), Still(1), Movers(0), Movers(1)];
    let used = |image: &Handle<Image>| MaskUse { image: image.id(), fixed: None };
    cube.record_masks(&draws, (0..6).map(|i| (i, used(&a))));
    cube.record_masks(&[Lamp(7, 1), Still(1), Movers(1)], [(0, used(&b)), (2, used(&b))].into_iter());

    let mut render = World::new();
    render.insert_resource(cube);
    render.insert_resource(main);
    render.init_resource::<CasterShare>();
    let extract = render.register_system(invalidate_changed_masks);
    render.resource_mut::<MainWorld>().resource_mut::<Messages<AssetEvent<Image>>>().write(AssetEvent::Modified { id: a.id() });
    render.run_system(extract).unwrap();
    {
        let mut cube = render.resource_mut::<CubeAtlasState>();
        assert_eq!(cube.retry, [(7, 0, tile)]);
        assert_eq!(cube.sun[..2], [None, Some(view)]);
        assert_eq!(cube.sun_retry, 1);
        cube.retry.clear();
        cube.sun_retry = 0;
        cube.sun[0] = Some(view);
        cube.record_masks(&[Still(0)], [(0, used(&a))].into_iter());
    }
    render.resource_mut::<MainWorld>().resource_mut::<AnimatedImages>().stepped.push(b.id());
    render.run_system(extract).unwrap();
    let mut cube = render.resource_mut::<CubeAtlasState>();
    assert_eq!(cube.retry, [(7, 1, tile)]);
    assert_eq!(cube.sun_retry, 2);
    assert_eq!(cube.sun[..2], [Some(view), Some(view)]);
    cube.start(1, (0, 2048, 2048), SMALLEST_SIDE);
    assert!(cube.masks.is_empty());
    assert!(cube.mask_images.is_empty());
}

#[test]
fn a_stationary_mover_redraws_its_shadow_when_only_the_cutout_changes() {
    use bevy::asset::Assets;
    use super::super::atlas::lamp_bake;

    let mut images = Assets::<Image>::default();
    let [a, b] = [(); 2].map(|()| images.add(Image::default()));
    let bake = lamp_bake(&[], 0, &[], &[Some(([0.0; 3], 128.0))]);
    let tile = Tile { corner: Default::default(), side: SMALLEST_SIDE };
    let mut cube = CubeAtlasState::default();
    cube.published.insert(0, tile);
    let mut movers = MoverCasts::default();
    movers.lit.push(MoverLit { mover: 0, lamp: 0, center: Vec3::X * 32.0, half: Vec3::ONE });
    movers.casters.push(MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::IDENTITY, joints: None, mover: 0, cut: None });
    let changed = Changed { movers: true, resting: false };
    let still = [Vec4::X, Vec4::Y];
    let shifted = [Vec4::new(1.0, 0.0, 0.5, 0.0), Vec4::Y];
    let projected = [shifted[0], Vec4::new(0.0, 1.0, 0.0, 0.25)];
    let cut = |image: &Handle<Image>, cutoff, uv| Some(CasterCut { image: image.id(), cutoff, uv });
    for cut in [None, cut(&a, 0.25, still), cut(&a, 0.75, still), cut(&b, 0.75, still), cut(&b, 0.75, shifted), cut(&b, 0.75, projected), None] {
        movers.casters[0].cut = cut;
        assert_eq!(cube.faces_due(&bake, &movers, &[], changed), [(0, 0, tile)], "{cut:?}");
        assert!(cube.moved.contains(&0));
        assert!(cube.faces_due(&bake, &movers, &[], changed).is_empty());
        assert!(cube.moved.is_empty());
    }
}

#[test]
fn changing_only_the_dominant_lamp_clears_the_old_face_and_draws_the_new_one() {
    use super::super::atlas::lamp_bake;

    let bake = lamp_bake(&[], 0, &[], &[Some(([0.0; 3], 128.0)), Some(([64.0, 0.0, 0.0], 128.0))]);
    let [west, east] = [0, 3 * SMALLEST_SIDE].map(|x| Tile { corner: bevy::math::UVec2::new(x, 0), side: SMALLEST_SIDE });
    let mut cube = CubeAtlasState::default();
    cube.published.extend([(0, west), (1, east)]);
    let mut movers = MoverCasts::default();
    movers.casters.push(MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::from_translation(Vec3::X * 32.0), joints: None, mover: 0, cut: None });
    movers.lit.push(MoverLit { mover: 0, lamp: 0, center: Vec3::X * 32.0, half: Vec3::ONE });
    let changed = Changed { movers: true, resting: false };
    assert_eq!(cube.faces_due(&bake, &movers, &[], changed), [(0, 0, west)]);
    movers.lit[0].lamp = 1;
    cube.note_changes(changed);
    cube.note_changes(Changed::default());
    let pending = std::mem::take(&mut cube.pending);
    assert_eq!(cube.faces_due(&bake, &movers, &[], pending), [(0, 0, west), (1, 1, east)]);
    assert!(cube.moved.is_empty(), "the sunlight view has not changed");
    assert!(cube.faces_due(&bake, &movers, &[], changed).is_empty());
    let last = movers.lit.pop().unwrap();
    assert_eq!(cube.faces_due(&bake, &movers, &[], changed), [(1, 1, east)]);
    movers.lit.push(last);
    assert_eq!(cube.faces_due(&bake, &movers, &[], changed), [(1, 1, east)]);
}

#[test]
fn only_changed_props_dirty_their_old_and_new_faces() {
    let prop = |id| RestingProp {
        entity: bevy::ecs::prelude::Entity::from_raw_u32(id).unwrap(),
        caster: MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::IDENTITY, joints: None, mover: 0, cut: None },
        center: Vec3::ZERO, half: Vec3::ONE, light: Default::default(),
    };
    let mut moved = prop(3);
    moved.center = Vec3::X;
    let mut old = [prop(1), prop(2), prop(3), prop(5)];
    let mut new = [prop(2), moved.clone(), prop(4), prop(5)];
    let mut expected = [prop(1), prop(3), moved, prop(4)];
    for list in [&mut old, &mut new, &mut expected] {
        list.sort_by_key(|prop| prop.entity);
    }
    assert!(changed_footprints(&old, &old).is_empty());
    assert_eq!(changed_footprints(&old, &new), expected);
    assert_eq!(changed_footprints(&new, &[]), new);
}

#[test]
fn the_bodies_hold_the_resting_props_then_each_mover_caster_a_cast_uses_once_with_only_the_joints_it_uses() {
    let caster = |mover: u32, joints: Option<std::ops::Range<u32>>| MoverCaster { mesh: AssetId::default(), world_from_mesh: Mat4::from_translation(Vec3::splat(mover as f32)), joints, mover, cut: None };
    let joints = (0..10).map(|at| Mat4::from_translation(Vec3::splat(at as f32))).collect();
    let movers = MoverCasts { casters: vec![caster(0, Some(2..5)), caster(1, None), caster(2, Some(7..9)), caster(3, Some(2..5))], joints, ..MoverCasts::default() };
    let mut prop = RestingProp { entity: bevy::ecs::prelude::Entity::from_raw_u32(1).unwrap(), caster: caster(9, None), center: Vec3::ZERO, half: Vec3::ONE, light: Default::default() };
    let mut casts: Vec<Cast> = [2, 0, 2, 3].into_iter().zip(0..).map(|(body, tile_at)| Cast { draw: 0, tile_at, body }).collect();
    let mut bodies = Bodies::default();
    bodies.gather(&mut casts, &movers, std::slice::from_ref(&prop));
    assert_eq!(casts.iter().map(|cast| cast.body).collect::<Vec<_>>(), [1, 2, 1, 3], "after the one resting prop, in the order the casts first use them");
    assert_eq!(bodies.list.iter().map(|body| [body[12], body[17]]).collect::<Vec<_>>(), [[9.0, 0.0], [2.0, 0.0], [0.0, 2.0], [3.0, 2.0]]);
    assert_eq!(bodies.joints, [7, 8, 2, 3, 4].map(|at| movers.joints[at]), "a range two casters use is uploaded once");
    prop.caster = caster(6, None);
    bodies.gather(&mut [], &movers, std::slice::from_ref(&prop));
    assert_eq!(bodies.list.iter().map(|body| body[12]).collect::<Vec<_>>(), [9.0], "the resting props are listed again only once they change");
    bodies.resting_listed = false;
    bodies.gather(&mut [], &movers, std::slice::from_ref(&prop));
    assert_eq!(bodies.list.iter().map(|body| body[12]).collect::<Vec<_>>(), [6.0]);
}

fn in_atlas([x, y, w]: [f32; 3], place: [f32; 4]) -> [f32; 2] {
    [(x * place[0] + w * place[2]) / w, (y * place[1] + w * place[3]) / w]
}

#[test]
fn a_tiles_corners_land_on_its_place_in_the_target() {
    const SIDE: u32 = 128;
    let (width, height) = (8192, 4096);
    for (x, y) in [(0, 0), (128, 3840), (8064, 1024)] {
        let place = slot_place((x, y), SIDE, (width, height));
        for w in [1.0, 37.5] {
            for ([u, v], (column, row)) in [([-1.0, 1.0], (x, y)), ([1.0, -1.0], (x + SIDE, y + SIDE))] {
                let [ndc_x, ndc_y] = in_atlas([u * w, v * w, w], place);
                let (at_x, at_y) = ((ndc_x + 1.0) * 0.5 * width as f32, (1.0 - ndc_y) * 0.5 * height as f32);
                assert!((at_x - column as f32).abs() < 1e-2 && (at_y - row as f32).abs() < 1e-2, "{x} {y} {w}: {at_x} {at_y}");
            }
        }
    }
}

#[test]
fn a_square_tile_record_lands_a_point_on_its_texel_in_the_tile_and_stores_its_height_under_the_anchor() {
    let light = low_sun();
    let [right, up, toward] = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| light * axis);
    let square = place_squares(&sun_of(light, &[512.0]), eye_over(light, Vec2::new(256.0, -128.0), 40.0), &[None; SUN_SQUARES])[0].unwrap();
    let (size, corner, side) = ((8192, 4096), (1024, 640), 2048);
    let place = slot_place(corner, side, size);
    for [a, b, along] in [[300.0, -100.0, 50.0], [-200.0, 300.0, -900.0], [700.0, 250.0, 4000.0]] {
        let point = a * right + b * up + along * toward;
        let record = tile_record(TileView::Square(square), 0, place);
        let row = |at: usize| Vec4::from_array(record[at]);
        let from_lamp = point - row(3).truncate();
        let along = from_lamp.dot(row(2).truncate()) + row(2).w;
        let clip = Vec2::new(from_lamp.dot(row(0).truncate()), from_lamp.dot(row(1).truncate()));
        let [x, y] = in_atlas([clip.x, clip.y, along], place);
        let texel = Vec2::new((x + 1.0) * 0.5 * size.0 as f32, (1.0 - y) * 0.5 * size.1 as f32);
        let expected = Vec2::new(corner.0 as f32, corner.1 as f32) + square.uv(point) * side as f32;
        assert!(texel.distance(expected) < 2e-2, "{texel} against {expected}");
        assert_eq!(row(4).z, 0.5, "every caster along the light is drawn");
        let stored = from_lamp.y * row(3).w;
        assert!((stored - (0.0 - point.y) / SQUARE_DEPTH_UNITS).abs() < 1e-7, "the height under the anchor, at 0 for an eye 40 up: {stored}");
    }
}
#[test]
fn casts_of_one_draw_sit_together_in_plan_order_over_consecutive_records() {
    let casts: Vec<Cast> = [2, 1, 2, 1, 3].into_iter().zip(0..).map(|(draw, tile_at)| Cast { draw, tile_at, body: 10 + tile_at }).collect();
    let (mut records, mut runs) = (Vec::new(), Vec::new());
    group_casts(&casts, 5, &mut records, &mut runs);
    assert_eq!(records, [[1, 11], [3, 13], [0, 10], [2, 12], [4, 14]]);
    assert_eq!(runs, [Run { draw: 1, tile_at: 0, instances: 0..2 }, Run { draw: 2, tile_at: 0, instances: 2..4 }, Run { draw: 3, tile_at: 0, instances: 4..5 }]);
}

#[test]
fn the_shader_reads_records_of_the_written_sizes() {
    assert_eq!(shader_const(SHADER, "TILE_BYTES"), TILE_RECORD_SIZE as f64);
    assert_eq!(shader_const(SHADER, "BODY_BYTES"), BODY_SIZE as f64);
}

#[test]
fn a_box_shades_the_faces_it_lies_in_front_of_and_its_rectangle_holds_every_point_of_it() {
    let (ahead, half) = (Vec3::new(10.0, -20.0, 200.0), Vec3::new(30.0, 10.0, 40.0));
    let seen = |point: Vec3, face: usize| {
        let [right, up, axis] = FACE_AXES[face].map(Vec3::from);
        (point.dot(axis) > 0.0).then(|| (point.dot(right) / point.dot(axis) * 0.5 + 0.5, -point.dot(up) / point.dot(axis) * 0.5 + 0.5))
    };
    let points = |center: Vec3| (0..125).map(move |at| center + half * (Vec3::new((at % 5) as f32, (at / 5 % 5) as f32, (at / 25) as f32) * 0.5 - 1.0));
    let [u0, v0, u1, v1] = box_rect(ahead, half, 4).unwrap();
    assert!(u1 - u0 < 0.25 && v1 - v0 < 0.1, "tight around a small far box: {u0} {v0} {u1} {v1}");
    assert_eq!(box_rect(ahead, half, 5), None);
    for center in [ahead, Vec3::new(25.0, 5.0, 30.0), Vec3::new(-100.0, 60.0, -20.0), Vec3::ZERO] {
        for face in 0..6 {
            let rect = box_rect(center, half, face);
            for (u, v) in points(center).filter_map(|point| seen(point, face)).filter(|&(u, v)| u > 0.0 && u < 1.0 && v > 0.0 && v < 1.0) {
                let [u0, v0, u1, v1] = rect.expect("a face that sees a point of the box has a rectangle");
                assert!(u0 <= u + 1e-5 && u <= u1 + 1e-5 && v0 <= v + 1e-5 && v <= v1 + 1e-5, "{center} face {face}: {u} {v} outside {u0} {v0} {u1} {v1}");
            }
        }
    }
    assert_eq!(box_rect(Vec3::new(0.0, 0.0, 10.0), half, 4), Some([0.0, 0.0, 1.0, 1.0]));
}
