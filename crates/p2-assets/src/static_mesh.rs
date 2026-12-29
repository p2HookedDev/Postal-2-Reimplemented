use std::sync::{Arc, LazyLock};

use p2_package::{Export, Package, Reader};
use p2_script::{FieldLayout, StoredValue, StructLayout, Type, read_properties};

use crate::Error;
use crate::read::{array, count, invalid, skip_array, skip_box, skip_lazy_array, skip_primitive, vec3};
use crate::terrain::member;

const MATERIAL: &str = "Material";
const MATERIALS: &str = "Materials";
const USE_SIMPLE_LINE_COLLISION: &str = "UseSimpleLineCollision";
const USE_SIMPLE_BOX_COLLISION: &str = "UseSimpleBoxCollision";
const USE_SIMPLE_KARMA_COLLISION: &str = "UseSimpleKarmaCollision";
const USE_VERTEX_COLOR: &str = "UseVertexColor";

static STATIC_MESH_LAYOUT: LazyLock<StructLayout> = LazyLock::new(|| {
    let field = |name: &str, ty| FieldLayout { name: Arc::from(name), array_dim: 1, flags: 0, ty };
    let material = StructLayout::new("StaticMeshMaterial".to_owned(), vec![field(MATERIAL, Type::Object), field("EnableCollision", Type::Bool)], 0, None);
    let properties = vec![
        field(USE_SIMPLE_LINE_COLLISION, Type::Bool),
        field(USE_SIMPLE_BOX_COLLISION, Type::Bool),
        field(USE_SIMPLE_KARMA_COLLISION, Type::Bool),
        field(USE_VERTEX_COLOR, Type::Bool),
        field(MATERIALS, Type::Array(Box::new(Type::Struct(Arc::new(material))))),
    ];
    StructLayout::new("StaticMesh".to_owned(), properties, 0, None)
});

#[derive(Debug, Clone, Default)]
#[expect(clippy::struct_excessive_bools, reason = "mirrors the mesh's saved collision flags")]
pub struct StaticMesh {
    pub sections: Vec<MeshSection>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub colors: Vec<[u8; 4]>,
    pub alphas: Vec<[u8; 4]>,
    pub use_vertex_color: bool,
    pub uvs: Vec<Vec<[f32; 2]>>,
    pub indices: Vec<u16>,
    pub collision_model: i32,
    pub collision_triangles: Vec<[u32; 3]>,
    pub collision_materials: Vec<u32>,
    pub collision_nodes: usize,
    pub use_simple_box_collision: bool,
    pub use_simple_line_collision: bool,
    pub use_simple_karma_collision: bool,
    pub physics_props: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct MeshSection {
    pub is_strip: bool,
    pub first_index: u16,
    pub min_vertex_index: u16,
    pub max_vertex_index: u16,
    pub num_triangles: u16,
    pub num_primitives: u16,
}

impl StaticMesh {
    pub fn section_triangles(&self, section: MeshSection) -> impl Iterator<Item = [u16; 3]> + '_ {
        let indices = self.indices.get(usize::from(section.first_index)..).unwrap_or_default();
        let step = if section.is_strip { 1 } else { 3 };
        indices.windows(3).step_by(step).take(usize::from(section.num_primitives)).enumerate().filter_map(move |(i, face)| {
            let mut corners = [face[0], face[1], face[2]];
            if section.is_strip && i % 2 == 1 {
                corners.swap(0, 1);
            }
            corners.iter().all(|&index| usize::from(index) < self.positions.len()).then_some(corners)
        })
    }
}

pub fn read_static_mesh(pkg: &Package, file: &[u8], export: &Export) -> Result<StaticMesh, Error> {
    let mut r = pkg.export_reader(file, export)?;
    let properties = read_properties(pkg, &mut r, &STATIC_MESH_LAYOUT)?;
    let r = &mut r;
    let flag = |name: &str, default: bool| match member(&properties, name) {
        Some(&StoredValue::Bool(value)) => value,
        _ => default,
    };
    let use_vertex_color = flag(USE_VERTEX_COLOR, false);
    let use_simple_box_collision = flag(USE_SIMPLE_BOX_COLLISION, true);
    let use_simple_line_collision = flag(USE_SIMPLE_LINE_COLLISION, false);
    let use_simple_karma_collision = flag(USE_SIMPLE_KARMA_COLLISION, true);

    skip_primitive(r)?;

    let sections = array(r, read_mesh_section)?;
    skip_box(r)?;

    let (mut positions, mut normals) = (Vec::new(), Vec::new());
    array(r, |r| {
        positions.push(vec3(r)?);
        normals.push(vec3(r)?);
        Ok(())
    })?;
    r.i32()?;
    let colors = array(r, |r| Ok(r.array::<4>()?))?;
    r.i32()?;
    let alphas = array(r, |r| Ok(r.array::<4>()?))?;
    r.i32()?;
    let uvs = array(r, |r| {
        let uvs = array(r, |r| Ok([r.f32()?, r.f32()?]))?;
        r.bytes(8)?;
        Ok(uvs)
    })?;
    let indices = array(r, |r| Ok(r.u16()?))?;
    r.i32()?;
    skip_array(r, 2)?;
    r.i32()?;

    let collision_model = r.compact()?;
    let (collision_triangles, collision_materials) = array(r, |r| {
        r.bytes(64)?;
        let vertices = [count(r)?, count(r)?, count(r)?].map(|i| i as u32);
        Ok((vertices, count(r)? as u32))
    })?
    .into_iter()
    .unzip();
    let collision_nodes = array(r, |r| {
        (0..4).try_for_each(|_| r.compact().map(drop))?;
        skip_box(r)
    })?
    .len();
    skip_lazy_array(r)?;
    r.i32()?;
    let physics_props = r.compact()?;

    if !r.at_end() {
        return Err(invalid("static mesh end", r.pos()));
    }
    Ok(StaticMesh {
        sections,
        positions,
        normals,
        colors,
        alphas,
        use_vertex_color,
        uvs,
        indices,
        collision_model,
        collision_triangles,
        collision_materials,
        collision_nodes,
        use_simple_box_collision,
        use_simple_line_collision,
        use_simple_karma_collision,
        physics_props,
    })
}

impl StaticMesh {
    pub fn vertex_alpha(&self, index: usize) -> u8 {
        let stream = if self.use_vertex_color { &self.colors } else { &self.alphas };
        stream.get(index).map_or(255, |color| color[3])
    }
}

pub fn read_static_mesh_materials(pkg: &Package, file: &[u8], export: &Export) -> Result<Vec<i32>, Error> {
    let mut r = pkg.export_reader(file, export)?;
    let properties = read_properties(pkg, &mut r, &STATIC_MESH_LAYOUT)?;
    let Some(StoredValue::Array(materials)) = member(&properties, MATERIALS) else {
        return Ok(Vec::new());
    };
    let reference = |element: &StoredValue| match element {
        StoredValue::Struct(members) => match member(members, MATERIAL) {
            Some(&StoredValue::Object(index)) => index,
            _ => 0,
        },
        _ => 0,
    };
    Ok(materials.iter().map(reference).collect())
}

#[derive(Debug, Clone, Default)]
pub struct StaticMeshInstance {
    pub colors: Vec<[u8; 4]>,
    pub lights: Vec<StaticMeshLight>,
}

#[derive(Debug, Clone)]
pub struct StaticMeshLight {
    pub actor: i32,
    pub visibility: Vec<u8>,
    pub applied: bool,
}

impl StaticMeshLight {
    pub fn reaches(&self, index: usize) -> bool {
        self.visibility.get(index / 8).is_some_and(|bits| bits & (1 << (index % 8)) != 0)
    }
}

pub fn read_static_mesh_instance(pkg: &Package, file: &[u8], export: &Export) -> Result<StaticMeshInstance, Error> {
    let mut r = pkg.native_reader(file, export)?;
    let r = &mut r;
    let colors = array(r, |r| Ok(r.array::<4>()?))?;
    r.i32()?;
    let lights = array(r, |r| {
        let actor = r.compact()?;
        let visibility_bytes = count(r)?;
        let visibility = r.bytes(visibility_bytes)?.to_vec();
        let applied = r.i32()? != 0;
        Ok(StaticMeshLight { actor, visibility, applied })
    })?;
    if !r.at_end() {
        return Err(invalid("static mesh instance end", r.pos()));
    }
    Ok(StaticMeshInstance { colors, lights })
}

fn read_mesh_section(r: &mut Reader) -> Result<MeshSection, Error> {
    Ok(MeshSection {
        is_strip: r.i32()? != 0,
        first_index: r.u16()?,
        min_vertex_index: r.u16()?,
        max_vertex_index: r.u16()?,
        num_triangles: r.u16()?,
        num_primitives: r.u16()?,
    })
}

#[cfg(test)]
mod tests {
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
}
