use p2_package::Package;
use p2_script::{ObjectProperties, Objects, Resolve, Source};

use crate::material_class::MaterialKind;
use crate::{Error, MaterialClass, SurfaceClass};

const MATERIAL: &str = "Material";
const MATERIAL1: &str = "Material1";
const MATERIAL2: &str = "Material2";
const MASK: &str = "Mask";
const COMBINE_OPERATION: &str = "CombineOperation";
const COLOR: &str = "Color";
const DETAIL: &str = "Detail";
const DETAIL_SCALE: &str = "DetailScale";
const DIFFUSE: &str = "Diffuse";
const OPACITY: &str = "Opacity";
const TWO_SIDED: &str = "TwoSided";
const SELF_ILLUMINATION: &str = "SelfIllumination";
const U_OFFSET: &str = "UOffset";
const V_OFFSET: &str = "VOffset";
const WORLD_ENV_MAP: u8 = 10;
const CAMERA_ENV_MAP: u8 = 11;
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

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum OscillationType or Self::Other {
        Pan = 0,
        Stretch = 1,
        StretchRepeat = 2,
        Other = 3,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum TexCoordCount or None {
        Two = 0,
        Three = 1,
        Four = 2,
    }
}

p2_math::retail_enum! {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum OutputBlending or Self::Invisible {
        Normal = 0,
        Masked = 1,
        Modulate = 2,
        Translucent = 3,
        Invisible = 4,
        Brighten = 5,
        Darken = 6,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FrameBufferBlending or Self::Invisible {
        Overwrite = 0,
        Modulate = 1,
        AlphaBlend = 2,
        AlphaModulate = 3,
        Translucent = 4,
        Darken = 5,
        Brighten = 6,
        Invisible = 7,
    }
}

impl FrameBufferBlending {
    pub fn byte(self) -> u8 {
        self as u8
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum ColorOperation or Self::Other {
        Material1 = 0,
        Material2 = 1,
        Multiply = 2,
        Add = 3,
        Subtract = 4,
        AlphaBlendWithMask = 5,
        AddWithMaskModulation = 6,
        Mask = 7,
        Other = 8,
    }
}

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub enum AlphaOperation or Self::Material2 {
        Mask = 0,
        Multiply = 1,
        Add = 2,
        Material1 = 3,
        Material2 = 4,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpacityLayer {
    pub material: i32,
    pub outer_alpha: u8,
    pub shader: i32,
    pub diffuse: i32,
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
    pub fn inherited(outer: &[Self], new_source: bool) -> impl Iterator<Item = &Self> {
        outer.iter().filter(move |modifier| !new_source || !matches!(modifier, Self::Projected { .. }))
    }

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

p2_math::retail_enum! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FadeKind or Self::Other {
        Linear = 0,
        Sinusoidal = 1,
        Other = 2,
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

/// The innermost `OpacityModifier` of a modifier chain. Only a `Shader` below it in the same chain takes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpacityOverride {
    /// 0 clears the shader's own opacity.
    pub material: i32,
    /// The opacity does not inherit the texture coordinates above the shader.
    pub own_coords: bool,
    /// `material` belongs to a package the walk has left.
    pub outer: bool,
    pub diffuse: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
#[expect(clippy::struct_excessive_bools, reason = "independent material flags of retail's chain (`darken` the fourth)")]
pub struct RenderState {
    pub blending: Option<Blending>,
    pub two_sided: bool,
    pub uv: Vec<UvModifier>,
    pub opacity: Option<OpacityLayer>,
    pub opacity_override: Option<OpacityOverride>,
    pub wet: Option<i32>,
    pub color: Option<[u8; 4]>,
    pub color_blend: bool,
    pub color_modifier: bool,
    pub darken: bool,
    pub alpha_ref: Option<u8>,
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
    pub combiner_uv_stream: Option<u8>,
    pub combiner_env_map: Option<u8>,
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

pub const MAX_MATERIAL_DEPTH: usize = 16;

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
        let Some(class) = MaterialClass::from_name(name).and_then(MaterialClass::kind) else { return Ok(BaseTexture::None) };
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
                    state.combiner_uv_stream = state.uv_stream;
                    state.combiner_env_map = state.env_map;
                    state.combiner_color = state.color;
                    state.opacity_override = state.opacity_override.filter(|held| held.diffuse.is_some());
                }
                state.coords_named = false;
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
        let outer_chain = state.combiner.is_none() && state.static_light_1x.is_none();
        let follow: &[&str] = match class {
            MaterialKind::Cubemap => return Ok(BaseTexture::Cubemap(current)),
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
            MaterialKind::Shader => shader(current, &object, pkg, state),
            MaterialKind::FinalBlend => final_blend(&object, state),
            MaterialKind::ColorModifier => {
                state.two_sided |= object.bool("RenderTwoSided");
                state.color_blend |= object.bool("AlphaBlend");
                if outer_chain {
                    state.color_modifier = true;
                    state.color = Some(object.color(COLOR));
                } else {
                    state.multiply_color(object.color(COLOR));
                }
                &[MATERIAL]
            }
            MaterialKind::OpacityModifier => {
                if outer_chain {
                    state.opacity_override = Some(OpacityOverride {
                        material: object.reference_in(OPACITY, pkg),
                        own_coords: object.bool("bOverrideTexModifier"),
                        outer: false,
                        diffuse: None,
                    });
                }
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

fn shader(shader: i32, object: &ObjectProperties, pkg: &Package, state: &mut RenderState) -> &'static [&'static str] {
    let (diffuse, detail, specular) = (object.reference_in(DIFFUSE, pkg), object.reference_in(DETAIL, pkg), object.reference_in("Specular", pkg));
    state.two_sided |= object.bool(TWO_SIDED);
    state.wireframe |= object.bool("Wireframe");
    if detail != 0 {
        state.detail.get_or_insert(DetailLayer { material: detail, scale: object.float(DETAIL_SCALE) });
    }
    if specular != 0 {
        let mask = object.reference_in("SpecularityMask", pkg);
        state.specular.get_or_insert(SpecularLayer { material: specular, mask, mask_is_diffuse: mask != 0 && mask == diffuse });
    }
    let outermost = state.combiner.is_none() && state.static_light_1x.is_none();
    let (opacity, other_package) = match &mut state.opacity_override {
        _ if !outermost => (0, false),
        Some(held) => {
            held.diffuse = Some(diffuse);
            (held.material, held.outer)
        }
        None => (object.reference_in(OPACITY, pkg), false),
    };
    // Equal references of two packages can name different objects.
    if opacity != 0 && (other_package || opacity != diffuse) {
        state.opacity = Some(OpacityLayer { material: opacity, outer_alpha: state.color.map_or(255, |color| color[3]), shader, diffuse });
        (state.combiner_uv, state.combiner_uv_stream) = (state.uv.len(), state.uv_stream);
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
    // Each inner FinalBlend replaces the previous pass as a unit.
    if state.final_blend.is_some() {
        state.blending = None;
        state.two_sided = false;
    }
    state.two_sided |= object.bool(TWO_SIDED);
    state.alpha_ref = alpha_ref;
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
    let source = match class {
        MaterialKind::TexCoordSource => u8::try_from(object.int("SourceChannel")).ok().filter(|&source| source < 8).unwrap_or(0),
        MaterialKind::TexEnvMap => if byte("EnvMapType") == 0 { WORLD_ENV_MAP } else { CAMERA_ENV_MAP },
        _ => byte(TEX_COORD_SOURCE),
    };
    if !state.coords_named && source != TEX_COORDS_UNCHANGED {
        state.coords_named = true;
        state.uv_stream = (source < 8).then_some(source);
        state.env_map = match source {
            WORLD_ENV_MAP => Some(0),
            CAMERA_ENV_MAP => Some(1),
            _ => None,
        };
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
#[path = "../../p2-tests/unit/p2-assets/material.rs"]
mod tests;
