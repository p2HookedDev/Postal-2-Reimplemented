use bevy::ecs::prelude::Resource;

/// Must match `surface.wesl`.
pub(crate) const DEBUG_VIEW_SHIFT: u16 = 12;
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum DebugView {
    #[default]
    Off = 0,
    Lighting = 1,
    Sun = 2,
    SkySeen = 3,
    Lamps = 4,
    SkyFill = 6,
    Occlusion = 7,
    Normals = 8,
    Albedo = 9,
    GlassMirror = 10,
    SunCompare = 11,
    Contact = 14,
    Direct = 15,
}

impl DebugView {
    pub const ALL: [Self; 13] = [
        Self::Off, Self::Lighting, Self::Sun, Self::SkySeen, Self::Lamps, Self::SkyFill, Self::Occlusion, Self::Normals,
        Self::Albedo, Self::GlassMirror, Self::SunCompare, Self::Contact, Self::Direct,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Lighting => "lighting only",
            Self::Sun => "sun",
            Self::SkySeen => "sky seen",
            Self::Lamps => "lamps",
            Self::SkyFill => "sky fill",
            Self::Occlusion => "occlusion",
            Self::Normals => "normals",
            Self::Albedo => "albedo",
            Self::GlassMirror => "glass mirror",
            Self::SunCompare => "sun compare",
            Self::Contact => "contact shadow",
            Self::Direct => "direct light",
        }
    }

    pub(crate) fn flag_bits(self) -> u16 {
        u16::from(self as u8) << DEBUG_VIEW_SHIFT
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/post/debug_view.rs"]
mod tests;
