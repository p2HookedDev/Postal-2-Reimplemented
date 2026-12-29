use super::*;
use bevy::app::Update;

#[test]
fn the_born_are_made_once_and_their_draw_state_goes_with_their_parent() {
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.add_systems(Update, draw_particles);
    let parent = app.world_mut().spawn(Transform::default()).id();
    let look = EmitterLook { parent, order: 0, image: Handle::default(), props: Default::default(), name: String::new(), fogless: false };
    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.born.push(look);
    drawn.actors.push(DrawnActor { parent, ..DrawnActor::default() });
    app.update();
    app.update();
    assert!(app.world().resource::<DrawnParticles>().born.is_empty());
    let draws = app.world().resource::<ParticleDraws>();
    let Some(mesh) = draws.actors.get(&parent).and_then(|actor| actor.emitters.first()?.mesh.as_ref()) else { panic!("no emitter mesh") };
    assert_eq!(app.world().get::<ChildOf>(mesh.entity).map(ChildOf::parent), Some(parent));
    let mut parts = app.world_mut().query::<&TranslucentDraw>();
    assert_eq!(parts.iter(app.world()).count(), 1, "made once");
    app.world_mut().entity_mut(parent).despawn();
    app.world_mut().resource_mut::<DrawnParticles>().actors.clear();
    app.update();
    assert!(app.world().resource::<ParticleDraws>().actors.is_empty());
}

#[test]
fn stationary_strips_lose_a_distant_siblings_bounds_in_the_same_frame() {
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.add_systems(Update, draw_particles);
    let parent = app.world_mut().spawn(Transform::default()).id();
    let kind = EmitterKind::Strip;
    let props = p2_particles::EmitterProperties { kind, ..Default::default() };
    let strip = [0.0, 10.0, 20.0].map(|x| StripPoint { location: [x, 0.0, 0.0].into(), size: 2.0, color: [255; 4] }).to_vec();
    let shape = EmitterShape { kind, facing: Some(Vec3::Y), ..Default::default() };
    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.born.push(EmitterLook { parent, order: 0, image: Handle::default(), props, name: String::new(), fogless: false });
    drawn.actors.push(DrawnActor { parent, seen: true, mesh_reach: Some((Vec3::splat(900.0), Vec3::splat(950.0))),
        emitters: vec![DrawnEmitter { strip, shape, ..Default::default() }], ..Default::default() });
    let state = |app: &App| {
        let draw = &app.world().resource::<ParticleDraws>().actors[&parent];
        let emitted = draw.emitters[0].mesh.as_ref().unwrap();
        let mesh = app.world().resource::<Assets<Mesh>>().get(&emitted.mesh).unwrap();
        let bounds = app.world().get::<bevy::camera::primitives::Aabb>(emitted.entity).unwrap();
        (emitted.strip_key, draw.drawn_bounds, mesh.get_aabb().unwrap().center, bounds.center, mesh.count_vertices())
    };
    app.update();
    let initial = state(&app);
    assert!(initial.1.unwrap().1.x >= 950.0);
    app.world_mut().resource_mut::<DrawnParticles>().actors[0].mesh_reach = None;
    app.update();
    let after = state(&app);
    assert!(after.0.is_some() && after.0 == initial.0);
    assert!(after.1.unwrap().1.x < 100.0);
    assert!(after.2.abs_diff_eq(after.3, 0.001));
    assert_eq!(after.4, initial.4);
    app.update();
    assert_eq!(state(&app), after);
}

#[test]
fn a_second_look_for_an_emitter_swaps_its_texture_on_the_same_mesh() {
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.init_resource::<Assets<bevy::image::Image>>();
    app.add_systems(Update, draw_particles);
    let parent = app.world_mut().spawn(Transform::default()).id();
    let mut images = app.world_mut().resource_mut::<Assets<bevy::image::Image>>();
    let (first, second) = (images.add(bevy::image::Image::default()), images.add(bevy::image::Image::default()));
    let look = |image| EmitterLook { parent, order: 0, image, props: Default::default(), name: String::new(), fogless: false };
    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.born.push(look(first));
    drawn.actors.push(DrawnActor { parent, ..DrawnActor::default() });
    app.update();
    app.world_mut().resource_mut::<DrawnParticles>().born.push(look(second.clone()));
    app.update();
    let mut parts = app.world_mut().query::<(&TranslucentDraw, &MeshMaterial3d<ParticleMaterial>)>();
    let materials: Vec<_> = parts.iter(app.world()).map(|(_, material)| material.0.clone()).collect();
    assert_eq!(materials.len(), 1, "the same mesh");
    let texture = app.world().resource::<Assets<ParticleMaterial>>().get(&materials[0]).map(|material| material.texture.id());
    assert_eq!(texture, Some(second.id()));
}

#[test]
fn mesh_particles_show_a_pool_slot_each_and_the_spare_slots_hide() {
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.add_systems(Update, draw_particles);
    let parent = app.world_mut().spawn(Transform::default()).id();
    let sections = vec![crate::world::scene::SectionView::textured(Handle::default(), None)];
    app.world_mut().resource_mut::<DrawnParticles>().born_meshes.push(MeshEmitterLook { parent, order: 0, sections, props: Default::default() });
    let particle = p2_particles::MeshParticle { location: [0.0; 3].into(), spin: [0; 3].into(), frame: [0; 3].into(), size: [1.0; 3].into(), color: [255; 4] };
    let mut shown_and_hidden = |count: usize| {
        let meshes = vec![particle; count];
        app.world_mut().resource_mut::<DrawnParticles>().actors = vec![DrawnActor { parent, emitters: vec![DrawnEmitter { meshes, ..Default::default() }], ..Default::default() }];
        app.update();
        let world = app.world_mut();
        let shown = world.query_filtered::<&Visibility, With<PoolSlot>>().iter(world).filter(|&&slot| slot == Visibility::Inherited).count();
        (shown, world.query_filtered::<(), With<PoolSlot>>().iter(world).count() - shown)
    };
    assert_eq!(shown_and_hidden(3), (3, 0));
    assert_eq!(shown_and_hidden(1), (1, 2));
}

#[test]
fn a_mesh_emitter_off_its_mesh_blend_mode_blends_each_section_as_a_sprite_of_its_style() {
    use crate::effects::particle_material::{ParticleShape, particle_blend};
    use p2_particles::{DrawStyle, EmitterProperties};
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.add_systems(Update, draw_particles);
    let parent = app.world_mut().spawn(Transform::default()).id();
    let sections = vec![crate::world::scene::SectionView::textured(Handle::default(), None)];
    let props = || EmitterProperties { use_mesh_blend_mode: false, draw_style: DrawStyle::Darken, ..EmitterProperties::default() };
    app.world_mut().resource_mut::<DrawnParticles>().born_meshes.push(MeshEmitterLook { parent, order: 0, sections, props: props() });
    let particle = p2_particles::MeshParticle { location: [0.0; 3].into(), spin: [0; 3].into(), frame: [0; 3].into(), size: [1.0; 3].into(), color: [255; 4] };
    app.world_mut().resource_mut::<DrawnParticles>().actors = vec![DrawnActor { parent, emitters: vec![DrawnEmitter { meshes: vec![particle], ..Default::default() }], ..Default::default() }];
    app.update();
    let world = app.world_mut();
    assert_eq!(world.query_filtered::<(), (With<PoolSlot>, With<MeshMaterial3d<StandardMaterial>>)>().iter(world).count(), 0);
    let drawn: Vec<_> = world.query_filtered::<&MeshMaterial3d<ParticleMaterial>, With<PoolSlot>>().iter(world).map(|material| material.0.clone()).collect();
    let [drawn] = drawn.as_slice() else { panic!("one section slot, drawn as a particle") };
    let Some(section) = world.resource::<Assets<ParticleMaterial>>().get(drawn) else { panic!("its material") };
    let sprite = ParticleMaterial::new(Handle::default(), &props());
    assert_eq!(particle_blend(section.style), particle_blend(sprite.style));
    assert_eq!(section.params.style, sprite.params.style);
    assert!(matches!(section.shape, ParticleShape::MeshSection { .. }));
}
