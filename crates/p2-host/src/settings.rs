use std::path::{Path, PathBuf};
use std::sync::Arc;

use bevy::ecs::prelude::{Local, Res};
use p2_bevy_assets::TextureQuality;
use p2_bevy_assets::library::SYSTEM_FOLDER;
use p2_package::{Ini, ini_truthy};
use rustc_hash::FxHashMap;

use crate::game_dir::game_folder;
use crate::window::ENGINE_SECTION;

pub const SETTINGS_FILE: &str = "Settings.ini";
const INI_EXTENSION: &str = "ini";
const TEMP_EXTENSION: &str = "tmp";
const DEVICES: [&str; 3] = ["RenderDevice", "AudioDevice", "ViewportManager"];

pub fn machine_sections(engine: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let fixed = [ENGINE_SECTION, p2_handoff::MODERN_SETTINGS_SECTION].map(str::to_owned);
    fixed.into_iter().chain(DEVICES.into_iter().filter_map(engine)).map(|section| section.to_ascii_lowercase()).collect()
}

const LEGACY_MOVED: &str = "Settings.ini.before-per-file";

pub fn retire_legacy_settings(folder: &Path) {
    let file = folder.join(SETTINGS_FILE);
    if file.is_file() {
        crate::inis::move_aside(&file, LEGACY_MOVED);
    }
}

pub fn read_settings(folder: Option<PathBuf>) -> Ini {
    let bytes = folder.and_then(|folder| std::fs::read(folder.join(SETTINGS_FILE)).ok()).unwrap_or_default();
    // Earlier builds wrote this file as UTF-8; the next save writes it in the ini encoding retail reads.
    match std::str::from_utf8(&bytes) {
        Ok(text) if !text.is_ascii() => Ini::parse(text),
        _ => Ini::from_bytes(&bytes),
    }
}

/// From `[Engine.Engine]` only the device choices are shared, never a game's own menu or game class.
pub fn machine_settings(data: Option<PathBuf>) -> Ini {
    let mut shared = read_settings(data);
    shared.retain_keys(shared_key);
    shared
}

fn shared_key(section: &str, key: &str) -> bool {
    !section.eq_ignore_ascii_case(ENGINE_SECTION) || DEVICES.iter().any(|device| device.eq_ignore_ascii_case(key))
}

fn machine_keys(written: &Ini, machine: &[String]) -> Ini {
    let mut keys = written.clone();
    keys.retain_sections(|section| machine.contains(&section.to_ascii_lowercase()));
    keys.retain_keys(shared_key);
    keys
}

pub fn share_machine_keys(data: &Path, written: &Ini, machine: &[String]) {
    let mut shared = read_settings(Some(data.to_path_buf()));
    shared.overlay_keys(&machine_keys(written, machine), |_, _| true);
    write_ini(&data.join(SETTINGS_FILE), &shared);
}

pub fn config_copies() -> Vec<PathBuf> {
    let entries = game_folder().and_then(|folder| std::fs::read_dir(folder.join(SYSTEM_FOLDER)).ok()).into_iter().flatten();
    entries.filter_map(|entry| Some(entry.ok()?.path())).filter(|path| path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(INI_EXTENSION))).collect()
}

pub fn write_ini(file: &Path, ini: &Ini) {
    let temp = file.with_extension(TEMP_EXTENSION);
    let saved = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
        std::fs::write(&temp, p2_package::file_bytes(&ini.to_text()))?;
        std::fs::rename(&temp, file)
    });
    if let Err(error) = saved {
        bevy::log::warn!("saving {}: {error}", file.display());
    }
}

pub const QUERIES: &[&str] = &[
    USE_VSYNC,
    BRIGHTNESS,
    CONTRAST,
    GAMMA,
    USE_TRIPLE_BUFFERING,
    LEVEL_OF_ANISOTROPY,
    USE_TRILINEAR,
    DISPLAY_NUMBER,
    DETAIL_TEXTURES,
    DETAIL_TEX_MIP_BIAS,
    DEFAULT_TEX_MIP_BIAS,
    TEXTURE_DETAIL[0],
    TEXTURE_DETAIL[1],
    TEXTURE_DETAIL[2],
    TEXTURE_DETAIL[3],
    TEXTURE_DETAIL[4],
    TEXTURE_MIN_LOD,
    TEXTURE_MAX_LOD,
    NO_FRACTAL_ANIM,
    MODERN_GRAPHICS,
    MODERN_PRESET,
    MODERN_SHADOW_QUALITY,
    MODERN_SHADOWS,
    MODERN_SHADOW_DISTANCE,
    MODERN_SHADOW_SOFTNESS,
    MODERN_LAMP_SHADOWS,
    MODERN_CONTACT_SHADOWS,
    MODERN_AO,
    MODERN_INDIRECT,
    MODERN_ANTI_ALIASING,
    MODERN_AA_QUALITY,
    MODERN_FILTERING,
    MODERN_RENDER_SCALE,
    MODERN_PHOTO_FULL_SIZE,
    MODERN_PHOTO_SCALE,
    MODERN_BLOOM,
    MODERN_SHARPEN,
    MODERN_RELIEF,
    MODERN_SPECULAR,
    MODERN_TERRAIN_DETAIL,
    MODERN_GOD_RAYS,
    MODERN_VIGNETTE,
    MODERN_CHROMATIC_ABERRATION,
    MODERN_SATURATION,
    MODERN_REFLECTIONS,
    MODERN_REFLECTION_STRENGTH,
    MODERN_PARTICLE_LIGHT,
    MODERN_FIRE_LIGHT,
    MODERN_SOFT_PARTICLES,
    MODERN_DECAL_AGING,
    MODERN_WOUNDS,
    MODERN_PICKUP_GLOW,
    MODERN_SCREEN_BLOOD,
    MODERN_GORE,
    MODERN_INJURIES,
    MODERN_SHARP_HUD,
    MODERN_WIDE_VIEW,
    MODERN_HUD_SAFE_AREA,
    MODERN_PANINI,
    MODERN_FADE_IN,
    MODERN_FOOT_PLACEMENT,
    MODERN_HIT_REACTIONS,
    MODERN_LAMP_SIZE,
    MODERN_LIQUID_FLOW,
    MODERN_LIQUIDS,
    MODERN_GPU_PARTICLES,
    MODERN_TESSELLATION,
    MODERN_PHOTO_ACTIVE,
    MODERN_PHOTO_FOV,
    MODERN_PHOTO_FOCUS,
    MODERN_PHOTO_BLUR,
    MODERN_PHOTO_EXPOSURE,
    MODERN_PHOTO_SATURATION,
    MODERN_PHOTO_CONTRAST,
    MODERN_PHOTO_VIGNETTE,
    MODERN_PHOTO_BLOOM,
    MODERN_PHOTO_GOD_RAYS,
    MODERN_PHOTO_FRINGE,
    MODERN_PHOTO_SHARPEN,
    MODERN_PHOTO_WARMTH,
    MODERN_PHOTO_HIDE_PLAYER,
    MSAA,
    FLUID_DETAIL,
];

const TEXTURE_DETAIL: [&str; 5] = [
    "ini:Engine.Engine.ViewportManager TextureDetailWorld",
    "ini:Engine.Engine.ViewportManager TextureDetailSkin",
    "ini:Engine.Engine.ViewportManager TextureDetailLightmap",
    "ini:Engine.Engine.ViewportManager TextureDetailTerrain",
    "ini:Engine.Engine.ViewportManager TextureDetailWeapon",
];
const TEXTURE_MIN_LOD: &str = "ini:Engine.Engine.ViewportManager TextureMinLOD";
const TEXTURE_MAX_LOD: &str = "ini:Engine.Engine.ViewportManager TextureMaxLOD";
const NO_FRACTAL_ANIM: &str = "ini:Engine.Engine.ViewportManager NoFractalAnim";
const LEVEL_OF_ANISOTROPY: &str = "ini:Engine.Engine.RenderDevice LevelOfAnisotropy";
const USE_TRILINEAR: &str = "ini:Engine.Engine.RenderDevice UseTrilinear";
const DISPLAY_NUMBER: &str = "ini:Engine.Engine.RenderDevice DisplayNumber";
const DETAIL_TEXTURES: &str = "ini:Engine.Engine.RenderDevice DetailTextures";
const DETAIL_TEX_MIP_BIAS: &str = "ini:Engine.Engine.RenderDevice DetailTexMipBias";
const DEFAULT_TEX_MIP_BIAS: &str = "ini:Engine.Engine.RenderDevice DefaultTexMipBias";
pub const SHIPPED_TEX_MIP_BIAS: f32 = -0.5;

pub const USE_VSYNC: &str = "ini:Engine.Engine.RenderDevice UseVSync";
pub const USE_TRIPLE_BUFFERING: &str = "ini:Engine.Engine.RenderDevice UseTripleBuffering";
pub const BRIGHTNESS: &str = "ini:Engine.Engine.ViewportManager Brightness";
pub const CONTRAST: &str = "ini:Engine.Engine.ViewportManager Contrast";
pub const GAMMA: &str = "ini:Engine.Engine.ViewportManager Gamma";

pub const MSAA: &str = "ini:Engine.Engine.RenderDevice MSAA";
pub const FLUID_DETAIL: &str = "Postal2Game.P2GameInfo FluidDetail";
pub const NORMAL_FLUID_DETAIL: i32 = 5;

pub const MODERN_GRAPHICS: &str = "ini:Engine.Engine.RenderDevice ModernGraphics";

pub const MODERN_PRESET: &str = "ini:Engine.Engine.RenderDevice ModernPreset";
pub const MODERN_SHADOW_QUALITY: &str = "ini:Engine.Engine.RenderDevice ModernShadowQuality";
pub const MODERN_SHADOWS: &str = "ini:Engine.Engine.RenderDevice ModernSunShadows";
pub const MODERN_SHADOW_DISTANCE: &str = "ini:Engine.Engine.RenderDevice ModernShadowDistance";
pub const MODERN_SHADOW_SOFTNESS: &str = "ini:Engine.Engine.RenderDevice ModernShadowSoftness";
pub const MODERN_LAMP_SHADOWS: &str = "ini:Engine.Engine.RenderDevice ModernLampShadows";
pub const MODERN_CONTACT_SHADOWS: &str = "ini:Engine.Engine.RenderDevice ModernContactShadows";
pub const MODERN_AO: &str = "ini:Engine.Engine.RenderDevice ModernAO";
pub const MODERN_INDIRECT: &str = "ini:Engine.Engine.RenderDevice ModernIndirect";
pub const MODERN_ANTI_ALIASING: &str = "ini:Engine.Engine.RenderDevice ModernAntiAliasing";
pub const MODERN_AA_QUALITY: &str = "ini:Engine.Engine.RenderDevice ModernAAQuality";
pub const MODERN_FILTERING: &str = "ini:Engine.Engine.RenderDevice ModernFiltering";
pub const MODERN_RENDER_SCALE: &str = "ini:Engine.Engine.RenderDevice ModernRenderScale";
pub const MODERN_PHOTO_FULL_SIZE: &str = "ini:Engine.Engine.RenderDevice ModernPhotoFullSize";
pub const MODERN_PHOTO_SCALE: &str = "ini:Engine.Engine.RenderDevice ModernPhotoScale";
pub const MODERN_BLOOM: &str = "ini:Engine.Engine.RenderDevice ModernBloom";
pub const MODERN_SHARPEN: &str = "ini:Engine.Engine.RenderDevice ModernSharpen";
pub const MODERN_RELIEF: &str = "ini:Engine.Engine.RenderDevice ModernRelief";
pub const MODERN_SPECULAR: &str = "ini:Engine.Engine.RenderDevice ModernSpecular";
pub const MODERN_TERRAIN_DETAIL: &str = "ini:Engine.Engine.RenderDevice ModernTerrainDetail";
pub const MODERN_GOD_RAYS: &str = "ini:Engine.Engine.RenderDevice ModernGodRays";
pub const MODERN_VIGNETTE: &str = "ini:Engine.Engine.RenderDevice ModernVignette";
pub const MODERN_CHROMATIC_ABERRATION: &str = "ini:Engine.Engine.RenderDevice ModernChromaticAberration";
pub const MODERN_SATURATION: &str = "ini:Engine.Engine.RenderDevice ModernSaturation";
pub const MODERN_REFLECTIONS: &str = "ini:Engine.Engine.RenderDevice ModernReflections";
pub const MODERN_REFLECTION_STRENGTH: &str = "ini:Engine.Engine.RenderDevice ModernReflectionStrength";
pub const MODERN_PARTICLE_LIGHT: &str = "ini:Engine.Engine.RenderDevice ModernParticleLight";
pub const MODERN_FIRE_LIGHT: &str = "ini:Engine.Engine.RenderDevice ModernFireLight";
pub const MODERN_SOFT_PARTICLES: &str = "ini:Engine.Engine.RenderDevice ModernSoftParticles";
pub const MODERN_DECAL_AGING: &str = "ini:Engine.Engine.RenderDevice ModernDecalAging";
pub const MODERN_WOUNDS: &str = "ini:Engine.Engine.RenderDevice ModernWounds";
pub const MODERN_PICKUP_GLOW: &str = "ini:Engine.Engine.RenderDevice ModernPickupGlow";
pub const MODERN_SCREEN_BLOOD: &str = "ini:Engine.Engine.RenderDevice ModernScreenBlood";
pub const MODERN_GORE: &str = "ini:Engine.Engine.RenderDevice ModernGore";
pub const MODERN_INJURIES: &str = "ini:Engine.Engine.RenderDevice ModernInjuries";
pub const MODERN_SHARP_HUD: &str = "ini:Engine.Engine.RenderDevice ModernSharpHud";
pub const MODERN_WIDE_VIEW: &str = "ini:Engine.Engine.RenderDevice ModernWideView";
pub const MODERN_HUD_SAFE_AREA: &str = "ini:Engine.Engine.RenderDevice ModernHudSafeArea";
pub const MODERN_PANINI: &str = "ini:Engine.Engine.RenderDevice ModernPanini";
pub const MODERN_FADE_IN: &str = "ini:Engine.Engine.RenderDevice ModernFadeIn";
pub const MODERN_FOOT_PLACEMENT: &str = "ini:Engine.Engine.RenderDevice ModernFootPlacement";
pub const MODERN_HIT_REACTIONS: &str = "ini:Engine.Engine.RenderDevice ModernHitReactions";
pub const MODERN_LAMP_SIZE: &str = "ini:Engine.Engine.RenderDevice ModernLampSize";
pub const MODERN_LIQUID_FLOW: &str = "ini:Engine.Engine.RenderDevice ModernLiquidFlow";
pub const MODERN_LIQUIDS: &str = "ini:Engine.Engine.RenderDevice ModernLiquids";
pub const MODERN_GPU_PARTICLES: &str = "ini:Engine.Engine.RenderDevice ModernGpuParticles";
pub const MODERN_TESSELLATION: &str = "ini:Engine.Engine.RenderDevice ModernTessellation";
pub const MODERN_PHOTO_ACTIVE: &str = "ini:Engine.Engine.RenderDevice ModernPhotoActive";
pub const MODERN_PHOTO_FOV: &str = "ini:Engine.Engine.RenderDevice ModernPhotoFov";
pub const MODERN_PHOTO_FOCUS: &str = "ini:Engine.Engine.RenderDevice ModernPhotoFocus";
pub const MODERN_PHOTO_BLUR: &str = "ini:Engine.Engine.RenderDevice ModernPhotoBlur";
pub const MODERN_PHOTO_EXPOSURE: &str = "ini:Engine.Engine.RenderDevice ModernPhotoExposure";
pub const MODERN_PHOTO_SATURATION: &str = "ini:Engine.Engine.RenderDevice ModernPhotoSaturation";
pub const MODERN_PHOTO_CONTRAST: &str = "ini:Engine.Engine.RenderDevice ModernPhotoContrast";
pub const MODERN_PHOTO_VIGNETTE: &str = "ini:Engine.Engine.RenderDevice ModernPhotoVignette";
pub const MODERN_PHOTO_BLOOM: &str = "ini:Engine.Engine.RenderDevice ModernPhotoBloom";
pub const MODERN_PHOTO_GOD_RAYS: &str = "ini:Engine.Engine.RenderDevice ModernPhotoGodRays";
pub const MODERN_PHOTO_FRINGE: &str = "ini:Engine.Engine.RenderDevice ModernPhotoFringe";
pub const MODERN_PHOTO_SHARPEN: &str = "ini:Engine.Engine.RenderDevice ModernPhotoSharpen";
pub const MODERN_PHOTO_WARMTH: &str = "ini:Engine.Engine.RenderDevice ModernPhotoWarmth";
pub const MODERN_PHOTO_HIDE_PLAYER: &str = "ini:Engine.Engine.RenderDevice ModernPhotoHidePlayer";

const PHOTO_TWINS: [(ModernLevel, ModernLevel); 6] = [
    (ModernLevel::Saturation, ModernLevel::PhotoSaturation),
    (ModernLevel::Vignette, ModernLevel::PhotoVignette),
    (ModernLevel::Bloom, ModernLevel::PhotoBloom),
    (ModernLevel::GodRays, ModernLevel::PhotoGodRays),
    (ModernLevel::ChromaticAberration, ModernLevel::PhotoFringe),
    (ModernLevel::Sharpen, ModernLevel::PhotoSharpen),
];

const PHOTO_FOV_LEAST: u8 = 10;

pub const NEUTRAL_LEVEL: u8 = 5;
pub const SHARP_SOFTNESS: u8 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModernLevel {
    Shadows,
    ShadowDistance,
    LampShadows,
    ContactShadows,
    Ao,
    Indirect,
    AntiAliasing,
    AaQuality,
    Filtering,
    RenderScale,
    PhotoFullSize,
    PhotoScale,
    Bloom,
    Sharpen,
    GodRays,
    Vignette,
    ChromaticAberration,
    Saturation,
    Reflections,
    ReflectionStrength,
    ParticleLight,
    FireLight,
    SoftParticles,
    DecalAging,
    Wounds,
    SharpHud,
    WideView,
    HudSafeArea,
    Panini,
    FadeIn,
    FootPlacement,
    HitReactions,
    LampSize,
    LiquidFlow,
    Liquids,
    GpuParticles,
    Tessellation,
    PhotoActive,
    PhotoFov,
    PhotoFocus,
    PhotoBlur,
    PhotoExposure,
    PhotoSaturation,
    PhotoContrast,
    PhotoVignette,
    PhotoBloom,
    PhotoGodRays,
    PhotoFringe,
    PhotoSharpen,
    PhotoWarmth,
    PhotoHidePlayer,
    ShadowSoftness,
    PickupGlow,
    ScreenBlood,
    Gore,
    Injuries,
    ShadowQuality,
}

impl ModernLevel {
    pub const ALL: [Self; 57] = [
        Self::Shadows,
        Self::ShadowDistance,
        Self::LampShadows,
        Self::ContactShadows,
        Self::Ao,
        Self::Indirect,
        Self::AntiAliasing,
        Self::AaQuality,
        Self::Filtering,
        Self::RenderScale,
        Self::PhotoFullSize,
        Self::PhotoScale,
        Self::Bloom,
        Self::Sharpen,
        Self::GodRays,
        Self::Vignette,
        Self::ChromaticAberration,
        Self::Saturation,
        Self::Reflections,
        Self::ReflectionStrength,
        Self::ParticleLight,
        Self::FireLight,
        Self::SoftParticles,
        Self::DecalAging,
        Self::Wounds,
        Self::SharpHud,
        Self::WideView,
        Self::HudSafeArea,
        Self::Panini,
        Self::FadeIn,
        Self::FootPlacement,
        Self::HitReactions,
        Self::LampSize,
        Self::LiquidFlow,
        Self::Liquids,
        Self::GpuParticles,
        Self::Tessellation,
        Self::PhotoActive,
        Self::PhotoFov,
        Self::PhotoFocus,
        Self::PhotoBlur,
        Self::PhotoExposure,
        Self::PhotoSaturation,
        Self::PhotoContrast,
        Self::PhotoVignette,
        Self::PhotoBloom,
        Self::PhotoGodRays,
        Self::PhotoFringe,
        Self::PhotoSharpen,
        Self::PhotoWarmth,
        Self::PhotoHidePlayer,
        Self::ShadowSoftness,
        Self::PickupGlow,
        Self::ScreenBlood,
        Self::Gore,
        Self::Injuries,
        Self::ShadowQuality,
    ];

    const fn row(self) -> (&'static str, u8, u8) {
        match self {
            Self::Shadows => (MODERN_SHADOWS, 3, 4),
            Self::ShadowDistance => (MODERN_SHADOW_DISTANCE, 4, 5),
            Self::LampShadows => (MODERN_LAMP_SHADOWS, 3, 4),
            Self::ContactShadows => (MODERN_CONTACT_SHADOWS, 1, 2),
            Self::Ao => (MODERN_AO, 2, 3),
            Self::Indirect => (MODERN_INDIRECT, 1, 2),
            Self::AntiAliasing => (MODERN_ANTI_ALIASING, 2, 2),
            Self::AaQuality => (MODERN_AA_QUALITY, 2, 3),
            Self::Filtering => (MODERN_FILTERING, 0, 4),
            Self::RenderScale => (MODERN_RENDER_SCALE, 4, 7),
            Self::PhotoFullSize => (MODERN_PHOTO_FULL_SIZE, 0, 1),
            Self::PhotoScale => (MODERN_PHOTO_SCALE, 0, 4),
            Self::Bloom => (MODERN_BLOOM, 8, 10),
            Self::Sharpen => (MODERN_SHARPEN, 4, 10),
            Self::GodRays => (MODERN_GOD_RAYS, 5, 10),
            Self::Vignette => (MODERN_VIGNETTE, 2, 10),
            Self::ChromaticAberration => (MODERN_CHROMATIC_ABERRATION, 0, 10),
            Self::Saturation => (MODERN_SATURATION, NEUTRAL_LEVEL, 10),
            Self::Reflections => (MODERN_REFLECTIONS, 2, 3),
            Self::ReflectionStrength => (MODERN_REFLECTION_STRENGTH, 10, 10),
            Self::ParticleLight => (MODERN_PARTICLE_LIGHT, 1, 1),
            Self::FireLight => (MODERN_FIRE_LIGHT, 1, 1),
            Self::SoftParticles => (MODERN_SOFT_PARTICLES, 5, 10),
            Self::DecalAging => (MODERN_DECAL_AGING, 1, 1),
            Self::Wounds => (MODERN_WOUNDS, 1, 1),
            Self::SharpHud => (MODERN_SHARP_HUD, 1, 2),
            Self::WideView => (MODERN_WIDE_VIEW, 1, 1),
            Self::HudSafeArea => (MODERN_HUD_SAFE_AREA, 1, 1),
            Self::Panini => (MODERN_PANINI, 0, 10),
            Self::FadeIn => (MODERN_FADE_IN, 4, 10),
            Self::FootPlacement => (MODERN_FOOT_PLACEMENT, 1, 1),
            Self::HitReactions => (MODERN_HIT_REACTIONS, 5, 10),
            Self::LampSize => (MODERN_LAMP_SIZE, 5, 10),
            Self::LiquidFlow => (MODERN_LIQUID_FLOW, 1, 1),
            Self::Liquids => (MODERN_LIQUIDS, 6, 10),
            Self::GpuParticles => (MODERN_GPU_PARTICLES, 5, 10),
            Self::Tessellation => (MODERN_TESSELLATION, 0, 1),
            Self::PhotoActive => (MODERN_PHOTO_ACTIVE, 0, 1),
            Self::PhotoFov => (MODERN_PHOTO_FOV, 0, 150),
            Self::PhotoFocus => (MODERN_PHOTO_FOCUS, 0, 36),
            Self::PhotoBlur => (MODERN_PHOTO_BLUR, 0, 10),
            Self::PhotoExposure => (MODERN_PHOTO_EXPOSURE, NEUTRAL_LEVEL, 10),
            Self::PhotoSaturation => (MODERN_PHOTO_SATURATION, NEUTRAL_LEVEL, 10),
            Self::PhotoContrast => (MODERN_PHOTO_CONTRAST, NEUTRAL_LEVEL, 10),
            Self::PhotoVignette => (MODERN_PHOTO_VIGNETTE, 2, 10),
            Self::PhotoBloom => (MODERN_PHOTO_BLOOM, 5, 10),
            Self::PhotoGodRays => (MODERN_PHOTO_GOD_RAYS, 5, 10),
            Self::PhotoFringe => (MODERN_PHOTO_FRINGE, 0, 10),
            Self::PhotoSharpen => (MODERN_PHOTO_SHARPEN, 4, 10),
            Self::PhotoWarmth => (MODERN_PHOTO_WARMTH, NEUTRAL_LEVEL, 10),
            Self::PhotoHidePlayer => (MODERN_PHOTO_HIDE_PLAYER, 0, 1),
            Self::ShadowSoftness => (MODERN_SHADOW_SOFTNESS, SHARP_SOFTNESS, 2),
            Self::PickupGlow => (MODERN_PICKUP_GLOW, 1, 1),
            Self::ScreenBlood => (MODERN_SCREEN_BLOOD, 1, 1),
            Self::Gore => (MODERN_GORE, 1, 1),
            Self::Injuries => (MODERN_INJURIES, 1, 1),
            Self::ShadowQuality => (MODERN_SHADOW_QUALITY, 3, 4),
        }
    }
}


#[derive(Debug, Clone, PartialEq, bevy::ecs::resource::Resource)]
pub struct Settings {
    raw: Arc<FxHashMap<&'static str, String>>,
    modern: bool,
    levels: [u8; ModernLevel::ALL.len()],
}

impl Default for Settings {
    fn default() -> Self {
        let mut settings = Self { raw: Arc::default(), modern: false, levels: [0; ModernLevel::ALL.len()] };
        settings.levels = settings.resolve_levels();
        settings
    }
}

impl Settings {
    pub fn read(mut get: impl FnMut(&str) -> String) -> Self {
        let raw: FxHashMap<_, _> = QUERIES.iter().map(|&query| (query, get(query))).collect();
        let modern = raw.get(MODERN_GRAPHICS).is_some_and(|value| ini_truthy(value));
        let mut settings = Self { raw: Arc::new(raw), modern, levels: [0; ModernLevel::ALL.len()] };
        settings.levels = settings.resolve_levels();
        settings
    }

    pub fn text(&self, query: &str) -> &str {
        self.raw.get(query).map_or("", String::as_str)
    }

    pub fn flag(&self, query: &str) -> bool {
        ini_truthy(self.text(query))
    }

    pub fn number(&self, query: &str, default: f32) -> f32 {
        self.text(query).trim().parse().unwrap_or(default)
    }

    fn finite_number(&self, query: &str, default: f32) -> f32 {
        let value = self.number(query, default);
        if value.is_finite() { value } else { default }
    }

    pub fn texture_mip_bias(&self) -> f32 {
        self.finite_number(DEFAULT_TEX_MIP_BIAS, SHIPPED_TEX_MIP_BIAS)
    }

    pub fn texture_quality(&self) -> TextureQuality {
        let detail = TEXTURE_DETAIL.map(|query| TextureQuality::detail_level(self.text(query)));
        let default = TextureQuality::default();
        let detail_bias = self.finite_number(DETAIL_TEX_MIP_BIAS, default.detail_mip_bias);
        let filter = self.modern_level(ModernLevel::Filtering);
        let anisotropy = match filter {
            1 => 1,
            2 => 4,
            3 => 8,
            4 => 16,
            _ => self.number(LEVEL_OF_ANISOTROPY, 1.0) as u16,
        };
        TextureQuality {
            detail,
            min_lod: self.number(TEXTURE_MIN_LOD, default.min_lod as f32) as i32,
            max_lod: self.number(TEXTURE_MAX_LOD, default.max_lod as f32) as i32,
            anisotropy,
            trilinear: filter > 0 || self.text(USE_TRILINEAR).is_empty() || self.flag(USE_TRILINEAR),
            detail_textures: self.text(DETAIL_TEXTURES).is_empty() || self.flag(DETAIL_TEXTURES),
            // The driver replaces a stage bias below -100 with the ordinary texture bias.
            detail_mip_bias: if detail_bias < -100.0 { self.texture_mip_bias() } else { detail_bias },
            no_fractal_anim: self.flag(NO_FRACTAL_ANIM),
        }
    }

    pub fn fluid_detail(&self) -> i32 {
        self.number(FLUID_DETAIL, NORMAL_FLUID_DETAIL as f32) as i32
    }

    pub fn display_number(&self) -> usize {
        self.number(DISPLAY_NUMBER, 0.0) as usize
    }

    pub fn msaa_samples(&self) -> u32 {
        if self.modern_graphics() { 1 } else { self.classic_msaa_samples() }
    }

    pub fn classic_msaa_samples(&self) -> u32 {
        match self.number(MSAA, 1.0) as u32 {
            samples @ (2 | 4 | 8) => samples,
            _ => 1,
        }
    }

    pub fn modern_graphics(&self) -> bool {
        self.modern
    }

    // A corrupt combo index must never request the most expensive supersampling mode.
    pub fn render_percent(&self) -> u32 {
        const SCALES: [u32; 8] = [50, 67, 75, 85, 100, 125, 150, 200];
        if !self.modern_graphics() {
            return 100;
        }
        let photo = self.modern_level(ModernLevel::PhotoScale);
        if self.photo_active() && photo > 0 {
            return [100, 125, 150, 200][usize::from(photo - 1)];
        }
        SCALES[usize::from(self.modern_level(ModernLevel::RenderScale))]
    }

    pub fn terrain_detail(&self) -> usize {
        if self.modern_graphics() && ini_truthy(self.text(MODERN_TERRAIN_DETAIL)) { 3 } else { 1 }
    }

    pub fn modern_effect(&self, query: &str) -> bool {
        let text = self.text(query);
        self.modern_graphics() && (text.trim().is_empty() || ini_truthy(text))
    }

    pub fn material_level(&self) -> u8 {
        if self.modern_effect(MODERN_SPECULAR) { 8 } else { 0 }
    }

    pub fn photo_active(&self) -> bool {
        self.modern_level(ModernLevel::PhotoActive) > 0
    }

    pub fn photo_fov(&self) -> Option<u8> {
        let degrees = self.modern_level(ModernLevel::PhotoFov);
        (degrees > 0 && self.photo_active()).then(|| degrees.max(PHOTO_FOV_LEAST))
    }

    fn resolve_levels(&self) -> [u8; ModernLevel::ALL.len()] {
        let mut levels = [0; ModernLevel::ALL.len()];
        for level in ModernLevel::ALL {
            let (key, high, top) = level.row();
            let text = self.text(key).trim();
            levels[level as usize] = match text.parse::<u8>() {
                _ if matches!(level, ModernLevel::RenderScale | ModernLevel::PhotoScale) && text.len() != 1 => high,
                Ok(index) if index <= top => index,
                _ if matches!(level, ModernLevel::RenderScale | ModernLevel::PhotoScale) || text.is_empty() => high,
                Ok(_) => top,
                Err(_) if ini_truthy(text) => high.max(1).min(top),
                Err(_) => 0,
            };
        }
        if self.text(MODERN_SHADOW_QUALITY).trim().is_empty() {
            levels[ModernLevel::ShadowQuality as usize] = levels[ModernLevel::Shadows as usize].max(levels[ModernLevel::LampShadows as usize]);
        }
        if levels[ModernLevel::PhotoActive as usize] > 0 {
            for (row, twin) in PHOTO_TWINS {
                if !self.text(twin.row().0).trim().is_empty() {
                    levels[row as usize] = levels[twin as usize];
                }
            }
        }
        levels
    }

    pub fn modern_level(&self, level: ModernLevel) -> u8 {
        if self.modern { self.configured_level(level) } else { 0 }
    }

    pub fn configured_level(&self, level: ModernLevel) -> u8 {
        self.levels[level as usize]
    }
}

pub struct DisplayPlugin;

impl bevy::app::Plugin for DisplayPlugin {
    fn build(&self, app: &mut bevy::app::App) {
        use bevy::ecs::schedule::IntoScheduleConfigs;
        app.init_resource::<Settings>()
            .add_systems(bevy::app::Update, apply_texture_quality.run_if(bevy::ecs::schedule::common_conditions::resource_changed::<Settings>));
    }
}

pub fn apply_texture_quality(settings: Res<Settings>) {
    p2_bevy_assets::set_texture_quality(settings.texture_quality());
    p2_bevy_assets::set_terrain_detail(settings.terrain_detail());
    p2_bevy_assets::set_character_smoothing(settings.modern_level(ModernLevel::Tessellation));
}

pub fn modern_on(key: ModernLevel) -> impl FnMut(Option<Res<Settings>>) -> bool {
    move |settings: Option<Res<Settings>>| settings.is_some_and(|settings| settings.modern_level(key) > 0)
}

pub fn modern_turned_off(key: ModernLevel) -> impl FnMut(Option<Res<Settings>>, Local<bool>) -> bool {
    move |settings: Option<Res<Settings>>, mut was_on: Local<bool>| {
        let on = settings.is_some_and(|settings| settings.modern_level(key) > 0);
        std::mem::replace(&mut *was_on, on) && !on
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-host/settings.rs"]
mod tests;
