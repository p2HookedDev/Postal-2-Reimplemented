use super::*;

#[test]
fn texture_retention_is_bounded_and_prefers_repeat_reads_then_small_exports() {
    let reads = vec![(true, 2, 4), (true, 1, 2), (false, 6, 3), (true, 1, 1), (false, 64, 5)];
    assert_eq!(choose_textures(reads.clone(), 8, 8), (vec![3, 1, 2], 8));
    assert_eq!(choose_textures(reads.clone(), 8, 2), (vec![3, 1], 7));
    assert_eq!(choose_textures(reads.clone(), 3, 8), (vec![1, 2], 2));
    assert_eq!(choose_textures(reads, 0, 0), (vec![], 0));
}

#[test]
fn retained_bytes_count_mip_and_palette_allocations() {
    let mip = Mip { width: 4, height: 2, data: Vec::with_capacity(32) };
    let texture = Texture { format: TextureFormat::P8, palette: None, mips: vec![mip], masked: false, clamp: [false; 2], lod_set: 1, min_lod: 0, animation: None };
    let parsed = ParsedTexture { texture, palette: Some(Vec::with_capacity(256)) };
    assert_eq!(retained_size(&parsed), size_of::<ParsedTexture>() + size_of::<Mip>() + 32 + 1024);
}
