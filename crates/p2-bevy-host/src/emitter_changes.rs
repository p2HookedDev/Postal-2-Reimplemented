use p2_particles::{Emitter, EmitterProperties};
use p2_unreal::{LoaderRef, ObjectId, ParticleCommand, PropertyBlock, Vm, classes};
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
        ParticleCommand::Spawn { offset, line, .. } => {
            let now = simulation.emitters().get(index).map(|e| (e.props().line_start, e.props().line_end));
            match (line, now) {
                (Some([start, end]), Some((now_start, now_end))) => {
                    simulation.set_line(index, start, end);
                    simulation.spawn_one(index, offset);
                    simulation.set_line(index, now_start, now_end);
                }
                _ => simulation.spawn_one(index, offset),
            }
        }
        ParticleCommand::CapTime { time, .. } => simulation.cap_time(index, time),
        ParticleCommand::KeepAlive(_) => simulation.keep_alive(index),
        ParticleCommand::Kill(_) => simulation.kill(),
    }
}
