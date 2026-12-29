use super::*;

fn evaluate<T>(program: &StageProgram<T>, texels: &[[f32; 4]], diffuse: [f32; 4]) -> [f32; 4] {
    let mut bound = program.stages.iter().enumerate().filter_map(|(i, stage)| stage.texture.as_ref().map(|_| texels[i]));
    program.evaluate(diffuse, |_| bound.next().unwrap())
}

fn ops(color: ColorOperation, alpha: AlphaOperation) -> CombineOps {
    CombineOps { color, alpha, invert_mask: false, modulate: 1 }
}

fn node(material1: Input<&'static str>, material2: Input<&'static str>, mask: Mask<&'static str>, ops: CombineOps) -> CombinerNode<&'static str> {
    CombinerNode { material1, material2, mask, ops }
}

fn textures(program: &StageProgram<&'static str>) -> Vec<Option<&'static str>> {
    program.stages.iter().map(|stage| stage.texture).collect()
}

const A: [f32; 4] = [0.2, 0.4, 0.6, 0.25];
const B: [f32; 4] = [0.5, 0.5, 0.5, 0.75];
const WHITE: [f32; 4] = [1.0; 4];

fn close(a: [f32; 4], b: [f32; 4]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5)
}

#[test]
fn two_bitmaps_draw_material1_first() {
    let program = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::None, ops(ColorOperation::Multiply, AlphaOperation::Mask))).unwrap();
    assert_eq!(textures(&program), [Some("a"), Some("b")]);
    assert!(close(evaluate(&program, &[A, B], WHITE), [0.1, 0.2, 0.3, 0.25]), "no mask keeps the first input's alpha");
}

#[test]
fn a_non_bitmap_material2_is_drawn_first() {
    let program = stage_program(&node(Input::Bitmap("a"), Input::Constant([255, 0, 0, 128]), Mask::None, ops(ColorOperation::Material1, AlphaOperation::Material2))).unwrap();
    assert_eq!(textures(&program), [None, Some("a")]);
    let out = evaluate(&program, &[WHITE, A], WHITE);
    assert!(close(out, [0.2, 0.4, 0.6, 128.0 / 255.0]), "{out:?}");
}

#[test]
fn modulate_flags_only_scale_multiply() {
    let mut four = ops(ColorOperation::Multiply, AlphaOperation::Mask);
    four.modulate = 4;
    let program = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::None, four)).unwrap();
    assert_eq!(program.stages[1].color.op, StageOp::Modulate4X);
    let mut add = ops(ColorOperation::Add, AlphaOperation::Mask);
    add.modulate = 4;
    let program = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::None, add)).unwrap();
    assert_eq!(program.stages[1].color.op, StageOp::Add);
}

#[test]
fn subtract_is_material2_minus_material1_in_either_order() {
    let subtract = ops(ColorOperation::Subtract, AlphaOperation::Mask);
    let plain = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::None, subtract)).unwrap();
    assert!(close(evaluate(&plain, &[A, B], WHITE), [0.3, 0.1, 0.0, 0.25]));
    let swapped = stage_program(&node(Input::Bitmap("a"), Input::Constant([128, 128, 128, 255]), Mask::None, subtract)).unwrap();
    let out = evaluate(&swapped, &[WHITE, A], WHITE);
    assert!(close(out, [128.0 / 255.0 - 0.2, 128.0 / 255.0 - 0.4, 0.0, 1.0]), "{out:?}");
}

#[test]
fn blend_with_a_separate_mask_takes_an_extra_stage() {
    let mut blend = ops(ColorOperation::AlphaBlendWithMask, AlphaOperation::Mask);
    let program = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::Other(Input::Bitmap("m")), blend)).unwrap();
    assert_eq!(textures(&program), [Some("a"), Some("m"), Some("b")]);
    let mask = [0.0, 0.0, 0.0, 0.25];
    assert!(close(evaluate(&program, &[A, mask, B], WHITE), [0.275, 0.425, 0.575, 0.25]));
    blend.invert_mask = true;
    let inverted = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::Other(Input::Bitmap("m")), blend)).unwrap();
    assert!(close(evaluate(&inverted, &[A, mask, B], WHITE), [0.425, 0.475, 0.525, 0.75]));
}

#[test]
fn vertex_color_mask_blends_by_diffuse_alpha_and_ignores_invert() {
    let mut blend = ops(ColorOperation::AlphaBlendWithMask, AlphaOperation::Mask);
    blend.invert_mask = true;
    let program = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::Other(Input::VertexColor), blend)).unwrap();
    assert_eq!(program.stages[1].color.op, StageOp::BlendDiffuseAlpha);
    assert!(close(evaluate(&program, &[A, B], [1.0, 1.0, 1.0, 1.0]), [0.5, 0.5, 0.5, 1.0]));
    assert!(close(evaluate(&program, &[A, B], [1.0, 1.0, 1.0, 0.0]), [0.2, 0.4, 0.6, 0.0]));
}

#[test]
fn inverted_mask_equal_to_material2_draws_it_first() {
    let mut blend = ops(ColorOperation::AlphaBlendWithMask, AlphaOperation::Mask);
    blend.invert_mask = true;
    let program = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::Material2, blend)).unwrap();
    assert_eq!(textures(&program), [Some("b"), Some("a")]);
    assert!(program.stages[0].alpha.arg1.complement);
    assert!(close(evaluate(&program, &[B, A], WHITE), [0.275, 0.425, 0.575, 0.25]), "lerp by 1 - b.alpha");
}

#[test]
fn mask_equal_to_the_last_input_reads_its_texture_alpha() {
    let blend = ops(ColorOperation::AlphaBlendWithMask, AlphaOperation::Mask);
    let program = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::Material2, blend)).unwrap();
    assert_eq!(program.stages[1].color.op, StageOp::BlendTextureAlpha);
    assert!(close(evaluate(&program, &[A, B], WHITE), [0.425, 0.475, 0.525, 0.75]));
}

#[test]
fn nested_combiners_chain_their_stages() {
    let add = ops(ColorOperation::Add, AlphaOperation::Add);
    let inner = node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::None, add);
    let outer = node(Input::Combiner(Box::new(inner)), Input::Bitmap("c"), Mask::None, add);
    let program = stage_program(&outer).unwrap();
    assert_eq!(textures(&program), [Some("a"), Some("b"), Some("c")]);
    let out = evaluate(&program, &[[0.1; 4], [0.2; 4], [0.3; 4]], WHITE);
    assert!(close(out, [0.6; 4]), "{out:?}");
}

#[test]
fn retail_errors() {
    let multiply = ops(ColorOperation::Multiply, AlphaOperation::Mask);
    assert_eq!(stage_program(&node(Input::Missing, Input::Bitmap("b"), Mask::None, multiply)), Err(CombinerError::NoMaterial1));
    assert_eq!(stage_program(&node(Input::VertexColor, Input::Constant([0; 4]), Mask::None, multiply)), Err(CombinerError::NoBitmap));
    let alpha_multiply = ops(ColorOperation::Multiply, AlphaOperation::Multiply);
    assert_eq!(stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::Other(Input::Bitmap("m")), alpha_multiply)), Err(CombinerError::MaskForAlphaOp));
    let two = node(Input::Constant([1; 4]), Input::Bitmap("b"), Mask::Other(Input::Constant([2; 4])), multiply);
    assert_eq!(stage_program(&two), Err(CombinerError::SecondConstant));
}

#[test]
fn a_mask_over_one_bitmap_replaces_only_its_alpha() {
    let program = stage_program(&node(Input::Bitmap("a"), Input::Missing, Mask::Other(Input::Bitmap("m")), ops(ColorOperation::Material1, AlphaOperation::Mask))).unwrap();
    assert_eq!(textures(&program), [Some("m"), Some("a")]);
    for diffuse in [WHITE, [0.5; 4]] {
        assert!(close(evaluate(&program, &[B, A], diffuse), [0.2, 0.4, 0.6, 0.75]));
    }
}

#[test]
fn a_vertex_mask_over_one_bitmap_supplies_its_alpha_once() {
    let program = stage_program(&node(Input::Bitmap("a"), Input::Missing, Mask::Other(Input::VertexColor), ops(ColorOperation::Material1, AlphaOperation::Mask))).unwrap();
    assert_eq!(textures(&program), [Some("a")]);
    for alpha in [0.0, 0.25, 0.5, 1.0] {
        assert!(close(evaluate(&program, &[A], [0.5, 0.5, 0.5, alpha]), [0.2, 0.4, 0.6, alpha]));
    }
}

#[test]
fn a_missing_material2_draws_material1_alone() {
    let program = stage_program(&node(Input::Bitmap("a"), Input::Missing, Mask::None, ops(ColorOperation::Material1, AlphaOperation::Add))).unwrap();
    assert_eq!(textures(&program), [Some("a")]);
    assert!(close(evaluate(&program, &[A], [1.0, 1.0, 1.0, 0.5]), [0.2, 0.4, 0.6, 0.75]));
}

#[test]
fn an_opacity_replaces_the_alpha_a_masked_blend_has_already_read() {
    let blend = ops(ColorOperation::AlphaBlendWithMask, AlphaOperation::Mask);
    let program = stage_program(&node(Input::Bitmap("a"), Input::Bitmap("b"), Mask::Other(Input::Bitmap("m")), blend)).unwrap();
    let texels = [A, [0.0, 0.0, 0.0, 0.25], B, [0.9, 0.8, 0.7, 0.6]];
    for (opacity, last, alpha) in [(Input::Bitmap("o"), Some("o"), 0.6), (Input::Constant([9, 8, 7, 51]), None, 0.2)] {
        let faded = program.clone().with_opacity(opacity).unwrap();
        assert_eq!(textures(&faded), [Some("a"), Some("m"), Some("b"), last]);
        for diffuse in [WHITE, [0.5; 4]] {
            let out = evaluate(&faded, &texels, diffuse);
            assert!(close(out, [0.275, 0.425, 0.575, alpha]), "{last:?}: {out:?}");
        }
    }
}

#[test]
fn an_opacity_shares_the_one_constant_with_the_combiner() {
    const TINT: [u8; 4] = [51, 102, 255, 204];
    let multiply = ops(ColorOperation::Multiply, AlphaOperation::Multiply);
    let tinted = stage_program(&node(Input::Bitmap("a"), Input::Constant(TINT), Mask::None, multiply)).unwrap();
    for (opacity, alpha) in [(Input::Bitmap("o"), 0.75), (Input::Constant(TINT), 0.8)] {
        let faded = tinted.clone().with_opacity(opacity).unwrap();
        assert_eq!(faded.factor, Some(TINT));
        let out = evaluate(&faded, &[WHITE, A, B], WHITE);
        assert!(close(out, [0.04, 0.16, 0.6, alpha]), "{out:?}");
    }
    assert_eq!(tinted.with_opacity(Input::Constant([51, 102, 255, 203])), Err(CombinerError::SecondConstant));
}

#[test]
fn a_zero_pass_factor_can_be_replaced_and_all_stages_see_the_new_colour() {
    const REPLACEMENT: [u8; 4] = [255, 0, 0, 51];
    let multiply = ops(ColorOperation::Multiply, AlphaOperation::Mask);
    for mask in [Mask::None, Mask::Other(Input::Constant(REPLACEMENT))] {
        let first = node(Input::Constant([0; 4]), Input::Bitmap("a"), mask, multiply);
        let program = stage_program(&first).unwrap().with_opacity(Input::Constant(REPLACEMENT)).unwrap();
        assert_eq!(program.factor, Some(REPLACEMENT));
        assert!(close(evaluate(&program, &[WHITE, A], WHITE), [0.2, 0.0, 0.0, 0.2]));
    }
    let used = node(Input::Constant([1, 0, 0, 0]), Input::Bitmap("a"), Mask::None, multiply);
    let program = stage_program(&used).unwrap();
    assert_eq!(program.with_opacity(Input::Constant(REPLACEMENT)), Err(CombinerError::SecondConstant));
}

#[test]
fn an_opacity_needs_a_free_stage() {
    let stage = Stage { texture: Some("a"), color: Combine::PASS, alpha: Combine::PASS };
    for opacity in [Input::Bitmap("o"), Input::Constant([255; 4])] {
        let after = |count: usize| StageProgram { stages: vec![stage.clone(); count], factor: None }.with_opacity(opacity.clone());
        assert_eq!(after(MAX_STAGES - 1).unwrap().stages.len(), MAX_STAGES);
        assert_eq!(after(MAX_STAGES), Err(CombinerError::NoStagesLeft));
    }
}

#[test]
fn an_opacity_is_a_bitmap_or_a_constant() {
    let plain = ops(ColorOperation::Material1, AlphaOperation::Mask);
    let inner = node(Input::Bitmap("a"), Input::Missing, Mask::None, plain);
    let program = stage_program(&inner).unwrap();
    for opacity in [Input::VertexColor, Input::Combiner(Box::new(inner)), Input::Unsupported, Input::Missing] {
        assert_eq!(program.clone().with_opacity(opacity), Err(CombinerError::Unsupported));
    }
}
