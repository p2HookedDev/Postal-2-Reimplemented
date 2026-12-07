use p2_unreal::emitter::{EmitterReport, ParticleReport};

use super::ParticleActor;

pub(super) fn emitter_report(p: &ParticleActor) -> EmitterReport {
    let simulation = &p.simulation;
    let cylinder = simulation.actor_cylinder();
    let emitters = p.objects.iter().zip(simulation.emitters()).map(|(&emitter, e)| ParticleReport {
        emitter,
        inactive: e.inactive() && !(p.drawn || e.live_particles() == 0),
        inactive_time: e.inactive_time(),
        initial_delay: e.initial_delay(),
        time_till_reset: e.time_till_reset(),
        warmed_up: e.warmed_up(),
        all_particles_dead: e.all_particles_dead(),
        auto_disabled: e.auto_disabled(),
        global_offset: e.global_offset(),
            active_particles: i32::try_from(e.active_particles()).unwrap_or(i32::MAX),
            particle_index: i32::try_from(e.particle_index()).unwrap_or(i32::MAX),
    });
    EmitterReport {
        actor: p.actor,
        finished: simulation.destroyed(),
        cylinder: cylinder.collide.then_some([cylinder.radius, cylinder.height]),
        bounding_box: simulation.bounding_box(),
        global_offset: simulation.global_offset(),
        time_till_reset: simulation.time_till_reset(),
        emitters: emitters.collect(),
    }
}
