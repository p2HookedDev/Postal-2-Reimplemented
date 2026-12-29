use super::*;
use bevy_egui::egui;

#[test]
fn axes_of_a_quarter_turn() {
    let [forward, right, up] = p2_math::Rotator::new(0, -16384, 0).axes().map(<[f32; 3]>::from);
    let near = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-5);
    assert!(near(forward, [0.0, -1.0, 0.0]) && near(right, [1.0, 0.0, 0.0]) && near(up, [0.0, 0.0, 1.0]));
}

#[test]
fn entry_progress_bar() {
    let Some(root) = std::env::var_os("P2_GAME_DIR").map(std::path::PathBuf::from) else { return };
    let mut library = p2_bevy_assets::library::Library::new(p2_host::game_dir::user_data());
    let entry = std::path::Path::new("Maps").join("Entry.fuk").display().to_string();
    let (game, id) = library.open(&root, &entry).unwrap();
    let (bar, _) = read_progress_bar(game, id).expect("no progress bar");
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1024.0, 768.0));
    let texture = egui::TextureId::User(0);
    let (empty, full) = (bar.mesh(rect, 0.0, texture), bar.mesh(rect, 0.5, texture));
    let xs: Vec<f32> = empty.vertices.iter().map(|v| v.pos.x).collect();
    let ys: Vec<f32> = empty.vertices.iter().map(|v| v.pos.y).collect();
    eprintln!("bar x {xs:?} y {ys:?} uv {:?} -> {:?}", empty.vertices[0].uv, full.vertices[0].uv);
    assert!(xs.iter().all(|&x| (256.0..768.0).contains(&x)), "x {xs:?}");
    assert!(ys.iter().all(|&y| y > 300.0 && y < 768.0), "y {ys:?}");
    assert_ne!(empty.vertices[0].uv, full.vertices[0].uv, "the panner does not move");
}
