use super::*;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

fn session_of(package: &PackageBuilder, folder: &str, file: &str) -> (Session, PackageId) {
    let system = package.write_to_temp(&format!("{folder}/System")).unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let root = system.parent().unwrap();
    let mut session = Session::new(root.to_path_buf());
    session.library = Library::new(None);
    session.map_system = Some(Library::system_of(root, file));
    let (_, id) = session.library.open(root, file).unwrap();
    (session, id)
}

#[test]
fn the_cover_holds_until_the_scene_starts_then_fades() {
    let mut cover = BootCover::default();
    assert_eq!(cover.opacity(0.1, false), 1.0);
    assert_eq!(cover.opacity(0.1, true), 1.0);
    assert!((cover.opacity(COVER_FADE / 2.0, true) - 0.5).abs() < 1e-5);
    assert_eq!(cover.opacity(COVER_FADE, false), 0.0);
}

#[test]
fn a_scene_that_never_starts_still_fades_after_the_hold() {
    let mut cover = BootCover::default();
    assert_eq!(cover.opacity(COVER_HOLD / 2.0, false), 1.0);
    assert_eq!(cover.opacity(COVER_HOLD / 2.0, false), 1.0);
    assert_eq!(cover.opacity(COVER_FADE, false), 0.0);
}

#[test]
fn tiles_divide_by_the_declared_material_size_and_font_sheets_by_their_texels() {
    const DECODED: [u32; 2] = [2, 4];
    const DECLARED: [u32; 2] = [64, 32];
    let mut p = PackageBuilder::new("Labels");
    let [texture, blend] = ["Texture", "FinalBlend"].map(|class| p.class(class, None));
    p.property(blend, "Material", PropertyType::Object, 0);
    p.property(texture, "Format", PropertyType::Byte, 0);
    for side in ["USize", "VSize"] {
        p.int_property(texture, side, 0);
    }
    let [icon, half, _] = ["Icon", "Half", "Bare"].map(|name| {
        let picture = p.texture(texture, name, vec![(DECODED, vec![200; 32])]);
        p.default_value(picture, "Format", DefaultValue::Byte(5));
        picture
    });
    for (side, length) in ["USize", "VSize"].into_iter().zip(DECLARED) {
        p.default_int(icon, side, length as i32);
    }
    p.default_int(half, "USize", DECLARED[0] as i32);
    let lit = p.object(blend, "Lit");
    p.default_value(lit, "Material", DefaultValue::Object(icon));
    let (mut session, id) = session_of(&p, "host-hud-tile-size", "System/Labels.u");
    let game = open_game(&mut session.library, session.map_system.as_deref()).unwrap();
    let mut images = Assets::<Image>::default();

    let sheet = read_ui_image(game, id, icon, |image| images.add(image)).unwrap();
    assert_eq!(sheet.texels, egui::vec2(2.0, 4.0));

    let cases = [("Labels.Icon", DECLARED), ("Labels.Lit", DECLARED), ("Labels.Half", DECODED), ("Labels.Bare", DECODED)];
    let wanted = HudWanted { fonts: Vec::new(), materials: cases.map(|(path, _)| path.to_owned()).to_vec() };
    let preloaded = wanted.read(game, |image| images.add(image));
    assert_eq!(preloaded.textures.len(), cases.len());
    for assets in [preloaded, HudAssets::default()] {
        let mut hud = Hud { hud_assets: assets, first_reads_left: std::time::Duration::MAX, ..Hud::default() };
        for (path, [width, height]) in cases {
            let tile = LibraryReads { session: &mut session, hud: &mut hud }.texture(path, &mut images).unwrap().unwrap();
            assert_eq!(tile.texels, egui::vec2(width as f32, height as f32), "{path}");
            assert_eq!(images.get(&tile.image).unwrap().size(), UVec2::from_array(DECODED), "{path}");
        }
        assert!(hud.hud_assets.textures.is_empty());
    }
}

#[test]
fn only_a_texture_takes_a_canvas_style_and_its_views_leave_the_preloaded_tile() {
    use p2_assets::FrameBufferBlending;
    use std::time::Duration;

    const ICON: &str = "Badges.Icon";
    const WATER: &str = "Badges.Water";
    const LIT: &str = "Badges.Lit";
    const SKY: &str = "Badges.Sky";
    let mut p = PackageBuilder::new("Badges");
    let texture = p.class("Texture", None);
    let [wet, cube] = ["WetTexture", "Cubemap"].map(|class| p.class(class, Some(texture)));
    let blend = p.class("FinalBlend", None);
    for (class, field, kind) in [
        (texture, "Format", PropertyType::Byte), (wet, "SourceTexture", PropertyType::Object),
        (blend, "Material", PropertyType::Object), (blend, "FrameBufferBlending", PropertyType::Byte),
    ] {
        p.property(class, field, kind, 0);
    }
    let icon = p.texture(texture, "Icon", vec![([4, 1], [0, 127, 128, 255].map(|a| [120, 60, 30, a]).concat())]);
    p.default_value(icon, "Format", DefaultValue::Byte(5));
    let water = p.object(wet, "Water");
    p.default_value(water, "SourceTexture", DefaultValue::Object(icon));
    let lit = p.object(blend, "Lit");
    p.default_value(lit, "Material", DefaultValue::Object(icon));
    p.default_value(lit, "FrameBufferBlending", DefaultValue::Byte(FrameBufferBlending::AlphaModulate.byte()));
    p.texture(cube, "Sky", vec![([4, 4], Vec::new())]);

    let (mut session, _) = session_of(&p, "host-hud-tile-style", "System/Badges.u");
    let mut images = Assets::<Image>::default();
    let cases = [(ICON, None), (WATER, None), (LIT, Some(FrameBufferBlending::AlphaModulate))];
    let wanted = HudWanted { fonts: Vec::new(), materials: cases.map(|(path, _)| path.to_owned()).to_vec() };
    let game = open_game(&mut session.library, session.map_system.as_deref()).unwrap();
    let preloaded = wanted.read(game, |image| images.add(image));
    for assets in [preloaded, HudAssets::default()] {
        let ahead = assets.textures.len();
        let mut hud = Hud { hud_assets: assets, ..Hud::default() };
        let mut reads = LibraryReads { session: &mut session, hud: &mut hud };
        assert!(reads.styled_texture(ICON, TileStyle::Masked, &mut images).is_none(), "no time left to read");

        reads.hud.first_reads_left = Duration::MAX;
        for path in [ICON, WATER] {
            for (style, texels) in [
                (TileStyle::Masked, [[0; 4], [0; 4], [30, 60, 120, 255], [30, 60, 120, 255]]),
                (TileStyle::Translucent, [[30, 60, 120, 0]; 4]),
            ] {
                let image = reads.styled_texture(path, style, &mut images).unwrap().unwrap();
                assert_eq!(images.get(&image).unwrap().data.as_deref(), Some(texels.as_flattened()), "{path} {style:?}");
            }
        }
        for path in [LIT, SKY, "Badges.Missing"] {
            assert_eq!(reads.styled_texture(path, TileStyle::Masked, &mut images), Some(None), "{path}");
        }
        assert!(reads.hud.first_reads_left < Duration::MAX);
        assert_eq!(reads.hud.hud_assets.textures.len(), ahead);
        for (path, pass) in cases {
            assert_eq!(reads.texture(path, &mut images).unwrap().unwrap().pass, pass, "{path}");
        }
    }
}
