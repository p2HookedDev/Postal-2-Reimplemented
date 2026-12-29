use super::*;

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
    uv_rows(&modifiers, seconds, [1.0, 1.0]).0.to_array()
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
