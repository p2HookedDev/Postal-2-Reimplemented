use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use p2_bevy_assets::to_bevy;
use p2_math::Vector;
use p2_particles::SparkLine;

pub(crate) fn spark_mesh() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::LineList, RenderAssetUsages::default());
    fill_sparks(&mut mesh, &[]);
    mesh
}

pub(crate) fn fill_sparks(mesh: &mut Mesh, sparks: &[SparkLine]) {
    // One line of no length, since the renderer warns about meshes without vertices.
    let nothing = [SparkLine { from: Vector::ZERO, to: Vector::ZERO, v: 0.0, color: [0; 4] }];
    let sparks = if sparks.is_empty() { &nothing[..] } else { sparks };
    let positions: Vec<[f32; 3]> = sparks.iter().flat_map(|line| [to_bevy(line.from), to_bevy(line.to)]).collect();
    let uvs: Vec<[f32; 2]> = sparks.iter().flat_map(|line| [[0.0, line.v], [1.0, line.v]]).collect();
    let colors: Vec<[f32; 4]> = sparks.iter().flat_map(|line| [line.color.map(|c| f32::from(c) / 255.0); 2]).collect();
    let vertices = positions.len() as u32;
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; vertices as usize]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, uvs.clone());
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    mesh.insert_indices(Indices::U32((0..vertices).collect()));
}

#[cfg(test)]
mod tests {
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
}
