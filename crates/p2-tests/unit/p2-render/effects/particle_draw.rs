use super::*;
use bevy::app::Update;
use bevy::material::AlphaMode;
use p2_assets::{Blending, Depth, FinalBlend, FrameBufferBlending, RenderState};
use crate::world::scene::{MaterialImages, SectionView};
use crate::world::view::{SectionMaterial, SwitchedLook, restyle_switched};

#[test]
fn the_born_are_made_once_and_their_draw_state_goes_with_their_parent() {
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.add_systems(Update, draw_particles);
    let parent = app.world_mut().spawn(Transform::default()).id();
    let look = EmitterLook { after_serial: 0, parent, order: 0, image: Handle::default(), props: Default::default(), name: String::new(), fogless: false };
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
    drawn.born.push(EmitterLook { after_serial: 0, parent, order: 0, image: Handle::default(), props, name: String::new(), fogless: false });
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
    let look = |image| EmitterLook { after_serial: 0, parent, order: 0, image, props: Default::default(), name: String::new(), fogless: false };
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
    let look = |order, image| EmitterLook { after_serial: 0, parent, order, image, props: Default::default(), name: String::new(), fogless: false };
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
    let sections = vec![SectionView::textured(Handle::default(), None)];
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
    let sections = vec![SectionView::textured(Handle::default(), None)];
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

#[test]
fn a_mesh_emitter_off_its_mesh_blend_mode_takes_its_sides_from_its_own_flag_alone() {
    use crate::effects::particle_material::ParticleShape;
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.add_systems(Update, draw_particles);
    let emitters = [false, true].map(|render_two_sided| {
        let parent = app.world_mut().spawn(Transform::default()).id();
        let sections = [false, true].map(|two_sided| SectionView { two_sided, ..SectionView::textured(Handle::default(), None) }).into();
        let props = p2_particles::EmitterProperties { use_mesh_blend_mode: false, render_two_sided, ..Default::default() };
        let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
        drawn.born_meshes.push(MeshEmitterLook { parent, order: 0, sections, props });
        drawn.actors.push(burst_actor(parent, &[WHITE]));
        (parent, render_two_sided)
    });
    app.update();
    let world = app.world_mut();
    let mut slots = world.query_filtered::<(&ChildOf, &MeshMaterial3d<ParticleMaterial>), With<PoolSlot>>();
    let materials = world.resource::<Assets<ParticleMaterial>>();
    for (parent, two_sided) in emitters {
        let shapes: Vec<_> = slots.iter(world).filter(|(of, _)| of.parent() == parent).map(|(_, material)| materials.get(&material.0).unwrap().shape).collect();
        assert_eq!(shapes, [ParticleShape::MeshSection { two_sided }; 2]);
    }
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
    let look = |order, image| EmitterLook { after_serial: 0, parent: source, order, image, props: Default::default(), name: String::new(), fogless: false };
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
    let sections = vec![SectionView::textured(Handle::default(), None)];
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
fn live_projector_changes_reach_the_same_sprite_and_its_repeat_without_a_texture_change() {
    let mut app = App::new();
    init_drawing_resources(&mut app);
    app.add_systems(Update, draw_particles);
    let [source, repeat] = [(); 2].map(|()| app.world_mut().spawn(Transform::default()).id());
    let shown = |parent| DrawnActor { parent, seen: true, drawn: true, emitters: vec![sprites_at(0.0)], ..Default::default() };
    let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
    drawn.actors.push(shown(source));
    drawn.repeats.push(DrawnRepeat { source, shown: shown(repeat) });
    let mut previous = None;
    for accepts_projectors in [false, true, false] {
        let props = p2_particles::EmitterProperties { accepts_projectors, ..Default::default() };
        let look = EmitterLook { after_serial: 0, parent: source, order: 0, image: Handle::default(), props, name: String::new(), fogless: false };
        app.world_mut().resource_mut::<DrawnParticles>().born.push(look);
        app.update();
        let draws = app.world().resource::<ParticleDraws>();
        let entities = [source, repeat].map(|parent| {
            let mesh = draws.actors[&parent].emitters[0].mesh.as_ref().unwrap();
            assert_eq!(mesh.look.accepts_projectors, accepts_projectors);
            mesh.entity
        });
        if let Some(old) = previous.replace(entities) {
            assert_eq!(old, entities);
        }
    }
}

#[test]
fn replacing_and_clearing_a_mesh_retires_all_pool_slots_in_both_views() {
    let mut burst = MeshBurst::new(true, glowing_and_plain);
    let source = burst.parent;
    let repeat = burst.app.world_mut().spawn(Transform::default()).id();
    let slots = |app: &mut App| {
        let world = app.world_mut();
        let mut slots = world.query_filtered::<(Entity, &ChildOf, &Mesh3d), With<PoolSlot>>();
        slots.iter(world).map(|(id, parent, mesh)| (id, parent.parent(), mesh.0.id())).collect::<Vec<_>>()
    };
    let mut drawn = burst.app.world_mut().resource_mut::<DrawnParticles>();
    drawn.repeats.push(DrawnRepeat { source, shown: burst_actor(repeat, &[WHITE, WHITE]) });
    burst.show(&[WHITE, WHITE]);
    let old = slots(&mut burst.app);
    assert_eq!(old.len(), 8);
    let mesh = burst.app.world_mut().resource_mut::<Assets<Mesh>>().add(sprite_grid(MIN_QUADS));
    let sections = vec![SectionView { mesh: mesh.clone(), ..burst.sections[0].clone() }];
    let mut drawn = burst.app.world_mut().resource_mut::<DrawnParticles>();
    drawn.repeats[0].shown = burst_actor(repeat, &[WHITE]);
    drawn.born_meshes.push(MeshEmitterLook { parent: source, order: 0, sections, props: Default::default() });
    burst.show(&[WHITE]);
    let new = slots(&mut burst.app);
    assert_eq!(new.len(), 2);
    assert!(old.iter().all(|(id, ..)| burst.app.world().get_entity(*id).is_err()));
    for parent in [source, repeat] {
        assert!(new.iter().any(|&(_, of, handle)| of == parent && handle == mesh.id()));
    }
    burst.app.update();
    assert_eq!(slots(&mut burst.app), new);
    burst.app.world_mut().resource_mut::<DrawnParticles>().cleared.push((source, 0));
    burst.app.update();
    assert!(slots(&mut burst.app).is_empty());
}

#[test]
fn resending_a_mesh_look_to_restore_modern_effects_keeps_the_existing_pool() {
    let mut burst = MeshBurst::new(true, glowing_and_plain);
    burst.show(&[WHITE, ORANGE]);
    let pool = |burst: &MeshBurst| {
        let draws = burst.app.world().resource::<ParticleDraws>();
        let slots = draws.actors[&burst.parent].emitters[0].pool.as_ref().unwrap().slots().collect::<Vec<_>>();
        (slots, burst.ids(burst.parent))
    };
    let previous = pool(&burst);
    let props = p2_particles::EmitterProperties { use_particle_color: true, ..Default::default() };
    let look = MeshEmitterLook { parent: burst.parent, order: 0, sections: burst.sections.clone(), props };
    burst.app.world_mut().resource_mut::<DrawnParticles>().born_meshes.push(look);
    burst.show(&[ORANGE, WHITE]);
    assert_eq!(pool(&burst), previous);
}

#[test]
fn a_slot_can_change_geometry_kind_and_clear_without_disturbing_its_sibling() {
    let mut burst = MeshBurst::new(false, glowing_and_plain);
    let parent = burst.parent;
    let sprite = |order| EmitterLook { after_serial: 0, parent, order, image: burst.texture.clone(), props: Default::default(), name: String::new(), fogless: false };
    let mut drawn = burst.app.world_mut().resource_mut::<DrawnParticles>();
    drawn.born.push(sprite(1));
    let mut actor = burst_actor(parent, &[WHITE]);
    actor.emitters.push(sprites_at(1.0));
    drawn.actors.push(actor);
    burst.app.update();
    let parts = |app: &App| {
        let draws = app.world().resource::<ParticleDraws>();
        let actor = &draws.actors[&parent];
        let first = &actor.emitters[0];
        let slots = first.pool.iter().flat_map(MeshPool::slots).collect::<Vec<_>>();
        (slots, first.mesh.as_ref().map(|mesh| mesh.entity), actor.emitters[1].mesh.as_ref().unwrap().entity)
    };
    let (old, first, sibling) = parts(&burst.app);
    assert_eq!(old.len(), 2);
    assert_eq!(first, None);
    let mut drawn = burst.app.world_mut().resource_mut::<DrawnParticles>();
    drawn.born.push(sprite(0));
    drawn.actors[0].emitters[0] = sprites_at(2.0);
    burst.app.update();
    let (slots, first, kept) = parts(&burst.app);
    assert!(slots.is_empty());
    assert_eq!(kept, sibling);
    assert!(old.iter().all(|id| burst.app.world().get_entity(*id).is_err()));
    let mut drawn = burst.app.world_mut().resource_mut::<DrawnParticles>();
    drawn.cleared.push((parent, 0));
    drawn.actors[0].emitters[0] = DrawnEmitter::default();
    burst.app.update();
    assert_eq!(parts(&burst.app), (vec![], None, sibling));
    assert!(burst.app.world().get_entity(first.unwrap()).is_err());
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
    drawn.born.push(EmitterLook { after_serial: 0, parent: source, order: 0, image: Handle::default(), props: p2_particles::EmitterProperties { kind, ..Default::default() }, name: String::new(), fogless: false });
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

const PALE: [f32; 4] = [0.5, 0.25, 0.75, 0.8];
const DARK: [f32; 4] = [0.1, 0.2, 0.3, 1.0];
const WHITE: [u8; 4] = [255; 4];
const ORANGE: [u8; 4] = [255, 128, 0, 51];
const PALE_IN_ORANGE: [f32; 4] = [0.5, 0.25 * 0.215_860_5, 0.0, 0.8 * 0.2];
const DARK_IN_ORANGE: [f32; 4] = [0.1, 0.2 * 0.215_860_5, 0.0, 0.2];
const LOW_CUTOFF: f32 = 63.5 / 255.0;

fn masked() -> RenderState {
    RenderState { blending: Some(Blending::Masked), alpha_ref: Some(127), depth: Some(Depth { write: true, test: true }), ..Default::default() }
}

fn blended_above_a_cutoff() -> RenderState {
    RenderState { blending: Some(Blending::Alpha), alpha_ref: Some(63), ..Default::default() }
}

fn section_of(texture: &Handle<bevy::image::Image>, tint: [f32; 4], state: RenderState) -> SectionView {
    let images = MaterialImages { image: texture.clone(), state, ..Default::default() };
    SectionView { tint, ..SectionView::textured(Handle::default(), Some(images)) }
}

fn glowing_and_plain(texture: &Handle<bevy::image::Image>, glow: &Handle<bevy::image::Image>) -> Vec<SectionView> {
    let alpha = RenderState { blending: Some(Blending::Alpha), ..Default::default() };
    vec![SectionView { glow: Some(glow.clone()), ..section_of(texture, PALE, alpha) }, section_of(texture, DARK, RenderState::default())]
}

fn solid_glow_and_translucent_face(texture: &Handle<bevy::image::Image>, glow: &Handle<bevy::image::Image>) -> Vec<SectionView> {
    let alpha = RenderState { blending: Some(Blending::Alpha), ..Default::default() };
    vec![SectionView { glow: Some(glow.clone()), ..section_of(texture, PALE, RenderState::default()) }, section_of(texture, DARK, alpha)]
}

fn masked_glow_depth_and_cutoff(texture: &Handle<bevy::image::Image>, glow: &Handle<bevy::image::Image>) -> Vec<SectionView> {
    let over_all = RenderState { depth: Some(Depth { write: false, test: false }), ..Default::default() };
    vec![
        SectionView { glow: Some(glow.clone()), ..section_of(texture, PALE, masked()) },
        section_of(texture, DARK, over_all),
        section_of(texture, PALE, blended_above_a_cutoff()),
    ]
}

fn switched_section(texture: &Handle<bevy::image::Image>, glow: &Handle<bevy::image::Image>) -> Vec<SectionView> {
    let saved = RenderState { switch: Some(1), ..blended_above_a_cutoff() };
    vec![SectionView { glow: Some(glow.clone()), ..section_of(texture, PALE, saved) }]
}

fn burst_actor(parent: Entity, colors: &[[u8; 4]]) -> DrawnActor {
    let meshes = colors
        .iter()
        .map(|&color| p2_particles::MeshParticle { location: [0.0; 3].into(), spin: [0; 3].into(), frame: [0; 3].into(), size: [1.0; 3].into(), color })
        .collect();
    DrawnActor { parent, emitters: vec![DrawnEmitter { meshes, ..Default::default() }], ..Default::default() }
}

struct MeshBurst {
    app: App,
    parent: Entity,
    texture: Handle<bevy::image::Image>,
    sections: Vec<SectionView>,
}

impl MeshBurst {
    fn new(use_particle_color: bool, sections: fn(&Handle<bevy::image::Image>, &Handle<bevy::image::Image>) -> Vec<SectionView>) -> Self {
        use bevy::asset::{AssetApp, AssetPlugin};
        let mut app = App::new();
        app.add_plugins((bevy::app::TaskPoolPlugin::default(), AssetPlugin::default())).init_asset::<StandardMaterial>().init_asset::<BlendedMaterial>();
        init_drawing_resources(&mut app);
        app.init_resource::<Assets<bevy::image::Image>>().add_systems(Update, draw_particles);
        Self::in_app(app, use_particle_color, sections)
    }

    fn in_app(mut app: App, use_particle_color: bool, sections: fn(&Handle<bevy::image::Image>, &Handle<bevy::image::Image>) -> Vec<SectionView>) -> Self {
        let parent = app.world_mut().spawn(Transform::default()).id();
        let mut images = app.world_mut().resource_mut::<Assets<bevy::image::Image>>();
        let [texture, glow] = [(); 2].map(|()| images.add(bevy::image::Image::default()));
        let sections = sections(&texture, &glow);
        let props = p2_particles::EmitterProperties { use_particle_color, ..Default::default() };
        app.world_mut().resource_mut::<DrawnParticles>().born_meshes.push(MeshEmitterLook { parent, order: 0, sections: sections.clone(), props });
        Self { app, parent, texture, sections }
    }

    fn add_emitter(&mut self, props: p2_particles::EmitterProperties) -> Entity {
        let parent = self.app.world_mut().spawn(Transform::default()).id();
        let look = MeshEmitterLook { parent, order: 0, sections: self.sections.clone(), props };
        self.app.world_mut().resource_mut::<DrawnParticles>().born_meshes.push(look);
        parent
    }

    fn show(&mut self, colors: &[[u8; 4]]) {
        self.app.world_mut().resource_mut::<DrawnParticles>().actors = vec![burst_actor(self.parent, colors)];
        self.app.update();
    }

    fn switch(&mut self, now: SectionView) {
        let was = std::mem::replace(&mut self.sections[0], now.clone());
        restyle_switched(self.app.world_mut(), &[(self.texture.id(), SwitchedLook { was, now })].into());
    }

    fn drawn(&self, parent: Entity) -> Vec<SectionMaterial> {
        let world = self.app.world();
        let pool = world.resource::<ParticleDraws>().actors[&parent].emitters[0].pool.as_ref().unwrap();
        pool.slots()
            .map(|entity| {
                let standard = world.get::<MeshMaterial3d<StandardMaterial>>(entity).map(|material| SectionMaterial::Standard(material.0.clone()));
                let blended = world.get::<MeshMaterial3d<BlendedMaterial>>(entity).map(|material| SectionMaterial::Blended(material.0.clone()));
                standard.xor(blended).unwrap()
            })
            .collect()
    }

    fn ids(&self, parent: Entity) -> Vec<bevy::asset::UntypedAssetId> {
        self.drawn(parent).iter().map(SectionMaterial::id).collect()
    }

    fn standard(&self, material: &SectionMaterial) -> &StandardMaterial {
        let world = self.app.world();
        match material {
            SectionMaterial::Standard(handle) => world.resource::<Assets<StandardMaterial>>().get(handle).unwrap(),
            SectionMaterial::Blended(handle) => &world.resource::<Assets<BlendedMaterial>>().get(handle).unwrap().base,
            _ => panic!("a flat material"),
        }
    }

    fn blend_cutoff_and_sides(&self, material: &SectionMaterial) -> (AlphaMode, f32, bool) {
        let base = self.standard(material);
        assert_eq!(base.double_sided, base.cull_mode.is_none());
        let cutoff = match material {
            SectionMaterial::Blended(handle) => self.app.world().resource::<Assets<BlendedMaterial>>().get(handle).unwrap().extension.layers.blend_cutoff,
            _ => 0.0,
        };
        (base.alpha_mode, cutoff, base.double_sided)
    }

    fn stored(&self) -> (usize, usize) {
        let world = self.app.world();
        (world.resource::<Assets<StandardMaterial>>().len(), world.resource::<Assets<BlendedMaterial>>().len())
    }

    fn assert_colors(&self, parent: Entity, expected: &[[f32; 4]]) {
        let colors: Vec<_> = self.drawn(parent).iter().map(|material| self.standard(material).base_color.to_linear()).map(|color| [color.red, color.green, color.blue, color.alpha]).collect();
        assert_eq!(colors.len(), expected.len());
        assert!(colors.iter().flatten().zip(expected.iter().flatten()).all(|(drawn, wanted)| (drawn - wanted).abs() < 1e-5), "{colors:?} instead of {expected:?}");
    }

    fn rewritten<M: bevy::asset::Asset>(&mut self) -> usize {
        use bevy::asset::AssetEvent;
        use bevy::ecs::message::Messages;
        let mut events = self.app.world_mut().resource_mut::<Messages<AssetEvent<M>>>();
        events.drain().filter(|event| matches!(event, AssetEvent::Modified { .. })).count()
    }
}

#[test]
fn mesh_particles_share_each_sections_own_tint_blending_and_glow_image() {
    use bevy::color::LinearRgba;
    let mut burst = MeshBurst::new(false, glowing_and_plain);
    burst.show(&[ORANGE, WHITE]);
    burst.assert_colors(burst.parent, &[PALE, DARK, PALE, DARK]);
    let ids = burst.ids(burst.parent);
    assert_eq!(ids[..2], ids[2..], "one material a section");
    assert_eq!(burst.stored(), (1, 1));
    let drawn = burst.drawn(burst.parent);
    let [pale, dark] = [&drawn[0], &drawn[1]].map(|material| burst.standard(material));
    for section in [pale, dark] {
        assert_eq!(section.base_color_texture.as_ref(), Some(&burst.texture));
        assert!(section.unlit);
    }
    assert_eq!((pale.alpha_mode, pale.emissive, &pale.emissive_texture), (AlphaMode::Blend, LinearRgba::WHITE, &burst.sections[0].glow));
    assert_eq!((dark.alpha_mode, dark.emissive, &dark.emissive_texture), (AlphaMode::Opaque, LinearRgba::BLACK, &None));
}

#[test]
fn mesh_particles_keep_masked_glow_depth_state_and_blend_cutoffs_when_shared_and_when_tinted() {
    use crate::world::blended::OpaqueDecals;
    use AlphaMode::{Blend, Mask, Opaque};
    for (use_particle_color, colors, materials, looks) in [
        (false, [PALE, DARK, PALE, PALE, DARK, PALE], 3, [(Mask(0.5), 0.0, false), (Opaque, 0.0, false), (Blend, LOW_CUTOFF, false)]),
        (true, [PALE_IN_ORANGE, DARK_IN_ORANGE, PALE_IN_ORANGE, PALE, DARK, PALE], 6, [(Blend, 0.5, true), (Blend, 0.0, true), (Blend, LOW_CUTOFF, true)]),
    ] {
        let mut burst = MeshBurst::new(use_particle_color, masked_glow_depth_and_cutoff);
        burst.show(&[ORANGE, WHITE]);
        burst.assert_colors(burst.parent, &colors);
        let ids: std::collections::HashSet<_> = burst.ids(burst.parent).into_iter().collect();
        assert_eq!(ids.len(), materials);
        for (material, (section, look)) in burst.drawn(burst.parent).iter().zip(burst.sections.iter().zip(&looks).cycle()) {
            let SectionMaterial::Blended(handle) = material else { panic!("a layered section") };
            let drawn = burst.app.world().resource::<Assets<BlendedMaterial>>().get(handle).unwrap();
            let mut layers = OpaqueDecals::new(&section.layers).layers;
            layers.blend_cutoff = look.1;
            assert_eq!(burst.blend_cutoff_and_sides(material), *look);
            assert_eq!(drawn.extension.layers, layers);
            assert_eq!(drawn.extension.pass, section.layers.pass);
            assert_eq!((&drawn.base.emissive_texture, &drawn.base.base_color_texture), (&section.glow, &section.texture));
        }
    }
}

#[test]
fn mesh_particles_born_after_a_switch_draw_its_present_choice() {
    use bevy::color::LinearRgba;
    use crate::world::blended::OpaqueDecals;
    for (use_particle_color, colors, look) in [
        (false, [DARK, DARK], (AlphaMode::Mask(0.5), 0.0, true)),
        (true, [DARK_IN_ORANGE, DARK], (AlphaMode::Blend, 0.5, true)),
    ] {
        let mut burst = MeshBurst::new(use_particle_color, switched_section);
        let glow = burst.app.world_mut().resource_mut::<Assets<bevy::image::Image>>().add(bevy::image::Image::default());
        let state = RenderState { switch: Some(1), two_sided: true, depth: Some(Depth { write: false, test: false }), ..masked() };
        let now = SectionView { glow: Some(glow), ..section_of(&Handle::default(), DARK, state) };
        burst.switch(now.clone());
        burst.show(&[ORANGE, WHITE]);
        burst.assert_colors(burst.parent, &colors);
        for material in burst.drawn(burst.parent) {
            let SectionMaterial::Blended(handle) = &material else { panic!("a layered section") };
            let drawn = burst.app.world().resource::<Assets<BlendedMaterial>>().get(handle).unwrap();
            let mut layers = OpaqueDecals::new(&now.layers).layers;
            layers.blend_cutoff = look.1;
            assert_eq!(burst.blend_cutoff_and_sides(&material), look);
            assert_eq!(drawn.extension.layers, layers);
            assert_eq!(drawn.extension.pass, now.layers.pass);
            assert_eq!((drawn.base.emissive, &drawn.base.emissive_texture), (LinearRgba::WHITE, &now.glow));
            assert_eq!(drawn.base.base_color_texture.as_ref(), Some(&burst.texture));
        }
    }
}

#[test]
fn mesh_blend_mode_takes_its_sides_from_the_present_choice_and_never_from_the_emitter() {
    for born in 0..4 {
        let mut burst = MeshBurst::new(false, switched_section);
        let flagged = burst.add_emitter(p2_particles::EmitterProperties { render_two_sided: true, use_particle_color: false, ..Default::default() });
        let parents = [burst.parent, flagged];
        for (step, two_sided) in [false, true, false, true].into_iter().enumerate() {
            if step > 0 {
                let now = SectionView { two_sided, ..burst.sections[0].clone() };
                burst.switch(now);
            }
            if step < born {
                continue;
            }
            burst.app.world_mut().resource_mut::<DrawnParticles>().actors = parents.map(|parent| burst_actor(parent, &[WHITE])).into();
            burst.app.update();
            let sides = parents.map(|parent| {
                let materials = burst.drawn(parent);
                let [material] = materials.as_slice() else { panic!("one section") };
                let drawn = burst.standard(material);
                (drawn.double_sided, drawn.cull_mode.is_none())
            });
            assert_eq!(sides, [(two_sided, two_sided); 2], "born at {born}, step {step}");
        }
    }
}

#[test]
fn a_fogless_mesh_emitter_leaves_fog_on_another_emitter_of_the_same_sections() {
    for use_particle_color in [false, true] {
        let mut burst = MeshBurst::new(use_particle_color, glowing_and_plain);
        let fogless = burst.add_emitter(p2_particles::EmitterProperties { use_particle_color, disable_fogging: true, ..Default::default() });
        let parents = [burst.parent, fogless];
        burst.app.world_mut().resource_mut::<DrawnParticles>().actors = parents.map(|parent| burst_actor(parent, &[WHITE])).into();
        burst.app.update();
        let fogged = parents.map(|parent| burst.drawn(parent).iter().map(|material| burst.standard(material).fog_enabled).collect::<Vec<_>>());
        assert_eq!(fogged, [vec![true; 2], vec![false; 2]], "particle colour {use_particle_color}");
    }
}

#[test]
fn mesh_particles_keep_their_emitters_fog_through_switches_and_in_retained_slots() {
    for (use_particle_color, born) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
        let mut burst = MeshBurst::new(use_particle_color, switched_section);
        let [fogless, neighbour] = [true, false].map(|disable_fogging| burst.add_emitter(p2_particles::EmitterProperties { use_particle_color, disable_fogging, ..Default::default() }));
        let parents = [burst.parent, fogless, neighbour];
        let glow = burst.sections[0].glow.clone();
        let mut slots = 0;
        for (step, count) in [2, 1, 3].into_iter().enumerate() {
            if step > 0 {
                let now = SectionView { glow: glow.clone().filter(|_| step % 2 == 0), ..burst.sections[0].clone() };
                burst.switch(now);
            }
            if step < born {
                continue;
            }
            slots = slots.max(count);
            burst.app.world_mut().resource_mut::<DrawnParticles>().actors = parents.map(|parent| burst_actor(parent, &vec![ORANGE; count])).into();
            burst.app.update();
            for (parent, fogged) in parents.into_iter().zip([true, false, true]) {
                let looks: Vec<_> = burst.drawn(parent).iter().map(|material| burst.standard(material)).map(|drawn| (drawn.fog_enabled, drawn.emissive_texture.clone())).collect();
                assert_eq!(looks, vec![(fogged, burst.sections[0].glow.clone()); slots], "particle colour {use_particle_color}, born at {born}, step {step}");
            }
            if !use_particle_color {
                assert_eq!(burst.ids(burst.parent), burst.ids(neighbour), "equal emitters share a material");
            }
        }
    }
}

#[test]
fn a_fogless_mesh_emitter_off_its_mesh_blend_mode_leaves_fog_on_its_neighbours() {
    let mut burst = MeshBurst::new(false, glowing_and_plain);
    let parents = [false, true, false].map(|disable_fogging| burst.add_emitter(p2_particles::EmitterProperties { use_mesh_blend_mode: false, disable_fogging, ..Default::default() }));
    burst.app.world_mut().resource_mut::<DrawnParticles>().actors = parents.map(|parent| burst_actor(parent, &[WHITE])).into();
    burst.app.update();
    let world = burst.app.world();
    let (draws, materials) = (world.resource::<ParticleDraws>(), world.resource::<Assets<ParticleMaterial>>());
    let fogged = parents.map(|parent| {
        let pool = draws.actors[&parent].emitters[0].pool.as_ref().unwrap();
        pool.slots().map(|slot| materials.get(&world.get::<MeshMaterial3d<ParticleMaterial>>(slot).unwrap().0).unwrap().params.fogged).collect::<Vec<_>>()
    });
    assert_eq!(fogged, [vec![1; 2], vec![0; 2], vec![1; 2]]);
}

#[test]
fn a_tinted_emitter_blends_both_sides_until_a_final_blend_sets_its_own() {
    use AlphaMode::{Add, Blend, Mask, Opaque};
    let last = FinalBlend { blending: FrameBufferBlending::Translucent, alpha_ref: Some(127) };
    let additive = RenderState { blending: Some(Blending::Additive), alpha_ref: last.alpha_ref, final_blend: Some(last), ..Default::default() };
    let steps = [
        (RenderState::default(), (Opaque, 0.0, false), (Blend, 0.0, true)),
        (additive, (Add, 0.5, false), (Add, 0.5, false)),
        (masked(), (Mask(0.5), 0.0, false), (Blend, 0.5, true)),
        (RenderState::default(), (Opaque, 0.0, false), (Blend, 0.0, true)),
    ];
    for born in 0..steps.len() {
        let mut burst = MeshBurst::new(false, |texture, _| vec![section_of(texture, DARK, RenderState { switch: Some(1), ..Default::default() })]);
        let tinted = burst.add_emitter(p2_particles::EmitterProperties { use_particle_color: true, ..Default::default() });
        let parents = [burst.parent, tinted];
        for (step, (state, shared_look, tinted_look)) in steps.iter().enumerate() {
            if step > 0 {
                let now = section_of(&burst.texture, DARK, state.clone());
                burst.switch(now);
            }
            if step < born {
                continue;
            }
            let colors = vec![ORANGE; step + 1];
            burst.app.world_mut().resource_mut::<DrawnParticles>().actors = parents.map(|parent| burst_actor(parent, &colors)).into();
            burst.app.update();
            for (parent, look) in parents.into_iter().zip([shared_look, tinted_look]) {
                let looks: Vec<_> = burst.drawn(parent).iter().map(|material| burst.blend_cutoff_and_sides(material)).collect();
                assert_eq!(looks, vec![*look; step + 1], "born at {born}, step {step}");
            }
        }
    }
}

#[test]
fn a_particles_colour_multiplies_the_tint_of_each_section_it_draws() {
    let mut burst = MeshBurst::new(true, solid_glow_and_translucent_face);
    burst.show(&[ORANGE, WHITE]);
    burst.assert_colors(burst.parent, &[PALE_IN_ORANGE, DARK_IN_ORANGE, PALE, DARK]);
    let ids = burst.ids(burst.parent);
    let drawn = burst.drawn(burst.parent);
    for pair in drawn.as_chunks::<2>().0 {
        let [SectionMaterial::Blended(handle), SectionMaterial::Standard(_)] = pair else { panic!("only the solid glow needs a depth override") };
        let glow = burst.app.world().resource::<Assets<BlendedMaterial>>().get(handle).unwrap();
        assert_eq!(glow.extension.pass.depth_write, Some(true));
        assert_eq!(glow.base.emissive_texture, burst.sections[0].glow);
        assert!(pair.iter().all(|material| burst.standard(material).alpha_mode == AlphaMode::Blend));
    }

    burst.show(&[WHITE, ORANGE]);
    burst.assert_colors(burst.parent, &[PALE, DARK, PALE_IN_ORANGE, DARK_IN_ORANGE]);
    assert_eq!(burst.ids(burst.parent), ids, "the slots keep their materials");

    assert!(burst.rewritten::<StandardMaterial>() > 0 && burst.rewritten::<BlendedMaterial>() > 0);
    burst.show(&[WHITE, ORANGE]);
    assert_eq!((burst.rewritten::<StandardMaterial>(), burst.rewritten::<BlendedMaterial>()), (0, 0), "an unchanged colour writes nothing");
}

#[test]
fn a_particle_modulates_the_animated_section_and_keeps_its_uv_motion() {
    use p2_assets::{Fade, FadeKind, FadeLayer, UvModifier};
    use bevy::time::{Time, TimeUpdateStrategy};
    const FADE: FadeLayer = FadeLayer {
        fade: Fade { color1: [255; 4], color2: [0; 4], period: 1.0, phase: 0.0, kind: FadeKind::Linear },
        outer: None,
    };
    let mut app = crate::world::view::tests::view_app();
    crate::modern::add_modern_flags(&mut app);
    app.insert_resource(TimeUpdateStrategy::ManualDuration(std::time::Duration::from_millis(100)));
    let mut burst = MeshBurst::in_app(app, true, |texture, glow| {
        let mut sections = glowing_and_plain(texture, glow);
        for section in &mut sections {
            section.layers.fade = Some(FADE);
            section.uv = vec![UvModifier::Panner { direction: [1.0, 0.0], rate: 1.0 }];
        }
        sections
    });
    burst.show(&[ORANGE, WHITE]);
    for _ in 0..3 {
        burst.show(&[ORANGE, WHITE]);
        let seconds = burst.app.world().resource::<Time>().elapsed_secs_f64();
        assert!(seconds > 0.0);
        let faded = crate::world::scene::linear_tint(Some(FADE.color(seconds)));
        let [r, g, _, a] = faded;
        let in_orange = [r, g * 0.215_860_5, 0.0, a * 0.2];
        burst.assert_colors(burst.parent, &[in_orange, in_orange, faded, faded]);
        for material in burst.drawn(burst.parent) {
            assert!((burst.standard(&material).uv_transform.translation.x - seconds as f32).abs() < 1e-5);
        }
    }
}

#[test]
fn a_repeat_tints_its_own_copies_of_each_section() {
    let mut burst = MeshBurst::new(true, solid_glow_and_translucent_face);
    let repeat = burst.app.world_mut().spawn(Transform::default()).id();
    burst.app.world_mut().resource_mut::<DrawnParticles>().repeats.push(DrawnRepeat { source: burst.parent, shown: burst_actor(repeat, &[WHITE]) });
    burst.show(&[ORANGE]);
    burst.assert_colors(burst.parent, &[PALE_IN_ORANGE, DARK_IN_ORANGE]);
    burst.assert_colors(repeat, &[PALE, DARK]);
    assert_eq!(burst.stored(), (3, 3), "a shared material and two copies of each section");
}

#[test]
fn tinted_copies_go_with_their_actor_and_shared_materials_with_the_level() {
    let mut burst = MeshBurst::new(true, solid_glow_and_translucent_face);
    burst.show(&[ORANGE, WHITE]);
    assert_eq!(burst.stored(), (3, 3));
    burst.app.world_mut().entity_mut(burst.parent).despawn();
    burst.app.world_mut().resource_mut::<DrawnParticles>().actors.clear();
    burst.app.update();
    burst.app.update();
    assert_eq!(burst.stored(), (1, 1), "the shared materials");
    burst.app.world_mut().resource_mut::<DrawnParticles>().level += 1;
    burst.app.update();
    burst.app.update();
    assert_eq!(burst.stored(), (0, 0));
}
