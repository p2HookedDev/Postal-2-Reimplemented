use super::*;
use crate::walked_material_class;

#[test]
fn scripted_textures_and_cubemaps_are_walked_classes() {
    assert!(walked_material_class("ScriptedTexture") && walked_material_class("cubemap"));
    assert_eq!(MaterialClass::ScriptedTexture.kind(), Some(MaterialKind::Texture));
    assert!(!walked_material_class("ShadowBitmapMaterial"));
}

#[test]
fn panner_offset_wraps() {
    let panner = UvModifier::Panner { direction: [0.0, 1.0], rate: 0.5 };
    let m = panner.matrix(3.0, [256.0, 256.0]);
    assert!(m[0][2].abs() < 1e-6 && (m[1][2] - 0.5).abs() < 1e-6, "{m:?}");
}

#[test]
fn a_combiners_script_bytes_pick_its_ops_and_four_times_wins_over_two() {
    let ops = CombineOps::of_script(2, 3, true, [true, true]);
    assert_eq!(ops, CombineOps { color: ColorOperation::Multiply, alpha: AlphaOperation::Material1, invert_mask: true, modulate: 4 });
    assert_eq!(CombineOps::of_script(2, 0, false, [true, false]).modulate, 2);
}

#[test]
fn combiner_texels() {
    let ops = |color, alpha, invert_mask, modulate| CombineOps { color: ColorOperation::from_byte(color), alpha: AlphaOperation::from_byte(alpha), invert_mask, modulate };
    let (a, b) = ([100, 200, 0, 255], [128, 128, 255, 51]);
    assert_eq!(ops(2, 1, false, 2).texel(a, b, None), [100, 201, 0, 51]);
    assert_eq!(ops(5, 0, true, 1).texel(a, b, Some([0, 0, 0, 255])), [100, 200, 0, 0]);
    assert_eq!(ops(5, 0, false, 1).texel(a, b, Some([0, 0, 0, 255])), [128, 128, 255, 255]);
    assert_eq!(ops(4, 4, false, 1).texel(a, b, None), [28, 0, 255, 51]);
    let mask = Some([70, 40, 30, 0]);
    assert_eq!(ops(6, 0, false, 1).texel(a, b, mask), [148, 168, 255, 0]);
    assert_eq!(ops(7, 0, false, 1).texel(a, b, mask), [100, 200, 0, 0]);
    assert_eq!(ops(5, 0, true, 1).texel(a, b, None), [128, 128, 255, 255]);
}

#[test]
fn a_linear_fade_runs_from_color1_to_color2_and_back() {
    let fade = Fade { color1: [255, 0, 0, 255], color2: [0, 0, 255, 255], period: 2.0, phase: 0.0, kind: FadeKind::Linear };
    assert_eq!(fade.color(0.0), [255, 0, 0, 255]);
    assert_eq!(fade.color(1.0), [128, 0, 128, 255]);
    assert_eq!(fade.color(2.0), [0, 0, 255, 255]);
    assert_eq!(fade.color(3.0), [128, 0, 128, 255]);
    assert_eq!(fade.color(3.99), [254, 0, 1, 255]);
}

#[test]
fn a_sinusoidal_fade_takes_four_periods_per_swing_and_other_kinds_hold_color1() {
    let fade = Fade { color1: [255; 4], color2: [0; 4], period: 1.0, phase: 1.0, kind: FadeKind::Sinusoidal };
    assert_eq!(fade.color(-1.0), [255; 4]);
    assert_eq!(fade.color(1.0), [0; 4]);
    assert_eq!(fade.color(0.0), [128; 4]);
    assert_eq!(Fade { kind: FadeKind::Other, ..fade }.color(1.0), [255; 4]);
}

#[test]
fn a_fade_multiplies_the_color_above_it() {
    let fade = Fade { color1: [255; 4], color2: [255; 4], period: 1.0, phase: 0.0, kind: FadeKind::Linear };
    assert_eq!(FadeLayer { fade, outer: Some([128, 255, 0, 255]) }.color(0.5), [128, 255, 0, 255]);
}

#[test]
fn colors_multiply() {
    let mut state = RenderState::default();
    state.multiply_color([255, 128, 0, 255]);
    state.multiply_color([128, 255, 255, 255]);
    assert_eq!(state.color, Some([128, 128, 0, 255]));
}

#[test]
fn rotator_turns_around_pivot() {
    let rotator = UvModifier::Rotator { rotation: [0, 16384, 0], kind: TexRotation::Fixed, offset: [128.0, 128.0] };
    let m = rotator.matrix(0.0, [256.0, 256.0]);
    let (u, v) = (1.0, 0.5);
    let (u, v) = (m[0][0] * u + m[0][1] * v + m[0][2], m[1][0] * u + m[1][1] * v + m[1][2]);
    assert!((u - 0.5).abs() < 1e-5 && (v - 1.0).abs() < 1e-5, "{u} {v}");
}

#[test]
fn oscillating_rotator_swings_by_its_amplitude() {
    let kind = TexRotation::Oscillating { rate: [0, 16384, 0], amplitude: [0, 16384, 0], phase: [0; 3] };
    let swinging = UvModifier::Rotator { rotation: [0; 3], kind, offset: [128.0, 128.0] };
    let turned = UvModifier::Rotator { rotation: [0, 16384, 0], kind: TexRotation::Fixed, offset: [128.0, 128.0] };
    let (a, b) = (swinging.matrix(65535.0 / 65536.0, [256.0; 2]), turned.matrix(0.0, [256.0; 2]));
    assert!(a.iter().flatten().zip(b.iter().flatten()).all(|(x, y)| (x - y).abs() < 1e-3), "{a:?} {b:?}");
}

fn drawn([u, v]: [[f32; 4]; 2], [s, t]: [f32; 2]) -> [f32; 2] {
    let divisor = 1.0 + u[3] * s + v[3] * t;
    [(u[0] * s + u[1] * t + u[2]) / divisor, (v[0] * s + v[1] * t + v[2]) / divisor]
}

#[test]
fn scalers_divide_each_axis_and_offset_in_material_texels() {
    let repeat = UvModifier::Scaler { scale: [0.5, 0.25], offset: [-32.0, 64.0] };
    let rows = repeat.matrix(0.0, [256.0, 2048.0]);
    assert_eq!(rows, [[2.0, 0.0, -0.125], [0.0, 4.0, 0.03125], [0.0, 0.0, 1.0]]);
    let stretch = UvModifier::Scaler { scale: [-2.0, 7.0], offset: [-224.0, 0.0] };
    assert_eq!(stretch.matrix(0.0, [256.0, 2048.0]), [[-0.5, 0.0, -0.875], [0.0, 1.0 / 7.0, 0.0], [0.0, 0.0, 1.0]]);
    let missing = UvModifier::Scaler { scale: [0.0, 0.5], offset: [0.0; 2] };
    assert_eq!(missing.matrix(0.0, [0.0; 2]), [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 1.0]]);
}

#[test]
fn a_texture_matrix_carries_its_fourth_coordinate_through_a_scaler_to_the_next_matrix() {
    let outer = UvModifier::Matrix { planes: [
        [1.0, 0.0, 0.0, 2.0],
        [0.0, 1.0, 0.0, 1.0],
        [0.25, -0.5, 1.0, 3.0],
        [7.0, -3.0, 0.0, 1.0],
    ] };
    let inner = UvModifier::Matrix { planes: [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [1.0, -2.0, 0.0, 1.0],
    ] };
    let scaler = UvModifier::Scaler { scale: [2.0, 0.5], offset: [0.0; 2] };
    let size = [64.0; 2];
    assert!(!outer.changes_with_time());
    assert_eq!(outer.matrix(0.0, size), [[1.0, 0.0, 0.25], [0.0, 1.0, -0.5], [0.0, 0.0, 1.0]]);
    assert_eq!(uv_matrix(&[outer, scaler, inner], 0.0, size), [[2.5, 1.0, 3.125], [-4.0, 0.0, -7.0], [0.0, 0.0, 1.0]]);
    let sample = |count| drawn(UvModifier::projected_rows(&[UvModifier::Projected { count }, outer], 0.0, size), [0.25, 0.5]);
    assert_eq!(sample(TexCoordCount::Three), [0.5, 0.0]);
    let [u, v] = sample(TexCoordCount::Four);
    assert!((u - 0.125).abs() <= f32::EPSILON && v == 0.0);
    let no_divisor = [UvModifier::Projected { count: TexCoordCount::Four }, scaler];
    assert_eq!(drawn(UvModifier::projected_rows(&no_divisor, 0.0, size), [0.5, 0.5]), [0.25, 1.0]);
}

#[test]
fn an_unprojected_chain_keeps_its_rows_and_no_divisor() {
    let modifiers = [UvModifier::Scaler { scale: [2.0, 3.0], offset: [0.25, 0.5] }];
    let [[a, b, c], [d, e, f], _] = uv_matrix(&modifiers, 0.0, [256.0; 2]);
    assert_eq!(UvModifier::projected_rows(&modifiers, 0.0, [256.0; 2]), [[a, b, c, 0.0], [d, e, f, 0.0]]);
}

#[test]
fn three_projected_coordinates_divide_by_the_third() {
    let rotator = UvModifier::Rotator { rotation: [4096, 8192, 2048], kind: TexRotation::Fixed, offset: [64.0, 32.0] };
    let modifiers = [UvModifier::Projected { count: TexCoordCount::Three }, rotator];
    let m = uv_matrix(&modifiers, 0.0, [256.0; 2]);
    let at = |row: [f32; 3], [s, t]: [f32; 2]| row[0] * s + row[1] * t + row[2];
    for uv in [[0.3, 0.7], [1.5, -0.25]] {
        let [s, t] = drawn(UvModifier::projected_rows(&modifiers, 0.0, [256.0; 2]), uv);
        let w = at(m[2], uv);
        assert!((s - at(m[0], uv) / w).abs() < 1e-4 && (t - at(m[1], uv) / w).abs() < 1e-4, "{s} {t}");
    }
}

#[test]
fn two_projected_coordinates_divide_u_by_v_and_drop_v() {
    let modifiers = [UvModifier::Projected { count: TexCoordCount::Two }, UvModifier::Scaler { scale: [0.5, 1.0], offset: [0.0, 128.0] }];
    let [s, t] = drawn(UvModifier::projected_rows(&modifiers, 0.0, [256.0; 2]), [0.3, 0.7]);
    assert!((s - 0.6 / 1.2).abs() < 1e-5 && t.abs() < 1e-6, "{s} {t}");
}

#[test]
fn the_outer_modifier_acts_first_for_noncommuting_transforms() {
    let repeat = UvModifier::Scaler { scale: [2.0, 0.5], offset: [-32.0, 64.0] };
    let scroll = UvModifier::Panner { direction: [1.0, 0.0], rate: 0.25 };
    let rows = |chain: [UvModifier; 2]| uv_matrix(&chain, 1.0, [256.0, 512.0]);
    assert_eq!(rows([repeat, scroll]), [[0.5, 0.0, 0.125], [0.0, 2.0, 0.125], [0.0, 0.0, 1.0]]);
    assert_eq!(rows([scroll, repeat]), [[0.5, 0.0, 0.0], [0.0, 2.0, 0.125], [0.0, 0.0, 1.0]]);
}

#[test]
fn a_rotation_out_of_the_texture_plane_feeds_the_moves_after_it() {
    let tilted = UvModifier::Rotator { rotation: [8192, 0, 0], kind: TexRotation::Fixed, offset: [0.0; 2] };
    let panned = UvModifier::Panner { direction: [1.0, 0.0], rate: 0.25 };
    let (m, w) = (uv_matrix(&[tilted, panned], 1.0, [256.0; 2]), tilted.matrix(0.0, [256.0; 2])[2]);
    let r = tilted.matrix(0.0, [256.0; 2])[0];
    assert!((0..3).all(|j| (m[0][j] - (r[j] + 0.25 * w[j])).abs() < 1e-5), "{m:?}");
}

#[test]
fn material_classes_have_unique_names_and_a_bounded_path_to_the_root() {
    use MaterialClass as Class;
    assert_eq!(Class::ALL.len(), 37);
    for &class in Class::ALL {
        let name = class.name().to_ascii_lowercase();
        assert_eq!(Class::from_name(&name), Some(class));
        let ancestors: Vec<_> = std::iter::successors(Some(class), |c| c.parent()).take(Class::ALL.len()).collect();
        assert_eq!(ancestors.last(), Some(&Class::Material));
        assert!(class.is_a(class));
        assert!(class.is_a(Class::Material));
    }
    assert!(Class::WetTexture.is_a(Class::Texture));
    assert!(Class::TexCoordSource.is_a(Class::Modifier));
    assert!(Class::MatTypeModifier.is_a(Class::Modifier));
    assert!(!Class::ShadowBitmapMaterial.is_a(Class::Texture));
    assert_eq!(Class::from_name("ModTexture"), None);
    assert!(!walked_material_class("ModTexture"));
}

#[test]
fn the_package_walker_distinguishes_unsupported_and_runtime_only_classes() {
    use MaterialClass as Class;
    let no_route = [
        Class::Material, Class::RenderedMaterial, Class::BitmapMaterial, Class::ConstantMaterial,
        Class::ShadowBitmapMaterial, Class::TerrainMaterial, Class::ParticleMaterial, Class::FractalTexture,
        Class::WaterTexture,
    ];
    for &class in Class::ALL {
        assert_eq!(walked_material_class(class.name()), !no_route.contains(&class), "{class:?}");
    }
    assert_eq!(Class::Cubemap.kind(), Some(MaterialKind::Cubemap));
    assert_eq!(Class::WetTexture.kind(), Some(MaterialKind::WetTexture));
    assert_eq!(Class::FluidTexture.kind(), Some(MaterialKind::Texture));
    assert_eq!(Class::TexMatrix.kind(), Some(MaterialKind::TexMatrix));
}
