use crate::material::{AlphaOperation, ColorOperation, CombineOps};

pub const MAX_STAGES: usize = 8;
/// The top Combiner's alpha is not inverted; only a nested one used as an inverted mask is.
const ALPHA_AS_DRAWN: bool = false;

/// The codes are the shader's (`stage_arg` in `layer_bindings.wesl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Current = 0,
    Texture = 1,
    Diffuse = 2,
    Factor = 3,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Arg {
    pub source: Source,
    pub complement: bool,
}

impl Arg {
    const CURRENT: Self = Self::of(Source::Current);
    const TEXTURE: Self = Self::of(Source::Texture);

    const fn of(source: Source) -> Self {
        Self { source, complement: false }
    }

    const fn complemented(self, complement: bool) -> Self {
        Self { source: self.source, complement: self.complement != complement }
    }
}

/// The codes are the shader's (`stage_op` in `layer_bindings.wesl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StageOp {
    SelectArg1 = 0,
    SelectArg2 = 1,
    Modulate = 2,
    Modulate2X = 3,
    Modulate4X = 4,
    Add = 5,
    Subtract = 6,
    BlendDiffuseAlpha = 7,
    BlendTextureAlpha = 8,
    BlendFactorAlpha = 9,
    BlendCurrentAlpha = 10,
    ModulateAlphaAddColor = 11,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Combine {
    pub op: StageOp,
    pub arg1: Arg,
    pub arg2: Arg,
}

impl Combine {
    pub const PASS: Self = Self { op: StageOp::SelectArg1, arg1: Arg::CURRENT, arg2: Arg::CURRENT };

    const fn select(arg: Arg) -> Self {
        Self { op: StageOp::SelectArg1, arg1: arg, arg2: Arg::CURRENT }
    }

    const fn texture_current(op: StageOp) -> Self {
        Self { op, arg1: Arg::TEXTURE, arg2: Arg::CURRENT }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stage<T> {
    pub texture: Option<T>,
    pub color: Combine,
    pub alpha: Combine,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StageProgram<T> {
    pub stages: Vec<Stage<T>>,
    pub factor: Option<[u8; 4]>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input<T> {
    Bitmap(T),
    Constant([u8; 4]),
    VertexColor,
    Combiner(Box<CombinerNode<T>>),
    Unsupported,
    Missing,
}

impl<T> Input<T> {
    fn is_bitmap(&self) -> bool {
        matches!(self, Self::Bitmap(_))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Mask<T> {
    None,
    Material1,
    Material2,
    Other(Input<T>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CombinerNode<T> {
    pub material1: Input<T>,
    pub material2: Input<T>,
    pub mask: Mask<T>,
    pub ops: CombineOps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CombinerError {
    NoMaterial1,
    NoBitmap,
    MaskClass,
    MaskForAlphaOp,
    SecondConstant,
    NoStagesLeft,
    Unsupported,
}

pub fn stage_program<T: Clone>(node: &CombinerNode<T>) -> Result<StageProgram<T>, CombinerError> {
    let mut program = StageProgram { stages: Vec::new(), factor: None };
    combine(node, ALPHA_AS_DRAWN, &mut program)?;
    Ok(program)
}

impl<T> StageProgram<T> {
    pub fn try_map<U>(self, mut f: impl FnMut(T) -> Option<U>) -> Option<StageProgram<U>> {
        let stages = self
            .stages
            .into_iter()
            .map(|Stage { texture, color, alpha }| {
                let texture = match texture {
                    Some(texture) => Some(f(texture)?),
                    None => None,
                };
                Some(Stage { texture, color, alpha })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(StageProgram { stages, factor: self.factor })
    }

    fn push(&mut self, stage: Stage<T>) -> Result<(), CombinerError> {
        if self.stages.len() >= MAX_STAGES {
            return Err(CombinerError::NoStagesLeft);
        }
        self.stages.push(stage);
        Ok(())
    }

    fn set_factor(&mut self, color: [u8; 4]) -> Result<(), CombinerError> {
        match self.factor {
            Some(factor) if factor != color => Err(CombinerError::SecondConstant),
            _ => {
                self.factor = Some(color);
                Ok(())
            }
        }
    }
}

fn draw<T: Clone>(input: &Input<T>, invert: bool, program: &mut StageProgram<T>) -> Result<(), CombinerError> {
    match input {
        Input::VertexColor => program.push(Stage {
            texture: None,
            color: Combine::select(Arg::of(Source::Diffuse)),
            alpha: Combine { op: StageOp::SelectArg2, ..Combine::PASS },
        }),
        Input::Constant(color) => {
            program.set_factor(*color)?;
            let factor = Combine::select(Arg::of(Source::Factor));
            program.push(Stage { texture: None, color: factor, alpha: factor })
        }
        Input::Bitmap(texture) => program.push(Stage {
            texture: Some(texture.clone()),
            color: Combine::select(Arg::TEXTURE),
            alpha: Combine::select(Arg::TEXTURE.complemented(invert)),
        }),
        Input::Combiner(node) => combine(node, invert, program),
        Input::Missing => Ok(()),
        Input::Unsupported => Err(CombinerError::Unsupported),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MaskAlpha {
    Current,
    Texture,
    Diffuse,
    Factor,
}

fn combine<T: Clone>(node: &CombinerNode<T>, invert: bool, program: &mut StageProgram<T>) -> Result<(), CombinerError> {
    let CombinerNode { material1, material2, mask, ops } = node;
    if matches!(material1, Input::Missing) {
        return Err(CombinerError::NoMaterial1);
    }
    if !material1.is_bitmap() && !material2.is_bitmap() {
        return Err(CombinerError::NoBitmap);
    }
    let (is_material1, is_material2) = (matches!(mask, Mask::Material1), matches!(mask, Mask::Material2));
    let swapped = material1.is_bitmap() && (!material2.is_bitmap() || (ops.invert_mask && is_material2));
    let (first, last, mask_is_first, mask_is_last) =
        if swapped { (material2, material1, is_material2, is_material1) } else { (material1, material2, is_material1, is_material2) };
    let Input::Bitmap(texture) = last else { return Err(CombinerError::NoBitmap) };
    draw(first, mask_is_first && ops.invert_mask, program)?;

    let mut alpha = Combine::PASS;
    let mut mask_alpha = MaskAlpha::Current;
    if mask_is_last && !ops.invert_mask {
        alpha = Combine::select(Arg::TEXTURE.complemented(invert));
        mask_alpha = MaskAlpha::Texture;
    } else if mask_is_last || matches!(mask, Mask::Other(Input::Bitmap(_))) {
        let mask_texture = match mask {
            Mask::Other(Input::Bitmap(mask_texture)) => mask_texture,
            _ => texture,
        };
        let inverted = !mask_is_last && ops.invert_mask;
        let color = if mask_is_last { Combine::select(Arg::CURRENT) } else { Combine { op: StageOp::SelectArg2, ..Combine::PASS } };
        let mask_alpha = Combine::select(Arg::TEXTURE.complemented(mask_is_last || inverted));
        program.push(Stage { texture: Some(mask_texture.clone()), color, alpha: mask_alpha })?;
        alpha = Combine::select(Arg::CURRENT.complemented(invert));
    } else if let Mask::Other(other) = mask {
        match other {
            Input::VertexColor => {
                alpha = Combine::select(Arg::of(Source::Diffuse));
                mask_alpha = MaskAlpha::Diffuse;
            }
            Input::Constant(color) => {
                program.set_factor(*color)?;
                alpha = Combine::select(Arg::of(Source::Factor));
                mask_alpha = MaskAlpha::Factor;
            }
            _ => return Err(CombinerError::MaskClass),
        }
    }

    let (m2_first, m1_first) = if swapped { (Arg::CURRENT, Arg::TEXTURE) } else { (Arg::TEXTURE, Arg::CURRENT) };
    let color = match ops.color {
        ColorOperation::Material1 => Combine::texture_current(if swapped { StageOp::SelectArg1 } else { StageOp::SelectArg2 }),
        ColorOperation::Material2 => Combine::texture_current(if swapped { StageOp::SelectArg2 } else { StageOp::SelectArg1 }),
        ColorOperation::Multiply => Combine::texture_current(match ops.modulate {
            4 => StageOp::Modulate4X,
            2 => StageOp::Modulate2X,
            _ => StageOp::Modulate,
        }),
        ColorOperation::Add => Combine::texture_current(StageOp::Add),
        ColorOperation::Subtract => Combine { op: StageOp::Subtract, arg1: m2_first, arg2: m1_first },
        ColorOperation::AlphaBlendWithMask => {
            let op = match mask_alpha {
                MaskAlpha::Texture => StageOp::BlendTextureAlpha,
                MaskAlpha::Factor => StageOp::BlendFactorAlpha,
                MaskAlpha::Diffuse => StageOp::BlendDiffuseAlpha,
                MaskAlpha::Current => StageOp::BlendCurrentAlpha,
            };
            Combine { op, arg1: m2_first, arg2: m1_first }
        }
        ColorOperation::AddWithMaskModulation => Combine { op: StageOp::ModulateAlphaAddColor, arg1: m2_first, arg2: m1_first },
        ColorOperation::Mask | ColorOperation::Other => Combine::PASS,
    };
    let invert_after = invert && ops.alpha != AlphaOperation::Mask;
    if ops.alpha != AlphaOperation::Mask && matches!(mask, Mask::Other(_)) {
        return Err(CombinerError::MaskForAlphaOp);
    }
    let alpha = match ops.alpha {
        AlphaOperation::Mask => alpha,
        AlphaOperation::Multiply => Combine::texture_current(StageOp::Modulate),
        AlphaOperation::Add => Combine::texture_current(StageOp::Add),
        AlphaOperation::Material1 => Combine::texture_current(if swapped { StageOp::SelectArg1 } else { StageOp::SelectArg2 }),
        AlphaOperation::Material2 => Combine::texture_current(if swapped { StageOp::SelectArg2 } else { StageOp::SelectArg1 }),
    };
    program.push(Stage { texture: Some(texture.clone()), color, alpha })?;
    if invert_after {
        program.push(Stage { texture: None, color: Combine::select(Arg::CURRENT), alpha: Combine::select(Arg { complement: true, ..Arg::CURRENT }) })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(color: [u8; 4]) -> [f32; 4] {
        color.map(|c| f32::from(c) / 255.0)
    }

    fn evaluate<T>(program: &StageProgram<T>, texels: &[[f32; 4]], diffuse: [f32; 4]) -> [f32; 4] {
        let factor = unit(program.factor.unwrap_or([255; 4]));
        let mut current = diffuse;
        for (stage, texel) in program.stages.iter().zip(texels.iter().copied().chain(std::iter::repeat([1.0; 4]))) {
            let read = |arg: Arg, channel: usize| {
                let value = match arg.source {
                    Source::Current => current[channel],
                    Source::Texture => texel[channel],
                    Source::Diffuse => diffuse[channel],
                    Source::Factor => factor[channel],
                };
                if arg.complement { 1.0 - value } else { value }
            };
            let alpha_of = |arg: Arg| read(arg, 3);
            let apply = |combine: Combine, channel: usize| {
                let (a, b) = (read(combine.arg1, channel), read(combine.arg2, channel));
                let blend = |alpha: f32| a * alpha + b * (1.0 - alpha);
                let value = match combine.op {
                    StageOp::SelectArg1 => a,
                    StageOp::SelectArg2 => b,
                    StageOp::Modulate => a * b,
                    StageOp::Modulate2X => a * b * 2.0,
                    StageOp::Modulate4X => a * b * 4.0,
                    StageOp::Add => a + b,
                    StageOp::Subtract => a - b,
                    StageOp::BlendDiffuseAlpha => blend(diffuse[3]),
                    StageOp::BlendTextureAlpha => blend(texel[3]),
                    StageOp::BlendFactorAlpha => blend(factor[3]),
                    StageOp::BlendCurrentAlpha => blend(current[3]),
                    StageOp::ModulateAlphaAddColor => a + alpha_of(combine.arg1) * b,
                };
                value.clamp(0.0, 1.0)
            };
            current = [apply(stage.color, 0), apply(stage.color, 1), apply(stage.color, 2), apply(stage.alpha, 3)];
        }
        current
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
    fn a_missing_material2_draws_material1_alone() {
        let program = stage_program(&node(Input::Bitmap("a"), Input::Missing, Mask::None, ops(ColorOperation::Material1, AlphaOperation::Add))).unwrap();
        assert_eq!(textures(&program), [Some("a")]);
        assert!(close(evaluate(&program, &[A], [1.0, 1.0, 1.0, 0.5]), [0.2, 0.4, 0.6, 0.75]));
    }
}
