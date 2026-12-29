use std::collections::BTreeMap;
use std::sync::Arc;

use bevy::asset::{Handle, RenderAssetUsages};
use bevy::math::Vec3;
use bevy::mesh::{Indices, Mesh, PrimitiveTopology};
use p2_assets::VertMesh;
use p2_bevy_assets::to_bevy;
use p2_math::{Rotator, Vector};
use rustc_hash::FxHashMap;

use crate::world::scene::{MaterialImages, SectionView};

pub struct VertexPart {
    pub(crate) material: u16,
    points: Vec<u16>,
    uvs: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

impl VertexPart {
    pub fn pick(&self, per_point: &[Vec3]) -> Vec<[f32; 3]> {
        self.points.iter().map(|&point| per_point.get(usize::from(point)).copied().unwrap_or_default().to_array()).collect()
    }

    fn mesh(&self, points: &[Vec3], normals: &[Vec3]) -> Mesh {
        Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.pick(points))
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.pick(normals))
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs.clone())
            .with_inserted_indices(Indices::U32(self.indices.clone()))
    }
}

fn vertex_parts(mesh: &VertMesh) -> Vec<VertexPart> {
    let mut parts: BTreeMap<u16, (VertexPart, FxHashMap<u16, u32>)> = BTreeMap::new();
    for face in mesh.faces.iter().filter(|face| face.wedges.iter().all(|&w| usize::from(w) < mesh.wedges.len())) {
        let (part, drawn) = parts
            .entry(face.material)
            .or_insert_with(|| (VertexPart { material: face.material, points: Vec::new(), uvs: Vec::new(), indices: Vec::new() }, FxHashMap::default()));
        for w in face.wedges {
            let next = part.points.len() as u32;
            let index = *drawn.entry(w).or_insert_with(|| {
                let wedge = mesh.wedges[usize::from(w)];
                part.points.push(wedge.vertex);
                part.uvs.push(wedge.uv);
                next
            });
            part.indices.push(index);
        }
    }
    parts.into_values().map(|(part, _)| part).collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameMix {
    pub from: usize,
    pub to: usize,
    pub t: f32,
}

impl FrameMix {
    pub const FIRST: Self = Self { from: 0, to: 0, t: 0.0 };

    pub(crate) fn in_sequence(start: u32, frames: u32, fraction: f32) -> Self {
        let frames = frames.max(1);
        let time = fraction.max(0.0) * frames as f32;
        let whole = time.floor();
        let at = whole as u32;
        let t = if frames == 1 { 0.0 } else { time - whole };
        Self { from: (start + at % frames) as usize, to: (start + (at + 1) % frames) as usize, t }
    }
}

pub fn frame_points(mesh: &VertMesh, mix: FrameMix) -> Vec<Vec3> {
    let (from, to) = (mesh.frame(mix.from), mesh.frame(mix.to));
    let (from, to) = if from.len() == mesh.frame_verts && to.len() == mesh.frame_verts { (from, to) } else { (mesh.frame(0), mesh.frame(0)) };
    from.iter().zip(to).map(|(&a, &b)| Vec3::from(to_bevy(a)).lerp(Vec3::from(to_bevy(b)), mix.t)).collect()
}

pub fn point_normals(mesh: &VertMesh, points: &[Vec3]) -> Vec<Vec3> {
    let mut normals = vec![Vec3::ZERO; points.len()];
    for face in &mesh.faces {
        let corner = |w: u16| mesh.wedges.get(usize::from(w)).map(|wedge| usize::from(wedge.vertex)).filter(|&point| point < points.len());
        let [Some(a), Some(b), Some(c)] = face.wedges.map(corner) else { continue };
        let normal = (points[b] - points[a]).cross(points[c] - points[a]);
        for point in [a, b, c] {
            normals[point] += normal;
        }
    }
    normals.into_iter().map(|normal| normal.normalize_or(Vec3::Y)).collect()
}

pub struct VertexSequence {
    pub name: String,
    pub start: u32,
    pub frames: u32,
}

pub struct VertexModel {
    pub mesh: Arc<VertMesh>,
    pub parts: Arc<[VertexPart]>,
    sequences: Vec<VertexSequence>,
    sections: Vec<(Mesh, Option<MaterialImages>)>,
}

impl VertexModel {
    pub fn new(mesh: VertMesh, sequences: Vec<VertexSequence>, mut material: impl FnMut(usize) -> Option<MaterialImages>) -> Self {
        let parts = vertex_parts(&mesh);
        let points = frame_points(&mesh, FrameMix::FIRST);
        let normals = point_normals(&mesh, &points);
        let sections = parts.iter().map(|part| (part.mesh(&points, &normals), material(usize::from(part.material)))).collect();
        Self { mesh: Arc::new(mesh), parts: parts.into(), sequences, sections }
    }

    pub fn instance(&self, mut add_mesh: impl FnMut(Mesh) -> Handle<Mesh>) -> (Vec<SectionView>, Vec<Handle<Mesh>>) {
        self.sections
            .iter()
            .map(|(mesh, found)| {
                let handle = add_mesh(mesh.clone());
                (SectionView { no_scene_lights: true, ..SectionView::textured(handle.clone(), found.clone()) }, handle)
            })
            .unzip()
    }

    pub fn frame_mix(&self, sequence: &str, fraction: f32) -> FrameMix {
        self.sequence(sequence).map_or(FrameMix::FIRST, |s| FrameMix::in_sequence(s.start, s.frames, fraction))
    }

    pub fn sequence(&self, name: &str) -> Option<&VertexSequence> {
        self.sequences.iter().find(|s| s.name == name)
    }

    pub fn mesh_frame(&self) -> (Vector, Vector, Rotator) {
        (self.mesh.scale, self.mesh.origin, self.mesh.rot_origin)
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/level/vertex_mesh.rs"]
mod tests;
