use super::*;

impl DiagnosticReads {
    pub(super) fn log_census(&mut self, vm: &mut Vm<Arc<Loader>>) {
        bevy::log::info!("karma bodies: {}", vm.karma_census());
        let [skipped, written, always] = std::mem::take(&mut self.reads);
        bevy::log::info!("actor reads since the last line: {skipped} skipped, {written} written or new, {always} always read");
        for (reason, name) in ["written or new", "always read"].into_iter().enumerate() {
            let mut classes: Vec<(u32, &str)> = self.reads_by_class.iter().map(|(&class, counts)| (counts[reason], vm.store.name(vm.store.class(class).name))).collect();
            classes.sort_unstable_by(|a, b| b.cmp(a));
            let top: Vec<String> = classes.iter().take(8).filter(|(count, _)| *count > 0).map(|(count, class)| format!("{class} {count}")).collect();
            bevy::log::info!("actor reads {name}, by class: {}", top.join(", "));
        }
        self.reads_by_class.clear();
    }

    pub(super) fn set_vm_profile(&mut self, vm: &mut Vm<Arc<Loader>>, profile: VmProfile) {
        let (recording, collecting) = (p2_host::trace_sink::is_recording(), p2_host::trace_sink::is_collecting());
        let interval = if self.last_tick >= Duration::from_millis(10) { Duration::from_millis(250) } else { Duration::from_secs(1) };
        let sample = profile == VmProfile::Sampled && self.sampled_at.is_none_or(|at| at.elapsed() >= interval);
        if sample {
            self.sampled_at = Some(Instant::now());
        }
        self.collect_reads_by_class = profile == VmProfile::TickByClass;
        if sample || self.collect_reads_by_class {
            vm.diagnostics.tick_profile.get_or_insert_default();
        }
        if profile == VmProfile::Work {
            if self.work_since.is_none() {
                vm.diagnostics.count_work = true;
                self.work_since = Some((Instant::now(), 0));
            }
        } else if self.work_since.take().is_some() {
            vm.diagnostics.count_work = false;
            self.work_second = WorkSecond::default();
        }
        vm.profile_functions(if profile == VmProfile::Work || collecting { p2_unreal::FunctionProfiling::On } else { p2_unreal::FunctionProfiling::Off });
        vm.trace_scripts(if recording { p2_unreal::ScriptTracing::On } else { p2_unreal::ScriptTracing::Off });
    }

    pub(super) fn log_work(&mut self, vm: &mut Vm<Arc<Loader>>, vm_time: Duration, functions: Vec<(String, p2_unreal::FunctionTime)>) {
        let Some((since, frames)) = &mut self.work_since else { return };
        *frames += 1;
        let (since, frames) = (*since, *frames);
        let counts = vm.take_work_counts();
        let second = &mut self.work_second;
        if second.counts.is_empty() {
            second.counts = counts.iter().map(|&(name, _)| (name, 0)).collect();
        }
        for (sum, (_, n)) in second.counts.iter_mut().zip(&counts) {
            sum.1 += n;
        }
        for (name, time) in &functions {
            let sum = second.functions.entry(name.clone()).or_default();
            (sum.calls, sum.total, sum.own, sum.native) = (sum.calls + time.calls, sum.total + time.total, sum.own + time.own, time.native);
        }
        if second.slowest.as_ref().is_none_or(|(slowest, ..)| vm_time > *slowest) {
            second.slowest = Some((vm_time, counts, functions));
        }
        if since.elapsed() < Duration::from_secs(1) {
            return;
        }
        let per = f64::from(frames);
        self.work_since = Some((Instant::now(), 0));
        let second = std::mem::take(&mut self.work_second);
        let work = |counts: &[(&str, u64)], per: f64| -> String {
            counts.iter().filter(|(_, n)| *n > 0).map(|(name, n)| format!("{name} {:.0}", *n as f64 / per)).collect::<Vec<_>>().join(", ")
        };
        let top = |functions: &mut Vec<(String, p2_unreal::FunctionTime)>, per: f64| -> String {
            functions.sort_by_key(|(_, time)| std::cmp::Reverse(time.own));
            let ms = |time: Duration| time.as_secs_f64() * 1000.0 / per;
            functions
                .iter()
                .take(20)
                .map(|(name, time)| format!("{name} {:.3} ({:.0} calls, {:.3} total)", ms(time.own), time.calls as f64 / per, ms(time.total)))
                .collect::<Vec<_>>()
                .join(", ")
        };
        bevy::log::info!("vm work per frame: {}", work(&second.counts, per));
        let (placed, always, stale) = vm.collision_hash_census();
        bevy::log::info!("vm collision hash: {placed} actors, {always} always candidates, {stale} stale");
        let names: Vec<String> = vm.take_property_names().iter().take(15).map(|(name, n)| format!("{name} {:.0}", *n as f64 / per)).collect();
        bevy::log::info!("vm properties by name per frame: {}", names.join(", "));
        let mut functions: Vec<(String, p2_unreal::FunctionTime)> = second.functions.into_iter().collect();
        bevy::log::info!("vm functions by own time (ms per frame): {}", top(&mut functions, per));
        if let Some((time, counts, mut functions)) = second.slowest {
            bevy::log::info!(
                "slowest vm frame {:.2} ms: work: {}; functions by own time (ms): {}",
                time.as_secs_f64() * 1000.0,
                work(&counts, 1.0),
                top(&mut functions, 1.0)
            );
        }
    }
}

impl Simulation {
    pub(super) fn trace_frame(&mut self, functions: &[(String, p2_unreal::FunctionTime)]) {
        p2_host::trace_sink::script_frame(self.vm.take_script_frame(), functions);
        let wanted = p2_host::trace_sink::wanted_actors();
        if !wanted.is_empty() {
            let store = &self.vm.store;
            p2_host::trace_sink::name_actors(wanted.into_iter().map(|actor| (actor, if store.is_deleted(actor) { format!("destroyed {actor:?}") } else { store.object(actor).path.clone() })));
        }
    }
}
