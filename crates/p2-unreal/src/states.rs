use std::sync::Arc;

use p2_package::PackageId;
use p2_script::flags::{STATE_AUTO, STATE_SIMULATED};
use p2_script::{ScriptObject, read_export};

use rustc_hash::FxHashSet;

use crate::enums::ENetRole;
use crate::interp::Function;
use crate::{ClassId, Error, Kind, NameId, ObjectId, LoaderRef, Value, Vm, classes};

const PROBE_NAMES: [&str; 64] = [
    "Spawned", "Destroyed", "GainedChild", "LostChild", "Probe4", "Probe5", "Trigger", "UnTrigger", "Timer", "HitWall",
    "Falling", "Landed", "PhysicsVolumeChange", "Touch", "UnTouch", "Bump", "BeginState", "EndState", "BaseChange",
    "Attach", "Detach", "ActorEntered", "ActorLeaving", "KillCredit", "AnimEnd", "EndedRotation", "InterpolateEnd",
    "EncroachingOn", "EncroachedBy", "NotifyTurningInPlace", "HeadVolumeChange", "PainTimer", "SpeechTimer", "MayFall",
    "CheckDirectionChange", "Die", "Tick", "PlayerTick", "Expired", "CheckMovementTransition", "SeePlayer",
    "EnemyNotVisible", "HearNoise", "UpdateEyeHeight", "SeeMonster", "SeeFriend", "SpecialHandling", "BotDesireability",
    "NotifyBump", "NotifyPhysicsVolumeChange", "AIHearSound", "NotifyHeadVolumeChange", "NotifyLanded", "NotifyHitWall",
    "Probe54", "Probe55", "Probe56", "Probe57", "Probe58", "Probe59", "Probe60", "Probe61", "Probe62", "All",
];

pub(crate) enum MissingGoto {
    State,
    Label,
}

pub(crate) fn probe_bit(name: &str) -> Option<u32> {
    PROBE_NAMES
        .iter()
        .position(|&probe| probe == name)
        .or_else(|| PROBE_NAMES.iter().position(|probe| probe.eq_ignore_ascii_case(name)))
        .map(|bit| bit as u32)
}

macro_rules! events {
    ($($name:ident),* $(,)?) => {
        #[derive(Debug, Clone, Copy)]
        #[expect(clippy::enum_variant_names, reason = "a variant is spelled as the script event it sends, and one of those is TriggerEvent")]
        pub(crate) enum Event {
            $($name),*
        }

        #[cfg(test)]
        impl Event {
            pub(crate) const ALL: [Event; [$(stringify!($name)),*].len()] = [$(Event::$name),*];
        }

        pub(crate) const EVENT_NAMES: [&str; [$(stringify!($name)),*].len()] = [$(stringify!($name)),*];
    };
}

events! {
    Tick, Timer, PlayerTick, Touch, UnTouch, Bump, HitWall, Landed, Falling, BeginState, EndState, BaseChange, Attach,
    Detach, AnimEnd, EndedRotation, EncroachingOn, EncroachedBy, UpdateEyeHeight, MayFall, NotifyBump, NotifyLanded,
    NotifyHitWall, Destroyed, GainedChild, LostChild, HearNoise, EnemyNotVisible, BreathTimer, ChangeAnimation,
    PostRender, KeyFrameReached, PhysicsChangedFor, TakeDamage, KImpact, Notify, Reset, DetachFromBone, GiveMomentum,
    SuggestMovePreparation, SetWalking, LongFall, HitPathGoal, InitInputSystem, TravelPreAccept, AcceptInventory,
    TravelPostAccept, InitGame, ComeOutOfStasis, SceneStarted, SceneEnded, TriggerEvent, AddCameraEffect,
    RemoveCameraEffect, PlayDying, PlayLandingAnimation, PlayJump, PlayFalling, CallSubtitle, Initialized,
    FellOutOfWorld, KExcessiveJointError, KForceExceed, StartCrouch, EndCrouch, PostLoadGame, PreClientTravel,
    ActorLeaving, ZoneChange, ActorEntered, ActorLeavingVolume, PhysicsVolumeChange, ActorEnteredVolume,
    PawnLeavingVolume, NotifyPhysicsVolumeChange, PawnEnteredVolume, NotifyHeadVolumeChange, HeadVolumeChange,
    SeePlayer, SeeMonster, PreBeginPlay, BeginPlay, PostBeginPlay, SetInitialState, PostNetBeginPlay,
    PreSaveGame, PostSaveGame, StartDeathCrawl, EndDeathCrawl, SpecialHandling, SpecialCost, NotifyHitMover,
    PrepareForMove, MonitoredPawnAlert, PlayerSeesMe, ChangedResolution, PostTouch, IsRunning, IsWalking, IsStanding,
    PhysPlayRunning, PhysPlayWalking, PhysPlayStanding, WorldSpaceOverlays, PreLoadGame,
    ClientHearSound, AIHearSound, PostEditChange, KVehicleUpdateParams, PlayerInput, ClientMessage, ClientTravelFailed,
    ProgressCommand, SetProgressMessage, SetProgressTime,
    Opened, Closed, Accepted, ReceivedText, ReceivedLine, ReceivedBinary, Resolved, ResolveFailed, SendText, SendBinary,
}

pub trait EventKey {
    fn resolve<L: LoaderRef>(self, vm: &mut Vm<L>) -> (NameId, Option<u32>);
}

impl EventKey for &str {
    fn resolve<L: LoaderRef>(self, vm: &mut Vm<L>) -> (NameId, Option<u32>) {
        if let Some(&found) = vm.script.lookups.event_names.get(self) {
            return found;
        }
        let found = (vm.intern(self), probe_bit(self));
        vm.script.lookups.event_names.insert(self.to_owned(), found);
        found
    }
}

impl EventKey for Event {
    fn resolve<L: LoaderRef>(self, vm: &mut Vm<L>) -> (NameId, Option<u32>) {
        vm.script.lookups.events[self as usize]
    }
}

const MAX_STATEMENTS: usize = 10_000;
const MAX_STATE_CHANGES: usize = 5;

// Save files store the variant index. Append new actions without reordering these.
#[derive(Debug, Default, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Latent<T = ObjectId> {
    #[default]
    Idle,
    Sleep(f32),
    Animation(T, i32),
    Interpolation(T),
    Move(crate::ai_move::LatentMove),
}

impl<T> Latent<T> {
    pub(crate) fn number(&self) -> i32 {
        match self {
            Self::Idle => 0,
            Self::Sleep(_) => 384,
            Self::Animation(..) => 385,
            Self::Interpolation(_) => 302,
            Self::Move(action) => action.number(),
        }
    }

    pub(crate) fn map_actor<U>(self, map: impl FnOnce(T) -> Option<U>) -> Latent<U> {
        match self {
            Self::Idle => Latent::Idle,
            Self::Sleep(seconds) => Latent::Sleep(seconds),
            Self::Animation(actor, channel) => map(actor).map_or(Latent::Idle, |id| Latent::Animation(id, channel)),
            Self::Interpolation(actor) => map(actor).map_or(Latent::Idle, Latent::Interpolation),
            Self::Move(action) => Latent::Move(action),
        }
    }
}

#[derive(Debug)]
enum StateFrame {
    Inactive(Latent),
    Active(ObjectState),
}

#[derive(Debug, Default)]
pub(crate) struct States {
    objects: Vec<StateFrame>,
    keys: Vec<u32>,
    probes_disabled: Vec<u64>,
    pub in_end_state: FxHashSet<ObjectId>,
    pub changed: FxHashSet<ObjectId>,
    framed: FxHashSet<ObjectId>,
    pub fresh: FxHashSet<ObjectId>,
    generations: u32,
    rested: Vec<u64>,
}

impl States {
    pub(crate) fn of(&self, object: ObjectId) -> Option<&ObjectState> {
        match self.objects.get(object.0 as usize)? {
            StateFrame::Active(state) => Some(state),
            StateFrame::Inactive(_) => None,
        }
    }

    pub(crate) fn of_mut(&mut self, object: ObjectId) -> Option<&mut ObjectState> {
        self.stir(object);
        match self.objects.get_mut(object.0 as usize)? {
            StateFrame::Active(state) => Some(state),
            StateFrame::Inactive(_) => None,
        }
    }

    fn frame_mut(&mut self, object: ObjectId) -> &mut StateFrame {
        self.stir(object);
        let index = object.0 as usize;
        if self.objects.len() <= index {
            self.objects.resize_with(index + 1, || StateFrame::Inactive(Latent::Idle));
        }
        &mut self.objects[index]
    }

    pub(crate) fn latent(&self, object: ObjectId) -> Latent {
        match self.objects.get(object.0 as usize) {
            Some(StateFrame::Active(state)) => state.latent,
            Some(StateFrame::Inactive(action)) => *action,
            None => Latent::Idle,
        }
    }

    pub(crate) fn set_latent(&mut self, object: ObjectId, action: Latent) {
        if action == Latent::Idle && object.0 as usize >= self.objects.len() {
            return;
        }
        match self.frame_mut(object) {
            StateFrame::Active(state) => state.latent = action,
            StateFrame::Inactive(pending) => *pending = action,
        }
    }

    pub(crate) fn stir(&mut self, object: ObjectId) {
        if let Some(rested) = self.rested.get_mut(object.0 as usize) {
            *rested = 0;
        }
    }

    pub(crate) fn rested_at(&self, object: ObjectId) -> Option<u64> {
        self.rested.get(object.0 as usize)?.checked_sub(1)
    }

    pub(crate) fn set_rested(&mut self, object: ObjectId, at: Option<u64>) {
        let index = object.0 as usize;
        if self.rested.len() <= index {
            if at.is_none() {
                return;
            }
            self.rested.resize(index + 1, 0);
        }
        self.rested[index] = at.map_or(0, |at| at + 1);
    }

    pub(crate) fn probes_disabled(&self, object: ObjectId) -> u64 {
        self.probes_disabled.get(object.0 as usize).copied().unwrap_or(0)
    }

    pub(crate) fn set_probes_disabled(&mut self, object: ObjectId, mask: u64) {
        let index = object.0 as usize;
        if self.probes_disabled.len() <= index {
            if mask == 0 {
                return;
            }
            self.probes_disabled.resize(index + 1, 0);
        }
        self.probes_disabled[index] = mask;
    }

    pub(crate) fn select(&mut self, object: ObjectId, entry: Option<ObjectState>, action: Latent) {
        let Some(mut entry) = entry else {
            self.leave(object);
            if action != Latent::Idle {
                self.set_latent(object, action);
            }
            return;
        };
        entry.latent = action;
        let index = object.0 as usize;
        if self.keys.len() <= index {
            self.keys.resize(index + 1, 0);
        }
        self.keys[index] = entry.key;
        *self.frame_mut(object) = StateFrame::Active(entry);
    }

    pub(crate) fn leave(&mut self, object: ObjectId) {
        self.stir(object);
        if let Some(key) = self.keys.get_mut(object.0 as usize) {
            *key = 0;
        }
        if let Some(entry) = self.objects.get_mut(object.0 as usize) {
            *entry = StateFrame::Inactive(Latent::Idle);
        }
    }

    fn next_generation(&mut self) -> u32 {
        self.generations = self.generations.wrapping_add(1);
        self.generations
    }

    pub(crate) fn forget(&mut self, gone: &FxHashSet<ObjectId>) {
        for &object in gone {
            self.leave(object);
            self.set_probes_disabled(object, 0);
        }
        self.in_end_state.retain(|id| !gone.contains(id));
        self.changed.retain(|id| !gone.contains(id));
        self.framed.retain(|id| !gone.contains(id));
        self.fresh.retain(|id| !gone.contains(id));
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ProbeMasks {
    declared: u64,
    allowed: u64,
}

impl From<&p2_script::State> for ProbeMasks {
    fn from(state: &p2_script::State) -> Self {
        Self { declared: state.probe_mask, allowed: state.ignore_mask }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct StateInfo {
    key: u32,
    parent: Option<(PackageId, usize)>,
    flags: u32,
    probes: ProbeMasks,
}

#[derive(Debug, Clone)]
pub(crate) struct ObjectState {
    probes: u64,
    pub state: (PackageId, usize),
    pub name: NameId,
    pub code_state: (PackageId, usize),
    pub code: Option<usize>,
    pub latent: Latent,
    authority_only: bool,
    pub generation: u32,
    pub key: u32,
}

impl<L: LoaderRef> Vm<L> {
    pub fn state_name(&self, object: ObjectId) -> NameId {
        self.script.states.of(object).map_or(NameId::NONE, |s| s.name)
    }

    pub(crate) fn is_in_state(&mut self, object: ObjectId, name: NameId) -> Result<bool, Error> {
        let mut state = self.script.states.of(object).map(|s| s.state);
        while let Some((package, export)) = state {
            let state_name = self.loader.package(package).package.exports.get(export).map(|e| e.object_name);
            if state_name.is_some_and(|state_name| self.package_name(package, state_name) == name) {
                return Ok(true);
            }
            state = self.state_info((package, export))?.parent;
        }
        Ok(false)
    }

    pub(crate) fn state_entry(&mut self, class: ClassId, state: (PackageId, usize), name: NameId) -> Result<ObjectState, Error> {
        let info = self.state_info(state)?;
        let probes = (self.store.class(class).probes.declared | info.probes.declared) & info.probes.allowed;
        Ok(ObjectState {
            state, name, probes, key: info.key, code_state: state, code: None, generation: self.script.states.next_generation(),
            latent: Latent::Idle,
            authority_only: self.store.class(class).is_actor() && info.flags & STATE_SIMULATED == 0,
        })
    }

    fn state_info(&mut self, (package, export): (PackageId, usize)) -> Result<StateInfo, Error> {
        if let Some(&info) = self.script.lookups.states.get(&(package, export)) {
            return Ok(info);
        }
        let loaded = self.loader.package(package);
        let Some(ScriptObject::State(state)) = read_export(&loaded.package, &loaded.data, export)? else {
            return Err(Error::BadExport(export));
        };
        let info = StateInfo {
            key: u32::try_from(self.script.lookups.states.len() + 1).unwrap_or(u32::MAX),
            parent: self.loader.loaded_export(package, state.base.field.super_field),
            flags: state.flags,
            probes: (&state).into(),
        };
        self.script.lookups.states.insert((package, export), info);
        Ok(info)
    }

    pub(crate) fn is_probing(&self, object: ObjectId, bit: u32) -> bool {
        let Some(class) = self.store.object(object).class else { return false };
        if !self.has_state_frame(object) {
            return true;
        }
        let states = &self.script.states;
        let probes = if let Some(active) = states.of(object) {
            active.probes
        } else if states.fresh.contains(&object) {
            u64::MAX
        } else {
            let masks = self.store.class(class).probes;
            masks.declared & masks.allowed
        };
        probes & !states.probes_disabled(object) & (1 << bit) != 0
    }

    pub(crate) fn change_probe(&mut self, object: ObjectId, bit: u32, enable: bool) {
        let mask = 1_u64 << bit;
        let states = &mut self.script.states;
        let disabled = states.probes_disabled(object);
        let updated = if enable {
            if states.fresh.contains(&object) && let Some(class) = self.store.object(object).class {
                let masks = self.store.class(class).probes;
                if masks.declared & masks.allowed & mask == 0 {
                    return;
                }
            }
            disabled & !mask
        } else {
            disabled | mask
        };
        if updated != disabled {
            states.stir(object);
            states.set_probes_disabled(object, updated);
        }
    }

    pub(crate) fn object_state_key(&self, object: ObjectId) -> u32 {
        self.script.states.keys.get(object.0 as usize).copied().unwrap_or(0)
    }

    pub fn find_object_function(&mut self, object: ObjectId, name: &str) -> Result<Option<Arc<Function>>, Error> {
        let name = self.intern(name);
        self.find_object_function_id(object, name)
    }

    pub fn find_object_function_id(&mut self, object: ObjectId, name: NameId) -> Result<Option<Arc<Function>>, Error> {
        let Some(class) = self.store.object(object).class else { return Ok(None) };
        let (start, key) = self.script.states.of(object).map_or((None, 0), |s| (Some(s.state), s.key));
        if let Some(found) = self.script.lookups.functions.get(&(class, key, name)) {
            return Ok(found.clone());
        }
        self.count(crate::profiling::Work::FunctionSearch);
        let text = self.store.name(name).to_owned();
        let mut found = None;
        let mut state = start;
        while let Some((package, export)) = state {
            if let Some((package, export)) = self.find_child(package, export, &text, false)? {
                found = Some(self.load_function(package, export)?);
                break;
            }
            state = self.state_info((package, export))?.parent;
        }
        if found.is_none() {
            found = self.find_function_id(class, name)?;
        }
        self.script.lookups.functions.insert((class, key, name), found.clone());
        Ok(found)
    }

    pub(crate) fn has_state_frame(&self, object: ObjectId) -> bool {
        self.store.is_a(object, Kind::Actor) || self.script.states.framed.contains(&object)
    }

    pub(crate) fn init_execution(&mut self, object: ObjectId) {
        self.script.states.leave(object);
        self.script.states.set_probes_disabled(object, 0);
        self.script.states.framed.insert(object);
        self.script.states.fresh.insert(object);
    }

    pub(crate) fn log_goto_failure(&mut self, object: ObjectId, state: NameId, label: NameId, missing: MissingGoto) {
        let reason = match missing {
            MissingGoto::State => "State",
            MissingGoto::Label => "Label",
        };
        let receiver = self.object_full_name(object);
        let (state, label) = (self.store.name(state), self.store.name(label));
        self.log_frame("Error", &format!("{receiver}: GotoState ({state}::{label}) FAILED ({reason} not found)"));
    }

    pub fn goto_state(&mut self, object: ObjectId, state: NameId, label: NameId) -> Result<(), Error> {
        self.goto_state_from(object, self.state_name(object), state, label)
    }

    pub(crate) fn goto_state_from(&mut self, object: ObjectId, start: NameId, state: NameId, label: NameId) -> Result<(), Error> {
        if state != start && !self.switch_state(object, state, label)? {
            return Ok(());
        }
        let target = if label == NameId::NONE { self.script.lookups.class_names.begin } else { label };
        self.goto_label(object, target, None)?;
        if label != NameId::NONE && self.script.states.of(object).is_none_or(|entry| entry.code.is_none()) {
            self.log_goto_failure(object, state, label, MissingGoto::Label);
        }
        Ok(())
    }

    fn switch_state(&mut self, object: ObjectId, state: NameId, label: NameId) -> Result<bool, Error> {
        let Some(class) = self.store.object(object).class else { return Ok(false) };
        self.script.states.set_latent(object, Latent::Idle);
        let auto = state == self.script.lookups.class_names.auto;
        let (target, state) = if auto {
            match self.auto_state(class)? {
                Some((target, name)) => (Some(target), name),
                None => (None, NameId::NONE),
            }
        } else if state == NameId::NONE {
            (None, state)
        } else {
            (self.class_state(class, state)?, state)
        };
        let current = self.script.states.of(object).map(|s| s.state);
        let changed = current != target;
        if changed && current.is_some() && !self.script.states.in_end_state.contains(&object) {
            self.script.states.changed.remove(&object);
            self.script.states.in_end_state.insert(object);
            let ended = self.event(object, Event::EndState, Vec::new());
            self.script.states.in_end_state.remove(&object);
            ended?;
            if self.script.states.changed.contains(&object) {
                return Ok(false);
            }
        }
        // EndState may start another wait. Only the subsequent label lookup cancels it.
        let action = self.script.states.latent(object);
        let entry = target.map(|target| self.state_entry(class, target, state)).transpose()?;
        self.script.states.select(object, entry, action);
        self.script.states.set_probes_disabled(object, 0);
        self.script.states.fresh.remove(&object);
        self.script.states.stir(object);
        if changed && target.is_some() {
            self.script.states.changed.remove(&object);
            self.event(object, Event::BeginState, Vec::new())?;
            if self.script.states.changed.contains(&object) {
                return Ok(false);
            }
        }
        if target.is_some() {
            self.script.states.changed.insert(object);
        } else if state != NameId::NONE {
            self.log_goto_failure(object, state, label, MissingGoto::State);
        }
        Ok(target.is_some())
    }

    pub(crate) fn goto_label(&mut self, object: ObjectId, label: NameId, running: Option<(PackageId, usize)>) -> Result<Option<usize>, Error> {
        self.script.states.set_latent(object, Latent::Idle);
        let Some(state) = self.script.states.of(object).map(|s| s.state) else { return Ok(None) };
        let (code_state, code) = self.find_label(state, label)?;
        if code.is_some() && running == Some(code_state) {
            return Ok(code);
        }
        let generation = self.script.states.next_generation();
        if let Some(entry) = self.script.states.of_mut(object) {
            entry.code_state = code_state;
            entry.code = code;
            entry.generation = generation;
        }
        Ok(None)
    }

    pub(crate) fn start_sleep(&mut self, actor: ObjectId, seconds: f32) {
        self.store.set_undrawn(actor, classes::Actor::LatentFloat, Value::Float(seconds));
        self.script.states.set_latent(actor, Latent::Sleep(seconds));
    }

    pub(crate) fn live_latent(&self, object: ObjectId, action: Latent) -> Latent {
        match action {
            Latent::Sleep(seconds) => Latent::Sleep(self.store.read_or(object, classes::Actor::LatentFloat, seconds)),
            Latent::Animation(waiter, channel) => {
                let current = self.store.read_or(waiter, classes::Actor::LatentFloat, channel as f32);
                Latent::Animation(waiter, current as i32)
            }
            other => other,
        }
    }

    pub fn tick(&mut self, object: ObjectId, delta: f32) -> Result<(), Error> {
        let mut budget = MAX_STATEMENTS;
        let Some(state) = self.script.states.of(object) else { return Ok(()) };
        if state.code.is_none() || self.store.is_deleted(object) {
            return Ok(());
        }
        if state.authority_only && self.store.read_or(object, classes::Actor::Role, ENetRole::Authority as u8) < ENetRole::Authority as u8 {
            return Ok(());
        }
        if state.latent != Latent::Idle && !self.poll_latent(object, state.latent, state.generation, delta)? {
            return Ok(());
        }
        let mut changes = 0;
        loop {
            let Some((start, code_state, generation, state)) = self.script.states.of(object).map(|s| (s.code, s.code_state, s.generation, s.state)) else { return Ok(()) };
            let Some(mut pc) = start else { return Ok(()) };
            let code = self.load_function(code_state.0, code_state.1)?;
            let mut frame = self.state_frame(&code, object)?;
            let compiled = self.compiled(&code);
            let replaced = loop {
                if pc >= code.statements.len() || self.store.is_deleted(object) {
                    break false;
                }
                let Some(left) = budget.checked_sub(1) else {
                    if let Some(entry) = self.script.states.of_mut(object) {
                        entry.code = None;
                    }
                    return Err(Error::Unsupported("state code never sleeps".to_owned()));
                };
                budget = left;
                let flow = self.exec_statement(&mut frame, &compiled, pc)?;
                let Some(entry) = self.script.states.of_mut(object).filter(|s| s.generation == generation) else { break true };
                match flow {
                    crate::interp::StepResult::Next => pc += 1,
                    crate::interp::StepResult::Goto(index) => pc = index,
                    crate::interp::StepResult::End => break false,
                }
                if entry.latent != Latent::Idle {
                    entry.code = Some(pc);
                    self.give_locals(frame.locals);
                    return Ok(());
                }
            };
            self.give_locals(frame.locals);
            if !replaced {
                if let Some(entry) = self.script.states.of_mut(object) {
                    entry.code = None;
                }
                return Ok(());
            }
            if self.script.states.of(object).map(|s| s.state) != Some(state) {
                changes += 1;
                if changes == MAX_STATE_CHANGES {
                    return Ok(());
                }
            }
        }
    }

    fn poll_latent(&mut self, object: ObjectId, action: Latent, generation: u32, delta: f32) -> Result<bool, Error> {
        let done = match self.live_latent(object, action) {
            Latent::Idle => return Ok(true),
            Latent::Sleep(seconds) => {
                let left = seconds - delta;
                self.store.set_undrawn(object, classes::Actor::LatentFloat, Value::Float(left));
                let awake = f64::from(left) < f64::from(delta) * 0.5;
                if !awake {
                    self.script.states.set_latent(object, Latent::Sleep(left));
                    return Ok(false);
                }
                true
            }
            Latent::Animation(actor, channel) => self.anim_finished(actor, channel),
            Latent::Interpolation(actor) => self.interpolation_finished(actor),
            Latent::Move(movement) => self.poll_latent_move(object, movement, delta)?,
        };
        // A movement callback can replace the frame. Only clear our own wait, then step the current frame.
        let Some(entry) = self.script.states.of_mut(object) else { return Ok(false) };
        if done && entry.generation == generation {
            entry.latent = Latent::Idle;
        }
        Ok(entry.latent == Latent::Idle)
    }

    fn class_state(&mut self, class: ClassId, name: NameId) -> Result<Option<(PackageId, usize)>, Error> {
        if let Some(&found) = self.script.lookups.class_states.get(&(class, name)) {
            return Ok(found);
        }
        let text = self.store.name(name).to_owned();
        let mut found = None;
        let mut next = Some(class);
        while let Some(of) = next {
            next = self.store.class(of).super_class;
            found = self.find_child(self.store.class(of).package, self.store.class(of).export, &text, true)?;
            if found.is_some() {
                break;
            }
        }
        self.script.lookups.class_states.insert((class, name), found);
        Ok(found)
    }

    fn auto_state(&mut self, class: ClassId) -> Result<Option<((PackageId, usize), NameId)>, Error> {
        if let Some(&found) = self.script.lookups.auto_states.get(&class) {
            return Ok(found);
        }
        let mut found = None;
        let mut next = Some(class);
        'chain: while let Some(of) = next {
            next = self.store.class(of).super_class;
            let (package, export) = (self.store.class(of).package, self.store.class(of).export);
            let states: Vec<(String, (PackageId, usize))> = self
                .children_of(package, export)?
                .iter()
                .filter(|((_, is_state), _)| *is_state)
                .map(|((name, _), &at)| (name.clone(), at))
                .collect();
            for (name, (state_package, state_export)) in states {
                if self.state_info((state_package, state_export))?.flags & STATE_AUTO != 0 {
                    found = Some(((state_package, state_export), self.intern(&name)));
                    break 'chain;
                }
            }
        }
        self.script.lookups.auto_states.insert(class, found);
        Ok(found)
    }

    pub fn event(&mut self, object: ObjectId, name: impl EventKey, args: impl IntoIterator<Item = Value>) -> Result<(), Error> {
        let Some((function, class)) = self.event_function(object, name)? else { return Ok(()) };
        self.call(&function, Some(object), class, args).map(drop)
    }

    pub(crate) fn event_value(&mut self, object: ObjectId, name: impl EventKey, args: impl IntoIterator<Item = Value>) -> Result<Option<Value>, Error> {
        let Some((function, class)) = self.event_function(object, name)? else { return Ok(None) };
        self.call(&function, Some(object), class, args)
    }

    pub(crate) fn event_outs(&mut self, object: ObjectId, name: impl EventKey, args: Vec<Value>) -> Result<Option<Vec<Value>>, Error> {
        let Some((function, class)) = self.event_function(object, name)? else { return Ok(None) };
        let (_, outs) = self.run(&function, Some(object), class, args, crate::interp::NativeOutputs::default())?;
        Ok(Some(outs))
    }

    fn event_function(&mut self, object: ObjectId, name: impl EventKey) -> Result<Option<(Arc<Function>, ClassId)>, Error> {
        self.count(crate::profiling::Work::Event);
        let (name, probe) = name.resolve(self);
        if let Some(bit) = probe
            && !self.is_probing(object, bit)
        {
            self.count(crate::profiling::Work::EventNotProbed);
            return Ok(None);
        }
        if self.store.is_deleted(object) {
            return Ok(None);
        }
        if self.store.is_a(object, Kind::Actor)
            && let Some(level) = self.store.read_or(object, classes::Actor::Level, None)
            && !self.store.read_or(level, classes::LevelInfo::bBegunPlay, false)
        {
            return Ok(None);
        }
        let Some(function) = self.find_object_function_id(object, name)? else {
            self.count(crate::profiling::Work::EventNoFunction);
            return Ok(None);
        };
        Ok(self.store.object(object).class.map(|class| (function, class)))
    }

    fn find_label(&mut self, state: (PackageId, usize), label: NameId) -> Result<((PackageId, usize), Option<usize>), Error> {
        let mut node = Some(state);
        while let Some(current) = node {
            let code = self.load_function(current.0, current.1)?;
            let index = code.labels.get(&label).and_then(|offset| code.statements.binary_search_by_key(offset, |s| s.offset).ok());
            if index.is_some() {
                return Ok((current, index));
            }
            node = self.state_info(current)?.parent;
        }
        Ok((state, None))
    }
}

#[cfg(test)]
mod transitions;

#[cfg(test)]
mod rest_tests {
    use super::*;

    #[test]
    fn a_stirred_actor_is_no_longer_known_to_rest() {
        let mut states = States::default();
        let actor = ObjectId(7);
        assert_eq!(states.rested_at(actor), None);
        states.set_rested(actor, None);
        assert_eq!(states.rested_at(actor), None);
        states.set_rested(actor, Some(0));
        assert_eq!(states.rested_at(actor), Some(0));
        states.set_rested(actor, Some(12));
        assert_eq!(states.rested_at(actor), Some(12));
        assert!(states.of_mut(actor).is_none());
        assert_eq!(states.rested_at(actor), None);
        states.set_rested(actor, Some(12));
        states.leave(actor);
        assert_eq!(states.rested_at(actor), None);
    }
}

#[cfg(test)]
mod event_tests {
    use super::Event::*;
    use super::{EVENT_NAMES, PROBE_NAMES, probe_bit};

    #[test]
    fn each_event_name_is_its_variant_and_keeps_its_probe_bit() {
        let all = super::Event::ALL;
        assert_eq!(all.len(), EVENT_NAMES.len());
        for (index, event) in all.into_iter().enumerate() {
            let name = EVENT_NAMES[index];
            assert_eq!(event as usize, index);
            assert_eq!(format!("{event:?}"), name);
            let exact = PROBE_NAMES.iter().position(|&probe| probe == name).map(|bit| bit as u32);
            assert_eq!(probe_bit(name), exact, "{name}");
        }
        assert_eq!(probe_bit(EVENT_NAMES[Touch as usize]), Some(13));
        assert_eq!(probe_bit(EVENT_NAMES[PhysicsVolumeChange as usize]), Some(12));
        assert_eq!(probe_bit(EVENT_NAMES[NotifyHeadVolumeChange as usize]), Some(51));
    }
}

#[cfg(test)]
mod fixture_tests {
    use std::sync::Arc;

    use p2_package::Loader;
    use p2_script::flags::CPF_PARM;
    use p2_test_package::token::Token;
    use p2_test_package::{PackageBuilder, PropertyType, Script};

    use crate::{NameId, Value, Vm};

    pub(super) fn load(package: &PackageBuilder, dir: &str) -> Vm<Arc<Loader>> {
        let dir = package.write_to_temp(dir).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        Vm::new(Arc::new(loader))
    }

    #[test]
    fn a_goto_to_the_current_state_keeps_disabled_probes_and_one_to_a_missing_state_leaves_the_state() {
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Door", None);
        let state = package.state(class, "Open");
        let begin = package.name("Begin");
        package.script(state, Script::new().token(Token::Stop).label_table(&[(begin, 0)]));

        let mut vm = load(&package, "goto-state");
        let class = vm.find_class("Fixture", "Door").unwrap();
        let door = vm.new_object(class, None);
        let (open, missing) = (vm.intern("Open"), vm.intern("Missing"));
        let touch = 1_u64 << 13;
        vm.goto_state(door, open, NameId::NONE).unwrap();
        vm.script.states.set_probes_disabled(door, touch);
        vm.script.states.changed.clear();
        vm.goto_state(door, open, NameId::NONE).unwrap();
        assert_eq!(vm.script.states.probes_disabled(door), touch);
        assert!(!vm.script.states.changed.contains(&door));
        assert_eq!(vm.script.states.of(door).and_then(|s| s.code), Some(0));

        vm.goto_state(door, missing, NameId::NONE).unwrap();
        assert_eq!(vm.state_name(door), NameId::NONE);
        assert_eq!(vm.script.states.probes_disabled(door), 0);
        assert!(!vm.script.states.changed.contains(&door));
    }

    #[test]
    fn a_fresh_frame_probes_every_name_then_the_class_masks_apply_outside_a_state_and_the_states_inside_it() {
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Door", None);
        package.probe(class, 13);
        let open = package.state(class, "Open");
        package.probe(open, 36);
        let shut = package.state(class, "Shut");
        let begin = package.name("Begin");
        for state in [open, shut] {
            package.script(state, Script::new().token(Token::Stop).label_table(&[(begin, 0)]));
        }

        let mut vm = load(&package, "probe-masks");
        let class = vm.find_class("Fixture", "Door").unwrap();
        let doors = [(); 2].map(|()| vm.new_object(class, None));
        let (open, shut) = (vm.intern("Open"), vm.intern("Shut"));
        let probing = |vm: &mut Vm<Arc<Loader>>, door| [13, 15, 36].map(|bit| vm.is_probing(door, bit));
        for door in doors {
            vm.init_execution(door);
            assert_eq!(probing(&mut vm, door), [true; 3]);
        }
        for door in doors {
            vm.goto_state(door, open, NameId::NONE).unwrap();
            assert_eq!(probing(&mut vm, door), [true, false, true]);
        }
        vm.goto_state(doors[0], shut, NameId::NONE).unwrap();
        assert_eq!(probing(&mut vm, doors[0]), [false; 3]);
        vm.goto_state(doors[0], NameId::NONE, NameId::NONE).unwrap();
        assert_eq!(probing(&mut vm, doors[0]), [true, false, false]);
        vm.script.states.set_probes_disabled(doors[1], 1 << 36);
        assert_eq!(probing(&mut vm, doors[1]), [true, false, false]);
    }

    #[test]
    fn an_event_skips_a_deleted_object_and_a_direct_call_does_not() {
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Thing", None);
        let count = package.int_property(class, "Count", 0);
        package.property(class, "bDeleteMe", PropertyType::Bool, 0);
        package.default_int(class, "Count", 1);
        let set_count = package.function(class, "SetCount", 0);
        let new_count = package.int_property(set_count, "NewCount", CPF_PARM);
        let assign = Script::new().token(Token::Let).token(Token::InstanceVariable).object(count).token(Token::LocalVariable).object(new_count);
        package.script(set_count, assign.token(Token::Return).token(Token::Nothing));

        let mut vm = load(&package, "deleted-events");
        let class = vm.find_class("Fixture", "Thing").unwrap();
        let thing = vm.new_object(class, None);
        assert!(vm.store.set(thing, "bDeleteMe", Value::Bool(true)));
        vm.event(thing, "SetCount", [Value::Int(5)]).unwrap();
        assert_eq!(vm.store.get(thing, "Count"), Some(Value::Int(1)));

        let function = vm.find_function(class, "SetCount").unwrap().unwrap();
        vm.call(&function, Some(thing), class, [Value::Int(5)]).unwrap();
        assert_eq!(vm.store.get(thing, "Count"), Some(Value::Int(5)));
    }

    #[test]
    fn an_actor_gets_events_only_once_its_level_has_begun_play() {
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.property(actor, "Level", PropertyType::Object, 0);
        let count = package.int_property(actor, "Count", 0);
        let level = package.class("LevelInfo", Some(actor));
        package.property(level, "bBegunPlay", PropertyType::Bool, 0);
        let set_count = package.function(actor, "SetCount", 0);
        let new_count = package.int_property(set_count, "NewCount", CPF_PARM);
        let assign = Script::new().token(Token::Let).token(Token::InstanceVariable).object(count).token(Token::LocalVariable).object(new_count);
        package.script(set_count, assign.token(Token::Return).token(Token::Nothing));

        let mut vm = load(&package, "begun-play-events");
        let level_class = vm.find_class("Fixture", "LevelInfo").unwrap();
        let level = vm.new_object(level_class, None);
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let thing = vm.new_object(class, None);
        assert!(vm.store.set(thing, "Level", Value::Object(Some(level))));
        vm.event(thing, "SetCount", [Value::Int(5)]).unwrap();
        assert_eq!(vm.store.get(thing, "Count"), Some(Value::Int(0)));
        assert!(vm.store.set(level, "bBegunPlay", Value::Bool(true)));
        vm.event(thing, "SetCount", [Value::Int(5)]).unwrap();
        assert_eq!(vm.store.get(thing, "Count"), Some(Value::Int(5)));
    }
}
