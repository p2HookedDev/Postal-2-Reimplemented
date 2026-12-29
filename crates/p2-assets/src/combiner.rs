use crate::material::{AlphaOperation, ColorOperation, CombineOps};

pub const MAX_STAGES: usize = 8;
/// The top Combiner's alpha is not inverted; only a nested one used as an inverted mask is.
const ALPHA_AS_DRAWN: bool = false;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaskInput<T> {
    None,
    Material1,
    Material2,
    Other(T),
}

pub type Mask<T> = MaskInput<Input<T>>;

impl<T> MaskInput<T> {
    pub fn of([first, second]: [T; 2], mask: Option<T>) -> Self
    where
        T: PartialEq,
    {
        match mask {
            None => Self::None,
            Some(mask) if mask == first => Self::Material1,
            Some(mask) if mask == second => Self::Material2,
            Some(mask) => Self::Other(mask),
        }
    }

    pub fn try_map<'a, U>(&'a self, read: impl FnOnce(&'a T) -> Option<U>) -> Option<MaskInput<U>> {
        Some(match self {
            Self::None => MaskInput::None,
            Self::Material1 => MaskInput::Material1,
            Self::Material2 => MaskInput::Material2,
            Self::Other(mask) => MaskInput::Other(read(mask)?),
        })
    }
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

impl CombineOps {
    pub fn bitmap_stages<T: Clone>(self, a: T, b: T, mask: Mask<T>) -> Result<StageProgram<T>, CombinerError> {
        let node = CombinerNode { material1: Input::Bitmap(a), material2: Input::Bitmap(b), mask, ops: self };
        stage_program(&node)
    }

    /// Unsupported combinations fall back to the first bitmap.
    pub fn texel(&self, a: [u8; 4], b: [u8; 4], mask: Option<[u8; 4]>) -> [u8; 4] {
        let mask = mask.map_or(Mask::None, |pixel| Mask::Other(Input::Bitmap(pixel)));
        self.bitmap_stages(a, b, mask).map_or(a, |program| program.rgba(|&pixel| pixel))
    }
}

impl<T> Stage<T> {
    fn bitmap(texture: T, invert: bool) -> Self {
        Self {
            texture: Some(texture),
            color: Combine::select(Arg::TEXTURE),
            alpha: Combine::select(Arg::TEXTURE.complemented(invert)),
        }
    }
}

impl<T> StageProgram<T> {
    pub fn bitmap(texture: T) -> Self {
        Self { stages: vec![Stage::bitmap(texture, ALPHA_AS_DRAWN)], factor: None }
    }

    pub fn rgba(&self, mut sample: impl FnMut(&T) -> [u8; 4]) -> [u8; 4] {
        self.evaluate([1.0; 4], |texture| sample(texture).map(|c| f32::from(c) / 255.0)).map(p2_math::color_byte)
    }

    fn evaluate(&self, diffuse: [f32; 4], mut sample: impl FnMut(&T) -> [f32; 4]) -> [f32; 4] {
        let factor = self.factor.unwrap_or([255; 4]).map(|c| f32::from(c) / 255.0);
        let mut current = diffuse;
        for stage in &self.stages {
            let texel = stage.texture.as_ref().map_or([1.0; 4], &mut sample);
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

    pub fn with_opacity(mut self, opacity: Input<T>) -> Result<Self, CombinerError> {
        let (texture, source) = match opacity {
            Input::Bitmap(texture) => (Some(texture), Source::Texture),
            Input::Constant(color) => {
                self.set_factor(color)?;
                (None, Source::Factor)
            }
            Input::VertexColor | Input::Combiner(_) | Input::Unsupported | Input::Missing => return Err(CombinerError::Unsupported),
        };
        self.push(Stage { texture, color: Combine::PASS, alpha: Combine::select(Arg::of(source)) })?;
        Ok(self)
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
            // The driver treats packed zero as an unused pass factor, even after a write.
            Some(factor) if factor != [0; 4] && factor != color => Err(CombinerError::SecondConstant),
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
        Input::Bitmap(texture) => program.push(Stage::bitmap(texture.clone(), invert)),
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
#[path = "../../p2-tests/unit/p2-assets/combiner.rs"]
mod tests;
