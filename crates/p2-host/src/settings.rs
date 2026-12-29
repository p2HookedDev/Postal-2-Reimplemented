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
        Self { raw: Arc::default(), modern: false, levels: [0; ModernLevel::ALL.len()] }
    }
}

impl Settings {
    pub fn read(mut get: impl FnMut(&str) -> String) -> Self {
        let raw: FxHashMap<_, _> = QUERIES.iter().map(|&query| (query, get(query))).collect();
        let modern = raw.get(MODERN_GRAPHICS).is_some_and(|value| ini_truthy(value));
        let mut settings = Self { raw: Arc::new(raw), modern, levels: [0; ModernLevel::ALL.len()] };
        if modern {
            settings.levels = settings.resolve_levels();
        }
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

    pub fn texture_quality(&self) -> TextureQuality {
        let detail = TEXTURE_DETAIL.map(|query| TextureQuality::detail_level(self.text(query)));
        let default = TextureQuality::default();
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
        if self.modern_graphics() {
            return 1;
        }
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
mod tests {
    use super::*;

    #[test]
    fn another_game_keeps_its_own_menu_and_game_class_and_takes_only_the_device_keys_written() {
        let written = Ini::parse("[Engine.Engine]\nBaseMenu=Shell.Root\nDefaultGame=Game.Info\nRenderDevice=D3DDrv.D3DRenderDevice\n[D3DDrv.D3DRenderDevice]\nUseVSync=False\n[LevelLoadingData]\nMap=Town\n");
        let machine = machine_sections(|key| (key == "RenderDevice").then(|| "D3DDrv.D3DRenderDevice".to_owned()));
        let mut other = Ini::parse("[Engine.Engine]\nBaseMenu=Other.Root\nDefaultGame=Other.Info\nRenderDevice=Old\n[D3DDrv.D3DRenderDevice]\nUseVSync=True\nUseTripleBuffering=True\n");
        other.overlay_keys(&machine_keys(&written, &machine), |_, _| true);
        let value = |section: &str, key: &str| other.get(section, key).map(str::to_owned);
        assert_eq!([value(ENGINE_SECTION, "BaseMenu"), value(ENGINE_SECTION, "DefaultGame"), value(ENGINE_SECTION, "RenderDevice")], [Some("Other.Root".into()), Some("Other.Info".into()), Some("D3DDrv.D3DRenderDevice".into())]);
        assert_eq!([value("D3DDrv.D3DRenderDevice", "UseVSync"), value("D3DDrv.D3DRenderDevice", "UseTripleBuffering")], [Some("False".into()), Some("True".into())]);
        assert!(!other.has_section("LevelLoadingData"));
        let mut earlier = Ini::parse("[Engine.Engine]\nBaseMenu=Shell.Root\nAudioDevice=ALAudio.ALAudioSubsystem\n");
        earlier.retain_keys(shared_key);
        assert_eq!(earlier.to_text(), "[Engine.Engine]\nAudioDevice=ALAudio.ALAudioSubsystem\n\n");
    }

    #[derive(bevy::ecs::resource::Resource, Default)]
    struct Ran {
        work: u32,
        undo: u32,
    }

    #[test]
    fn a_feature_works_while_on_and_undoes_once_when_turned_off() {
        use bevy::ecs::prelude::ResMut;
        use bevy::ecs::schedule::IntoScheduleConfigs;
        let mut app = bevy::app::App::new();
        app.init_resource::<Ran>().add_systems(
            bevy::app::Update,
            (
                (|mut ran: ResMut<Ran>| ran.work += 1).run_if(modern_on(ModernLevel::Wounds)),
                (|mut ran: ResMut<Ran>| ran.undo += 1).run_if(modern_turned_off(ModernLevel::Wounds)),
            ),
        );
        let ran = |app: &bevy::app::App| {
            let ran = app.world().resource::<Ran>();
            (ran.work, ran.undo)
        };
        app.update();
        assert_eq!(ran(&app), (0, 0));
        app.insert_resource(with("True", ModernLevel::Wounds, "1"));
        app.update();
        app.update();
        assert_eq!(ran(&app), (2, 0));
        app.insert_resource(with("True", ModernLevel::Wounds, "0"));
        app.update();
        app.update();
        assert_eq!(ran(&app), (2, 1));
        app.insert_resource(with("False", ModernLevel::Wounds, "1"));
        app.update();
        assert_eq!(ran(&app), (2, 1));
        app.insert_resource(with("True", ModernLevel::Wounds, "1"));
        app.update();
        app.world_mut().remove_resource::<Settings>();
        app.update();
        app.update();
        assert_eq!(ran(&app), (3, 2));
    }

    #[test]
    fn texture_quality_from_followed_settings() {
        assert_eq!(Settings::default().texture_quality(), TextureQuality::default());
        let values = [
            ("ini:Engine.Engine.ViewportManager TextureDetailWorld", "Medium"),
            ("ini:Engine.Engine.ViewportManager TextureDetailSkin", "UltraLow"),
            ("ini:Engine.Engine.ViewportManager TextureMinLOD", "2"),
            ("ini:Engine.Engine.ViewportManager TextureMaxLOD", "9"),
            ("ini:Engine.Engine.RenderDevice LevelOfAnisotropy", "4"),
            ("ini:Engine.Engine.RenderDevice UseTrilinear", "False"),
            ("ini:Engine.Engine.RenderDevice DisplayNumber", "2"),
        ];
        let settings = Settings::read(|query| values.iter().find(|&&(key, _)| key == query).map_or("", |&(_, value)| value).to_owned());
        assert_eq!(settings.texture_quality(), TextureQuality { detail: [1, 3, 0, 0, 0], min_lod: 2, max_lod: 9, anisotropy: 4, trilinear: false, detail_textures: true, no_fractal_anim: false });
        assert_eq!(settings.display_number(), 2);
    }

    #[test]
    fn the_engine_and_its_devices_are_shared() {
        let system = Ini::parse("[Engine.Engine]\nRenderDevice=D3DDrv.D3DRenderDevice\nAudioDevice=ALAudio.ALAudioSubsystem\nViewportManager=WinDrv.WindowsClient\n");
        let machine = machine_sections(|key| system.get(ENGINE_SECTION, key).map(str::to_owned));
        assert_eq!(machine, ["engine.engine", "d3ddrv.d3drenderdevice", "d3ddrv.d3drenderdevice", "alaudio.alaudiosubsystem", "windrv.windowsclient"]);
    }

    #[test]
    fn modern_graphics_off_unless_set() {
        assert!(!Settings::default().modern_graphics());
        let settings = Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() });
        assert!(settings.modern_graphics());
        let settings = Settings::read(|query| if query == MODERN_GRAPHICS { "False".to_owned() } else { String::new() });
        assert!(!settings.modern_graphics());
    }

    fn effects(settings: &Settings) -> [bool; 2] {
        EFFECTS.map(|key| settings.modern_effect(key))
    }

    const EFFECTS: [&str; 2] = [MODERN_RELIEF, MODERN_SPECULAR];

    #[test]
    fn modern_boxes_default_on() {
        let master = |value: &str| Settings::read(|query| if query == MODERN_GRAPHICS { value.to_owned() } else { String::new() });
        assert_eq!(effects(&master("True")), [true; 2]);
        assert_eq!(effects(&Settings::default()), [false; 2]);
        assert_eq!(effects(&master("False")), [false; 2]);
        let all = |on: &str| Settings::read(|query| if query == MODERN_GRAPHICS { on.to_owned() } else { "True".to_owned() });
        assert_eq!(effects(&all("False")), [false; 2]);
        assert_eq!(effects(&all("True")), [true; 2]);
        assert_eq!([master("True").terrain_detail(), all("True").terrain_detail(), all("False").terrain_detail()], [1, 3, 1]);
        for (index, key) in EFFECTS.into_iter().enumerate() {
            let settings = Settings::read(|query| if query == key { "False".to_owned() } else { "True".to_owned() });
            let mut wanted = [true; 2];
            wanted[index] = false;
            assert_eq!(effects(&settings), wanted, "{key}");
        }
    }

    #[test]
    fn the_specular_switch_turns_the_material_classes_on() {
        let specular = |value: &str| {
            Settings::read(|query| match query {
                MODERN_GRAPHICS => "True".to_owned(),
                MODERN_SPECULAR => value.to_owned(),
                _ => String::new(),
            })
            .material_level()
        };
        assert_eq!((specular(""), specular("True"), specular("False")), (8, 8, 0));
    }

    fn with(master: &str, level: ModernLevel, value: &str) -> Settings {
        Settings::read(|query| match query {
            MODERN_GRAPHICS => master.to_owned(),
            query if query == level.row().0 => value.to_owned(),
            _ => String::new(),
        })
    }

    #[test]
    fn picture_controls_keep_retail_filters_and_native_resolution_as_the_fallback() {
        let read = |master: &str, scale: &str, filter: &str| Settings::read(|query| match query {
            MODERN_GRAPHICS => master,
            MODERN_RENDER_SCALE => scale,
            MODERN_FILTERING => filter,
            USE_TRILINEAR => "False",
            LEVEL_OF_ANISOTROPY => "2",
            _ => "",
        }.to_owned());
        let filters = |s: Settings| (s.texture_quality().anisotropy, s.texture_quality().trilinear);
        assert_eq!(filters(read("True", "", "")), (2, false));
        assert_eq!(filters(read("False", "7", "4")), (2, false));
        for (index, anisotropy) in [1, 4, 8, 16].into_iter().enumerate() {
            assert_eq!(filters(read("True", "", &(index + 1).to_string())), (anisotropy, true));
        }
        for (index, percent) in [50, 67, 75, 85, 100, 125, 150, 200].into_iter().enumerate() {
            assert_eq!(read("True", &index.to_string(), "").render_percent(), percent);
        }
        assert_eq!(read("False", "0", "4").render_percent(), 100);
        for bad in ["", "-1", "8", "True", "100", "5000"] {
            assert_eq!(read("True", bad, "").render_percent(), 100);
        }
    }

    #[test]
    fn photo_scale_only_overrides_the_world_between_open_and_close() {
        let read = |master: &str, active: &str, photo: &str| Settings::read(|query| match query {
            MODERN_GRAPHICS => master,
            MODERN_PHOTO_ACTIVE => active,
            MODERN_RENDER_SCALE => "2",
            MODERN_PHOTO_SCALE => photo,
            _ => "",
        }.to_owned());
        for (index, percent) in [75, 100, 125, 150, 200].into_iter().enumerate() {
            let value = index.to_string();
            assert_eq!(read("True", "0", &value).render_percent(), 75);
            let opened = read("True", "1", &value);
            assert_eq!(opened.render_percent(), percent);
            assert_eq!(opened.modern_level(ModernLevel::RenderScale), 2);
            assert_eq!(read("False", "1", &value).render_percent(), 100);
        }
        for bad in ["", "-1", "5", "True", "200", "04", "+4"] {
            assert_eq!(read("True", "1", bad).render_percent(), 75);
        }
    }

    #[test]
    fn modern_levels_read_numbers_with_the_high_preset_as_default() {
        for (index, level) in ModernLevel::ALL.into_iter().enumerate() {
            assert_eq!(index, level as usize);
            assert!(QUERIES.contains(&level.row().0));
        }
        assert_eq!(with("True", ModernLevel::PhotoFov, "99").modern_level(ModernLevel::PhotoFov), 99);
        let high = ModernLevel::ALL.map(|level| with("True", level, "").modern_level(level));
        assert_eq!(high, [3, 4, 3, 1, 2, 1, 2, 2, 0, 4, 0, 0, 8, 4, 5, 2, 0, 5, 2, 10, 1, 1, 5, 1, 1, 1, 1, 1, 0, 4, 1, 5, 5, 1, 6, 5, 0, 0, 0, 0, 0, 5, 5, 5, 2, 5, 5, 0, 4, 5, 0, 0, 1, 1, 1, 1, 3]);
        let top = ModernLevel::ALL.map(|level| with("True", level, &level.row().2.to_string()).modern_level(level));
        assert_eq!(top, [4, 5, 4, 2, 3, 2, 2, 3, 4, 7, 1, 4, 10, 10, 10, 10, 10, 10, 3, 10, 1, 1, 10, 1, 1, 2, 1, 1, 10, 10, 1, 10, 10, 1, 10, 10, 1, 1, 150, 36, 10, 10, 10, 10, 10, 10, 10, 10, 10, 10, 1, 2, 1, 1, 1, 1, 4]);
        assert!(ModernLevel::ALL.iter().all(|&level| with("False", level, "1").modern_level(level) == 0));
        assert_eq!(with("True", ModernLevel::Wounds, "False").modern_level(ModernLevel::Wounds), 0);
        assert_eq!(with("True", ModernLevel::Bloom, "7").modern_level(ModernLevel::Bloom), 7);
        assert_eq!(with("True", ModernLevel::Bloom, "0").modern_level(ModernLevel::Bloom), 0);
        assert_eq!(with("True", ModernLevel::Bloom, "40").modern_level(ModernLevel::Bloom), 10);
        assert_eq!(with("True", ModernLevel::ContactShadows, "9").modern_level(ModernLevel::ContactShadows), 2);
        assert_eq!(with("True", ModernLevel::Ao, "True").modern_level(ModernLevel::Ao), 2);
        assert_eq!(with("True", ModernLevel::Ao, "False").modern_level(ModernLevel::Ao), 0);
        assert_eq!(with("True", ModernLevel::ContactShadows, "True").modern_level(ModernLevel::ContactShadows), 1);
    }

    #[test]
    fn shadow_quality_carries_the_higher_of_the_old_sun_and_lamp_levels_until_set() {
        let quality = |quality: &str, sun: &str, lamps: &str| {
            Settings::read(|query| match query {
                MODERN_GRAPHICS => "True".to_owned(),
                MODERN_SHADOW_QUALITY => quality.to_owned(),
                MODERN_SHADOWS => sun.to_owned(),
                MODERN_LAMP_SHADOWS => lamps.to_owned(),
                _ => String::new(),
            })
            .modern_level(ModernLevel::ShadowQuality)
        };
        assert_eq!([quality("", "", ""), quality("", "1", "4"), quality("", "2", "0"), quality("", "0", "0")], [3, 4, 2, 0]);
        assert_eq!([quality("1", "4", "4"), quality("0", "4", "4"), quality("9", "", "")], [1, 0, 4]);
    }

    fn photo(master: &str, active: &str, row: &str, twin: &str, fov: &str) -> Settings {
        Settings::read(|query| match query {
            MODERN_GRAPHICS => master.to_owned(),
            MODERN_PHOTO_ACTIVE => active.to_owned(),
            MODERN_PHOTO_FOV => fov.to_owned(),
            query if PHOTO_TWINS.iter().any(|&(key, _)| key.row().0 == query) => row.to_owned(),
            query if PHOTO_TWINS.iter().any(|&(_, key)| key.row().0 == query) => twin.to_owned(),
            _ => String::new(),
        })
    }

    #[test]
    fn photo_rows_answer_for_the_picture_rows_only_while_open() {
        let rows = |settings: Settings| PHOTO_TWINS.map(|(row, _)| settings.modern_level(row));
        assert_eq!(rows(photo("True", "0", "3", "7", "")), [3; 6]);
        assert_eq!(rows(photo("True", "", "3", "7", "")), [3; 6]);
        assert_eq!(rows(photo("True", "1", "3", "7", "")), [7; 6]);
        assert_eq!(rows(photo("True", "1", "3", "0", "")), [0; 6]);
        assert_eq!(rows(photo("True", "1", "3", "", "")), [3; 6]);
        assert_eq!(rows(photo("False", "1", "3", "7", "")), [0; 6]);
        let open = photo("True", "1", "3", "7", "");
        assert_eq!(PHOTO_TWINS.map(|(level, _)| open.text(level.row().0)), ["3"; 6]);
        assert_eq!(open.modern_level(ModernLevel::Ao), 2);
    }

    #[test]
    fn photo_field_of_view_only_while_open_and_set() {
        let fov = |master: &str, active: &str, degrees: &str| photo(master, active, "", "", degrees).photo_fov();
        assert_eq!(fov("True", "0", "60"), None);
        assert_eq!(fov("True", "1", "0"), None);
        assert_eq!(fov("True", "1", ""), None);
        assert_eq!(fov("False", "1", "60"), None);
        assert_eq!(fov("True", "1", "60"), Some(60));
        assert_eq!(fov("True", "1", "3"), Some(PHOTO_FOV_LEAST));
        assert_eq!(fov("True", "1", "200"), Some(150));
    }

    #[test]
    fn msaa_is_the_retail_setting_and_off_under_modern() {
        let msaa = |master: &str, aa: &str, retail: &str| {
            Settings::read(|query| match query {
                MODERN_GRAPHICS => master.to_owned(),
                MODERN_ANTI_ALIASING => aa.to_owned(),
                MSAA => retail.to_owned(),
                _ => String::new(),
            })
            .msaa_samples()
        };
        assert_eq!(msaa("False", "4", "8"), 8);
        assert_eq!(msaa("False", "4", "3"), 1);
        assert_eq!(msaa("True", "4", "8"), 1);
        assert_eq!(msaa("True", "3", ""), 1);
    }

    #[test]
    fn settings_saved_as_utf8_or_as_retail_encodes_read_back() {
        let folder = std::env::temp_dir().join(format!("p2-settings-encoding-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let read = |bytes: &[u8]| {
            std::fs::write(folder.join(SETTINGS_FILE), bytes).unwrap();
            read_settings(Some(folder.clone())).get("S", "Name").map(str::to_owned)
        };
        assert_eq!(read("[S]\nName=Andr\u{e9}\n".as_bytes()).as_deref(), Some("Andr\u{e9}"));
        assert_eq!(read(&p2_package::file_bytes("[S]\nName=Andr\u{e9}\n")).as_deref(), Some("Andr\u{e9}"));
        assert_eq!(read(&p2_package::file_bytes("[S]\nName=\u{416}\n")).as_deref(), Some("\u{416}"));
    }
}
