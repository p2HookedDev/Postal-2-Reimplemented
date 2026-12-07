use super::*;
use std::f32::consts::{FRAC_PI_2, TAU};
use std::num::NonZero;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use bevy::asset::Asset;
use bevy::audio::Decodable;
use bevy::reflect::TypePath;
use p2_math::Vector;
use p2_vm::{LoaderRef, classes};

const AUDIO_SECTION: &str = "ALAudio.ALAudioSubsystem";
const USE_EAX: &str = "UseEAX";
const RATE: u32 = 44_100;
const SLOTS: usize = 4096;
/// Sends land this many frames ahead of the reverb's read point, so every sound mixed in the same output frame is heard.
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

/// One listener reverb as EAX takes it: gains in millibels, times in seconds, pans as EAX vectors.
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
    /// What retail sends when the listener's zone has no effect: the room level at its floor silences the reverb.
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

    /// EAX's "plain" environment, which retail selects when sound starts, before any zone effect is sent (unverified:
    /// the values are the EAX 3 preset table's, not read from a driver).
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

/// The VM side of retail's per-frame listener update: the listener zone's effect is sent again only when the zone's
/// effect changes or a script sets its `Updated`.
#[derive(Default)]
pub(in crate::play) struct ReverbChoice {
    current: Option<Option<ObjectId>>,
    sent: Option<ReverbSetting>,
}

impl ReverbChoice {
    pub(in crate::play) fn choose<L: LoaderRef>(&mut self, vm: &mut Vm<L>, listener: Vector) -> Option<ReverbSetting> {
        if !vm.config_value(AUDIO_SECTION, USE_EAX).is_some_and(|value| p2_vm::ini_truthy(value.trim())) {
            return None;
        }
        let effect = vm.zone_at(listener).and_then(|zone| vm.store.read_or(zone, classes::ZoneInfo::ZoneEffect, None)).filter(|&effect| !vm.store.is_deleted(effect));
        let updated = effect.is_some_and(|effect| vm.store.read_or(effect, classes::I3DL2Listener::Updated, 0) != 0);
        if self.current != Some(effect) || updated {
            self.current = Some(effect);
            self.sent = Some(match effect {
                Some(effect) => {
                    let setting = ReverbSetting::from_effect(vm, effect);
                    vm.store.set(effect, classes::I3DL2Listener::Updated, p2_vm::Value::Int(0));
                    setting
                }
                None => ReverbSetting::off(vm.audio().rolloff),
            });
        }
        self.sent
    }
}

/// The host's copy of what the listener hears. Retail only silences a reverb it set itself, so a first "off"
/// leaves the plain environment it starts with.
#[derive(Resource, Default)]
pub(super) struct ListenerReverb {
    heard: Option<ReverbSetting>,
}

impl ListenerReverb {
    fn hear(&mut self, wanted: ReverbSetting) -> Option<ReverbSetting> {
        let plain = self.heard.is_none_or(|heard| heard.environment == PLAIN_ENVIRONMENT);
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
            .init_resource::<Assets<ReverbOutput>>()
            .add_systems(Startup, start_reverb)
            .add_systems(Update, (hear_zone_reverb, send_levels).chain().after(SoundSystems::Mix));
    }

    fn finish(&self, app: &mut App) {
        if app.is_plugin_added::<bevy::audio::AudioPlugin>() {
            app.add_audio_source::<ReverbOutput>();
        }
    }
}

fn start_reverb(mut commands: Commands, mut outputs: ResMut<Assets<ReverbOutput>>) {
    commands.spawn((AudioPlayer(outputs.add(ReverbOutput)), PlaybackSettings::ONCE));
}

fn hear_zone_reverb(play: Res<Play>, mut reverb: ResMut<ListenerReverb>) {
    let Some(wanted) = play.world.as_ref().and_then(|world| world.frame.zone_reverb) else { return };
    if let Some(next) = reverb.hear(wanted) {
        BUS.set(next);
    }
}

/// Each sound's reverb level follows its own volume, its distance law swapped for the room rolloff, and its
/// air absorption over that distance (unverified: EAX's automatic per-source room adjustments are not modelled).
fn send_levels(
    play: Res<Play>,
    reverb: Res<ListenerReverb>,
    sounds: Res<Assets<PannedSound>>,
    cameras: Query<&Transform, With<SceneView>>,
    sinks: Query<(&AudioPlayer<PannedSound>, &AudioSink, Option<&HeardSound>)>,
) {
    let Some(setting) = reverb.heard.filter(|setting| !setting.is_off()) else { return };
    let camera = cameras.iter().next().map(|camera| camera.translation);
    let rolloff = play.world.as_ref().map_or(1.0, |world| world.frame.rolloff);
    for (player, sink, heard) in &sinks {
        let Some(sound) = sounds.get(&player.0) else { continue };
        let reach = heard.filter(|heard| !heard.centred).zip(camera).map(|(heard, camera)| (camera.distance(heard.position), heard.radius));
        let room = reach.map_or(1.0, |(distance, radius)| distance_gain(distance, radius, setting.room_rolloff) / distance_gain(distance, radius, rolloff));
        let air = reach.map_or(1.0, |(distance, _)| millibels(setting.air_absorption_hf * distance * UNITS_TO_METRES));
        sound.pan.set_send(sink.volume().to_linear() * if room.is_finite() { room } else { 1.0 }, air);
    }
}

fn millibels(level: f32) -> f32 {
    10f32.powf(level / 2000.0)
}

pub(super) struct Bus {
    frames: AtomicU64,
    slots: [AtomicU32; SLOTS],
    active: AtomicBool,
    hf_reference: AtomicU32,
    pending: AtomicBool,
    setting: Mutex<Option<ReverbSetting>>,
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

    pub(super) fn hf_reference(&self) -> f32 {
        f32::from_bits(self.hf_reference.load(Ordering::Relaxed))
    }

    fn set(&self, setting: ReverbSetting) {
        if let Ok(mut next) = self.setting.lock() {
            *next = Some(setting);
        }
        self.hf_reference.store(setting.hf_reference.to_bits(), Ordering::Relaxed);
        self.active.store(!setting.is_off(), Ordering::Relaxed);
        self.pending.store(true, Ordering::Release);
    }

    /// A source slower than the output holds its value over the frames it skips; a faster one averages its values.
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
        let input = self.bus.take();
        if self.bus.pending.swap(false, Ordering::Acquire) {
            match self.bus.setting.try_lock().ok().and_then(|next| *next) {
                Some(setting) => {
                    self.on = !setting.is_off();
                    if self.on {
                        self.reverb.get_or_insert_with(|| Box::new(Reverb::new())).set(&setting);
                    }
                }
                None => self.bus.pending.store(true, Ordering::Release),
            }
        }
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
    pub(super) fn run(&mut self, x: f32, gain: f32, hz: f32, rate: u32) -> f32 {
        if self.hz != hz {
            self.hz = hz;
            self.low.coef = OnePole::coef(hz, rate as f32);
        }
        let low = self.low.low(x);
        low + gain * (x - low)
    }
}

/// Splits a signal at the low and high reference frequencies; the three parts sum back to the input.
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

/// An EAX pan vector's sideways part as left and right gains (unverified: EAX's +x is taken as the listener's right).
fn balance(pan: [f32; 3]) -> [f32; 2] {
    let x = pan[0].clamp(-1.0, 1.0);
    [(1.0 - x).min(1.0), (1.0 + x).min(1.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn effect(room: i32) -> ReverbSetting {
        ReverbSetting { zoned: true, room, environment: 0, ..ReverbSetting::PLAIN }
    }

    #[test]
    fn a_first_off_keeps_the_plain_start_and_an_off_after_an_effect_silences_it() {
        let mut heard = ListenerReverb::default();
        assert_eq!(heard.hear(ReverbSetting::off(1.0)), Some(ReverbSetting::PLAIN));
        assert_eq!(heard.hear(ReverbSetting::off(1.0)), None);
        assert_eq!(heard.hear(effect(-500)), Some(effect(-500)));
        assert_eq!(heard.hear(effect(-500)), None);
        assert_eq!(heard.hear(ReverbSetting::off(1.0)), Some(ReverbSetting::off(1.0)));
        assert_eq!(ListenerReverb::default().hear(effect(-10_000)), Some(effect(-10_000)));
        assert!(ReverbSetting::off(1.0).is_off() && !ReverbSetting::PLAIN.is_off());
    }

    #[test]
    fn a_send_lands_ahead_of_the_read_point_held_or_averaged_to_the_output_rate() {
        let bus = Bus::new();
        let (mut slow, mut fast) = (SendCursor::default(), SendCursor::default());
        for frame in 0..LEAD {
            if frame % 2 == 0 {
                bus.send(&mut slow, 1.0);
            }
            bus.send(&mut fast, 2.0);
            bus.send(&mut fast, 4.0);
            assert_eq!(bus.take(), 0.0);
        }
        let heard: Vec<f32> = (0..6).map(|_| bus.take()).collect();
        assert_eq!(heard, [4.0; 6]);
    }

    #[test]
    fn a_reverb_rings_on_after_its_input_and_dies_away() {
        let mut reverb = Reverb::new();
        reverb.set(&ReverbSetting { room: 0, ..ReverbSetting::PLAIN });
        let energy = |reverb: &mut Reverb, frames: usize, input: f32| (0..frames).map(|_| reverb.frame(input)).map(|[l, r]| l * l + r * r).sum::<f32>();
        energy(&mut reverb, 1, 1.0);
        let ringing = energy(&mut reverb, RATE as usize / 2, 0.0);
        energy(&mut reverb, RATE as usize * 3, 0.0);
        let after = energy(&mut reverb, RATE as usize / 2, 0.0);
        assert!(ringing > 1e-4 && after < ringing * 1e-4, "{ringing} {after}");
    }

    #[test]
    fn an_off_room_is_silent_and_the_high_decay_is_held_to_the_air_absorption() {
        let mut reverb = Reverb::new();
        reverb.set(&ReverbSetting::off(1.0));
        assert!(reverb.room < 1e-4);
        let limited = ReverbSetting { decay: 10.0, decay_hf: 2.0, air_absorption_hf: -5.0, ..ReverbSetting::PLAIN };
        let free = ReverbSetting { flags: ALL_FLAGS & !DECAY_HF_LIMIT, ..limited };
        let (mut held, mut open) = (Reverb::new(), Reverb::new());
        held.set(&limited);
        open.set(&free);
        assert!(held.decay[0][2] < open.decay[0][2]);
    }

    #[test]
    fn pans_lean_to_their_side() {
        assert_eq!(balance([0.0; 3]), [1.0, 1.0]);
        assert_eq!(balance([1.0, 0.0, 0.0]), [0.0, 1.0]);
        assert_eq!(balance([-0.5, 0.0, 0.0]), [1.0, 0.5]);
    }
}
