use super::*;
use crate::gpu::compiling::LoadHold;
use crate::lighting::actor_light::ATTRIBUTE_ZONE_TINT;
use bevy::camera::visibility::VisibilityRange;
use p2_host::settings::{MODERN_FADE_IN, MODERN_GRAPHICS};

fn loading_app() -> App {
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>().init_resource::<Assets<MeshLitMaterial>>().init_resource::<Assets<StandardMaterial>>().init_resource::<Assets<BlendedMaterial>>()
        .insert_resource(LoadHold(true)).add_systems(Update, warm_pickups);
    app
}

#[test]
fn plain_effect_proxies_are_unique_and_removed_on_reveal() {
    let mut app = loading_app();
    app.update();
    app.update();
    let world = app.world_mut();
    let mut standard = world.query::<(&MeshMaterial3d<StandardMaterial>, Option<&VisibilityRange>)>();
    let surfaces = world.resource::<Assets<StandardMaterial>>();
    let modes: Vec<_> = standard.iter(world).map(|(material, range)| {
        assert!(range.is_none());
        surfaces.get(&material.0).unwrap().alpha_mode
    }).collect();
    assert_eq!(modes.len(), 3);
    assert_eq!(modes.iter().filter(|&&mode| mode == AlphaMode::Premultiplied).count(), 2);
    assert!(modes.contains(&AlphaMode::Opaque));
    let mut query = world.query::<(&Mesh3d, &MeshMaterial3d<MeshLitMaterial>)>();
    let mut effects = world.query::<(&Mesh3d, &MeshMaterial3d<BlendedMaterial>, Option<&RenderLayers>)>();
    let meshes = world.resource::<Assets<Mesh>>();
    let blended = world.resource::<Assets<BlendedMaterial>>();
    let looks: Vec<_> = effects.iter(world).map(|(mesh, material, layers)| {
        let mesh = meshes.get(&mesh.0).unwrap();
        assert_eq!(mesh.count_vertices(), 1);
        assert_eq!(mesh.get_vertex_size(), 32);
        let material = blended.get(&material.0).unwrap();
        (material.base.alpha_mode, material.base.cull_mode, layers.cloned())
    }).collect();
    assert_eq!(looks.len(), 2);
    assert!(looks.contains(&(AlphaMode::Multiply, Some(Face::Back), Some(RenderLayers::layer(crate::world::components::HUD_PROXY_LAYER)))));
    assert!(looks.contains(&(AlphaMode::Add, None, None)));
    let materials = world.resource::<Assets<MeshLitMaterial>>();
    let mut plain = Vec::new();
    for (mesh, material) in query.iter(world) {
        let mesh = meshes.get(&mesh.0).unwrap();
        assert_eq!(mesh.count_vertices(), 1);
        if mesh.attributes().count() == 3 {
            plain.push(materials.get(&material.0).unwrap().base.alpha_mode);
        }
    }
    assert_eq!(plain.len(), 3);
    assert!(plain.contains(&AlphaMode::Opaque) && plain.contains(&AlphaMode::Premultiplied));
    world.resource_mut::<LoadHold>().0 = false;
    app.update();
    assert_eq!(query.iter(app.world()).count(), 0);
    assert_eq!(standard.iter(app.world()).count(), 0);
    assert_eq!(effects.iter(app.world()).count(), 0);
}

#[derive(Debug, PartialEq)]
struct Prepared {
    steady: Vec<Entity>,
    glowing: Vec<(Entity, bool)>,
    fading_opaque: Vec<Entity>,
}

fn settled(app: &mut App) -> Prepared {
    let mut look = || {
        app.update();
        let world = app.world_mut();
        let mut draws = world.query::<(Entity, &Mesh3d, Option<&MeshMaterial3d<StandardMaterial>>, Option<&MeshMaterial3d<MeshLitMaterial>>, Option<&VisibilityRange>)>();
        let (meshes, standard, mesh_lit) = (world.resource::<Assets<Mesh>>(), world.resource::<Assets<StandardMaterial>>(), world.resource::<Assets<MeshLitMaterial>>());
        let mut prepared = Prepared { steady: Vec::new(), glowing: Vec::new(), fading_opaque: Vec::new() };
        for (entity, mesh, plain, lit, range) in draws.iter(world) {
            assert!(range.is_none_or(|range| !range.is_abrupt()), "an abrupt range selects no fading pipeline");
            if meshes.get(&mesh.0).unwrap().contains_attribute(ATTRIBUTE_ZONE_TINT) {
                assert_eq!(mesh_lit.get(&lit.unwrap().0).unwrap().base.alpha_mode, AlphaMode::Mask(0.5));
                prepared.glowing.push((entity, range.is_some()));
            } else if range.is_some() {
                assert_eq!(standard.get(&plain.unwrap().0).unwrap().alpha_mode, AlphaMode::Opaque);
                prepared.fading_opaque.push(entity);
            } else {
                prepared.steady.push(entity);
            }
        }
        prepared.steady.sort_unstable();
        prepared
    };
    let prepared = look();
    assert_eq!(look(), prepared, "a second frame changed the proxies");
    prepared
}

#[test]
fn only_the_proxies_that_depend_on_fading_follow_the_settings_during_a_load() {
    let settings = |modern: &str, fade_in: &str| {
        Settings::read(|query| match query {
            MODERN_GRAPHICS => modern.to_owned(),
            MODERN_FADE_IN => fade_in.to_owned(),
            _ => String::new(),
        })
    };
    let (classic, modern, unfaded) = (settings("False", "4"), settings("True", "4"), settings("True", "0"));
    for (first, fades) in [(&classic, false), (&unfaded, false), (&modern, true)] {
        let mut app = loading_app();
        app.insert_resource(first.clone());
        let start = settled(&mut app);
        assert_eq!(start.steady.len(), 9);
        let check = |prepared: &Prepared, fades: bool| {
            assert_eq!(prepared.steady, start.steady, "a proxy that never fades was made again");
            assert_eq!(prepared.glowing.iter().map(|&(_, fading)| fading).collect::<Vec<_>>(), [fades]);
            assert_eq!(prepared.fading_opaque.len(), usize::from(fades));
        };
        check(&start, fades);
        for (next, fades) in [(&modern, true), (&classic, false), (&modern, true), (&unfaded, false), (&classic, false)] {
            app.insert_resource(next.clone());
            check(&settled(&mut app), fades);
        }
        app.insert_resource(LoadHold(false)).insert_resource(modern.clone());
        assert_eq!(settled(&mut app), Prepared { steady: Vec::new(), glowing: Vec::new(), fading_opaque: Vec::new() });
        app.insert_resource(LoadHold(true));
        let again = settled(&mut app);
        assert_eq!((again.steady.len(), again.glowing.len(), again.fading_opaque.len()), (9, 1, 1));
    }
}
