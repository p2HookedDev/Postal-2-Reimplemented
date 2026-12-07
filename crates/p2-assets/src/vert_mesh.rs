use p2_math::{Rotator, Vector};
use p2_package::{Export, Package, Reader};

use crate::Error;
use crate::mesh_animation::read_sequence;
use crate::read::{array, invalid, skip_array, skip_primitive, unsigned, vec3};

pub const VERT_MESH_CLASS: &str = "VertMesh";

const VERTEX_STREAM_STRIDE: usize = 40;
const BOX_STRIDE: usize = 25;
const SPHERE_STRIDE: usize = 16;

#[derive(Debug, Clone)]
pub struct VertMesh {
    pub materials: Vec<i32>,
    pub scale: Vector,
    pub origin: Vector,
    pub rot_origin: Rotator,
    pub frame_verts: usize,
    pub frames: usize,
    /// `frames * frame_verts` points, frame after frame, in mesh space before scale and origin.
    pub positions: Vec<[f32; 3]>,
    pub wedges: Vec<VertWedge>,
    pub faces: Vec<VertFace>,
    pub sequences: Vec<VertSequence>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VertWedge {
    pub vertex: u16,
    pub uv: [f32; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VertFace {
    pub wedges: [u16; 3],
    pub material: u16,
}

#[derive(Debug, Clone)]
pub struct VertSequence {
    pub name: usize,
    pub groups: Vec<usize>,
    pub start_frame: u32,
    pub num_frames: u32,
    pub rate: f32,
    pub notifies: Vec<(f32, i32)>,
}

impl VertMesh {
    pub fn frame(&self, index: usize) -> &[[f32; 3]] {
        let start = index.saturating_mul(self.frame_verts);
        self.positions.get(start..start.saturating_add(self.frame_verts)).unwrap_or(&[])
    }
}

/// Packed point: X in bits 0..10 and Y in bits 11..21 (11-bit signed), Z in bits 22..31 (10-bit signed).
fn unpack_vert(word: u32) -> [f32; 3] {
    let signed = word.cast_signed();
    [((signed << 21) >> 21) as f32, ((signed << 10) >> 21) as f32, (signed >> 22) as f32]
}

pub fn read_vert_mesh(pkg: &Package, file: &[u8], export: &Export) -> Result<VertMesh, Error> {
    let mut r = pkg.native_reader(file, export)?;
    read_body(&mut r, |r| read_vert_sequence(pkg, r))
}

fn read_body(r: &mut Reader, sequence: impl FnMut(&mut Reader) -> Result<VertSequence, Error>) -> Result<VertMesh, Error> {
    skip_primitive(r)?;

    let version_offset = r.pos();
    if r.i32()? < 2 {
        return Err(invalid("vertex mesh internal version below 2", version_offset));
    }
    let frame_verts_offset = r.pos();
    let frame_verts = unsigned(r, "vertex mesh frame vertex count")?;
    let positions = array(r, |r| Ok(unpack_vert(r.u32()?)))?;
    let materials = array(r, |r| Ok(r.compact()?))?;
    let scale = vec3(r)?.into();
    let origin = vec3(r)?.into();
    let rot_origin = Rotator::new(r.i32()?, r.i32()?, r.i32()?);
    skip_array(r, 2)?;
    let faces = array(r, |r| Ok(([r.u16()?, r.u16()?, r.u16()?], r.u16()?)))?;
    skip_array(r, 2)?;
    let wedges_offset = r.pos();
    let wedges = array(r, |r| Ok(VertWedge { vertex: r.u16()?, uv: [r.f32()?, r.f32()?] }))?;
    let mesh_materials_offset = r.pos();
    let mesh_materials = array(r, |r| {
        r.u32()?;
        Ok(r.i32()?)
    })?;
    r.bytes(24)?; // MeshScaleMax and five LOD tuning values (unverified)

    skip_array(r, VERTEX_STREAM_STRIDE)?;
    r.i32()?;
    skip_array(r, 4)?;
    skip_array(r, 4)?;
    let sequences = array(r, sequence)?;
    skip_array(r, 4)?;
    r.i32()?;
    r.i32()?;
    skip_array(r, BOX_STRIDE)?;
    skip_array(r, SPHERE_STRIDE)?;
    if !r.at_end() {
        return Err(invalid("vertex mesh end", r.pos()));
    }

    if frame_verts == 0 || !positions.len().is_multiple_of(frame_verts) {
        return Err(invalid("vertex mesh frame vertex count", frame_verts_offset));
    }
    let frames = positions.len() / frame_verts;
    if wedges.iter().any(|w| usize::from(w.vertex) >= frame_verts) {
        return Err(invalid("vertex mesh wedge point", wedges_offset));
    }
    let faces = faces
        .into_iter()
        .map(|(wedges, slot)| {
            let material = mesh_materials.get(usize::from(slot)).and_then(|&m| u16::try_from(m).ok());
            material.map(|material| VertFace { wedges, material }).ok_or_else(|| invalid("vertex mesh face material", mesh_materials_offset))
        })
        .collect::<Result<_, _>>()?;
    Ok(VertMesh { materials, scale, origin, rot_origin, frame_verts, frames, positions, wedges, faces, sequences })
}

fn read_vert_sequence(pkg: &Package, r: &mut Reader) -> Result<VertSequence, Error> {
    let offset = r.pos();
    let sequence = read_sequence(pkg, r)?;
    let (Ok(start_frame), Ok(num_frames)) = (u32::try_from(sequence.start_frame), u32::try_from(sequence.num_frames)) else {
        return Err(invalid("vertex mesh sequence frames", offset));
    };
    Ok(VertSequence {
        name: sequence.name,
        groups: sequence.groups,
        start_frame,
        num_frames,
        rate: sequence.rate,
        notifies: sequence.notifies.iter().map(|n| (n.time, n.object)).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unpacks_signed_fields() {
        let word = 0x7FFu32 | (0x400 << 11) | (0x1FF << 22);
        assert_eq!(unpack_vert(word), [-1.0, -1024.0, 511.0]);
        assert_eq!(unpack_vert(5 | (3 << 11) | (0x3FF << 22)), [5.0, 3.0, -1.0]);
    }

    #[test]
    fn reads_two_frames_and_resolves_face_materials() {
        let mut b = vec![0u8; 25 + 16];
        let int = |b: &mut Vec<u8>, v: i32| b.extend(v.to_le_bytes());
        int(&mut b, 2);
        int(&mut b, 2);
        b.push(4);
        for word in [1u32, 2 << 11, 3 << 22, 0x7FF] {
            b.extend(word.to_le_bytes());
        }
        b.extend([2, 0, 3]);
        for v in [1.0f32, 1.0, 1.0, 0.0, 0.0, 0.0] {
            b.extend(v.to_le_bytes());
        }
        b.extend([0u8; 12]);
        b.push(0);
        b.push(1);
        b.extend([0, 0, 1, 0, 1, 0, 0, 0]);
        b.push(0);
        b.push(2);
        for (vertex, u, v) in [(0u16, 0.25f32, 0.5f32), (1, 0.75, 1.0)] {
            b.extend(vertex.to_le_bytes());
            b.extend(u.to_le_bytes());
            b.extend(v.to_le_bytes());
        }
        b.push(1);
        int(&mut b, 0);
        int(&mut b, 1);
        b.extend([0u8; 24]);
        b.push(0);
        int(&mut b, 0);
        b.extend([0, 0, 0, 0]);
        int(&mut b, 2);
        int(&mut b, 2);
        b.extend([0, 0]);

        let mesh = read_body(&mut Reader::new(&b), |_| unreachable!()).unwrap();
        assert_eq!((mesh.frame_verts, mesh.frames), (2, 2));
        assert_eq!(mesh.frame(0), [[1.0, 0.0, 0.0], [0.0, 2.0, 0.0]]);
        assert_eq!(mesh.frame(1), [[0.0, 0.0, 3.0], [-1.0, 0.0, 0.0]]);
        assert!(mesh.frame(2).is_empty());
        assert_eq!(mesh.materials, [0, 3]);
        assert_eq!(mesh.faces, [VertFace { wedges: [0, 1, 1], material: 1 }]);
        assert_eq!(mesh.wedges[1], VertWedge { vertex: 1, uv: [0.75, 1.0] });
        assert!(read_body(&mut Reader::new(&b[..b.len() - 1]), |_| unreachable!()).is_err());
    }
}
