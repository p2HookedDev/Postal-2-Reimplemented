use super::*;
use super::restyle::{surface_alpha_mode, surface_two_sided};
use super::fog::{blend_clear, blend_fog};
use super::zone_culling::{CastsUnseen, attachments_with_their_base, forced_shown, move_draws, sun_reaches, walk_view};
use bevy::math::EulerRot;
use p2_assets::{Blending, RenderState};
use bevy::mesh::Mesh;
use crate::world::scene::MaterialImages;
use crate::world::scene::ModelView;
use crate::world::level_collision::StaticCollision;

fn drawn_as(state: RenderState) -> SectionView {
    SectionView::textured(Handle::default(), Some(MaterialImages { state, ..MaterialImages::default() }))
}

#[test]
fn section_mips_and_skin_flags_survive_classic_and_modern_material_binding() {
    use crate::modern::{ModernBound, ModernFlags, MODERN_FLAGS};
    use crate::post::debug_view::DebugView;
    use crate::world::level::TintedSkin;
    use bevy::ecs::system::SystemState;
    use p2_assets::{Mip, Texture, TextureFormat};
    use p2_host::settings::{MODERN_GRAPHICS, Settings};

    let texture = Texture {
        format: TextureFormat::P8,
        palette: None,
        mips: vec![Mip { width: 4, height: 2, data: vec![0, 1, 0, 1, 0, 1, 0, 1] }, Mip { width: 2, height: 1, data: vec![1, 0] }],
        masked: true,
        clamp: [false; 2],
        lod_set: 0,
        min_lod: 0,
        animation: None,
    };
    let palette = [[255; 4], [40, 80, 120, 255]];
    let decoded = p2_bevy_assets::texture_image(&texture, Some(&palette), p2_bevy_assets::TextureDecode::Keep).unwrap();
    assert_eq!(decoded.texture_descriptor.mip_level_count, 2);
    assert_eq!(&decoded.data.as_ref().unwrap()[..8], &[0, 0, 0, 0, 40, 80, 120, 255]);
    let mut app = view_app();
    crate::modern::add_modern_flags(&mut app);
    app.update();
    let image = app.world_mut().resource_mut::<Assets<Image>>().add(decoded);
    let mut state = SystemState::<SectionMaterials>::new(app.world_mut());
    let mut modes = Vec::new();
    for settings in [Settings::default(), Settings::read(|key| if key == MODERN_GRAPHICS { "True".into() } else { String::new() })] {
        let flags = ModernFlags::of(&settings, DebugView::Off);
        modes.push(flags.bits);
        app.insert_resource(flags);
        let mut cache = FxHashMap::default();
        let mut drawn = Vec::new();
        for (blend, two_sided, alpha) in [(false, false, AlphaMode::Mask(0.5)), (false, true, AlphaMode::Mask(0.5)), (true, true, AlphaMode::Blend)] {
            let mut images = MaterialImages { image: image.clone(), state: RenderState { blending: Some(Blending::Masked), ..Default::default() }, ..Default::default() };
            let skin = TintedSkin { material: "Paint.Panel".into(), color: [128, 255, 255, 255], two_sided, alpha_blend: blend };
            skin.apply(&mut images);
            let section = SectionView { no_scene_lights: true, ..SectionView::textured(Handle::default(), Some(images)) };
            let mut stores = state.get_mut(app.world_mut()).unwrap();
            let SectionMaterial::MeshLit(handle) = scene_section_material(&section, Vec3::ZERO, None, &mut stores, &mut cache) else { panic!() };
            drawn.push((handle, two_sided, alpha));
        }
        assert_eq!(cache.len(), 3);
        let missing = SectionView::textured(Handle::default(), None);
        let SectionMaterial::Standard(grey) = scene_section_material(&missing, Vec3::ZERO, None, &mut state.get_mut(app.world_mut()).unwrap(), &mut cache) else { panic!() };
        assert_eq!(grey, app.world().resource::<MissingTextureMaterial>().0);
        app.update();
        let materials = app.world().resource::<Assets<MeshLitMaterial>>();
        for (handle, two_sided, alpha) in drawn {
            let material = materials.get(&handle).unwrap();
            assert_eq!(material.extension.modern_binding(), (&MODERN_FLAGS, flags.key));
            assert_eq!(material.base.base_color_texture.as_ref(), Some(&image));
            assert_eq!(material.base.alpha_mode, alpha);
            assert_eq!(material.base.double_sided, two_sided);
            assert_eq!(material.base.cull_mode.is_none(), two_sided);
        }
    }
    assert_ne!(modes[0], modes[1]);
}

#[test]
fn switched_material_takes_scrolling_blending_and_sides() {
    let mut world = bevy::ecs::world::World::new();
    let image: Handle<Image> = Handle::default();
    let mut store = Assets::<StandardMaterial>::default();
    let material = store.add(StandardMaterial { base_color_texture: Some(image.clone()), ..Default::default() });
    world.insert_resource(store);
    world.init_resource::<AnimatedMaterials>();
    let still = RenderState::default();
    let panned = RenderState {
        blending: Some(Blending::Additive),
        two_sided: true,
        uv: vec![UvModifier::Panner { direction: [1.0, 0.0], rate: 1.0 }],
        ..Default::default()
    };
    let switch = |world: &mut bevy::ecs::world::World, was: &RenderState, now: &RenderState| {
        let look = SwitchedLook { was: drawn_as(was.clone()), now: drawn_as(now.clone()) };
        restyle_switched(world, &HashMap::from([(image.id(), look)]));
    };

    switch(&mut world, &still, &panned);
    let drawn = world.resource::<Assets<StandardMaterial>>().get(&material).cloned().unwrap();
    assert_eq!(drawn.alpha_mode, AlphaMode::Add);
    assert!(drawn.double_sided);
    assert_eq!(drawn.cull_mode, None);
    assert_eq!(world.resource::<AnimatedMaterials>().watched.len(), 1);

    switch(&mut world, &panned, &panned);
    assert_eq!(world.resource::<AnimatedMaterials>().watched.len(), 1);
    switch(&mut world, &panned, &still);
    let drawn = world.resource::<Assets<StandardMaterial>>().get(&material).cloned().unwrap();
    assert_eq!(drawn.alpha_mode, AlphaMode::Opaque);
    assert_eq!(drawn.cull_mode, Some(Face::Back));
    assert_eq!(drawn.uv_transform, Affine2::IDENTITY);
    assert!(world.resource::<AnimatedMaterials>().watched.is_empty());
}

#[test]
fn a_surfaces_own_flags_outlast_a_switch() {
    assert_eq!(surface_alpha_mode(AlphaMode::Add, AlphaMode::Opaque, AlphaMode::Blend), AlphaMode::Add);
    assert!(surface_two_sided(true, false, false));
    assert_eq!(surface_alpha_mode(AlphaMode::Opaque, AlphaMode::Opaque, AlphaMode::Add), AlphaMode::Add);
    assert_eq!(surface_alpha_mode(AlphaMode::Premultiplied, AlphaMode::Blend, AlphaMode::Opaque), AlphaMode::Opaque);
    assert!(!surface_two_sided(true, true, false));
    assert!(surface_two_sided(false, false, true));
}

#[test]
fn sun_reaches_by_the_box_nearest_point() {
    let zone = ZoneCulled { zones: vec![1], min: [100.0, -10.0, -10.0], max: [120.0, 10.0, 10.0], only_from: None };
    assert!(sun_reaches([0.0; 3], 100.0, &zone));
    assert!(!sun_reaches([0.0; 3], 99.0, &zone));
    assert!(sun_reaches([110.0, 0.0, 0.0], 0.0, &zone));
}

#[test]
fn fog_snaps_at_full_step_and_blends_in_steps() {
    let red = (LinearRgba::new(1.0, 0.0, 0.0, 1.0), 100.0, 900.0);
    let blue = (LinearRgba::new(0.0, 0.0, 1.0, 1.0), 300.0, 2000.0);
    let none = (LinearRgba::NONE, 0.0, 100.0);
    assert_eq!(blend_fog(red, Some(blue), 1.0), blue);
    assert_eq!(blend_fog(red, None, 1.0), (LinearRgba::NONE, 100.0, 900.0));
    assert_eq!(blend_fog(none, Some(red), 1.0), red);
    let (color, start, end) = blend_fog(red, Some(blue), 0.5);
    assert_eq!((color.red, color.blue, start, end), (0.5, 0.5, 200.0, 1450.0));
    let (color, start, end) = blend_fog(none, Some(red), 0.25);
    assert_eq!((color.red, color.alpha, start, end), (1.0, 0.25, 100.0, 900.0));
    let (color, start, _) = blend_fog(red, None, 0.25);
    assert_eq!((color.red, color.alpha, start), (1.0, 0.75, 100.0));
    let mut shown = red;
    for _ in 0..100 {
        shown = blend_fog(shown, None, 0.2);
    }
    assert_eq!(shown.0, LinearRgba::NONE);
}

#[test]
fn view_rotation_matches_yaw_pitch_and_rolls_about_the_view() {
    let unit = std::f32::consts::TAU / 65536.0;
    for [pitch, yaw] in [[0, 0], [0, 16384], [3000, -12000], [-8000, 40000], [62000, 5000]] {
        let rig = Quat::from_euler(EulerRot::YXZ, -(yaw as f32) * unit - std::f32::consts::FRAC_PI_2, (pitch as i16) as f32 * unit, 0.0);
        let view = view_rotation([pitch, yaw, 0].into());
        assert!(rig.dot(view).abs() > 0.9999, "pitch {pitch} yaw {yaw}: {rig} vs {view}");
    }
    let (level, rolled) = (view_rotation([2000, 9000, 0].into()), view_rotation([2000, 9000, 8192].into()));
    assert!((level * -Vec3::Z).distance(rolled * -Vec3::Z) < 1e-4, "roll keeps the view direction");
    assert!((level * Vec3::Y).dot(rolled * Vec3::Y) < 0.75, "roll tilts up");
}

#[test]
fn the_walk_keeps_a_portal_nearer_than_the_near_plane() {
    let origin = Vec3::new(100.0, 200.0, 300.0);
    let transform = Transform::from_translation(origin);
    let projection = Projection::Perspective(PerspectiveProjection { near: NEAR_CLIPPING_PLANE, far: 500_000.0, ..Default::default() });
    let view = walk_view(&transform, &projection, origin);
    assert_eq!(view.len(), 5);
    let ahead = to_bevy(Vec3::new(0.0, 0.0, -1.0));
    assert!(view.iter().all(|plane| plane.normal.dot(ahead.into()) >= plane.d));
}

#[test]
fn a_forced_zone_tag_shows_only_from_its_zones() {
    assert!(forced_shown(None, Some(3)));
    assert!(forced_shown(Some(&[1, 3]), Some(3)));
    assert!(!forced_shown(Some(&[1, 3]), Some(2)));
    assert!(!forced_shown(Some(&[]), Some(0)));
    assert!(forced_shown(Some(&[1]), None));
}

fn drawn_layers(app: &App, entity: Entity) -> Vec<usize> {
    app.world().get::<RenderLayers>(entity).cloned().unwrap_or_default().iter().collect()
}

#[test]
fn a_moving_actor_is_in_the_zones_where_it_is() {
    let mut app = App::new();
    let collision = StaticCollision {
        model: two_zone_model(),
        terrains: Vec::new(),
        meshes: Vec::new(),
        mesh_set: p2_collision::MeshSet::default(),
        solid_meshes: Vec::new(),
        solid_set: p2_collision::MeshSet::default(),
        lamp_casters: Vec::new(),
        lamp_masked: Vec::new(),
        fixtures: Vec::new(),
    };
    app.insert_resource(LevelCollision(Some(Arc::new(collision))));
    app.insert_resource(ShownScene { sky_zone: Some(2), ..Default::default() });
    app.add_systems(Update, (follower_zones, layers_by_zone).chain());
    let follow = FollowActor { actor: ObjectId::from_index(1), scale: [1.0; 3].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let root = app.world_mut().spawn(ActorModel(follow.actor)).id();
    let aabb = Aabb::from_min_max(Vec3::splat(-10.0), Vec3::splat(10.0));
    let section = app.world_mut().spawn((follow, Transform::from_xyz(0.0, 50.0, 0.0), aabb, Mesh3d::default(), ChildOf(root))).id();
    let zones = |app: &App| app.world().get::<ZoneCulled>(root).map(|zone| zone.zones.clone());
    let layers = |app: &App| (drawn_layers(app, section), app.world().get::<sky_copies::InSky>(section).is_some());
    app.update();
    assert_eq!(zones(&app), Some(vec![2]));
    assert_eq!(layers(&app), (Vec::new(), true), "only in the sky zone: only its sky copy draws");
    for (y, expected, drawn) in [(5.0, vec![1, 2], (vec![0], true)), (-50.0, vec![1], (vec![0], false))] {
        if let Some(mut transform) = app.world_mut().get_mut::<Transform>(section) {
            transform.translation.y = y;
        }
        app.update();
        assert_eq!(zones(&app), Some(expected));
        assert_eq!(layers(&app), drawn);
    }
}

#[test]
fn an_unseen_caster_leaves_the_view_with_its_children_and_comes_back() {
    let mut app = App::new();
    app.insert_resource(ShownScene::default());
    app.add_systems(Update, layers_by_zone);
    let zone = ZoneCulled { zones: vec![1], min: [0.0; 3], max: [0.0; 3], only_from: None };
    let root = app.world_mut().spawn((zone, LayeredByZone)).id();
    let caster = app.world_mut().spawn((ChildOf(root), RenderLayers::layer(0).with(CASTER_LAYER))).id();
    let plain = app.world_mut().spawn((ChildOf(root), Mesh3d::default())).id();
    let overlay = app.world_mut().spawn((ChildOf(root), RenderLayers::layer(4))).id();
    let layers = |app: &App, entity| app.world().get::<RenderLayers>(entity).cloned().unwrap_or_default();
    move_draws(app.world_mut(), root, 0, UNSEEN_LAYER);
    assert_eq!(layers(&app, caster), RenderLayers::layer(UNSEEN_LAYER).with(CASTER_LAYER));
    assert_eq!(layers(&app, plain), RenderLayers::layer(UNSEEN_LAYER));
    assert_eq!(layers(&app, overlay), RenderLayers::layer(4));
    app.world_mut().entity_mut(root).insert(CastsUnseen);
    let later = app.world_mut().spawn((ChildOf(root), Mesh3d::default())).id();
    app.update();
    assert_eq!(layers(&app, caster), RenderLayers::layer(UNSEEN_LAYER).with(CASTER_LAYER), "its zones changing leaves it unseen");
    assert_eq!(layers(&app, later), RenderLayers::layer(UNSEEN_LAYER), "a draw that joins an unseen actor is unseen");
    move_draws(app.world_mut(), root, UNSEEN_LAYER, 0);
    assert_eq!(layers(&app, caster), RenderLayers::layer(0).with(CASTER_LAYER));
    assert_eq!(layers(&app, plain), RenderLayers::layer(0));
    assert_eq!(layers(&app, later), RenderLayers::layer(0));
}

#[test]
fn an_attachment_leaves_the_view_with_the_model_it_is_on() {
    let mut app = App::new();
    app.add_systems(Update, attachments_with_their_base);
    let id = ObjectId::from_index;
    let one = Vector::new(1.0, 1.0, 1.0);
    let none = Vector::ZERO;
    let turn = Rotator::ZERO;
    let follow = FollowActor { actor: id(1), scale: one, pre_pivot: none, skeletal: None };
    let on = |actor, base| FollowBone {
        actor,
        base,
        bone: 0,
        body: bevy::math::Mat4::IDENTITY,
        base_follow: follow,
        relative_location: none,
        relative_rotation: turn,
        scale: one,
        pre_pivot: none,
        mesh_scale: one,
        origin: none,
        rot_origin: turn,
    };
    let body = app.world_mut().spawn((ActorModel(id(1)), Visibility::Hidden)).id();
    let head = app.world_mut().spawn(on(id(2), id(1))).id();
    let hat = app.world_mut().spawn((on(id(3), id(2)), RenderLayers::layer(0).with(CASTER_LAYER))).id();
    let loose = app.world_mut().spawn(on(id(5), id(4))).id();
    let layers = |app: &App, entity| app.world().get::<RenderLayers>(entity).cloned().unwrap_or_default();
    app.update();
    assert_eq!(layers(&app, head), RenderLayers::layer(UNSEEN_LAYER));
    assert_eq!(layers(&app, hat), RenderLayers::layer(UNSEEN_LAYER).with(CASTER_LAYER), "a hat is on the head, which is on the body");
    assert_eq!(layers(&app, loose), RenderLayers::layer(0), "on an actor with no model: left in view");
    app.world_mut().entity_mut(body).insert(Visibility::Inherited);
    app.update();
    assert_eq!(layers(&app, head), RenderLayers::layer(0));
    assert_eq!(layers(&app, hat), RenderLayers::layer(0).with(CASTER_LAYER));
    app.world_mut().entity_mut(body).insert(CastsUnseen);
    app.update();
    assert_eq!(layers(&app, head), RenderLayers::layer(UNSEEN_LAYER), "the body only casts: so does the head");
    app.world_mut().entity_mut(head).insert(ActorModel(id(2)));
    app.world_mut().entity_mut(hat).insert(on(id(3), id(2)));
    app.update();
    let base = |app: &App, entity| app.world().get::<BaseModel>(entity).and_then(|base| base.0);
    assert_eq!((base(&app, head), base(&app, hat)), (Some(body), Some(body)), "a head that is a model of its own: its hat still goes with the body");
}

#[test]
fn draws_under_a_zone_layered_root_follow_its_zones_also_when_they_join_later() {
    let mut app = App::new();
    app.insert_resource(ShownScene { sky_zone: Some(2), ..Default::default() });
    app.add_systems(Update, layers_by_zone);
    let zone = ZoneCulled { zones: vec![2], min: [0.0; 3], max: [0.0; 3], only_from: None };
    let root = app.world_mut().spawn((zone, LayeredByZone)).id();
    let middle = app.world_mut().spawn(ChildOf(root)).id();
    let first = app.world_mut().spawn((ChildOf(middle), Mesh3d::default())).id();
    app.update();
    let later = app.world_mut().spawn((ChildOf(middle), Mesh3d::default())).id();
    let overlay = app.world_mut().spawn((ChildOf(middle), RenderLayers::layer(7))).id();
    app.update();
    let in_sky = |app: &App, entity| (drawn_layers(app, entity), app.world().get::<sky_copies::InSky>(entity).is_some());
    assert_eq!(in_sky(&app, first), (Vec::new(), true));
    assert_eq!(in_sky(&app, later), (Vec::new(), true));
    assert_eq!(in_sky(&app, overlay), (vec![7], false), "an overlay draw is left alone");
    assert!(app.world().get::<RenderLayers>(middle).is_none(), "what is no mesh, such as a joint, is no draw");
}

#[test]
fn a_shown_scene_is_spawned_and_a_clear_removes_it() {
    let mut app = view_app();
    let model = ModelView {
        sections: vec![SectionView::textured(Handle::default(), None)],
        instances: vec![Transform::default(), Transform::from_xyz(1.0, 0.0, 0.0)],
        zone: None,
        casts: false,
    };
    let scene = Scene {
        models: vec![model],
        center: Vec3::ZERO,
        sky: None,
        start: None,
        collision: None,
        fogs: Vec::new(),
        actors: Vec::new(),
        attachments: Vec::new(),
        lighting: None,
        light_bakes: None,
        antiportals: Vec::new(),
        light_maps: Vec::new(),
        shadow_surfaces: Default::default(),
        child_scenes: Vec::new(),
    };
    let counts = |app: &mut App| {
        let world = app.world_mut();
        (world.query::<&MapModel>().iter(world).count(), world.query::<&Mesh3d>().iter(world).count())
    };
    app.update();
    assert_eq!(counts(&mut app), (0, 0));
    app.world_mut().write_message(SceneChange::Clear);
    app.world_mut().write_message(SceneChange::Show(Box::new(scene)));
    app.update();
    assert_eq!(counts(&mut app), (3, 2), "the static, attachments and sky roots, one draw an instance");
    app.world_mut().write_message(SceneChange::Clear);
    app.update();
    assert_eq!(counts(&mut app), (0, 0));
}

pub(crate) fn view_app() -> App {
    use bevy::app::PluginGroup;
    use bevy::asset::AssetApp;
    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, bevy::asset::AssetPlugin::default(), bevy::transform::TransformPlugin))
        .add_plugins(crate::P2RenderPlugins.build().disable::<crate::post::gamma::GammaPlugin>().disable::<crate::modern::ModernGraphicsPlugin>().disable::<crate::effects::wounds::WoundsPlugin>())
        .init_asset::<Mesh>()
        .init_asset::<Image>()
        .init_asset::<StandardMaterial>();
    app
}

#[test]
fn the_main_view_and_an_overlay_camera_take_their_fov_in_the_frame_it_is_written() {
    let mut app = view_app();
    app.add_systems(Update, (|mut facts: ResMut<FrameFacts>| facts.fov = 45.0).before(MainViewSystems::Camera));
    app.add_systems(PostUpdate, (|mut hud: ResMut<HudView>| hud.overlays = vec![p2_handoff::SlotPlan { fov: 30.0, clear_z: true }]).before(SceneViewSystems::Overlays));
    app.world_mut().resource_mut::<MainView>().viewport = Some((UVec2::ZERO, UVec2::new(800, 600)));
    let fovs = |app: &mut App| {
        let world = app.world_mut();
        let fov = |projection: &Projection| match projection {
            Projection::Perspective(perspective) => perspective.fov,
            _ => 0.0,
        };
        let main = world.query_filtered::<&Projection, With<crate::world::world_pass::WorldCamera>>().iter(world).next().map(fov);
        let overlay = world.query::<(&Projection, &OverlayCamera)>().iter(world).find(|(_, camera)| **camera == OverlayCamera::Slot(0)).map(|(projection, _)| fov(projection));
        (main, overlay)
    };
    let vertical = |degrees: f32| Some(crate::world::modern_view::vertical_fov(degrees, 800.0 / 600.0));
    app.update();
    assert_eq!(fovs(&mut app), (vertical(45.0), vertical(30.0)));
}

#[test]
fn the_sun_measures_fade_in_ranges_from_the_main_view() {
    use bevy::camera::ShadowLodOrigin;
    let mut app = view_app();
    app.update();
    let world = app.world_mut();
    let origins: Vec<bool> = world.query_filtered::<Has<crate::world::world_pass::WorldCamera>, With<ShadowLodOrigin>>().iter(world).collect();
    assert_eq!(origins, [true]);
}

#[test]
fn fog_written_before_the_camera_is_placed_starts_to_show_in_that_frame() {
    use crate::world::scene::{ZoneFog, ZoneFogs};
    let zones = vec![None, Some(ZoneFog { color: [1, 2, 3], start: 10.0, end: 20.0, clear: false })];
    let volume = ZoneFog { color: [200, 0, 0], start: 30.0, end: 40.0, clear: false };
    let mut app = view_app();
    let written = zones.clone();
    app.add_systems(Update, (move |mut facts: ResMut<FrameFacts>, mut fogs: bevy::ecs::message::MessageWriter<ZoneFogs>| {
        facts.volume_fog = Some(volume);
        fogs.write(ZoneFogs(written.clone()));
    })
    .before(MainViewSystems::Camera));
    app.update();
    assert_eq!(app.world().resource::<ShownScene>().fogs, zones);
    let world = app.world_mut();
    let shown = world.query::<&DistanceFog>().iter(world).next().map(|fog| match fog.falloff {
        FogFalloff::Linear { start, end } => (fog.color.to_linear().with_alpha(1.0), start, end),
        _ => (LinearRgba::NONE, 0.0, 0.0),
    });
    assert_eq!(shown, Some((Color::srgb_u8(200, 0, 0).to_linear(), 30.0, 40.0)), "fog from none starts at its colour and distances");
}

#[test]
fn spawned_sections_of_one_look_share_a_material_until_the_map_is_left() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<Assets<StandardMaterial>>();
    world.init_resource::<Assets<MeshLitMaterial>>();
    world.init_resource::<ActorMaterialCache>();
    world.init_resource::<AnimatedMaterials>();
    let mut state = bevy::ecs::system::SystemState::<ActorMaterials>::new(&mut world);
    let mut materials = state.get_mut(&mut world).expect("the material stores");
    let section = SectionView::textured(Handle::default(), None);
    let first = materials.material(ActorLook::Spawned, &section);
    assert!(first == materials.material(ActorLook::Spawned, &section));
    assert!(first != materials.material(ActorLook::Follower, &section));
    assert!(first != materials.material(ActorLook::Canvas, &section));
    materials.forget_spawned();
    assert!(first != materials.material(ActorLook::Spawned, &section));
}

#[test]
fn a_draws_layers_follow_its_overlay_slot() {
    let mut world = bevy::ecs::world::World::new();
    let draw = world.spawn(OverlaySlot(Some(2))).id();
    for slot in [2, 4, 47, 48, 80, 175, 3] {
        world.entity_mut(draw).insert(OverlaySlot(Some(slot)));
        let layers = world.get::<RenderLayers>(draw).unwrap();
        assert_eq!(layers.iter().collect::<Vec<_>>(), [FIRST_OVERLAY_LAYER + slot]);
        assert_eq!(crate::hud::overlay_route::slot_of_layers(layers), Some(slot));
    }
    world.entity_mut(draw).insert(OverlaySlot(None));
    assert_eq!(world.get::<RenderLayers>(draw), Some(&RenderLayers::default()));
    let attached = world.spawn(RenderLayers::layer(CASTER_LAYER)).id();
    world.entity_mut(attached).insert(OverlaySlot(Some(0)));
    assert_eq!(world.get::<RenderLayers>(attached), Some(&RenderLayers::layer(FIRST_OVERLAY_LAYER)));
}

#[test]
fn a_camera_spawned_after_the_setting_takes_its_sample_count() {
    let mut world = bevy::ecs::world::World::new();
    world.insert_resource(Settings::default());
    let early = world.spawn((Camera::default(), Msaa::Sample4)).id();
    world.run_system_cached(follow_msaa).expect("runs");
    let wanted = Msaa::from_samples(world.resource::<Settings>().msaa_samples());
    assert_eq!(world.get::<Msaa>(early), Some(&wanted));
    world.run_system_cached(follow_msaa).expect("runs");
    let late = world.spawn((Camera::default(), Msaa::Sample4)).id();
    world.run_system_cached(follow_msaa).expect("runs");
    assert_eq!(world.get::<Msaa>(late), Some(&wanted), "a later camera draws into the same image as the rest");
}

#[test]
fn the_fog_clear_fades_in_from_black_and_back_out_to_the_default_clear() {
    let fog = LinearRgba::rgb(0.5, 0.25, 0.0);
    let halfway = blend_clear(None, Some(fog), 0.5);
    assert_eq!(halfway, Some(LinearRgba::rgb(0.25, 0.125, 0.0)));
    assert_eq!(blend_clear(halfway, Some(fog), 1.0), Some(fog));
    assert_eq!(blend_clear(Some(fog), None, 1.0), None);
    assert!(blend_clear(Some(fog), None, 0.5).is_some());
}

#[test]
fn an_idle_camera_keeps_no_clusters_and_takes_its_own_back_when_it_draws_again() {
    use bevy::ecs::system::RunSystemOnce;
    let mut world = bevy::ecs::world::World::new();
    let camera = world.spawn((Camera { is_active: false, ..Default::default() }, world_clusters())).id();
    let rest = |world: &mut bevy::ecs::world::World| world.run_system_once(rest_idle_clusters).expect("the system runs");
    rest(&mut world);
    assert!(matches!(world.get::<ClusterConfig>(camera), Some(ClusterConfig::None)));
    world.get_mut::<Camera>(camera).expect("a camera").is_active = true;
    rest(&mut world);
    assert!(matches!(world.get::<ClusterConfig>(camera), Some(ClusterConfig::FixedZ { total: 1536, .. })));
    assert!(world.get::<IdleClusters>(camera).is_none());
}
