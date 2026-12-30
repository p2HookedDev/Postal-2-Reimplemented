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
fn an_outer_skin_uses_the_same_sides_on_load_and_after_a_switch() {
    use crate::world::scene::SectionView;
    use p2_assets::{Blending, FinalBlend, FrameBufferBlending};

    for two_sided in [false, true] {
        let bitmap = RenderState { blending: Some(Blending::Opaque), two_sided, ..Default::default() };
        let pass = FinalBlend { blending: FrameBufferBlending::Overwrite, alpha_ref: Some(90) };
        let final_blend = RenderState { blending: Some(Blending::Masked), final_blend: Some(pass), ..bitmap.clone() };
        let shader = RenderState { static_light_1x: Some(false), ..bitmap.clone() };
        let inner = RenderState { color_modifier: true, ..bitmap.clone() };
        for requested in [false, true] {
            let outer = TintedSkin { material: "Paint.Panel".into(), color: TINT, two_sided: requested, alpha_blend: true };
            let skin = SkinColor { color: TINT, two_sided: requested, alpha_blend: true, ..Default::default() };
            for (state, expected) in [(&bitmap, requested), (&final_blend, two_sided), (&shader, requested || two_sided), (&inner, requested || two_sided)] {
                let mut images = MaterialImages { state: state.clone(), ..Default::default() };
                let original = SectionView::textured(Handle::default(), Some(images.clone()));
                outer.apply(&mut images);
                let initial = SectionView::textured(Handle::default(), Some(images));
                let changed = original.under_skin(Some(skin));
                assert_eq!((initial.two_sided, changed.two_sided), (expected, expected), "{state:?} and {requested}");
                assert_eq!((initial.alpha_mode, initial.layers.params.blend_cutoff), (changed.alpha_mode, changed.layers.params.blend_cutoff));
            }
        }
    }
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
    p.default_value(dye, "Color", DefaultValue::Color([0; 4]));
    let [panel, _, dyed] = [("Panel", slow), ("Quick", fast), ("Dyed", dye)].map(|(name, diffuse)| {
        let masked = p.object(shader, name);
        p.default_value(masked, "Diffuse", DefaultValue::Object(diffuse));
        p.default_value(masked, "Opacity", DefaultValue::Object(hole));
        masked
    });
    let coated = p.object(coat, "Coated");
    p.default_value(coated, "Material", DefaultValue::Object(dyed));
    p.default_value(coated, "Color", DefaultValue::Color(HALF));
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
    for (images, scale, pan) in [(&scaled, 0.5, 0.25), (&plain, 1.0, 0.25), (&quick, 1.0, 0.5)] {
        let staged = images.layers().stages.unwrap();
        let slots: Vec<_> = staged.images.program.stages.iter().filter_map(|stage| stage.texture.as_ref()).collect();
        assert_eq!(slots.len(), 2);
        for (seconds, moved) in [(0.0, 0.0), (1.0, pan)] {
            for (slot, offset) in slots.iter().zip([0.0, moved]) {
                assert_eq!(staged.rows(slot, seconds), (Vec4::new(scale, 0.0, offset, 0.0), Vec4::new(0.0, scale, 0.0, 0.0)));
            }
        }
    }

    for (name, own, product) in [("Above", None, TINT), ("Dyed", None, TINT), ("Coated", Some(HALF), HALF)] {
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

fn pool_package() -> PackageBuilder {
    use p2_test_package::DefaultValue;

    let mut p = PackageBuilder::new("Pool");
    let [texture, cube, constant, shader, combiner, env] = ["Texture", "Cubemap", "ConstantColor", "Shader", "Combiner", "TexEnvMap"].map(|class| p.class(class, None));
    for name in ["Diffuse", "Opacity", "Specular", "SpecularityMask", "SelfIllumination", "SelfIlluminationMask"] {
        p.property(shader, name, PropertyType::Object, 0);
    }
    for name in ["Material1", "Material2", "Mask"] {
        p.property(combiner, name, PropertyType::Object, 0);
    }
    p.property(texture, "Format", PropertyType::Byte, 0);
    p.property(combiner, "CombineOperation", PropertyType::Byte, 0);
    let faces = p.property(cube, "Faces", PropertyType::Object, 0);
    p.array_dim(faces, 6);
    let [base, mask, gloss, film] = [("Base", [115; 4]), ("Mask", [115; 4]), ("Gloss", [115; 4]), ("Film", [20, 30, 40, 210])].map(|(name, texel)| {
        let image = p.texture(texture, name, vec![([1, 1], texel.to_vec())]);
        p.default_value(image, "Format", DefaultValue::Byte(5));
        image
    });
    let sky = p.object(cube, "Sky");
    for face in 0..6 {
        p.default_object_at(sky, "Faces", face, gloss);
    }
    let dye = p.object(constant, "Dye");
    let [stained, reflected] = [("Stained", base, dye), ("Reflected", sky, base)].map(|(name, first, second)| {
        let product = p.object(combiner, name);
        p.default_value(product, "Material1", DefaultValue::Object(first));
        p.default_value(product, "Material2", DefaultValue::Object(second));
        p.default_value(product, "CombineOperation", DefaultValue::Byte(p2_assets::ColorOperation::Multiply as u8));
        product
    });
    let [pond, _] = [("Pond", stained, mask), ("Glass", reflected, dye)].map(|(name, color, alpha)| {
        let surface = p.object(shader, name);
        p.default_value(surface, "Diffuse", DefaultValue::Object(color));
        p.default_value(surface, "Opacity", DefaultValue::Object(alpha));
        surface
    });
    p.default_value(pond, "Specular", DefaultValue::Object(sky));
    p.default_value(pond, "SpecularityMask", DefaultValue::Object(gloss));
    for (name, opacity, shine) in [("Pane", base, gloss), ("Mirror", base, base), ("Clear", base, 0), ("Wall", 0, gloss)] {
        let surface = p.object(shader, name);
        for (field, input) in [("Diffuse", base), ("Opacity", opacity), ("Specular", sky), ("SpecularityMask", shine)] {
            if input != 0 {
                p.default_value(surface, field, DefaultValue::Object(input));
            }
        }
    }
    let tube = p.object(shader, "Tube");
    for field in ["Diffuse", "Opacity", "SelfIllumination", "SelfIlluminationMask"] {
        p.default_value(tube, field, DefaultValue::Object(base));
    }
    p.default_value(tube, "Specular", DefaultValue::Object(sky));
    p.default_value(tube, "SpecularityMask", DefaultValue::Object(gloss));
    let panner = p.class("TexPanner", None);
    p.property(panner, "Material", PropertyType::Object, 0);
    p.property(panner, "TexCoordSource", PropertyType::Byte, 0);
    p.property(panner, "PanRate", PropertyType::Float, 0);
    let moving = p.object(panner, "Moving");
    p.default_value(moving, "Material", DefaultValue::Object(mask));
    p.default_value(moving, "TexCoordSource", DefaultValue::Byte(13));
    p.default_value(moving, "PanRate", DefaultValue::Float(1.0));
    p.property(combiner, "InvertMask", PropertyType::Bool, 0);
    let mixed = p.object(combiner, "Mixed");
    for (field, image) in [("Material1", moving), ("Material2", base), ("Mask", gloss)] {
        p.default_value(mixed, field, DefaultValue::Object(image));
    }
    p.default_value(mixed, "CombineOperation", DefaultValue::Byte(p2_assets::ColorOperation::AlphaBlendWithMask as u8));
    p.default_value(mixed, "InvertMask", DefaultValue::Bool(true));
    let fire = p.object(shader, "Fire");
    for (field, image) in [("Diffuse", mixed), ("SelfIllumination", mixed), ("SelfIlluminationMask", gloss), ("Opacity", base)] {
        p.default_value(fire, field, DefaultValue::Object(image));
    }
    p.property(env, "Material", PropertyType::Object, 0);
    p.property(env, "EnvMapType", PropertyType::Byte, 0);
    let room = p.object(env, "Room");
    p.default_value(room, "Material", DefaultValue::Object(sky));
    p.default_value(room, "EnvMapType", DefaultValue::Byte(0));
    for (name, color, shine) in [("StainedSky", stained, sky), ("StainedRoom", stained, room), ("MixedSky", mixed, sky), ("MixedRoom", mixed, room)] {
        let surface = p.object(shader, name);
        for (field, input) in [("Diffuse", color), ("Specular", shine), ("SpecularityMask", film)] {
            p.default_value(surface, field, DefaultValue::Object(input));
        }
    }
    p
}

fn tested_reflections() -> PackageBuilder {
    use p2_assets::{AlphaOperation, ColorOperation, FrameBufferBlending};
    use p2_test_package::DefaultValue as Value;

    let mut p = PackageBuilder::new("Grilles");
    let [texture, cube, combiner, pass, channel, switch] = ["Texture", "Cubemap", "Combiner", "FinalBlend", "TexCoordSource", "MaterialSwitch"]
        .map(|class| p.class(class, None));
    for (class, field) in [(combiner, "Material1"), (combiner, "Material2"), (pass, "Material"), (channel, "Material"), (switch, "Material")] {
        p.property(class, field, PropertyType::Object, 0);
    }
    for (class, field) in [(texture, "Format"), (combiner, "CombineOperation"), (combiner, "AlphaOperation"), (pass, "FrameBufferBlending"), (pass, "AlphaRef")] {
        p.property(class, field, PropertyType::Byte, 0);
    }
    p.property(pass, "AlphaTest", PropertyType::Bool, 0);
    p.property(channel, "SourceChannel", PropertyType::Int, 0);
    let faces = p.property(cube, "Faces", PropertyType::Object, 0);
    p.array_dim(faces, 6);
    let base = p.texture(texture, "Grid", vec![([1, 1], vec![200; 4])]);
    p.default_value(base, "Format", Value::Byte(5));
    let [sky, room, torn] = ["Sky", "Room", "Torn"].map(|name| p.object(cube, name));
    for face in 0..6 {
        p.default_object_at(sky, "Faces", face, base);
        p.default_object_at(room, "Faces", face, base);
        if face != 2 {
            p.default_object_at(torn, "Faces", face, base);
        }
    }
    let lightmap = p.object(channel, "OtherUV");
    p.default_value(lightmap, "Material", Value::Object(base));
    p.default_value(lightmap, "SourceChannel", Value::Int(1));
    for (name, first, second) in [
        ("Fence", sky, base), ("Window", base, sky), ("Absent", torn, base), ("Backup", base, torn),
        ("Twice", sky, room), ("Fixed", sky, lightmap), ("BrokenGlass", torn, base),
    ] {
        let product = p.object(combiner, &format!("{name}Layers"));
        p.default_value(product, "Material1", Value::Object(first));
        p.default_value(product, "Material2", Value::Object(second));
        p.default_value(product, "CombineOperation", Value::Byte(ColorOperation::Multiply as u8));
        p.default_value(product, "AlphaOperation", Value::Byte(AlphaOperation::Multiply as u8));
        let mode = if matches!(name, "Window" | "BrokenGlass") { FrameBufferBlending::AlphaBlend } else { FrameBufferBlending::Overwrite };
        let tested = p.object(pass, name);
        p.default_value(tested, "Material", Value::Object(product));
        p.default_value(tested, "FrameBufferBlending", Value::Byte(mode.byte()));
        p.default_value(tested, "AlphaTest", Value::Bool(name != "BrokenGlass"));
        p.default_value(tested, "AlphaRef", Value::Byte(170));
        if name == "Fixed" {
            let relay = p.object(switch, "Relay");
            p.default_value(relay, "Material", Value::Object(tested));
        }
    }
    p
}

#[test]
fn a_tested_combiner_binds_its_inputs_before_selecting_the_cutoff() {
    use crate::world::scene::SectionView;
    use bevy::prelude::{AlphaMode, StandardMaterial};

    let system = tested_reflections().write_to_temp("render-tested-reflections/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Grilles.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let mut load = |name| cache.skin_images(game, &mut assets, &SkinMaterial::Path(format!("Grilles.{name}")));
    let cutoff = 170.5 / 255.0;
    for (name, mode, blend_test) in [("Fence", AlphaMode::Mask(cutoff), 0.0), ("Window", AlphaMode::Blend, cutoff), ("Fixed", AlphaMode::Mask(cutoff), 0.0)] {
        let view = SectionView::textured(Handle::default(), Some(load(name).expect(name)));
        let material = view.layers.lit(StandardMaterial { base_color_texture: view.texture.clone(), alpha_mode: view.alpha_mode, ..Default::default() });
        let staged = view.layers.diffuse_stages().expect(name);
        assert_eq!((material.alpha_mode, view.layers.params.blend_cutoff), (mode, blend_test), "{name}");
        assert!(material.base_color_texture.is_none() && staged.images.cube.is_some(), "{name}");
        assert_eq!(staged.images.textures.len(), 1);
        assert_eq!(staged.images.program.rgba(|_| [200; 4]), [157; 4]);
    }
    assert!(load("Backup").unwrap().stages.is_none());
    for missing in ["Absent", "Twice", "Relay", "BrokenGlass"] {
        assert!(load(missing).is_none(), "{missing} has no flat substitute");
    }
}

#[test]
fn separate_opacity_keeps_combined_colour_and_reflection_bindings_in_the_scene() {
    use crate::world::scene::SectionView;
    use bevy::prelude::{AlphaMode, StandardMaterial};

    let system = pool_package().write_to_temp("render-combined-shaders/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, id) = library.open(system.parent().unwrap(), "System/Pool.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let [pane, tube, mirror, clear, wall, pond, glass, fire] = ["Pane", "Tube", "Mirror", "Clear", "Wall", "Pond", "Glass", "Fire"]
        .map(|name| export_reference(game.export_by_path(&format!("Pool.{name}")).unwrap().1));
    for (surface, mode) in [(pane, 4.0), (tube, 4.0), (mirror, 2.0), (clear, 1.0), (wall, 2.0)] {
        let view = SectionView::textured(Handle::default(), cache.images(game, &mut assets, id, surface));
        let base = view.texture.clone();
        let material = view.layers.lit(StandardMaterial { base_color_texture: base.clone(), alpha_mode: view.alpha_mode, ..Default::default() });
        let expected = if surface == wall { AlphaMode::Opaque } else { AlphaMode::Premultiplied };
        assert_eq!((material.alpha_mode, material.base_color_texture), (expected, base));
        assert!(view.layers.stages.is_none());
        assert_eq!(view.layers.params.specular.x, mode);
        assert_eq!(view.glow.is_some(), surface == pane || surface == tube);
        assert_eq!(view.layers.params.detail.z, if surface == tube { 3.0 } else { 0.0 });
    }
    let (source, _) = game.material_source(id, fire).unwrap();
    let fallback = cache.source_images(game, &mut assets, TextureSource { stages: None, ..source }, None).unwrap();
    assert!(fallback.stages.is_none() && fallback.glow.is_none());
    for (surface, mode, count, stages) in [(pond, AlphaMode::Premultiplied, 2, 3), (glass, AlphaMode::Blend, 1, 3), (fire, AlphaMode::Premultiplied, 3, 4)] {
        let view = SectionView::textured(Handle::default(), cache.images(game, &mut assets, id, surface));
        let material = view.layers.lit(StandardMaterial { base_color_texture: view.texture.clone(), alpha_mode: view.alpha_mode, ..Default::default() });
        let ([_, reflection, _], textures, cube) = view.layers.images();
        assert_eq!(view.layers.stages.as_ref().unwrap().images.program.stages.len(), stages);
        assert_eq!(view.layers.params.detail.z, if surface == fire { 1.0 } else { 0.0 });
        assert_eq!((material.alpha_mode, material.base_color_texture), (mode, None));
        assert_eq!(textures.iter().flatten().count(), count);
        assert_eq!((view.glow.is_some(), reflection.is_some(), cube.is_some()), (surface != glass, surface == pond, surface == glass));
    }
}

fn reflection_coverage_package() -> PackageBuilder {
    use p2_assets::FrameBufferBlending;
    use p2_test_package::DefaultValue as Value;

    let mut p = PackageBuilder::new("Signs");
    let [texture, shader, pass, colour] = ["Texture", "Shader", "FinalBlend", "ColorModifier"].map(|class| p.class(class, None));
    for (class, field) in [(texture, "Format"), (shader, "OutputBlending"), (pass, "FrameBufferBlending"), (pass, "AlphaRef")] {
        p.property(class, field, PropertyType::Byte, 0);
    }
    for field in ["Diffuse", "Opacity", "Specular", "SpecularityMask"] {
        p.property(shader, field, PropertyType::Object, 0);
    }
    p.property(pass, "AlphaTest", PropertyType::Bool, 0);
    p.property(pass, "Material", PropertyType::Object, 0);
    p.property(colour, "Material", PropertyType::Object, 0);
    p.property(colour, "AlphaBlend", PropertyType::Bool, 0);
    p.property(texture, "UClampMode", PropertyType::Byte, 0);
    p.property(texture, "AnimNext", PropertyType::Object, 0);
    p.property(texture, "MaxFrameRate", PropertyType::Float, 0);
    let rgba = p.struct_type("Color");
    for field in ["B", "G", "R", "A"] {
        p.property(rgba, field, PropertyType::Byte, 0);
    }
    p.property(colour, "Color", PropertyType::Struct(rgba), 0);
    let [base, film, shine, edge, changing, next] = [
        ("Base", vec![255, 0]), ("Film", vec![0, 220, 0, 255]), ("Shine", vec![255]),
        ("Clamped", vec![0, 255]), ("First", vec![16, 192]), ("Next", vec![224, 8]),
    ].map(|(name, alphas)| {
        let pixels = alphas.iter().flat_map(|&alpha| [10, 20, 200, alpha]).collect();
        let image = p.texture(texture, name, vec![([alphas.len() as u32, 1], pixels)]);
        p.default_value(image, "Format", Value::Byte(5));
        image
    });
    p.default_value(edge, "UClampMode", Value::Byte(1));
    p.default_value(changing, "AnimNext", Value::Object(next));
    p.default_value(changing, "MaxFrameRate", Value::Float(10.0));
    let [solid, ..] = [
        ("Solid", film), ("Masked", film), ("Shared", film), ("Edge", edge), ("Blink", changing), ("Packed", next),
    ].map(|(name, mask)| {
        let layer = p.object(shader, name);
        for (field, input) in [("Diffuse", base), ("Specular", shine), ("SpecularityMask", mask)] {
            p.default_value(layer, field, Value::Object(input));
        }
        if name != "Solid" {
            p.default_value(layer, "OutputBlending", Value::Byte(1));
        }
        if name == "Shared" {
            p.default_value(layer, "Opacity", Value::Object(base));
        }
        layer
    });
    for (name, blend) in [("Fence", FrameBufferBlending::Overwrite), ("Glass", FrameBufferBlending::AlphaBlend)] {
        let tested = p.object(pass, name);
        p.default_value(tested, "Material", Value::Object(solid));
        p.default_value(tested, "FrameBufferBlending", Value::Byte(blend.byte()));
        p.default_value(tested, "AlphaTest", Value::Bool(true));
        p.default_value(tested, "AlphaRef", Value::Byte(80));
    }
    let tint = p.object(colour, "Tint");
    p.default_value(tint, "Material", Value::Object(solid));
    p.default_value(tint, "Color", Value::Color(TINT));
    p.default_value(tint, "AlphaBlend", Value::Bool(true));
    for field in ["SelfIllumination", "SelfIlluminationMask"] {
        p.property(shader, field, PropertyType::Object, 0);
    }
    let env = p.class("TexEnvMap", None);
    p.property(env, "Material", PropertyType::Object, 0);
    let mirror = p.object(env, "Mirror");
    p.default_value(mirror, "Material", Value::Object(shine));
    let badge = p.object(shader, "Badge");
    for (field, input) in [
        ("Diffuse", base), ("SelfIllumination", shine), ("SelfIlluminationMask", edge), ("Specular", mirror), ("SpecularityMask", next),
    ] {
        p.default_value(badge, field, Value::Object(input));
    }
    for blend in [FrameBufferBlending::Overwrite, FrameBufferBlending::AlphaBlend, FrameBufferBlending::AlphaModulate, FrameBufferBlending::Translucent] {
        let tile = p.object(pass, &format!("Badge{blend:?}"));
        p.default_value(tile, "Material", Value::Object(badge));
        p.default_value(tile, "FrameBufferBlending", Value::Byte(blend.byte()));
        p.default_value(tile, "AlphaTest", Value::Bool(true));
        p.default_value(tile, "AlphaRef", Value::Byte(80));
    }
    p
}

#[test]
fn a_final_blend_tests_the_reflection_mask_after_glow_without_requesting_a_second_pass() {
    use bevy::prelude::{AlphaMode, StandardMaterial};
    use p2_assets::FrameBufferBlending;
    use p2_bevy_assets::library::SpecularMode;
    use crate::world::scene::SectionView;

    let system = reflection_coverage_package().write_to_temp("render-glowing-cutout/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Signs.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let cutoff = 80.5 / 255.0;
    for (blend, mode, test) in [
        (FrameBufferBlending::Overwrite, AlphaMode::Mask(cutoff), 0.0),
        (FrameBufferBlending::AlphaBlend, AlphaMode::Blend, cutoff),
        (FrameBufferBlending::AlphaModulate, AlphaMode::Blend, cutoff),
        (FrameBufferBlending::Translucent, AlphaMode::Add, cutoff),
    ] {
        let path = SkinMaterial::Path(format!("Signs.Badge{blend:?}"));
        let images = cache.skin_images(game, &mut assets, &path).unwrap();
        let view = SectionView::textured(Handle::default(), Some(images));
        let material = view.layers.lit(StandardMaterial { alpha_mode: view.alpha_mode, ..Default::default() });
        assert_eq!((material.alpha_mode, view.layers.params.blend_cutoff), (mode, test), "{blend:?}");
        assert!(view.layers.flat_specular.is_some(), "{blend:?}");
        assert_eq!(view.layers.params.specular.x, f32::from(SpecularMode::BaseAlpha as u8), "{blend:?}");
        let alphas = [view.texture, view.glow].map(|texture| {
            let handle = texture.unwrap();
            let (_, image) = assets.images.iter().find(|(id, _)| id == &handle).unwrap();
            let data = image.data.as_ref().unwrap();
            [data[3], data[7]]
        });
        assert_eq!(alphas, [[224, 8], [0, 255]], "{blend:?}");
    }
}

#[test]
fn alpha_coverage_reads_the_native_reflection_mask_unless_the_shader_sets_opacity() {
    use crate::world::scene::{SectionView, linear_tint};
    use bevy::prelude::AlphaMode;
    use p2_bevy_assets::library::SpecularMode;

    let system = reflection_coverage_package().write_to_temp("render-reflection-coverage/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Signs.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let cutoff = 80.5 / 255.0;
    for (name, mode, blend_test) in [
        ("Masked", AlphaMode::Mask(0.5), 0.0), ("Fence", AlphaMode::Mask(cutoff), 0.0),
        ("Glass", AlphaMode::Blend, cutoff), ("Tint", AlphaMode::Blend, 0.0),
        ("Solid", AlphaMode::Opaque, 0.0), ("Shared", AlphaMode::Mask(0.5), 0.0),
    ] {
        let found = cache.skin_images(game, &mut assets, &SkinMaterial::Path(format!("Signs.{name}"))).expect(name);
        let view = SectionView::textured(Handle::default(), Some(found));
        assert_eq!((view.alpha_mode, view.layers.params.blend_cutoff), (mode, blend_test), "{name}");
        let texels = |image: &Handle<Image>| {
            let image = &assets.images.iter().find(|(handle, _)| handle == image).unwrap().1;
            image.data.as_ref().unwrap()[..image.width() as usize * 4].as_chunks::<4>().0.iter().map(|p| p[3]).collect::<Vec<_>>()
        };
        if matches!(name, "Solid" | "Shared") {
            assert!(view.layers.diffuse_stages().is_none());
            assert_eq!(view.layers.params.specular.x, f32::from(SpecularMode::GlowAlpha as u8));
            assert_eq!(texels(view.texture.as_ref().unwrap()), [255, 0]);
            assert_eq!(texels(view.glow.as_ref().unwrap()), [0, 220, 0, 255]);
            continue;
        }
        let staged = view.layers.diffuse_stages().expect(name);
        assert_eq!(staged.tint, linear_tint((name == "Tint").then_some(TINT)));
        assert_eq!(staged.images.textures.len(), 2);
        let values = [0, 1, 2, 3].map(|x| staged.images.program.rgba(|input| {
            let alpha = texels(&staged.images.textures[input.slot as usize - 1]);
            [200, 20, 10, alpha[x * alpha.len() / 4]]
        })[3]);
        assert_eq!(values, [0, 220, 0, 255], "{name}");
    }
}

#[test]
fn equal_dimensions_do_not_erase_the_reflection_masks_sampler_or_animation() {
    use bevy::ecs::system::RunSystemOnce;
    use bevy::image::{ImageAddressMode, ImageSampler};
    use bevy::prelude::{Time, World};
    use crate::effects::animated_images::{AnimatedImages, animate_images};
    use crate::world::frame_facts::FrameFacts;

    let system = reflection_coverage_package().write_to_temp("render-reflection-clock/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Signs.u").unwrap();
    let (mut meshes, mut images, mut poses) = (Assets::default(), Assets::default(), Assets::default());
    let mut pending = PendingAssets::new(&meshes, &images, &poses);
    let cache = MaterialCache::default();
    let [packed, edge, blink] = ["Packed", "Edge", "Blink"].map(|name| {
        cache.skin_images(game, &mut pending, &SkinMaterial::Path(format!("Signs.{name}"))).expect(name)
    });
    let mut clocks = AnimatedImages::default();
    pending.insert(&mut meshes, &mut images, &mut poses, &mut clocks);
    let alphas = |image: &Image| {
        let pixels = image.data.as_ref().unwrap();
        [pixels[3], pixels[7]]
    };
    assert!(packed.stages.is_none());
    assert_eq!(alphas(images.get(&packed.image).unwrap()), [224, 8]);
    let inputs = [&edge, &blink].map(|material| {
        let stages = material.stages.as_ref().unwrap();
        let [base, mask] = stages.textures.as_slice() else { panic!("expected two texture inputs") };
        assert_eq!(alphas(images.get(base).unwrap()), [255, 0]);
        (base.clone(), mask.clone())
    });
    let [(base, edge), (same, blink)] = inputs;
    assert_eq!(base, same);
    let address = |handle: &Handle<Image>| {
        let ImageSampler::Descriptor(sampler) = &images.get(handle).unwrap().sampler else { panic!("missing sampler") };
        sampler.address_mode_u
    };
    assert_eq!((address(&base), address(&edge)), (ImageAddressMode::Repeat, ImageAddressMode::ClampToEdge));
    assert_eq!(alphas(images.get(&blink).unwrap()), [16, 192]);
    let mut world = World::new();
    world.insert_resource(images);
    world.insert_resource(clocks);
    world.init_resource::<FrameFacts>();
    world.init_resource::<Time>();
    world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(0.11));
    world.run_system_once(animate_images).unwrap();
    let images = world.resource::<Assets<Image>>();
    assert_eq!(alphas(images.get(&blink).unwrap()), [224, 8]);
    assert_eq!(alphas(images.get(&base).unwrap()), [255, 0]);
}

#[test]
fn an_opaque_combined_colour_reflects_through_its_own_mask_without_changing_its_stages() {
    use crate::world::scene::SectionView;
    use crate::world::view::{SceneLights, section_standard};
    use bevy::color::Color;
    use bevy::material::AlphaMode;
    use bevy::math::Vec4;
    use p2_bevy_assets::library::SpecularMode;

    let system = pool_package().write_to_temp("render-opaque-combined-shaders/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Pool.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    for (combined, inputs) in [("Stained", 1), ("Mixed", 3)] {
        let mut drawn = |name: &str| SectionView::textured(Handle::default(), cache.skin_images(game, &mut assets, &SkinMaterial::Path(format!("Pool.{name}"))));
        let bare = drawn(combined);
        let bound = [("Sky", 0.0), ("Room", 1.0)].map(|(shine, world)| {
            let view = drawn(&format!("{combined}{shine}"));
            let staged = view.layers.stages.as_ref().unwrap();
            assert_eq!((staged.images.role, staged.images.glow_mask, staged.tint), (StageRole::Diffuse, false, [1.0; 4]));
            assert_eq!(view.layers.stages, bare.layers.stages);
            let params = &view.layers.params;
            assert_eq!(params.specular, Vec4::new(f32::from(SpecularMode::GlowAlpha as u8), world, 1.0, 0.0));
            assert_eq!((params.detail.z, params.flags, params.blend_cutoff, view.fullbright), (0.0, 0, 0.0, false));
            let ([detail, reflection, flat], textures, stage_cube) = view.layers.images();
            assert_eq!(textures.iter().flatten().count(), inputs);
            assert!(detail.is_none() && flat.is_none() && stage_cube.is_none());
            let material = view.layers.lit(section_standard(&view, SceneLights::Ignored));
            assert_eq!((material.alpha_mode, material.base_color, material.base_color_texture), (AlphaMode::Opaque, Color::linear_rgba(1.0, 1.0, 1.0, 1.0), None));
            [(material.emissive_texture, vec![0, 0, 0, 210]), (reflection, vec![115; 24])]
        });
        for (image, texels) in bound.into_iter().flatten() {
            let image = image.expect("a bound image");
            let (_, picture) = assets.images.iter().find(|(handle, _)| *handle == image).unwrap();
            assert_eq!(picture.data.as_ref(), Some(&texels));
        }
    }
}

#[test]
fn a_spinning_blade_turns_its_colour_and_leaves_its_opacity_and_reflection_mask_still() {
    use super::super::mesh_sections::static_section;
    use super::super::mesh_sections::tests::mesh_with;
    use crate::world::mesh_light::DynamicLit;
    use crate::world::shader_layers::PassState;
    use crate::world::view::{SceneLights, section_standard};
    use bevy::material::AlphaMode;
    use bevy::math::Vec4;
    use p2_bevy_assets::library::{SpecularCoords, SpecularMode};
    use p2_bevy_assets::static_mesh_to_meshes;
    use p2_test_package::DefaultValue as Value;

    const SIDE: u32 = 256;
    const PIVOT: f32 = 127.0;
    const TURNS_PER_SECOND: i32 = 6;
    const QUARTER: f64 = 1.0 / 24.0;
    const STEEL: [u8; 4] = [90, 90, 90, 60];
    const SHINE: [u8; 4] = [20, 20, 20, 210];

    let mut p = PackageBuilder::new("Saws");
    let [texture, cube, shader, modifier] = ["Texture", "Cubemap", "Shader", "TexModifier"].map(|class| p.class(class, None));
    let [rotator, env] = ["TexRotator", "TexEnvMap"].map(|class| p.class(class, Some(modifier)));
    let rotation = p.struct_type("Rotator");
    for angle in ["Pitch", "Yaw", "Roll"] {
        p.int_property(rotation, angle, 0);
    }
    let faces = p.property(cube, "Faces", PropertyType::Object, 0);
    p.array_dim(faces, 6);
    for field in ["Diffuse", "Opacity", "Specular", "SpecularityMask"] {
        p.property(shader, field, PropertyType::Object, 0);
    }
    for (class, field, kind) in [
        (texture, "Format", PropertyType::Byte), (shader, "TwoSided", PropertyType::Bool), (modifier, "Material", PropertyType::Object),
        (env, "EnvMapType", PropertyType::Byte), (rotator, "Rotation", PropertyType::Struct(rotation)), (rotator, "TexRotationType", PropertyType::Byte),
        (modifier, "TexCoordSource", PropertyType::Byte), (rotator, "UOffset", PropertyType::Float), (rotator, "VOffset", PropertyType::Float),
    ] {
        p.property(class, field, kind, 0);
    }
    p.default_value(modifier, "TexCoordSource", Value::Byte(13));
    p.default_value(env, "EnvMapType", Value::Byte(1));
    let [steel, shine, sky] = [("Steel", SIDE, STEEL), ("Shine", SIDE, SHINE), ("Cloud", 1, [140; 4])].map(|(name, side, texel)| {
        let picture = p.texture(texture, name, vec![([side; 2], texel.repeat((side * side) as usize))]);
        p.default_value(picture, "Format", Value::Byte(5));
        picture
    });
    let room = p.object(cube, "Room");
    for face in 0..6 {
        p.default_object_at(room, "Faces", face, sky);
    }
    let reflection = p.object(env, "Reflection");
    p.default_value(reflection, "Material", Value::Object(room));
    p.default_value(reflection, "TexCoordSource", Value::Byte(11));
    let spin = p.object(rotator, "Spin");
    for (field, value) in [
        ("Material", Value::Object(steel)), ("Rotation", Value::Rotator([0, TURNS_PER_SECOND * 65536, 0])), ("TexRotationType", Value::Byte(1)),
        ("UOffset", Value::Float(PIVOT)), ("VOffset", Value::Float(PIVOT)),
    ] {
        p.default_value(spin, field, value);
    }
    let blade = p.object(shader, "Blade");
    for (field, input) in [("Diffuse", spin), ("Opacity", steel), ("Specular", reflection), ("SpecularityMask", shine)] {
        p.default_value(blade, field, Value::Object(input));
    }
    p.default_value(blade, "TwoSided", Value::Bool(true));
    let system = p.write_to_temp("render-spinning-blade/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, id) = library.open(system.parent().unwrap(), "System/Saws.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());

    let found = MaterialCache::default().images(game, &mut assets, id, blade).unwrap();
    let source = mesh_with(1);
    let view = static_section(&mut static_mesh_to_meshes(&source).remove(0), &source, Some(found));
    let staged = view.layers.diffuse_stages().expect("the colour and the opacity need separate coordinates");
    let program = &staged.images.program;
    let slots: Vec<_> = program.stages.iter().filter_map(|stage| stage.texture.as_ref()).collect();
    let [opacity, color] = slots.as_slice() else { panic!("expected two inputs, found {slots:?}") };
    assert_eq!((opacity.slot, color.slot, staged.images.textures.len()), (1, 1, 1));
    for slot in [opacity, color] {
        assert_eq!((slot.size, slot.coords), ([SIDE as f32; 2], StageCoords::Inherited));
    }
    assert_eq!(program.rgba(|slot| if slot.uv.is_empty() { [1, 2, 3, 64] } else { [200, 100, 50, 250] }), [200, 100, 50, 64]);

    let still = (Vec4::X, Vec4::Y);
    let turned = (Vec4::new(0.0, -1.0, 2.0 * PIVOT / SIDE as f32, 0.0), Vec4::X);
    for (seconds, expected) in [(0.0, still), (QUARTER, turned)] {
        assert_eq!(staged.rows(opacity, seconds), still, "opacity at {seconds}");
        let (u, v) = staged.rows(color, seconds);
        assert!(u.abs_diff_eq(expected.0, 1e-5) && v.abs_diff_eq(expected.1, 1e-5), "colour at {seconds}: {u} {v}");
    }
    assert!(staged.outer_uv.is_empty() && view.layers.secondary_uv.is_empty());

    let base = view.layers.lit(section_standard(&view, SceneLights::Ignored));
    assert_eq!((base.alpha_mode, base.base_color_texture), (AlphaMode::Premultiplied, None));
    assert_eq!((base.double_sided, base.cull_mode), (true, None));
    let DynamicLit { layers, stage_0, stage_1, stage_cube, specular, flat_specular, pass, .. } = DynamicLit::new(&view.layers);
    assert_eq!(pass, PassState::default());
    assert_eq!((layers.stage_count, layers.detail.z, layers.blend_cutoff), (2, 0.0, 0.0));
    assert_eq!([layers.specular.x, layers.specular.y, layers.specular.w], [f32::from(SpecularMode::GlowAlpha as u8), 0.0, f32::from(SpecularCoords::Cube as u8)]);
    assert!(layers.stages[..2].iter().all(|stage| (stage.ops.z, stage.ops.w) == (1, 0)));
    assert!(stage_1.is_none() && stage_cube.is_none() && flat_specular.is_none());

    let picture = |image: Option<Handle<Image>>| {
        let image = image.expect("a bound image");
        let (_, picture) = assets.images.iter().find(|(handle, _)| *handle == image).unwrap();
        let size = picture.texture_descriptor.size;
        ([size.width, size.height, size.depth_or_array_layers], picture.data.as_ref().unwrap()[..4].to_vec())
    };
    assert_eq!(picture(stage_0), ([SIDE, SIDE, 1], STEEL.to_vec()));
    assert_eq!(picture(base.emissive_texture), ([SIDE, SIDE, 1], vec![0, 0, 0, SHINE[3]]));
    assert_eq!(picture(specular), ([1, 1, 6], vec![140; 4]));
}

#[test]
fn a_tinted_reflection_draws_its_imported_cube_in_camera_or_world_space() {
    use super::super::mesh_sections::static_section;
    use super::super::mesh_sections::tests::mesh_with;
    use crate::world::mesh_light::DynamicLit;
    use crate::world::scene::linear_tint;
    use crate::world::shader_layers::PassState;
    use crate::world::view::{SceneLights, section_standard};
    use bevy::color::Color;
    use bevy::material::AlphaMode;
    use p2_bevy_assets::static_mesh_to_meshes;
    use p2_test_package::DefaultValue as Value;

    const RED: [u8; 4] = [204, 0, 0, 255];
    const GLASS: [u8; 4] = [40, 90, 200, 128];
    const TEXEL: [u8; 4] = [10, 20, 30, 64];

    let mut skies = PackageBuilder::new("Skies");
    let [texture, cube, env] = ["Texture", "Cubemap", "TexEnvMap"].map(|class| skies.class(class, None));
    skies.property(texture, "Format", PropertyType::Byte, 0);
    skies.property(env, "Material", PropertyType::Object, 0);
    skies.property(env, "EnvMapType", PropertyType::Byte, 0);
    let faces = skies.property(cube, "Faces", PropertyType::Object, 0);
    skies.array_dim(faces, 6);
    let [sky, torn] = ["Sky", "Torn"].map(|name| skies.object(cube, name));
    for face in 0..6 {
        let picture = skies.texture(texture, &format!("Face{face}"), vec![([1, 1], vec![30, 20, face, 100 + face])]);
        skies.default_value(picture, "Format", Value::Byte(5));
        skies.default_object_at(sky, "Faces", face, picture);
        if face != 3 {
            skies.default_object_at(torn, "Faces", face, picture);
        }
    }
    for (name, input, kind) in [("Camera", sky, 1), ("World", sky, 0), ("Broken", torn, 1)] {
        let map = skies.object(env, name);
        skies.default_value(map, "Material", Value::Object(input));
        skies.default_value(map, "EnvMapType", Value::Byte(kind));
    }

    let mut rooms = PackageBuilder::new("Rooms");
    let rgba = rooms.struct_type("Color");
    for member in ["B", "G", "R", "A"] {
        rooms.property(rgba, member, PropertyType::Byte, 0);
    }
    let coat = rooms.class("ColorModifier", None);
    for (field, kind) in [("Color", PropertyType::Struct(rgba)), ("Material", PropertyType::Object), ("AlphaBlend", PropertyType::Bool), ("RenderTwoSided", PropertyType::Bool)] {
        rooms.property(coat, field, kind, 0);
    }
    for (name, class, input, color, alpha_blend, two_sided) in [
        ("Panel", "TexEnvMap", "Camera", RED, false, true), ("Pane", "TexEnvMap", "World", GLASS, true, false),
        ("Torn", "TexEnvMap", "Broken", RED, false, true), ("Bare", "Cubemap", "Sky", RED, false, true),
    ] {
        let input = rooms.import("Skies", ("Skies", class), input);
        let modifier = rooms.object(coat, name);
        for (field, value) in [("Material", Value::Object(input)), ("Color", Value::Color(color)), ("AlphaBlend", Value::Bool(alpha_blend)), ("RenderTwoSided", Value::Bool(two_sided))] {
            rooms.default_value(modifier, field, value);
        }
    }
    let folder = "render-tinted-reflection/System";
    skies.write_to_temp(folder).unwrap();
    let system = rooms.write_to_temp(folder).unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Rooms.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();

    for path in ["Rooms.Torn", "Skies.Broken", "Rooms.Bare", "Skies.Sky"] {
        assert!(cache.skin_at(game, &mut assets, &[Some(SkinMaterial::Path(path.into()))], 0).is_none(), "{path}");
    }
    let source = mesh_with(1);
    let mut cubes = Vec::new();
    for (name, input, color, alpha_blend, two_sided, code) in [("Panel", "Camera", RED, false, true, 2), ("Pane", "World", GLASS, true, false, 3)] {
        let live = TintedSkin { material: format!("Skies.{input}"), color, two_sided, alpha_blend };
        for skin in [SkinMaterial::Path(format!("Rooms.{name}")), SkinMaterial::Tinted(live)] {
            let found = cache.skin_at(game, &mut assets, &[Some(skin)], 0).expect("a reflection without a Combiner");
            let view = static_section(&mut static_mesh_to_meshes(&source).remove(0), &source, Some(found));
            let staged = view.layers.diffuse_stages().expect("a staged cube");
            assert_eq!(staged.images.program.rgba(|_| TEXEL), TEXEL);

            let base = view.layers.lit(section_standard(&view, SceneLights::Ignored));
            let [r, g, b, a] = linear_tint(Some(color));
            assert_eq!(base.base_color, Color::linear_rgba(r, g, b, a));
            assert!(base.base_color_texture.is_none() && base.emissive_texture.is_none());
            assert_eq!((base.alpha_mode, base.double_sided), (if alpha_blend { AlphaMode::Blend } else { AlphaMode::Opaque }, two_sided));

            let DynamicLit { layers, stage_0, stage_cube, specular, flat_specular, pass, .. } = DynamicLit::new(&view.layers);
            assert_eq!(pass, PassState { depth_write: alpha_blend.then_some(true), ..Default::default() });
            assert_eq!((layers.stage_count, layers.stages[0].ops.z, layers.stages[0].ops.w), (1, STAGE_CUBE, code));
            assert!(stage_0.is_none() && specular.is_none() && flat_specular.is_none());
            cubes.push(stage_cube.expect("a bound cube"));
        }
    }
    assert!(cubes.iter().all(|cube| *cube == cubes[0]));
    let (_, picture) = assets.images.iter().find(|(handle, _)| *handle == cubes[0]).unwrap();
    assert_eq!(picture.texture_descriptor.size.depth_or_array_layers, 6);
    let texels: Vec<u8> = (0..6).flat_map(|face| [face, 20, 30, 100 + face]).collect();
    assert_eq!(picture.data.as_ref(), Some(&texels));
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
fn a_switch_drawing_its_fallback_keeps_its_own_image_beside_any_stages() {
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
    let layers = found[5].stages.as_ref().unwrap();
    assert_eq!(layers.role, StageRole::Diffuse);
    assert!(!layers.textures.contains(&found[5].image));
    assert!(switch_stages(layers, &found[5].state));
    let mut changed = (**layers).clone();
    changed.vertex_opacity = true;
    assert!(!switch_stages(&changed, &found[5].state));
    changed.vertex_opacity = false;
    let slot = changed.program.stages.iter_mut().find_map(|stage| stage.texture.as_mut()).unwrap();
    slot.coords = StageCoords::Stream(2);
    assert!(!switch_stages(&changed, &found[5].state));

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

#[test]
fn projected_lights_turn_about_the_declared_centre_and_share_the_paused_material_clock() {
    use crate::effects::animated_images::{AnimatedImages, animate_images};
    use crate::world::frame_facts::FrameFacts;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::ecs::world::World;
    use bevy::time::Time;
    use p2_test_package::DefaultValue as Value;

    let mut p = PackageBuilder::new("Lights");
    let [texture, rotator, blend] = ["Texture", "TexRotator", "FinalBlend"].map(|class| p.class(class, None));
    let rotation = p.struct_type("Rotator");
    for angle in ["Pitch", "Yaw", "Roll"] {
        p.int_property(rotation, angle, 0);
    }
    for field in ["Format", "UClampMode", "VClampMode"] {
        p.property(texture, field, PropertyType::Byte, 0);
    }
    for field in ["USize", "VSize"] {
        p.int_property(texture, field, 0);
    }
    for field in ["UOffset", "VOffset"] {
        p.property(rotator, field, PropertyType::Float, 0);
    }
    for field in ["TexRotationType", "TexCoordSource"] {
        p.property(rotator, field, PropertyType::Byte, 0);
    }
    for class in [rotator, blend] {
        p.property(class, "Material", PropertyType::Object, 0);
    }
    p.property(rotator, "Rotation", PropertyType::Struct(rotation), 0);
    let lamp = p.texture(texture, "Lamp", vec![([4, 2], vec![90; 32])]);
    p.default_value(lamp, "Format", Value::Byte(5));
    p.default_value(lamp, "UClampMode", Value::Byte(1));
    p.default_int(lamp, "USize", 512);
    p.default_int(lamp, "VSize", 256);
    for (name, yaw, motion) in [("Forward", 16384, 1), ("Reverse", -16384, 1), ("Fixed", 16384, 0)] {
        let moving = p.object(rotator, "Turn");
        p.default_value(moving, "Material", Value::Object(lamp));
        p.default_value(moving, "TexCoordSource", Value::Byte(13));
        p.default_value(moving, "TexRotationType", Value::Byte(motion));
        p.default_value(moving, "Rotation", Value::Rotator([0, yaw, 0]));
        p.default_value(moving, "UOffset", Value::Float(256.0));
        p.default_value(moving, "VOffset", Value::Float(128.0));
        let coat = p.object(blend, name);
        p.default_value(coat, "Material", Value::Object(moving));
    }
    let system = p.write_to_temp("projector-turn/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Lights.u").unwrap();
    let mut world = World::new();
    world.init_resource::<FrameFacts>();
    world.init_resource::<Time>();
    world.init_resource::<Assets<Image>>();
    world.init_resource::<AnimatedImages>();
    let mut light = |world: &mut World, name: &str| {
        let mut images = world.remove_resource::<Assets<Image>>().unwrap();
        let mut animations = world.resource_mut::<AnimatedImages>();
        let found = projector_image(game, |picture| animations.add_picture(&mut images, picture), name).unwrap();
        assert_eq!(found.size, Vec2::new(512.0, 256.0));
        assert!(found.final_blend.is_some());
        assert_eq!(images.get(&found.image).unwrap().size(), UVec2::new(4, 2));
        world.insert_resource(images);
        found.uv.unwrap()
    };
    let step = |world: &mut World, paused| {
        world.resource_mut::<FrameFacts>().paused = paused;
        world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs(1));
        world.run_system_once(animate_images).unwrap();
    };
    let rows = |world: &World, handle: &Handle<Image>| {
        let image = world.resource::<Assets<Image>>().get(handle).unwrap();
        let data = image.data.as_ref().unwrap();
        assert_eq!((image.width(), image.height(), data.len()), (3, 1, 24));
        let values = data.as_chunks::<2>().0.iter().map(|&pair| half::f16::from_le_bytes(pair).to_f32()).collect::<Vec<_>>();
        assert_eq!(&values[8..], &[0.125, 0.0, 0.0, 0.0]);
        values[..8].iter().map(|v| (v * 1000.0).round() as i32).collect::<Vec<_>>()
    };
    let fixed = light(&mut world, "Lights.Fixed");
    let forward = light(&mut world, "Lights.Forward");
    let quarter = [0, -1000, 1000, 0, 1000, 0, 0, 0];
    assert_eq!(rows(&world, &forward), [1000, 0, 0, 0, 0, 1000, 0, 0]);
    assert_eq!(rows(&world, &fixed), quarter);
    step(&mut world, false);
    assert_eq!(rows(&world, &forward), quarter);
    let reverse = light(&mut world, "Lights.Reverse");
    step(&mut world, true);
    assert_eq!(rows(&world, &forward), quarter);
    assert_eq!(rows(&world, &reverse), [0, 1000, 0, 0, -1000, 0, 1000, 0]);
    step(&mut world, false);
    assert_eq!(rows(&world, &forward), [-1000, 0, 1000, 0, 0, -1000, 1000, 0]);
    assert_eq!(rows(&world, &reverse), rows(&world, &forward));
    assert_eq!(rows(&world, &fixed), quarter);
}

#[test]
fn sprites_and_projectors_draw_the_whole_unlit_picture_without_premultiplying() {
    use super::super::ActorTexture;
    use bevy::render::render_resource::TextureFormat;
    use p2_test_package::DefaultValue;

    let mut p = PackageBuilder::new("Banner");
    let [texture, shader, color, constant] = ["Texture", "Shader", "ColorModifier", "ConstantColor"].map(|class| p.class(class, None));
    let rgba = p.struct_type("Color");
    for member in ["B", "G", "R", "A"] {
        p.property(rgba, member, PropertyType::Byte, 0);
    }
    for class in [color, constant] {
        p.property(class, "Color", PropertyType::Struct(rgba), 0);
    }
    p.property(color, "Material", PropertyType::Object, 0);
    p.property(texture, "Format", PropertyType::Byte, 0);
    for field in ["Diffuse", "SelfIllumination", "SelfIlluminationMask", "Opacity"] {
        p.property(shader, field, PropertyType::Object, 0);
    }
    let [base, lamp, mask] = [
        ("Wall", [[30, 50, 90, 12]; 2]),
        ("Lamp", [[60, 170, 200, 17]; 2]),
        ("Mask", [[0; 4], [255; 4]]),
    ].map(|(name, pixels)| {
        let pic = p.texture(texture, name, vec![([2, 1], pixels.concat())]);
        p.default_value(pic, "Format", DefaultValue::Byte(5));
        pic
    });
    let bright = p.object(shader, "Light");
    for (field, input) in [("Diffuse", base), ("SelfIllumination", lamp), ("SelfIlluminationMask", mask)] {
        p.default_value(bright, field, DefaultValue::Object(input));
    }
    let dye = p.object(constant, "Dye");
    p.default_value(dye, "Color", DefaultValue::Color([242, 64, 30, 99]));
    let sign = p.object(shader, "Sign");
    p.default_value(sign, "Diffuse", DefaultValue::Object(dye));
    p.default_value(sign, "Opacity", DefaultValue::Object(mask));
    let tinted = p.object(color, "Tint");
    p.default_value(tinted, "Color", DefaultValue::Color([255, 0, 128, 128]));
    p.default_value(tinted, "Material", DefaultValue::Object(base));
    let system = p.write_to_temp("render-unlit-images/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Banner.u").unwrap();
    let mut images = Assets::<Image>::default();
    for (path, expected) in [
        ("Banner.Light", [[90, 50, 30, 0], [200, 170, 60, 255]]),
        ("Banner.Sign", [[242, 64, 30, 0], [242, 64, 30, 255]]),
        ("Banner.Tint", [[90, 0, 15, 6]; 2]),
        ("Banner.Wall", [[90, 50, 30, 12]; 2]),
    ] {
        let mut add = |picture: Picture| images.add(picture.into_first_frame());
        let sprite = ActorTexture::read(game, path, &mut add).unwrap();
        let projected = projector_image(game, &mut add, path).unwrap();
        assert_eq!(sprite.texels, 2.0);
        assert_eq!(projected.size, Vec2::new(2.0, 1.0));
        for handle in [sprite.image, projected.image] {
            let image = images.get(&handle).unwrap();
            let mut pixels = image.data.clone().unwrap();
            if image.texture_descriptor.format == TextureFormat::Bgra8UnormSrgb {
                for pixel in pixels.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
            }
            assert_eq!(pixels, expected.concat(), "{path}");
        }
    }
}

#[test]
fn sprites_and_projectors_take_the_declared_size_before_the_decoded_one() {
    use super::super::ActorTexture;
    use p2_assets::{Blending, Depth, FrameBufferBlending};
    use p2_particles::DrawStyle;
    use crate::effects::particle_material::SpriteSource;
    use p2_test_package::DefaultValue;

    const DECODED: [u32; 2] = [2, 4];
    const DECLARED: [u32; 2] = [64, 32];
    let mut p = PackageBuilder::new("Signs");
    let [texture, constant, shader, blend] = ["Texture", "ConstantColor", "Shader", "FinalBlend"].map(|class| p.class(class, None));
    for (class, property) in [(shader, "Diffuse"), (shader, "Opacity"), (blend, "Material")] {
        p.property(class, property, PropertyType::Object, 0);
    }
    for (class, property) in [(texture, "Format"), (blend, "FrameBufferBlending")] {
        p.property(class, property, PropertyType::Byte, 0);
    }
    for side in ["USize", "VSize"] {
        p.int_property(texture, side, 0);
    }
    let [sign, mask] = ["Sign", "Mask"].map(|name| {
        let picture = p.texture(texture, name, vec![(DECODED, vec![200; 32])]);
        p.default_value(picture, "Format", DefaultValue::Byte(5));
        picture
    });
    for (side, length) in ["USize", "VSize"].into_iter().zip(DECLARED) {
        p.default_int(sign, side, length as i32);
    }
    let lit = p.object(blend, "Lit");
    p.default_value(lit, "Material", DefaultValue::Object(sign));
    p.default_value(lit, "FrameBufferBlending", DefaultValue::Byte(FrameBufferBlending::Brighten.byte()));
    let dye = p.object(constant, "Dye");
    let fog = p.object(shader, "Fog");
    p.default_value(fog, "Diffuse", DefaultValue::Object(dye));
    p.default_value(fog, "Opacity", DefaultValue::Object(mask));
    let system = p.write_to_temp("render-single-image-size/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Signs.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());

    let brighten = FinalBlend { blending: FrameBufferBlending::Brighten, alpha_ref: None };
    for (path, size, source, last) in [
        ("Signs.Sign", DECLARED, SpriteSource::Texture(Some(Blending::Opaque)), None),
        ("Signs.Lit", DECLARED, SpriteSource::Material { style: DrawStyle::Brighten, alpha_ref: None, depth: Depth { test: false, write: false } }, Some(brighten)),
        ("Signs.Fog", DECODED, SpriteSource::Material { style: DrawStyle::AlphaBlend, alpha_ref: None, depth: Depth { test: true, write: false } }, None),
    ] {
        let sprite = ActorTexture::read(game, path, |picture| assets.add_picture(picture)).unwrap();
        assert_eq!((sprite.texels, sprite.source), (size[0] as f32, source), "{path}");
        let ProjectorImage { image: projected, size: texels, final_blend, uv } = projector_image(game, |picture| assets.add_picture(picture), path).unwrap();
        assert!(uv.is_none());
        assert_eq!((texels, final_blend), (UVec2::from_array(size).as_vec2(), last), "{path}");
        for image in [sprite.image, projected] {
            assert_eq!(assets.image_size(&image), Some(UVec2::from_array(DECODED)), "{path}");
        }
    }
}

#[test]
fn bsp_coordinates_divide_by_the_larger_of_both_combiner_inputs_on_each_axis() {
    use super::super::mesh_sections::tests::uvs;
    use super::super::{bsp_groups, bsp_models};
    use bevy::mesh::Mesh;
    use p2_assets::{Model, ModelPolygon};
    use p2_test_package::DefaultValue;

    const TEXELS: f32 = 16.0;
    const TALL: [u32; 2] = [2, 8];
    const WIDE: [u32; 2] = [8, 4];
    const SMALL: [u32; 2] = [2, 2];
    const MASK: [u32; 2] = [16, 16];
    let mut p = PackageBuilder::new("Floors");
    let [texture, constant, panner, combiner] = ["Texture", "ConstantColor", "TexPanner", "Combiner"].map(|class| p.class(class, None));
    for (class, property) in [(panner, "Material"), (combiner, "Material1"), (combiner, "Material2"), (combiner, "Mask")] {
        p.property(class, property, PropertyType::Object, 0);
    }
    for (class, property) in [(texture, "Format"), (panner, "TexCoordSource"), (combiner, "CombineOperation")] {
        p.property(class, property, PropertyType::Byte, 0);
    }
    let [tall, wide, small, mask] = [("Tall", TALL), ("Wide", WIDE), ("Small", SMALL), ("Holes", MASK)].map(|(name, size)| {
        let picture = p.texture(texture, name, vec![(size, vec![200; (size[0] * size[1] * 4) as usize])]);
        p.default_value(picture, "Format", DefaultValue::Byte(5));
        picture
    });
    for side in ["USize", "VSize"] {
        p.int_property(texture, side, 0);
    }
    let declared = p.texture(texture, "Declared", vec![(SMALL, vec![200; 16])]);
    p.default_value(declared, "Format", DefaultValue::Byte(5));
    p.default_int(declared, "USize", 32);
    p.default_int(declared, "VSize", 64);
    let dye = p.object(constant, "Dye");
    let sliding = p.object(panner, "Sliding");
    p.default_value(sliding, "Material", DefaultValue::Object(tall));
    p.default_value(sliding, "TexCoordSource", DefaultValue::Byte(13));
    let [dyed, moving, still, masked] = [("Dyed", [dye, wide, mask]), ("Moving", [sliding, wide, 0]), ("Still", [tall, wide, 0]), ("Masked", [wide, small, mask])].map(|(name, inputs)| {
        let sum = p.object(combiner, name);
        for (property, input) in ["Material1", "Material2", "Mask"].into_iter().zip(inputs) {
            p.default_value(sum, property, DefaultValue::Object(input));
        }
        p.default_value(sum, "CombineOperation", DefaultValue::Byte(p2_assets::ColorOperation::Add as u8));
        sum
    });
    let system = p.write_to_temp("render-bsp-material-size/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, id) = library.open(system.parent().unwrap(), "System/Floors.u").unwrap();
    let mut assets = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let (cache, model) = (MaterialCache::default(), Model::default());

    let cases = [
        ("plain", wide, WIDE, None),
        ("declared size", declared, [32, 64], None),
        ("larger mask", masked, WIDE, Some(vec![WIDE, MASK, SMALL])),
        ("constant input", dyed, WIDE, Some(vec![MASK, WIDE])),
        ("moving input", moving, [8, 8], Some(vec![TALL, WIDE])),
        ("still inputs", still, [8, 8], Some(vec![TALL, WIDE])),
    ];
    let (mut found, mut expected) = (Vec::new(), Vec::new());
    for (name, material, [width, height], stages) in cases {
        let corners = vec![[0.0, 0.0], [TEXELS, 0.0], [0.0, TEXELS]];
        let positions = corners.iter().map(|&[x, y]| [x, y, 0.0]).collect();
        let polygons = [ModelPolygon { node: 0, surface: 0, material, poly_flags: 0, normal: [0.0, 0.0, 1.0], positions, uvs: corners }];
        let parts = bsp_models(game, &mut assets, &cache, id, &model, &bsp_groups(&model, &polygons, None));
        let view = &parts.models[0].sections[0];
        let (_, mesh) = assets.meshes.iter().find(|(handle, _)| *handle == view.mesh).unwrap();
        let drawn = view.layers.stages.as_ref().map(|staged| {
            staged.images.program.stages.iter().filter_map(|stage| stage.texture.as_ref()).map(|slot| slot.size.map(|side| side as u32)).collect::<Vec<_>>()
        });
        found.push((name, drawn, uvs(mesh, Mesh::ATTRIBUTE_UV_0).unwrap()));
        expected.push((name, stages, vec![[0.0, 0.0], [TEXELS / width as f32, 0.0], [0.0, TEXELS / height as f32]]));
    }
    assert_eq!(found, expected);
}

fn spaced_faces(spacing: f32, faces: impl Iterator<Item = (i32, u32)>) -> p2_assets::Model {
    use p2_assets::{BspNode, BspSurface, Model, Vert};

    let mut model = Model { vectors: vec![[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], ..Model::default() };
    for (index, (material, poly_flags)) in faces.enumerate() {
        let (first, left) = (model.points.len(), index as f32 * spacing);
        model.points.extend([[left, 0.0, 0.0], [left + 16.0, 0.0, 0.0], [left, 16.0, 0.0]]);
        model.verts.extend((first..first + 3).map(|point| Vert { point, side: None }));
        model.surfaces.push(BspSurface { material, poly_flags, base: first, normal: 0, texture_u: 1, texture_v: 2, brush_poly: None, actor: 0, plane: [0.0, 0.0, 1.0, 0.0], light_map_scale: 32.0 });
        model.nodes.push(BspNode {
            plane: [0.0, 0.0, 1.0, 0.0],
            node_flags: 0,
            vert_pool: first,
            surface: index,
            back: None,
            front: None,
            coplanar: None,
            collision_bound: None,
            render_bound: None,
            zones: [0; 2],
            num_vertices: 3,
            leaves: [-1; 2],
            section: None,
            first_vertex: 0,
            light_map: None,
        });
    }
    model
}

fn walls() -> (Game, PackageId, [i32; 6]) {
    use p2_test_package::DefaultValue;

    let mut p = PackageBuilder::new("Walls");
    let rgba = p.struct_type("Color");
    for member in ["B", "G", "R", "A"] {
        p.property(rgba, member, PropertyType::Byte, 0);
    }
    let [texture, coat] = ["Texture", "ColorModifier"].map(|class| p.class(class, None));
    p.property(texture, "Format", PropertyType::Byte, 0);
    for flag in ["bMasked", "bAlphaTexture"] {
        p.property(texture, flag, PropertyType::Bool, 0);
    }
    p.property(coat, "Material", PropertyType::Object, 0);
    p.property(coat, "Color", PropertyType::Struct(rgba), 0);
    let [brick, fence, glass] = ["Brick", "Fence", "Glass"].map(|name| {
        let picture = p.texture(texture, name, vec![([1, 1], vec![200; 4])]);
        p.default_value(picture, "Format", DefaultValue::Byte(5));
        picture
    });
    p.default_value(fence, "bMasked", DefaultValue::Bool(true));
    p.default_value(glass, "bAlphaTexture", DefaultValue::Bool(true));
    let clear = p.object(coat, "Clear");
    p.default_value(clear, "Material", DefaultValue::Object(fence));
    p.default_value(clear, "Color", DefaultValue::Color([255, 255, 255, 0]));
    let switch = p.class("MaterialSwitch", None);
    p.property(switch, "Material", PropertyType::Object, 0);
    let [door, pane] = [("Door", brick), ("Pane", glass)].map(|(name, saved)| {
        let object = p.object(switch, name);
        p.default_value(object, "Material", DefaultValue::Object(saved));
        object
    });
    let system = p.write_to_temp("render-bsp-casters/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, id) = library.open(system.parent().unwrap(), "System/Walls.u").unwrap();
    (game.clone(), id, [brick, fence, glass, clear, door, pane])
}

#[test]
fn bsp_faces_cast_solid_shadows_where_the_resolved_material_is_opaque() {
    use super::super::{MaterialSwitches, bsp_groups, bsp_models, static_collision, switch_materials};
    use crate::effects::animated_images::AnimatedImages;
    use crate::lighting::lamps::atlas::world_triangles;
    use crate::world::level_collision::MaskedCaster;
    use crate::world::scene::SectionView;
    use crate::world::view::AnimatedMaterials;
    use bevy::ecs::prelude::{Commands, World};
    use bevy::ecs::world::CommandQueue;
    use bevy::math::Vec3;
    use bevy::prelude::AlphaMode;
    use p2_assets::poly_flags;

    const SPACING: f32 = 64.0;
    const HOLES: f32 = 127.5 / 255.0;
    const CUTOUT: AlphaMode = AlphaMode::Mask(HOLES);
    const KEEP_ALL: f32 = 0.0;
    const SKIP_ALL: f32 = 2.0;
    let (mut game, id, [brick, fence, glass, clear, door, pane]) = walls();
    let (mut meshes, mut images, mut poses) = (Assets::default(), Assets::default(), Assets::default());
    let mut assets = PendingAssets::new(&meshes, &images, &poses);
    let cache = MaterialCache::default();

    let faces = [
        ("opaque", brick, 0, Some(AlphaMode::Opaque), true),
        ("opaque flagged masked", brick, poly_flags::MASKED, Some(AlphaMode::Opaque), true),
        ("opaque flagged translucent", brick, poly_flags::TRANSLUCENT, Some(AlphaMode::Opaque), true),
        ("cutout", fence, 0, Some(CUTOUT), false),
        ("cutout portal", fence, poly_flags::PORTAL, Some(CUTOUT), false),
        ("cutout backdrop", fence, poly_flags::FAKE_BACKDROP, Some(CUTOUT), false),
        ("cutout invisible", fence, poly_flags::INVISIBLE, Some(CUTOUT), false),
        ("cutout hidden by its tint", clear, 0, Some(CUTOUT), false),
        ("blended", glass, 0, Some(AlphaMode::Blend), false),
        ("unresolved", 0, 0, None, true),
        ("unresolved flagged masked", 0, poly_flags::MASKED, None, false),
        ("unresolved flagged translucent", 0, poly_flags::TRANSLUCENT, None, false),
        ("invisible", brick, poly_flags::INVISIBLE, Some(AlphaMode::Opaque), false),
        ("portal", brick, poly_flags::PORTAL, Some(AlphaMode::Opaque), false),
        ("backdrop", brick, poly_flags::FAKE_BACKDROP, Some(AlphaMode::Opaque), false),
        ("switch on opaque", door, 0, Some(AlphaMode::Opaque), false),
        ("switch on blended", pane, 0, Some(AlphaMode::Blend), false),
        ("switched invisible", door, poly_flags::INVISIBLE, Some(AlphaMode::Opaque), false),
        ("switched portal", door, poly_flags::PORTAL, Some(AlphaMode::Opaque), false),
        ("switched backdrop", door, poly_flags::FAKE_BACKDROP, Some(AlphaMode::Opaque), false),
        ("switch in the sky", door, 0, Some(AlphaMode::Opaque), true),
    ];
    for (name, material, _, mode, _) in faces {
        let found = cache.images(&mut game, &mut assets, id, material);
        assert_eq!(found.map(|found| SectionView::textured(Handle::default(), Some(found)).alpha_mode), mode, "{name}");
    }

    let sky_zone = 9;
    let mut model = spaced_faces(SPACING, faces.iter().map(|&(_, material, flags, ..)| (material, flags)));
    for face in [0, faces.len() - 1] {
        model.nodes[face].zones[1] = sky_zone;
    }
    let polygons = model.polygons();
    let face_at = |left: f32| faces[(left / SPACING) as usize].0;
    let masks = |casters: &[MaskedCaster], animated: &AnimatedMaterials| {
        let mut found: Vec<_> = casters.iter().flat_map(|caster| {
            let cutoff = caster.cut.live(animated).cutoff;
            caster.triangles.iter().map(move |triangle| (triangle[0][0], if cutoff > 1.0 { SKIP_ALL } else { cutoff }))
        }).collect();
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|(left, cutoff)| (face_at(left), cutoff)).collect::<Vec<_>>()
    };
    let saved = AnimatedMaterials::default();
    let expected = [("cutout", HOLES), ("switch on opaque", KEEP_ALL), ("switch on blended", SKIP_ALL), ("switch in the sky", KEEP_ALL)];
    let ordinary = bsp_models(&mut game, &mut assets, &cache, id, &model, &bsp_groups(&model, &polygons, None));
    assert_eq!(masks(&ordinary.masked_casters, &saved), expected);
    let parts = bsp_models(&mut game, &mut assets, &cache, id, &model, &bsp_groups(&model, &polygons, Some(sky_zone)));
    assert_eq!(masks(&parts.masked_casters, &saved), expected[..3]);
    let fence_image = cache.images(&mut game, &mut assets, id, fence).unwrap().image;
    let caster = parts.masked_casters.iter().find(|caster| caster.cut.switch.is_none()).unwrap();
    assert_eq!((&caster.cut.image, AlphaMode::Mask(caster.cut.cutoff)), (&fence_image, CUTOUT));

    let collision = static_collision((model, parts.bsp_opaque), Vec::new(), Vec::new(), Vec::new(), Vec::new(), parts.masked_casters, Vec::new());
    let (triangles, sunlit) = world_triangles(&collision, Vec3::ZERO, Some(sky_zone), &Default::default());
    let mut solid: Vec<_> = triangles.iter().map(|triangle| face_at(triangle[0][0])).collect();
    assert_eq!(solid[sunlit..], ["opaque", "switch in the sky"]);
    let mut expected: Vec<_> = faces.iter().filter(|(.., solid)| *solid).map(|(name, ..)| *name).collect();
    solid.sort_unstable();
    expected.sort_unstable();
    assert_eq!(solid, expected);

    assets.insert(&mut meshes, &mut images, &mut poses, &mut AnimatedImages::default());
    let mut switches = MaterialSwitches::default();
    switches.extend(switched_images(&mut game, &cache));
    let mut world = World::new();
    world.init_resource::<AnimatedMaterials>();
    for (choices, [door, pane]) in [(["Glass", "Fence"], [SKIP_ALL, HOLES]), (["Fence", "Brick"], [HOLES, KEEP_ALL])] {
        let mut queue = CommandQueue::default();
        let changes = ["Door", "Pane"].into_iter().zip(choices).map(|(switch, choice)| (format!("Walls.{switch}"), Some(format!("Walls.{choice}")))).collect();
        switch_materials(&mut game, &mut switches, &mut images, &mut Commands::new(&mut queue, &world), changes);
        queue.apply(&mut world);
        let live = masks(&collision.lamp_masked, world.resource::<AnimatedMaterials>());
        assert_eq!(live, [("cutout", HOLES), ("switch on opaque", door), ("switch on blended", pane)], "{choices:?}");
    }
}
