use p2_render::effects::particle_frame::DrawnRepeat;

use super::bounds::{canvas_transform, set_overlay};
use super::hud::canvas_actors::CanvasEmitter;
use super::sprites::fill_geometry;
use super::*;

pub(super) struct Repeat {
    pub(super) parent: Entity,
    view: Option<Mat4>,
    overlay: Option<usize>,
    owner: Owner,
}

pub(super) fn place_on_canvas(
    commands: &mut Commands,
    p: &mut ParticleActor,
    calls: &[CanvasEmitter],
    particles_shown: bool,
    origin: Vec3,
) -> Option<(CanvasEmitter, bool)> {
    let mut enabled = calls.iter().copied().filter(|call| call.shown.unwrap_or(particles_shown));
    let draw = enabled.next();
    // With every call switched off, the first one still keeps the emitter out of the world.
    let held = draw.or_else(|| calls.first().copied());
    set_overlay(commands, p, held, origin);
    place_repeats(commands, p, enabled, origin);
    held.map(|held| (held, draw.is_some()))
}

pub(super) fn place_repeats(commands: &mut Commands, p: &mut ParticleActor, draws: impl Iterator<Item = CanvasEmitter>, origin: Vec3) {
    for repeat in &mut p.repeats {
        repeat.overlay = None;
    }
    for (index, CanvasEmitter { slot, place: (location, rotation), view, .. }) in draws.enumerate() {
        let owner = Owner { location, rotation, velocity: Vector::ZERO };
        if let Some(repeat) = p.repeats.get_mut(index) {
            if repeat.view != view {
                commands.entity(repeat.parent).insert(canvas_transform(view, origin));
            }
            (repeat.view, repeat.overlay, repeat.owner) = (view, Some(slot), owner);
        } else {
            let parent = commands.spawn((MapScoped, canvas_transform(view, origin), Visibility::default())).id();
            p.repeats.push(Repeat { parent, view, overlay: Some(slot), owner });
        }
    }
}

pub(super) fn fill_repeats(actors: &[ParticleActor], slots: &mut Vec<DrawnRepeat>, facing: impl Fn(Option<Mat4>) -> p2_particles::View) {
    let mut count = 0;
    for (p, repeat) in actors.iter().flat_map(|p| p.repeats.iter().map(move |repeat| (p, repeat))) {
        if count == slots.len() {
            slots.push(DrawnRepeat { source: p.parent, shown: DrawnActor::default() });
        }
        let DrawnRepeat { source, shown } = &mut slots[count];
        count += 1;
        *source = p.parent;
        let was_seen = shown.seen;
        let seen = p.turn.seen && repeat.overlay.is_some();
        *shown = DrawnActor {
            actor: Some(p.actor),
            parent: repeat.parent,
            seen,
            drawn: seen,
            overlay: repeat.overlay,
            puddle_seed: p.puddle_seed,
            place: Some(repeat.owner.location),
            tag: p.tag,
            emitters: std::mem::take(&mut shown.emitters),
            ..DrawnActor::default()
        };
        fill_geometry(p, shown, was_seen, repeat.owner, facing(repeat.view));
    }
    slots.truncate(count);
}
