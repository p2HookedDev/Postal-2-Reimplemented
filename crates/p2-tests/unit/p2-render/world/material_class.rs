use super::*;

#[test]
fn the_class_round_trips_through_the_layers() {
    for class in SurfaceClass::ALL {
        let layers = with_class(ShaderLayers::default(), class);
        assert_eq!(class_of(&layers), class);
        assert_eq!((layers.blend.z, layers.blend.w), class.roughness_and_reflectance());
        assert!(layers.blend.z > 0.0);
    }
    assert_eq!(class_of(&ShaderLayers::default()), SurfaceClass::Default);
}

#[test]
fn levels_sit_above_the_effect_bits() {
    assert_eq!(level_bits(0, 0), 0);
    assert_eq!(level_bits(10, 10) & 7, 0);
    assert_eq!(levels_of(level_bits(5, 10) | 7), (5, 10));
    assert!(f32::from(level_bits(15, 15) | 7) < 16_777_216.0);
}
