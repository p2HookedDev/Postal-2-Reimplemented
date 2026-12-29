use bevy::asset::RenderAssetUsages;
use bevy::math::Vec3;
use bevy::mesh::{Indices, Mesh, MeshVertexAttribute, PrimitiveTopology, VertexAttributeValues};
use bevy::transform::components::Transform;
use p2_assets::{ModelPolygon, StaticMesh, fan_triangles};
use crate::coords::to_bevy;

pub fn static_mesh_to_meshes(mesh: &StaticMesh) -> Vec<Mesh> {
    let positions: Vec<_> = mesh.positions.iter().copied().map(to_bevy).collect();
    let normals: Vec<_> = mesh.normals.iter().copied().map(to_bevy).collect();
    mesh.sections
        .iter()
        .map(|s| {
            let mut indices = Vec::with_capacity(usize::from(s.num_primitives) * 3);
            indices.extend(mesh.section_triangles(*s).flatten());

            let mut out = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
            out.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions.clone());
            out.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals.clone());
            if let Some(uvs) = mesh.uv_stream(0) {
                out.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.to_vec());
            }
            out.insert_indices(Indices::U16(indices));
            out
        })
        .collect()
}

/// The engine flips the cull mode for a mirroring transform; Bevy culls by winding alone, so we reverse it.
pub fn mirrors(transform: &Transform) -> bool {
    transform.scale.x * transform.scale.y * transform.scale.z < 0.0
}

const UV_SETS: [MeshVertexAttribute; 2] = [Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_UV_1];

#[derive(Default)]
pub struct MeshBatch {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    uvs: [Vec<[f32; 2]>; 2],
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
    remap: Vec<u32>,
}

impl MeshBatch {
    pub fn push(&mut self, mesh: &Mesh, transform: &Transform, colors: Option<&[[f32; 4]]>) {
        let attribute = |id| match mesh.attribute(id) {
            Some(VertexAttributeValues::Float32x3(values)) => values.as_slice(),
            _ => &[],
        };
        let (positions, normals) = (attribute(Mesh::ATTRIBUTE_POSITION), attribute(Mesh::ATTRIBUTE_NORMAL));
        let uvs = UV_SETS.map(|set| match mesh.attribute(set) {
            Some(VertexAttributeValues::Float32x2(values)) => Some(values.as_slice()),
            _ => None,
        });
        let Some(indices) = mesh.indices() else { return };
        let matrix = transform.to_matrix();
        let first = self.indices.len();
        let remap = &mut self.remap;
        remap.clear();
        remap.resize(positions.len(), u32::MAX);
        for index in indices.iter() {
            let Some(&position) = positions.get(index) else { continue };
            if remap[index] == u32::MAX {
                remap[index] = self.positions.len() as u32;
                self.positions.push(matrix.transform_point3(Vec3::from(position)).to_array());
                let normal = Vec3::from(normals.get(index).copied().unwrap_or([0.0, 1.0, 0.0]));
                self.normals.push((transform.rotation * (normal / transform.scale)).normalize_or(normal).to_array());
                for (batched, uvs) in self.uvs.iter_mut().zip(uvs) {
                    if let Some(uvs) = uvs {
                        batched.push(uvs.get(index).copied().unwrap_or_default());
                    }
                }
                if let Some(colors) = colors {
                    self.colors.push(colors.get(index).copied().unwrap_or([1.0; 4]));
                }
            }
            self.indices.push(remap[index]);
        }
        if mirrors(transform) {
            self.indices[first..].as_chunks_mut::<3>().0.iter_mut().for_each(|triangle| triangle.swap(1, 2));
        }
    }

    pub fn len(&self) -> usize {
        self.positions.len()
    }

    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }

    pub fn into_mesh(self) -> Mesh {
        let mut out = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
        out.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions);
        out.insert_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals);
        for (set, uvs) in UV_SETS.into_iter().zip(self.uvs) {
            if !uvs.is_empty() {
                out.insert_attribute(set, uvs);
            }
        }
        if !self.colors.is_empty() {
            out.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.colors);
        }
        out.insert_indices(Indices::U32(self.indices));
        out
    }
}

pub fn model_polygons_to_mesh<'a, T>(
    polygons: impl IntoIterator<Item = (&'a ModelPolygon, Option<&'a [[f32; 2]]>, T)>,
    texel_scale: [f32; 2],
    color: impl Fn(&T, [f32; 3]) -> [f32; 4],
) -> Mesh {
    let (mut positions, mut normals, mut uvs, mut colors, mut indices) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut light_map_uvs = Some(Vec::new());
    for (polygon, light_map, tag) in polygons {
        let first = positions.len() as u32;
        let normal = to_bevy(polygon.normal);
        for (&position, &[u, v]) in polygon.positions.iter().zip(&polygon.uvs) {
            let position = to_bevy(position);
            positions.push(position);
            colors.push(color(&tag, position));
            normals.push(normal);
            uvs.push([u * texel_scale[0], v * texel_scale[1]]);
        }
        match (light_map, &mut light_map_uvs) {
            (Some(light_map), Some(all)) if light_map.len() == polygon.positions.len() => all.extend_from_slice(light_map),
            _ => light_map_uvs = None,
        }
        indices.extend(fan_triangles(polygon.positions.len()).flat_map(|[a, b, c]| [a, c, b]).map(|i| first + i as u32));
    }
    let mut out = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    out.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    out.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    out.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    out.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
    if let Some(light_map_uvs) = light_map_uvs.filter(|uvs| !uvs.is_empty()) {
        out.insert_attribute(Mesh::ATTRIBUTE_UV_1, light_map_uvs);
    }
    out.insert_indices(Indices::U32(indices));
    out
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-bevy-assets/mesh.rs"]
mod tests;
