use p2_assets::combiner::{Combine, Stage};

use super::*;

fn staged(count: usize) -> Staged {
    let stage = Stage { texture: None, color: Combine::PASS, alpha: Combine::PASS };
    let program = StageProgram { stages: vec![stage; count], factor: None };
    Staged { images: Arc::new(StageImages { program, textures: Vec::new(), cube: None }), outer_uv: Vec::new(), tint: [1.0; 4] }
}

#[test]
fn a_shader_lights_at_1x_only_when_its_diffuse_fills_every_stage() {
    let lit = |flag: Option<bool>, count: usize| {
        let state = RenderState { static_light_1x: flag, ..RenderState::default() };
        Layers::for_state(None, None, &state).with_stages(staged(count)).params.static_light_1x
    };
    assert_eq!(lit(Some(true), MAX_STAGES), 1);
    assert_eq!(lit(Some(true), MAX_STAGES - 1), 0);
    assert_eq!(lit(Some(false), MAX_STAGES), 0);
    assert_eq!(lit(None, MAX_STAGES), 0);
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(StageData as "StageData" in crate::gpu::shaders::LAYER_TYPES_FILE, { ops, args, u, v });
    shader_layout!(ShaderLayers as "ShaderLayers" in crate::gpu::shaders::LAYER_TYPES_FILE, { detail, specular, specular_u, specular_v, blend, stage_count, moving_row, static_light_1x, factor, base_u, base_v, stages });
}
