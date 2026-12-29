use p2_math::{RETAIL_UNITS_PER_TURN, Rotator, Vector};
use crate::interp::{float, int};
use crate::natives::vec3;
use crate::enums::{ECamOrientation, EPathStyle, ESAStatus, ESceneProp};
use crate::screen::{COLOR_CHANNELS, FLASH_SCALE};

use crate::{Encroachment, Error, Kind, LoaderRef, NameId, ObjectId, ObjectStore, Prop, Value, Vm};
use crate::classes;

const SAMPLES: usize = 100;
const LAST_SAMPLE: i32 = SAMPLES as i32 - 1;
const MIN_PCT: f32 = 1e-4;
const MAX_PCT: f32 = 100.0;
const SKIP_MARGIN: f32 = 0.01;
// A linear move's control points sit a third of the way in from each end; retail's divisor is unread (unverified).
const LINEAR_CONTROL_SPLIT: f32 = 3.0;
const CAM_ORIENTATION: &str = "CamOrientation";
const PREV_ORIENTATION: &str = "PrevOrientation";
const ORIENTATIONS: [&str; 2] = [CAM_ORIENTATION, PREV_ORIENTATION];
const ROT_INTERPOLATOR: &str = "RotInterpolator";
const AXES: [&str; 3] = ["X", "Y", "Z"];
const RANGE_MIN: &str = "Min";
const RANGE_MAX: &str = "Max";
const FADE_COLOR: &str = "FadeColor";
const FOV_RANGE: &str = "FOV";
const SCENE_SPEED_RANGE: &str = "SceneSpeed";
const GAME_SPEED_RANGE: &str = "GameSpeed";
const SHAKE_RANGE: &str = "Shake";

#[derive(Default)]
pub(crate) struct SceneManagers {
    scanned_to: u32,
    ids: Vec<ObjectId>,
}

impl SceneManagers {
    pub(crate) fn joined(&mut self, actor: ObjectId) {
        if actor.0 < self.scanned_to {
            *self = Self::default();
        }
    }
}

#[derive(Clone, Copy)]
enum Orientation {
    Mode,
    LookAt,
    LookAtTag,
    EaseInTime,
    ReversePitch,
    ReverseYaw,
    ReverseRoll,
    Action,
    PctInStart,
    PctInEnd,
    PctInDuration,
    StartingRotation,
}

impl Orientation {
    const REVERSE: [Self; 3] = [Self::ReversePitch, Self::ReverseYaw, Self::ReverseRoll];

    fn of(self, holder: &'static str) -> [&'static str; 2] {
        let member = match self {
            Self::Mode => "CamOrientation",
            Self::LookAt => "LookAt",
            Self::LookAtTag => "LookAtTag",
            Self::EaseInTime => "EaseIntime",
            Self::ReversePitch => "bReversePitch",
            Self::ReverseYaw => "bReverseYaw",
            Self::ReverseRoll => "bReverseRoll",
            Self::Action => "MA",
            Self::PctInStart => "PctInStart",
            Self::PctInEnd => "PctInEnd",
            Self::PctInDuration => "PctInDuration",
            Self::StartingRotation => "StartingRotation",
        };
        [holder, member]
    }

    fn current(self) -> [&'static str; 2] {
        self.of(CAM_ORIENTATION)
    }
}

#[derive(Clone, Copy)]
enum SubAction {
    Orientation,
    Fade,
    Fov,
    SceneSpeed,
    GameSpeed,
    CameraShake,
    Trigger,
    CameraEffect,
    Title,
    SceneProps,
}

const SUB_ACTIONS: [(Kind, SubAction); 10] = [
    (Kind::SubActionOrientation, SubAction::Orientation),
    (Kind::SubActionFade, SubAction::Fade),
    (Kind::SubActionFOV, SubAction::Fov),
    (Kind::SubActionSceneSpeed, SubAction::SceneSpeed),
    (Kind::SubActionGameSpeed, SubAction::GameSpeed),
    (Kind::SubActionCameraShake, SubAction::CameraShake),
    (Kind::SubActionTrigger, SubAction::Trigger),
    (Kind::SubActionCameraEffect, SubAction::CameraEffect),
    (Kind::SubActionTitle, SubAction::Title),
    (Kind::SubActionSceneProps, SubAction::SceneProps),
];

#[derive(Clone, Copy)]
enum Interpolator {
    Done,
    Value,
    Speed,
    TotalTime,
    RemainingTime,
    Acceleration,
}

impl Interpolator {
    fn path(self) -> [&'static str; 2] {
        let member = match self {
            Self::Done => "bDone",
            Self::Value => "_value",
            Self::Speed => "_speed",
            Self::TotalTime => "_totalTime",
            Self::RemainingTime => "_remainingTime",
            Self::Acceleration => "_acceleration",
        };
        [ROT_INTERPOLATOR, member]
    }
}

fn rotation(v: Vector) -> [f32; 3] {
    let Rotator { pitch, yaw, .. } = v.rotation();
    [pitch as f32, yaw as f32, 0.0]
}

fn progress(value: f32) -> f32 {
    if value.is_nan() || value < MIN_PCT {
        MIN_PCT
    } else {
        value.min(1.0)
    }
}

fn bezier(points: [Vector; 4], count: usize) -> (Vec<Vector>, f32) {
    let [p0, p1, p2, p3] = points;
    let mut samples = Vec::with_capacity(count);
    let mut length = 0.0;
    for i in 0..count {
        let t = i as f32 / (count - 1).max(1) as f32;
        let u = 1.0 - t;
        let point: Vector = [0, 1, 2].map(|k| u * u * u * p0[k] + 3.0 * t * u * u * p1[k] + 3.0 * t * t * u * p2[k] + t * t * t * p3[k]).into();
        if let Some(&last) = samples.last() {
            length += (point - last).size();
        }
        samples.push(point);
    }
    (samples, length)
}

impl<L: LoaderRef> Vm<L> {
    fn vectors_in(&self, object: ObjectId, property: impl crate::PropertyName) -> Vec<Vector> {
        match self.store.get(object, property) {
            Some(Value::Array(list)) => list.iter().map(|v| vec3(Some(v))).collect(),
            _ => Vec::new(),
        }
    }

    fn float_at(&self, object: ObjectId, path: &[&str]) -> f32 {
        self.store.get_path(object, path).as_ref().map_or(0.0, float)
    }

    pub(crate) fn construct_scene_manager(&mut self, scene: ObjectId) {
        for orientation in ORIENTATIONS {
            self.store.set_path(scene, &[orientation, CAM_ORIENTATION], Value::Byte(ECamOrientation::Interpolate as u8));
        }
        self.store.set_path(scene, &Interpolator::Done.path(), Value::Int(1));
        self.store.set_path(scene, &Interpolator::Value.path(), Value::Float(1.0));
    }

    pub(crate) fn total_scene_time(&self, scene: ObjectId) -> f32 {
        self.store.object_list(scene, classes::SceneManager::Actions).into_iter()
            .fold(0.0, |time, action| time + self.store.read_or(action, classes::MatAction::Duration, 0.0))
    }

    fn prev_action(&self, scene: ObjectId, action: ObjectId) -> Option<ObjectId> {
        let actions = || self.store.objects_of(scene, classes::SceneManager::Actions).flatten();
        actions().take_while(|&a| a != action).last().or_else(|| actions().last())
    }

    fn next_action(&self, scene: ObjectId, action: ObjectId) -> Option<ObjectId> {
        let actions = || self.store.objects_of(scene, classes::SceneManager::Actions).flatten();
        actions().skip_while(|&a| a != action).nth(1).or_else(|| actions().next())
    }

    fn path_samples(&mut self, scene: ObjectId, from: ObjectId) -> Vec<Vector> {
        let Some(to) = self.next_action(scene, from).filter(|&to| to != from) else { return Vec::new() };
        let (Some(start), Some(end)) = (self.store.read_or(from, classes::MatAction::IntPoint, None), self.store.read_or(to, classes::MatAction::IntPoint, None)) else { return Vec::new() };
        let (p0, p3) = (self.store.vector(start, classes::Actor::Location), self.store.vector(end, classes::Actor::Location));
        let bezier_style = self.store.is_a(to, Kind::ActionMoveCamera) && EPathStyle::from_byte(self.store.read_or(to, classes::ActionMoveCamera::PathStyle, 0u8)) == Some(EPathStyle::Bezier);
        let (p1, p2) = if bezier_style {
            ((p0 + self.store.vector(from, classes::MatAction::StartControlPoint)), (p3 + self.store.vector(to, classes::MatAction::EndControlPoint)))
        } else {
            let difference = p3 - p0;
            let length = difference.size();
            let direction = if length * length > 1e-8 { difference * (1.0 / length) } else { difference };
            let third = direction * (length / LINEAR_CONTROL_SPLIT);
            ((p0 + third), (p3 - third))
        };
        let (samples, length) = bezier([p0, p1, p2, p3], SAMPLES);
        self.store.set(to, classes::MatAction::PathLength, Value::Float(length));
        samples
    }

    pub(crate) fn prepare_path(&mut self, scene: ObjectId) {
        let mut all = Vec::new();
        for action in self.store.object_list(scene, classes::SceneManager::Actions) {
            let samples = self.prev_action(scene, action).map(|prev| self.path_samples(scene, prev)).unwrap_or_default();
            all.extend(samples.iter().copied().map(Value::Vector));
            self.store.set(action, classes::MatAction::SampleLocations, Value::Array(samples.into_iter().map(Value::Vector).collect()));
            let velocity = self.store.read_or(action, classes::MatAction::PathVelocity, 0.0);
            if self.store.read_or(action, classes::MatAction::bConstantPathVelocity, false) && velocity != 0.0 {
                let duration = self.store.read_or(action, classes::MatAction::PathLength, 0.0) / velocity;
                self.store.set(action, classes::MatAction::Duration, Value::Float(duration));
            }
        }
        self.store.set(scene, classes::SceneManager::SampleLocations, Value::Array(all));
    }

    fn set_scene_start_time(&mut self, scene: ObjectId) {
        let total = self.total_scene_time(scene);
        self.store.set(scene, classes::SceneManager::TotalSceneTime, Value::Float(total));
        self.store.set(scene, classes::SceneManager::CurrentTime, Value::Float(0.0));
        let mut all = Vec::new();
        let mut start = 0.0;
        for action in self.store.object_list(scene, classes::SceneManager::Actions) {
            let duration = self.store.read_or(action, classes::MatAction::Duration, 0.0);
            let (first, last) = (start / total, (duration + start) / total);
            self.store.set(action, classes::MatAction::PctStarting, Value::Float(first));
            self.store.set(action, classes::MatAction::PctEnding, Value::Float(last));
            self.store.set(action, classes::MatAction::PctDuration, Value::Float(last - first));
            for sub_action in self.store.object_list(action, classes::MatAction::SubActions) {
                let delay = self.store.read_or(sub_action, classes::MatSubAction::Delay, 0.0);
                let (first, last) = ((delay + start) / total, (delay + start + self.store.read_or(sub_action, classes::MatSubAction::Duration, 0.0)) / total);
                self.store.set(sub_action, classes::MatSubAction::Status, Value::Byte(ESAStatus::Waiting as u8));
                self.store.set(sub_action, classes::MatSubAction::PctStarting, Value::Float(first));
                self.store.set(sub_action, classes::MatSubAction::PctEnding, Value::Float(last));
                self.store.set(sub_action, classes::MatSubAction::PctDuration, Value::Float(last - first));
                if self.store.is_a(sub_action, Kind::SubActionOrientation) {
                    let ease_end = self.float_at(sub_action, &Orientation::EaseInTime.current()) / total + first;
                    for (member, value) in [(Orientation::PctInStart, first), (Orientation::PctInEnd, ease_end), (Orientation::PctInDuration, ease_end - first)] {
                        self.store.set_path(sub_action, &member.current(), Value::Float(value));
                    }
                }
                all.push(Value::Object(Some(sub_action)));
            }
            start += duration;
        }
        self.store.set(scene, classes::SceneManager::SubActions, Value::Array(all));
    }

    fn scene_started(&mut self, scene: ObjectId) -> Result<(), Error> {
        self.store.set(scene, classes::SceneManager::bIsRunning, Value::Bool(true));
        let first = self.store.object_list(scene, classes::SceneManager::Actions).first().copied();
        if self.vectors_in(scene, classes::SceneManager::SampleLocations).is_empty() && first.is_some_and(|first| self.vectors_in(first, classes::MatAction::SampleLocations).is_empty()) {
            self.prepare_path(scene);
        }
        self.set_scene_start_time(scene);
        self.event(scene, crate::states::Event::SceneStarted, Vec::new())?;
        for orientation in ORIENTATIONS {
            if let Some(value) = self.store.get(scene, orientation).as_ref().map(zero_like) {
                self.store.set(scene, orientation, value);
            }
        }
        self.store.set(scene, classes::SceneManager::SceneSpeed, Value::Float(1.0));
        self.store.set(scene, classes::SceneManager::TimeDilation, Value::Float(1.0));
        self.store.set(scene, classes::SceneManager::CurrentAction, Value::Object(None));
        Ok(())
    }

    fn scene_ended(&mut self, scene: ObjectId) -> Result<(), Error> {
        self.store.set(scene, classes::SceneManager::bIsRunning, Value::Bool(false));
        self.store.set(scene, classes::SceneManager::bIsSceneStarted, Value::Bool(false));
        self.store.set_path(scene, &Orientation::Action.of(PREV_ORIENTATION), Value::Int(0));
        self.event(scene, crate::states::Event::SceneEnded, Vec::new())?;
        for action in self.store.object_list(scene, classes::SceneManager::Actions) {
            for sub_action in self.store.object_list(action, classes::MatAction::SubActions) {
                if self.store.is_a(sub_action, Kind::SubActionOrientation) && self.orientation_mode(sub_action) == Some(ECamOrientation::LookAtActor) {
                    self.store.set_path(sub_action, &Orientation::LookAt.current(), Value::Object(None));
                }
            }
        }
        self.store.set(scene, classes::SceneManager::SampleLocations, Value::Array(Vec::new()));
        if let Some(level) = self.level()
            && let Some(game) = self.store.read_or(level, classes::LevelInfo::Game, None)
        {
            let speed = self.store.get(game, classes::GameInfo::GameSpeed).unwrap_or(Value::Float(1.0));
            self.store.set(level, classes::LevelInfo::TimeDilation, speed);
        }
        Ok(())
    }

    pub(crate) fn sound_in_scene(&mut self, actor: Option<ObjectId>) -> bool {
        actor.is_some() && self.running_scene().is_some()
    }

    pub(crate) fn running_scene(&mut self) -> Option<ObjectId> {
        self.scene_manager(|store, scene| !store.is_deleted(scene) && store.read(scene, classes::SceneManager::bIsRunning))
    }

    pub(crate) fn scene_manager(&mut self, test: impl Fn(&ObjectStore, ObjectId) -> bool) -> Option<ObjectId> {
        let (store, scenes) = (&self.store, &mut self.world.scene_managers);
        scenes.ids.extend(store.actor_ids.range(ObjectId(scenes.scanned_to)..).copied().filter(|&actor| store.is_a(actor, Kind::SceneManager)));
        scenes.scanned_to = store.objects.len() as u32;
        scenes.ids.iter().copied().find(|&scene| store.actor_ids.contains(&scene) && test(store, scene))
    }

    pub(crate) fn scene_tick(&mut self, scene: ObjectId, delta: f32) -> Result<(), Error> {
        if !self.store.read_or(scene, classes::SceneManager::bIsRunning, false) {
            return Ok(());
        }
        if !self.store.read_or(scene, classes::SceneManager::bIsSceneStarted, false) {
            self.store.set(scene, classes::SceneManager::bIsSceneStarted, Value::Bool(true));
            self.scene_started(scene)?;
            let Some(viewer) = self.store.read_or(scene, classes::SceneManager::Viewer, None) else {
                self.diagnostics.log.push(format!("{}: scene started without a Viewer", self.store.object(scene).path));
                return Ok(());
            };
            if let Some(&first) = self.store.object_list(scene, classes::SceneManager::Actions).first()
                && let Some(point) = self.store.read_or(first, classes::MatAction::IntPoint, None)
            {
                let rotation = self.store.rotator_of(point, classes::Actor::Rotation);
                self.store.set(viewer, classes::Actor::Rotation, Value::Rotator(rotation));
            }
        } else {
            self.tick_rotation_interpolator(scene, delta);
            let time = self.store.read_or(scene, classes::SceneManager::SceneSpeed, 0.0) * delta + self.store.read_or(scene, classes::SceneManager::CurrentTime, 0.0);
            self.store.set(scene, classes::SceneManager::CurrentTime, Value::Float(time));
        }
        let Some(viewer) = self.store.read_or(scene, classes::SceneManager::Viewer, None) else { return Ok(()) };
        let viewer_controller = self.store.is_a(viewer, Kind::PlayerController);
        let total = self.store.read_or(scene, classes::SceneManager::TotalSceneTime, 0.0);
        if self.store.read_or(scene, classes::SceneManager::bLetPlayerSkip, false) && viewer_controller && self.store.read_or(viewer, classes::PlayerController::bWantsToSkip, 0u8) != 0 {
            self.store.set(viewer, classes::PlayerController::bWantsToSkip, Value::Byte(0));
            self.store.set(scene, classes::SceneManager::CurrentTime, Value::Float(total - SKIP_MARGIN));
            self.host.commands.push(crate::HostCommand::StopSounds(crate::SoundStop::Scene));
        }
        let pct = self.store.read_or(scene, classes::SceneManager::CurrentTime, 0.0) / total;
        self.store.set(scene, classes::SceneManager::PctSceneComplete, Value::Float(pct));
        if pct <= 1.0 {
            let before = self.store.vector(viewer, classes::Actor::Location);
            self.update_viewer(scene, viewer, pct)?;
            if delta > 0.0 {
                let after = self.store.vector(viewer, classes::Actor::Location);
                self.store.set_vector(viewer, classes::Actor::Velocity, (after - before) * (1.0 / delta));
            }
            let Some(level) = self.level() else { return Ok(()) };
            let mut speed = 1.0;
            let game = self.store.read_or(level, classes::LevelInfo::Game, None);
            if !self.store.read_or(scene, classes::SceneManager::bLetPlayerSkip, false) && self.store.read_or(scene, classes::SceneManager::bLetPlayerFastForward, false) && viewer_controller
                && let Some(game) = game
                && self.store.read_or(viewer, classes::PlayerController::bWantsToSkip, 0u8) != 0
            {
                speed = self.store.read_or(game, classes::GameInfo::MatineeFastForwardSpeed, 0.0);
            }
            let dilation = self.store.read_or(scene, classes::SceneManager::TimeDilation, 0.0) * speed;
            self.store.set(level, classes::LevelInfo::TimeDilation, Value::Float(dilation));
        } else {
            self.scene_ended(scene)?;
            let next = match self.store.read_or(scene, classes::SceneManager::NextSceneTag, NameId::NONE) {
                NameId::NONE if self.store.read_or(scene, classes::SceneManager::bLooping, false) => Some(self.store.read_or(scene, classes::Actor::Tag, NameId::NONE)),
                NameId::NONE => None,
                name => Some(name),
            };
            if let Some(name) = next {
                let args = vec![Value::Name(name), Value::Object(Some(viewer)), Value::Object(self.store.read_or(scene, classes::SceneManager::OldPawn, None))];
                self.event(scene, crate::states::Event::TriggerEvent, args)?;
            }
        }
        Ok(())
    }

    fn tick_rotation_interpolator(&mut self, scene: ObjectId, delta: f32) {
        let at = |vm: &Self, member: Interpolator| vm.store.get_path(scene, &member.path()).unwrap_or(Value::Float(0.0));
        if int(&at(self, Interpolator::Done)) != 0 {
            return;
        }
        let remaining = float(&at(self, Interpolator::RemainingTime)) - delta;
        let acceleration = float(&at(self, Interpolator::Acceleration));
        let speed = float(&at(self, Interpolator::Speed));
        let speed = if float(&at(self, Interpolator::TotalTime)) * 0.5 <= remaining { acceleration * delta + speed } else { speed - acceleration * delta };
        let value = delta * speed + float(&at(self, Interpolator::Value));
        for (member, value) in [
            (Interpolator::RemainingTime, Value::Float(remaining)),
            (Interpolator::Speed, Value::Float(speed)),
            (Interpolator::Done, Value::Int(i32::from(remaining < 0.0))),
            (Interpolator::Value, Value::Float(value)),
        ] {
            self.store.set_path(scene, &member.path(), value);
        }
    }

    fn start_rotation_interpolator(&mut self, scene: ObjectId, time: f32) {
        let set = |vm: &mut Self, member: Interpolator, value: Value| vm.store.set_path(scene, &member.path(), value);
        if time <= 0.0 {
            set(self, Interpolator::Done, Value::Int(1));
            return;
        }
        set(self, Interpolator::Done, Value::Int(0));
        let start = [
            (Interpolator::Value, 0.0),
            (Interpolator::Speed, 0.0),
            (Interpolator::TotalTime, time),
            (Interpolator::RemainingTime, time),
            (Interpolator::Acceleration, 1.0 / (time * time * 0.25)),
        ];
        for (member, value) in start {
            set(self, member, Value::Float(value));
        }
    }

    fn orientation_mode(&self, holder: ObjectId) -> Option<ECamOrientation> {
        self.store.get_path(holder, &Orientation::Mode.current()).and_then(|v| ECamOrientation::from_byte(int(&v) as u8))
    }

    fn change_orientation(&mut self, scene: ObjectId, sub_action: ObjectId) {
        let Some(orientation) = self.store.get(sub_action, classes::SubActionOrientation::CamOrientation) else { return };
        self.store.set(scene, classes::SceneManager::CamOrientation, orientation);
        if self.orientation_mode(scene) == Some(ECamOrientation::LookAtActor)
            && self.store.get_path(scene, &Orientation::LookAt.current()) == Some(Value::Object(None))
            && let Some(Value::Name(tag)) = self.store.get_path(scene, &Orientation::LookAtTag.current())
            && tag != NameId::NONE
        {
            let found = self.actors().find(|&o| self.store.is_a(o, Kind::Actor) && !self.store.is_deleted(o) && self.store.get(o, classes::Actor::Tag) == Some(Value::Name(tag)));
            if let Some(found) = found {
                self.store.set_path(scene, &Orientation::LookAt.current(), Value::Object(Some(found)));
            }
        }
        if let Some(viewer) = self.store.read_or(scene, classes::SceneManager::Viewer, None) {
            let rotation = self.store.rotator_of(viewer, classes::Actor::Rotation);
            self.store.set_path(scene, &Orientation::StartingRotation.current(), Value::Rotator(rotation));
        }
        self.start_rotation_interpolator(scene, self.float_at(scene, &Orientation::EaseInTime.current()));
    }

    fn action_from_pct(&self, scene: ObjectId, pct: f32) -> Option<ObjectId> {
        self.store.object_list(scene, classes::SceneManager::Actions).into_iter().find(|&action| pct <= self.store.read_or(action, classes::MatAction::PctEnding, 0.0))
    }

    fn action_pct(&mut self, scene: ObjectId, pct: f32) -> f32 {
        let action = match self.store.read_or(scene, classes::SceneManager::CurrentAction, None) {
            Some(action) => Some(action),
            None => {
                let action = self.action_from_pct(scene, pct);
                self.store.set(scene, classes::SceneManager::CurrentAction, Value::Object(action));
                action
            }
        };
        let Some(action) = action else { return MIN_PCT };
        let mut length = self.store.read_or(action, classes::MatAction::PctDuration, 0.0);
        if length == 0.0 {
            length = 1.0;
        }
        let value = (pct - self.store.read_or(action, classes::MatAction::PctStarting, 0.0)) / length;
        if value.is_nan() || value < MIN_PCT { MIN_PCT } else { value.min(MAX_PCT) }
    }

    fn scene_location(&mut self, scene: ObjectId, action: ObjectId, pct: f32) -> Vector {
        let along = self.action_pct(scene, pct);
        let samples = self.vectors_in(action, classes::MatAction::SampleLocations);
        if samples.is_empty() {
            let first = self.store.object_list(scene, classes::SceneManager::Actions).first().and_then(|&first| self.store.read_or(first, classes::MatAction::IntPoint, None));
            return first.map_or(Vector::ZERO, |point| self.store.vector(point, classes::Actor::Location));
        }
        let position = (samples.len() - 1) as f32 * along;
        let index = position as usize;
        let Some(&base) = samples.get(index) else { return samples[samples.len() - 1] };
        let fraction = position - index as f32;
        match samples.get(index + 1) {
            Some(&next) if fraction != 0.0 => base + ((next - base) * fraction),
            _ => base,
        }
    }

    fn path_sample(&self, scene: ObjectId, index: i32, action: ObjectId) -> Vector {
        let (mut index, mut owner) = (index, Some(action));
        if index > LAST_SAMPLE - 1 {
            index -= LAST_SAMPLE;
            owner = self.next_action(scene, action);
        }
        if owner.is_some() && owner == self.store.objects_of(scene, classes::SceneManager::Actions).flatten().next() {
            (index, owner) = (LAST_SAMPLE, Some(action));
        }
        owner.and_then(|owner| self.store.element_of(owner, classes::MatAction::SampleLocations, index as usize)).map_or(Vector::ZERO, |sample| vec3(Some(sample)))
    }

    fn scene_rotation(&mut self, scene: ObjectId, location: Vector, current: Rotator, action: Option<ObjectId>, pct: f32) -> Rotator {
        let along = self.action_pct(scene, pct);
        let mode = self.orientation_mode(scene);
        let mut target = <[i32; 3]>::from(current).map(|c| c as f32);
        match (mode, action) {
            (Some(ECamOrientation::FacePath), Some(action)) => {
                let position = along * LAST_SAMPLE as f32;
                let index = position as i32;
                let [p0, p1, p2] = [0, 1, 2].map(|k| self.path_sample(scene, index + k, action));
                let fraction = position - index as f32;
                target = rotation(((p2 - p1) * fraction) + ((p1 - p0) * (1.0 - fraction)));
            }
            (Some(ECamOrientation::LookAtActor), _) => {
                if let Some(Value::Object(Some(look_at))) = self.store.get_path(scene, &Orientation::LookAt.current()) {
                    target = rotation(self.store.vector(look_at, classes::Actor::Location) - location);
                }
            }
            (Some(ECamOrientation::Interpolate), Some(action)) => {
                let prev = self.prev_action(scene, action);
                if let (Some(to), Some(from)) = (self.store.read_or(action, classes::MatAction::IntPoint, None), prev.and_then(|prev| self.store.read_or(prev, classes::MatAction::IntPoint, None))) {
                    let (to, from) = (self.store.rotator_of(to, classes::Actor::Rotation), self.store.rotator_of(from, classes::Actor::Rotation));
                    target = [0, 1, 2].map(|i| from[i] as f32 + to[i].wrapping_sub(from[i]) as f32 * along);
                }
            }
            _ => {}
        }
        let alpha = self.float_at(scene, &Interpolator::Value.path());
        let start = vec3(self.store.get_path(scene, &Orientation::StartingRotation.current()));
        let shake = self.store.vector(scene, classes::SceneManager::CameraShake);
        let reverse = Orientation::REVERSE.map(|flag| self.store.get_path(scene, &flag.current()).is_some_and(|v| int(&v) != 0));
        [0, 1, 2].map(|i| {
            let mut difference = target[i] - start[i];
            if reverse[i] {
                difference += if difference >= 0.0 { -RETAIL_UNITS_PER_TURN } else { RETAIL_UNITS_PER_TURN };
            }
            (shake[i] + start[i] + difference * alpha) as i32
        }).into()
    }

    fn update_viewer(&mut self, scene: ObjectId, viewer: ObjectId, pct: f32) -> Result<(), Error> {
        let pct = if pct < MIN_PCT { MIN_PCT } else { pct.min(MAX_PCT) };
        let action = self.action_from_pct(scene, pct);
        self.store.set(scene, classes::SceneManager::CurrentAction, Value::Object(action));
        if let Some(action) = action {
            let location = self.scene_location(scene, action, pct);
            self.place_far_moved(viewer, location, Encroachment::Ignored)?;
        }
        self.store.set_vector(scene, classes::SceneManager::CameraShake, Vector::ZERO);
        for sub_action in self.store.object_list(scene, classes::SceneManager::SubActions) {
            if self.status_of(sub_action) != Some(ESAStatus::Expired) {
                self.update_sub_action(scene, sub_action, pct)?;
            }
        }
        let action = self.store.read_or(scene, classes::SceneManager::CurrentAction, None);
        let (location, current) = (self.store.vector(viewer, classes::Actor::Location), self.store.rotator_of(viewer, classes::Actor::Rotation));
        let rotation = self.scene_rotation(scene, location, current, action, pct);
        self.store.set(viewer, classes::Actor::Rotation, Value::Rotator(rotation));
        Ok(())
    }

    fn status_of(&self, sub_action: ObjectId) -> Option<ESAStatus> {
        ESAStatus::from_byte(self.store.read_or(sub_action, classes::MatSubAction::Status, 0u8))
    }

    fn sub_action_status(&mut self, sub_action: ObjectId, pct: f32) -> Option<bool> {
        if self.status_of(sub_action) == Some(ESAStatus::Ending) {
            self.store.set(sub_action, classes::MatSubAction::Status, Value::Byte(ESAStatus::Expired as u8));
            return None;
        }
        let (start, end) = (self.store.read_or(sub_action, classes::MatSubAction::PctStarting, 0.0), self.store.read_or(sub_action, classes::MatSubAction::PctEnding, 0.0));
        if start < pct && pct <= end {
            self.store.set(sub_action, classes::MatSubAction::Status, Value::Byte(ESAStatus::Running as u8));
        } else if pct > end {
            self.store.set(sub_action, classes::MatSubAction::Status, Value::Byte(ESAStatus::Ending as u8));
        }
        Some(matches!(self.status_of(sub_action), Some(ESAStatus::Running | ESAStatus::Ending)))
    }

    fn sub_action_progress(&self, sub_action: ObjectId, pct: f32) -> f32 {
        if self.status_of(sub_action) == Some(ESAStatus::Ending) {
            return 1.0;
        }
        progress((pct - self.store.read_or(sub_action, classes::MatSubAction::PctStarting, 0.0)) / self.store.read_or(sub_action, classes::MatSubAction::PctDuration, 0.0))
    }

    fn range_value(&mut self, sub_action: ObjectId, property: &str, current: f32, pct: f32) -> f32 {
        if self.float_at(sub_action, &[property, RANGE_MIN]) == 0.0 {
            self.store.set_path(sub_action, &[property, RANGE_MIN], Value::Float(current));
        }
        let (min, max) = (self.float_at(sub_action, &[property, RANGE_MIN]), self.float_at(sub_action, &[property, RANGE_MAX]));
        (max - min) * self.sub_action_progress(sub_action, pct) + min
    }

    fn update_sub_action(&mut self, scene: ObjectId, sub_action: ObjectId, pct: f32) -> Result<(), Error> {
        let Some(running) = self.sub_action_status(sub_action, pct) else { return Ok(()) };
        if !running {
            return Ok(());
        }
        let Some(&(_, kind)) = SUB_ACTIONS.iter().find(|&&(class, _)| self.store.is_a(sub_action, class)) else { return Ok(()) };
        let viewer = self.store.read_or(scene, classes::SceneManager::Viewer, None);
        let controller = viewer.filter(|&viewer| self.store.is_a(viewer, Kind::PlayerController));
        match (kind, controller) {
            (SubAction::Orientation, _) => {
                self.change_orientation(scene, sub_action);
                self.store.set(sub_action, classes::MatSubAction::Status, Value::Byte(ESAStatus::Expired as u8));
            }
            (SubAction::Fade, Some(controller)) => {
                let colour: [f32; 3] = std::array::from_fn(|i| {
                    self.store.get_path(sub_action, &[FADE_COLOR, COLOR_CHANNELS[i]]).map_or(0.0, |v| int(&v) as f32) / 255.0
                });
                self.store.set_vector(controller, classes::PlayerController::FlashFog, colour.into());
                let alpha = self.sub_action_progress(sub_action, pct);
                let scene_scale = if self.store.read_or(sub_action, classes::SubActionFade::bFadeOut, false) { 1.0 - alpha } else { alpha };
                self.store.set_path(controller, &FLASH_SCALE, Value::Float(scene_scale));
            }
            (SubAction::Fov, Some(controller)) => {
                let current = self.store.read_or(controller, classes::Controller::FovAngle, 0.0);
                let fov = self.range_value(sub_action, FOV_RANGE, current, pct);
                self.store.set(controller, classes::Controller::FovAngle, Value::Float(fov));
            }
            (SubAction::SceneSpeed, _) => {
                let speed = self.range_value(sub_action, SCENE_SPEED_RANGE, self.store.read_or(scene, classes::SceneManager::SceneSpeed, 0.0), pct);
                self.store.set(scene, classes::SceneManager::SceneSpeed, Value::Float(speed));
            }
            (SubAction::GameSpeed, _) => {
                let current = self.level().map_or(1.0, |level| self.store.read_or(level, classes::LevelInfo::TimeDilation, 0.0));
                let speed = self.range_value(sub_action, GAME_SPEED_RANGE, current, pct);
                self.store.set(scene, classes::SceneManager::TimeDilation, Value::Float(speed));
            }
            (SubAction::CameraShake, _) => {
                let shake = AXES.map(|axis| (self.float_at(sub_action, &[SHAKE_RANGE, axis, RANGE_MIN]), self.float_at(sub_action, &[SHAKE_RANGE, axis, RANGE_MAX])));
                let offset = shake.map(|(min, max)| min + (max - min) * self.rng.frand());
                let total = self.store.vector(scene, classes::SceneManager::CameraShake) + offset.into();
                self.store.set_vector(scene, classes::SceneManager::CameraShake, total);
            }
            (SubAction::Trigger, _) => {
                let event = self.store.get(sub_action, classes::SubActionTrigger::EventName).unwrap_or(Value::Name(NameId::NONE));
                let args = vec![event, Value::Object(viewer), Value::Object(self.store.read_or(scene, classes::SceneManager::OldPawn, None))];
                self.event(scene, crate::states::Event::TriggerEvent, args)?;
            }
            (SubAction::CameraEffect, Some(controller)) => {
                let Some(effect) = self.store.read_or(sub_action, classes::SubActionCameraEffect::CameraEffect, None) else { return Ok(()) };
                let (start, end) = (self.store.read_or(sub_action, classes::SubActionCameraEffect::StartAlpha, 0.0), self.store.read_or(sub_action, classes::SubActionCameraEffect::EndAlpha, 0.0));
                let length = self.store.read_or(sub_action, classes::MatSubAction::PctDuration, 0.0);
                let alpha = if length <= 0.0 { end } else { (pct - self.store.read_or(sub_action, classes::MatSubAction::PctStarting, 0.0)) / length * (end - start) + start };
                self.store.set(effect, classes::CameraEffect::Alpha, Value::Float(alpha));
                let ending = self.status_of(sub_action) == Some(ESAStatus::Ending);
                let keep = alpha > 0.0 && !(ending && self.store.read_or(sub_action, classes::SubActionCameraEffect::DisableAfterDuration, false));
                self.show_camera_effect(controller, effect, keep)?;
            }
            (SubAction::Title, Some(controller)) => self.update_title(sub_action, controller, pct)?,
            (SubAction::SceneProps, _) => {
                let property = match ESceneProp::from_byte(self.store.read_or(sub_action, Prop::Prop, 0u8)) {
                    Some(ESceneProp::LetPlayerSkip) => classes::SceneManager::bLetPlayerSkip,
                    Some(ESceneProp::Looping) => classes::SceneManager::bLooping,
                    None => return Ok(()),
                };
                let value = self.store.read_or(sub_action, Prop::bValue, false);
                self.store.set(scene, property, Value::Bool(value));
            }
            (SubAction::Fade | SubAction::Fov | SubAction::CameraEffect | SubAction::Title, None) => {}
        }
        Ok(())
    }

    fn show_camera_effect(&mut self, controller: ObjectId, effect: ObjectId, show: bool) -> Result<(), Error> {
        if show {
            self.event(controller, crate::states::Event::AddCameraEffect, [Value::Object(Some(effect)), Value::Bool(true)])
        } else {
            self.event(controller, crate::states::Event::RemoveCameraEffect, [Value::Object(Some(effect))])
        }
    }

    fn update_title(&mut self, sub_action: ObjectId, controller: ObjectId, pct: f32) -> Result<(), Error> {
        let Some(effect) = self.store.read_or(sub_action, classes::SubActionCameraEffect::CameraEffect, None) else { return Ok(()) };
        let (min, max) = (self.store.read_or(sub_action, Prop::MinAlpha, 0.0), self.store.read_or(sub_action, Prop::MaxAlpha, 0.0));
        let length = self.store.read_or(sub_action, classes::MatSubAction::PctDuration, 0.0);
        let alpha = if length <= 0.0 {
            min
        } else {
            let t = ((pct - self.store.read_or(sub_action, classes::MatSubAction::PctStarting, 0.0)) / length).clamp(0.0, 1.0);
            let fade_in = self.store.read_or(sub_action, Prop::FadeInTimePercent, 0.0);
            let fade_in_end = if fade_in < 0.0 { 0.0 } else { fade_in.min(1.0) };
            let mut alpha = if fade_in_end <= 0.0 || fade_in_end < t { max } else { (max - min) * (t / fade_in_end) + min };
            let fade_out = self.store.read_or(sub_action, Prop::FadeOutTimePercent, 0.0).clamp(0.0, 1.0);
            let fade_out_start = (1.0 - fade_out).max(fade_in_end);
            if fade_out_start > 0.0 && fade_out_start <= t {
                alpha = ((f64::from(t - fade_out_start) / (1.0 - f64::from(fade_out_start))) as f32) * (min - max) + max;
            }
            alpha
        };
        self.store.set(effect, classes::CameraEffect::Alpha, Value::Float(alpha));
        let ending = self.status_of(sub_action) == Some(ESAStatus::Ending);
        self.show_camera_effect(controller, effect, alpha > 0.0 && !ending)
    }
}

fn zero_like(value: &Value) -> Value {
    match value {
        Value::Byte(_) => Value::Byte(0),
        Value::Int(_) => Value::Int(0),
        Value::Bool(_) => Value::Bool(false),
        Value::Float(_) => Value::Float(0.0),
        Value::Object(_) => Value::Object(None),
        Value::Name(_) => Value::Name(NameId::NONE),
        Value::Str(_) => Value::Str(String::new().into()),
        Value::Array(_) => Value::Array(Vec::new()),
        Value::Struct(members) => Value::Struct(members.iter().map(zero_like).collect()),
        Value::Vector(_) => Value::Vector(Vector::ZERO),
        Value::Rotator(_) => Value::Rotator(Rotator::ZERO),
        Value::Delegate { .. } => Value::Delegate { object: None, function: NameId::NONE },
        Value::Map => Value::Map,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bezier_with_third_points_is_a_straight_even_line() {
        let (p0, p3) = ([0.0, 0.0, 0.0], [300.0, 0.0, 0.0]);
        let (samples, length) = bezier([p0.into(), [100.0, 0.0, 0.0].into(), [200.0, 0.0, 0.0].into(), p3.into()], SAMPLES);
        assert_eq!(samples.len(), SAMPLES);
        assert_eq!(samples[0], p0.into());
        assert!((samples[SAMPLES - 1][0] - 300.0).abs() < 1e-3);
        assert!((samples[33][0] - 100.0).abs() < 1e-3);
        assert!((length - 300.0).abs() < 1e-2);
    }

    #[test]
    fn rotation_truncates_without_wrapping() {
        assert_eq!(rotation([-1.0, 0.0, 0.0].into()), [0.0, 32767.0, 0.0]);
        let [pitch, yaw, _] = rotation([1.0, -1.0, -1.0].into());
        assert!(pitch < 0.0 && yaw == -8191.0);
    }

    #[test]
    fn progress_clamps_like_the_engine() {
        assert_eq!(progress(f32::NAN), MIN_PCT);
        assert_eq!(progress(-1.0), MIN_PCT);
        assert_eq!(progress(2.0), 1.0);
        assert_eq!(progress(0.5), 0.5);
    }
}
