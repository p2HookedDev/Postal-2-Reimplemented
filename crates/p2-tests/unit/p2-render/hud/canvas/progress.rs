use super::*;

#[test]
fn bar_scales_with_the_height() {
    let corners = vec![[-100.0, -60.0, 200.0], [100.0, -60.0, 200.0], [100.0, -80.0, 200.0], [-100.0, -80.0, 200.0]];
    let bar = ProgressBar { corners, uvs: vec![[0.0, 0.0]; 4], uv: Vec::new(), size: [1.0, 1.0] };
    let ys = |width: f32| {
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(width, 600.0));
        bar.mesh(rect, 0.0, egui::TextureId::User(0)).vertices.iter().map(|v| v.pos.y).collect::<Vec<f32>>()
    };
    assert_eq!(ys(800.0), ys(2400.0));
    assert!(ys(2400.0).iter().all(|&y| y > 300.0 && y < 600.0), "{:?}", ys(2400.0));
}
