use std::sync::Arc;

use bevy::asset::Assets;
use bevy::mesh::{MeshVertexAttribute, VertexAttributeValues};
use p2_assets::combiner::{Combine, Source, Stage, StageProgram};
use p2_assets::{MeshSection, RenderState};
use p2_bevy_assets::library::{Library, export_reference};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

use super::super::PendingAssets;
use super::*;
use crate::world::shader_layers::{StageImages, StageRole, StageSlot};
use StageCoords::{CameraEnvMap, Inherited, Stream, WorldEnvMap};

const MOST_STREAMS: usize = 8;
const FADES: [u8; 4] = [0, 64, 128, 255];

pub(crate) fn stream(index: usize) -> Vec<[f32; 2]> {
    (0..4).map(|vertex| [index as f32, vertex as f32]).collect()
}

pub(crate) fn mesh_with(streams: usize) -> StaticMesh {
    let section = MeshSection { is_strip: false, first_index: 0, min_vertex_index: 0, max_vertex_index: 3, num_triangles: 1, num_primitives: 1 };
    StaticMesh {
        sections: vec![section],
        positions: vec![[0.0; 3], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0]],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uvs: (0..streams).map(stream).collect(),
        indices: vec![3, 1, 0],
        ..StaticMesh::default()
    }
}

pub(crate) fn plain(base: Option<u8>) -> MaterialImages {
    MaterialImages { state: RenderState { uv_stream: base, ..RenderState::default() }, ..MaterialImages::default() }
}

pub(crate) fn combined(base: Option<u8>, above: Option<u8>, inputs: &[StageCoords]) -> MaterialImages {
    let stage = |&coords: &StageCoords| {
        let slot = StageSlot { slot: 1, uv: Vec::new(), size: [1.0; 2], coords };
        Stage { texture: Some(slot), color: Combine::PASS, alpha: Combine::PASS }
    };
    let program = StageProgram { stages: inputs.iter().map(stage).collect(), factor: None };
    let mut found = plain(base);
    found.state.combiner_uv_stream = above;
    found.stages = Some(Arc::new(StageImages { role: StageRole::Diffuse, program, textures: Vec::new(), cube: None, vertex_opacity: false, glow_mask: false }));
    found
}

pub(crate) fn vertex_masked(combiner: Option<i32>) -> MaterialImages {
    let mut found = combined(None, None, &[Inherited]);
    let images = Arc::make_mut(found.stages.as_mut().unwrap());
    images.program.stages[0].alpha.arg1.source = Source::Diffuse;
    images.vertex_opacity = combiner.is_none();
    found.state.combiner = combiner;
    found
}

pub(crate) fn faded_mesh() -> StaticMesh {
    StaticMesh { alphas: FADES.map(|alpha| [9, 9, 9, alpha]).to_vec(), ..mesh_with(1) }
}

pub(crate) fn with_fades([r, g, b]: [f32; 3]) -> Vec<[f32; 4]> {
    FADES.map(|alpha| [r, g, b, f32::from(alpha) / 255.0]).to_vec()
}

pub(crate) fn vertex_colors(mesh: &Mesh) -> Option<Vec<[f32; 4]>> {
    match mesh.attribute(Mesh::ATTRIBUTE_COLOR) {
        Some(VertexAttributeValues::Float32x4(colors)) => Some(colors.clone()),
        _ => None,
    }
}

pub(crate) fn uvs(mesh: &Mesh, set: MeshVertexAttribute) -> Option<Vec<[f32; 2]>> {
    match mesh.attribute(set) {
        Some(VertexAttributeValues::Float32x2(uvs)) => Some(uvs.clone()),
        _ => None,
    }
}

fn drawn(streams: usize, found: Option<&MaterialImages>, chunks: SectionChunks) -> ([Option<Vec<[f32; 2]>>; 2], SectionView) {
    drawn_mesh(&mesh_with(streams), found, chunks)
}

fn drawn_mesh(source: &StaticMesh, found: Option<&MaterialImages>, chunks: SectionChunks) -> ([Option<Vec<[f32; 2]>>; 2], SectionView) {
    let (meshes, images, bindposes) = (Assets::default(), Assets::default(), Assets::default());
    let mut assets = PendingAssets::new(&meshes, &images, &bindposes);
    let mut sections = sections_of_static_mesh(source, &mut assets, chunks, |_, _| found.cloned());
    let [(handle, mesh)] = assets.meshes.as_slice() else { panic!("one section, one mesh") };
    assert_eq!(sections[0].mesh, *handle);
    assert_eq!(mesh.count_vertices(), source.positions.len());
    ([Mesh::ATTRIBUTE_UV_0, Mesh::ATTRIBUTE_UV_1].map(|set| uvs(mesh, set)), sections.remove(0))
}

fn assert_drawn(streams: usize, found: &MaterialImages, sets: [Option<usize>; 2], codes: &[u32]) {
    let case = format!("{streams} streams, base {:?}, above {:?}, {:?}", found.state.uv_stream, found.state.combiner_uv_stream, found.stages);
    for chunks in [SectionChunks::Whole, SectionChunks::Chunked] {
        let (uv_sets, view) = drawn(streams, Some(found), chunks);
        assert_eq!(uv_sets, sets.map(|index| index.map(stream)), "{case}");
        let params = &view.layers.params;
        let read: Vec<u32> = params.stages[..params.stage_count as usize].iter().map(|stage| stage.ops.w).collect();
        assert_eq!(read, codes, "{case}");
    }
}

#[test]
fn a_plain_material_draws_its_stream_as_the_only_set() {
    assert_eq!(drawn(3, None, SectionChunks::Whole).0, [Some(stream(0)), None]);
    for (base, first) in [(None, 0), (Some(0), 0), (Some(1), 1), (Some(2), 2), (Some(3), 0)] {
        assert_drawn(3, &plain(base), [Some(first), None], &[]);
        assert_drawn(3, &combined(base, base, &[]), [Some(first), None], &[]);
    }
}

#[test]
fn an_input_takes_the_stream_above_the_combiner_only_when_it_names_none() {
    assert_drawn(MOST_STREAMS, &combined(Some(1), Some(1), &[Inherited, Inherited]), [Some(1), None], &[0, 0]);
    assert_drawn(MOST_STREAMS, &combined(Some(1), Some(1), &[Stream(0), Inherited]), [Some(1), Some(0)], &[1, 0]);
    assert_drawn(MOST_STREAMS, &combined(Some(1), Some(1), &[Stream(0), Stream(0)]), [Some(0), None], &[0, 0]);
    assert_drawn(MOST_STREAMS, &combined(Some(0), Some(0), &[Inherited, Stream(1)]), [Some(0), Some(1)], &[0, 1]);
    assert_drawn(MOST_STREAMS, &combined(Some(7), Some(7), &[Stream(5), Inherited]), [Some(7), Some(5)], &[1, 0]);
}

#[test]
fn an_inputs_own_stream_does_not_reach_the_other_input() {
    assert_drawn(MOST_STREAMS, &combined(Some(1), None, &[Stream(1), Inherited]), [Some(1), Some(0)], &[0, 1]);
    assert_drawn(MOST_STREAMS, &combined(None, None, &[Inherited, Stream(1)]), [Some(0), Some(1)], &[0, 1]);
    assert_drawn(MOST_STREAMS, &combined(Some(0), None, &[Stream(0), Stream(1)]), [Some(0), Some(1)], &[0, 1]);
}

#[test]
fn two_streams_past_the_first_get_a_set_each() {
    assert_drawn(MOST_STREAMS, &combined(Some(1), None, &[Stream(1), Stream(2)]), [Some(1), Some(2)], &[0, 1]);
    assert_drawn(MOST_STREAMS, &combined(Some(2), None, &[Stream(1), Stream(2)]), [Some(2), Some(1)], &[1, 0]);
    assert_drawn(MOST_STREAMS, &combined(Some(5), None, &[Stream(5), Stream(7), Stream(5)]), [Some(5), Some(7)], &[0, 1, 0]);
    assert_drawn(MOST_STREAMS, &combined(Some(7), None, &[Stream(7), Stream(7)]), [Some(7), None], &[0, 0]);
}

#[test]
fn environment_coordinates_take_no_set() {
    assert_drawn(3, &combined(None, None, &[WorldEnvMap, CameraEnvMap]), [Some(0), None], &[3, 2]);
    assert_drawn(3, &combined(None, None, &[CameraEnvMap, Stream(1)]), [Some(1), None], &[2, 0]);
    assert_drawn(3, &combined(Some(1), Some(1), &[CameraEnvMap, Inherited, Stream(0)]), [Some(1), Some(0)], &[2, 0, 1]);
}

#[test]
fn a_reflection_above_a_combiner_only_reaches_unnamed_inputs() {
    for (env_map, code) in [(0, 3), (1, 2)] {
        let mut found = combined(Some(3), None, &[Stream(3), Inherited, Stream(0)]);
        found.state.combiner_env_map = Some(env_map);
        assert_drawn(4, &found, [Some(3), Some(0)], &[0, code, 1]);
        let non_static = SectionView::textured(Handle::default(), Some(found));
        assert_eq!(non_static.layers.params.stages[1].ops.w, code);
    }
}

#[test]
fn more_than_two_streams_draw_the_baked_picture_unless_the_mesh_lacks_them() {
    let found = combined(Some(1), None, &[Stream(1), Stream(2), Stream(3)]);
    assert_drawn(MOST_STREAMS, &found, [Some(1), None], &[]);
    assert!(drawn(MOST_STREAMS, Some(&found), SectionChunks::Whole).1.layers.stages.is_none());
    assert_drawn(2, &found, [Some(1), Some(0)], &[0, 1, 1]);
}

#[test]
fn a_missing_stream_draws_the_first() {
    for found in [plain(Some(1)), combined(Some(4), Some(4), &[]), combined(None, None, &[])] {
        assert_drawn(1, &found, [Some(0), None], &[]);
        assert_drawn(0, &found, [None, None], &[]);
    }
    let found = combined(Some(1), Some(1), &[Inherited, Stream(4)]);
    assert_drawn(1, &found, [Some(0), None], &[0, 0]);
    assert_drawn(0, &found, [None, None], &[0, 0]);
    assert_drawn(2, &found, [Some(1), Some(0)], &[0, 1]);
}

#[test]
fn only_complete_streams_reach_the_vertex_buffer() {
    for chunks in [SectionChunks::Whole, SectionChunks::Chunked] {
        let mut mesh = mesh_with(3);
        mesh.uvs[1].pop();
        mesh.uvs[2].push([9.0, 9.0]);
        let found = combined(Some(1), Some(1), &[Inherited, Stream(2), Stream(1)]);
        let (sets, view) = drawn_mesh(&mesh, Some(&found), chunks);
        assert_eq!(sets, [Some(stream(0)), Some(stream(2))]);
        let params = &view.layers.params;
        assert_eq!(params.stages[..3].iter().map(|stage| stage.ops.w).collect::<Vec<_>>(), [0, 1, 0]);

        mesh.uvs[0].pop();
        assert_eq!(drawn_mesh(&mesh, None, chunks).0, [None, None]);
        assert_eq!(drawn_mesh(&mesh, Some(&plain(Some(2))), chunks).0, [Some(stream(2)), None]);
    }
}

#[test]
fn a_sections_choice_never_reaches_the_shared_stages() {
    let staged = |view: SectionView| view.layers.stages.unwrap().images;
    let found = combined(Some(1), None, &[Stream(1), Inherited]);
    let (shared, before) = (found.stages.clone().unwrap(), found.stages.as_deref().cloned());
    assert_drawn(2, &found, [Some(1), Some(0)], &[0, 1]);
    assert_drawn(1, &found, [Some(0), None], &[0, 0]);
    assert_drawn(2, &found, [Some(1), Some(0)], &[0, 1]);
    assert!(Arc::ptr_eq(&staged(drawn(2, Some(&found), SectionChunks::Whole).1), &shared));
    assert_eq!(found.stages.as_deref().cloned(), before);
    let simple = combined(Some(1), Some(1), &[Inherited, Inherited]);
    assert!(Arc::ptr_eq(&staged(drawn(2, Some(&simple), SectionChunks::Whole).1), simple.stages.as_ref().unwrap()));
}

#[test]
fn only_a_faded_mesh_draws_the_vertex_mask_of_a_shader() {
    let section = |source: &StaticMesh, found: &MaterialImages| {
        let mut section = static_mesh_to_meshes(source).remove(0);
        let layers = static_section(&mut section, source, Some(found.clone())).layers;
        assert_eq!(layers.stages.is_some(), layers.params.stage_count == 1);
        (layers.stages, vertex_colors(&section))
    };
    let faded = faded_mesh();
    let read = StaticMesh { colors: faded.alphas.clone(), use_vertex_color: true, ..mesh_with(1) };
    let unread = StaticMesh { use_vertex_color: false, ..read.clone() };
    let (shader, combiner, picture) = (vertex_masked(None), vertex_masked(Some(1)), combined(None, None, &[Inherited]));
    for (source, fades) in [(&faded, true), (&read, true), (&unread, false), (&mesh_with(1), false), (&faded, true)] {
        let (stages, colors) = section(source, &shader);
        assert_eq!(colors, fades.then(|| with_fades([1.0; 3])));
        assert_eq!(stages.is_some(), fades);
        assert!(stages.is_none_or(|staged| Arc::ptr_eq(&staged.images, shader.stages.as_ref().unwrap())));
        for other in [&combiner, &picture] {
            let (stages, colors) = section(source, other);
            assert!(stages.is_some() && colors.is_none());
        }
        for (found, drawn) in [(&shader, false), (&combiner, true), (&picture, true)] {
            assert_eq!(SectionView::textured(Handle::default(), Some(found.clone())).layers.stages.is_some(), drawn);
        }
    }
}

#[test]
fn a_walked_combiner_keeps_the_stream_above_it_apart_from_its_inputs() {
    let mut package = PackageBuilder::new("Streams");
    let [texture, source, combiner] = ["Texture", "TexCoordSource", "Combiner"].map(|class| package.class(class, None));
    package.property(source, "Material", PropertyType::Object, 0);
    package.int_property(source, "SourceChannel", 0);
    package.property(source, "TexCoordProjected", PropertyType::Bool, 0);
    for side in ["Material1", "Material2"] {
        package.property(combiner, side, PropertyType::Object, 0);
    }
    let [brick, dirt] = ["Brick", "Dirt"].map(|name| package.object(texture, name));
    let [first, blend, above] = [(source, "First"), (combiner, "Blend"), (source, "Above")].map(|(class, name)| package.object(class, name));
    for (object, property, target) in [(first, "Material", brick), (blend, "Material1", first), (blend, "Material2", dirt), (above, "Material", blend)] {
        package.default_value(object, property, DefaultValue::Object(target));
    }
    for (object, channel) in [(first, 0), (above, 7)] {
        package.default_int(object, "SourceChannel", channel);
    }
    package.default_value(above, "TexCoordProjected", DefaultValue::Bool(true));
    let system = package.write_to_temp("render-streams/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Streams.u").unwrap();
    for (path, base, above, sets, codes) in [
        ("Streams.Above", Some(0), Some(7), [Some(0), Some(7)], [0, 1]),
        ("Streams.Blend", Some(0), None, [Some(0), None], [0, 0]),
    ] {
        let (id, export) = game.export_by_path(path).unwrap();
        let (images, state) = game.material_source(id, export_reference(export)).unwrap();
        assert_eq!((state.uv_stream, state.combiner_uv_stream), (base, above), "{path}");
        let program = game.combiner_program(images.stages.unwrap()).unwrap();
        let inputs: Vec<_> = program.stages.iter().filter_map(|stage| stage.texture.as_ref()).map(StageCoords::of).collect();
        assert_eq!(inputs, [Stream(0), Inherited], "{path}");
        let found = MaterialImages { state, ..combined(base, above, &inputs) };
        assert_drawn(MOST_STREAMS, &found, sets, &codes);
        if above.is_some() {
            let mut projected = found;
            projected.state.uv.push(p2_assets::UvModifier::Scaler { scale: [1.0; 2], offset: [0.0, 0.5] });
            projected.state.combiner_uv += 1;
            let layers = drawn(MOST_STREAMS, Some(&projected), SectionChunks::Whole).1.layers;
            assert_eq!(layers.params.stages[0].u.w, 0.0);
            assert_eq!(layers.params.stages[0].u.x, 1.0);
            assert_eq!(layers.params.stages[1].u.x, 2.0);
            assert_eq!(layers.params.stages[1].u.y, 0.0);
            assert_eq!(layers.params.stages[1].v.w, 2.0);
        }
    }
}
