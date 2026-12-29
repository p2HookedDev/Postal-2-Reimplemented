use bevy::asset::{Assets, Handle};
use bevy::ecs::world::World;
use bevy::image::{CompressedImageFormatSupport, CompressedImageFormats, Image};
use bevy::material::AlphaMode;
use bevy::mesh::Mesh;
use bevy::render::render_resource::TextureFormat;
use p2_assets::{BaseTexture, MaterialWalk, RenderState, base_texture, read_texture};
use p2_bevy_assets::{TextureDecode, texture_image};
use p2_package::{Loader, Package};
use p2_render::world::scene::{MaterialImages, SectionView};
use p2_script::{Objects, Source};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

const DXT3: u8 = 7;

pub(super) fn block(rgb565: u16, alpha: u8) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..8].fill(alpha);
    bytes[8..10].copy_from_slice(&rgb565.to_le_bytes());
    bytes
}

pub(super) fn section(world: &mut World, mesh: Handle<Mesh>, mips: Vec<([u32; 2], Vec<u8>)>) -> SectionView {
    let levels = mips.len();
    let mut paints = PackageBuilder::new("Paints");
    let class = paints.class("Texture", None);
    paints.property(class, "Format", PropertyType::Byte, 0);
    paints.property(class, "bAlphaTexture", PropertyType::Bool, 0);
    let bitmap = paints.texture(class, "Board", mips);
    paints.default_value(bitmap, "Format", DefaultValue::Byte(DXT3));
    paints.default_value(bitmap, "bAlphaTexture", DefaultValue::Bool(true));
    let data = paints.bytes();
    let package = Package::parse(&data).expect("bitmap package");
    let src = Source { package: &package, data: &data };
    let loader = Loader::new(&std::env::temp_dir(), &[]).expect("empty search path");
    let mut objects = Objects::new(&loader);
    let mut state = RenderState::default();
    let source = base_texture(&mut objects, src, bitmap, &mut state, MaterialWalk::Through).expect("bitmap material");
    assert_eq!(source, BaseTexture::Texture(bitmap));
    let texture = read_texture(&mut objects, src, bitmap as usize - 1).expect("bitmap");
    let compressed = world.resource::<CompressedImageFormatSupport>().0.contains(CompressedImageFormats::BC);
    let decode = if compressed { TextureDecode::Keep } else { TextureDecode::Rgba };
    let image = texture_image(&texture, None, decode).expect("DXT3 image");
    assert_eq!(image.texture_descriptor.mip_level_count as usize, levels);
    assert_eq!(image.texture_descriptor.format, if compressed { TextureFormat::Bc2RgbaUnormSrgb } else { TextureFormat::Rgba8UnormSrgb });
    let image = world.resource_mut::<Assets<Image>>().add(image);
    let view = SectionView::textured(mesh, Some(MaterialImages { image, state, ..Default::default() }));
    assert_eq!(view.alpha_mode, AlphaMode::Blend);
    view
}
