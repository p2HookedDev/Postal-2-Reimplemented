use p2_assets::SurfaceClass;

use crate::world::shader_layers::ShaderLayers;

/// `blend` holds the class: y its index, z roughness, w reflectance; z 0 marks a material made before classes.
pub(crate) fn with_class(mut layers: ShaderLayers, class: SurfaceClass) -> ShaderLayers {
    layers.blend.y = f32::from(class as u8);
    (layers.blend.z, layers.blend.w) = class.roughness_and_reflectance();
    layers
}

pub(crate) fn class_of(layers: &ShaderLayers) -> SurfaceClass {
    SurfaceClass::from_index(layers.blend.y)
}

/// The modern flag: three effect bits, the materials level in bits 3 to 6, the lamp size level in 7 to 10.
pub(crate) const LEVEL_SHIFT_MATERIALS: u16 = 3;
pub(crate) const LEVEL_SHIFT_LAMP_SIZE: u16 = 7;

pub(crate) fn level_bits(materials: u8, lamp_size: u8) -> u16 {
    (u16::from(materials.min(15)) << LEVEL_SHIFT_MATERIALS) | (u16::from(lamp_size.min(15)) << LEVEL_SHIFT_LAMP_SIZE)
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/world/material_class.rs"]
mod tests;

#[cfg(test)]
include!("../../../p2-tests/unit/p2-render/world/material_class/support.rs");
