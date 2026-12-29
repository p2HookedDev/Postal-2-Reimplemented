use p2_assets::combiner::{Combine, Stage};

use super::*;

fn staged(count: usize) -> Staged {
    let stage = Stage { texture: None, color: Combine::PASS, alpha: Combine::PASS };
    let program = StageProgram { stages: vec![stage; count], factor: None };
    Staged { images: Arc::new(StageImages { role: StageRole::Diffuse, program, textures: Vec::new(), cube: None, vertex_opacity: false, glow_mask: false }), outer_uv: Vec::new(), inherited: StageCoords::Inherited, tint: [1.0; 4] }
}

#[test]
fn a_cached_detail_layer_takes_current_settings_when_it_is_bound() {
    use crate::world::mesh_light::DynamicLit;
    let mut section = Layers::new(Some(Handle::default()), 0.5, None, Vec::new(), false);
    section.params.detail = Vec4::new(0.5, 2.0, 3.0, 1.0);
    let quality = p2_bevy_assets::texture_quality();
    let bound = DynamicLit::new(&section);
    assert_eq!(bound.layers.detail, Vec4::new(0.5, quality.detail_mip_bias, 3.0, f32::from(u8::from(quality.detail_textures))));
    assert_eq!(section.params.detail, Vec4::new(0.5, 2.0, 3.0, 1.0));
}

#[test]
fn the_detail_binding_distinguishes_a_missing_image_from_zero_scale() {
    use crate::world::mesh_light::DynamicLit;
    let section = Layers::new(Some(Handle::default()), 0.0, None, Vec::new(), false);
    let mut surface = DynamicLit::new(&section);
    assert!(surface.detail.is_some());
    assert_eq!((surface.layers.detail.x, surface.layers.detail.w), (0.0, 1.0));
    let mut quality = p2_bevy_assets::TextureQuality::default();
    for enabled in [false, true] {
        quality.detail_textures = enabled;
        surface.layers.set_detail_quality(quality);
        assert_eq!((surface.layers.detail.x, surface.layers.detail.w), (0.0, f32::from(u8::from(enabled))));
    }
    let bare = surface.with_images(&Layers::default());
    assert!(bare.detail.is_none());
    assert_eq!(bare.layers.detail.w, 0.0);
}

#[test]
fn a_shader_lights_at_1x_only_when_its_diffuse_fills_every_stage() {
    let lit = |flag: Option<bool>, count: usize| {
        let state = RenderState { static_light_1x: flag, ..RenderState::default() };
        Layers::for_state(None, None, &state).with_stages(staged(count)).params.flags
    };
    assert_eq!(lit(Some(true), MAX_STAGES), 1);
    assert_eq!(lit(Some(true), MAX_STAGES - 1), 0);
    assert_eq!(lit(Some(false), MAX_STAGES), 0);
    assert_eq!(lit(None, MAX_STAGES), 0);
}

#[test]
fn an_unmasked_self_lit_choice_skips_even_a_full_set_of_lighting_stages() {
    let state = RenderState { unlit: true, static_light_1x: Some(true), ..Default::default() };
    let layers = Layers::for_state(None, None, &state);
    assert_eq!(layers.params.flags, LIGHT_UNLIT);
    assert_eq!(layers.with_stages(staged(MAX_STAGES)).params.flags, LIGHT_UNLIT);
    let masked = RenderState { unlit: false, glow_from_base: Some(p2_assets::GlowMask::BaseAlpha), ..state };
    let layers = Layers::for_state(None, None, &masked);
    assert_eq!((layers.params.flags, layers.params.detail.z), (0, 3.0));
}

#[test]
fn switching_preserves_the_lighting_of_full_and_short_programs() {
    for (unlit, full, short) in [(true, LIGHT_UNLIT, LIGHT_UNLIT), (false, LIGHT_1X, 0)] {
        let state = RenderState { switch: Some(1), unlit, static_light_1x: Some(true), ..Default::default() };
        let layers = Layers::for_state(None, None, &state).with_stages(staged(MAX_STAGES));
        assert_eq!(layers.params.flags, SWITCHABLE | full);
        assert_eq!(layers.with_stages(staged(MAX_STAGES - 1)).params.flags, SWITCHABLE | short);
    }
}

#[test]
fn only_mesh_uvs_use_the_flat_reflection_divisor() {
    let scroll = UvModifier::Panner { direction: [0.0, 1.0], rate: 0.25 };
    let divide = UvModifier::Projected { count: p2_assets::TexCoordCount::Three };
    let layers = |coords| {
        let params = SpecularParams { coords, mode: p2_bevy_assets::library::SpecularMode::Add, world: false, constant: 1.0 };
        Layers::new(None, 0.0, Some((Handle::default(), params)), vec![scroll, divide], false)
    };
    assert_eq!(layers(SpecularCoords::BaseUv).secondary_uv, [scroll, divide]);
    assert_eq!(layers(SpecularCoords::EnvMap).secondary_uv, [scroll]);
    assert!(layers(SpecularCoords::Cube).secondary_uv.is_empty());
}

#[test]
fn a_staged_reflection_leaves_vertex_alpha_diffuse_tint_and_glow_alone() {
    use p2_bevy_assets::library::SpecularMode;
    let state = RenderState {
        shader_opacity: true,
        static_light_1x: Some(true),
        glow_from_base: Some(p2_assets::GlowMask::BaseAlpha),
        ..RenderState::default()
    };
    let params = SpecularParams { mode: SpecularMode::GlowAlpha, world: false, constant: 1.0, coords: SpecularCoords::BaseUv };
    let plain = Layers::for_state(None, Some((Handle::default(), params)), &state);
    let mut reflection = staged(MAX_STAGES);
    Arc::make_mut(&mut reflection.images).role = StageRole::Specular;
    let reflected = plain.clone().with_stages(reflection);
    let diffuse = plain.with_stages(staged(MAX_STAGES));
    let colors = [[0.3, 0.4, 0.5, 0.1]];
    let mesh = StaticMesh::default();
    let material = StandardMaterial {
        base_color_texture: Some(Handle::default()),
        base_color: Color::linear_rgba(0.1, 0.2, 0.3, 0.4),
        ..Default::default()
    };
    let held = reflected.lit(material.clone());
    assert_eq!(held.base_color_texture, material.base_color_texture);
    assert_eq!(held.base_color, material.base_color);
    assert!(matches!(reflected.vertex_colors(&colors, &mesh), Cow::Borrowed(_)));
    assert!(reflected.flat_specular.is_none() && reflected.specular.is_none());
    assert_eq!(reflected.params.stage_role(), Some(StageRole::Specular));
    assert_eq!((reflected.params.flags, reflected.params.detail.z, reflected.params.specular.x), (0, 3.0, 4.0));
    assert_eq!(diffuse.params.stage_role(), Some(StageRole::Diffuse));
    assert!(diffuse.lit(material).base_color_texture.is_none());
    assert!(matches!(diffuse.vertex_colors(&colors, &mesh), Cow::Owned(_)));
    assert_eq!((diffuse.params.flags, diffuse.params.detail.z), (1, 0.0));
}

#[test]
fn stage_coordinates_keep_their_shader_codes() {
    use StageCoords::{CameraEnvMap, Inherited, Stream, WorldEnvMap};
    let codes = [Inherited, Stream(0), Stream(1), Stream(7), CameraEnvMap, WorldEnvMap].map(StageCoords::code);
    assert_eq!(codes, [0, 0, 1, 1, 2, 3]);
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(StageData as "StageData" in crate::gpu::shaders::LAYER_TYPES_FILE, { ops, args, u, v });
    shader_layout!(DecorationParams as "DecorationParams" in crate::gpu::shaders::LAYER_TYPES_FILE, { color, enabled, fadeout_radius });
    shader_layout!(ShaderLayers as "ShaderLayers" in crate::gpu::shaders::LAYER_TYPES_FILE, { detail, specular, secondary_u, secondary_v, blend, decoration, stage_count, moving_row, flags, blend_cutoff, factor, base_u, base_v, stages });
}
