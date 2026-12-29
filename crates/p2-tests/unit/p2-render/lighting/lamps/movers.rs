use super::*;

#[test]
fn a_section_casts_as_the_static_atlas_takes_it() {
    let image = Handle::<Image>::default();
    assert_eq!(section_cast(AlphaMode::Opaque, None), Some(None));
    assert_eq!(section_cast(AlphaMode::Mask(0.5), Some(&image)), Some(Some((image.id(), 0.5))));
    assert_eq!(section_cast(AlphaMode::Mask(0.5), None), Some(None));
    assert_eq!(section_cast(AlphaMode::Mask(2.0), Some(&image)), None);
    assert_eq!(section_cast(AlphaMode::Blend, Some(&image)), None);
    assert_eq!(section_cast(AlphaMode::Add, None), None);
}
