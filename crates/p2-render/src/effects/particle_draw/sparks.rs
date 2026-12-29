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
#[path = "../../../../p2-tests/unit/p2-render/effects/particle_draw/sparks.rs"]
mod tests;
