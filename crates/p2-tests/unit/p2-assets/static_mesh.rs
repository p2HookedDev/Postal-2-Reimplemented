use super::*;

#[test]
fn invalid_mesh_corners_discard_whole_faces_without_changing_strip_parity() {
    let mesh = StaticMesh { positions: vec![[0.0; 3]; 3], indices: vec![8, 1, 0, 2, 1, 0, 2], ..StaticMesh::default() };
    let section = MeshSection {
        is_strip: false, first_index: 0, min_vertex_index: 0, max_vertex_index: 2, num_triangles: 3, num_primitives: 3,
    };
    assert_eq!(mesh.section_triangles(section).collect::<Vec<_>>(), [[2, 1, 0]]);
    let strip = MeshSection { is_strip: true, ..section };
    assert_eq!(mesh.section_triangles(strip).collect::<Vec<_>>(), [[0, 1, 2], [0, 2, 1]]);
    assert_eq!(mesh.section_triangles(MeshSection { first_index: 9, ..strip }).count(), 0);
}
