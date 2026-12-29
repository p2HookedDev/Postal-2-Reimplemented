use p2_assets::{Terrain, TerrainLayer, UvModifier};
use p2_bevy_assets::library::Library;
use p2_bevy_assets::static_mesh_to_meshes;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

use super::super::mesh_sections::static_section;
use super::super::mesh_sections::tests::{faded_mesh, vertex_masked};
use super::*;

#[test]
fn a_null_or_missing_decoration_material_has_none() {
    let materials = [7, 0];
    assert_eq!(decoration_material(&materials, 0), Some(7));
    assert_eq!(decoration_material(&materials, 1), None);
    assert_eq!(decoration_material(&materials, 2), None);
}

#[test]
fn a_vertex_between_texel_centres_reaches_both_texels() {
    let alpha = [0, 255, 0, 0];
    let at = |texel: f32| [(texel + 0.5) / 4.0, 0.5];
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(0.0)), 0.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(1.0 / 3.0)), 1.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(2.0 - 1.0 / 3.0)), 1.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(2.0)), 0.0);
    assert_eq!(filtered_alpha_reach(&alpha, (4, 1), at(3.0)), 0.0);
}

#[test]
fn a_cell_groups_similar_colours_but_keeps_both_sides_of_the_alpha_cutoff() {
    let at = |x, red, alpha| p2_assets::Decoration {
        location: Vector::new(x, 0.0, 0.0),
        rotation: Default::default(),
        scale: Vector::new(1.0, 1.0, 1.0),
        color: [red, 200, 0, alpha],
    };
    let layer = DecorationLayer {
        mesh: 1,
        fadeout_radius: [100.0, 400.0],
        placements: vec![at(1.0, 63, 127), at(2.0, 65, 127), at(3.0, 64, 128)],
        in_sky: false,
        zone: 2,
    };
    let section = SectionView::textured(Handle::default(), Some(MaterialImages::default()));
    let mut models = group_decorations(layer, &[section], 1.0);
    models.sort_by_key(|model| model.sections[0].layers.params.decoration.color);
    assert_eq!(models.len(), 2);
    for (model, (alpha, count)) in models.iter().zip([(127, 2), (128, 1)]) {
        let placement = model.sections[0].layers.params.decoration;
        assert_eq!(placement.color.to_le_bytes(), [64, 200, 0, alpha]);
        assert_eq!(placement.fadeout_radius.to_array(), [100.0, 400.0]);
        assert_eq!(model.instances.len(), count);
        assert_eq!(model.zone.as_ref().unwrap().zones, [2]);
        assert!(!model.casts);
    }
}

#[test]
fn a_decoration_keeps_its_colour_apart_from_the_vertex_mask_and_the_picture() {
    let mesh = faded_mesh();
    for (combiner, masked) in [(None, true), (Some(1), false)] {
        let mut found = vertex_masked(combiner);
        found.state.color = Some([10, 130, 80, 40]);
        found.state.combiner_color = Some([100, 20, 200, 90]);
        let section = static_section(&mut static_mesh_to_meshes(&mesh).remove(0), &mesh, Some(found));
        let drawn = section.for_decoration([255, 64, 0, 127], [100.0, 400.0]);
        assert_eq!((drawn.no_scene_lights, drawn.fullbright), (true, masked));
        assert_eq!(drawn.layers.params.decoration.color.to_le_bytes(), [255, 64, 0, 127]);
        assert!(drawn.two_sided);
        assert_eq!(drawn.tint, section.tint);
        assert_eq!(drawn.layers.stages.unwrap().tint, section.layers.stages.unwrap().tint);
    }
}

#[test]
fn a_moving_or_self_lit_layer_draws_apart_while_plain_layers_share_one_pass() {
    let mut package = PackageBuilder::new("Ground");
    let [texture, panner, shader] = ["Texture", "TexPanner", "Shader"].map(|class| package.class(class, None));
    package.property(texture, "Format", PropertyType::Byte, 0);
    package.property(panner, "Material", PropertyType::Object, 0);
    package.property(panner, "PanRate", PropertyType::Float, 0);
    package.property(shader, "SelfIllumination", PropertyType::Object, 0);
    let [soil, grass, full, half] = [("Soil", 10), ("Grass", 20), ("Full", 255), ("Half", 128)].map(|(name, byte)| {
        let bitmap = package.texture(texture, name, vec![([2, 2], vec![byte; 16])]);
        package.default_value(bitmap, "Format", DefaultValue::Byte(5));
        bitmap
    });
    let sliding = package.object(panner, "Sliding");
    package.default_value(sliding, "Material", DefaultValue::Object(soil));
    package.default_value(sliding, "PanRate", DefaultValue::Float(0.25));
    let lamp = package.object(shader, "Lamp");
    package.default_value(lamp, "SelfIllumination", DefaultValue::Object(soil));

    let color = package.struct_type("Color");
    for channel in ["B", "G", "R", "A"] {
        package.property(color, channel, PropertyType::Byte, 0);
    }
    let constant = package.class("ConstantColor", None);
    package.property(constant, "Color", PropertyType::Struct(color), 0);
    let paint = package.object(constant, "Paint");
    let rgba = [51, 104, 239, 213];
    package.default_value(paint, "Color", DefaultValue::Color(rgba));

    let system = package.write_to_temp("terrain-layers/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, id) = library.open(system.parent().unwrap(), "System/Ground.u").unwrap();
    let cache = MaterialCache::default();
    let mut pending = PendingAssets::new(&Default::default(), &Default::default(), &Default::default());
    let [plain, moving, top_moving, lit, tinted] = [(soil, grass), (sliding, grass), (grass, sliding), (lamp, grass), (soil, paint)].map(|(first, second)| {
        let terrain = Terrain {
            width: 2,
            height: 2,
            heightmap: 0,
            scale: Vector::new(1.0, 1.0, 1.0),
            location: Vector::ZERO,
            vertices: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 1.0, 0.0]],
            vertex_colors: Vec::new(),
            quad_visibility: Vec::new(),
            edge_turn: Vec::new(),
            layers: [(first, full), (second, half)].map(|(texture, alpha_map)| TerrainLayer { texture, alpha_map, ..Default::default() }).to_vec(),
            sector_size: 16,
            inverted: false,
            deco_layers: Vec::new(),
        };
        let surface = TerrainSurface { terrain: &terrain, normals: &[[0.0, 0.0, 1.0]; 4], alpha_uvs: &[[0.5; 2]; 4], lighting: None };
        let layers = terrain_layers(game, &mut pending, &cache, id, &surface);
        sector_sections(&mut pending, &surface, &[[0, 2, 1]], &layers.iter().collect::<Vec<_>>(), false).0
    });

    let [shared] = plain.as_slice() else { panic!("{} plain sections", plain.len()) };
    assert_eq!((shared.alpha_mode, shared.terrain.len(), shared.terrain_layer), (AlphaMode::Opaque, 2, None));
    assert!(shared.uv.is_empty() && shared.alpha_map.is_none());

    let coverage = |section: &SectionView| {
        let map = section.alpha_map.as_ref().unwrap();
        pending.images.iter().find(|(handle, _)| handle == map).unwrap().1.data.as_ref().unwrap()[0]
    };
    let pan = UvModifier::Panner { direction: [1.0, 0.0], rate: 0.25 };
    for (case, sections, first_uv, second_uv) in [
        ("moving base", &moving, vec![pan], Vec::new()),
        ("moving top", &top_moving, Vec::new(), vec![pan]),
        ("self-lit", &lit, Vec::new(), Vec::new()),
        ("tinted", &tinted, Vec::new(), Vec::new()),
    ] {
        let [first, top] = sections.as_slice() else { panic!("{} {case} sections", sections.len()) };
        assert_eq!((first.alpha_mode, top.alpha_mode), (AlphaMode::Opaque, AlphaMode::Blend), "{case}");
        assert_eq!((first.terrain_layer, top.terrain_layer), (None, Some(1)), "{case}");
        assert!(first.terrain.is_empty() && top.terrain.is_empty(), "{case}");
        assert_eq!([first, top].map(coverage), [255, 128], "{case}");
        assert_eq!((&first.uv, &top.uv), (&first_uv, &second_uv), "{case}");
    }
    assert_ne!(lit[0].layers.params.flags, lit[1].layers.params.flags);
    assert_eq!((tinted[0].tint, tinted[1].tint), ([1.0; 4], crate::world::scene::linear_tint(Some(rgba))));
}
