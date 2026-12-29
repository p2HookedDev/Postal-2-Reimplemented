use bevy::asset::Handle;
use bevy::mesh::Mesh;
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use p2_assets::{SKELETAL_MESH_CLASS, SkeletalMesh, StaticMesh, VERT_MESH_CLASS, read_skeletal_mesh, read_vert_mesh};
use p2_bevy_assets::library::Game;
use p2_bevy_assets::{character_smoothing, skeletal_mesh_to_meshes, skin_bind, smoothed_skeletal_mesh, static_mesh_to_meshes};
use p2_package::PackageId;

use super::vertex_mesh::{VertexModel, VertexSequence};
use super::{MaterialCache, SceneAssets, SkinMaterial};
use crate::world::scene::{MaterialImages, SectionView, Skin};
use crate::world::shader_layers::{StageCoords, white_with_alpha};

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
            let view = static_section(&mut section, mesh, texture(t, i));
            let chunks = if chunks == SectionChunks::Chunked { crate::world::world_pass::chunks_of(&mut section) } else { None };
            SectionView { mesh: t.add_mesh(section), chunks, ..view }
        })
        .collect()
}

pub(super) fn static_section(section: &mut Mesh, mesh: &StaticMesh, found: Option<MaterialImages>) -> SectionView {
    let Some(mut found) = found else { return SectionView::textured(Handle::default(), None) };
    if found.stages.as_ref().is_some_and(|images| images.vertex_opacity) {
        if (0..mesh.positions.len()).any(|index| mesh.vertex_alpha(index) != u8::MAX) {
            section.insert_attribute(Mesh::ATTRIBUTE_COLOR, white_with_alpha(mesh));
        } else {
            found.stages = None;
        }
    }
    let held = |stream: u8| if mesh.uv_stream(stream).is_some() { stream } else { 0 };
    let base = held(found.state.uv_stream.unwrap_or(0));
    let above = StageCoords::above(&found.state);
    let drawn = |coords: StageCoords| match coords.or(above) {
        StageCoords::Inherited => Some(0),
        StageCoords::Stream(stream) => Some(held(stream)),
        StageCoords::CameraEnvMap | StageCoords::WorldEnvMap => None,
    };
    let mut streams = found.stages.iter().flat_map(|images| &images.program.stages).filter_map(|stage| drawn(stage.texture.as_ref()?.coords));
    let first = streams.next().unwrap_or(base);
    let second = streams.find(|&stream| stream != first);
    let (first, second) = if streams.any(|stream| stream != first && Some(stream) != second) {
        found.stages = None;
        (base, None)
    } else if second == Some(base) {
        (base, Some(first))
    } else {
        (first, second)
    };
    let layers = found.layers_with(found.stages.as_ref());
    let mut view = SectionView::layered(Handle::default(), Some(found), layers);
    if let Some(stages) = &view.layers.stages {
        for (stage, data) in stages.images.program.stages.iter().zip(&mut view.layers.params.stages) {
            if let Some(stream) = stage.texture.as_ref().and_then(|slot| drawn(slot.coords)) {
                data.ops.w = u32::from(stream != first);
            }
        }
    }
    if first != 0 && let Some(uvs) = mesh.uv_stream(first) {
        section.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs.to_vec());
    }
    if let Some(uvs) = second.and_then(|stream| mesh.uv_stream(stream)) {
        section.insert_attribute(Mesh::ATTRIBUTE_UV_1, uvs.to_vec());
    }
    view
}

pub fn skeletal_sections<S: SceneAssets>(
    game: &mut Game,
    t: &mut S,
    cache: &MaterialCache,
    path: &str,
    skins: &[Option<SkinMaterial>],
) -> Option<(SkeletalMesh, PackageId, Vec<SectionView>, Vec<Handle<Mesh>>)> {
    let (mesh_id, mesh_export) = game.export_by_path_of_class(path, SKELETAL_MESH_CLASS)?;
    let mesh = {
        let (pkg, file) = game.data(mesh_id);
        let export = &pkg.exports[mesh_export];
        (pkg.object_name(export.class_index) == Some(SKELETAL_MESH_CLASS)).then(|| read_skeletal_mesh(pkg, file, export).ok()).flatten()?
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
            let found = cache.skin_at(game, t, skins, usize::from(material)).or_else(|| {
                let material = mesh.materials.get(usize::from(material)).or(mesh.materials.first())?;
                cache.images(game, t, mesh_id, *material)
            });
            SectionView { no_scene_lights: true, skin: gpu_skin.clone(), ..SectionView::textured(handle, found) }
        })
        .collect();
    (sections, handles)
}

pub fn vertex_model<S: SceneAssets>(game: &mut Game, t: &mut S, cache: &MaterialCache, path: &str, skins: &[Option<SkinMaterial>]) -> Option<VertexModel> {
    let (mesh_id, mesh_export) = game.export_by_path_of_class(path, VERT_MESH_CLASS)?;
    let (mesh, sequences) = {
        let (pkg, file) = game.data(mesh_id);
        let mesh = read_vert_mesh(pkg, file, &pkg.exports[mesh_export]).ok()?;
        let sequences = mesh.sequences.iter().map(|s| VertexSequence { name: pkg.name(s.name).to_ascii_lowercase(), start: s.start_frame, frames: s.num_frames }).collect();
        (mesh, sequences)
    };
    let materials = mesh.materials.clone();
    Some(VertexModel::new(mesh, sequences, |i| {
        cache.skin_at(game, t, skins, i)
            .or_else(|| materials.get(i).and_then(|&material| cache.images(game, t, mesh_id, material)))
            .or_else(|| cache.skin_at(game, t, skins, 0))
    }))
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/world/level/mesh_sections.rs"]
pub(super) mod tests;
