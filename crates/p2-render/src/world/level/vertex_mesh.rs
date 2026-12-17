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
mod tests {
    use super::*;
    use p2_assets::{VertFace, VertWedge};

    fn quad_mesh() -> VertMesh {
        let square = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        let raised = square.map(|[x, y, _]| [x, y, 2.0]);
        let wedge = |vertex, uv| VertWedge { vertex, uv };
        VertMesh {
            materials: vec![7, 8],
            scale: Vector::new(1.0, 1.0, 1.0),
            origin: Vector::ZERO,
            rot_origin: Rotator::default(),
            frame_verts: 4,
            frames: 2,
            positions: square.into_iter().chain(raised).collect(),
            wedges: vec![wedge(0, [0.0, 0.0]), wedge(1, [1.0, 0.0]), wedge(2, [1.0, 1.0]), wedge(3, [0.0, 1.0]), wedge(2, [0.5, 0.5])],
            faces: vec![VertFace { wedges: [0, 1, 2], material: 1 }, VertFace { wedges: [0, 4, 3], material: 0 }, VertFace { wedges: [0, 1, 9], material: 0 }],
            sequences: Vec::new(),
        }
    }

    #[test]
    fn each_material_is_one_part_and_a_seam_wedge_draws_its_own_vertex() {
        let parts = vertex_parts(&quad_mesh());
        assert_eq!(parts.iter().map(|part| part.material).collect::<Vec<_>>(), [0, 1]);
        assert_eq!((parts[0].points.as_slice(), parts[0].indices.as_slice()), ([0, 2, 3].as_slice(), [0, 1, 2].as_slice()));
        assert_eq!(parts[0].uvs[1], [0.5, 0.5]);
        assert_eq!((parts[1].points.as_slice(), parts[1].indices.as_slice()), ([0, 1, 2].as_slice(), [0, 1, 2].as_slice()));
    }

    #[test]
    fn a_frame_mix_steps_through_its_sequence_and_wraps_inside_it() {
        assert_eq!(FrameMix::in_sequence(10, 4, 0.0), FrameMix { from: 10, to: 11, t: 0.0 });
        assert_eq!(FrameMix::in_sequence(10, 4, 0.375), FrameMix { from: 11, to: 12, t: 0.5 });
        assert_eq!(FrameMix::in_sequence(10, 4, 0.875), FrameMix { from: 13, to: 10, t: 0.5 });
        assert_eq!(FrameMix::in_sequence(10, 4, 1.0), FrameMix { from: 10, to: 11, t: 0.0 });
        assert_eq!(FrameMix::in_sequence(10, 4, -0.5), FrameMix { from: 10, to: 11, t: 0.0 });
        assert_eq!(FrameMix::in_sequence(5, 0, 0.5), FrameMix { from: 5, to: 5, t: 0.0 });
    }

    #[test]
    fn points_blend_between_two_frames_and_a_missing_frame_draws_the_first() {
        let mesh = quad_mesh();
        let halfway = frame_points(&mesh, FrameMix { from: 0, to: 1, t: 0.5 });
        assert_eq!(halfway[2], Vec3::from(to_bevy([1.0f32, 1.0, 1.0])));
        assert_eq!(frame_points(&mesh, FrameMix { from: 0, to: 5, t: 0.5 }), frame_points(&mesh, FrameMix::FIRST));
    }

    #[test]
    fn a_flat_mesh_has_one_unit_normal_at_every_shared_point() {
        let mesh = quad_mesh();
        let normals = point_normals(&mesh, &frame_points(&mesh, FrameMix::FIRST));
        let up = normals[0];
        assert!((up.length() - 1.0).abs() < 1e-5 && up.abs().abs_diff_eq(Vec3::from(to_bevy([0.0f32, 0.0, 1.0])), 1e-5));
        assert!(normals.iter().all(|normal| normal.abs_diff_eq(up, 1e-5)));
    }

    #[test]
    fn a_frame_change_rewrites_positions_from_the_shared_points() {
        let mesh = quad_mesh();
        let part = &vertex_parts(&mesh)[1];
        let raised = part.pick(&frame_points(&mesh, FrameMix { from: 1, to: 1, t: 0.0 }));
        assert_eq!(raised, [[0.0f32, 0.0, 2.0], [1.0, 0.0, 2.0], [1.0, 1.0, 2.0]].map(to_bevy));
    }
}
