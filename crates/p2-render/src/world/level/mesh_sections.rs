use bevy::asset::Handle;
use bevy::mesh::Mesh;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use p2_assets::{SkeletalMesh, StaticMesh, read_skeletal_mesh, read_vert_mesh};
use p2_bevy_assets::library::Game;
use p2_bevy_assets::{character_smoothing, skeletal_mesh_to_meshes, skin_bind, smoothed_skeletal_mesh, static_mesh_to_meshes};
use p2_package::PackageId;

use super::vertex_mesh::{VertexModel, VertexSequence};
use super::{MaterialCache, SceneAssets, SkinMaterial};
use crate::world::scene::{MaterialImages, SectionView, Skin};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SectionChunks {
    Whole,
    Chunked,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Skinning {
    Gpu,
    Cpu,
}

pub fn sections_of_static_mesh<S: SceneAssets>(mesh: &StaticMesh, t: &mut S, chunks: SectionChunks, mut texture: impl FnMut(&mut S, usize) -> Option<MaterialImages>) -> Vec<SectionView> {
    static_mesh_to_meshes(mesh)
        .into_iter()
        .enumerate()
        .map(|(i, mut section)| {
            let found = texture(t, i);
            use_uv_stream(&mut section, mesh, found.as_ref());
            let chunks = if chunks == SectionChunks::Chunked { crate::world::world_pass::chunks_of(&mut section) } else { None };
            SectionView { chunks, ..SectionView::textured(t.add_mesh(section), found) }
        })
        .collect()
}

pub(super) fn use_uv_stream(section: &mut Mesh, mesh: &StaticMesh, found: Option<&MaterialImages>) {
    let stream = found.and_then(|found| found.state.uv_stream).filter(|&stream| stream > 0);
    if let Some(uvs) = stream.and_then(|stream| mesh.uvs.get(usize::from(stream))) {
        section.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.clone());
    }
}

const SKELETAL_MESH: &str = "SkeletalMesh";

pub fn skeletal_sections<S: SceneAssets>(
    game: &mut Game,
    t: &mut S,
    cache: &MaterialCache,
    path: &str,
    skins: &[Option<SkinMaterial>],
) -> Option<(SkeletalMesh, PackageId, Vec<SectionView>, Vec<Handle<Mesh>>)> {
    let (mesh_id, mesh_export) = game.export_by_path_of_class(path, SKELETAL_MESH)?;
    let mesh = {
        let (pkg, file) = game.data(mesh_id);
        let export = &pkg.exports[mesh_export];
        (pkg.object_name(export.class_index) == Some(SKELETAL_MESH)).then(|| read_skeletal_mesh(pkg, file, export).ok()).flatten()?
    };
    let (sections, handles) = skeletal_mesh_sections(game, t, cache, &mesh, mesh_id, skins, Skinning::Gpu);
    Some((mesh, mesh_id, sections, handles))
}

const MAX_JOINTS: usize = 256;

pub fn skeletal_draw_meshes(mesh: &SkeletalMesh, gpu_skin: bool, smoothing: u8) -> Vec<(Mesh, u16)> {
    let smoothed = (gpu_skin && smoothing > 0).then(|| smoothed_skeletal_mesh(mesh)).flatten();
    skeletal_mesh_to_meshes(smoothed.as_ref().unwrap_or(mesh), gpu_skin)
}

pub fn skeletal_mesh_sections<S: SceneAssets>(
    game: &mut Game,
    t: &mut S,
    cache: &MaterialCache,
    mesh: &SkeletalMesh,
    mesh_id: PackageId,
    skins: &[Option<SkinMaterial>],
    skinning: Skinning,
) -> (Vec<SectionView>, Vec<Handle<Mesh>>) {
    let mut handles = Vec::new();
    let gpu_skin = (skinning == Skinning::Gpu && mesh.bones.len() <= MAX_JOINTS).then(|| {
        let (inverse, bind) = skin_bind(mesh);
        Skin { inverse_bindposes: t.add_bindposes(SkinnedMeshInverseBindposes::from(inverse)), bind: bind.into() }
    });
    let sections = skeletal_draw_meshes(mesh, gpu_skin.is_some(), character_smoothing())
        .into_iter()
        .map(|(section, material)| {
            let handle = t.add_mesh(section);
            handles.push(handle.clone());
            let skin = skins.get(usize::from(material)).and_then(Option::as_ref);
            let found = skin.and_then(|skin| cache.skin_images(game, t, skin)).or_else(|| {
                let material = mesh.materials.get(usize::from(material)).or(mesh.materials.first())?;
                cache.images(game, t, mesh_id, *material)
            });
            SectionView { no_scene_lights: true, skin: gpu_skin.clone(), ..SectionView::textured(handle, found) }
        })
        .collect();
    (sections, handles)
}

const VERT_MESH: &str = "VertMesh";

pub fn vertex_model<S: SceneAssets>(game: &mut Game, t: &mut S, cache: &MaterialCache, path: &str, skins: &[Option<SkinMaterial>]) -> Option<VertexModel> {
    let (mesh_id, mesh_export) = game.export_by_path_of_class(path, VERT_MESH)?;
    let (mesh, sequences) = {
        let (pkg, file) = game.data(mesh_id);
        let mesh = read_vert_mesh(pkg, file, &pkg.exports[mesh_export]).ok()?;
        let sequences = mesh.sequences.iter().map(|s| VertexSequence { name: pkg.name(s.name).to_ascii_lowercase(), start: s.start_frame, frames: s.num_frames }).collect();
        (mesh, sequences)
    };
    let materials = mesh.materials.clone();
    let skin = |i: usize| skins.get(i).and_then(Option::as_ref);
    Some(VertexModel::new(mesh, sequences, |i| {
        skin(i)
            .and_then(|skin| cache.skin_images(game, t, skin))
            .or_else(|| materials.get(i).and_then(|&material| cache.images(game, t, mesh_id, material)))
            .or_else(|| skin(0).and_then(|skin| cache.skin_images(game, t, skin)))
    }))
}
