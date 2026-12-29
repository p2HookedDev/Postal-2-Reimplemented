use super::*;
use bevy::mesh::VertexAttributeValues;

#[test]
fn each_spark_is_one_line_from_its_newer_end() {
    let line = |x: f32, v: f32| SparkLine { from: [x, 1.0, 2.0].into(), to: [x - 5.0, 1.0, 2.0].into(), v, color: [255, 0, 0, 255] };
    let mut mesh = spark_mesh();
    assert_eq!(mesh.count_vertices(), 2);
    fill_sparks(&mut mesh, &[line(10.0, 0.0), line(5.0, 0.5)]);
    let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("no positions") };
    assert_eq!(positions[..2], [to_bevy([10.0, 1.0, 2.0]), to_bevy([5.0, 1.0, 2.0])]);
    let Some(VertexAttributeValues::Float32x2(uvs)) = mesh.attribute(Mesh::ATTRIBUTE_UV_0) else { panic!("no uvs") };
    assert_eq!(uvs, &[[0.0, 0.0], [1.0, 0.0], [0.0, 0.5], [1.0, 0.5]]);
    let indices: Vec<usize> = mesh.indices().expect("indices").iter().collect();
    assert_eq!(indices, [0, 1, 2, 3]);
    assert_eq!(mesh.primitive_topology(), PrimitiveTopology::LineList);
}
