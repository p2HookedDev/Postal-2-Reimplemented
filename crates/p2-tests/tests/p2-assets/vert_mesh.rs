use std::path::PathBuf;

use p2_assets::read_vert_mesh;
use p2_package::Package;

fn game_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("P2_GAME_DIR").map(PathBuf::from);
    if dir.is_none() {
        eprintln!("P2_GAME_DIR unset, skipping");
    }
    dir
}

#[test]
fn flag_anim_reads_its_frames_and_sequences() {
    let Some(dir) = game_dir() else { return };
    let data = std::fs::read(dir.join("System").join("MoreGame.u")).unwrap();
    let pkg = Package::parse(&data).unwrap();
    let export = pkg.exports.iter().find(|e| pkg.name(e.object_name) == "FlagAnim" && pkg.object_name(e.class_index) == Some("VertMesh")).unwrap();
    let mesh = read_vert_mesh(&pkg, &data, export).unwrap();
    assert_eq!((mesh.frames, mesh.frame_verts), (41, 146));
    assert_eq!(mesh.positions.len(), 41 * 146);
    assert_eq!(mesh.frame(40).len(), 146);
    let names: Vec<&str> = mesh.sequences.iter().map(|s| pkg.name(s.name)).collect();
    assert_eq!(names, ["All", "FlagAnim"]);
    assert!(mesh.sequences.iter().all(|s| s.start_frame == 0 && s.num_frames == 41 && s.rate == 30.0));
    assert_eq!(mesh.faces.len(), 200);
    assert!(mesh.faces.iter().all(|f| usize::from(f.material) < mesh.materials.len() && mesh.materials[usize::from(f.material)] != 0));
    assert!(mesh.wedges.iter().all(|w| w.uv.iter().all(|c| (0.0..=1.0).contains(c))));
}
