use p2_particles::{Emitter, EmitterProperties, FirstUpdate};
use p2_unreal::{LoaderRef, ObjectId, ParticleCommand, ParticleSpawn, PropertyBlock, Vm, classes};
use rustc_hash::FxHashMap;

use crate::actors::emitter_look;

#[derive(Default)]
pub struct EmitterValues {
    values: FxHashMap<ObjectId, Seen>,
    calls: u64,
}

struct Seen {
    call: u64,
    read_at: u64,
    values: PropertyBlock,
}

impl EmitterValues {
    pub fn changes(&mut self, vm: &Vm<impl LoaderRef>, watched: &[ObjectId], mark: u64) -> Vec<(ObjectId, (EmitterProperties, Option<String>))> {
        self.calls += 1;
        let call = self.calls;
        let mut changed = Vec::new();
        for &actor in watched {
            if vm.store.is_deleted(actor) {
                continue;
            }
            for emitter in vm.store.objects_of(actor, classes::Emitter::Emitters).flatten() {
                match self.values.get_mut(&emitter) {
                    Some(seen) => {
                        seen.call = call;
                        if vm.store.object(emitter).written() <= seen.read_at {
                            continue;
                        }
                        let values = vm.property_block(emitter);
                        seen.read_at = mark;
                        if seen.values != *values {
                            changed.push((emitter, emitter_look(vm, emitter)));
                            seen.values.clone_from(values);
                        }
                    }
                    None => {
                        changed.push((emitter, emitter_look(vm, emitter)));
                        self.values.insert(emitter, Seen { call, read_at: mark, values: vm.property_block(emitter).clone() });
                    }
                }
            }
        }
        self.values.retain(|_, seen| seen.call == call);
        changed
    }
}

pub fn apply_command(simulation: &mut Emitter, index: usize, command: ParticleCommand<EmitterProperties>) {
    match command {
        ParticleCommand::Reset(_, properties) => simulation.reinitialize(index, properties),
        ParticleCommand::Spawn { offset, kind, .. } => match kind {
            ParticleSpawn::Forced => simulation.spawn_one(index, offset, FirstUpdate::Skip),
            ParticleSpawn::Direct => simulation.spawn_one(index, offset, FirstUpdate::Run),
            ParticleSpawn::Line([start, end]) => {
                let Some(emitter) = simulation.emitters().get(index) else { return };
                let (now_start, now_end) = (emitter.props().line_start, emitter.props().line_end);
                simulation.set_line(index, start, end);
                simulation.spawn_one(index, offset, FirstUpdate::Run);
                simulation.set_line(index, now_start, now_end);
            }
        },
        ParticleCommand::CapTime { time, .. } => simulation.cap_time(index, time),
        ParticleCommand::KeepAlive(_) => simulation.keep_alive(index),
        ParticleCommand::Kill(_) => simulation.kill(),
    }
}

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
