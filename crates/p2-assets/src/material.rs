use p2_package::Package;
use p2_script::{ObjectProperties, Objects, Resolve, Source};

use crate::material_class::MaterialKind;
use crate::{Error, MaterialClass, SurfaceClass, read_texture_size};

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
const MASKED_ALPHA_REF: u8 = 127;
const TEX_COORD_SOURCE: &str = "TexCoordSource";
const TEX_COORD_PROJECTED: &str = "TexCoordProjected";
const TEX_COORD_COUNT: &str = "TexCoordCount";
const U_SIZE: &str = "USize";
const V_SIZE: &str = "VSize";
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
    Switch,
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
    Brighten,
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
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    pub color_input: i32,
    pub plain_coords: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlowLayer {
    pub diffuse: i32,
    pub material: i32,
    pub mask: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlowMask {
    BaseAlpha,
    TextureAlpha,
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
    pub outer_uv: usize,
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
    Matrix { planes: [[f32; 4]; 4] },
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
    pub fn changes_with_time(&self) -> bool {
        match self {
            Self::Panner { rate, .. } => *rate != 0.0,
            Self::Rotator { kind: TexRotation::Constant, rotation, .. } => *rotation != [0; 3],
            Self::Rotator { kind: TexRotation::Oscillating { .. }, .. } | Self::Oscillator { .. } => true,
            Self::Rotator { kind: TexRotation::Fixed, .. } | Self::Scaler { .. } | Self::Matrix { .. } | Self::Projected { .. } => false,
        }
    }

    pub fn matrix(&self, seconds: f64, size: [f32; 2]) -> UvMatrix {
        let pivot = |offset: [f32; 2]| [offset[0] / size[0].max(1.0), offset[1] / size[1].max(1.0)];
        match *self {
            Self::Panner { direction, rate } => {
                let [du, dv] = direction.map(|d| (f64::from(d * rate) * seconds).fract() as f32);
                [[1.0, 0.0, du], [0.0, 1.0, dv], [0.0, 0.0, 1.0]]
            }
            Self::Scaler { scale, offset } => {
                let [u, v] = scale.map(|value| match value.recip() {
                    scale if scale.is_finite() => scale,
                    _ => 1.0,
                });
                let [du, dv] = pivot(offset);
                [[u, 0.0, du], [0.0, v, dv], [0.0, 0.0, 1.0]]
            }
            Self::Matrix { planes } => std::array::from_fn(|i| std::array::from_fn(|j| planes[j][i])),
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

// Stream coordinates start at [u, v, 1, 0]. A TexMatrix can write W for a later transform or a projected sample.
fn uv_coordinates(modifiers: &[UvModifier], seconds: f64, size: [f32; 2]) -> [[f32; 3]; 4] {
    let [u, v, z] = UV_IDENTITY;
    let mut rows = [u, v, z, [0.0; 3]];
    for modifier in modifiers {
        let [u, v, z, w] = rows;
        rows = match modifier {
            UvModifier::Matrix { planes } => std::array::from_fn(|i| {
                std::array::from_fn(|j| u[j] * planes[0][i] + v[j] * planes[1][i] + z[j] * planes[2][i] + w[j] * planes[3][i])
            }),
            _ => {
                let [a, b, c] = uv_then([u, v, z], modifier.matrix(seconds, size));
                [a, b, c, w]
            }
        };
    }
    rows
}

pub fn uv_matrix(modifiers: &[UvModifier], seconds: f64, size: [f32; 2]) -> UvMatrix {
    let [u, v, z, _] = uv_coordinates(modifiers, seconds, size);
    [u, v, z]
}

impl UvModifier {
    pub fn inherited(outer: &[Self], new_source: bool) -> impl Iterator<Item = &Self> {
        outer.iter().filter(move |modifier| !new_source || !matches!(modifier, Self::Projected { .. }))
    }

    pub fn projected_rows(modifiers: &[Self], seconds: f64, size: [f32; 2]) -> [[f32; 4]; 2] {
        let [u, v, z, w] = uv_coordinates(modifiers, seconds, size);
        let plain = |[a, b, c]: [f32; 3]| [a, b, c, 0.0];
        let count = modifiers.iter().rev().find_map(|modifier| match modifier {
            Self::Projected { count } => Some(*count),
            _ => None,
        });
        let (rows, divisor) = match count {
            Some(TexCoordCount::Two) => ([u, [0.0; 3]], v),
            Some(TexCoordCount::Three) => ([u, v], z),
            Some(TexCoordCount::Four) => ([u, v], w),
            None => return [plain(u), plain(v)],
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
    pub color_input: Option<i32>,
}

#[derive(Debug, Clone, PartialEq, Default)]
#[expect(clippy::struct_excessive_bools, reason = "independent material flags of retail's chain (`darken` the fourth)")]
pub struct RenderState {
    pub blending: Option<Blending>,
    pub two_sided: bool,
    pub uv: Vec<UvModifier>,
    pub shader_opacity: bool,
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
    /// `SelfIllumination` without a mask supplies the whole colour, without lighting.
    pub unlit: bool,
    pub glow: Option<GlowLayer>,
    pub detail: Option<DetailLayer>,
    pub specular: Option<SpecularLayer>,
    pub env_map: Option<u8>,
    pub specular_uv: Vec<UvModifier>,
    pub glow_uv: Vec<UvModifier>,
    pub glow_from_base: Option<GlowMask>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialSize {
    Bitmap([u32; 2]),
    /// The larger side of these references on each axis. 0 is no input.
    Inputs([i32; 2]),
}

/// A Combiner's mask does not count.
pub fn read_material_size<'a, R: Resolve + ?Sized>(objects: &mut Objects<'a, R>, src: Source<'a>, export: usize) -> Result<MaterialSize, Error> {
    let object = objects.read(src, export)?;
    let class = src.package.object_name(src.package.exports[export].class_index).and_then(MaterialClass::from_name);
    let input = |name| object.reference_in(name, src.package);
    Ok(match class {
        Some(MaterialClass::Combiner) => MaterialSize::Inputs([input(MATERIAL1), input(MATERIAL2)]),
        Some(MaterialClass::Shader) => {
            let diffuse = input(DIFFUSE);
            MaterialSize::Inputs([if diffuse == 0 { input(SELF_ILLUMINATION) } else { diffuse }, 0])
        }
        Some(class) if class.is_a(MaterialClass::Modifier) => MaterialSize::Inputs([input(MATERIAL), 0]),
        Some(class) if class.is_a(MaterialClass::BitmapMaterial) => {
            let declared = [U_SIZE, V_SIZE].map(|name| u32::try_from(object.int(name)).unwrap_or(0));
            // A cubemap's own mip is an empty stand-in for its faces.
            if declared == [0, 0] && class != MaterialClass::Cubemap {
                MaterialSize::Bitmap(read_texture_size(objects, src, export)?.unwrap_or_default())
            } else {
                MaterialSize::Bitmap(declared)
            }
        }
        _ => MaterialSize::Inputs([0; 2]),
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

#[derive(Debug)]
pub struct SwitchTrace {
    pub enclosing: Option<i32>,
    pub returned: bool,
}

pub fn base_texture<'a, R: Resolve + ?Sized>(
    objects: &mut Objects<'a, R>,
    src: Source<'a>,
    material: i32,
    state: &mut RenderState,
    walk: MaterialWalk,
) -> Result<BaseTexture, Error> {
    material_segment(objects, src, material, state, walk, None)
}

pub fn material_segment<'a, R: Resolve + ?Sized>(
    objects: &mut Objects<'a, R>,
    src: Source<'a>,
    material: i32,
    state: &mut RenderState,
    walk: MaterialWalk,
    mut trace: Option<&mut SwitchTrace>,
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
                if let Some(trace) = &mut trace {
                    trace.returned |= trace.enclosing == Some(current);
                }
                if state.combiner.is_none() {
                    state.combiner = Some(current);
                    state.blending.get_or_insert(Blending::Opaque);
                    if state.opacity.is_none() {
                        state.begin_stages();
                    }
                    state.opacity_override = state.opacity_override.filter(|held| held.color_input.is_some());
                }
                state.coords_named = false;
            }
            MaterialKind::WetTexture => {
                state.wet.get_or_insert(current);
            }
            MaterialKind::MaterialSwitch => {
                state.switch.get_or_insert(current);
                if trace.is_some() {
                    return Ok(BaseTexture::Stop(StopKind::Switch, current));
                }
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
            MaterialKind::FinalBlend if outer_chain => final_blend(&object, state),
            MaterialKind::ColorModifier => {
                if outer_chain {
                    state.two_sided |= object.bool("RenderTwoSided");
                    state.color_blend |= object.bool("AlphaBlend");
                    state.color_modifier = true;
                    state.color = Some(object.color(COLOR));
                }
                &[MATERIAL]
            }
            MaterialKind::OpacityModifier => {
                if outer_chain {
                    state.opacity_override = Some(OpacityOverride {
                        material: object.reference_in(OPACITY, pkg),
                        own_coords: object.bool("bOverrideTexModifier"),
                        outer: false,
                        color_input: None,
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
            MaterialKind::MaterialSwitch | MaterialKind::Modifier | MaterialKind::FinalBlend => &[MATERIAL],
            MaterialKind::TexPanner
            | MaterialKind::TexRotator
            | MaterialKind::TexOscillator
            | MaterialKind::TexEnvMap
            | MaterialKind::TexScaler
            | MaterialKind::TexMatrix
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
    if state.combiner.is_some() || (state.final_blend.is_some() && state.static_light_1x.is_none()) {
        return;
    }
    if detail != 0 {
        state.detail.get_or_insert(DetailLayer { material: detail, scale: object.float(DETAIL_SCALE) });
    }
    if state.static_light_1x.is_some() {
        return;
    }
    if !state.color_modifier {
        state.two_sided = flag("bTwoSided");
    }
    let (blending, alpha_ref) = if flag("bMasked") {
        (Blending::Masked, Some(MASKED_ALPHA_REF))
    } else if flag("bAlphaTexture") {
        (Blending::Alpha, Some(0))
    } else {
        (Blending::Opaque, None)
    };
    state.blending = Some(blending);
    state.alpha_ref = alpha_ref;
    state.depth = alpha_ref.map(|_| Depth { write: true, test: true });
}

fn shader(shader: i32, object: &ObjectProperties, pkg: &Package, state: &mut RenderState) -> &'static [&'static str] {
    let (diffuse, detail, specular) = (object.reference_in(DIFFUSE, pkg), object.reference_in(DETAIL, pkg), object.reference_in("Specular", pkg));
    let (glow, mask) = (object.reference_in(SELF_ILLUMINATION, pkg), object.reference_in("SelfIlluminationMask", pkg));
    let unlit = glow != 0 && mask == 0;
    let color_input = if unlit { glow } else { diffuse };
    if state.combiner.is_some() || state.static_light_1x.is_some() {
        return if unlit { &[SELF_ILLUMINATION] } else { &[DIFFUSE, SELF_ILLUMINATION] };
    }
    if state.final_blend.is_none() {
        state.two_sided |= object.bool(TWO_SIDED);
    }
    state.wireframe = object.bool("Wireframe");
    if detail != 0 {
        state.detail.get_or_insert(DetailLayer { material: detail, scale: object.float(DETAIL_SCALE) });
    }
    if specular != 0 {
        let mask = object.reference_in("SpecularityMask", pkg);
        state.specular.get_or_insert(SpecularLayer { material: specular, mask, mask_is_diffuse: mask != 0 && mask == diffuse, outer_uv: state.uv.len() });
    }
    let (opacity, other_package) = match &mut state.opacity_override {
        Some(held) => {
            held.color_input = Some(color_input);
            (held.material, held.outer)
        }
        None => (object.reference_in(OPACITY, pkg), false),
    };
    state.shader_opacity = opacity != 0;
    // Equal references of two packages can name different objects.
    if opacity != 0 && (other_package || opacity != color_input) {
        state.opacity = Some(OpacityLayer { material: opacity, outer_alpha: state.color.map_or(255, |color| color[3]), shader, color_input, plain_coords: state.plain_coords() });
        state.begin_stages();
    }
    let output = OutputBlending::from_byte(object.byte("OutputBlending"));
    let blending = match output {
        OutputBlending::Normal if opacity != 0 => Blending::Alpha,
        OutputBlending::Normal => Blending::Opaque,
        OutputBlending::Masked => Blending::Masked,
        OutputBlending::Modulate | OutputBlending::Darken => Blending::Modulate,
        OutputBlending::Translucent => Blending::Additive,
        OutputBlending::Brighten => Blending::Brighten,
        OutputBlending::Invisible => Blending::Invisible,
    };
    if state.blending.is_none() {
        state.blending = Some(blending);
        state.alpha_ref = (output == OutputBlending::Masked).then_some(MASKED_ALPHA_REF);
        state.darken = output == OutputBlending::Darken;
    }
    let lit_combiner = diffuse != 0 && opacity == 0 && !unlit;
    state.static_light_1x = Some(lit_combiner && !object.bool(MODULATE_STATIC_LIGHTING_2X));
    if unlit {
        state.unlit = true;
        &[SELF_ILLUMINATION]
    } else {
        if glow != 0 && diffuse != 0 {
            state.glow.get_or_insert(GlowLayer { diffuse, material: glow, mask });
        }
        &[DIFFUSE, SELF_ILLUMINATION]
    }
}

fn final_blend(object: &ObjectProperties, state: &mut RenderState) -> &'static [&'static str] {
    let alpha_ref = object.bool("AlphaTest").then(|| object.byte("AlphaRef"));
    // Each inner FinalBlend replaces the previous pass as a unit.
    state.two_sided = object.bool(TWO_SIDED);
    state.alpha_ref = alpha_ref;
    let frame_buffer = FrameBufferBlending::from_byte(object.byte("FrameBufferBlending"));
    state.final_blend = Some(FinalBlend { blending: frame_buffer, alpha_ref });
    state.depth = Some(Depth { write: object.bool("ZWrite"), test: object.bool("ZTest") });
    state.blending = Some(match frame_buffer {
        FrameBufferBlending::Overwrite if alpha_ref.is_some() => Blending::Masked,
        FrameBufferBlending::Overwrite => Blending::Opaque,
        FrameBufferBlending::Modulate | FrameBufferBlending::Darken => Blending::Modulate,
        FrameBufferBlending::AlphaBlend | FrameBufferBlending::AlphaModulate => Blending::Alpha,
        FrameBufferBlending::Translucent => Blending::Additive,
        FrameBufferBlending::Brighten => Blending::Brighten,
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
        MaterialKind::TexMatrix => {
            if let Some(planes) = object.matrix("Matrix")
                && planes.iter().flatten().all(|v| v.is_finite())
            {
                state.uv.push(UvModifier::Matrix { planes });
            }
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
    /// Colour modifiers can turn an overwrite into an alpha blend. The alpha test stays separate.
    pub fn frame_blend(&self) -> FrameBufferBlending {
        let blend = self.final_blend.map_or_else(|| match self.blending.unwrap_or(Blending::Opaque) {
            Blending::Opaque | Blending::Masked => FrameBufferBlending::Overwrite,
            Blending::Alpha => FrameBufferBlending::AlphaBlend,
            Blending::Additive => FrameBufferBlending::Translucent,
            Blending::Brighten => FrameBufferBlending::Brighten,
            Blending::Modulate if self.darken => FrameBufferBlending::Darken,
            Blending::Modulate => FrameBufferBlending::Modulate,
            Blending::Invisible => FrameBufferBlending::Invisible,
        }, |pass| pass.blending);
        if self.color_blend && blend == FrameBufferBlending::Overwrite { FrameBufferBlending::AlphaBlend } else { blend }
    }

    pub fn plain_coords(&self) -> bool {
        self.coords_named == self.uv_stream.is_some() && !self.uv.iter().any(|modifier| matches!(modifier, UvModifier::Projected { .. }))
    }

    pub fn begin_stages(&mut self) {
        self.combiner_uv = self.uv.len();
        self.combiner_uv_stream = self.uv_stream;
        self.combiner_env_map = self.env_map;
        self.combiner_color = self.color;
    }

    pub fn multiply_color(&mut self, color: [u8; 4]) {
        let current = self.color.unwrap_or([255; 4]);
        self.color = Some(std::array::from_fn(|i| p2_math::mul_byte_round(current[i], color[i])));
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-assets/material.rs"]
mod tests;
