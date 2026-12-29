use super::*;
use bevy::asset::AssetApp;
use bevy::mesh::VertexAttributeValues;

#[test]
fn hud_lines_become_one_main_view_line_mesh_hidden_when_none_are_left() {
    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, bevy::asset::AssetPlugin::default(), WorldLinesPlugin)).init_asset::<Mesh>().init_asset::<StandardMaterial>();
    let line = WorldLine { from: Vector::new(1.0, 2.0, 3.0), to: Vector::new(4.0, 5.0, 6.0), color: [255, 0, 0, 255] };
    app.world_mut().resource_mut::<WorldLines>().0 = vec![line];
    app.update();
    let mut drawn = app.world_mut().query::<(&Mesh3d, &RenderLayers, &Visibility)>();
    let (mesh, layers, visibility) = drawn.single(app.world()).expect("one line mesh");
    assert_eq!((layers, visibility), (&RenderLayers::layer(CHILD_SCENE_LAYER), &Visibility::Inherited));
    let mesh = app.world().resource::<Assets<Mesh>>().get(&mesh.0).expect("the mesh asset");
    assert_eq!(mesh.primitive_topology(), PrimitiveTopology::LineList);
    let Some(VertexAttributeValues::Float32x3(positions)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("no positions") };
    assert_eq!(positions, &[to_bevy(line.from), to_bevy(line.to)]);
    app.world_mut().resource_mut::<WorldLines>().0.clear();
    app.update();
    let mut shown = app.world_mut().query::<&Visibility>();
    assert_eq!(shown.single(app.world()).ok(), Some(&Visibility::Hidden));
}
