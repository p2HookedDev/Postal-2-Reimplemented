use p2_package::Package;
use p2_script::{ObjectProperties, Objects, Resolve, Source};

use crate::{Error, SurfaceClass};

const MATERIAL: &str = "Material";
const CUBEMAP: &str = "Cubemap";
const MATERIAL1: &str = "Material1";
const MATERIAL2: &str = "Material2";
const MASK: &str = "Mask";
const COMBINE_OPERATION: &str = "CombineOperation";
const COLOR: &str = "Color";
const DETAIL: &str = "Detail";
const DETAIL_SCALE: &str = "DetailScale";
const DIFFUSE: &str = "Diffuse";
const TWO_SIDED: &str = "TwoSided";
const SELF_ILLUMINATION: &str = "SelfIllumination";
const U_OFFSET: &str = "UOffset";
const V_OFFSET: &str = "VOffset";
const TEX_COORDS_UNCHANGED: u8 = 13;
const TEX_COORD_SOURCE: &str = "TexCoordSource";
const TEX_COORD_PROJECTED: &str = "TexCoordProjected";
const TEX_COORD_COUNT: &str = "TexCoordCount";
const MODULATE_STATIC_LIGHTING_2X: &str = "ModulateStaticLighting2X";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseTexture {
    Texture(i32),
    Import(i32),
    Color,
    Cubemap(i32),
    Stop(StopKind, i32),
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopKind {
    Combiner,
    Constant([u8; 4]),
    VertexColor,
    Shader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialWalk {
    Through,
    ModifiersOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blending {
    Opaque,
    Masked,
    Alpha,
    Additive,
    Modulate,
    Invisible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OscillationType {
    Pan,
    Stretch,
    StretchRepeat,
    Other,
}

impl OscillationType {
    fn from_byte(value: u8) -> Self {
        match value {
            0 => Self::Pan,
            1 => Self::Stretch,
            2 => Self::StretchRepeat,
            _ => Self::Other,
        }
    }
}

/// How many transformed coordinates a projected `TexModifier` keeps; the last of them divides the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexCoordCount {
    Two,
    Three,
    Four,
}

impl TexCoordCount {
    fn from_byte(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Two),
            1 => Some(Self::Three),
            2 => Some(Self::Four),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutputBlending {
    Normal,
    Masked,
    Modulate,
    Translucent,
    Invisible,
    Brighten,
    Darken,
}

impl OutputBlending {
    fn from_byte(value: u8) -> Self {
        match value {
            0 => Self::Normal,
            1 => Self::Masked,
            2 => Self::Modulate,
            3 => Self::Translucent,
            5 => Self::Brighten,
            6 => Self::Darken,
            _ => Self::Invisible,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameBufferBlending {
    Overwrite,
    Modulate,
    AlphaBlend,
    AlphaModulate,
    Translucent,
    Darken,
    Brighten,
    Invisible,
}

impl FrameBufferBlending {
    fn from_byte(value: u8) -> Self {
        match value {
            0 => Self::Overwrite,
            1 => Self::Modulate,
            2 => Self::AlphaBlend,
            3 => Self::AlphaModulate,
            4 => Self::Translucent,
            5 => Self::Darken,
            6 => Self::Brighten,
            _ => Self::Invisible,
        }
    }

    pub fn byte(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ColorOperation {
    Material1,
    Material2,
    Multiply,
    Add,
    Subtract,
    AlphaBlendWithMask,
    AddWithMaskModulation,
    Mask,
    Other,
}

impl ColorOperation {
    fn from_byte(value: u8) -> Self {
        match value {
            0 => Self::Material1,
            1 => Self::Material2,
            2 => Self::Multiply,
            3 => Self::Add,
            4 => Self::Subtract,
            5 => Self::AlphaBlendWithMask,
            6 => Self::AddWithMaskModulation,
            7 => Self::Mask,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AlphaOperation {
    Mask,
    Multiply,
    Add,
    Material1,
    Material2,
}

impl AlphaOperation {
    fn from_byte(value: u8) -> Self {
        match value {
            0 => Self::Mask,
            1 => Self::Multiply,
            2 => Self::Add,
            3 => Self::Material1,
            _ => Self::Material2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlowLayer {
    pub material: i32,
    pub mask: i32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetailLayer {
    pub material: i32,
    pub scale: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpecularLayer {
    pub material: i32,
    pub mask: i32,
    pub mask_is_diffuse: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TexRotation {
    Fixed,
    Constant,
    Oscillating { rate: [i32; 3], amplitude: [i32; 3], phase: [i32; 3] },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UvModifier {
    Panner { direction: [f32; 2], rate: f32 },
    Scaler { scale: [f32; 2], offset: [f32; 2] },
    Rotator { rotation: [i32; 3], kind: TexRotation, offset: [f32; 2] },
    Oscillator { rate: [f32; 2], phase: [f32; 2], amplitude: [f32; 2], kind: [OscillationType; 2], offset: [f32; 2] },
    Projected { count: TexCoordCount },
}

/// W is the third transformed coordinate: a stream coordinate enters as (u, v, 1, 0), so the fourth is 0.
pub type UvMatrix = [[f32; 3]; 3];

const UV_IDENTITY: UvMatrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

fn uv_then(a: UvMatrix, b: UvMatrix) -> UvMatrix {
    b.map(|r| std::array::from_fn(|j| r[0] * a[0][j] + r[1] * a[1][j] + r[2] * a[2][j]))
}

fn around(m: UvMatrix, pivot: [f32; 2]) -> UvMatrix {
    let to = [[1.0, 0.0, -pivot[0]], [0.0, 1.0, -pivot[1]], [0.0, 0.0, 1.0]];
    let back = [[1.0, 0.0, pivot[0]], [0.0, 1.0, pivot[1]], [0.0, 0.0, 1.0]];
    uv_then(uv_then(to, m), back)
}

impl UvModifier {
    pub fn matrix(&self, seconds: f64, size: [f32; 2]) -> UvMatrix {
        let pivot = |offset: [f32; 2]| [offset[0] / size[0].max(1.0), offset[1] / size[1].max(1.0)];
        match *self {
            Self::Panner { direction, rate } => {
                let [du, dv] = direction.map(|d| (f64::from(d * rate) * seconds).fract() as f32);
                [[1.0, 0.0, du], [0.0, 1.0, dv], [0.0, 0.0, 1.0]]
            }
            Self::Scaler { scale, offset } => [[scale[0], 0.0, offset[0]], [0.0, scale[1], offset[1]], [0.0, 0.0, 1.0]],
            Self::Projected { .. } => UV_IDENTITY,
            Self::Rotator { rotation, kind, offset } => {
                let rotation = match kind {
                    TexRotation::Fixed => rotation,
                    TexRotation::Constant => rotation.map(|r| ((f64::from(r) * seconds) as i64 & 0xffff) as i32),
                    TexRotation::Oscillating { rate, amplitude, phase } => std::array::from_fn(|axis| {
                        // Retail adds the whole-number phase to the fraction of a turn, so it only shifts by whole turns.
                        let turns = rate[axis] as f32 * seconds as f32 / 65535.0;
                        let at = turns - turns.trunc() + phase[axis] as f32;
                        let swing = (f64::from(at) * std::f64::consts::TAU).sin() as f32 * amplitude[axis] as f32;
                        rotation[axis].wrapping_add(swing as i32)
                    }),
                };
                let [x, y, z] = p2_math::axes_at(rotation.map(p2_math::radians));
                around([[x.x, y.x, z.x], [x.y, y.y, z.y], [x.z, y.z, z.z]], pivot(offset))
            }
            Self::Oscillator { rate, phase, amplitude, kind, offset } => {
                let value = |axis: usize| {
                    let f = if kind[axis] == OscillationType::StretchRepeat { 0.5 } else { 2.0 };
                    let angle = ((f64::from(rate[axis]) * seconds).fract() as f32 + phase[axis] * std::f32::consts::TAU) * f * std::f32::consts::PI;
                    angle.sin() * amplitude[axis]
                };
                let mut m = UV_IDENTITY;
                for axis in 0..2 {
                    match kind[axis] {
                        OscillationType::Pan => m[axis][2] = value(axis),
                        OscillationType::Stretch | OscillationType::StretchRepeat => m[axis][axis] = value(axis) + 1.0,
                        OscillationType::Other => {}
                    }
                }
                around(m, pivot(offset))
            }
        }
    }
}

pub fn uv_matrix(modifiers: &[UvModifier], seconds: f64, size: [f32; 2]) -> UvMatrix {
    modifiers.iter().rev().fold(UV_IDENTITY, |m, modifier| uv_then(m, modifier.matrix(seconds, size)))
}

impl UvModifier {
    /// Rows hold the divisor's u, v weights in their fourth slots; a divisor without a constant term draws undivided.
    pub fn projected_rows(modifiers: &[Self], seconds: f64, size: [f32; 2]) -> [[f32; 4]; 2] {
        let [u, v, w] = uv_matrix(modifiers, seconds, size);
        let plain = |[a, b, c]: [f32; 3]| [a, b, c, 0.0];
        let count = modifiers.iter().rev().find_map(|modifier| match modifier {
            Self::Projected { count } => Some(*count),
            _ => None,
        });
        let (rows, divisor) = match count {
            Some(TexCoordCount::Two) => ([u, [0.0; 3]], v),
            Some(TexCoordCount::Three) => ([u, v], w),
            // The fourth coordinate is always 0 here, so retail divides by zero; drawn undivided.
            Some(TexCoordCount::Four) | None => return [plain(u), plain(v)],
        };
        if divisor[2] == 0.0 {
            return [plain(u), plain(v)];
        }
        let [a, b] = rows.map(|row| row.map(|x| x / divisor[2]));
        [[a[0], a[1], a[2], divisor[0] / divisor[2]], [b[0], b[1], b[2], divisor[1] / divisor[2]]]
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FinalBlend {
    pub blending: FrameBufferBlending,
    pub alpha_ref: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Depth {
    pub write: bool,
    pub test: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FadeKind {
    Linear,
    Sinusoidal,
    /// Any other `ColorFadeType` byte: retail draws `Color1` alone.
    Other,
}

impl FadeKind {
    pub fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Linear,
            1 => Self::Sinusoidal,
            _ => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    pub color1: [u8; 4],
    pub color2: [u8; 4],
    pub period: f32,
    pub phase: f32,
    pub kind: FadeKind,
}

impl Fade {
    /// The plane to byte step floors times 256 and clamps (unverified).
    pub fn color(&self, seconds: f64) -> [u8; 4] {
        let time = (seconds as f32 + self.phase) / self.period;
        let percent = match self.kind {
            FadeKind::Sinusoidal => 0.5 + (f64::from(time) * std::f64::consts::PI * 0.5).cos() as f32 * 0.5,
            FadeKind::Linear => {
                let cycle = time.floor();
                let into = time - cycle;
                if cycle as i32 % 2 == 0 { 1.0 - into } else { into }
            }
            FadeKind::Other => return self.color1,
        };
        std::array::from_fn(|i| {
            let plane = f32::from(self.color1[i]) / 255.0 * percent + f32::from(self.color2[i]) / 255.0 * (1.0 - percent);
            (plane * 256.0).floor().clamp(0.0, 255.0) as u8
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FadeLayer {
    pub fade: Fade,
    pub outer: Option<[u8; 4]>,
}

impl FadeLayer {
    pub fn color(&self, seconds: f64) -> [u8; 4] {
        let fade = self.fade.color(seconds);
        let outer = self.outer.unwrap_or([255; 4]);
        std::array::from_fn(|i| p2_math::mul_byte_round(outer[i], fade[i]))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
#[expect(clippy::struct_excessive_bools, reason = "independent material flags of retail's chain (`darken` the fourth)")]
pub struct RenderState {
    pub blending: Option<Blending>,
    pub two_sided: bool,
    pub uv: Vec<UvModifier>,
    pub opacity: Option<i32>,
    pub wet: Option<i32>,
    pub color: Option<[u8; 4]>,
    pub color_blend: bool,
    pub darken: bool,
    pub alpha_ref: Option<u8>,
    /// The innermost `FinalBlend`: as in retail, each one met overwrites the frame buffer state.
    pub final_blend: Option<FinalBlend>,
    pub depth: Option<Depth>,
    pub wireframe: bool,
    pub fade: Option<FadeLayer>,
    pub uv_stream: Option<u8>,
    pub coords_named: bool,
    pub static_light_1x: Option<bool>,
    /// A `Shader` whose `SelfIllumination` has no mask is drawn alone, with no lighting (unverified).
    pub unlit: bool,
    pub glow: Option<GlowLayer>,
    pub detail: Option<DetailLayer>,
    pub specular: Option<SpecularLayer>,
    pub env_map: Option<u8>,
    pub specular_uv: Vec<UvModifier>,
    pub combiner: Option<i32>,
    pub combiner_uv: usize,
    pub combiner_color: Option<[u8; 4]>,
    pub switch: Option<i32>,
    pub class: SurfaceClass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Combiner {
    pub material1: i32,
    pub material2: i32,
    pub mask: i32,
    pub ops: CombineOps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CombineOps {
    pub color: ColorOperation,
    pub alpha: AlphaOperation,
    pub invert_mask: bool,
    pub modulate: u8,
}

impl CombineOps {
    pub fn of_script(color: u8, alpha: u8, invert_mask: bool, [modulate2x, modulate4x]: [bool; 2]) -> Self {
        let modulate = if modulate4x { 4 } else if modulate2x { 2 } else { 1 };
        Self { color: ColorOperation::from_byte(color), alpha: AlphaOperation::from_byte(alpha), invert_mask, modulate }
    }

    /// `mask` `None` uses `a`'s alpha; subtract is `b` − `a`, add-with-mask is `b` + mask alpha × `a` (unverified).
    pub fn texel(&self, a: [u8; 4], b: [u8; 4], mask: Option<[u8; 4]>) -> [u8; 4] {
        let f = |c: u8| f32::from(c) / 255.0;
        let mask_alpha = mask.map_or(a[3], |m| m[3]);
        let alpha = f(if self.invert_mask { 255 - mask_alpha } else { mask_alpha });
        let color = |i: usize| {
            let (x, y) = (f(a[i]), f(b[i]));
            match self.color {
                ColorOperation::Material1 => x,
                ColorOperation::Material2 => y,
                ColorOperation::Multiply => x * y * f32::from(self.modulate.max(1)),
                ColorOperation::Add => x + y,
                ColorOperation::Subtract => y - x,
                ColorOperation::AlphaBlendWithMask => x + (y - x) * alpha,
                ColorOperation::AddWithMaskModulation => y + alpha * x,
                ColorOperation::Mask | ColorOperation::Other => mask.map_or(x, |m| f(m[i])),
            }
        };
        let out_alpha = match self.alpha {
            AlphaOperation::Mask => alpha,
            AlphaOperation::Multiply => f(a[3]) * f(b[3]),
            AlphaOperation::Add => f(a[3]) + f(b[3]),
            AlphaOperation::Material1 => f(a[3]),
            AlphaOperation::Material2 => f(b[3]),
        };
        [color(0), color(1), color(2), out_alpha].map(p2_math::color_byte)
    }
}

pub fn read_combiner<'a, R: Resolve + ?Sized>(objects: &mut Objects<'a, R>, src: Source<'a>, export: usize) -> Result<Combiner, Error> {
    let object = objects.read(src, export)?;
    Ok(Combiner {
        material1: object.reference_in(MATERIAL1, src.package),
        material2: object.reference_in(MATERIAL2, src.package),
        mask: object.reference_in(MASK, src.package),
        ops: CombineOps::of_script(
            object.byte(COMBINE_OPERATION),
            object.byte("AlphaOperation"),
            object.bool("InvertMask"),
            [object.bool("Modulate2X"), object.bool("Modulate4X")],
        ),
    })
}

/// The six `Faces` of a `Cubemap`: references (0: none) in D3D upload order +X −X +Y −Y +Z −Z (unverified).
pub fn read_cubemap_faces<'a, R: Resolve + ?Sized>(objects: &mut Objects<'a, R>, src: Source<'a>, export: usize) -> Result<[i32; 6], Error> {
    let object = objects.read(src, export)?;
    Ok(std::array::from_fn(|face| match object.get("Faces", face as u32) {
        Some((package, &p2_script::StoredValue::Object(reference))) if std::ptr::eq(package, src.package) => reference,
        _ => 0,
    }))
}

pub(crate) const MAX_MATERIAL_DEPTH: usize = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum MaterialKind {
    Texture,
    Shader,
    FinalBlend,
    ColorModifier,
    ConstantColor,
    FadeColor,
    VertexColor,
    Combiner,
    WetTexture,
    MaterialSwitch,
    Modifier,
    TexPanner,
    TexRotator,
    TexOscillator,
    TexEnvMap,
    TexScaler,
    TexCoordSource,
    OtherTexModifier,
}

pub fn walked_material_class(name: &str) -> bool {
    name.eq_ignore_ascii_case(CUBEMAP) || MaterialKind::from_name(name).is_some()
}

impl MaterialKind {
    fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            // P2's ScriptedTexture has no native class, so it is drawn as the plain Texture it extends.
            "texture" | "movietexture" | "firetexture" | "icetexture" | "wavetexture" | "scriptedtexture" => Self::Texture,
            "shader" => Self::Shader,
            "finalblend" => Self::FinalBlend,
            "colormodifier" => Self::ColorModifier,
            "constantcolor" => Self::ConstantColor,
            "fadecolor" => Self::FadeColor,
            "vertexcolor" => Self::VertexColor,
            "combiner" => Self::Combiner,
            "wettexture" => Self::WetTexture,
            "materialswitch" => Self::MaterialSwitch,
            "modifier" | "opacitymodifier" | "mattypemodifier" => Self::Modifier,
            "texpanner" => Self::TexPanner,
            "texrotator" => Self::TexRotator,
            "texoscillator" => Self::TexOscillator,
            "texenvmap" => Self::TexEnvMap,
            "texscaler" => Self::TexScaler,
            "texcoordsource" => Self::TexCoordSource,
            "texmodifier" | "texmatrix" => Self::OtherTexModifier,
            _ => return None,
        })
    }
}

pub fn base_texture<'a, R: Resolve + ?Sized>(
    objects: &mut Objects<'a, R>,
    src: Source<'a>,
    material: i32,
    state: &mut RenderState,
    walk: MaterialWalk,
) -> Result<BaseTexture, Error> {
    let pkg = src.package;
    let mut current = material;
    for _ in 0..MAX_MATERIAL_DEPTH {
        let export = match current {
            0 => return Ok(BaseTexture::None),
            ..0 => return Ok(BaseTexture::Import(current)),
            _ => pkg.exports.get(current as usize - 1).ok_or(Error::BadReference(current))?,
        };
        let name = pkg.object_name(export.class_index).unwrap_or_default();
        if name.eq_ignore_ascii_case(CUBEMAP) {
            return Ok(BaseTexture::Cubemap(current));
        }
        let Some(class) = MaterialKind::from_name(name) else { return Ok(BaseTexture::None) };
        if walk == MaterialWalk::ModifiersOnly {
            let stop = match class {
                MaterialKind::Combiner => Some(StopKind::Combiner),
                MaterialKind::Shader => Some(StopKind::Shader),
                MaterialKind::VertexColor => Some(StopKind::VertexColor),
                MaterialKind::ConstantColor => Some(StopKind::Constant(objects.read(src, current as usize - 1)?.color(COLOR))),
                MaterialKind::FadeColor => Some(StopKind::Constant(read_fade(&objects.read(src, current as usize - 1)?).color(0.0))),
                _ => None,
            };
            if let Some(stop) = stop {
                return Ok(BaseTexture::Stop(stop, current));
            }
        }
        match class {
            MaterialKind::Combiner => {
                if state.combiner.is_none() {
                    state.combiner = Some(current);
                    state.combiner_uv = state.uv.len();
                    state.combiner_color = state.color;
                }
            }
            MaterialKind::WetTexture => {
                state.wet.get_or_insert(current);
            }
            MaterialKind::MaterialSwitch => {
                state.switch.get_or_insert(current);
            }
            _ => {}
        }
        let object = objects.read(src, current as usize - 1)?;
        let follow: &[&str] = match class {
            MaterialKind::Texture => {
                texture_state(&object, pkg, state);
                return Ok(BaseTexture::Texture(current));
            }
            MaterialKind::ConstantColor => {
                state.multiply_color(object.color(COLOR));
                return Ok(BaseTexture::Color);
            }
            MaterialKind::FadeColor => {
                let fade = FadeLayer { fade: read_fade(&object), outer: state.color };
                state.color = Some(fade.color(0.0));
                state.fade.get_or_insert(fade);
                return Ok(BaseTexture::Color);
            }
            MaterialKind::VertexColor => return Ok(BaseTexture::Color),
            MaterialKind::Shader => shader(&object, pkg, state),
            MaterialKind::FinalBlend => final_blend(&object, state),
            MaterialKind::ColorModifier => {
                state.two_sided |= object.bool("RenderTwoSided");
                state.color_blend |= object.bool("AlphaBlend");
                state.multiply_color(object.color(COLOR));
                &[MATERIAL]
            }
            MaterialKind::Combiner => match ColorOperation::from_byte(object.byte(COMBINE_OPERATION)) {
                ColorOperation::Material2 => &[MATERIAL2, MATERIAL1],
                ColorOperation::Mask => &[MASK, MATERIAL1],
                _ => &[MATERIAL1, MATERIAL2],
            },
            MaterialKind::WetTexture => &["SourceTexture"],
            MaterialKind::MaterialSwitch | MaterialKind::Modifier => &[MATERIAL],
            MaterialKind::TexPanner
            | MaterialKind::TexRotator
            | MaterialKind::TexOscillator
            | MaterialKind::TexEnvMap
            | MaterialKind::TexScaler
            | MaterialKind::TexCoordSource
            | MaterialKind::OtherTexModifier => {
                tex_modifier(class, &object, state);
                &[MATERIAL]
            }
        };
        // A class default would index the class's package; material classes are not known to set one (unverified).
        current = follow.iter().map(|name| object.reference_in(name, pkg)).find(|&index| index != 0).unwrap_or(0);
    }
    Err(Error::MaterialChain(material))
}

fn read_fade(object: &ObjectProperties) -> Fade {
    Fade {
        color1: object.color("Color1"),
        color2: object.color("Color2"),
        period: object.float("FadePeriod"),
        phase: object.float("FadePhase"),
        kind: FadeKind::from_byte(object.byte("ColorFadeType")),
    }
}

fn texture_state(object: &ObjectProperties, pkg: &Package, state: &mut RenderState) {
    let flag = |name| object.bool(name);
    let detail = object.reference_in(DETAIL, pkg);
    state.two_sided |= flag("bTwoSided");
    if state.combiner.is_some() {
        state.blending.get_or_insert(Blending::Opaque);
        return;
    }
    if detail != 0 {
        state.detail.get_or_insert(DetailLayer { material: detail, scale: object.float(DETAIL_SCALE) });
    }
    state.blending.get_or_insert(if flag("bAlphaTexture") {
        Blending::Alpha
    } else if flag("bMasked") {
        state.alpha_ref.get_or_insert(127);
        Blending::Masked
    } else {
        Blending::Opaque
    });
}

fn shader(object: &ObjectProperties, pkg: &Package, state: &mut RenderState) -> &'static [&'static str] {
    let (diffuse, detail, specular, opacity) = (object.reference_in(DIFFUSE, pkg), object.reference_in(DETAIL, pkg), object.reference_in("Specular", pkg), object.reference_in("Opacity", pkg));
    state.two_sided |= object.bool(TWO_SIDED);
    state.wireframe |= object.bool("Wireframe");
    if detail != 0 {
        state.detail.get_or_insert(DetailLayer { material: detail, scale: object.float(DETAIL_SCALE) });
    }
    if specular != 0 {
        let mask = object.reference_in("SpecularityMask", pkg);
        state.specular.get_or_insert(SpecularLayer { material: specular, mask, mask_is_diffuse: mask != 0 && mask == diffuse });
    }
    if opacity != 0 && opacity != diffuse {
        state.opacity.get_or_insert(opacity);
    }
    let output = OutputBlending::from_byte(object.byte("OutputBlending"));
    let blending = match output {
        OutputBlending::Normal if opacity != 0 => Blending::Alpha,
        OutputBlending::Normal => Blending::Opaque,
        OutputBlending::Masked => Blending::Masked,
        OutputBlending::Modulate | OutputBlending::Darken => Blending::Modulate,
        OutputBlending::Translucent | OutputBlending::Brighten => Blending::Additive,
        OutputBlending::Invisible => Blending::Invisible,
    };
    if state.blending.is_none() {
        state.blending = Some(blending);
        state.darken = output == OutputBlending::Darken;
    }
    let (glow, mask) = (object.reference_in(SELF_ILLUMINATION, pkg), object.reference_in("SelfIlluminationMask", pkg));
    let lit_combiner = diffuse != 0 && opacity == 0 && !(glow != 0 && mask == 0) && state.combiner.is_none();
    state.static_light_1x.get_or_insert(lit_combiner && !object.bool(MODULATE_STATIC_LIGHTING_2X));
    if glow != 0 && mask == 0 {
        state.unlit = true;
        &[SELF_ILLUMINATION]
    } else {
        if glow != 0 && diffuse != 0 {
            state.glow.get_or_insert(GlowLayer { material: glow, mask });
        }
        &[DIFFUSE, SELF_ILLUMINATION]
    }
}

fn final_blend(object: &ObjectProperties, state: &mut RenderState) -> &'static [&'static str] {
    let alpha_ref = object.bool("AlphaTest").then(|| object.byte("AlphaRef"));
    state.two_sided |= object.bool(TWO_SIDED);
    if let Some(alpha_ref) = alpha_ref {
        state.alpha_ref.get_or_insert(alpha_ref);
    }
    let frame_buffer = FrameBufferBlending::from_byte(object.byte("FrameBufferBlending"));
    state.final_blend = Some(FinalBlend { blending: frame_buffer, alpha_ref });
    state.depth = Some(Depth { write: object.bool("ZWrite"), test: object.bool("ZTest") });
    state.blending.get_or_insert(match frame_buffer {
        FrameBufferBlending::Overwrite if alpha_ref.is_some() => Blending::Masked,
        FrameBufferBlending::Overwrite => Blending::Opaque,
        FrameBufferBlending::Modulate | FrameBufferBlending::Darken => Blending::Modulate,
        FrameBufferBlending::AlphaBlend | FrameBufferBlending::AlphaModulate => Blending::Alpha,
        FrameBufferBlending::Translucent | FrameBufferBlending::Brighten => Blending::Additive,
        FrameBufferBlending::Invisible => Blending::Invisible,
    });
    &[MATERIAL]
}

fn tex_modifier(class: MaterialKind, object: &ObjectProperties, state: &mut RenderState) {
    let (float, byte) = (|name| object.float(name), |name| object.byte(name));
    if state.uv_stream.is_none() {
        let source = if class == MaterialKind::TexCoordSource { u8::try_from(object.int("SourceChannel")).unwrap_or(0) } else { byte(TEX_COORD_SOURCE) };
        if source < 8 {
            state.uv_stream = Some(source);
        }
    }
    if !state.coords_named && byte(TEX_COORD_SOURCE) != TEX_COORDS_UNCHANGED {
        state.coords_named = true;
        if object.bool(TEX_COORD_PROJECTED)
            && let Some(count) = TexCoordCount::from_byte(byte(TEX_COORD_COUNT))
        {
            state.uv.push(UvModifier::Projected { count });
        }
    }
    match class {
        MaterialKind::TexPanner => {
            let [pitch, yaw, _] = object.rotator("PanDirection");
            let (pitch, yaw) = (p2_math::radians(pitch), p2_math::radians(yaw));
            let direction = [pitch.cos() * yaw.cos(), pitch.cos() * yaw.sin()];
            state.uv.push(UvModifier::Panner { direction, rate: float("PanRate") });
        }
        MaterialKind::TexRotator => {
            let offset = [float(U_OFFSET), float(V_OFFSET)];
            let rotation = object.rotator("Rotation");
            let kind = match if object.bool("ConstantRotation") { 1 } else { byte("TexRotationType") } {
                1 => TexRotation::Constant,
                2 => TexRotation::Oscillating {
                    rate: object.rotator("OscillationRate"),
                    amplitude: object.rotator("OscillationAmplitude"),
                    phase: object.rotator("OscillationPhase"),
                },
                _ => TexRotation::Fixed,
            };
            state.uv.push(UvModifier::Rotator { rotation, kind, offset });
        }
        MaterialKind::TexOscillator => {
            state.uv.push(UvModifier::Oscillator {
                rate: [float("UOscillationRate"), float("VOscillationRate")],
                phase: [float("UOscillationPhase"), float("VOscillationPhase")],
                amplitude: [float("UOscillationAmplitude"), float("VOscillationAmplitude")],
                kind: [byte("UOscillationType"), byte("VOscillationType")].map(OscillationType::from_byte),
                offset: [float(U_OFFSET), float(V_OFFSET)],
            });
        }
        MaterialKind::TexEnvMap => {
            state.env_map.get_or_insert(byte("EnvMapType"));
        }
        MaterialKind::TexScaler => {
            let scale = [float("UScale"), float("VScale")];
            let offset = [float(U_OFFSET), float(V_OFFSET)];
            state.uv.push(UvModifier::Scaler { scale, offset });
        }
        _ => {}
    }
}

impl RenderState {
    pub fn multiply_color(&mut self, color: [u8; 4]) {
        let current = self.color.unwrap_or([255; 4]);
        self.color = Some(std::array::from_fn(|i| p2_math::mul_byte_round(current[i], color[i])));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripted_textures_and_cubemaps_are_walked_classes() {
        assert!(walked_material_class("ScriptedTexture") && walked_material_class("cubemap"));
        assert!(MaterialKind::from_name("ScriptedTexture") == Some(MaterialKind::Texture));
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
        let modifiers = [UvModifier::Projected { count: TexCoordCount::Two }, UvModifier::Scaler { scale: [2.0, 1.0], offset: [0.0, 0.5] }];
        let [s, t] = drawn(UvModifier::projected_rows(&modifiers, 0.0, [256.0; 2]), [0.3, 0.7]);
        assert!((s - 0.6 / 1.2).abs() < 1e-5 && t.abs() < 1e-6, "{s} {t}");
    }

    #[test]
    fn a_rotation_out_of_the_texture_plane_feeds_the_moves_after_it() {
        let tilted = UvModifier::Rotator { rotation: [8192, 0, 0], kind: TexRotation::Fixed, offset: [0.0; 2] };
        let panned = UvModifier::Panner { direction: [1.0, 0.0], rate: 0.25 };
        let (m, w) = (uv_matrix(&[panned, tilted], 1.0, [256.0; 2]), tilted.matrix(0.0, [256.0; 2])[2]);
        let r = tilted.matrix(0.0, [256.0; 2])[0];
        assert!((0..3).all(|j| (m[0][j] - (r[j] + 0.25 * w[j])).abs() < 1e-5), "{m:?}");
    }
}