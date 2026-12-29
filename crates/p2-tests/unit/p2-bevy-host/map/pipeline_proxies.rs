use super::*;

#[test]
fn static_proxies_get_their_own_color_buffers_without_changing_spawn_meshes() {
    let mut meshes = Assets::<Mesh>::default();
    let originals = [713, 3380, 361].map(|count| {
        let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::all());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; count]);
        SectionView::textured(meshes.add(mesh), None)
    });
    let copies = static_proxy_sections(&mut meshes, &originals);
    assert_eq!(copies.len(), originals.len());
    for (original, copy) in originals.iter().zip(copies) {
        let source = meshes.get(&original.mesh).expect("spawn mesh");
        let proxy = meshes.get(&copy.mesh).expect("proxy mesh");
        assert!(copy.no_scene_lights);
        assert!(source.attribute(Mesh::ATTRIBUTE_COLOR).is_none());
        assert_eq!(proxy.attribute(Mesh::ATTRIBUTE_COLOR).expect("lit layout").len(), source.count_vertices());
    }
}
