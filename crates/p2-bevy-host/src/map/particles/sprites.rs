use super::*;

fn pour(p: &ParticleActor) -> Option<Pour> {
    let emitter = p.slots.first_child(p.simulation.emitters())?;
    let props = emitter.props();
    let RangeVector { x, y, z } = props.start_velocity_range;
    let rate = emitter.flow_rate();
    let width_scale = crate::actors::pour_width(props.start_size_range)
        .map(|width| p.reference_width.map_or(1.0, |reference| width / reference))
        .filter(|scale| scale.is_finite())
        .unwrap_or(0.0);
    let relative = props.coordinate_system == CoordinateSystem::Relative;
    let axes = p.turn.owner.rotation.axes();
    let world = |v: Vector| if relative { p2_math::rotate_by(&axes, v) } else { v };
    Some(Pour {
        from: p.turn.place?,
        velocity: [world([x.min, y.min, z.min].into()), world([x.max, y.max, z.max].into())],
        acceleration: world(props.acceleration),
        rate,
        flowing: rate > 0.0 && width_scale > 0.0,
        width_scale,
    })
}

pub(super) fn fill_draw_buffers(p: &ParticleActor, slot: &mut DrawnActor, seen: bool, view: p2_particles::View) {
    let was_seen = slot.seen;
    slot.actor = Some(p.actor);
    slot.parent = p.parent;
    (slot.seen, slot.drawn, slot.overlay, slot.puddle_seed) = (seen, p.drawn, p.overlay, p.puddle_seed);
    slot.place = p.turn.place;
    slot.tag = p.tag;
    slot.liquid = p.liquid.zip(p.fluid).map(|(role, kind)| Liquid {
        kind,
        role,
        has_primary: p.slots.first_child(&p.draws).is_some(),
        burning: p.burning,
        pour: matches!(role, LiquidRole::Stream | LiquidRole::Drip).then(|| pour(p)).flatten(),
    });
    fill_geometry(p, slot, was_seen, p.turn.owner, view);
}

pub(super) fn fill_geometry(p: &ParticleActor, slot: &mut DrawnActor, was_seen: bool, owner: Owner, view: p2_particles::View) {
    slot.emitters.resize_with(p.draws.len(), Default::default);
    if !slot.seen && p.liquid == Some(LiquidRole::Trail) {
        for (emitter, draw) in slot.emitters.iter_mut().zip(&p.draws) {
            emitter.source = Some(draw.source);
        }
    }
    if !slot.seen {
        if was_seen {
            for emitter in &mut slot.emitters {
                emitter.sprites.clear();
                emitter.strip.clear();
                emitter.meshes.clear();
                emitter.beams.clear();
                emitter.sparks.clear();
                emitter.shape = EmitterShape::default();
            }
        }
        slot.mesh_reach = None;
        return;
    }
    slot.eye = Some(Vec3::from_array(view.location.into()));
    for (index, draw) in p.draws.iter().enumerate() {
        let Some(emitter) = p.simulation.emitters().get(index) else {
            slot.emitters[index] = DrawnEmitter::default();
            continue;
        };
        let DrawnEmitter { source, sprites, strip, beams, sparks, meshes, shape } = &mut slot.emitters[index];
        *source = Some(draw.source);
        let props = emitter.props();
        let facing = (props.use_direction_as != DirectionUsage::None).then(|| Vec3::from_array(props.real_projection_normal.into()).normalize_or_zero());
        *shape = EmitterShape { kind: props.kind, facing, beam_scale: [props.beam.u_scale, props.beam.v_scale], sheets: props.beam.sheets() };
        strip.clear();
        sprites.clear();
        meshes.clear();
        match props.kind {
            EmitterKind::Strip => emitter.strip_into(owner, strip),
            EmitterKind::Mesh | EmitterKind::Beam | EmitterKind::Spark => {}
            _ => {
                let shown = p.turn.shown;
                let drawn = |s: SpriteParticle| SpriteParticle { location: drawn_location(s.previous, s.location, shown), ..s };
                sprites.extend(emitter.sprites(owner, view).map(drawn));
            }
        }
        emitter.beams_into(owner, beams);
        emitter.sparks_into(owner, sparks);
        if draw.mesh_reach.is_some() {
            meshes.extend(emitter.meshes(owner));
        }
    }
    slot.mesh_reach = (slot.emitters.iter().zip(&p.draws))
        .filter_map(|(emitter, draw)| Some((&emitter.meshes, draw.mesh_reach?)))
        .flat_map(|(particles, reach)| particles.iter().map(move |m| mesh_box(m, reach)))
        .reduce(|(lo, hi), (min, max)| (lo.min(min), hi.max(max)));
}

pub(super) fn drawn_location(previous: Vector, newest: Vector, shown: f32) -> Vector {
    previous + (newest - previous) * shown
}
