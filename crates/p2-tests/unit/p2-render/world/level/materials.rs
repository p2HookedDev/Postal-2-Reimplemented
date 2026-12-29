use bevy::asset::Assets;
use p2_assets::{Fade, FadeKind, FadeLayer};
use p2_bevy_assets::library::Library;
use p2_test_package::{PackageBuilder, PropertyType};

use super::super::PendingAssets;
use super::*;

const TINT: [u8; 4] = [128, 64, 255, 100];

#[test]
fn live_constant_colors_share_the_packaged_picture_and_alpha_rules() {
    let mut package = PackageBuilder::new("Constants");
    let color = package.struct_type("Color");
    for member in ["B", "G", "R", "A"] {
        package.property(color, member, PropertyType::Byte, 0);
    }
    let constant = package.class("ConstantColor", None);
    package.property(constant, "Color", PropertyType::Struct(color), 0);
    package.object(constant, "Flat");
    let system = package.write_to_temp("render-constants/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Constants.u").unwrap();
    let (meshes, images, bindposes) = (Assets::default(), Assets::default(), Assets::default());
    let mut assets = PendingAssets::new(&meshes, &images, &bindposes);
    let cache = MaterialCache::default();

    let packaged = cache.skin_images(game, &mut assets, &SkinMaterial::Path("Constants.Flat".into())).unwrap();
    for color in [[0; 4], TINT] {
        for (two_sided, alpha_blend) in [(false, false), (true, false), (false, true)] {
            let live = cache.skin_images(game, &mut assets, &SkinMaterial::Constant { color, two_sided, alpha_blend }).unwrap();
            assert_eq!(live.image, packaged.image);
            assert_eq!(live.state, RenderState { color: Some(color), two_sided, color_blend: alpha_blend, ..packaged.state.clone() });
        }
    }
    let mut skins = [None, Some(SkinMaterial::Path("Constants.Flat".into())), Some(SkinMaterial::Constant { color: TINT, two_sided: false, alpha_blend: true })];
    assert!(cache.skin_at(game, &mut assets, &skins, 0).is_none());
    assert_eq!(cache.skin_at(game, &mut assets, &skins, 1).unwrap().skin, None);
    assert_eq!(skins[2].as_mut().unwrap().take_color(), Some(TINT));
    let live = cache.skin_at(game, &mut assets, &skins, 2).unwrap();
    assert_eq!(live.skin, Some(SkinColor { slot: 2, color: [255; 4], alpha_blend: true, ..Default::default() }));
    assert_eq!(live.state.color, Some([255; 4]));
    assert_eq!(live.image, packaged.image);
    assert_eq!(assets.images.len(), 1);
}

#[test]
fn a_tint_reaches_the_combiner_and_the_fade_below_it() {
    let skin = TintedSkin { material: "Paint.Panel".into(), color: TINT, two_sided: false, alpha_blend: false };
    let tinted = |state: RenderState| {
        let mut images = MaterialImages { state, ..MaterialImages::default() };
        skin.apply(&mut images);
        images.state
    };
    let half = [128, 255, 255, 255];
    let product = Some([64, 64, 255, 100]);

    let plain = tinted(RenderState { color: Some(half), ..RenderState::default() });
    assert_eq!((plain.color, plain.combiner_color), (product, None));
    for (above, expected) in [(None, Some(TINT)), (Some(half), product)] {
        let combined = tinted(RenderState { combiner: Some(1), combiner_color: above, ..RenderState::default() });
        assert_eq!((combined.color, combined.combiner_color), (Some(TINT), expected));
        let fade = Fade { color1: [255; 4], color2: [255; 4], period: 1.0, phase: 0.0, kind: FadeKind::Linear };
        let faded = tinted(RenderState { fade: Some(FadeLayer { fade, outer: above }), ..RenderState::default() });
        assert_eq!(faded.fade.unwrap().outer, expected);
    }
}

#[test]
fn a_masked_shader_moves_and_tints_its_stages_beside_the_baked_picture() {
    use crate::world::scene::{SectionView, linear_tint};
    use bevy::math::Vec4;
    use p2_test_package::DefaultValue;

    const HALF: [u8; 4] = [128, 255, 255, 255];
    let mut p = PackageBuilder::new("Skies");
    let rgba = p.struct_type("Color");
    for member in ["B", "G", "R", "A"] {
        p.property(rgba, member, PropertyType::Byte, 0);
    }
    let [texture, shader, panner, scaler, coat] = ["Texture", "Shader", "TexPanner", "TexScaler", "ColorModifier"].map(|class| p.class(class, None));
    for (class, property) in [(shader, "Diffuse"), (shader, "Opacity"), (panner, "Material"), (scaler, "Material"), (coat, "Material")] {
        p.property(class, property, PropertyType::Object, 0);
    }
    for (class, property) in [(texture, "Format"), (panner, "TexCoordSource"), (scaler, "TexCoordSource")] {
        p.property(class, property, PropertyType::Byte, 0);
    }
    for (class, property) in [(panner, "PanRate"), (scaler, "UScale"), (scaler, "VScale")] {
        p.property(class, property, PropertyType::Float, 0);
    }
    p.property(coat, "Color", PropertyType::Struct(rgba), 0);
    let [cloud, hole] = ["Cloud", "Hole"].map(|name| {
        let picture = p.texture(texture, name, vec![([1, 1], vec![30; 4])]);
        p.default_value(picture, "Format", DefaultValue::Byte(5));
        picture
    });
    let [slow, fast] = [("Slow", 0.25), ("Fast", 0.5)].map(|(name, rate)| {
        let panned = p.object(panner, name);
        p.default_value(panned, "Material", DefaultValue::Object(cloud));
        p.default_value(panned, "TexCoordSource", DefaultValue::Byte(13));
        p.default_value(panned, "PanRate", DefaultValue::Float(rate));
        panned
    });
    let dye = p.object(coat, "Dye");
    p.default_value(dye, "Material", DefaultValue::Object(slow));
    p.default_value(dye, "Color", DefaultValue::Color(HALF));
    let [panel, _, _] = [("Panel", slow), ("Quick", fast), ("Dyed", dye)].map(|(name, diffuse)| {
        let masked = p.object(shader, name);
        p.default_value(masked, "Diffuse", DefaultValue::Object(diffuse));
        p.default_value(masked, "Opacity", DefaultValue::Object(hole));
        masked
    });
    let above = p.object(scaler, "Above");
    p.default_value(above, "Material", DefaultValue::Object(panel));
    p.default_value(above, "TexCoordSource", DefaultValue::Byte(13));
    for scale in ["UScale", "VScale"] {
        p.default_value(above, scale, DefaultValue::Float(2.0));
    }
    let system = p.write_to_temp("render-masked-shaders/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Skies.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();

    let [scaled, plain, quick] = ["Above", "Panel", "Quick"].map(|name| cache.skin_images(game, &mut assets, &SkinMaterial::Path(format!("Skies.{name}"))).unwrap());
    assert!(assets.images.iter().any(|(image, _)| *image == scaled.image));
    assert_ne!(plain.image, quick.image);
    assert_eq!(plain.stages.as_ref().unwrap().textures, quick.stages.as_ref().unwrap().textures);
    for (images, scale, pan) in [(&scaled, 2.0, 0.5), (&plain, 1.0, 0.25), (&quick, 1.0, 0.5)] {
        let staged = images.layers().stages.unwrap();
        let slots: Vec<_> = staged.images.program.stages.iter().filter_map(|stage| stage.texture.as_ref()).collect();
        assert_eq!(slots.len(), 2);
        for (seconds, moved) in [(0.0, 0.0), (1.0, pan)] {
            for (slot, offset) in slots.iter().zip([0.0, moved]) {
                assert_eq!(staged.rows(slot, seconds), (Vec4::new(scale, 0.0, offset, 0.0), Vec4::new(0.0, scale, 0.0, 0.0)));
            }
        }
    }

    for (name, own, product) in [("Above", None, TINT), ("Dyed", Some(HALF), [64, 64, 255, 100])] {
        let material = format!("Skies.{name}");
        let packaged = cache.skin_images(game, &mut assets, &SkinMaterial::Path(material.clone())).unwrap();
        let live = SkinMaterial::Tinted(TintedSkin { material, color: TINT, two_sided: false, alpha_blend: false });
        let tinted = cache.skin_images(game, &mut assets, &live).unwrap();
        for (images, color) in [(packaged, own), (tinted, Some(product))] {
            assert_eq!(images.state.color, color);
            assert_eq!(images.layers().stages.unwrap().tint, linear_tint(color));
            assert_eq!(SectionView::textured(Handle::default(), Some(images)).layers.own.color, color);
        }
    }
}

#[test]
fn the_last_color_modifier_keeps_earlier_flags_and_tints_the_constant_once() {
    use p2_test_package::DefaultValue;

    let mut p = PackageBuilder::new("Paints");
    let rgba = p.struct_type("Color");
    for member in ["B", "G", "R", "A"] {
        p.property(rgba, member, PropertyType::Byte, 0);
    }
    let flat = p.class("ConstantColor", None);
    let coat = p.class("ColorModifier", None);
    for class in [flat, coat] {
        p.property(class, "Color", PropertyType::Struct(rgba), 0);
    }
    p.property(coat, "Material", PropertyType::Object, 0);
    p.property(coat, "AlphaBlend", PropertyType::Bool, 0);
    p.property(coat, "RenderTwoSided", PropertyType::Bool, 0);
    let base = p.object(flat, "Flat");
    p.default_value(base, "Color", DefaultValue::Color([128, 255, 255, 128]));
    let inner = p.object(coat, "Inner");
    let outer = p.object(coat, "Outer");
    for (modifier, material, color) in [(inner, base, TINT), (outer, inner, [0; 4])] {
        p.default_value(modifier, "Color", DefaultValue::Color(color));
        p.default_value(modifier, "Material", DefaultValue::Object(material));
        p.default_value(modifier, "AlphaBlend", DefaultValue::Bool(modifier == outer));
        p.default_value(modifier, "RenderTwoSided", DefaultValue::Bool(modifier == inner));
    }
    let system = p.write_to_temp("render-stacked-colors/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Paints.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let outer = SkinMaterial::Tinted(TintedSkin { material: "Paints.Inner".into(), color: [0; 4], two_sided: false, alpha_blend: true });
    for skin in [SkinMaterial::Path("Paints.Outer".into()), outer] {
        let found = cache.skin_at(game, &mut assets, &[Some(skin)], 0).unwrap();
        assert_eq!(found.state.color, Some([64, 64, 255, 50]));
        assert!(found.state.two_sided && found.state.color_blend);
        assert!(found.skin.is_none());
    }
}

#[test]
fn a_skin_over_a_switch_keeps_its_slot_and_flags_while_an_inner_color_hides_it() {
    use p2_test_package::DefaultValue;

    let mut p = PackageBuilder::new("Swaps");
    let rgba = p.struct_type("Color");
    for member in ["B", "G", "R", "A"] {
        p.property(rgba, member, PropertyType::Byte, 0);
    }
    let [flat, coat, switch] = ["ConstantColor", "ColorModifier", "MaterialSwitch"].map(|class| p.class(class, None));
    for class in [flat, coat] {
        p.property(class, "Color", PropertyType::Struct(rgba), 0);
    }
    for class in [coat, switch] {
        p.property(class, "Material", PropertyType::Object, 0);
    }
    let base = p.object(flat, "Flat");
    p.default_value(base, "Color", DefaultValue::Color([255; 4]));
    let inner = p.object(coat, "Inner");
    p.default_value(inner, "Color", DefaultValue::Color(TINT));
    p.default_value(inner, "Material", DefaultValue::Object(base));
    let swap = p.object(switch, "Swap");
    p.default_value(swap, "Material", DefaultValue::Object(inner));
    let system = p.write_to_temp("render-hidden-tints/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Swaps.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();

    let tinted = |material: &str| Some(SkinMaterial::Tinted(TintedSkin { material: material.into(), color: [255; 4], two_sided: true, alpha_blend: true }));
    let skins = [tinted("Swaps.Inner"), tinted("Swaps.Swap")];
    let [fixed, switched] = [0, 1].map(|slot| cache.skin_at(game, &mut assets, &skins, slot).unwrap());
    for found in [&switched, &fixed] {
        assert!(found.state.color_modifier);
        assert_eq!(found.state.color, Some(TINT));
    }
    assert_eq!(switched.skin, Some(SkinColor { slot: 1, color: [255; 4], two_sided: true, alpha_blend: true, actor: None }));
    assert_eq!(fixed.skin, None);
}

#[test]
fn a_switch_drawing_its_fallback_has_its_own_flat_image() {
    use p2_assets::{AlphaOperation, ColorOperation};
    use p2_test_package::DefaultValue;

    let mut p = PackageBuilder::new("Engine");
    let material = p.class("Material", None);
    p.property(material, "FallbackMaterial", PropertyType::Object, 0);
    let [texture, switch, combiner] = ["Texture", "MaterialSwitch", "Combiner"].map(|class| p.class(class, Some(material)));
    for (class, property) in [(switch, "Material"), (combiner, "Material1"), (combiner, "Material2")] {
        p.property(class, property, PropertyType::Object, 0);
    }
    for (class, property) in [(texture, "Format"), (combiner, "CombineOperation"), (combiner, "AlphaOperation")] {
        p.property(class, property, PropertyType::Byte, 0);
    }
    let still = p.texture(texture, "Still", vec![([1, 1], vec![30; 4])]);
    p.default_value(still, "Format", DefaultValue::Byte(5));
    let mixed = p.object(combiner, "Mixed");
    for side in ["Material1", "Material2"] {
        p.default_value(mixed, side, DefaultValue::Object(still));
    }
    p.default_value(mixed, "CombineOperation", DefaultValue::Byte(ColorOperation::Add as u8));
    p.default_value(mixed, "AlphaOperation", DefaultValue::Byte(AlphaOperation::Material1 as u8));
    let [empty, spare, full, relay, blend] = ["Empty", "Spare", "Full", "Relay", "Blend"].map(|name| p.object(switch, name));
    p.default_value(full, "Material", DefaultValue::Object(still));
    for (switch, fallback) in [(empty, still), (spare, still), (relay, full), (blend, mixed)] {
        p.default_value(switch, "FallbackMaterial", DefaultValue::Object(fallback));
    }
    let mut far = PackageBuilder::new("Far");
    far.class("Panel", None);
    let imported = far.import("Engine", ("Engine", "MaterialSwitch"), "Empty");
    let system = p.write_to_temp("render-fallback-switches/System").unwrap();
    far.write_to_temp("render-fallback-switches/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, far) = library.open(system.parent().unwrap(), "System/Far.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();

    let paths = ["Still", "Empty", "Spare", "Full", "Relay", "Blend"].map(|name| format!("Engine.{name}"));
    let found = paths.each_ref().map(|path| cache.skin_images(game, &mut assets, &SkinMaterial::Path(path.clone())).unwrap());
    assert_eq!(found.iter().map(|images| images.image.id()).collect::<FxHashSet<_>>().len(), found.len());
    assert_eq!(found.each_ref().map(|images| images.state.switch.is_some()), [false, true, true, true, true, true]);
    assert_eq!(cache.images(game, &mut assets, far, imported).unwrap().image, found[1].image);

    let (package, blend) = game.export_by_path("Engine.Blend").unwrap();
    assert!(game.material_source(package, export_reference(blend)).unwrap().0.stages.is_some());
    assert!(found[5].stages.is_none());

    let switched: FxHashMap<_, _> = switched_images(game, &cache).into_iter().map(|(switch, drawn)| (switch, (drawn.image, drawn.whole))).collect();
    assert_eq!(switched.len(), 5);
    for (path, images) in paths.iter().zip(&found).skip(1) {
        assert_eq!(switched[&game.export_by_path(path).unwrap()], (images.image.id(), true), "{path}");
    }
}

#[test]
fn an_imported_vertex_mask_shares_its_stages_between_every_user() {
    use super::super::mesh_sections::static_section;
    use super::super::mesh_sections::tests::{faded_mesh, mesh_with, vertex_colors};
    use crate::world::scene::SectionView;
    use p2_bevy_assets::static_mesh_to_meshes;
    use p2_test_package::DefaultValue;

    let mut veils = PackageBuilder::new("Veils");
    let [texture, shader, vertex] = ["Texture", "Shader", "VertexColor"].map(|class| veils.class(class, None));
    veils.property(texture, "Format", PropertyType::Byte, 0);
    for property in ["Diffuse", "Opacity"] {
        veils.property(shader, property, PropertyType::Object, 0);
    }
    let cloth = veils.texture(texture, "Cloth", vec![([1, 1], vec![200; 4])]);
    veils.default_value(cloth, "Format", DefaultValue::Byte(5));
    let fade = veils.object(vertex, "Fade");
    let veil = veils.object(shader, "Veil");
    for (property, material) in [("Diffuse", cloth), ("Opacity", fade)] {
        veils.default_value(veil, property, DefaultValue::Object(material));
    }
    let mut rooms = PackageBuilder::new("Rooms");
    let imported = rooms.import("Veils", ("Veils", "Shader"), "Veil");
    let folder = "render-imported-vertex-mask/System";
    veils.write_to_temp(folder).unwrap();
    let system = rooms.write_to_temp(folder).unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, rooms) = library.open(system.parent().unwrap(), "System/Rooms.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();

    let own = cache.skin_images(game, &mut assets, &SkinMaterial::Path("Veils.Veil".into())).unwrap();
    let shared = own.stages.clone().unwrap();
    for (source, fades) in [(faded_mesh(), true), (mesh_with(1), false), (faded_mesh(), true)] {
        let found = cache.images(game, &mut assets, rooms, imported).unwrap();
        assert!(Arc::ptr_eq(found.stages.as_ref().unwrap(), &shared));
        assert!(SectionView::textured(Handle::default(), Some(found.clone())).layers.stages.is_none());
        let mut section = static_mesh_to_meshes(&source).remove(0);
        let view = static_section(&mut section, &source, Some(found));
        assert_eq!(view.texture, Some(own.image.clone()));
        assert_eq!(view.layers.stages.map(|staged| Arc::ptr_eq(&staged.images, &shared)), fades.then_some(true));
        assert_eq!(vertex_colors(&section).is_some(), fades);
    }
}
