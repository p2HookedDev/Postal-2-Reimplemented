use super::*;

#[test]
fn sampling_equality_uses_the_effective_filter() {
    let anisotropic = TextureQuality { anisotropy: 8, ..Default::default() };
    assert!(anisotropic.same_sampling(&TextureQuality { trilinear: false, no_fractal_anim: true, detail_textures: false, ..anisotropic }));
    assert!(!anisotropic.same_sampling(&TextureQuality { anisotropy: 16, ..anisotropic }));
    assert!(!anisotropic.same_sampling(&TextureQuality { min_lod: 2, ..anisotropic }));
    assert!(!TextureQuality::default().same_sampling(&TextureQuality { trilinear: false, ..Default::default() }));
}

#[test]
fn quality_picks_skipped_mips_and_filters() {
    let quality = TextureQuality { detail: [1, 2, 3, 0, 0], ..TextureQuality::default() };
    assert_eq!([(1, 8), (2, 8), (3, 8), (3, 2)].map(|(set, mips)| quality.skipped_mips(set, 0, mips)), [1, 2, 3, 1]);
    assert_eq!([(0, 8), (9, 8), (4, 8)].map(|(set, mips)| quality.skipped_mips(set, 0, mips)), [0, 0, 0]);
    assert_eq!(TextureQuality { min_lod: 7, ..quality }.skipped_mips(3, 0, 8), 1);
    assert_eq!(quality.skipped_mips(p2_assets::LOD_SET_LIGHT_MAP, 0, 2), 1);
    assert_eq!(TextureQuality { max_lod: 5, ..quality }.skipped_mips(4, 0, 8), 3);
    assert_eq!([(1, 3, 8), (1, 9, 8), (0, 3, 8)].map(|(set, min, mips)| quality.skipped_mips(set, min, mips)), [3, 7, 0]);
    assert_eq!([" low", "UltraLow", "high", "2", "x"].map(TextureQuality::detail_level), [2, 3, 0, 2, 0]);
    let wrap = [ImageAddressMode::Repeat; 2];
    let ImageSampler::Descriptor(d) = (TextureQuality { anisotropy: 8, trilinear: false, ..quality }).sampler(1, 0, 8, wrap) else { panic!() };
    assert_eq!((d.anisotropy_clamp, d.mipmap_filter, d.lod_min_clamp), (8, ImageFilterMode::Linear, 1.0));
    let ImageSampler::Descriptor(d) = (TextureQuality { trilinear: false, ..quality }).sampler(0, 0, 8, wrap) else { panic!() };
    assert_eq!((d.anisotropy_clamp, d.mipmap_filter), (1, ImageFilterMode::Nearest));
}
