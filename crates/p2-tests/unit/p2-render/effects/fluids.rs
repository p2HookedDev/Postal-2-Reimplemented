use super::*;
use bevy::asset::AssetApp;

fn vertex(x: f32) -> FluidVertex {
    FluidVertex { position: Vector::new(x, 0.0, 0.0), normal: Vector::new(0.0, 0.0, 1.0), alpha: 255, uv: [0.0; 2] }
}

fn fluid_app() -> App {
    let mut app = App::new();
    app.add_plugins((bevy::MinimalPlugins, bevy::asset::AssetPlugin::default(), FluidPlugin))
        .init_asset::<Mesh>()
        .init_asset::<bevy::image::Image>()
        .init_asset::<StandardMaterial>()
        .init_asset::<crate::world::mesh_light::MeshLitMaterial>()
        .init_asset::<crate::world::blended::BlendedMaterial>()
        .init_resource::<crate::world::view::ActorMaterialCache>()
        .init_resource::<crate::world::view::AnimatedMaterials>();
    app
}

fn surface(bounding_box: Option<(Vector, Vector)>) -> FluidDrawn {
    FluidDrawn { images: MaterialImages::default(), vertices: vec![vertex(0.0), vertex(1.0), vertex(2.0)], indices: vec![0, 1, 2], seconds: 0.0, bounding_box }
}

#[test]
fn a_surface_handed_over_gets_a_mesh_that_follows_its_vertices() {
    let mut app = fluid_app();
    let fluid = app.world_mut().spawn(surface(None)).id();
    app.update();
    let first_x = |app: &App| {
        let mesh = app.world().get::<Mesh3d>(fluid).expect("a mesh on the surface");
        let mesh = app.world().resource::<Assets<Mesh>>().get(&mesh.0).expect("the mesh asset");
        match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
            Some(VertexAttributeValues::Float32x3(positions)) => positions.iter().map(|p| p[0]).collect::<Vec<f32>>(),
            _ => Vec::new(),
        }
    };
    assert_eq!(first_x(&app), [0.0, 1.0, 2.0]);
    app.world_mut().get_mut::<FluidDrawn>(fluid).expect("the surface").vertices[0] = vertex(5.0);
    app.update();
    assert_eq!(first_x(&app), [5.0, 1.0, 2.0]);
}

#[test]
fn a_surface_added_again_keeps_one_bounding_box() {
    let mut app = fluid_app();
    let bounds = Some((Vector::new(-1.0, -1.0, -1.0), Vector::new(1.0, 1.0, 1.0)));
    let fluid = app.world_mut().spawn(surface(bounds)).id();
    app.update();
    app.world_mut().entity_mut(fluid).remove::<FluidDrawn>().insert(surface(bounds));
    app.update();
    let mut children = app.world_mut().query::<&ChildOf>();
    assert_eq!(children.iter(app.world()).filter(|child| child.parent() == fluid).count(), 1);
}

#[test]
fn the_bounding_box_is_its_twelve_edges() {
    let mesh = box_lines(Vector::new(-1.0, -2.0, -5.0), Vector::new(1.0, 2.0, 5.0));
    let edges: Vec<usize> = mesh.indices().expect("indices").iter().collect();
    assert_eq!(edges.len(), 24);
    let Some(VertexAttributeValues::Float32x3(corners)) = mesh.attribute(Mesh::ATTRIBUTE_POSITION) else { panic!("no corners") };
    for pair in edges.chunks(2) {
        let (a, b) = (Vec3::from(corners[pair[0]]), Vec3::from(corners[pair[1]]));
        assert_eq!((a - b).abs().cmpgt(Vec3::ZERO).bitmask().count_ones(), 1);
    }
    assert_eq!(mesh.primitive_topology(), PrimitiveTopology::LineList);
}

#[test]
fn a_blended_alpha_test_reaches_a_lit_and_a_fullbright_surface() {
    use crate::world::{blended::BlendedMaterial, mesh_light::MeshLitMaterial};
    use p2_assets::{Blending, FinalBlend, FrameBufferBlending, RenderState};

    let mut app = fluid_app();
    let [lit, fullbright] = [false, true].map(|unlit| {
        let state = RenderState { blending: Some(Blending::Alpha), final_blend: Some(FinalBlend { blending: FrameBufferBlending::AlphaBlend, alpha_ref: Some(100) }), unlit, ..Default::default() };
        app.world_mut().spawn(FluidDrawn { images: MaterialImages { state, ..Default::default() }, ..surface(None) }).id()
    });
    app.update();
    let world = app.world();
    let lit = &world.get::<MeshMaterial3d<MeshLitMaterial>>(lit).unwrap().0;
    let fullbright = &world.get::<MeshMaterial3d<BlendedMaterial>>(fullbright).unwrap().0;
    assert_eq!(world.resource::<Assets<MeshLitMaterial>>().get(lit).unwrap().extension.layers.blend_cutoff, 100.5 / 255.0);
    assert_eq!(world.resource::<Assets<BlendedMaterial>>().get(fullbright).unwrap().extension.layers.blend_cutoff, 100.5 / 255.0);
}
