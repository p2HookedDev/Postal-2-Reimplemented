use bevy::asset::Assets;
use p2_assets::{ColorOperation, CombineOps};
use p2_bevy_assets::library::Library;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

use super::super::mesh_sections::tests::{combined, faded_mesh, mesh_with, plain, stream, uvs, vertex_colors, vertex_masked, with_fades};
use super::super::{CombinedSkin, MaterialSwitches, TintedSkin, switch_materials, switched_images};
use super::*;
use crate::world::shader_layers::SkinColor;
use crate::world::shader_layers::StageCoords::{Inherited, Stream};

const TINT: [u8; 4] = [128, 64, 255, 255];
const FLAT: SkinMaterial = SkinMaterial::Constant { color: TINT, two_sided: false, alpha_blend: false };

struct Statics {
    game: Game,
    id: PackageId,
    mesh: i32,
    brick: i32,
    dirt: i32,
}

impl Statics {
    fn new(tag: &str) -> Self {
        let mut package = PackageBuilder::new("Statics");
        let [mesh, texture] = ["StaticMesh", "Texture"].map(|class| package.class(class, None));
        package.property(texture, "Format", PropertyType::Byte, 0);
        let mesh = package.object(mesh, "Crate");
        let [brick, dirt] = [("Brick", 200), ("Dirt", 100)].map(|(name, byte)| {
            let picture = package.texture(texture, name, vec![([1, 1], vec![byte; 4])]);
            package.default_value(picture, "Format", DefaultValue::Byte(5));
            picture
        });
        let [coat, switch] = ["ColorModifier", "MaterialSwitch"].map(|class| {
            let class = package.class(class, None);
            package.property(class, "Material", PropertyType::Object, 0);
            class
        });
        let coat = package.object(coat, "Coat");
        package.default_value(coat, "Material", DefaultValue::Object(dirt));
        let swap = package.object(switch, "Swap");
        package.default_value(swap, "Material", DefaultValue::Object(coat));
        let [combiner, vertex] = ["Combiner", "VertexColor"].map(|class| package.class(class, None));
        package.property(combiner, "CombineOperation", PropertyType::Byte, 0);
        let (veil, fade) = (package.object(combiner, "Veil"), package.object(vertex, "Fade"));
        for (input, material) in [("Material1", brick), ("Material2", dirt), ("Mask", fade)] {
            package.property(combiner, input, PropertyType::Object, 0);
            package.default_value(veil, input, DefaultValue::Object(material));
        }
        package.default_value(veil, "CombineOperation", DefaultValue::Byte(ColorOperation::AlphaBlendWithMask as u8));
        for (name, material) in [("PlainFirst", dirt), ("VeilFirst", veil)] {
            let saved = package.object(switch, name);
            package.default_value(saved, "Material", DefaultValue::Object(material));
        }
        let system = package.write_to_temp(tag).unwrap();
        std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
        let mut library = Library::new(None);
        let (game, id) = library.open(system.parent().unwrap(), "System/Statics.u").unwrap();
        Self { game: game.clone(), id, mesh, brick, dirt }
    }
}

fn path(material: &str) -> SkinMaterial {
    SkinMaterial::Path(material.into())
}

fn tint(material: &str, color: [u8; 4]) -> SkinMaterial {
    SkinMaterial::Tinted(TintedSkin { material: material.into(), color, two_sided: true, alpha_blend: false })
}

fn blend(material2: &str) -> SkinMaterial {
    let ops = CombineOps::of_script(2, 0, false, [false; 2]);
    SkinMaterial::Combined(CombinedSkin { material1: "Statics.Brick".into(), material2: material2.into(), mask: None, ops })
}

fn placed() -> MeshPlacing<Option<String>> {
    MeshPlacing { transform: Transform::IDENTITY, instance: None, placement: None, floor: None, follow: None, fixed: None, only_from: None, lod: None, shadow_cast: true }
}

#[test]
fn placed_sections_share_shadow_triangles_only_with_the_same_picture_and_threshold() {
    let mesh = mesh_with(1);
    let mut section = static_mesh_to_meshes(&mesh).remove(0);
    let mut parts = StaticParts::default();
    let mut images = Assets::default();
    let [a, b] = [(); 2].map(|()| images.add(bevy::image::Image::default()));
    for (index, (image, alpha)) in [(&a, 63), (&a, 191), (&b, 63), (&a, 63)].into_iter().enumerate() {
        let mut found = plain(None);
        found.image = image.clone();
        found.state.blending = Some(p2_assets::Blending::Masked);
        found.state.alpha_ref = Some(alpha);
        let view = static_section(&mut section, &mesh, Some(found));
        parts.cast_masked_section(&section, &view, &Transform::from_xyz(index as f32 * 100.0, 0.0, 0.0));
    }
    let groups: Vec<_> = parts.lamp_masked.iter().map(|caster| {
        let origins = caster.triangles.iter().map(|tri| tri[0][0]).collect::<Vec<_>>();
        (caster.image.id(), caster.cutoff, origins)
    }).collect();
    assert_eq!(groups, [(a.id(), 63.5 / 255.0, vec![0.0, 300.0]), (a.id(), 191.5 / 255.0, vec![100.0]), (b.id(), 63.5 / 255.0, vec![200.0])]);
}

#[test]
fn placings_group_by_resolved_reference_and_keep_the_skins_a_script_made() {
    let Statics { mut game, id, mesh, brick, .. } = Statics::new("render-statics-grouped/System");
    let made = [FLAT, blend("Statics.Dirt"), tint("Statics.Dirt", TINT)];
    let skins = [None, Some(path("Statics.Missing")), Some(path("Statics.Brick")), Some(path("Statics.BRICK"))].into_iter().chain(made.clone().map(Some));
    let mut mesh_paths: BTreeMap<_, _> = skins.map(|skin| (("Statics.Crate".to_owned(), vec![skin]), vec![placed()])).collect();
    mesh_paths.insert(("Statics.Absent".into(), vec![Some(FLAT)]), vec![placed()]);

    let mut placements = BTreeMap::new();
    assert_eq!(resolve_mesh_paths(&mut game, id, mesh_paths, &mut placements), 1);

    let packaged = [0, brick].map(|reference| (PlacedSkin::Packaged((id, reference)), 2));
    let expected: Vec<_> = packaged.into_iter().chain(made.map(|skin| (PlacedSkin::Made(skin), 1))).map(|(skin, count)| (((id, mesh), vec![skin]), count)).collect();
    let grouped: Vec<_> = placements.into_iter().map(|(key, actors)| (key, actors.len())).collect();
    assert_eq!(grouped, expected);
}

#[test]
fn a_placed_section_draws_its_made_skin_and_its_own_material_when_that_does_not_resolve() {
    let Statics { mut game, id, mesh, brick, dirt } = Statics::new("render-statics-drawn/System");
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let [own, other] = [brick, dirt].map(|material| cache.images(&mut game, &mut assets, id, material).unwrap().image);
    let [white, blended] = [FLAT, blend("Statics.Dirt")].map(|skin| cache.skin_images(&mut game, &mut assets, &skin).unwrap().image);
    for (i, image) in [&own, &other, &white, &blended].iter().enumerate() {
        assert!([&own, &other, &white, &blended][..i].iter().all(|earlier| earlier != image));
    }
    let made = |skin| Some(PlacedSkin::Made(skin));
    for (skin, image, color) in [
        (None, &own, None),
        (Some(PlacedSkin::Packaged((id, 0))), &own, None),
        (Some(PlacedSkin::Packaged((id, dirt))), &other, None),
        (Some(PlacedSkin::Packaged((id, mesh))), &own, None),
        (made(tint("Statics.Dirt", TINT)), &other, Some(TINT)),
        (made(FLAT), &white, Some(TINT)),
        (made(blend("Statics.Dirt")), &blended, None),
        (made(tint("Statics.Missing", TINT)), &own, None),
        (made(blend("Statics.Missing")), &own, None),
    ] {
        let found = section_images(&mut game, &mut assets, &cache, skin.as_ref(), (id, Some(brick))).unwrap();
        assert_eq!((&found.image, found.state.color), (image, color), "{skin:?}");
    }
    let undrawn = PlacedSkin::Packaged((id, mesh));
    assert!(section_images(&mut game, &mut assets, &cache, Some(&undrawn), (id, None)).is_none());
}

#[test]
fn placings_merge_by_tint_over_one_picture() {
    let Statics { mut game, id, brick, .. } = Statics::new("render-statics-merged/System");
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let mut parts = StaticParts::default();
    for color in [TINT, [255, 0, 0, 255], TINT] {
        let skin = PlacedSkin::Made(tint("Statics.Dirt", color));
        let found = section_images(&mut game, &mut assets, &cache, Some(&skin), (id, Some(brick))).unwrap();
        place(&mut parts, 1, &found, &Transform::IDENTITY, None);
    }
    let mut corners: Vec<_> = merged(parts).iter().map(|(_, _, mesh)| mesh.count_vertices()).collect();
    corners.sort_unstable();
    assert_eq!(corners, [3, 6]);
}

#[test]
fn placings_over_a_switch_stay_apart_by_the_fixed_tints_its_target_hides() {
    let Statics { mut game, id, brick, .. } = Statics::new("render-statics-switched/System");
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let mut parts = StaticParts::default();
    let found = [TINT, [255, 0, 0, 255], TINT].map(|color| {
        let skin = PlacedSkin::Made(tint("Statics.Swap", color));
        let found = section_images(&mut game, &mut assets, &cache, Some(&skin), (id, Some(brick))).unwrap();
        assert!(found.state.color_modifier);
        assert_eq!(found.skin, Some(SkinColor { color, two_sided: true, ..Default::default() }));
        place(&mut parts, 1, &found, &Transform::IDENTITY, None);
        found
    });
    assert_eq!(found[0].state, found[1].state);
    let switched = switched_images(&mut game, &cache);
    assert!(switched.len() == 1 && switched[0].1.whole);
    assert_eq!(switched[0].1.image, found[0].image.id());
    let mut corners: Vec<_> = merged(parts).iter().map(|(_, _, mesh)| mesh.count_vertices()).collect();
    corners.sort_unstable();
    assert_eq!(corners, [3, 6]);
}

fn place(parts: &mut StaticParts, streams: usize, found: &MaterialImages, transform: &Transform, colors: Option<&[[f32; 4]]>) {
    let mesh = mesh_with(streams);
    let mut section = static_mesh_to_meshes(&mesh).remove(0);
    let view = static_section(&mut section, &mesh, Some(found.clone()));
    parts.batch((&section, &view, &view.material_key()), transform, colors, None);
}

fn merged(parts: StaticParts) -> Vec<([bool; 2], bool, Mesh)> {
    let mut batches: Vec<_> = parts.batches.into_iter().map(|(key, (_, batch, _))| (key.uv_sets, key.has_colors, batch.into_mesh())).collect();
    batches.sort_by_key(|&(uv_sets, colored, _)| (uv_sets, colored));
    batches
}

fn corners(index: usize, placings: usize) -> Vec<[f32; 2]> {
    let uvs = stream(index);
    [uvs[3], uvs[1], uvs[0]].repeat(placings)
}

#[test]
fn placings_of_a_two_stream_combiner_merge_with_both_sets_in_step() {
    let found = combined(Some(1), None, &[Stream(1), Inherited]);
    let mut parts = StaticParts::default();
    for transform in [Transform::from_xyz(5.0, 0.0, 0.0), Transform::from_scale(Vec3::new(-1.0, 1.0, 1.0))] {
        place(&mut parts, 2, &found, &transform, Some(&[[0.5; 4]; 4]));
    }
    let batches = merged(parts);
    let [(_, _, mesh)] = batches.as_slice() else { panic!("one batch") };
    assert_eq!(mesh.count_vertices(), 6);
    assert_eq!(uvs(mesh, Mesh::ATTRIBUTE_UV_0), Some(corners(1, 2)));
    assert_eq!(uvs(mesh, Mesh::ATTRIBUTE_UV_1), Some(corners(0, 2)));
    assert_eq!(mesh.indices().unwrap().iter().collect::<Vec<_>>(), [0, 1, 2, 3, 5, 4]);
}

#[test]
fn one_look_over_other_streams_merges_with_each_placings_own_coordinates() {
    let mut parts = StaticParts::default();
    for (first, second) in [(1, 2), (5, 7)] {
        place(&mut parts, 8, &combined(Some(first), None, &[Stream(first), Stream(second)]), &Transform::IDENTITY, None);
    }
    let batches = merged(parts);
    let [(_, _, mesh)] = batches.as_slice() else { panic!("one batch") };
    assert_eq!(uvs(mesh, Mesh::ATTRIBUTE_UV_0), Some([corners(1, 1), corners(5, 1)].concat()));
    assert_eq!(uvs(mesh, Mesh::ATTRIBUTE_UV_1), Some([corners(2, 1), corners(7, 1)].concat()));
}

#[test]
fn one_material_over_meshes_with_other_attributes_stays_in_separate_batches() {
    let found = combined(Some(1), None, &[Stream(1), Inherited]);
    let mut parts = StaticParts::default();
    for streams in [2, 1, 0, 1, 2] {
        place(&mut parts, streams, &found, &Transform::IDENTITY, None);
    }
    place(&mut parts, 2, &found, &Transform::IDENTITY, Some(&[[0.5; 4]; 4]));
    let batches = merged(parts);
    let expected = [([None, None], false, 1), ([Some(0), None], false, 2), ([Some(1), Some(0)], false, 2), ([Some(1), Some(0)], true, 1)];
    assert_eq!(batches.len(), expected.len());
    for ((uv_sets, colored, mesh), (streams, expect_colored, placings)) in batches.iter().zip(expected) {
        assert_eq!((*uv_sets, *colored), (streams.map(|stream| stream.is_some()), expect_colored));
        assert_eq!(mesh.count_vertices(), 3 * placings);
        let held = [Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_UV_1].map(|set| uvs(mesh, set));
        assert_eq!(held, streams.map(|stream| stream.map(|index| corners(index, placings))));
        assert_eq!(mesh.attribute(Mesh::ATTRIBUTE_COLOR).map(|colors| colors.len()), expect_colored.then_some(3 * placings));
    }
}

#[test]
fn a_plain_material_batches_its_stream_without_a_second_set() {
    for (base, first) in [(None, 0), (Some(1), 1)] {
        let mut parts = StaticParts::default();
        place(&mut parts, 2, &plain(base), &Transform::IDENTITY, None);
        let batches = merged(parts);
        let [(uv_sets, _, mesh)] = batches.as_slice() else { panic!("one batch") };
        assert_eq!(*uv_sets, [true, false]);
        assert_eq!(uvs(mesh, Mesh::ATTRIBUTE_UV_0), Some(corners(first, 1)));
    }
}

#[test]
fn a_vertex_mask_leaves_unlit_placings_unlit_and_lit_ones_their_own_light() {
    use crate::world::view::vertex_lit;

    let built = |source: &StaticMesh, combiner| {
        let mut base = static_mesh_to_meshes(source).remove(0);
        let view = SectionView { no_scene_lights: true, ..static_section(&mut base, source, Some(vertex_masked(combiner))) };
        (base, view)
    };
    let faded = faded_mesh();
    let (base, view) = built(&faded, None);
    for light in [[128, 64, 32, 255], [10, 200, 90, 255]] {
        let (section, lit) = placed_section(&base, &view, &faded, Some(&[light; 4]));
        let [r, g, b, _] = lighting_colors(&[light])[0];
        assert!(vertex_lit(&lit));
        assert_eq!(vertex_colors(&section), Some(with_fades([r, g, b])));

        let (section, unlit) = placed_section(&base, &view, &faded, None);
        assert!(!vertex_lit(&unlit) && unlit.layers.stages.is_some());
        assert_eq!(vertex_colors(&section), Some(with_fades([1.0; 3])));
    }
    for (source, combiner) in [(&mesh_with(1), None), (&faded, Some(1))] {
        let (base, view) = built(source, combiner);
        let (section, unlit) = placed_section(&base, &view, source, None);
        assert!(vertex_lit(&unlit));
        assert_eq!(vertex_colors(&section), None);
    }
}

#[test]
fn a_lit_mesh_over_a_switch_keeps_its_fades_whichever_choice_it_loads_with() {
    use crate::effects::animated_images::AnimatedImages;
    use crate::world::mesh_light::{DynamicLit, MeshLitMaterial};
    use crate::world::shader_layers::StageRole;
    use crate::world::view::{AnimatedMaterials, MaterialId, SceneLights, section_standard, vertex_lit};
    use bevy::ecs::prelude::{Commands, World};
    use bevy::ecs::world::CommandQueue;
    use bevy::image::Image;

    let Statics { mut game, id, .. } = Statics::new("render-statics-switched-fades/System");
    let source = faded_mesh();
    let light = [[128, 64, 32, 255]; 4];
    let [r, g, b, _] = lighting_colors(&light)[0];
    let fades = Some(with_fades([r, g, b]));
    for (saved, masked) in [("VeilFirst", true), ("PlainFirst", false)] {
        let (mut meshes, mut images, mut poses, mut animated) = (Assets::default(), Assets::default(), Assets::default(), AnimatedImages::default());
        let mut pending = PendingAssets::new(&meshes, &images, &poses);
        let cache = MaterialCache::default();
        let switch = format!("Statics.{saved}");
        let skin = PlacedSkin::Made(path(&switch));
        let found = section_images(&mut game, &mut pending, &cache, Some(&skin), (id, None)).unwrap();
        assert_eq!(found.stages.is_some(), masked, "{saved}");

        let mut base = static_mesh_to_meshes(&source).remove(0);
        let view = SectionView { no_scene_lights: true, ..static_section(&mut base, &source, Some(found)) };
        let (section, view) = placed_section(&base, &view, &source, Some(&light));
        assert!(vertex_lit(&view));
        assert!(view.layers.params.switchable(), "{saved}");
        assert_eq!(vertex_colors(&section), fades, "{saved}");

        let mesh = pending.add_mesh(section);
        pending.insert(&mut meshes, &mut images, &mut poses, &mut animated);
        let mut switches = MaterialSwitches::default();
        switches.extend(switched_images(&mut game, &cache));
        let mut materials = Assets::<MeshLitMaterial>::default();
        let standard = section_standard(&view, SceneLights::Ignored);
        let drawn = materials.add(MeshLitMaterial { base: view.layers.lit(standard), extension: DynamicLit::new(&view.layers) });
        let mut watched = AnimatedMaterials::default();
        watched.watch(MaterialId::MeshLit(drawn.id()), &view, view.texture.as_ref());
        let mut world = World::new();
        world.insert_resource(meshes);
        world.insert_resource(images);
        world.insert_resource(animated);
        world.insert_resource(materials);
        world.insert_resource(watched);

        for (choice, role) in [("Brick", None), ("Veil", Some(StageRole::Diffuse)), ("Dirt", None), ("Veil", Some(StageRole::Diffuse))] {
            let mut queue = CommandQueue::default();
            let mut images = world.remove_resource::<Assets<Image>>().unwrap();
            let changes = vec![(switch.clone(), Some(format!("Statics.{choice}")))];
            switch_materials(&mut game, &mut switches, &mut images, &mut Commands::new(&mut queue, &world), changes);
            world.insert_resource(images);
            queue.apply(&mut world);

            let material = world.resource::<Assets<MeshLitMaterial>>().get(&drawn).unwrap();
            assert!(material.extension.layers.switchable(), "{saved} to {choice}");
            assert_eq!(material.extension.layers.stage_role(), role, "{saved} to {choice}");
            assert_eq!(material.base.base_color_texture.as_ref(), view.texture.as_ref().filter(|_| role.is_none()), "{saved} to {choice}");
            assert_eq!(vertex_colors(world.resource::<Assets<Mesh>>().get(&mesh).unwrap()), fades, "{saved} to {choice}");
        }
    }
}

#[test]
fn an_imported_alpha_bitmap_keeps_its_solid_texels_opaque_and_writes_depth_when_placed() {
    use crate::gpu::shaders::SkyKey;
    use crate::world::mesh_light::DynamicLit;
    use crate::world::shader_layers::PassState;
    use crate::world::view::{SceneLights, section_standard, vertex_lit};
    use bevy::color::Color;
    use bevy::render::render_resource::TextureFormat;

    let blocks = [[[255_u8; 8], [90; 8]], [[0x0f; 8], [90; 8]]].concat().concat();
    let mut paints = PackageBuilder::new("Paints");
    let texture = paints.class("Texture", None);
    paints.property(texture, "Format", PropertyType::Byte, 0);
    let board = paints.texture(texture, "Board", vec![([8, 4], blocks.clone())]);
    paints.default_value(board, "Format", DefaultValue::Byte(7));
    for (flag, set) in [("bMasked", false), ("bAlphaTexture", true)] {
        paints.property(texture, flag, PropertyType::Bool, 0);
        paints.default_value(board, flag, DefaultValue::Bool(set));
    }
    let mut rooms = PackageBuilder::new("Rooms");
    let imported = rooms.import("Paints", ("Paints", "Texture"), "Board");
    let folder = "render-statics-alpha-bitmap/System";
    paints.write_to_temp(folder).unwrap();
    let system = rooms.write_to_temp(folder).unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, rooms) = library.open(system.parent().unwrap(), "System/Rooms.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());

    let own = PlacedSkin::Packaged((rooms, 0));
    let found = section_images(game, &mut assets, &MaterialCache::default(), Some(&own), (rooms, Some(imported))).unwrap();
    let [(handle, picture)] = assets.images.as_slice() else { panic!("one picture") };
    assert_eq!((picture.texture_descriptor.format, picture.data.as_ref()), (TextureFormat::Bc2RgbaUnormSrgb, Some(&blocks)));

    let mesh = mesh_with(1);
    let mut base = static_mesh_to_meshes(&mesh).remove(0);
    let view = SectionView { no_scene_lights: true, ..static_section(&mut base, &mesh, Some(found)) };
    let light = [[128, 64, 32, 0]; 4];
    let [r, g, b, _] = lighting_colors(&light)[0];
    for (lighting, colors) in [(Some(&light[..]), Some(vec![[r, g, b, 1.0]; 4])), (None, None)] {
        let (section, view) = placed_section(&base, &view, &mesh, lighting);
        assert!(vertex_lit(&view) && view.layers.fade.is_none());
        assert_eq!(vertex_colors(&section), colors);

        let material = view.layers.lit(section_standard(&view, SceneLights::Ignored));
        assert_eq!((material.alpha_mode, material.base_color), (AlphaMode::Blend, Color::linear_rgba(1.0, 1.0, 1.0, 1.0)));
        assert_eq!(material.base_color_texture.as_ref(), Some(handle));

        let extension = DynamicLit::new(&view.layers);
        assert_eq!(extension.layers.blend_cutoff, 0.5 / 255.0);
        let key = SkyKey::from(&extension);
        assert_eq!(key.pass, PassState { blend: None, depth_write: Some(true), no_depth_test: false, wire: false });
        assert!(key.stages.is_none() && !key.sky);
    }
}
