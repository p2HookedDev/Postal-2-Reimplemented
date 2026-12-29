#[test]
fn particle_commands_keep_the_spawn_mode_and_restore_the_current_line() {
    use p2_math::{Rotator, Vector};
    use p2_particles::{EmitterSettings, Range};

    let start = Vector::new(1.0, 0.0, 0.0);
    let end = Vector::new(2.0, 0.0, 0.0);
    for (kind, survivors) in [(ParticleSpawn::Direct, 0), (ParticleSpawn::Line([end, start]), 0), (ParticleSpawn::Forced, 1)] {
        let props = EmitterProperties {
            max_particles: 1,
            automatic_initial_spawning: false,
            respawn_dead_particles: false,
            lifetime_range: Range::new(0.125, 0.125),
            line_start: start,
            line_end: end,
            ..EmitterProperties::default()
        };
        let mut simulation = Emitter::new(EmitterSettings::default(), vec![props], 1);
        let command = ParticleCommand::Spawn { emitter: ObjectId(1), offset: Vector::ZERO, kind };
        apply_command(&mut simulation, 0, command.with_properties(|_| unreachable!()));
        let current = simulation.emitters()[0].props();
        assert_eq!((current.line_start, current.line_end), (start, end));
        assert_eq!(simulation.emitters()[0].live_particles(), 1);
        simulation.tick(0.25, Vector::ZERO, Rotator::ZERO);
        assert_eq!(simulation.emitters()[0].live_particles(), survivors, "{kind:?}");
    }
}
