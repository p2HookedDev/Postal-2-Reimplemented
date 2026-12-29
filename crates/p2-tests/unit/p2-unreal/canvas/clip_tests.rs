use super::{Align, CanvasFont, CanvasItem, Wrapped, clip_tile, inset_hud_items};

#[test]
fn only_a_tile_across_the_narrowed_canvas_fills_the_window() {
    let tile = |position: [f32; 2], size: [f32; 2], uv: [f32; 4]| CanvasItem::Tile { material: "t".into(), position, size, uv, color: [255; 4], style: 1 };
    let text = |position: [f32; 2]| CanvasItem::Text { text: "a".to_owned(), position, scale: [1.0; 2], space: 0.0, color: [255; 4], font: None, clip: Some([position[0] - 5.0, 0.0, position[0] + 95.0, 50.0]), underlined: Vec::new() };
    let mut items = vec![tile([0.0, 0.0], [100.0, 50.0], [0.0, 0.0, 200.0, 100.0]), tile([0.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), tile([80.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), text([5.0, 5.0])];
    inset_hud_items(&mut items, 10.0, 100.0);
    assert_eq!(items, vec![tile([0.0, 0.0], [120.0, 50.0], [-20.0, 0.0, 240.0, 100.0]), tile([10.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), tile([90.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), text([15.0, 5.0])]);
}

#[test]
fn clipped_tiles_are_cut_to_the_clip_box() {
    assert_eq!(clip_tile([90.0, 0.0], [20.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 5.0]), Some(([90.0, 0.0], [10.0, 5.0], [0.0, 0.0, 32.0, 16.0])));
    assert_eq!(clip_tile([-5.0, 0.0], [20.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 100.0]), Some(([0.0, 0.0], [15.0, 10.0], [16.0, 0.0, 48.0, 32.0])));
    assert_eq!(clip_tile([120.0, 0.0], [20.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 100.0]), Some(([120.0, 0.0], [-20.0, 10.0], [0.0, 0.0, -64.0, 32.0])));
    assert_eq!(clip_tile([0.0, 0.0], [0.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 100.0]), None);
}

fn font(space: [f32; 2]) -> CanvasFont {
    CanvasFont { font: None, scale: [1.0; 2], space }
}

#[test]
fn clipped_text_keeps_the_glyphs_overlapping_the_box() {
    let font = font([0.0; 2]);
    assert_eq!(font.clip_text("abc", [-5, 0], [20.0, 100.0], false), ("abc".to_owned(), Some(-5), Vec::new()));
    assert_eq!(font.clip_text("abc", [-10, 0], [20.0, 100.0], false), ("bc".to_owned(), Some(-2), Vec::new()));
    assert_eq!(font.clip_text("abc", [0, 0], [4.0, 100.0], false), ("a".to_owned(), Some(0), Vec::new()));
    assert_eq!(font.clip_text("abc", [0, 101], [20.0, 100.0], false), (String::new(), None, Vec::new()));
}

#[test]
fn a_hot_key_ampersand_underlines_the_next_character() {
    let font = font([0.0; 2]);
    let clip = [100.0; 2];
    assert_eq!(font.clip_text("&Exit", [0, 0], clip, true), ("Exit".to_owned(), Some(0), vec![0]));
    assert_eq!(font.clip_text("&Exit", [0, 0], clip, false), ("&Exit".to_owned(), Some(0), Vec::new()));
    assert_eq!(font.clip_text("a&&b", [0, 0], clip, true), ("a&b".to_owned(), Some(0), vec![2]));
    assert_eq!(font.clip_text("ab&", [0, 0], clip, true), ("ab".to_owned(), Some(0), Vec::new()));
}

#[test]
fn a_clipped_code_past_the_font_draws_its_underscore_and_an_empty_glyph_only_spaces() {
    use p2_assets::{Font, FontCharacter};
    let glyph = |u_size| FontCharacter { start_u: 0, start_v: 0, u_size, v_size: 10, texture: 0 };
    let mut characters = vec![glyph(5); 128];
    characters[usize::from(b'b')] = glyph(0);
    let font = Font { characters, textures: Vec::new(), kerning: 0, remap: Vec::new(), is_remapped: false };
    let font = CanvasFont { font: Some(("F".into(), std::sync::Arc::new(font))), scale: [1.0; 2], space: [1.0, 0.0] };
    assert_eq!(font.clip_text("a\u{100}", [0, 0], [100.0; 2], false), ("a_".to_owned(), Some(0), Vec::new()));
    assert_eq!(font.clip_text("bc", [0, 0], [100.0; 2], false), ("c".to_owned(), Some(1), Vec::new()));
    assert_eq!(font.clip_text("ab&c", [0, 0], [100.0; 2], true), ("abc".to_owned(), Some(0), vec![2]));
    assert_eq!(font.clip_text("abc", [0, 0], [3.0, 100.0], false), ("a".to_owned(), Some(0), Vec::new()));
}

#[test]
fn a_world_line_is_projected_and_cut_at_the_near_plane() {
    let size = [200.0, 100.0];
    let line = |a: [f32; 3], b: [f32; 3]| super::project_line([a.into(), b.into()], [0.0; 3].into(), [0; 3].into(), 90.0, size);
    let Some((from, to)) = line([100.0, 0.0, 0.0], [100.0, 100.0, 50.0]) else { panic!() };
    assert!(from.iter().zip([100.0, 50.0]).all(|(a, b): (&f32, f32)| (a - b).abs() < 1e-3), "{from:?}");
    assert!(to.iter().zip([200.0, 0.0]).all(|(a, b): (&f32, f32)| (a - b).abs() < 1e-3), "{to:?}");
    assert_eq!(line([-10.0, 0.0, 0.0], [1.0, 0.0, 0.0]), None);
    let Some((behind, _)) = line([-100.0, 0.0, 0.0], [100.0, 10.0, 0.0]) else { panic!() };
    assert!(behind[0] > to[0], "a point behind the eye is cut to the near plane, far right of the screen");
}

#[test]
fn text_size_spaces_every_glyph_but_the_last_and_skips_colour_codes() {
    let font = font([2.0, 0.0]);
    assert_eq!(font.clipped_len("abc"), [28, 16]);
    assert_eq!(font.clipped_len("\u{1b}xyzab"), [18, 16]);
}

#[test]
fn wrapped_text_breaks_at_words_and_stops_at_a_newline() {
    let font = font([0.0; 2]);
    let lines = |wrapped: &Wrapped| wrapped.lines.iter().map(|line| (line.text.clone(), line.x, line.y)).collect::<Vec<_>>();
    let Some(one) = font.wrapped_print("aa bb", [0.0; 2], [40.0, 100.0], Align::Left) else { panic!() };
    assert_eq!((lines(&one), one.size, one.cur), (vec![("aa bb".to_owned(), 0, 0.0)], [40, 16], [0.0, 16.0]));
    let Some(two) = font.wrapped_print("aa bb", [0.0; 2], [30.0, 100.0], Align::Left) else { panic!() };
    assert_eq!((lines(&two), two.size, two.cur), (vec![("aa".to_owned(), 0, 0.0), ("bb".to_owned(), 0, 16.0)], [16, 32], [0.0, 32.0]));
    let Some(newline) = font.wrapped_print("a\nb", [0.0; 2], [40.0, 100.0], Align::Left) else { panic!() };
    assert_eq!(lines(&newline), vec![("a".to_owned(), 0, 0.0)]);
    let Some(centered) = font.wrapped_print("aa", [0.0; 2], [40.0, 100.0], Align::Center) else { panic!() };
    assert_eq!(lines(&centered), vec![("aa".to_owned(), 12, 0.0)]);
    assert!(font.wrapped_print("aa", [0.0; 2], [-1.0, 100.0], Align::Left).is_none());
}

#[test]
fn a_hud_line_goes_to_the_world_only_for_an_owner_with_a_viewport() {
    use p2_test_package::{PackageBuilder, PropertyType};
    use crate::{Value, Vm, classes};
    let mut package = PackageBuilder::new("Fixture");
    let hud = package.class("HUD", None);
    package.property(hud, "PlayerOwner", PropertyType::Object, 0);
    let controller = package.class("PlayerController", None);
    let player = package.class("Player", None);
    let viewport = package.class("Viewport", Some(player));
    package.class("ModViewport", Some(viewport));
    package.property(controller, "Player", PropertyType::Object, 0);
    let dir = package.write_to_temp("hud-world-line").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [hud, controller, host, remote, viewport] = ["HUD", "PlayerController", "Player", "Player", "ModViewport"].map(|name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    });
    vm.store.set(hud, classes::HUD::PlayerOwner, Value::Object(Some(controller)));
    let color = Value::Struct(vec![Value::Byte(30), Value::Byte(20), Value::Byte(10), Value::Byte(40)]);
    let mut args = [Value::Vector([1.0, 2.0, 3.0].into()), Value::Vector([4.0, 5.0, 6.0].into()), color];
    vm.host.client.viewport = Some(host);
    for player in [None, Some(remote), Some(controller), Some(host), Some(viewport)] {
        vm.store.set(controller, classes::PlayerController::Player, Value::Object(player));
        assert_eq!(vm.call_native("Draw3DLine", Some(hud), &mut args).unwrap(), None);
        if player == Some(host) || player == Some(viewport) {
            assert_eq!(vm.media.canvas.items.pop(), Some(CanvasItem::WorldLine { from: [1.0, 2.0, 3.0].into(), to: [4.0, 5.0, 6.0].into(), color: [10, 20, 30, 40] }));
        }
        assert!(vm.media.canvas.items.is_empty());
    }
}
