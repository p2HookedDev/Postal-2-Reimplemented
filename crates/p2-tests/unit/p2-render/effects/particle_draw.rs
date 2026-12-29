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
fn only_an_emitter_born_on_an_overlay_starts_with_its_slot_and_both_return_to_the_world() {
    use crate::world::components::FIRST_OVERLAY_LAYER;
    use bevy::camera::visibility::RenderLayers;
    const SLOT: usize = 3;
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.init_resource::<Assets<bevy::image::Image>>();
    app.add_systems(Update, draw_particles);
    let parent = app.world_mut().spawn(Transform::default()).id();
    let retexture = app.world_mut().resource_mut::<Assets<bevy::image::Image>>().add(bevy::image::Image::default());
    let look = |order, image| EmitterLook { parent, order, image, props: Default::default(), name: String::new(), fogless: false };
    let meshes = |app: &App| -> Vec<Entity> {
        let emitters = &app.world().resource::<ParticleDraws>().actors[&parent].emitters;
        emitters.iter().filter_map(|draw| draw.mesh.as_ref()).map(|mesh| mesh.entity).collect()
    };
    let placed = |app: &App, entity| (app.world().get::<OverlaySlot>(entity).map(|at| at.0), app.world().get::<RenderLayers>(entity).cloned());
    let in_overlay = (Some(Some(SLOT)), Some(RenderLayers::layer(FIRST_OVERLAY_LAYER + SLOT)));

    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.born.push(look(0, Handle::default()));
    drawn.actors.push(DrawnActor { parent, ..DrawnActor::default() });
    app.update();
    let [first] = meshes(&app)[..] else { panic!("one emitter mesh") };
    assert_eq!(placed(&app, first), (None, None), "born in the world");

    app.world_mut().resource_mut::<DrawnParticles>().actors[0].overlay = Some(SLOT);
    app.update();
    assert_eq!(placed(&app, first), in_overlay);

    app.world_mut().resource_mut::<DrawnParticles>().born.push(look(1, Handle::default()));
    app.update();
    let [kept, late] = meshes(&app)[..] else { panic!("two emitter meshes") };
    assert_eq!(kept, first);
    assert_eq!(placed(&app, first), in_overlay);
    assert_eq!(placed(&app, late), in_overlay, "the late emitter");

    app.world_mut().resource_mut::<DrawnParticles>().born.push(look(1, retexture));
    app.update();
    assert_eq!(meshes(&app), [first, late], "a new texture keeps the mesh");
    assert_eq!(placed(&app, late), in_overlay, "the retextured emitter");

    app.world_mut().resource_mut::<DrawnParticles>().actors[0].overlay = None;
    app.update();
    for entity in [first, late] {
        assert_eq!(placed(&app, entity), (Some(None), Some(RenderLayers::default())), "back in the world");
    }

    app.world_mut().resource_mut::<DrawnParticles>().born.push(look(2, Handle::default()));
    app.update();
    let [_, _, newest] = meshes(&app)[..] else { panic!("three emitter meshes") };
    assert_eq!(placed(&app, newest), (None, None), "born after the return");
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

fn sprites_at(x: f32) -> DrawnEmitter {
    let at = [x, 0.0, 0.0].into();
    let sprite = p2_particles::SpriteParticle {
        location: at, previous: at, size: [2.0; 2], up: [0.0, 0.0, 2.0].into(), right: [0.0, 2.0, 0.0].into(), color: [255; 4], uv: [0.0, 0.0, 1.0, 1.0], blend: None, serial: 1,
    };
    DrawnEmitter { sprites: vec![sprite], ..Default::default() }
}

#[test]
fn a_repeat_takes_its_sources_looks_onto_its_own_overlay() {
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.init_resource::<Assets<bevy::image::Image>>();
    app.add_systems(Update, draw_particles);
    let [source, repeat] = [(); 2].map(|()| app.world_mut().spawn(Transform::default()).id());
    let mut images = app.world_mut().resource_mut::<Assets<bevy::image::Image>>();
    let [first, second] = [(); 2].map(|()| images.add(bevy::image::Image::default()));
    let look = |order, image| EmitterLook { parent: source, order, image, props: Default::default(), name: String::new(), fogless: false };
    let shown = |parent, overlay, x| DrawnActor { parent, seen: true, drawn: true, overlay: Some(overlay), emitters: vec![sprites_at(x), sprites_at(x)], ..Default::default() };
    let parts = |app: &App, parent: Entity| -> Vec<_> {
        let world = app.world();
        world.resource::<ParticleDraws>().actors[&parent].emitters.iter().map(|draw| {
            let entity = draw.mesh.as_ref().unwrap().entity;
            assert_eq!(world.get::<ChildOf>(entity).map(ChildOf::parent), Some(parent));
            let material = world.get::<MeshMaterial3d<ParticleMaterial>>(entity).unwrap().0.id();
            (entity, material, world.get::<OverlaySlot>(entity).unwrap().0, *world.get::<Visibility>(entity).unwrap(), world.get::<Transform>(entity).unwrap().translation.x)
        }).collect()
    };

    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.born.push(look(0, first));
    drawn.actors.push(shown(source, 1, 0.0));
    drawn.repeats.push(DrawnRepeat { source, shown: shown(repeat, 2, 50.0) });
    app.update();
    let [original] = parts(&app, source)[..] else { panic!("one emitter") };
    let [copy] = parts(&app, repeat)[..] else { panic!("one emitter") };
    assert_ne!(original.0, copy.0);
    assert_eq!(original.1, copy.1, "one material");
    assert_eq!((original.2, original.3, original.4), (Some(1), Visibility::Inherited, 0.0));
    assert_eq!((copy.2, copy.3, copy.4), (Some(2), Visibility::Inherited, 50.0));
    assert_eq!(app.world().resource::<ParticleDraws>().records.len(), 4, "a header and a sprite each");

    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.born.extend([look(0, second.clone()), look(1, second)]);
    app.update();
    let (originals, copies) = (parts(&app, source), parts(&app, repeat));
    assert_eq!((originals.len(), copies.len()), (2, 2), "the late emitter");
    assert_eq!((originals[0].0, copies[0].0), (original.0, copy.0), "a new texture keeps the mesh");
    assert_ne!(copies[0].1, copy.1);
    for (original, copy) in originals.iter().zip(&copies) {
        assert_eq!(original.1, copy.1);
        assert_eq!((copy.2, copy.3, copy.4), (Some(2), Visibility::Inherited, 50.0));
    }

    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.repeats[0].shown = DrawnActor { parent: repeat, emitters: vec![DrawnEmitter::default(), DrawnEmitter::default()], ..Default::default() };
    app.update();
    assert!(parts(&app, repeat).iter().all(|part| part.3 == Visibility::Hidden));
    assert_eq!(parts(&app, source), originals);

    app.world_mut().resource_mut::<DrawnParticles>().repeats.clear();
    app.world_mut().entity_mut(repeat).despawn();
    app.update();
    assert_eq!(app.world().resource::<ParticleDraws>().actors.len(), 1);
    assert!(copies.iter().all(|copy| app.world().get_entity(copy.0).is_err()));
    assert_eq!(parts(&app, source), originals);
}

#[test]
fn a_repeat_places_its_own_mesh_particles() {
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.add_systems(Update, draw_particles);
    let [source, repeat] = [(); 2].map(|()| app.world_mut().spawn(Transform::default()).id());
    let sections = vec![crate::world::scene::SectionView::textured(Handle::default(), None)];
    let shown = |parent, x: f32, count| {
        let particle = p2_particles::MeshParticle { location: [x, 0.0, 0.0].into(), spin: [0; 3].into(), frame: [0; 3].into(), size: [1.0; 3].into(), color: [255; 4] };
        DrawnActor { parent, seen: true, emitters: vec![DrawnEmitter { meshes: vec![particle; count], ..Default::default() }], ..Default::default() }
    };
    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.born_meshes.push(MeshEmitterLook { parent: source, order: 0, sections, props: Default::default() });
    drawn.actors.push(shown(source, 0.0, 2));
    drawn.repeats.push(DrawnRepeat { source, shown: shown(repeat, 50.0, 2) });
    let placed = |app: &mut App, parent: Entity| -> Vec<_> {
        let world = app.world_mut();
        let mut slots = world.query_filtered::<(&ChildOf, &Transform, &Visibility, &MeshMaterial3d<StandardMaterial>), With<PoolSlot>>();
        slots.iter(world).filter(|(of, ..)| of.parent() == parent).map(|(_, at, visibility, material)| (at.translation.x, *visibility, material.0.id())).collect()
    };
    app.update();
    let (originals, copies) = (placed(&mut app, source), placed(&mut app, repeat));
    assert_eq!((originals.len(), copies.len()), (2, 2));
    assert!(originals.iter().all(|slot| slot.0 == 0.0 && slot.1 == Visibility::Inherited));
    assert!(copies.iter().all(|slot| slot.0 == 50.0 && slot.1 == Visibility::Inherited && slot.2 == originals[0].2));
    app.world_mut().resource_mut::<DrawnParticles>().repeats[0].shown = shown(repeat, 50.0, 0);
    app.update();
    assert!(placed(&mut app, repeat).iter().all(|slot| slot.1 == Visibility::Hidden));
    assert_eq!(placed(&mut app, source), originals);
}

#[test]
fn a_strip_turns_to_the_eye_of_its_own_draw() {
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.add_systems(Update, draw_particles);
    let [source, repeat] = [(); 2].map(|()| app.world_mut().spawn(Transform::default()).id());
    let kind = EmitterKind::Strip;
    let shown = |parent, eye| {
        let strip = [0.0, 10.0, 20.0].map(|x| StripPoint { location: [x, 0.0, 0.0].into(), size: 2.0, color: [255; 4] }).to_vec();
        DrawnActor { parent, seen: true, eye, emitters: vec![DrawnEmitter { strip, shape: EmitterShape { kind, ..Default::default() }, ..Default::default() }], ..Default::default() }
    };
    let above = Vec3::new(10.0, 0.0, 100.0);
    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.eye = above;
    drawn.born.push(EmitterLook { parent: source, order: 0, image: Handle::default(), props: p2_particles::EmitterProperties { kind, ..Default::default() }, name: String::new(), fogless: false });
    drawn.actors.push(shown(source, None));
    drawn.repeats.push(DrawnRepeat { source, shown: shown(repeat, Some(Vec3::new(10.0, 100.0, 0.0))) });
    let corners = |app: &App, parent: Entity| {
        let mesh = &app.world().resource::<ParticleDraws>().actors[&parent].emitters[0].mesh.as_ref().unwrap().mesh;
        app.world().resource::<Assets<Mesh>>().get(mesh).unwrap().attribute(Mesh::ATTRIBUTE_POSITION).unwrap().as_float3().unwrap().to_vec()
    };
    app.update();
    assert!(!corners(&app, source).is_empty());
    assert_ne!(corners(&app, source), corners(&app, repeat));
    app.world_mut().resource_mut::<DrawnParticles>().repeats[0].shown = shown(repeat, Some(above));
    app.update();
    assert_eq!(corners(&app, source), corners(&app, repeat));
}
