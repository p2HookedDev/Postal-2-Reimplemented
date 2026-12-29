use super::*;
use crate::lighting::actor_light::HardwareLighting;
use crate::world::view::tests::view_app;
use rustc_hash::FxHashSet;

#[test]
fn material_updates_merge_until_uploaded_and_reset_on_resize() {
    let mut out = RenderMovingRows::default();
    let mut rows = vec![[0.0; 4]; MOVING_TEXELS * 8];
    out.update(None, &rows);
    assert_eq!(out.dirty.take(), Some(0..8));
    out.update(None, &rows);
    assert!(out.dirty.is_none());
    rows[5 * MOVING_TEXELS][2] = 4.0;
    out.update(None, &rows);
    assert_eq!(out.dirty, Some(5..6));
    rows[MOVING_TEXELS][1] = -0.0;
    rows[3 * MOVING_TEXELS][0] = 1.0;
    out.update(None, &rows);
    assert_eq!(out.dirty.take(), Some(1..6));
    assert_eq!(out.texels[MOVING_TEXELS][1].to_bits(), (-0.0f32).to_bits());
    out.update(Some(Handle::<Image>::default().id()), &rows);
    assert_eq!(out.dirty.take(), Some(0..8));
    rows.truncate(MOVING_TEXELS);
    out.update(out.image, &rows);
    assert_eq!(out.dirty, Some(0..1));
}

fn panned() -> Moving {
    Moving::Uv { modifiers: vec![UvModifier::Panner { direction: [1.0, 0.0], rate: 1.0 }], image: Handle::<Image>::default().id() }
}

fn write<M: MovingParts>(store: &mut Assets<M>, id: AssetId<M>, image: &Handle<Image>, texels: &mut [[f32; 4]], seconds: f64) -> bool {
    let mut changed = false;
    let row = RowSink { image, row: 1, texels, changed: &mut changed };
    assert!(write_moving(store, id, &panned(), seconds, &Assets::default(), Some(row)));
    changed
}

fn panned_u(seconds: f64) -> [f32; 4] {
    let Moving::Uv { modifiers, .. } = panned() else { unreachable!() };
    projected_uv_rows(&modifiers, seconds, [1.0, 1.0]).0.to_array()
}

#[test]
fn a_static_mesh_material_is_bound_to_its_row_once_and_then_only_its_row_moves() {
    let mut store = Assets::<MeshLitMaterial>::default();
    let id = store.add(MeshLitMaterial { base: StandardMaterial::default(), extension: DynamicLit::default() }).id();
    let image = Handle::<Image>::default();
    let mut texels = [[0.0; 4]; MOVING_TEXELS];

    assert!(write(&mut store, id, &image, &mut texels, 0.25));
    let bound = store.get(id).cloned().expect("the material stays");
    assert_eq!((bound.extension.layers.moving_row, bound.extension.moving.as_ref().map(Handle::id)), (1, Some(image.id())));
    assert_eq!(bound.base.uv_transform, Affine2::IDENTITY);
    assert_eq!(texels[BASE_TEXEL], panned_u(0.25));

    assert!(write(&mut store, id, &image, &mut texels, 0.5));
    let after = store.get(id).expect("the material stays");
    assert_eq!((after.extension.layers, after.base.uv_transform), (bound.extension.layers, bound.base.uv_transform));
    assert_eq!(texels[BASE_TEXEL], panned_u(0.5));
    assert!(!write(&mut store, id, &image, &mut texels, 0.5));
}

#[test]
fn moving_reflection_stages_leave_the_base_and_the_cube_still() {
    check_stage_rows(crate::world::shader_layers::StageRole::Specular);
}

#[test]
fn the_diffuse_stage_leaves_the_opacity_and_gloss_coordinates_still() {
    check_stage_rows(crate::world::shader_layers::StageRole::Diffuse);
}

fn check_stage_rows(role: crate::world::shader_layers::StageRole) {
    use crate::world::scene::MaterialImages;
    use crate::world::shader_layers::{STAGE_CUBE, StageCoords, StageImages, StageRole, StageSlot};
    use p2_assets::combiner::{Combine, Stage, StageProgram};

    let mut images = Assets::<Image>::default();
    let (base, sky, ripple, rows) = (images.add(Image::default()), images.add(Image::default()), images.add(Image::default()), images.add(Image::default()));
    let step = |slot, coords, uv| Stage {
        texture: Some(StageSlot { slot, coords, uv, size: [256.0; 2] }),
        color: Combine::PASS,
        alpha: Combine::PASS,
    };
    let pan = UvModifier::Panner { direction: [1.0, 0.0], rate: 1.0 };
    let (fixed, cube, branch) = match role {
        StageRole::Specular => (step(STAGE_CUBE, StageCoords::WorldEnvMap, Vec::new()), Some(sky), Vec::new()),
        StageRole::Diffuse => (step(1, StageCoords::Inherited, Vec::new()), None, vec![pan]),
    };
    let stages = vec![fixed, step(1, StageCoords::Inherited, vec![pan])];
    let inputs = StageImages {
        role,
        program: StageProgram { stages, factor: None },
        textures: vec![ripple],
        cube,
        vertex_opacity: false,
        glow_mask: false,
    };
    let state = p2_assets::RenderState { uv: branch, ..Default::default() };
    let found = MaterialImages { image: base.clone(), stages: Some(inputs.into()), state, ..Default::default() };
    let section = SectionView::textured(Handle::default(), Some(found));
    let mut store = Assets::<LightmappedMaterial>::default();
    let id = store.add(LightmappedMaterial { base: StandardMaterial::default(), extension: BakedLight::new(&section.layers) }).id();
    let mut animated = AnimatedMaterials::default();
    animated.watch(MaterialId::Lightmapped(id), &section, Some(&base));
    let [(_, moving @ Moving::Stages(_))] = animated.watched.as_slice() else { panic!("expected only stage motion") };
    let mut texels = [[0.0; 4]; MOVING_TEXELS];
    for (time, advances) in [(0.25, true), (0.25, false), (0.5, true)] {
        let mut changed = false;
        let row = RowSink { image: &rows, row: 1, texels: &mut texels, changed: &mut changed };
        assert!(write_moving(&mut store, id, moving, time, &images, Some(row)));
        assert_eq!(changed, advances);
        for at in [BASE_TEXEL, STAGE_TEXEL] {
            assert_eq!(texels[at], Vec4::X.to_array());
            assert_eq!(texels[at + 1], Vec4::Y.to_array());
        }
        assert_eq!(texels[STAGE_TEXEL + 2], panned_u(time));
    }
    assert!(write_moving(&mut store, id, moving, 0.75, &images, None));
    let after = store.get(id).unwrap();
    assert_eq!(after.base.uv_transform, Affine2::IDENTITY);
    assert_eq!(after.extension.layers.stages[0].u, Vec4::X);
    assert_eq!(after.extension.layers.stages[1].u.to_array(), panned_u(0.75));
}

#[test]
fn a_mapped_glow_moves_its_own_image_and_keeps_the_lightmapped_floor_still() {
    use crate::world::scene::MaterialImages;
    use p2_assets::RenderState;

    let mut images = Assets::<Image>::default();
    let (base, glow, rows) = (images.add(Image::default()), images.add(Image::default()), images.add(Image::default()));
    let floor = |rate| {
        let state = RenderState { glow_uv: vec![UvModifier::Panner { direction: [1.0, 0.0], rate }], ..Default::default() };
        let found = MaterialImages { image: base.clone(), glow: Some(glow.clone()), state, ..Default::default() };
        SectionView::textured(Handle::default(), Some(found))
    };
    let section = floor(1.0);
    assert_eq!(section.layers.params.detail.z, 2.0);
    assert_ne!(section.layers.key(), floor(0.5).layers.key());
    let mut store = Assets::<LightmappedMaterial>::default();
    let id = store.add(LightmappedMaterial { base: StandardMaterial::default(), extension: BakedLight::new(&section.layers) }).id();
    let material = MaterialId::Lightmapped(id);
    let mut animated = AnimatedMaterials::default();
    animated.watch(material, &section, Some(&base));
    let [(_, moving @ Moving::Secondary { image, .. })] = animated.watched.as_slice() else { panic!("expected only glow motion") };
    assert_eq!(*image, glow.id());

    let mut texels = [[0.0; 4]; MOVING_TEXELS];
    for (time, advances) in [(0.25, true), (0.25, false), (0.5, true)] {
        let mut changed = false;
        let row = RowSink { image: &rows, row: 1, texels: &mut texels, changed: &mut changed };
        assert!(write_moving(&mut store, id, moving, time, &images, Some(row)));
        assert_eq!(changed, advances);
        assert_eq!(texels[BASE_TEXEL], Vec4::X.to_array());
        assert_eq!(texels[BASE_TEXEL + 1], Vec4::Y.to_array());
        assert_eq!(texels[SECONDARY_TEXEL], panned_u(time));
    }
    assert!(write_moving(&mut store, id, moving, 0.75, &images, None));
    let after = store.get(id).unwrap();
    assert_eq!(after.base.uv_transform, Affine2::IDENTITY);
    assert_eq!(after.extension.layers.secondary_u.to_array(), panned_u(0.75));
    animated.forget(material);
    assert!(animated.watched.is_empty());
}

#[test]
fn a_flat_reflection_divides_by_its_own_rows_beside_a_scaled_base() {
    use crate::world::scene::MaterialImages;
    use p2_assets::{RenderState, TexCoordCount};
    use p2_bevy_assets::library::{SpecularCoords, SpecularMode, SpecularParams};

    const U: [f32; 4] = [0.5, 0.0, 0.25, 0.25];
    const V: [f32; 4] = [0.0, 0.75, -0.5, 0.5];
    let mut images = Assets::<Image>::default();
    let (base, shine, rows) = (images.add(Image::default()), images.add(Image::default()), images.add(Image::default()));
    let planes = [[2.0, 0.0, 1.0, 0.0], [0.0, 3.0, 2.0, 0.0], [1.0, -2.0, 4.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
    let state = RenderState {
        uv: vec![UvModifier::Scaler { scale: [0.5, 0.25], offset: [0.0; 2] }],
        specular_uv: vec![UvModifier::Matrix { planes }, UvModifier::Projected { count: TexCoordCount::Three }],
        ..Default::default()
    };
    let params = SpecularParams { mode: SpecularMode::Add, world: false, constant: 1.0, coords: SpecularCoords::BaseUv };
    let found = MaterialImages { image: base.clone(), specular: Some((shine.clone(), params)), state, ..Default::default() };
    let section = SectionView::textured(Handle::default(), Some(found));
    let mut store = Assets::<MeshLitMaterial>::default();
    let id = store.add(MeshLitMaterial { base: StandardMaterial::default(), extension: DynamicLit::new(&section.layers) }).id();
    let mut animated = AnimatedMaterials::default();
    animated.watch(MaterialId::MeshLit(id), &section, Some(&base));
    let [(_, Moving::Uv { .. }), (_, Moving::Secondary { image, .. })] = animated.watched.as_slice() else { panic!("expected the base and the reflection") };
    assert_eq!(*image, shine.id());

    let mut texels = [[0.0; 4]; MOVING_TEXELS];
    for (_, moving) in &animated.watched {
        let row = RowSink { image: &rows, row: 1, texels: &mut texels, changed: &mut false };
        assert!(write_moving(&mut store, id, moving, 0.0, &images, Some(row)));
    }
    assert_eq!(texels[BASE_TEXEL..STAGE_TEXEL], [[2.0, 0.0, 0.0, 0.0], [0.0, 4.0, 0.0, 0.0], U, V]);
    let shared = store.get(id).unwrap();
    assert_eq!((shared.extension.layers.moving_row, shared.base.uv_transform), (1, Affine2::IDENTITY));

    for (_, moving) in &animated.watched {
        assert!(write_moving(&mut store, id, moving, 0.0, &images, None));
    }
    let own = store.get(id).unwrap();
    let layers = &own.extension.layers;
    assert_eq!((layers.moving_row, layers.secondary_u.to_array(), layers.secondary_v.to_array()), (0, U, V));
    assert_eq!((own.base.uv_transform, layers.base_u, layers.base_v), (Affine2::from_scale(Vec2::new(2.0, 4.0)), Vec4::ZERO, Vec4::ZERO));
}

#[test]
fn a_masked_material_keeps_its_written_moves() {
    let mut store = Assets::<MeshLitMaterial>::default();
    let masked = StandardMaterial { alpha_mode: AlphaMode::Mask(0.5), ..StandardMaterial::default() };
    let id = store.add(MeshLitMaterial { base: masked, extension: DynamicLit::default() }).id();
    let mut texels = [[0.0; 4]; MOVING_TEXELS];

    assert!(!write(&mut store, id, &Handle::default(), &mut texels, 0.25));
    let drawn = store.get(id).expect("the material stays");
    assert_eq!(drawn.extension.layers.moving_row, 0);
    assert_eq!(drawn.base.uv_transform.translation.x, panned_u(0.25)[2]);
}

#[test]
fn a_lightmapped_material_reads_its_rows_only_while_no_pass_cuts_its_base() {
    for (alpha_mode, rows) in [(AlphaMode::Opaque, true), (AlphaMode::Multiply, true), (AlphaMode::Blend, false), (AlphaMode::Mask(0.5), false), (AlphaMode::Add, false)] {
        let mut store = Assets::<LightmappedMaterial>::default();
        let base = StandardMaterial { alpha_mode, ..StandardMaterial::default() };
        let id = store.add(LightmappedMaterial { base, extension: BakedLight::default() }).id();
        let mut texels = [[0.0; 4]; MOVING_TEXELS];
        assert_eq!(write(&mut store, id, &Handle::default(), &mut texels, 0.25), rows, "{alpha_mode:?}");
        let drawn = store.get(id).expect("the material stays");
        assert_eq!(drawn.extension.layers.moving_row, u32::from(rows), "{alpha_mode:?}");
        let bound_x = if rows { 0.0 } else { panned_u(0.25)[2] };
        assert_eq!(drawn.base.uv_transform.translation.x, bound_x, "{alpha_mode:?}");
    }
    assert!(unmasked(AlphaMode::Blend) && !unmasked(AlphaMode::Mask(0.5)));
}

#[test]
fn a_dividing_base_keeps_an_identity_transform_and_hands_its_rows_to_the_layers() {
    let (u, v) = (Vec4::new(4.0, 0.0, 0.0, 0.0), Vec4::new(0.0, 0.0, 0.0, 2.0));
    assert_eq!(base_transform(u, v), (Affine2::IDENTITY, (u, v)));
}

#[test]
fn an_affine_base_becomes_the_bound_transform_with_no_layer_rows() {
    let (u, v) = (Vec4::new(2.0, 0.0, 0.25, 0.0), Vec4::new(0.0, 3.0, 0.5, 0.0));
    let (transform, rows) = base_transform(u, v);
    assert_eq!(transform.transform_point2(Vec2::new(1.0, 1.0)), Vec2::new(2.25, 3.5));
    assert_eq!(rows, (Vec4::ZERO, Vec4::ZERO));
}

#[test]
fn a_moved_affine_base_without_shared_rows_leaves_the_layer_rows_zero() {
    let mut store = Assets::<MeshLitMaterial>::default();
    let id = store.add(MeshLitMaterial { base: StandardMaterial::default(), extension: DynamicLit::default() }).id();
    assert!(write_moving(&mut store, id, &panned(), 0.25, &Assets::default(), None));
    let drawn = store.get(id).expect("the material stays");
    assert_eq!(drawn.base.uv_transform.translation.x, panned_u(0.25)[2]);
    assert_eq!((drawn.extension.layers.base_u, drawn.extension.layers.base_v), (Vec4::ZERO, Vec4::ZERO));
}

#[test]
fn live_tint_scales_the_outer_color_of_a_fade_before_sampling() {
    use p2_assets::{Fade, FadeKind};

    let fade = Fade { color1: [0; 4], color2: [255; 4], period: 1.0, phase: 0.0, kind: FadeKind::Linear };
    let layer = FadeLayer { fade, outer: Some([128, 255, 255, 128]) };
    let expected = FadeLayer { fade, outer: Some([64, 32, 255, 64]) };
    for seconds in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let color = skin_color([0; 4], [128, 32, 255, 128], Some(layer), seconds).to_linear();
        let wanted = crate::world::scene::linear_tint(Some(expected.color(seconds)));
        assert_eq!([color.red, color.green, color.blue, color.alpha], wanted);
    }
}

fn switching_section(base: &Handle<Image>, film: &Handle<Image>) -> SectionView {
    let mut section = staged_section(base, film);
    section.layers.params.mark_switchable();
    section
}

fn staged_section(base: &Handle<Image>, film: &Handle<Image>) -> SectionView {
    use crate::world::scene::MaterialImages;
    use crate::world::shader_layers::{StageCoords, StageImages, StageRole, StageSlot};
    use p2_assets::combiner::{Combine, Stage, StageProgram};

    let pan = vec![UvModifier::Panner { direction: [1.0, 0.0], rate: 1.0 }];
    let texture = Some(StageSlot { slot: 1, coords: StageCoords::Inherited, uv: pan.clone(), size: [64.0; 2] });
    let stages = StageImages {
        role: StageRole::Diffuse,
        program: StageProgram { stages: vec![Stage { texture, color: Combine::PASS, alpha: Combine::PASS }], factor: None },
        textures: vec![film.clone()],
        cube: None,
        vertex_opacity: false,
        glow_mask: false,
    };
    let skin = Some(SkinColor { color: [107, 57, 178, 215], ..Default::default() });
    let mut section = SectionView::textured(Handle::default(), Some(MaterialImages { image: base.clone(), stages: Some(stages.into()), skin, ..Default::default() }));
    section.layers.stages.as_mut().expect("the stages").outer_uv = pan;
    section
}

fn canvas_material(app: &mut App, section: &SectionView) -> Handle<BlendedMaterial> {
    let mut stores = bevy::ecs::system::SystemState::<ActorMaterials>::new(app.world_mut());
    let SectionMaterial::Blended(handle) = stores.get_mut(app.world_mut()).unwrap().material(ActorLook::Canvas, section) else { panic!("a switching section draws its layers") };
    handle
}

fn aliased_copies(app: &mut App, start: &Handle<BlendedMaterial>, section: &SectionView) -> (Handle<ActorLitMaterial>, Handle<BlendedMaterial>) {
    let world = app.world_mut();
    let drawn = world.resource::<Assets<BlendedMaterial>>().get(start).unwrap().clone();
    let lit = world.resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base: drawn.base.clone(), extension: HardwareLighting::new(&section.layers) });
    let tinted = world.resource_mut::<Assets<BlendedMaterial>>().add(drawn);
    let mut animated = world.resource_mut::<AnimatedMaterials>();
    for copy in [MaterialId::ActorLit(lit.id()), MaterialId::Blended(tinted.id())] {
        animated.alias(MaterialId::Blended(start.id()), copy);
    }
    (lit, tinted)
}

#[test]
fn retired_materials_leave_every_table_once_and_a_survivor_still_switches() {
    let mut app = view_app();
    app.update();
    let [base, film] = [(); 2].map(|()| app.world_mut().resource_mut::<Assets<Image>>().add(Image::default()));
    let section = switching_section(&base, &film);
    let [start, survivor] = [(); 2].map(|()| canvas_material(&mut app, &section));
    let (lit, tinted) = aliased_copies(&mut app, &start, &section);
    let ids = [MaterialId::Blended(start.id()), MaterialId::ActorLit(lit.id()), MaterialId::Blended(tinted.id()), MaterialId::Blended(survivor.id())];
    app.world_mut().resource_mut::<AnimatedMaterials>().rows.extend(ids.into_iter().zip(0..));
    let check = |app: &App, kept: &[MaterialId], freed: &[u32]| {
        let animated = app.world().resource::<AnimatedMaterials>();
        let kept: FxHashSet<MaterialId> = kept.iter().copied().collect();
        assert!(animated.stage_bases.keys().copied().collect::<FxHashSet<_>>() == kept);
        assert!(animated.fixed_skins.keys().copied().collect::<FxHashSet<_>>() == kept);
        assert!(animated.watched.iter().map(|(id, _)| *id).collect::<FxHashSet<_>>() == kept);
        assert_eq!(animated.watched.len(), 2 * kept.len(), "the base and the stage both move");
        assert!(animated.rows.keys().copied().collect::<FxHashSet<_>>() == kept);
        let mut free = animated.free_rows.clone();
        free.sort_unstable();
        assert_eq!(free, freed);
    };
    app.update();
    check(&app, &ids, &[]);
    drop(start);
    app.update();
    check(&app, &ids[1..], &[0]);
    drop((lit, tinted));
    app.update();
    check(&app, &ids[3..], &[0, 1, 2]);

    let texture = |app: &App| app.world().resource::<Assets<BlendedMaterial>>().get(&survivor).unwrap().base.base_color_texture.clone();
    assert_eq!(texture(&app), None);
    let now = SectionView::textured(Handle::default(), None);
    restyle_switched(app.world_mut(), &[(base.id(), SwitchedLook { was: section, now })].into());
    assert_eq!(texture(&app), Some(base));
    assert!(app.world().resource::<AnimatedMaterials>().skin(ids[3]).is_some());
    drop(survivor);
    app.update();
    check(&app, &[], &[0, 1, 2, 3]);
}

fn cutout_section(base: &Handle<Image>, film: &Handle<Image>) -> SectionView {
    SectionView { alpha_mode: AlphaMode::Mask(0.5), ..staged_section(base, film) }
}

#[test]
fn only_a_switch_or_a_cutout_keeps_the_flat_image_its_stages_replaced() {
    let [base, film] = [1, 2].map(|id| Handle::Uuid(bevy::asset::uuid::Uuid::from_u128(id), std::marker::PhantomData));
    let id = MaterialId::Blended(Handle::<BlendedMaterial>::default().id());
    let mut animated = AnimatedMaterials::default();
    let mut kept = |section: &SectionView, image: Option<&Handle<Image>>| {
        animated.watch(id, section, image);
        let kept = animated.stage_base(id).cloned();
        animated.forget(id);
        assert!(animated.stage_base(id).is_none());
        kept
    };
    let cutout = cutout_section(&base, &film);
    assert_eq!(kept(&cutout, Some(&base)), Some(base.clone()));
    assert_eq!(kept(&switching_section(&base, &film), Some(&base)), Some(base.clone()));
    assert_eq!(kept(&cutout, None), None);
    for alpha_mode in [AlphaMode::Opaque, AlphaMode::Blend, AlphaMode::Mask(2.0)] {
        assert_eq!(kept(&SectionView { alpha_mode, ..cutout.clone() }, Some(&base)), None, "{alpha_mode:?}");
    }
    let mut flat = cutout;
    flat.layers.stages = None;
    assert_eq!(kept(&flat, Some(&base)), None);
}

#[test]
fn an_image_is_freed_after_the_last_material_that_could_switch_from_it() {
    check_image_lifetime(switching_section);
}

#[test]
fn a_cutout_image_is_freed_after_the_last_material_that_casts_through_it() {
    check_image_lifetime(cutout_section);
}

fn check_image_lifetime(section_of: fn(&Handle<Image>, &Handle<Image>) -> SectionView) {
    let mut app = view_app();
    app.update();
    let [base, film] = [(); 2].map(|()| app.world_mut().resource_mut::<Assets<Image>>().add(Image::default()));
    let section = section_of(&base, &film);
    let start = canvas_material(&mut app, &section);
    let copies = aliased_copies(&mut app, &start, &section);
    let image = base.id();
    drop((base, film, section));
    let update = |app: &mut App| {
        app.update();
        app.update();
        app.world().resource::<Assets<Image>>().contains(image)
    };
    assert!(update(&mut app));
    drop(start);
    assert!(update(&mut app));
    drop(copies);
    assert!(!update(&mut app));
}
