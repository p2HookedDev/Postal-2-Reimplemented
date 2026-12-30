use super::*;
use super::panned::SourceLevels;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use bevy::asset::Asset;
use bevy::audio::Decodable;
use bevy::reflect::TypePath;
use p2_math::Vector;
use p2_unreal::{LoaderRef, classes};

const AUDIO_SECTION: &str = "ALAudio.ALAudioSubsystem";
const USE_EAX: &str = "UseEAX";
const RATE: u32 = 44_100;
const SLOTS: usize = 4096;
const LEAD: u64 = 64;
const PLAIN_ENVIRONMENT: u32 = 19;
const DECAY_HF_LIMIT: u32 = 0x20;
const ALL_FLAGS: u32 = 0x3f;
const LINE_SPREAD: [f32; 4] = [1.0, 1.1892, 1.3803, 1.5874];
const EARLY_TAPS: [f32; 4] = [1.0, -0.7, 0.5, -0.35];
const MAX_LINE_SECONDS: f32 = 0.32;
const MAX_PRE_SECONDS: f32 = 0.6;
const MAX_ECHO_SECONDS: f32 = 0.26;
const MAX_WOBBLE_SECONDS: f32 = 0.001;

pub(super) static BUS: Bus = Bus::new();

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::play) struct ReverbSetting {
    zoned: bool,
    environment: u32,
    size: f32,
    diffusion: f32,
    room: i32,
    room_hf: i32,
    room_lf: i32,
    decay: f32,
    decay_hf: f32,
    decay_lf: f32,
    reflections: i32,
    reflections_delay: f32,
    reflections_pan: [f32; 3],
    reverb: i32,
    reverb_delay: f32,
    reverb_pan: [f32; 3],
    echo_time: f32,
    echo_depth: f32,
    modulation_time: f32,
    modulation_depth: f32,
    air_absorption_hf: f32,
    hf_reference: f32,
    lf_reference: f32,
    room_rolloff: f32,
    flags: u32,
}

impl ReverbSetting {
    const fn off(room_rolloff: f32) -> Self {
        Self {
            zoned: false,
            environment: 0,
            size: 7.5,
            diffusion: 1.0,
            room: -10_000,
            room_hf: 0,
            room_lf: 0,
            decay: 1.49,
            decay_hf: 0.83,
            decay_lf: 1.0,
            reflections: -2602,
            reflections_delay: 0.007,
            reflections_pan: [0.0; 3],
            reverb: 200,
            reverb_delay: 0.011,
            reverb_pan: [0.0; 3],
            echo_time: 0.25,
            echo_depth: 0.0,
            modulation_time: 0.25,
            modulation_depth: 0.0,
            air_absorption_hf: 0.0,
            hf_reference: 5000.0,
            lf_reference: 250.0,
            room_rolloff,
            flags: ALL_FLAGS,
        }
    }

    const PLAIN: Self = Self {
        zoned: false,
        environment: PLAIN_ENVIRONMENT,
        size: 42.5,
        diffusion: 0.21,
        room: -1000,
        room_hf: -2000,
        room_lf: 0,
        decay: 1.49,
        decay_hf: 0.5,
        decay_lf: 1.0,
        reflections: -2466,
        reflections_delay: 0.179,
        reflections_pan: [0.0; 3],
        reverb: -1926,
        reverb_delay: 0.1,
        reverb_pan: [0.0; 3],
        echo_time: 0.25,
        echo_depth: 0.0,
        modulation_time: 0.25,
        modulation_depth: 0.0,
        air_absorption_hf: -5.0,
        hf_reference: 5000.0,
        lf_reference: 250.0,
        room_rolloff: 0.0,
        flags: ALL_FLAGS,
    };

    fn from_effect<L: LoaderRef>(vm: &Vm<L>, effect: ObjectId) -> Self {
        use classes::I3DL2Listener as E;
        let store = &vm.store;
        let pan = |field| {
            let v = store.vector(effect, field);
            [v.x, v.y, v.z]
        };
        let bit = |field, flag: u32| if store.read_or(effect, field, false) { flag } else { 0 };
        let room_rolloff = store.read_or(effect, E::RoomRolloffFactor, 0.0);
        Self {
            zoned: true,
            environment: 0,
            size: store.read_or(effect, E::EnvironmentSize, 0.0),
            diffusion: store.read_or(effect, E::EnvironmentDiffusion, 0.0),
            room: store.read_or(effect, E::Room, 0),
            room_hf: store.read_or(effect, E::RoomHF, 0),
            room_lf: store.read_or(effect, E::RoomLF, 0),
            decay: store.read_or(effect, E::DecayTime, 0.0),
            decay_hf: store.read_or(effect, E::DecayHFRatio, 0.0),
            decay_lf: store.read_or(effect, E::DecayLFRatio, 0.0),
            reflections: store.read_or(effect, E::Reflections, 0),
            reflections_delay: store.read_or(effect, E::ReflectionsDelay, 0.0),
            reflections_pan: pan(E::ReflectionsPan),
            reverb: store.read_or(effect, E::Reverb, 0),
            reverb_delay: store.read_or(effect, E::ReverbDelay, 0.0),
            reverb_pan: pan(E::ReverbPan),
            echo_time: store.read_or(effect, E::EchoTime, 0.0),
            echo_depth: store.read_or(effect, E::EchoDepth, 0.0),
            modulation_time: store.read_or(effect, E::ModulationTime, 0.0),
            modulation_depth: store.read_or(effect, E::ModulationDepth, 0.0),
            air_absorption_hf: store.read_or(effect, E::AirAbsorptionHF, 0.0),
            hf_reference: store.read_or(effect, E::HFReference, 0.0),
            lf_reference: store.read_or(effect, E::LFReference, 0.0),
            room_rolloff: if room_rolloff == 0.0 { vm.audio().rolloff } else { room_rolloff },
            flags: bit(E::bDecayTimeScale, 0x1)
                | bit(E::bReflectionsScale, 0x2)
                | bit(E::bReflectionsDelayScale, 0x4)
                | bit(E::bReverbScale, 0x8)
                | bit(E::bReverbDelayScale, 0x10)
                | bit(E::bDecayHFLimit, DECAY_HF_LIMIT)
                | bit(E::bEchoTimeScale, 0x40)
                | bit(E::bModulationTimeScale, 0x80),
        }
    }

    fn is_off(&self) -> bool {
        self.room <= Self::off(0.0).room
    }
}

#[derive(Default)]
pub(in crate::play) struct ReverbChoice {
    current: Option<Option<ObjectId>>,
    sent: Option<ReverbSetting>,
}

impl ReverbChoice {
    pub(in crate::play) fn choose<L: LoaderRef>(&mut self, vm: &mut Vm<L>, listener: Vector) -> Option<ReverbSetting> {
        if !vm.config_value(p2_unreal::ConfigFile::System, AUDIO_SECTION, USE_EAX).is_some_and(|value| p2_unreal::ini_truthy(value.trim())) {
            *self = Self::default();
            return None;
        }
        let effect = vm.zone_at(listener).and_then(|zone| vm.store.read_or(zone, classes::ZoneInfo::ZoneEffect, None)).filter(|&effect| !vm.store.is_deleted(effect));
        let updated = effect.is_some_and(|effect| vm.store.read_or(effect, classes::I3DL2Listener::Updated, 0) != 0);
        if self.current != Some(effect) || updated {
            self.current = Some(effect);
            self.sent = Some(match effect {
                Some(effect) => {
                    let setting = ReverbSetting::from_effect(vm, effect);
                    vm.store.set(effect, classes::I3DL2Listener::Updated, p2_unreal::Value::Int(0));
                    setting
                }
                None => ReverbSetting::off(vm.audio().rolloff),
            });
        }
        self.sent
    }
}

#[derive(Resource, Default)]
pub(super) struct ListenerReverb {
    heard: Option<ReverbSetting>,
}

impl ListenerReverb {
    fn update(&mut self, play: &Play, bus: &Bus) {
        if play.retaining_scene || play.world.as_ref().is_some_and(|world| !world.fresh) {
            return;
        }
        let audio = play.world.as_ref().map(|world| &world.frame.audio);
        let wanted = audio.and_then(|audio| audio.zone_reverb);
        let restart = audio.and_then(|audio| audio.sound_stop) == Some(p2_unreal::SoundStop::All);
        if (restart || wanted.is_none()) && self.heard.take().is_some() {
            bus.set(ReverbSetting::off(1.0));
        }
        if let Some(next) = wanted.and_then(|setting| self.hear(setting)) {
            bus.set(next);
        }
    }

    fn hear(&mut self, wanted: ReverbSetting) -> Option<ReverbSetting> {
        let plain = self.heard.is_none_or(|heard| !heard.zoned && heard.environment == PLAIN_ENVIRONMENT);
        let next = if !wanted.zoned && plain { ReverbSetting::PLAIN } else { wanted };
        (self.heard != Some(next)).then(|| {
            self.heard = Some(next);
            next
        })
    }
}

pub(super) struct ReverbPlugin;

impl Plugin for ReverbPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<ListenerReverb>()
            .add_audio_source::<ReverbOutput>()
            .add_systems(Startup, start_reverb)
            .add_systems(Update, hear_zone_reverb.in_set(SoundSystems::Start).after(hand_off).before(start_sounds))
            .add_systems(Update, send_levels.after(SoundSystems::Mix));
    }
}

fn start_reverb(mut commands: Commands, mut outputs: ResMut<Assets<ReverbOutput>>) {
    commands.spawn((AudioPlayer(outputs.add(ReverbOutput)), PlaybackSettings::ONCE));
}

fn hear_zone_reverb(play: Res<Play>, mut reverb: ResMut<ListenerReverb>) {
    reverb.update(&play, &BUS);
}

fn send_levels(
    play: Res<Play>,
    reverb: Res<ListenerReverb>,
    mut filtered: Local<bool>,
    sounds: Res<Assets<PannedSound>>,
    cameras: Query<&SceneView>,
    sinks: Query<(&AudioPlayer<PannedSound>, Option<&AudioSink>, Option<&PlaybackSettings>, Option<&HeardSound>, Option<&Muffling>), Without<Background>>,
) {
    if play.retaining_scene || (reverb.heard.is_none() && !*filtered) {
        return;
    }
    *filtered = reverb.heard.is_some();
    let camera = cameras.iter().next().map(|camera| camera.position);
    let rolloff = play.world.as_ref().map_or(1.0, |world| world.frame.audio.rolloff);
    for (player, sink, start, heard, muffling) in &sinks {
        let Some(sound) = sounds.get(&player.0) else { continue };
        let Some(setting) = reverb.heard else {
            sound.pan.set_levels(SourceLevels::DRY);
            continue;
        };
        let gain = sink.map(AudioSink::volume).or_else(|| start.map(|start| start.volume)).unwrap_or(Volume::SILENT).to_linear();
        let mut levels = SourceLevels { send: if setting.is_off() { 0.0 } else { gain }, ..SourceLevels::DRY };
        if let Some(heard) = heard.filter(|heard| !heard.centred) {
            let radius = muffling.map_or(heard.radius, |muffling| muffling.reference(heard.radius));
            if radius < heard.radius && radius > 0.0 {
                // 868.589 is 2000 / ln 10, so the loss comes out in millibels.
                let loss = (868.589 * (radius / heard.radius).max(0.00001).ln()).trunc();
                levels.dry = millibels(1.25 * loss);
                levels.high = millibels(0.75 * loss);
                levels.send *= levels.high;
            }
            if heard.channels.get() == 1 && let Some(camera) = camera {
                let distance = camera.distance(heard.position);
                let direct = distance_gain(distance, radius, rolloff);
                if direct > 0.0 {
                    levels.send *= distance_gain(distance, radius, setting.room_rolloff) / direct;
                }
                levels.high *= millibels(setting.air_absorption_hf * distance * UNITS_TO_METRES);
            }
        }
        sound.pan.set_levels(levels);
    }
}

fn millibels(level: f32) -> f32 {
    10f32.powf(level / 2000.0)
}

struct RoomChange {
    setting: ReverbSetting,
    clear: bool,
}

pub(super) struct Bus {
    frames: AtomicU64,
    slots: [AtomicU32; SLOTS],
    active: AtomicBool,
    hf_reference: AtomicU32,
    pending: AtomicBool,
    setting: Mutex<Option<RoomChange>>,
}

#[derive(Default)]
pub(super) struct SendCursor {
    at: u64,
    sum: f32,
    count: u32,
}

impl Bus {
    const fn new() -> Self {
        Self {
            frames: AtomicU64::new(0),
            slots: [const { AtomicU32::new(0) }; SLOTS],
            active: AtomicBool::new(false),
            hf_reference: AtomicU32::new(5000f32.to_bits()),
            pending: AtomicBool::new(false),
            setting: Mutex::new(None),
        }
    }

    pub(super) fn active(&self) -> bool {
        self.active.load(Ordering::Relaxed)
    }

    fn set(&self, setting: ReverbSetting) {
        if let Ok(mut next) = self.setting.lock() {
            let clear = setting.is_off() || next.as_ref().is_some_and(|change| change.clear);
            *next = Some(RoomChange { setting, clear });
        }
        self.hf_reference.store(setting.hf_reference.to_bits(), Ordering::Relaxed);
        self.active.store(!setting.is_off(), Ordering::Relaxed);
        self.pending.store(true, Ordering::Release);
    }

    pub(super) fn send(&self, cursor: &mut SendCursor, value: f32) {
        let now = self.frames.load(Ordering::Relaxed) + LEAD;
        if cursor.at != now {
            if cursor.count > 0 && cursor.at + LEAD >= now {
                let held = cursor.sum / cursor.count as f32;
                (cursor.at..now).for_each(|at| self.add(at, held));
            }
            *cursor = SendCursor { at: now, ..SendCursor::default() };
        }
        cursor.sum += value;
        cursor.count += 1;
    }

    fn slot(&self, at: u64) -> &AtomicU32 {
        &self.slots[(at % SLOTS as u64) as usize]
    }

    fn add(&self, at: u64, value: f32) {
        let slot = self.slot(at);
        slot.store((f32::from_bits(slot.load(Ordering::Relaxed)) + value).to_bits(), Ordering::Relaxed);
    }

    fn take(&self) -> f32 {
        f32::from_bits(self.slot(self.frames.fetch_add(1, Ordering::Relaxed)).swap(0, Ordering::Relaxed))
    }
}

#[derive(Asset, TypePath)]
pub(super) struct ReverbOutput;

impl Decodable for ReverbOutput {
    type Decoder = ReverbReturn;

    fn decoder(&self) -> Self::Decoder {
        ReverbReturn { bus: &BUS, reverb: None, on: false, right: None }
    }
}

pub(super) struct ReverbReturn {
    bus: &'static Bus,
    reverb: Option<Box<Reverb>>,
    on: bool,
    right: Option<f32>,
}

impl Iterator for ReverbReturn {
    type Item = rodio::Sample;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(right) = self.right.take() {
            return Some(right);
        }
        if self.bus.pending.swap(false, Ordering::Acquire) {
            let change = match self.bus.setting.try_lock() {
                Ok(mut next) => next.take(),
                Err(_) => {
                    self.bus.pending.store(true, Ordering::Release);
                    None
                }
            };
            if let Some(RoomChange { setting, clear }) = change {
                if clear {
                    if let Some(reverb) = &mut self.reverb {
                        reverb.silence();
                    }
                    for _ in 0..=LEAD {
                        self.bus.take();
                    }
                }
                self.on = !setting.is_off();
                if self.on {
                    self.reverb.get_or_insert_with(|| Box::new(Reverb::new())).set(&setting);
                }
            }
        }
        let input = self.bus.take();
        let [left, right] = match (&mut self.reverb, self.on) {
            (Some(reverb), true) => reverb.frame(input),
            _ => [0.0; 2],
        };
        self.right = Some(right);
        Some(left)
    }
}

impl rodio::Source for ReverbReturn {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> rodio::ChannelCount {
        NonZero::<u16>::MIN.saturating_add(1)
    }

    fn sample_rate(&self) -> rodio::SampleRate {
        NonZero::<u32>::MIN.saturating_add(RATE - 1)
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }

    fn try_seek(&mut self, _: Duration) -> Result<(), rodio::source::SeekError> {
        Err(rodio::source::SeekError::NotSupported { underlying_source: std::any::type_name::<Self>() })
    }
}

#[derive(Default)]
pub(super) struct OnePole {
    coef: f32,
    state: f32,
}

impl OnePole {
    fn coef(hz: f32, rate: f32) -> f32 {
        (-TAU * hz.clamp(1.0, rate * 0.49) / rate).exp()
    }

    fn low(&mut self, x: f32) -> f32 {
        self.state = x + (self.state - x) * self.coef;
        self.state
    }
}

#[derive(Default)]
pub(super) struct AirFilter {
    hz: f32,
    low: OnePole,
}

impl AirFilter {
    pub(super) fn run(&mut self, x: f32, gain: f32, rate: u32) -> f32 {
        if gain == 1.0 {
            self.low.state = x;
            return x;
        }
        let hz = f32::from_bits(BUS.hf_reference.load(Ordering::Relaxed));
        if self.hz != hz {
            self.hz = hz;
            self.low.coef = OnePole::coef(hz, rate as f32);
        }
        let low = self.low.low(x);
        low + gain * (x - low)
    }
}

#[derive(Default)]
struct Bands {
    lf: OnePole,
    hf: OnePole,
}

impl Bands {
    fn tune(&mut self, lf: f32, hf: f32) {
        self.lf.coef = OnePole::coef(lf, RATE as f32);
        self.hf.coef = OnePole::coef(hf, RATE as f32);
    }

    fn apply(&mut self, x: f32, [low_gain, mid_gain, high_gain]: [f32; 3]) -> f32 {
        let (low, below_hf) = (self.lf.low(x), self.hf.low(x));
        low_gain * low + mid_gain * (below_hf - low) + high_gain * (x - below_hf)
    }
}

struct Line {
    samples: Vec<f32>,
    at: usize,
}

impl Line {
    fn new(seconds: f32) -> Self {
        Self { samples: vec![0.0; (seconds * RATE as f32) as usize + 2], at: 0 }
    }

    fn push(&mut self, x: f32) {
        self.at = (self.at + 1) % self.samples.len();
        self.samples[self.at] = x;
    }

    fn tap(&self, delay: f32) -> f32 {
        let len = self.samples.len();
        let delay = delay.clamp(0.0, (len - 2) as f32);
        let whole = delay as usize;
        let a = self.samples[(self.at + len - whole) % len];
        let b = self.samples[(self.at + 2 * len - whole - 1) % len];
        a + (b - a) * (delay - whole as f32)
    }
}

struct Allpass {
    line: Line,
    delay: f32,
    gain: f32,
}

impl Allpass {
    fn new(seconds: f32) -> Self {
        Self { line: Line::new(seconds), delay: seconds * RATE as f32, gain: 0.0 }
    }

    fn run(&mut self, x: f32) -> f32 {
        let delayed = self.line.tap(self.delay - 1.0);
        let v = x + self.gain * delayed;
        self.line.push(v);
        delayed - self.gain * v
    }
}

/// An I3DL2-style reverb: filtered room input, early reflections from a tapped pre-delay, and a four-line feedback
/// network for the late reverb whose decay is split at the low and high references. Line lengths follow the mean free
/// path of a cube the environment's size, and echo and modulation scales are our own (unverified).
struct Reverb {
    input: Bands,
    input_gains: [f32; 3],
    room: f32,
    pre: Line,
    early_taps: [(f32, f32); 4],
    early_diffuser: Allpass,
    reflections: f32,
    early_pan: [f32; 2],
    late_delay: f32,
    late: f32,
    late_diffusers: [Allpass; 2],
    lines: [Line; 4],
    lengths: [f32; 4],
    damping: [Bands; 4],
    decay: [[f32; 3]; 4],
    late_pan: [f32; 2],
    echo: Line,
    echo_delay: f32,
    echo_depth: f32,
    phase: f32,
    phase_step: f32,
    wobble: f32,
}

impl Reverb {
    fn new() -> Self {
        Self {
            input: Bands::default(),
            input_gains: [1.0; 3],
            room: 0.0,
            pre: Line::new(MAX_PRE_SECONDS),
            early_taps: [(0.0, 0.0); 4],
            early_diffuser: Allpass::new(0.0047),
            reflections: 0.0,
            early_pan: [1.0; 2],
            late_delay: 0.0,
            late: 0.0,
            late_diffusers: [Allpass::new(0.0061), Allpass::new(0.0089)],
            lines: std::array::from_fn(|_| Line::new(MAX_LINE_SECONDS + MAX_WOBBLE_SECONDS)),
            lengths: [0.0; 4],
            damping: Default::default(),
            decay: [[0.0; 3]; 4],
            late_pan: [1.0; 2],
            echo: Line::new(MAX_ECHO_SECONDS),
            echo_delay: 0.0,
            echo_depth: 0.0,
            phase: 0.0,
            phase_step: 0.0,
            wobble: 0.0,
        }
    }

    fn silence(&mut self) {
        self.input = Bands::default();
        self.damping = Default::default();
        self.phase = 0.0;
        for line in [&mut self.pre, &mut self.early_diffuser.line, &mut self.echo].into_iter()
            .chain(self.late_diffusers.iter_mut().map(|diffuser| &mut diffuser.line))
            .chain(&mut self.lines)
        {
            line.samples.fill(0.0);
            line.at = 0;
        }
    }

    fn set(&mut self, setting: &ReverbSetting) {
        let rate = RATE as f32;
        let lead = LEAD as f32;
        let (lf, hf) = (setting.lf_reference, setting.hf_reference);
        self.input.tune(lf, hf);
        self.input_gains = [millibels(setting.room_lf as f32), 1.0, millibels(setting.room_hf as f32)];
        self.room = millibels(setting.room as f32);
        let free_path = 0.667 * setting.size.clamp(1.0, 100.0) / SPEED_OF_SOUND;
        let early_at = setting.reflections_delay.clamp(0.0, 0.3) * rate - lead;
        let norm = EARLY_TAPS.iter().map(|weight| weight * weight).sum::<f32>().sqrt();
        self.early_taps = std::array::from_fn(|k| (early_at + k as f32 * 0.3 * free_path * rate, EARLY_TAPS[k] / norm));
        let diffusion = 0.6 * setting.diffusion.clamp(0.0, 1.0);
        self.early_diffuser.gain = diffusion;
        self.late_diffusers.iter_mut().for_each(|diffuser| diffuser.gain = diffusion);
        self.reflections = millibels(setting.reflections as f32);
        self.early_pan = balance(setting.reflections_pan);
        self.late_delay = (setting.reflections_delay.clamp(0.0, 0.3) + setting.reverb_delay.clamp(0.0, 0.1)) * rate - lead;
        self.late_pan = balance(setting.reverb_pan);
        let decay = setting.decay.clamp(0.1, 20.0);
        let mut hf_ratio = setting.decay_hf.clamp(0.1, 2.0);
        if setting.flags & DECAY_HF_LIMIT != 0 && setting.air_absorption_hf < 0.0 {
            let air_db_per_metre = -setting.air_absorption_hf / 100.0;
            hf_ratio = hf_ratio.min(60.0 / (SPEED_OF_SOUND * air_db_per_metre) / decay);
        }
        let lf_ratio = setting.decay_lf.clamp(0.1, 2.0);
        let mut kept = 0.0;
        for (index, spread) in LINE_SPREAD.into_iter().enumerate() {
            let seconds = (free_path * spread).clamp(0.0025, MAX_LINE_SECONDS);
            self.lengths[index] = seconds * rate;
            let gain = |time: f32| 10f32.powf(-3.0 * seconds / time);
            self.decay[index] = [gain(decay * lf_ratio), gain(decay), gain(decay * hf_ratio)];
            self.damping[index].tune(lf, hf);
            kept += self.decay[index][1] * self.decay[index][1];
        }
        self.late = millibels(setting.reverb as f32) * (1.0 - kept / 4.0).max(0.0).sqrt();
        self.echo_delay = setting.echo_time.clamp(0.075, 0.25) * rate;
        self.echo_depth = 0.5 * setting.echo_depth.clamp(0.0, 1.0);
        self.phase_step = TAU / (setting.modulation_time.clamp(0.04, 4.0) * rate);
        self.wobble = setting.modulation_depth.clamp(0.0, 1.0) * MAX_WOBBLE_SECONDS * rate;
    }

    fn frame(&mut self, x: f32) -> [f32; 2] {
        let x = self.room * self.input.apply(x, self.input_gains);
        self.pre.push(x);
        let early = self.early_taps.iter().map(|&(at, weight)| self.pre.tap(at) * weight).sum::<f32>();
        let early = self.early_diffuser.run(early) * self.reflections;
        let late_in = self.pre.tap(self.late_delay) * self.late;
        let echo = self.echo.tap(self.echo_delay);
        self.echo.push(late_in + echo * self.echo_depth);
        let diffused = self.late_diffusers[0].run(late_in + echo * self.echo_depth);
        let late_in = self.late_diffusers[1].run(diffused);
        self.phase = (self.phase + self.phase_step) % TAU;
        let outs: [f32; 4] = std::array::from_fn(|index| {
            let wobble = if self.wobble > 0.0 { self.wobble * (1.0 + (self.phase + index as f32 * FRAC_PI_2).sin()) } else { 0.0 };
            let sample = self.lines[index].tap(self.lengths[index] + wobble);
            self.damping[index].apply(sample, self.decay[index])
        });
        let mix = outs.iter().sum::<f32>() * 0.5;
        for (line, out) in self.lines.iter_mut().zip(outs) {
            line.push(late_in + out - mix);
        }
        let late = [outs[0] + outs[2], outs[1] + outs[3]];
        std::array::from_fn(|side| early * self.early_pan[side] + late[side] * 0.5 * self.late_pan[side])
    }
}

fn balance(pan: [f32; 3]) -> [f32; 2] {
    let x = pan[0].clamp(-1.0, 1.0);
    [(1.0 - x).min(1.0), (1.0 + x).min(1.0)]
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/sound/reverb.rs"]
mod tests;
