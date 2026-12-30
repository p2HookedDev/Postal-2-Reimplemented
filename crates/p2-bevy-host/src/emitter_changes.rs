use p2_particles::{Emitter, EmitterProperties, Range};
use p2_unreal::{Kind, LoaderRef, ObjectId, ParticleCommand, ParticleSpawn, PropertyBlock, Vm, classes};
use rustc_hash::FxHashMap;

use crate::actors::emitter_look;

#[derive(Default, Debug, Clone, PartialEq, Eq)]
pub struct EmitterSlots(Vec<Option<usize>>);

impl EmitterSlots {
    pub(crate) fn collect(children: impl Iterator<Item = Option<ObjectId>>) -> (Vec<ObjectId>, Self) {
        let mut objects = Vec::new();
        let mut slots = Vec::new();
        for child in children {
            if child.is_none() && slots.is_empty() {
                slots.extend((0..objects.len()).map(Some));
            }
            if child.is_none() || !slots.is_empty() {
                slots.push(child.map(|_| objects.len()));
            }
            objects.extend(child);
        }
        (objects, Self(slots))
    }

    pub(crate) fn first_child<'a, T>(&self, children: &'a [T]) -> Option<&'a T> {
        if matches!(self.0.first(), Some(None)) { None } else { children.first() }
    }

    pub fn remap(&self, props: &mut EmitterProperties) {
        // The clamp counts null slots, so it runs before they are dropped.
        let Some(last) = self.0.len().checked_sub(1) else { return };
        for link in [
            &mut props.add_location_from_other_emitter, &mut props.add_velocity_from_other_emitter,
            &mut props.spawn_from_other_emitter, &mut props.beam.branch_emitter,
        ] {
            *link = link.and_then(|index| self.0[index.min(last)]);
        }
    }
}

#[derive(Default)]
pub struct EmitterValues {
    groups: FxHashMap<ObjectId, SeenGroup>,
    calls: u64,
}

#[derive(Default)]
struct SeenGroup {
    call: u64,
    children: Vec<Option<Seen>>,
}

struct Seen {
    object: ObjectId,
    read_at: u64,
    values: PropertyBlock,
}

pub(crate) struct ChildChange {
    pub index: usize,
    pub object: ObjectId,
    pub props: EmitterProperties,
    pub path: Option<String>,
}

pub struct EmitterBatch {
    pub actor: ObjectId,
    pub(crate) slots: Option<EmitterSlots>,
    pub(crate) children: Vec<ChildChange>,
}

impl EmitterValues {
    pub fn changes(&mut self, vm: &Vm<impl LoaderRef>, watched: &[ObjectId], mark: u64) -> Vec<EmitterBatch> {
        self.calls += 1;
        let call = self.calls;
        let mut changed = Vec::new();
        let change = |(index, object)| {
            let (props, path) = emitter_look(vm, object);
            ChildChange { index, object, props, path }
        };
        for &actor in watched {
            if vm.store.is_deleted(actor) || !vm.store.is_a(actor, Kind::Emitter) {
                continue;
            }
            let group = self.groups.entry(actor).or_default();
            let members = || vm.store.objects_of(actor, classes::Emitter::Emitters);
            let replaced = group.call == 0 || !group.children.iter().map(|slot| slot.as_ref().map(|seen| seen.object)).eq(members());
            group.call = call;
            if replaced {
                group.children.clear();
                group.children.extend(members().map(|slot| slot.map(|object| Seen { object, read_at: mark, values: vm.property_block(object).clone() })));
                let (objects, slots) = EmitterSlots::collect(members());
                let children = objects.into_iter().enumerate().map(change).collect();
                changed.push(EmitterBatch { actor, slots: Some(slots), children });
                continue;
            }
            let mut children = Vec::new();
            for (index, seen) in group.children.iter_mut().flatten().enumerate() {
                if vm.store.object(seen.object).written() <= seen.read_at {
                    continue;
                }
                let values = vm.property_block(seen.object);
                seen.read_at = mark;
                if seen.values != *values {
                    children.push(change((index, seen.object)));
                    seen.values.clone_from(values);
                }
            }
            if !children.is_empty() {
                changed.push(EmitterBatch { actor, slots: None, children });
            }
        }
        self.groups.retain(|_, group| group.call == call);
        changed
    }
}

impl EmitterBatch {
    pub fn apply(
        self,
        simulation: &mut Emitter,
        objects: &mut Vec<ObjectId>,
        slots: &mut EmitterSlots,
        mut on_edit: impl FnMut(usize, &EmitterProperties, &EmitterProperties, Option<String>),
    ) -> Option<Vec<(Option<usize>, Option<String>)>> {
        if let Some(layout) = self.slots {
            *slots = layout;
            if !objects.iter().copied().eq(self.children.iter().map(|child| child.object)) {
                let mut old = objects.drain(..).map(Some).collect::<Vec<_>>();
                let mut looks = Vec::with_capacity(self.children.len());
                let mut emitters = Vec::with_capacity(self.children.len());
                for ChildChange { object: id, mut props, path, .. } in self.children {
                    let previous = old.iter().position(|&was| was == Some(id));
                    if let Some(index) = previous {
                        old[index] = None;
                    }
                    slots.remap(&mut props);
                    objects.push(id);
                    looks.push((previous, path));
                    emitters.push((previous, props));
                }
                simulation.reconcile_emitters(emitters);
                return Some(looks);
            }
        }
        for ChildChange { index, object, mut props, path } in self.children {
            if objects.get(index) != Some(&object) {
                continue;
            }
            slots.remap(&mut props);
            on_edit(index, simulation.emitters()[index].props(), &props, path);
            simulation.set_properties(index, props);
        }
        None
    }
}

pub fn apply_command(simulation: &mut Emitter, index: usize, command: ParticleCommand<EmitterProperties>) {
    match command {
        ParticleCommand::Reset { slots, properties, .. } => simulation.reinitialize(index, EmitterProperties { max_active_particles: Some(slots), ..properties }),
        ParticleCommand::Spawn { offset, kind, lifetime, .. } => {
            let Some(emitter) = simulation.emitters().get(index) else { return };
            let lifetime = lifetime.map_or(emitter.props().lifetime_range, |[min, max]| Range::new(min, max));
            match kind {
                ParticleSpawn::Advance { limit } => simulation.advance_slot(index, limit),
                ParticleSpawn::Forced { limit } => simulation.spawn_from_script(index, offset, lifetime, Some(limit)),
                ParticleSpawn::Direct => simulation.spawn_from_script(index, offset, lifetime, None),
                ParticleSpawn::Line([start, end]) => {
                    let (now_start, now_end) = (emitter.props().line_start, emitter.props().line_end);
                    simulation.set_line(index, start, end);
                    simulation.spawn_from_script(index, offset, lifetime, None);
                    simulation.set_line(index, now_start, now_end);
                }
            }
        }
        ParticleCommand::CapTime { time, .. } => simulation.cap_time(index, time),
        ParticleCommand::KeepAlive(_) => simulation.keep_alive(index),
        ParticleCommand::Kill(_) => simulation.kill(),
    }
}

#[cfg(test)]
include!("../../p2-tests/unit/p2-bevy-host/emitter_changes.rs");
