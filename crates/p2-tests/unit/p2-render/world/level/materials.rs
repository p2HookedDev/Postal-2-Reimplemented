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
    assert_eq!(cache.skin_at(game, &mut assets, &skins, 1).unwrap().skin_slot, None);
    assert_eq!(skins[2].as_mut().unwrap().take_color(), Some(TINT));
    let live = cache.skin_at(game, &mut assets, &skins, 2).unwrap();
    assert_eq!((live.skin_slot, live.state.color), (Some(2), Some([255; 4])));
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
        assert!(found.skin_slot.is_none());
    }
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
