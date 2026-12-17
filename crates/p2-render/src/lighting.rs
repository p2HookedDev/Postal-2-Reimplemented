pub mod actor_light;
pub mod bsp_light;
pub mod lamps;
pub(crate) mod lamp_size;
pub mod map_lights;
pub(crate) mod bounce;
pub(crate) mod terrain_light;
pub(crate) mod glow_lights;
pub mod coronas;
pub(crate) mod corona_pass;

pub(crate) const LUMINANCE: bevy::math::Vec3 = bevy::math::Vec3::new(0.2126, 0.7152, 0.0722);

pub(crate) fn display_luminance(color: bevy::math::Vec3) -> f32 {
    color.max(bevy::math::Vec3::ZERO).map(f32::sqrt).dot(LUMINANCE)
}
