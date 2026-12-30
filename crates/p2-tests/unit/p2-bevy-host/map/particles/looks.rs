use super::*;
use crate::emitter_changes::{ChildChange, EmitterBatch};
use p2_particles::{DrawStyle, EmitterProperties, EmitterSettings, FirstUpdate};

fn look_edits(actor: ObjectId, children: Vec<(ObjectId, (EmitterProperties, Option<String>))>) -> Vec<EmitterBatch> {
    let children = children.into_iter().map(|(object, (props, path))| ChildChange { index: 0, object, props, path }).collect();
    vec![EmitterBatch { actor, slots: None, children }]
}

fn pool(kind: EmitterKind) -> (Particles, ObjectId, ObjectId) {
    let (parent, child) = (ObjectId::from_index(1), ObjectId::from_index(2));
    let props = EmitterProperties { kind, automatic_initial_spawning: false, ..Default::default() };
    let mut simulation = Emitter::new(EmitterSettings::default(), vec![props], 1);
    simulation.spawn_one(0, Vector::ZERO, FirstUpdate::Run);
    let draw = EmitterDraw { path: Some("Effects.First".into()), ..Default::default() };
    let mut actor = particle_actor(parent, Entity::PLACEHOLDER, simulation, vec![draw]);
    actor.objects.push(child);
    let mut particles = Particles { actors: vec![actor], ..Default::default() };
    particles.index_particle_emitters(0);
    (particles, parent, child)
}

#[test]
fn live_emitter_slots_move_their_particles_disabled_edges_and_draws_together() {
    let (mut particles, actor, old) = pool(EmitterKind::Sprite);
    let new = ObjectId::from_index(3);
    particles.actors[0].liquid = Some(LiquidRole::Trail);
    let sources = |p: &ParticleActor| {
        let mut slot = DrawnActor::default();
        fill_draw_buffers(p, &mut slot, p.turn.seen, p2_particles::View::default());
        slot.emitters.iter().map(|e| e.source.unwrap()).collect::<Vec<_>>()
    };
    let disabled = |p: &ParticleActor| p.simulation.emitters().iter().map(|e| e.props().disabled).collect::<Vec<_>>();
    let original = particles.actors[0].simulation.emitters()[0].props().clone();
    let props = EmitterProperties { disabled: true, add_location_from_other_emitter: Some(2), ..original.clone() };
    let layout = |order: Vec<Option<ObjectId>>| {
        let (objects, slots) = EmitterSlots::collect(order.into_iter());
        let children = objects.into_iter().enumerate().map(|(index, id)| {
            let (properties, path) = if id == old { (&original, "A") } else { (&props, "B") };
            ChildChange { index, object: id, props: properties.clone(), path: Some(path.to_owned()) }
        }).collect();
        EmitterBatch { actor, slots: Some(slots), children }
    };
    let show = |particles: &mut Particles| {
        particles.resolve_looks(&mut SpawnedActors::default(), &Assets::default(), |_, _| Some(Handle::default()), |_, _| unreachable!());
        let mut drawn = DrawnParticles::default();
        particles.publish_changes(&mut drawn);
        drawn
    };
    particles.actors[0].removal = Removal::Asked;
    particles.actors[0].bounds = Some((Vec3::ZERO, Vec3::ONE));
    particles.change_looks(vec![layout(vec![Some(new), None, Some(old)])], vec![]);
    let p = &mut particles.actors[0];
    assert!(p.removal == Removal::Running && p.bounds.is_none());
    assert_eq!(p.objects, [new, old]);
    assert_eq!(sources(p), [1, 0]);
    assert_eq!(disabled(p), [true, false]);
    assert_eq!(p.simulation.emitters()[0].props().add_location_from_other_emitter, Some(1));
    assert_eq!(p.simulation.emitters()[1].live_particles(), 1);
    let reports = emitter_report(p, Vec::new());
    assert!(reports.emitters.iter().map(|child| child.emitter).eq([new, old]));
    assert_eq!(particles.particle_emitter(old).unwrap().1, 1);
    let drawn = show(&mut particles);
    assert_eq!(drawn.cleared, [(Entity::PLACEHOLDER, 0)]);
    assert_eq!(drawn.born.iter().map(|look| (look.order, look.name.as_str(), look.after_serial)).collect::<Vec<_>>(), [(0, "B", 0), (1, "A", 1)]);
    particles.change_looks(vec![layout(vec![Some(new), Some(old), None])], vec![]);
    assert_eq!(particles.actors[0].simulation.emitters()[0].props().add_location_from_other_emitter, None);
    assert!(particles.look_updates.is_empty());
    particles.change_looks(vec![layout(vec![Some(old), Some(new)])], vec![]);
    let p = &mut particles.actors[0];
    assert_eq!(disabled(p), [false, true]);
    assert_eq!(sources(p), [0, 1]);
    sync_disabled(p, &[true, false].map(|disabled| crate::actors::EmitterDisabled { disabled, revision: 0 }));
    assert_eq!(disabled(p), [true, false]);
    assert_eq!(particles.particle_emitter(new).unwrap().1, 1);
    let drawn = show(&mut particles);
    assert_eq!(drawn.cleared.len(), 2);
    assert_eq!(drawn.born[0].after_serial, 1);
    particles.change_looks(vec![layout(vec![Some(new)]), layout(vec![])], vec![]);
    assert!(particles.particle_emitter(new).is_none() && particles.particle_emitter(old).is_none());
    assert!(particles.actors[0].draws.is_empty());
    let drawn = show(&mut particles);
    assert!(drawn.born.is_empty() && drawn.born_meshes.is_empty());
    assert!(drawn.cleared.contains(&(Entity::PLACEHOLDER, 0)) && drawn.cleared.contains(&(Entity::PLACEHOLDER, 1)));
    particles.change_looks(vec![layout(vec![Some(old)])], vec![]);
    let drawn = show(&mut particles);
    assert_eq!(drawn.born[0].after_serial, 0);
    assert_eq!(sources(&particles.actors[0]), [2]);
    assert_eq!(particles.actors[0].simulation.emitters()[0].live_particles(), 0);
}

#[test]
fn enabling_gpu_particles_republishes_existing_looks_once_at_the_previous_serial() {
    use p2_host::settings::{MODERN_GPU_PARTICLES, MODERN_GRAPHICS, Settings};
    let (mut particles, actor, _) = pool(EmitterKind::Sprite);
    for (mode, level, restore) in [
        ("False", "5", false), ("True", "0", false), ("True", "5", true), ("True", "7", false),
        ("True", "0", false), ("True", "3", true), ("False", "3", false), ("True", "3", true),
    ] {
        let settings = Settings::read(|key| match key {
            MODERN_GRAPHICS => mode.to_owned(),
            MODERN_GPU_PARTICLES => level.to_owned(),
            _ => String::new(),
        });
        particles.follow_gpu_particles(Some(&settings));
        if restore {
            assert_eq!(particles.look_updates, [(actor, 0)]);
        } else {
            assert!(particles.look_updates.is_empty());
        }
        particles.resolve_looks(&mut SpawnedActors::default(), &Assets::default(), |_, _| Some(Handle::default()), |_, _| unreachable!());
        let mut drawn = DrawnParticles::default();
        particles.publish_changes(&mut drawn);
        assert_eq!(drawn.born.len(), usize::from(restore));
        if let Some(look) = drawn.born.first() {
            assert_eq!(look.after_serial, particles.actors[0].simulation.emitters()[0].last_serial());
            assert!(look.after_serial > 0);
            particles.actors[0].simulation.spawn_one(0, Vector::ZERO, FirstUpdate::Run);
        }
    }
}

#[test]
fn material_edits_reach_each_kind_without_respawning_or_reloading_for_simulation_changes() {
    for kind in [EmitterKind::Sprite, EmitterKind::SuperSprite, EmitterKind::Strip, EmitterKind::Beam, EmitterKind::Spark] {
        let (mut particles, parent, child) = pool(kind);
        let mut props = particles.actors[0].simulation.emitters()[0].props().clone();
        let same = |p: &EmitterProperties| (child, (p.clone(), Some("Effects.First".to_owned())));
        props.acceleration.z = -777.0;
        particles.change_looks(look_edits(parent, vec![same(&props)]), vec![]);
        assert!(particles.look_updates.is_empty());
        assert_eq!(particles.actors[0].simulation.emitters()[0].props().acceleration.z, -777.0);
        let edits: [fn(&mut EmitterProperties); 10] = [
            |p| p.draw_style = DrawStyle::AlphaBlend,
            |p| p.alpha_ref += 1,
            |p| p.alpha_test = !p.alpha_test,
            |p| p.z_test = !p.z_test,
            |p| p.z_write = !p.z_write,
            |p| p.accepts_projectors = !p.accepts_projectors,
            |p| p.disable_fogging = !p.disable_fogging,
            |p| p.use_direction_as = DirectionUsage::Right,
            |p| { p.blend_between_subdivisions = true; p.use_random_subdivision = false; },
            |p| p.use_random_subdivision = true,
        ];
        for edit in edits {
            edit(&mut props);
            particles.change_looks(look_edits(parent, vec![same(&props)]), vec![]);
            assert_eq!(particles.look_updates, [(parent, 0)], "{kind:?}");
            particles.resolve_looks(&mut SpawnedActors::default(), &Assets::default(), |_, path| {
                assert_eq!(path, "Effects.First");
                Some(Handle::default())
            }, |_, _| unreachable!());
            let look = particles.born.pop().unwrap();
            assert_eq!(look.after_serial, 1);
            assert_eq!(look.props.draw_style, props.draw_style);
            assert_eq!(look.props.disable_fogging, props.disable_fogging);
            assert_eq!(look.props.accepts_projectors, props.accepts_projectors);
            assert_eq!(particles.actors[0].simulation.emitters()[0].live_particles(), 1);
        }
    }
}

#[test]
fn only_the_latest_sprite_look_is_sent_and_a_missing_or_cleared_texture_hides_it() {
    let (mut particles, actor, emitter) = pool(EmitterKind::Sprite);
    let props = particles.actors[0].simulation.emitters()[0].props().clone();
    let change = |path: Option<&str>| (emitter, (props.clone(), path.map(str::to_owned)));
    let mut spawned = SpawnedActors::default();
    let meshes = Assets::default();
    let fogless = EmitterSettings { disable_fogging: true, ..Default::default() };
    particles.change_looks(look_edits(actor, vec![change(Some("Effects.Second")), change(Some("Effects.Third"))]), vec![(actor, fogless)]);
    particles.resolve_looks(&mut spawned, &meshes, |_, path| {
        assert_eq!(path, "Effects.Third");
        Some(Handle::default())
    }, |_, _| unreachable!());
    assert_eq!(particles.born.len(), 1);
    assert!(particles.born.pop().unwrap().fogless);
    for path in [Some("Effects.Missing"), None] {
        particles.change_looks(look_edits(actor, vec![change(path)]), vec![]);
        particles.resolve_looks(&mut spawned, &meshes, |_, _| None, |_, _| unreachable!());
        assert!(particles.born.is_empty());
        assert_eq!(particles.cleared.pop(), Some((Entity::PLACEHOLDER, 0)));
    }
}

#[test]
fn only_the_current_model_can_attach_and_its_fog_uses_the_latest_actor_and_child_flags() {
    let (mut particles, actor, emitter) = pool(EmitterKind::Mesh);
    let mut props = particles.actors[0].simulation.emitters()[0].props().clone();
    let mut spawned = SpawnedActors::default();
    let mut meshes = Assets::default();
    let mut section = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, Default::default());
    section.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [3.0, 4.0, 0.0], [3.0, 0.0, 0.0]]);
    let mesh = meshes.add(section);
    let model = SpawnModel::Static { mesh: Arc::default(), sections: vec![SectionView::textured(mesh, None)] };
    let change = |path: Option<&str>, p: &EmitterProperties| (emitter, (p.clone(), path.map(str::to_owned)));
    let keys = ["Effects.Second", "Effects.Third"].map(|path| static_model_key(path, &[]));
    for (path, want) in ["Effects.Second", "Effects.Third"].into_iter().zip(&keys) {
        particles.change_looks(look_edits(actor, vec![change(Some(path), &props)]), vec![]);
        let mut requested = Vec::new();
        particles.resolve_looks(&mut spawned, &meshes, |_, _| unreachable!(), |_, key| requested.push(key.clone()));
        assert_eq!(requested, std::slice::from_ref(want));
        assert_eq!(particles.cleared.pop(), Some((Entity::PLACEHOLDER, 0)));
        assert_eq!(particles.actors[0].draws[0].mesh_reach, None);
    }
    particles.attach_late_meshes(Some(&model), &keys[0], &meshes);
    assert!(particles.born_meshes.is_empty());
    assert_eq!(particles.actors[0].draws[0].pending_model.as_ref(), Some(&keys[1]));
    particles.change_looks(vec![], vec![(actor, EmitterSettings { disable_fogging: true, ..Default::default() })]);
    particles.resolve_looks(&mut spawned, &meshes, |_, _| unreachable!(), |_, key| assert_eq!(*key, keys[1]));
    particles.attach_late_meshes(Some(&model), &keys[1], &meshes);
    assert!(particles.born_meshes.pop().unwrap().props.disable_fogging);
    assert_eq!(particles.actors[0].draws[0].mesh_reach, Some(5.0));
    spawned.spawn_models.insert(keys[1].clone(), Some(model));
    for (child, actor_flag) in [(false, false), (true, false), (false, true), (true, true)] {
        props.disable_fogging = child;
        let settings = EmitterSettings { disable_fogging: actor_flag, ..Default::default() };
        particles.change_looks(look_edits(actor, vec![change(Some("Effects.Third"), &props)]), vec![(actor, settings)]);
        particles.resolve_looks(&mut spawned, &meshes, |_, _| unreachable!(), |_, _| unreachable!());
        assert_eq!(particles.born_meshes.len(), 1);
        assert_eq!(particles.born_meshes.pop().unwrap().props.disable_fogging, actor_flag || child);
        assert_eq!(particles.actors[0].simulation.emitters()[0].props().disable_fogging, child);
    }
    for edit in [0, 1, 2] {
        match edit {
            0 => props.use_particle_color = true,
            1 => props.use_mesh_blend_mode = false,
            _ => props.render_two_sided = !props.render_two_sided,
        }
        particles.change_looks(look_edits(actor, vec![change(Some("Effects.Third"), &props)]), vec![]);
        particles.resolve_looks(&mut spawned, &meshes, |_, _| unreachable!(), |_, _| unreachable!());
        let next = particles.born_meshes.pop().unwrap().props;
        assert_eq!((next.use_particle_color, next.use_mesh_blend_mode, next.render_two_sided),
            (props.use_particle_color, props.use_mesh_blend_mode, props.render_two_sided));
    }
    particles.change_looks(look_edits(actor, vec![change(None, &props)]), vec![]);
    particles.resolve_looks(&mut spawned, &meshes, |_, _| unreachable!(), |_, _| unreachable!());
    assert_eq!(particles.actors[0].draws[0].mesh_reach, None);
    assert!(particles.actors[0].draws[0].pending_model.is_none());
    assert_eq!(particles.cleared.pop(), Some((Entity::PLACEHOLDER, 0)));
    assert_eq!(particles.actors[0].simulation.emitters()[0].live_particles(), 1);
}

#[test]
fn a_pour_follows_the_flow_and_width_of_the_first_script_slot_only() {
    for role in [LiquidRole::Stream, LiquidRole::Drip] {
        let (mut particles, actor, first) = pool(EmitterKind::Sprite);
        let [spray, new] = [3, 4].map(ObjectId::from_index);
        let p = &mut particles.actors[0];
        (p.liquid, p.fluid, p.reference_width, p.turn.place) = (Some(role), Some(FluidType::Blood), Some(2.0), Some(Vector::ZERO));
        let mut pour_of = |order: &[Option<(ObjectId, f32, f32)>], reference: Option<f32>| {
            let (objects, slots) = EmitterSlots::collect(order.iter().map(|child| child.map(|(id, ..)| id)));
            let children = objects.into_iter().zip(order.iter().flatten()).enumerate().map(|(index, (object, &(_, width, rate)))| {
                let props = EmitterProperties {
                    start_size_range: RangeVector::splat(width, width),
                    start_velocity_range: RangeVector::splat(-3.0, 7.0),
                    initial_particles_per_second: rate,
                    particles_per_second: rate,
                    automatic_initial_spawning: false,
                    respawn_dead_particles: false,
                    ..Default::default()
                };
                ChildChange { index, object, props, path: None }
            }).collect();
            particles.change_looks(vec![EmitterBatch { actor, slots: Some(slots), children }], vec![]);
            particles.actors[0].reference_width = reference;
            let mut slot = DrawnActor::default();
            fill_draw_buffers(&particles.actors[0], &mut slot, false, p2_particles::View::default());
            let liquid = slot.liquid.unwrap();
            assert_eq!(liquid.has_primary, order.first().is_some_and(Option::is_some));
            let pour = liquid.pour?;
            assert_eq!(pour.velocity, [Vector::from([-3.0; 3]), Vector::from([7.0; 3])]);
            Some((pour.width_scale, pour.rate, pour.flowing))
        };
        let live_spray = Some((spray, 8.0, 90.0));
        for (width, scale) in [(2.0, 1.0), (8.0, 4.0), (1.4, 0.7), (-8.0, 4.0), (0.0, 0.0), (f32::NAN, 0.0), (f32::INFINITY, 0.0)] {
            assert_eq!(pour_of(&[Some((first, width, 60.0)), live_spray], Some(2.0)), Some((scale, 60.0, scale > 0.0)), "{role:?} {width}");
        }
        assert_eq!(pour_of(&[Some((first, 2.0, 0.0)), live_spray], Some(2.0)), Some((1.0, 0.0, false)), "{role:?}: first stopped");
        assert_eq!(pour_of(&[None, live_spray], Some(2.0)), None, "{role:?}: first missing");
        assert_eq!(pour_of(&[live_spray, Some((first, 2.0, 0.0))], Some(2.0)), Some((4.0, 90.0, true)), "{role:?}: reordered");
        assert_eq!(pour_of(&[Some((new, 2.0, 60.0)), None, live_spray], Some(2.0)), Some((1.0, 60.0, true)), "{role:?}: replaced");
        assert_eq!(pour_of(&[None], Some(2.0)), None, "{role:?}: only a missing child");
        assert_eq!(pour_of(&[], Some(2.0)), None, "{role:?}: no children");
        for (width, scale) in [(8.0, 1.0), (0.0, 0.0), (f32::NAN, 0.0), (f32::INFINITY, 0.0)] {
            assert_eq!(pour_of(&[Some((new, width, 60.0))], None), Some((scale, 60.0, scale > 0.0)), "{role:?} {width}: no reference width");
        }
    }
}
