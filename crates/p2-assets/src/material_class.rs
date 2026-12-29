#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MaterialKind {
    Texture, Cubemap, Shader, FinalBlend, ColorModifier, OpacityModifier, ConstantColor, FadeColor, VertexColor, Combiner,
    WetTexture, MaterialSwitch, Modifier, TexPanner, TexRotator, TexOscillator, TexEnvMap, TexScaler,
    TexCoordSource, TexMatrix, OtherTexModifier,
}

macro_rules! material_classes {
    ($($name:ident : $parent:ident $(=> $kind:ident)?),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum MaterialClass { Material, $($name),* }

        impl MaterialClass {
            pub const ALL: &[Self] = &[Self::Material, $(Self::$name),*];

            pub fn name(self) -> &'static str {
                match self {
                    Self::Material => "Material",
                    $(Self::$name => stringify!($name)),*
                }
            }

            pub fn parent(self) -> Option<Self> {
                match self {
                    Self::Material => None,
                    $(Self::$name => Some(Self::$parent)),*
                }
            }

            pub(crate) fn kind(self) -> Option<MaterialKind> {
                match self {
                    Self::Material => None,
                    $(Self::$name => material_classes!(@route $($kind)?)),*
                }
            }
        }
    };
    (@route $kind:ident) => { Some(MaterialKind::$kind) };
    (@route) => { None };
}

material_classes! {
    RenderedMaterial: Material,
    BitmapMaterial: RenderedMaterial,
    Texture: BitmapMaterial => Texture,
    Cubemap: Texture => Cubemap,
    MovieTexture: Texture => Texture,
    ScriptedTexture: Texture => Texture,
    FractalTexture: Texture,
    FireTexture: FractalTexture => Texture,
    IceTexture: FractalTexture => Texture,
    WaterTexture: FractalTexture,
    FluidTexture: WaterTexture => Texture,
    WaveTexture: WaterTexture => Texture,
    WetTexture: WaterTexture => WetTexture,
    ShadowBitmapMaterial: BitmapMaterial,
    ParticleMaterial: RenderedMaterial,
    TerrainMaterial: RenderedMaterial,
    Shader: RenderedMaterial => Shader,
    VertexColor: RenderedMaterial => VertexColor,
    ConstantMaterial: RenderedMaterial,
    ConstantColor: ConstantMaterial => ConstantColor,
    FadeColor: ConstantMaterial => FadeColor,
    Combiner: Material => Combiner,
    Modifier: Material => Modifier,
    MaterialSwitch: Modifier => MaterialSwitch,
    FinalBlend: Modifier => FinalBlend,
    ColorModifier: Modifier => ColorModifier,
    OpacityModifier: Modifier => OpacityModifier,
    MatTypeModifier: Modifier => Modifier,
    TexModifier: Modifier => OtherTexModifier,
    TexCoordSource: TexModifier => TexCoordSource,
    TexEnvMap: TexModifier => TexEnvMap,
    TexMatrix: TexModifier => TexMatrix,
    TexOscillator: TexModifier => TexOscillator,
    TexPanner: TexModifier => TexPanner,
    TexRotator: TexModifier => TexRotator,
    TexScaler: TexModifier => TexScaler,
}

impl MaterialClass {
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|class| class.name().eq_ignore_ascii_case(name))
    }

    pub fn is_a(self, base: Self) -> bool {
        std::iter::successors(Some(self), |c| c.parent()).any(|class| class == base)
    }
}

pub fn walked_material_class(name: &str) -> bool {
    MaterialClass::from_name(name).and_then(MaterialClass::kind).is_some()
}
