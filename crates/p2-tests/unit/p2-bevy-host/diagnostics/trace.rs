use bevy::asset::{AssetApp, AssetPlugin, RenderAssetUsages};
use bevy::mesh::PrimitiveTopology;

use super::*;

#[test]
fn a_mesh_already_sent_to_the_gpu_is_skipped() {
    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, AssetPlugin::default())).init_asset::<Mesh>().add_systems(Update, note_empty_meshes);
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::RENDER_WORLD);
    assert!(mesh.take_gpu_data().is_ok());
    let _held = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    app.update();
    app.update();
}
