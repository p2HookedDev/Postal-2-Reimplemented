use bevy::ecs::prelude::Resource;

/// Must match `surface.wesl`.
pub const DEBUG_VIEW_SHIFT: u16 = 12;
const VIEW_BITS: u32 = 0xF << DEBUG_VIEW_SHIFT;

pub(crate) fn debug_view_on(flag: u32) -> bool {
    flag & VIEW_BITS != 0
}

#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum DebugView {
    #[default]
    Off = 0,
    Lighting = 1,
    Sun = 2,
    SkySeen = 3,
    Lamps = 4,
    UnshadowedLamps = 5,
    SkyFill = 6,
    Occlusion = 7,
    Normals = 8,
    Albedo = 9,
    GlassMirror = 10,
    CachedLamps = 11,
    LampTexels = 12,
    LampPages = 13,
    Contact = 14,
    Direct = 15,
}

impl DebugView {
    pub const ALL: [Self; 16] = [
        Self::Off, Self::Lighting, Self::Sun, Self::SkySeen, Self::Lamps, Self::UnshadowedLamps, Self::SkyFill, Self::Occlusion, Self::Normals,
        Self::Albedo, Self::GlassMirror, Self::CachedLamps, Self::LampTexels, Self::LampPages, Self::Contact, Self::Direct,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Lighting => "lighting only",
            Self::Sun => "sun",
            Self::SkySeen => "sky seen",
            Self::Lamps => "lamps",
            Self::UnshadowedLamps => "unshadowed lamps",
            Self::SkyFill => "sky fill",
            Self::Occlusion => "occlusion",
            Self::Normals => "normals",
            Self::Albedo => "albedo",
            Self::GlassMirror => "glass mirror",
            Self::CachedLamps => "cached lamp visibility",
            Self::LampTexels => "lamp texels",
            Self::LampPages => "lamp pages",
            Self::Contact => "contact shadow",
            Self::Direct => "direct light",
        }
    }

    pub fn flag_bits(self) -> u16 {
        u16::from(self as u8) << DEBUG_VIEW_SHIFT
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_view_fits_its_four_bits_above_the_mirror_bit() {
        for view in DebugView::ALL {
            assert_eq!(view.flag_bits() >> DEBUG_VIEW_SHIFT, u16::from(view as u8));
            assert_eq!(view.flag_bits() & crate::modern::POOL_MIRROR, 0);
        }
        assert!((DebugView::ALL.len() as u16) <= 16);
    }

    #[test]
    fn the_shader_reads_the_view_where_it_is_packed() {
        assert_eq!(crate::gpu::shaders::shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/surface.wesl")), "DEBUG_VIEW_SHIFT"), f64::from(DEBUG_VIEW_SHIFT));
        assert_eq!(crate::gpu::shaders::shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/surface.wesl")), "GLASS_VIEW"), f64::from(DebugView::GlassMirror as u8));
        assert_eq!(crate::gpu::shaders::shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/surface.wesl")), "CACHED_LAMPS_VIEW"), f64::from(DebugView::CachedLamps as u8));
        assert_eq!(crate::gpu::shaders::shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/surface.wesl")), "LAMP_TEXELS_VIEW"), f64::from(DebugView::LampTexels as u8));
        let surface = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/surface.wesl"));
        for (name, view) in [("LAMP_PAGES_VIEW", DebugView::LampPages), ("CONTACT_VIEW", DebugView::Contact), ("DIRECT_VIEW", DebugView::Direct)] {
            assert_eq!(crate::gpu::shaders::shader_const(surface, name), f64::from(view as u8));
        }
    }
}
