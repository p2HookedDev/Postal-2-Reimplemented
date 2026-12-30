use super::*;
use super::restyle::{surface_alpha_mode, surface_two_sided};
use super::fog::{blend_clear, blend_fog};
use super::zone_culling::{CastsUnseen, attachments_with_their_base, forced_shown, move_draws, sun_reaches, walk_view};
use bevy::math::EulerRot;
use p2_assets::{Blending, Fade, FadeKind, FadeLayer, RenderState};
use bevy::mesh::Mesh;
use crate::world::scene::MaterialImages;
use crate::world::shader_layers::SkinColor;
use crate::world::scene::ModelView;
use crate::world::level_collision::StaticCollision;

fn drawn_as(state: RenderState) -> SectionView {
    SectionView::textured(Handle::default(), Some(MaterialImages { state, ..MaterialImages::default() }))
}

fn cut(blending: Blending, frame_buffer: p2_assets::FrameBufferBlending) -> RenderState {
    RenderState { blending: Some(blending), final_blend: Some(p2_assets::FinalBlend { blending: frame_buffer, alpha_ref: Some(100) }), two_sided: true, ..Default::default() }
}

fn drawn_base(app: &App, material: MaterialId) -> &StandardMaterial {
    let world = app.world();
    match material {
        MaterialId::Blended(id) => &world.resource::<Assets<BlendedMaterial>>().get(id).unwrap().base,
        MaterialId::MeshLit(id) => &world.resource::<Assets<MeshLitMaterial>>().get(id).unwrap().base,
        MaterialId::ActorLit(id) => &world.resource::<Assets<crate::lighting::actor_light::ActorLitMaterial>>().get(id).unwrap().base,
        _ => panic!("unexpected material"),
    }
}

fn switch_app() -> App {
    let mut app = view_app();
    crate::modern::add_modern_flags(&mut app);
    app.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(125)));
    app.update();
    app
}

fn under_color(app: &App, state: &RenderState, outer: [u8; 4]) -> Color {
    let color = match state.fade {
        Some(fade) => {
            let time = app.world().resource::<Time>().elapsed_secs_f64();
            let current = FadeLayer { outer: Some(outer), ..fade }.color(time);
            assert_ne!(current, FadeLayer { outer: Some(outer), ..fade }.color(0.0));
            Some(current)
        }
        None if state.color_modifier => state.color,
        None => Some(state.color.map_or(outer, |own| std::array::from_fn(|i| p2_math::mul_byte_round(outer[i], own[i])))),
    };
    let [r, g, b, a] = crate::world::scene::linear_tint(color);
    Color::linear_rgba(r, g, b, a)
}

fn switch_states() -> [RenderState; 4] {
    let colored = |color| RenderState { color: Some(color), ..Default::default() };
    let steady = [200, 100, 255, 180];
    let fade = Fade { color1: steady, color2: [15, 235, 0, 20], period: 1.0, phase: 0.0, kind: FadeKind::Linear };
    [
        RenderState { color_modifier: true, switch: Some(1), ..colored([90, 80, 70, 60]) },
        colored([128, 200, 255, 255]),
        RenderState { fade: Some(FadeLayer { fade, outer: None }), ..colored(steady) },
        colored([50, 255, 10, 128]),
    ]
}

fn skinned(section: SectionView) -> SectionView {
    SectionView { no_scene_lights: true, skin: Some(Skin { inverse_bindposes: Handle::default(), bind: Arc::from([]) }), ..section }
}

#[test]
fn a_blended_alpha_test_reaches_bsp_mesh_and_actor_materials() {
    use bevy::ecs::system::SystemState;
    use crate::lighting::actor_light::HardwareLighting;
    use crate::world::scene::SectionSource;
    use p2_assets::FrameBufferBlending;

    let mut app = view_app();
    crate::modern::add_modern_flags(&mut app);
    app.update();
    let mut state = SystemState::<SectionMaterials>::new(app.world_mut());
    let mut cache = FxHashMap::default();
    for (blending, frame_buffer, mode) in [
        (Blending::Alpha, FrameBufferBlending::AlphaBlend, AlphaMode::Blend),
        (Blending::Additive, FrameBufferBlending::Translucent, AlphaMode::Add),
        (Blending::Modulate, FrameBufferBlending::Modulate, AlphaMode::Multiply),
    ] {
        let section = drawn_as(cut(blending, frame_buffer));
        let cutoff = section.layers.params.blend_cutoff;
        assert!(cutoff > 0.0);
        let bsp = SectionView { no_scene_lights: true, fullbright: true, source: SectionSource::LevelBsp, ..section.clone() };
        let mesh = SectionView { no_scene_lights: true, ..section.clone() };
        let fullbright = SectionView { no_scene_lights: true, fullbright: true, ..section.clone() };
        let [bsp, mesh, fullbright] = [bsp, mesh, fullbright].map(|section| scene_section_material(&section, Vec3::ZERO, None, &mut state.get_mut(app.world_mut()).unwrap(), &mut cache));
        let world = app.world();
        let (SectionMaterial::Lightmapped(bsp), SectionMaterial::MeshLit(mesh), SectionMaterial::Blended(fullbright)) = (bsp, mesh, fullbright) else { panic!() };
        let bsp = world.resource::<Assets<LightmappedMaterial>>().get(&bsp).unwrap();
        let mesh = world.resource::<Assets<MeshLitMaterial>>().get(&mesh).unwrap();
        let fullbright = world.resource::<Assets<BlendedMaterial>>().get(&fullbright).unwrap();
        for (base, layers) in [(&bsp.base, bsp.extension.layers), (&mesh.base, mesh.extension.layers), (&fullbright.base, fullbright.extension.layers)] {
            assert_eq!((base.alpha_mode, base.double_sided, layers.blend_cutoff), (mode, true, cutoff));
        }
        assert_eq!(HardwareLighting::new(&section.layers).layers.blend_cutoff, cutoff);
    }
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
        bsp_opaque: Default::default(),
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
        tag: bevy::math::Mat4::IDENTITY,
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

fn placed_scene(models: Vec<ModelView>, center: Vec3) -> Scene {
    Scene {
        models,
        placements: Default::default(),
        center,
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
    }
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
    let scene = placed_scene(vec![model], Vec3::ZERO);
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

#[test]
fn replacing_a_fixed_actor_removes_its_individual_sections_and_sky_copy_only() {
    use crate::world::placements::retire_fixed;
    use crate::world::scene::{SectionSource, Sky};

    let mut app = view_app();
    let [old, neighbour] = [3, 5].map(ObjectId::from_index);
    let model = |actor, x| {
        let section = SectionView { source: SectionSource::Fixed(actor), ..SectionView::textured(Handle::default(), None) };
        ModelView { sections: vec![section.clone(), section], instances: vec![Transform::from_xyz(x, 0.0, 0.0)], zone: None, casts: true }
    };
    let show = |app: &mut App| {
        let mut scene = placed_scene(vec![model(old, 1.0), model(neighbour, 2.0)], Vec3::ZERO);
        scene.sky = Some(Sky { zone: 7, position: Vec3::ZERO, rotation: Quat::IDENTITY, models: vec![model(old, 3.0)] });
        app.world_mut().write_message(SceneChange::Show(Box::new(scene)));
        app.update();
    };
    let columns = |app: &mut App| {
        let world = app.world_mut();
        let mut xs: Vec<_> = world.query_filtered::<&Transform, With<Mesh3d>>().iter(world).map(|t| t.translation.x as i32).collect();
        xs.sort_unstable();
        xs
    };
    show(&mut app);
    assert_eq!(columns(&mut app), [1, 1, 2, 2, 3, 3]);
    retire_fixed(app.world_mut(), [old, old]);
    app.update();
    assert_eq!(columns(&mut app), [2, 2]);
    show(&mut app);
    assert_eq!(columns(&mut app), [1, 1, 2, 2, 3, 3]);
    retire_fixed(app.world_mut(), [neighbour]);
    assert_eq!(columns(&mut app), [1, 1, 3, 3]);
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
    world.init_resource::<Assets<BlendedMaterial>>();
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

#[test]
fn every_actor_look_keeps_a_blended_alpha_test_without_vertex_light() {
    use p2_assets::FrameBufferBlending;

    let mut app = view_app();
    let mut state = bevy::ecs::system::SystemState::<ActorMaterials>::new(app.world_mut());
    for (blending, frame_buffer, mode) in [
        (Blending::Alpha, FrameBufferBlending::AlphaBlend, AlphaMode::Blend),
        (Blending::Additive, FrameBufferBlending::Translucent, AlphaMode::Add),
        (Blending::Modulate, FrameBufferBlending::Modulate, AlphaMode::Multiply),
    ] {
        let section = drawn_as(cut(blending, frame_buffer));
        let plain = drawn_as(RenderState { final_blend: None, ..cut(blending, frame_buffer) });
        let unlit = drawn_as(RenderState { unlit: true, ..cut(blending, frame_buffer) });
        for look in [ActorLook::Spawned, ActorLook::Follower, ActorLook::Canvas, ActorLook::Fluid] {
            for section in [section.clone(), unlit.clone(), skinned(section.clone())] {
                let SectionMaterial::Blended(handle) = state.get_mut(app.world_mut()).unwrap().material(look, &section) else { panic!() };
                let material = app.world().resource::<Assets<BlendedMaterial>>().get(&handle).unwrap();
                assert_eq!((material.base.alpha_mode, material.base.double_sided, material.base.cull_mode), (mode, true, None));
                assert_eq!(material.extension.layers.blend_cutoff, section.layers.params.blend_cutoff);
            }
            let drawn = state.get_mut(app.world_mut()).unwrap().material(look, &plain);
            if frame_buffer == FrameBufferBlending::AlphaBlend {
                assert!(matches!(drawn, SectionMaterial::Standard(_)));
            } else {
                let SectionMaterial::Blended(handle) = drawn else { panic!("missing {frame_buffer:?} on a flat section") };
                let material = app.world().resource::<Assets<BlendedMaterial>>().get(&handle).unwrap();
                assert_eq!(material.extension.pass.blend, Some(frame_buffer));
                assert_eq!(material.extension.layers.blend_cutoff, 0.0);
            }
        }
        let mesh = SectionView { no_scene_lights: true, ..section };
        assert!(matches!(state.get_mut(app.world_mut()).unwrap().material(ActorLook::Spawned, &mesh), SectionMaterial::MeshLit(_)));
    }
}

fn lit_view_app() -> App {
    use crate::lighting::actor_light::LightEnvironment;
    let mut app = view_app();
    let environment = LightEnvironment { lights: FxHashMap::default(), zone_ambients: vec![[0.5; 3]; 3], level_brightness: 1.0, suns: Vec::new(), zone_suns: Vec::new(), sun: None, terrain: Vec::new() };
    app.insert_resource(ShownScene { lighting: Some(Arc::new(environment)), ..Default::default() });
    app.insert_resource(LevelCollision(Some(Arc::new(StaticCollision {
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
    }))));
    app
}

#[test]
fn relighting_a_blended_actor_replaces_its_material_and_keeps_its_base_cutoff_and_moves() {
    use crate::lighting::actor_light::{ActorFrame, ActorLit, ActorLitMaterial, ActorPlace, Shading, light_actors};
    use bevy::ecs::system::RunSystemOnce;
    use p2_assets::FrameBufferBlending;

    let mut app = lit_view_app();
    let uv = vec![UvModifier::Panner { direction: [1.0, 0.0], rate: 1.0 }];
    let section = skinned(drawn_as(RenderState { uv, color: Some([200, 100, 50, 180]), ..cut(Blending::Alpha, FrameBufferBlending::AlphaBlend) }));
    let place = ActorFrame { place: Some(ActorPlace { location: [0.0, 0.0, 10.0].into(), rotation: Rotator::ZERO, glow: 0 }), base: None };
    let mut state = bevy::ecs::system::SystemState::<(Commands, ActorMaterials)>::new(app.world_mut());
    let actors = [ActorLook::Spawned, ActorLook::Follower, ActorLook::Canvas].map(|look| {
        let (mut commands, mut materials) = state.get_mut(app.world_mut()).unwrap();
        let lit = ActorLit::new(ObjectId::from_index(1), 4, 10.0, Shading::Tint).with_layers(section.layers.clone());
        let mut spawned = commands.spawn((lit, place, Mesh3d::default()));
        materials.material(look, &section).insert(&mut spawned);
        let entity = spawned.id();
        state.apply(app.world_mut());
        entity
    });
    let moves = |app: &App, id: MaterialId| app.world().resource::<AnimatedMaterials>().watched.iter().filter(|(watched, _)| *watched == id).count();
    let starts = actors.map(|actor| {
        let handle = app.world().get::<MeshMaterial3d<BlendedMaterial>>(actor).unwrap().0.clone();
        let base = app.world_mut().resource_mut::<Assets<BlendedMaterial>>().get_mut(&handle).map(|mut material| {
            material.base.uv_transform.translation.x = 0.25;
            material.base.clone()
        });
        assert_eq!(moves(&app, MaterialId::Blended(handle.id())), 1);
        base.unwrap()
    });
    for overlay in [false, true] {
        if overlay {
            for actor in actors {
                app.world_mut().entity_mut(actor).insert(RenderLayers::layer(FIRST_OVERLAY_LAYER));
            }
        }
        app.world_mut().run_system_once(light_actors::<()>).unwrap();
        for (actor, start) in actors.into_iter().zip(&starts) {
            let world = app.world();
            assert!(world.get::<MeshMaterial3d<BlendedMaterial>>(actor).is_none());
            let handle = &world.get::<MeshMaterial3d<ActorLitMaterial>>(actor).unwrap().0;
            let lit = world.resource::<Assets<ActorLitMaterial>>().get(handle).unwrap();
            let look = |base: &StandardMaterial| (base.alpha_mode, base.base_color, base.base_color_texture.clone(), base.uv_transform, base.unlit, base.double_sided, base.cull_mode, base.perceptual_roughness);
            assert_eq!(look(&lit.base), look(start));
            assert_eq!((lit.extension.layers.blend_cutoff, lit.extension.overlay), (section.layers.params.blend_cutoff, overlay));
            assert_eq!(moves(&app, MaterialId::ActorLit(handle.id())), 1);
        }
    }
}

#[test]
fn a_sky_copy_follows_a_blended_actor_and_its_relit_material() {
    use crate::lighting::actor_light::{ActorLitMaterial, HardwareLighting};
    use bevy::asset::AssetApp;
    use p2_assets::FrameBufferBlending;

    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, bevy::asset::AssetPlugin::default()))
        .init_asset::<BlendedMaterial>()
        .init_asset::<ActorLitMaterial>()
        .init_resource::<ShownScene>()
        .init_resource::<FrameFacts>()
        .add_systems(Update, (sky_copies::sky_copies, (sky_copies::follow_sky_material::<BlendedMaterial>, sky_copies::follow_sky_material::<ActorLitMaterial>)).chain());
    let section = drawn_as(cut(Blending::Additive, FrameBufferBlending::Translucent));
    let base = StandardMaterial { alpha_mode: section.alpha_mode, ..Default::default() };
    let blended = app.world_mut().resource_mut::<Assets<BlendedMaterial>>().add(BlendedMaterial { base: base.clone(), extension: OpaqueDecals::new(&section.layers) });
    let relit = app.world_mut().resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base, extension: HardwareLighting::new(&section.layers) });
    app.world_mut().spawn((SkyRoot, Transform::default()));
    let actor = app.world_mut().spawn((Mesh3d::default(), Transform::default(), Visibility::default(), sky_copies::InSky, MeshMaterial3d(blended))).id();
    app.update();
    let copy = app.world_mut().query_filtered::<Entity, With<sky_copies::SkyCopyOf>>().single(app.world()).unwrap();
    let drawn = &app.world().get::<MeshMaterial3d<BlendedMaterial>>(copy).unwrap().0;
    let sky = app.world().resource::<Assets<BlendedMaterial>>().get(drawn).unwrap();
    assert!(sky.extension.sky);
    assert_eq!((sky.base.alpha_mode, sky.extension.layers), (section.alpha_mode, section.layers.params));
    app.world_mut().entity_mut(actor).remove::<MeshMaterial3d<BlendedMaterial>>().insert(MeshMaterial3d(relit));
    app.update();
    assert!(app.world().get::<MeshMaterial3d<BlendedMaterial>>(copy).is_none());
    assert!(app.world().get::<MeshMaterial3d<ActorLitMaterial>>(copy).is_some());
}

#[test]
fn the_sky_pass_binds_the_full_haze_gradient_beside_a_small_white_image() {
    use crate::world::level::{MaterialCache, PendingAssets, SceneAssets};
    use bevy::ecs::system::SystemState;
    use p2_bevy_assets::library::Library;
    use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

    let mut p = PackageBuilder::new("Clouds");
    let [texture, shader] = ["Texture", "Shader"].map(|name| p.class(name, None));
    p.property(texture, "Format", PropertyType::Byte, 0);
    let haze = p.object(shader, "Haze");
    for (field, side, format, bytes_per_block) in [("Diffuse", 8_u32, 3, 8), ("Opacity", 256, 8, 16)] {
        p.property(shader, field, PropertyType::Object, 0);
        let data = vec![255; (side / 4).pow(2) as usize * bytes_per_block];
        let image = p.texture(texture, field, vec![([side; 2], data)]);
        p.default_value(image, "Format", DefaultValue::Byte(format));
        p.default_value(haze, field, DefaultValue::Object(image));
    }
    let system = p.write_to_temp("sky-haze/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, id) = library.open(system.parent().unwrap(), "System/Clouds.u").unwrap();
    let mut app = view_app();
    crate::modern::add_modern_flags(&mut app);
    app.update();
    let mut pending = PendingAssets::new(app.world().resource(), app.world().resource(), &Assets::default());
    let found = MaterialCache::default().images(game, &mut pending, id, haze).unwrap();
    let section = SectionView { no_scene_lights: true, fullbright: true, ..SectionView::textured(Handle::default(), Some(found)) };
    let mut stores = SystemState::<SectionMaterials>::new(app.world_mut());
    let mut current = stores.get_mut(app.world_mut()).unwrap();
    let sky = scene_section_material(&section, Vec3::ZERO, Some((Vec3::ZERO, Quat::IDENTITY)), &mut current, &mut FxHashMap::default());
    let SectionMaterial::Blended(handle) = sky else { panic!("haze needs the blended sky pass") };
    let material = current.actors.blended.get(&handle).unwrap();
    assert!(material.extension.sky && material.base.unlit && material.base.base_color_texture.is_none());
    assert_eq!(material.extension.layers.stage_count, 2);
    let size = |image: &Option<Handle<Image>>| pending.image_size(image.as_ref().unwrap()).unwrap();
    assert_eq!(size(&material.extension.stage_0), UVec2::splat(256));
    assert_eq!(size(&material.extension.stage_1), UVec2::splat(8));
}

#[test]
fn an_unlit_material_preserves_its_glow_detail_and_depth_on_actors_and_sky_sections() {
    use bevy::ecs::system::SystemState;
    use p2_assets::Depth;

    let mut app = view_app();
    crate::modern::add_modern_flags(&mut app);
    app.update();
    let mut stores = SystemState::<SectionMaterials>::new(app.world_mut());
    let mut cache = FxHashMap::default();
    let unlit = || drawn_as(RenderState { unlit: true, ..Default::default() });
    let mut detail = unlit();
    detail.layers.detail = Some(Handle::default());
    let mut glow = unlit();
    glow.glow = Some(Handle::default());
    let depth = drawn_as(RenderState { unlit: true, depth: Some(Depth { write: false, test: false }), ..Default::default() });
    let switch = drawn_as(RenderState { unlit: true, switch: Some(1), ..Default::default() });
    let special = [Blending::Brighten, Blending::Additive, Blending::Modulate]
        .map(|blend| drawn_as(RenderState { unlit: true, blending: Some(blend), ..Default::default() }));
    for section in [detail, glow, depth, switch].into_iter().chain(special) {
        let mut current = stores.get_mut(app.world_mut()).unwrap();
        let sky = scene_section_material(&section, Vec3::ZERO, Some((Vec3::ZERO, Quat::IDENTITY)), &mut current, &mut cache);
        let canvas = current.actors.material(ActorLook::Canvas, &section);
        for (in_sky, material) in [(true, sky), (false, canvas)] {
            let SectionMaterial::Blended(handle) = material else { panic!("missing section layers") };
            let bound = current.actors.blended.get(&handle).unwrap();
            assert_eq!(bound.base.unlit, !in_sky || !section.layers.params.switchable());
            assert_eq!(bound.extension.layers.flags, section.layers.params.flags);
            assert_eq!(bound.base.emissive_texture, section.glow);
            assert_eq!(bound.extension.sky, in_sky);
            assert_eq!(bound.extension.detail, section.layers.detail);
            assert_eq!(bound.extension.pass, section.layers.pass);
        }
    }
}

#[test]
fn live_skin_colors_follow_the_material_slot_and_remain_independent_for_world_and_canvas_draws() {
    use bevy::ecs::system::SystemState;

    let mut app = view_app();
    crate::modern::add_modern_flags(&mut app);
    app.update();
    let mut stores = SystemState::<ActorMaterials>::new(app.world_mut());
    let owner = ObjectId::from_index(7);
    let peer = ObjectId::from_index(8);
    let state = RenderState { color: Some([128, 200, 255, 255]), color_blend: true, ..Default::default() };
    let template = SectionView::textured(Handle::default(), Some(MaterialImages { state, skin: Some(SkinColor { slot: 2, ..Default::default() }), ..Default::default() }));
    let draw = |app: &mut App, stores: &mut SystemState<ActorMaterials>, actor, call, color| {
        let mut section = template.clone();
        section.bind_skin_color(actor, call);
        let mut materials = stores.get_mut(app.world_mut()).unwrap();
        materials.set_skin_colors(actor, call, vec![[0; 4], [255; 4], color]);
        let look = if call.is_some() { ActorLook::Canvas } else { ActorLook::Spawned };
        let SectionMaterial::Blended(handle) = materials.material(look, &section) else { panic!() };
        handle
    };
    let world = draw(&mut app, &mut stores, owner, None, [255, 0, 0, 128]);
    let other = draw(&mut app, &mut stores, peer, None, [0, 255, 0, 96]);
    let call_a = draw(&mut app, &mut stores, owner, Some(0), [0, 0, 255, 255]);
    let call_b = draw(&mut app, &mut stores, owner, Some(1), [255, 255, 255, 64]);
    let read = |app: &App, handle: &Handle<BlendedMaterial>| {
        let color = drawn_base(app, MaterialId::Blended(handle.id())).base_color.to_linear();
        [color.red, color.green, color.blue, color.alpha]
    };
    let expected = |color| crate::world::scene::linear_tint(Some(color));
    assert_ne!(world, other);
    app.update();
    assert_eq!(read(&app, &world), expected([128, 0, 0, 128]));
    assert_eq!(read(&app, &other), expected([0, 200, 0, 96]));
    assert_eq!(read(&app, &call_a), expected([0, 0, 255, 255]));
    assert_eq!(read(&app, &call_b), expected([128, 200, 255, 64]));
    for alpha in [0, 43, 254, 255] {
        let same = draw(&mut app, &mut stores, owner, None, [128, 0, 255, alpha]);
        assert_eq!(same, world);
        app.update();
        assert_eq!(read(&app, &world), expected([64, 0, 255, alpha]));
        assert_eq!(read(&app, &other), expected([0, 200, 0, 96]));
        assert_eq!(read(&app, &call_a), expected([0, 0, 255, 255]));
        assert_eq!(read(&app, &call_b), expected([128, 200, 255, 64]));
    }
    app.add_systems(PostUpdate, (move |mut materials: ActorMaterials| {
        materials.set_skin_colors(owner, None, vec![[255; 4], [255; 4], [255, 255, 255, 123]]);
    }).before(SceneViewSystems::SkinColors));
    app.update();
    assert_eq!(read(&app, &world), expected([128, 200, 255, 123]));
    assert_eq!(template.tint, expected([128, 200, 255, 255]));
}

#[test]
fn live_skin_colors_stay_with_each_actor_and_canvas_call_through_material_switches() {
    use bevy::ecs::system::SystemState;
    use crate::lighting::actor_light::{ActorLitMaterial, HardwareLighting};

    let mut app = switch_app();
    let image = Handle::<Image>::default();
    let [hidden, half, fading, dim] = switch_states();
    let template = SectionView::textured(Handle::default(), Some(MaterialImages { state: hidden.clone(), skin: Some(SkinColor { slot: 1, ..Default::default() }), ..Default::default() }));

    let mut stores = SystemState::<ActorMaterials>::new(app.world_mut());
    let mut draw = |app: &mut App, actor: u32, call: Option<usize>, live: [u8; 4]| {
        let actor = ObjectId::from_index(actor);
        let mut section = template.clone();
        section.bind_skin_color(actor, call);
        let look = if call.is_some() { ActorLook::Canvas } else { ActorLook::Spawned };
        let material = stores.get_mut(app.world_mut()).unwrap().material(look, &section);
        (actor, call, live, material)
    };

    let mut draws = vec![
        draw(&mut app, 7, None, [255, 0, 0, 128]),
        draw(&mut app, 8, None, [0, 255, 0, 96]),
        draw(&mut app, 7, Some(0), [0, 0, 255, 255]),
        draw(&mut app, 7, Some(1), [255, 255, 255, 64]),
    ];
    let base = StandardMaterial { base_color_texture: Some(image.clone()), ..Default::default() };
    let relit = app.world_mut().resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base, extension: HardwareLighting::new(&template.layers) });
    app.world_mut().resource_mut::<AnimatedMaterials>().alias((&draws[0].3).into(), MaterialId::ActorLit(relit.id()));

    let mut previous = hidden.clone();
    for (step, state) in [hidden.clone(), half.clone(), fading, hidden, dim, half, RenderState::default()].into_iter().enumerate() {
        let look = SwitchedLook { was: drawn_as(previous), now: drawn_as(state.clone()) };
        restyle_switched(app.world_mut(), &[(image.id(), look)].into());
        if step == 1 {
            draws.push(draw(&mut app, 9, None, [10, 20, 30, 40]));
            draws.push(draw(&mut app, 9, Some(0), [40, 30, 20, 10]));
        }
        for (actor, call, live, _) in &mut draws {
            live[step % 4] = 40 * step as u8 + 15;
            app.world_mut().resource_mut::<AnimatedMaterials>().skin_colors.insert((*actor, *call), vec![[0; 4], *live]);
        }
        app.update();
        for (actor, call, live, material) in &draws {
            assert_eq!(drawn_base(&app, material.into()).base_color, under_color(&app, &state, *live), "step {step}, {actor:?} {call:?}");
        }
        assert_eq!(drawn_base(&app, MaterialId::ActorLit(relit.id())).base_color, under_color(&app, &state, draws[0].2), "step {step}");
        previous = state;
    }

    let mut reset = SystemState::<ActorMaterials>::new(app.world_mut());
    reset.get_mut(app.world_mut()).unwrap().forget_spawned();
    let animated = app.world().resource::<AnimatedMaterials>();
    assert!(animated.skin_colors.is_empty());
    assert!(draws.iter().all(|(.., material)| animated.skin(material.into()).is_none()));
}

#[test]
fn fixed_skins_stay_with_their_placed_sections_through_material_switches() {
    use bevy::ecs::system::SystemState;
    use crate::world::level::TintedSkin;

    let mut app = switch_app();
    let image = Handle::<Image>::default().id();
    let [hidden, half, fading, dim] = switch_states();
    let skins = [([200, 100, 50, 255], false), ([10, 220, 30, 40], false), ([10, 220, 30, 40], true)]
        .map(|(color, forced)| TintedSkin { material: String::new(), color, two_sided: forced, alpha_blend: forced });
    let sections = skins.each_ref().map(|skin| {
        let mut images = MaterialImages { state: hidden.clone(), ..Default::default() };
        skin.apply(&mut images);
        SectionView { no_scene_lights: true, ..SectionView::textured(Handle::default(), Some(images)) }
    });
    assert_eq!(sections[0].tint, sections[1].tint);
    let mut stores = SystemState::<SectionMaterials>::new(app.world_mut());
    let mut place = |app: &mut App| {
        let mut cache = FxHashMap::default();
        sections.each_ref().map(|section| scene_section_material(section, Vec3::ZERO, None, &mut stores.get_mut(app.world_mut()).unwrap(), &mut cache))
    };
    let early = place(&mut app);
    assert!(early[0] != early[1] && early[1] != early[2]);
    let mut previous = hidden.clone();
    for (step, state) in [half.clone(), fading, hidden, dim, half, RenderState::default()].into_iter().enumerate() {
        let look = SwitchedLook { was: drawn_as(previous), now: drawn_as(state.clone()) };
        restyle_switched(app.world_mut(), &[(image, look)].into());
        let late = place(&mut app);
        assert!(late[0] != late[1] && late[1] != late[2]);
        app.update();
        for materials in [&early, &late] {
            for (material, skin) in materials.iter().zip(&skins) {
                let base = drawn_base(&app, material.into());
                assert_eq!(base.base_color, under_color(&app, &state, skin.color), "step {step}");
                assert_eq!(base.alpha_mode, if skin.alpha_blend { AlphaMode::Blend } else { AlphaMode::Opaque }, "step {step}");
                assert_eq!((base.double_sided, base.cull_mode), (skin.two_sided, cull_for(skin.two_sided)), "step {step}");
            }
        }
        previous = state;
    }
}

#[test]
fn decoration_color_stays_with_early_and_late_placements_through_a_fade_and_a_switch() {
    use bevy::ecs::system::SystemState;

    let mut app = switch_app();
    let image = Handle::<Image>::default().id();
    let [_, half, fading, dim] = switch_states();
    let saved = RenderState { color: Some([0, 0, 0, 255]), unlit: true, switch: Some(1), ..Default::default() };
    let one_sided = RenderState { two_sided: false, ..cut(Blending::Opaque, p2_assets::FrameBufferBlending::Overwrite) };
    let looks = [
        ([0; 4], [100.0, 400.0]),
        ([64, 200, 0, 255], [100.0, 400.0]),
        ([64, 200, 0, 255], [100.0, 500.0]),
        ([64, 200, 0, 40], [100.0, 500.0]),
    ];
    let sections = looks.map(|(color, radius)| drawn_as(saved.clone()).for_decoration(color, radius));
    let mut stores = SystemState::<SectionMaterials>::new(app.world_mut());
    let mut place = |app: &mut App| {
        let mut cache = FxHashMap::default();
        sections.each_ref().map(|section| scene_section_material(section, Vec3::ZERO, None, &mut stores.get_mut(app.world_mut()).unwrap(), &mut cache))
    };
    let apart = |placed: &[SectionMaterial]| placed.iter().enumerate().all(|(i, material)| !placed[..i].contains(material));
    let early = place(&mut app);
    assert!(apart(&early));
    let mut previous = drawn_as(saved.clone());
    for state in [half, fading, one_sided, saved, dim] {
        let now = drawn_as(RenderState { switch: Some(1), ..state.clone() });
        let look = SwitchedLook { was: previous, now: now.clone() };
        restyle_switched(app.world_mut(), &[(image, look)].into());
        let late = place(&mut app);
        assert!(apart(&late));
        app.update();
        let meshes = app.world().resource::<Assets<MeshLitMaterial>>();
        for placements in [&early, &late] {
            for (material, (color, radius)) in placements.iter().zip(looks) {
                let SectionMaterial::MeshLit(handle) = material else { panic!() };
                let drawn = meshes.get(handle).unwrap();
                let decoration = &drawn.extension.layers.decoration;
                let both = state.final_blend.is_none();
                assert_eq!(drawn.base.double_sided, both);
                assert_eq!(drawn.base.cull_mode, cull_for(both));
                assert_eq!(drawn.base.alpha_mode, AlphaMode::Blend);
                assert_eq!((decoration.color, decoration.enabled, decoration.fadeout_radius), (u32::from_le_bytes(color), 1, Vec2::from(radius)));
                assert_eq!(drawn.extension.layers.flags, now.layers.params.flags);
                assert_eq!(drawn.base.base_color, under_color(&app, &state, [255; 4]));
            }
        }
        previous = now;
    }
}

#[test]
fn a_decoration_is_cut_past_its_maximum_radius_and_an_ordinary_section_never() {
    assert!(drawn_as(RenderState::default()).decoration_range().is_none());
    let past = 400.0_f32.next_up();
    for (radius, last_shown, first_hidden) in [
        ([100.0, 400.0], Some(400.0), past),
        ([400.0, 400.0], Some(400.0), past),
        ([900.0, 400.0], Some(400.0), past),
        ([-50.0, 400.0], Some(400.0), past),
        ([0.0, 0.0], Some(0.0), 0.0_f32.next_up()),
        ([100.0, 0.0], Some(0.0), 0.0_f32.next_up()),
        ([0.0, -5.0], None, 0.0),
        ([-10.0, -5.0], None, 0.0),
    ] {
        let range = drawn_as(RenderState::default()).for_decoration([255; 4], radius).decoration_range().unwrap();
        assert!(range.is_abrupt() && !range.use_aabb, "{radius:?}");
        assert_eq!(range.is_visible_at_all(0.0), last_shown.is_some(), "{radius:?}");
        assert!(last_shown.is_none_or(|distance| range.is_visible_at_all(distance)), "{radius:?}");
        assert!(range.is_culled(first_hidden), "{radius:?}");
    }
}

#[test]
fn each_view_measures_a_decoration_from_its_placement_and_not_its_mesh() {
    use bevy::camera::visibility::{VisibilityRange, VisibleEntityRanges, check_visibility_ranges};
    use bevy::ecs::system::RunSystemOnce;

    let ordinary = drawn_as(RenderState::default());
    let center = Vec3::new(1000.0, 0.0, 0.0);
    let model = |section, places: &[f32]| ModelView {
        sections: vec![section],
        instances: places.iter().map(|&x| Transform::from_translation(center + Vec3::X * x).with_scale(Vec3::splat(2.0))).collect(),
        zone: None,
        casts: false,
    };
    let decorated = model(ordinary.for_decoration([255; 4], [100.0, 400.0]), &[0.0, 200.0, 800.0]);
    let mut app = view_app();
    app.init_resource::<VisibleEntityRanges>();
    let views = [300.0, 500.0].map(|x| app.world_mut().spawn((Camera::default(), Transform::from_xyz(x, 0.0, 0.0))).id());
    app.world_mut().write_message(SceneChange::Show(Box::new(placed_scene(vec![decorated, model(ordinary, &[0.0])], center))));
    app.update();

    let world = app.world_mut();
    assert_eq!(world.query_filtered::<(), (With<Mesh3d>, Without<VisibilityRange>)>().iter(world).count(), 1);
    let mut placed: Vec<(f32, Entity)> = world.query_filtered::<(Entity, &GlobalTransform), With<VisibilityRange>>().iter(world).map(|(entity, at)| (at.translation().x, entity)).collect();
    placed.sort_by(|a, b| a.0.total_cmp(&b.0));
    for &(_, entity) in &placed {
        world.entity_mut(entity).insert(Aabb::from_min_max(Vec3::new(224.0, -1.0, -1.0), Vec3::new(226.0, 1.0, 1.0)));
    }
    world.run_system_once(check_visibility_ranges).unwrap();
    let ranges = world.resource::<VisibleEntityRanges>();
    let seen: Vec<_> = placed.iter().map(|&(x, entity)| (x, views.map(|view| ranges.entity_is_in_range_of_view(entity, view)))).collect();
    assert_eq!(seen, [(0.0, [true, false]), (200.0, [true, true]), (800.0, [false, true])]);
}

#[test]
fn a_live_skin_requests_blending_but_respects_the_switch_targets_final_sides() {
    use p2_assets::FrameBufferBlending;

    let mut app = view_app();
    let image = Handle::<Image>::default().id();
    let saved = RenderState { switch: Some(1), ..cut(Blending::Alpha, FrameBufferBlending::AlphaBlend) };
    let forced = SkinColor { two_sided: true, alpha_blend: true, ..Default::default() };
    let sections = [(7, SkinColor::default()), (8, forced)].map(|(actor, skin)| {
        let images = MaterialImages { state: saved.clone(), skin: Some(skin), ..Default::default() };
        let mut section = SectionView::textured(Handle::default(), Some(images));
        section.bind_skin_color(ObjectId::from_index(actor), None);
        section
    });
    let mut stores = bevy::ecs::system::SystemState::<ActorMaterials>::new(app.world_mut());
    let mut draw = |app: &mut App, look: ActorLook| {
        sections.each_ref().map(|section| {
            let SectionMaterial::Blended(handle) = stores.get_mut(app.world_mut()).unwrap().material(look, section) else { panic!() };
            handle
        })
    };
    let early = draw(&mut app, ActorLook::Spawned);
    let tested = RenderState {
        depth: Some(p2_assets::Depth { write: false, test: true }),
        two_sided: false,
        ..cut(Blending::Masked, FrameBufferBlending::Overwrite)
    };
    let masked = RenderState { blending: Some(Blending::Masked), alpha_ref: Some(127), ..Default::default() };
    let translucent = RenderState { blending: Some(Blending::Alpha), shader_opacity: true, ..Default::default() };
    let mut previous = saved.clone();
    for (state, mode, cutoff, write) in [
        (RenderState::default(), AlphaMode::Blend, 0.0, Some(true)),
        (translucent, AlphaMode::Blend, 0.0, None),
        (masked, AlphaMode::Blend, 127.5 / 255.0, Some(true)),
        (tested, AlphaMode::Blend, 100.5 / 255.0, Some(false)),
        (cut(Blending::Additive, FrameBufferBlending::Translucent), AlphaMode::Add, 100.5 / 255.0, None),
        (saved, AlphaMode::Blend, 100.5 / 255.0, None),
    ] {
        let two_sided = state.final_blend.is_none() || state.two_sided;
        let now = drawn_as(state.clone());
        let raw = (now.alpha_mode, now.layers.params.blend_cutoff, now.two_sided, state.depth.map(|depth| depth.write));
        restyle_switched(app.world_mut(), &[(image, SwitchedLook { was: drawn_as(previous), now })].into());
        previous = state;
        let late = draw(&mut app, ActorLook::Canvas);
        for handles in [&early, &late] {
            for (handle, (mode, cutoff, two_sided, write)) in handles.iter().zip([raw, (mode, cutoff, two_sided, write)]) {
                let drawn = app.world().resource::<Assets<BlendedMaterial>>().get(handle).unwrap();
                assert_eq!(drawn.extension.pass.depth_write, write);
                assert_eq!((drawn.base.alpha_mode, drawn.extension.layers.blend_cutoff), (mode, cutoff));
                assert_eq!((drawn.base.double_sided, drawn.base.cull_mode), (two_sided, cull_for(two_sided)));
            }
        }
    }
}

#[test]
fn a_relit_actor_changes_pass_and_replaces_its_uv_clock_on_the_same_image() {
    use crate::lighting::actor_light::{ActorLitMaterial, HardwareLighting};
    let mut world = bevy::ecs::world::World::new();
    let image = Handle::<Image>::default();
    let mut store = Assets::<ActorLitMaterial>::default();
    let base = StandardMaterial { base_color_texture: Some(image.clone()), ..Default::default() };
    let material = store.add(ActorLitMaterial { base, extension: HardwareLighting::default() });
    world.insert_resource(store);
    world.init_resource::<AnimatedMaterials>();
    let scrolling = RenderState {
        uv: vec![UvModifier::Panner { direction: [0.0, 1.0], rate: 3.0 }],
        ..cut(Blending::Alpha, p2_assets::FrameBufferBlending::AlphaBlend)
    };
    let mut previous = RenderState::default();
    for state in [scrolling.clone(), scrolling, RenderState::default()] {
        let look = SwitchedLook { was: drawn_as(previous), now: drawn_as(state.clone()) };
        restyle_switched(&mut world, &[(image.id(), look)].into());
        let drawn = world.resource::<Assets<ActorLitMaterial>>().get(&material).unwrap();
        let watched = &world.resource::<AnimatedMaterials>().watched;
        if state.uv.is_empty() {
            assert_eq!(drawn.base.alpha_mode, AlphaMode::Opaque);
            assert_eq!(drawn.extension.layers.blend_cutoff, 0.0);
            assert!(watched.is_empty());
        } else {
            assert_eq!(drawn.base.alpha_mode, AlphaMode::Blend);
            assert_eq!(drawn.extension.layers.blend_cutoff, 100.5 / 255.0);
            assert_eq!(watched.len(), 1);
            assert!(watched[0].0 == MaterialId::ActorLit(material.id()));
        }
        previous = state;
    }
}

#[test]
fn a_late_actor_uses_the_current_switch_pass_and_keeps_its_cache_entry() {
    use p2_assets::FrameBufferBlending;
    let mut app = view_app();
    let mut stores = bevy::ecs::system::SystemState::<ActorMaterials>::new(app.world_mut());
    let saved = skinned(drawn_as(RenderState { switch: Some(1), ..Default::default() }));
    let image = saved.texture.as_ref().unwrap().id();
    let scrolling = drawn_as(RenderState {
        uv: vec![UvModifier::Panner { direction: [0.0, 1.0], rate: 3.0 }],
        color: Some([10, 20, 40, 100]),
        ..cut(Blending::Alpha, FrameBufferBlending::AlphaBlend)
    });
    let select = |app: &mut App, was: &SectionView, now: &SectionView| {
        restyle_switched(app.world_mut(), &[(image, SwitchedLook { was: was.clone(), now: now.clone() })].into());
    };
    select(&mut app, &saved, &scrolling);
    let mut draw = |app: &mut App, look: ActorLook, wanted: &SectionView| {
        let SectionMaterial::Blended(handle) = stores.get_mut(app.world_mut()).unwrap().material(look, &saved) else { panic!() };
        let drawn = app.world().resource::<Assets<BlendedMaterial>>().get(&handle).unwrap();
        assert_eq!(drawn.base.base_color_texture, saved.texture);
        assert_eq!(drawn.base.alpha_mode, wanted.alpha_mode);
        assert_eq!(drawn.base.double_sided, wanted.two_sided);
        let [r, g, b, a] = wanted.tint;
        assert_eq!(drawn.base.base_color, Color::linear_rgba(r, g, b, a));
        assert_eq!(drawn.extension.layers.blend_cutoff, wanted.layers.params.blend_cutoff);
        assert_eq!(drawn.extension.layers.blend.x, wanted.layers.params.blend.x);
        assert_eq!(drawn.extension.pass, wanted.layers.pass);
        let animated = app.world().resource::<AnimatedMaterials>();
        let watched = animated.watched.iter().filter(|(id, _)| *id == MaterialId::Blended(handle.id())).count();
        assert_eq!(watched, usize::from(!wanted.uv.is_empty()));
        handle
    };
    let first = draw(&mut app, ActorLook::Spawned, &scrolling);
    draw(&mut app, ActorLook::Canvas, &scrolling);
    select(&mut app, &scrolling, &saved);
    assert_eq!(draw(&mut app, ActorLook::Spawned, &saved), first);
    draw(&mut app, ActorLook::Follower, &saved);
    select(&mut app, &saved, &scrolling);
    assert_eq!(draw(&mut app, ActorLook::Spawned, &scrolling), first);

    let mut was = scrolling.clone();
    for (blend, frame) in [
        (Blending::Additive, FrameBufferBlending::Translucent),
        (Blending::Brighten, FrameBufferBlending::Brighten),
        (Blending::Modulate, FrameBufferBlending::Darken),
        (Blending::Modulate, FrameBufferBlending::Modulate),
        (Blending::Alpha, FrameBufferBlending::AlphaModulate),
        (Blending::Alpha, FrameBufferBlending::AlphaBlend),
    ] {
        let now = drawn_as(cut(blend, frame));
        select(&mut app, &was, &now);
        assert_eq!(draw(&mut app, ActorLook::Spawned, &now), first);
        was = now;
    }
    select(&mut app, &was, &scrolling);
    let mut reset = bevy::ecs::system::SystemState::<ActorMaterials>::new(app.world_mut());
    reset.get_mut(app.world_mut()).unwrap().forget_spawned();
    assert_ne!(draw(&mut app, ActorLook::Spawned, &saved), first);
}

fn spawn_tinted_actor(app: &mut App, section: &SectionView) -> Entity {
    use crate::lighting::actor_light::{ActorFrame, ActorPlace, Shading};
    let mut stores = bevy::ecs::system::SystemState::<(Commands, ActorMaterials)>::new(app.world_mut());
    let entity = {
        let (mut commands, mut materials) = stores.get_mut(app.world_mut()).unwrap();
        let lit = ActorLit::new(ObjectId::from_index(1), 4, 10.0, Shading::Tint).with_layers(section.layers.clone());
        let place = ActorFrame { place: Some(ActorPlace { location: [0.0, 0.0, 10.0].into(), rotation: Rotator::ZERO, glow: 0 }), base: None };
        let mut actor = commands.spawn((lit, place, Mesh3d::default()));
        materials.material(ActorLook::Canvas, section).insert(&mut actor);
        actor.id()
    };
    stores.apply(app.world_mut());
    entity
}

#[test]
fn a_screen_saved_self_lit_keeps_its_lighting_data_for_the_next_choice() {
    use crate::lighting::actor_light::{ActorLitMaterial, light_actors};
    use crate::world::scene::SectionSource;
    use bevy::ecs::system::{RunSystemOnce, SystemState};

    let mut app = lit_view_app();
    crate::modern::add_modern_flags(&mut app);
    app.update();
    let mut saved = drawn_as(RenderState { switch: Some(1), unlit: true, ..Default::default() });
    let light = drawn_as(RenderState { switch: Some(1), ..Default::default() });
    let bright = saved.clone();
    let fixed = drawn_as(RenderState { unlit: true, ..Default::default() });
    assert!(fixed.fullbright && fixed.no_scene_lights);
    assert!(!saved.fullbright && !saved.no_scene_lights);
    assert_ne!(light.layers.params, bright.layers.params);
    saved.texture = Some(app.world_mut().resource_mut::<Assets<Image>>().add(Image::default()));
    let image = saved.texture.as_ref().unwrap().id();
    let mut state = SystemState::<SectionMaterials>::new(app.world_mut());
    let wall = SectionView { source: SectionSource::LevelBsp, lightmap: Some(Handle::default()), no_scene_lights: true, ..saved.clone() };
    let mesh = SectionView { no_scene_lights: true, ..saved.clone() };
    let mut cache = FxHashMap::default();
    let [wall, mesh, screen] = [&wall, &mesh, &saved].map(|section| scene_section_material(section, Vec3::ZERO, None, &mut state.get_mut(app.world_mut()).unwrap(), &mut cache));
    let (SectionMaterial::Lightmapped(wall), SectionMaterial::MeshLit(mesh), SectionMaterial::Blended(screen)) = (wall, mesh, screen) else { panic!() };
    let actor = spawn_tinted_actor(&mut app, &skinned(saved));
    let mut previous = &bright;
    for choice in [&bright, &light, &bright] {
        if choice.layers.params != previous.layers.params {
            restyle_switched(app.world_mut(), &[(image, SwitchedLook { was: previous.clone(), now: choice.clone() })].into());
        }
        app.world_mut().run_system_once(light_actors::<()>).unwrap();
        let world = app.world();
        let lit = &world.get::<MeshMaterial3d<ActorLitMaterial>>(actor).unwrap().0;
        let actor = world.resource::<Assets<ActorLitMaterial>>().get(lit).unwrap();
        let wall = world.resource::<Assets<LightmappedMaterial>>().get(&wall).unwrap();
        let mesh = world.resource::<Assets<MeshLitMaterial>>().get(&mesh).unwrap();
        let screen = world.resource::<Assets<BlendedMaterial>>().get(&screen).unwrap();
        assert!(!screen.base.unlit && !wall.base.unlit);
        for layers in [wall.extension.layers, mesh.extension.layers, actor.extension.layers, screen.extension.layers] {
            assert_eq!(layers, choice.layers.params);
        }
        previous = choice;
    }
}

#[test]
fn relighting_a_switched_combiner_keeps_its_motion_and_allows_switching_back() {
    use crate::lighting::actor_light::{ActorLitMaterial, light_actors};
    use crate::world::shader_layers::{StageCoords, StageImages, StageRole, StageSlot};
    use bevy::ecs::system::RunSystemOnce;
    use p2_assets::combiner::{Combine, Stage, StageProgram};

    let mut app = lit_view_app();
    let [base, film] = [(); 2].map(|()| app.world_mut().resource_mut::<Assets<Image>>().add(Image::default()));
    let tint = [107, 57, 178, 215];
    let skin = Some(SkinColor { color: tint, ..Default::default() });
    let state = RenderState { switch: Some(1), color: Some(tint), ..Default::default() };
    let saved = skinned(SectionView::textured(Handle::default(), Some(MaterialImages { image: base.clone(), state, skin, ..Default::default() })));
    let first = spawn_tinted_actor(&mut app, &saved);
    let uv = vec![UvModifier::Panner { direction: [1.0, 0.0], rate: 1.0 }];
    let texture = Some(StageSlot { slot: 1, coords: StageCoords::Inherited, uv, size: [64.0; 2] });
    let stage = Stage { texture, color: Combine::PASS, alpha: Combine::PASS };
    let stages = StageImages {
        role: StageRole::Diffuse,
        program: StageProgram { stages: vec![stage], factor: None },
        textures: vec![film.clone()],
        cube: None,
        vertex_opacity: false,
        glow_mask: false,
    };
    let now = SectionView::textured(Handle::default(), Some(MaterialImages { stages: Some(stages.into()), ..Default::default() }));
    restyle_switched(app.world_mut(), &[(base.id(), SwitchedLook { was: saved.clone(), now: now.clone() })].into());
    let second = spawn_tinted_actor(&mut app, &saved);
    let flat = app.world_mut().resource_mut::<Assets<Image>>().add(Image::default());
    let cutout = SectionView { texture: Some(flat.clone()), alpha_mode: AlphaMode::Mask(0.5), ..now.clone() };
    let cutout = spawn_tinted_actor(&mut app, &skinned(cutout));
    let plain = drawn_as(RenderState::default());
    for layered in [true, false] {
        if !layered {
            restyle_switched(app.world_mut(), &[(base.id(), SwitchedLook { was: now.clone(), now: plain.clone() })].into());
        }
        for overlay in [false, true] {
            for entity in [first, second, cutout] {
                app.world_mut().entity_mut(entity).insert(RenderLayers::layer(if overlay { FIRST_OVERLAY_LAYER } else { 0 }));
            }
            app.world_mut().run_system_once(light_actors::<()>).unwrap();
            for entity in [first, second] {
                let lit = &app.world().get::<MeshMaterial3d<ActorLitMaterial>>(entity).unwrap().0;
                let drawn = app.world().resource::<Assets<ActorLitMaterial>>().get(lit).unwrap();
                assert_eq!(drawn.extension.overlay, overlay);
                assert_eq!(drawn.extension.stage_0.as_ref(), layered.then_some(&film));
                let [r, g, b, a] = crate::world::scene::linear_tint(Some(tint));
                assert_eq!(drawn.base.base_color, Color::linear_rgba(r, g, b, a));
                assert_eq!(drawn.base.base_color_texture.as_ref(), (!layered).then_some(&base));
                let watched = &app.world().resource::<AnimatedMaterials>().watched;
                assert_eq!(watched.iter().filter(|(id, _)| *id == MaterialId::ActorLit(lit.id())).count(), usize::from(layered));
            }
            let lit = &app.world().get::<MeshMaterial3d<ActorLitMaterial>>(cutout).unwrap().0;
            let drawn = app.world().resource::<Assets<ActorLitMaterial>>().get(lit).unwrap();
            assert_eq!((drawn.extension.overlay, drawn.base.alpha_mode), (overlay, AlphaMode::Mask(0.5)));
            assert_eq!((&drawn.base.base_color_texture, drawn.extension.stage_0.as_ref()), (&None, Some(&film)));
            assert_eq!(app.world().resource::<AnimatedMaterials>().stage_base(MaterialId::ActorLit(lit.id())), Some(&flat));
        }
    }
}

#[test]
fn the_first_relight_after_a_switch_keeps_the_cutoff_under_an_outer_blend() {
    use crate::lighting::actor_light::{ActorLitMaterial, light_actors};
    use bevy::ecs::system::RunSystemOnce;
    let actor = Some((ObjectId::from_index(1), None));
    for skin in [SkinColor { actor, ..Default::default() }, SkinColor { color: [200, 100, 50, 180], ..Default::default() }] {
        let mut app = lit_view_app();
        let state = RenderState { switch: Some(1), color_blend: true, ..Default::default() };
        let images = MaterialImages { state: state.clone(), skin: Some(SkinColor { alpha_blend: true, ..skin }), ..Default::default() };
        let saved = skinned(SectionView::textured(Handle::default(), Some(images)));
        let image = saved.texture.as_ref().unwrap().id();
        let entity = spawn_tinted_actor(&mut app, &saved);
        let tested = drawn_as(cut(Blending::Masked, p2_assets::FrameBufferBlending::Overwrite));
        assert_eq!(tested.layers.params.blend_cutoff, 0.0);
        let was = drawn_as(RenderState { color_blend: false, ..state });
        restyle_switched(app.world_mut(), &[(image, SwitchedLook { was, now: tested })].into());
        for overlay in [false, true] {
            if overlay {
                app.world_mut().entity_mut(entity).insert(RenderLayers::layer(FIRST_OVERLAY_LAYER));
            }
            app.world_mut().run_system_once(light_actors::<()>).unwrap();
            let lit = &app.world().get::<MeshMaterial3d<ActorLitMaterial>>(entity).unwrap().0;
            let drawn = app.world().resource::<Assets<ActorLitMaterial>>().get(lit).unwrap();
            assert_eq!((drawn.base.alpha_mode, drawn.extension.layers.blend_cutoff, drawn.extension.overlay), (AlphaMode::Blend, 100.5 / 255.0, overlay));
            assert!(app.world().resource::<AnimatedMaterials>().skin(MaterialId::ActorLit(lit.id())).is_some());
        }
    }
}

#[test]
fn an_actor_switch_between_relighting_and_the_first_overlay_uses_the_new_layers() {
    use crate::lighting::actor_light::{ActorLitMaterial, light_actors};
    use bevy::ecs::system::RunSystemOnce;
    use p2_assets::FrameBufferBlending;
    let mut app = lit_view_app();
    let mut saved = skinned(drawn_as(RenderState { switch: Some(1), ..Default::default() }));
    saved.layers.premultiplied = true;
    let image = saved.texture.as_ref().unwrap().id();
    let entity = spawn_tinted_actor(&mut app, &saved);
    let blended = drawn_as(cut(Blending::Alpha, FrameBufferBlending::AlphaBlend));
    restyle_switched(app.world_mut(), &[(image, SwitchedLook { was: saved, now: blended.clone() })].into());
    app.world_mut().run_system_once(light_actors::<()>).unwrap();
    let lit = &app.world().get::<MeshMaterial3d<ActorLitMaterial>>(entity).unwrap().0;
    let drawn = app.world().resource::<Assets<ActorLitMaterial>>().get(lit).unwrap();
    assert_eq!(drawn.base.alpha_mode, AlphaMode::Blend);
    let mut now = drawn_as(cut(Blending::Additive, FrameBufferBlending::Translucent));
    now.layers.detail = Some(Handle::default());
    let wanted = now.layers.params.blend_cutoff;
    restyle_switched(app.world_mut(), &[(image, SwitchedLook { was: blended, now })].into());
    app.world_mut().entity_mut(entity).insert(RenderLayers::layer(FIRST_OVERLAY_LAYER));
    app.world_mut().run_system_once(light_actors::<()>).unwrap();
    let lit = &app.world().get::<MeshMaterial3d<ActorLitMaterial>>(entity).unwrap().0;
    let drawn = app.world().resource::<Assets<ActorLitMaterial>>().get(lit).unwrap();
    assert!(drawn.extension.overlay);
    assert_eq!(drawn.base.alpha_mode, AlphaMode::Add);
    assert_eq!(drawn.extension.layers.blend_cutoff, wanted);
    assert_eq!(drawn.extension.detail, Some(Handle::default()));
}
