use super::*;
use bevy::asset::RenderAssetUsages;
use bevy::mesh::{Indices, PrimitiveTopology};

#[test]
fn a_mirrored_skinned_section_draws_its_triangles_turned_until_unmirrored() {
    let mut app = App::new();
    app.insert_resource(Assets::<Mesh>::default()).add_systems(Update, mirrored_winding);
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    mesh.insert_indices(Indices::U16(vec![0, 1, 2]));
    let original = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
    let placed = GlobalTransform::from_scale(Vec3::new(-1.0, 1.0, 1.0));
    let section = app.world_mut().spawn((Mesh3d(original.clone()), SkinnedMesh::default(), placed)).id();
    app.update();
    let drawn = app.world().get::<Mesh3d>(section).map(|mesh| mesh.0.clone());
    let turned = drawn.and_then(|drawn| app.world().resource::<Assets<Mesh>>().get(&drawn)?.indices().map(|indices| indices.iter().collect::<Vec<_>>()));
    assert_eq!(turned, Some(vec![0, 2, 1]));
    app.world_mut().entity_mut(section).insert(GlobalTransform::IDENTITY);
    app.update();
    assert_eq!(app.world().get::<Mesh3d>(section).map(|mesh| mesh.0.clone()), Some(original));
}
