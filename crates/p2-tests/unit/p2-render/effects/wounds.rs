use super::*;
use p2_host::settings::{MODERN_DECAL_AGING, MODERN_LIQUIDS};
use crate::gpu::shaders::shader_const;

#[test]
fn an_abandoned_decal_fades_in_the_last_second_of_its_new_life_or_never() {
    let mut age = DecalAge { tag: 0, life: 3.0, age: 2.5, blood: false };
    age.end_in(10.0);
    assert_eq!((fade(age.life, age.age), fade(age.life, age.age + 9.5)), (0.0, 0.5));
    age.end_in(0.0);
    assert_eq!(fade(age.life, age.age + 100.0), 0.0);
}

#[test]
fn the_shader_reads_a_wounds_tag_as_it_is_written() {
    let shader = crate::gpu::shaders::DECAL_SHADERS;
    let bits = |name| shader_const(shader, name) as u32;
    assert_eq!(bits("DRY_SHIFT"), DRY_SHIFT);
    assert_eq!(bits("FADE_SHIFT"), FADE_SHIFT);
    assert_eq!(bits("PROJECTOR") | bits("TARGET_ACTOR") | bits("WOUND"), WOUND_TAG);
}

#[test]
fn a_body_stands_its_wounds_as_blood_and_skips_the_paste() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/actor_light.wesl"));
    assert!(shader.contains("splat_pool(pbr_input, decals, normal, actor_target(in.instance_index))"));
    assert!(shader.contains("actor_target(in.instance_index), pooled, allows_relief("));
}

#[test]
fn blood_dries_from_wet_and_levels_off() {
    assert_eq!(dryness(0.0), 0.0);
    assert!(dryness(1.0) < dryness(2.0) && dryness(2.0) < dryness(8.0));
    assert!(dryness(5.0 * DRYING_SECONDS) > 0.99 && dryness(5.0 * DRYING_SECONDS) <= 1.0);
}

#[test]
fn a_wound_projects_along_the_shot_to_the_joint_and_moves_with_it() {
    let joints = [Mat4::IDENTITY, Mat4::from_translation(Vec3::new(0.0, 50.0, 0.0)), Mat4::from_translation(Vec3::new(30.0, 40.0, 0.0))];
    let hit = Vec3::new(28.0, 42.0, 5.0);
    let (index, local) = wound_frame(&joints, hit, Vec3::NEG_Z, 9.0, 0.0).unwrap();
    assert_eq!(index, 2);
    let placed = joints[2] * local;
    assert!(placed.transform_point3(Vec3::new(0.0, 0.0, 0.5)).distance(hit + Vec3::Z * BACK_REACH) < 1e-4);
    assert!(placed.transform_point3(Vec3::new(0.0, 0.0, -0.5)).distance(Vec3::new(28.0, 42.0, 0.0)) < 1e-4);
    assert!((placed.x_axis.length() - 9.0).abs() < 1e-4 && (placed.y_axis.length() - 9.0).abs() < 1e-4);
    let turned = Mat4::from_rotation_translation(bevy::math::Quat::from_rotation_y(1.0), Vec3::new(30.0, 40.0, 10.0));
    let moved = (turned * local).transform_point3(Vec3::new(0.0, 0.0, 0.5));
    assert!(moved.distance(turned.transform_point3(Vec3::new(-2.0, 2.0, 7.0))) < 1e-4);
    assert!(wound_frame(&joints, Vec3::new(500.0, 0.0, 0.0), Vec3::NEG_Z, 9.0, 0.0).is_none());
    assert!(wound_frame(&[], hit, Vec3::NEG_Z, 9.0, 0.0).is_none());
}

#[test]
fn a_roll_turns_the_splash_and_keeps_its_size() {
    let (_, flat) = wound_frame(&[Mat4::IDENTITY], Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 9.0, 0.0).unwrap();
    let (_, turned) = wound_frame(&[Mat4::IDENTITY], Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 9.0, std::f32::consts::FRAC_PI_2).unwrap();
    assert!((turned.x_axis.length() - 9.0).abs() < 1e-4 && (turned.y_axis.length() - 9.0).abs() < 1e-4);
    assert!(turned.x_axis.truncate().normalize().abs_diff_eq(flat.y_axis.truncate().normalize(), 1e-4));
    assert!(turned.w_axis.abs_diff_eq(flat.w_axis, 1e-4));
}

#[test]
fn the_oldest_wound_gives_way() {
    let mut ages: Vec<f32> = Vec::new();
    for age in [3.0, 9.0, 1.0, 4.0, 2.0, 8.0, 5.0, 6.0] {
        assert_eq!(add_oldest_out(&mut ages, age, |&age| age), None);
    }
    assert_eq!(add_oldest_out(&mut ages, 0.0, |&age| age), Some(9.0));
    assert_eq!(ages.len(), WOUNDS_PER_BODY);
    assert_eq!(ages[1], 0.0);
}

#[test]
fn a_wound_takes_the_splats_blend_and_dries() {
    let blend = 1 << 21 | 10 << 22 | 1 << 8 | 2;
    let splat = 1 << 31 | 1 << 30 | 1 << 16 | 0x80 | blend;
    assert_eq!(wound_tag(splat, 0.0), WOUND_TAG | blend);
    assert_eq!(wound_tag(splat, 5.0 * DRYING_SECONDS), WOUND_TAG | blend | 15 << DRY_SHIFT);
    assert_eq!((WOUND_TAG | SPLAT_BLEND) & (0xf << DRY_SHIFT | 0x80 | 0x1f << 10), 0);
}

#[test]
fn blood_is_named_in_the_texture_path() {
    assert!(is_blood("P2Blood.Splats.BloodSplat1"));
    assert!(is_blood("nathans.Inventory.bloodsplat"));
    assert!(!is_blood("Effects.Scorch.BulletHole"));
    assert!(!is_blood("Fluids.PeeSplat"));
}

#[test]
fn with_liquids_on_blood_decals_and_wounds_are_marked_and_nothing_else() {
    fn liquids(level: &'static str) -> Settings {
        Settings::read(move |query: &str| match query {
            p2_host::settings::MODERN_GRAPHICS => "1".to_owned(),
            MODERN_LIQUIDS => level.to_owned(),
            _ => String::new(),
        })
    }
    let mut app = App::new();
    app.insert_resource(liquids("10")).init_resource::<Assets<Image>>().add_systems(PostUpdate, mark_blood_decals);
    let blood = app.world_mut().spawn((ClusteredDecal::default(), DecalAge::new(3, 0.0, "nathans.Skins.bloodsplatblend1"))).id();
    let hole = app.world_mut().spawn((ClusteredDecal::default(), DecalAge::new(3, 0.0, "Effects.Scorch.BulletHole"))).id();
    let wound = app.world_mut().spawn(ClusteredDecal { tag: WOUND_TAG, ..ClusteredDecal::default() }).id();
    let pool = app.world_mut().spawn(ClusteredDecal { tag: WOUND_TAG, metallic_roughness_texture: Some(Handle::default()), ..ClusteredDecal::default() }).id();
    let marked = |app: &App, entity: Entity| app.world().get::<ClusteredDecal>(entity).is_some_and(|decal| decal.normal_map_texture.is_some());
    app.update();
    assert!(marked(&app, blood) && marked(&app, wound) && !marked(&app, hole) && !marked(&app, pool));
    app.insert_resource(liquids("0"));
    app.update();
    assert!(!marked(&app, blood) && !marked(&app, wound));
}

#[test]
fn a_frames_game_step_ages_a_decals_tag() {
    let mut app = App::new();
    let on = |query: &str| if [p2_host::settings::MODERN_GRAPHICS, MODERN_DECAL_AGING].contains(&query) { "1".to_owned() } else { String::new() };
    app.insert_resource(Settings::read(on)).insert_resource(FrameFacts { game_step: 4.5, ..FrameFacts::default() }).add_systems(PostUpdate, age_decals.run_if(modern_on(ModernLevel::DecalAging)));
    let decal = app.world_mut().spawn((ClusteredDecal::default(), DecalAge::new(3, 5.0, "Effects.Scorch.BulletHole"))).id();
    app.update();
    assert_ne!(aged_tag(3, 5.0, 4.5, None), 3);
    assert_eq!(app.world().get::<ClusteredDecal>(decal).map(|decal| decal.tag), Some(aged_tag(3, 5.0, 4.5, None)));
}

#[test]
fn fades_over_the_last_second_only() {
    assert_eq!(fade(10.0, 0.0), 0.0);
    assert_eq!(fade(10.0, 9.0), 0.0);
    assert!((fade(10.0, 9.5) - 0.5).abs() < 1e-5);
    assert_eq!(fade(10.0, 10.0), 1.0);
    assert_eq!(fade(10.0, 12.0), 1.0);
    assert_eq!(fade(0.0, 100.0), 0.0);
    assert!((fade(0.5, 0.0) - 0.5).abs() < 1e-5);
}

#[test]
fn aging_keeps_the_projector_bits_and_a_fresh_decal_its_tag() {
    let used: u32 = 0xffff_0000 | 0x8000 | 0x300 | 0x87;
    assert_eq!((0x1f << FADE_SHIFT | 0xf << DRY_SHIFT) & used, 0);
    let tag = 0x8001_0102;
    assert_eq!(aged_tag(tag, 5.0, 0.0, Some(0.0)), tag);
    let ending = aged_tag(tag, 5.0, 5.0, Some(5.0));
    assert_eq!(ending & used, tag);
    assert_eq!(ending >> FADE_SHIFT & 0x1f, 31);
    assert_eq!(aged_tag(1, 0.0, 30.0, None), 1);
}
