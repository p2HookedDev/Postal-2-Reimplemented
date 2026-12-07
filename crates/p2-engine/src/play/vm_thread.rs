use p2_math::{Rotator, Vector};
use super::*;
mod after_hud;
mod census;
mod glow_lights;
pub(in crate::play) use glow_lights::glows;
mod host_reads;
mod render_marks;
pub(super) use render_marks::{FrameSight, MarkSight, RenderMarks};
mod run;
mod scene_links;
mod sounds;
use sounds::song_bytes;

#[derive(Default)]
pub struct VmFrame {
    pub(super) step: f32,
    pub(super) view: Option<p2_vm::PlayerView>,
    pub(super) hud_view: Option<p2_vm::PlayerView>,
    pub(super) kept: Kept,
    pub(super) sound_files: Vec<(String, Option<p2_assets::Sound>)>,
    pub(super) ambients: Vec<(ObjectId, crate::actors::AmbientActor, Arc<str>)>,
    pub(super) zone_sounds: Option<Vec<ZoneSound>>,
    pub(super) zone_reverb: Option<sound::ReverbSetting>,
    pub(super) volume_fog: Option<p2_render::world::scene::ZoneFog>,
    pub(super) audio_channels: usize,
    pub(super) stereo: sound::Stereo,
    pub(super) rolloff: f32,
    pub(super) music: Vec<(MusicCommand, Option<Vector>, Option<Arc<[u8]>>)>,
    pub(super) actor_changes: Vec<(ObjectId, ActorSnapshot)>,
    pub(super) native_changes: Vec<(ObjectId, p2_vm::native::NativeWords)>,
    pub(super) poses: FxHashMap<ObjectId, Option<ActorPose>>,
    pub(super) ragdolls: FxHashMap<ObjectId, Vec<p2_assets::pose::Frame>>,
    pub(super) pointer: Pointer,
    pub(super) hud: Arc<[CanvasItem]>,
    pub(super) canvas_models: Vec<(ObjectId, CanvasModel)>,
    pub(super) forces: Vec<ActorForce>,
    pub(super) beam_ends: Vec<((ObjectId, usize), Vec<Option<Vector>>)>,
    pub(super) dynamic_lights: Vec<(ObjectId, p2_render_cpu::MeshLight)>,
    pub(super) glows: Vec<p2_render::world::frame_facts::GlowSource>,
    pub(super) level_time: f32,
    pub(super) person_hits: Vec<p2_vm::PersonHit>,
    pub(super) heads_lost: Vec<p2_vm::HeadLoss>,
    pub(super) severed_limbs: Vec<p2_vm::SeveredLimb>,
    pub(super) fluid_hits: Vec<p2_vm::FluidHit>,
    pub(super) fluid_touchers: Vec<(ObjectId, Vec<p2_particles::FluidToucher>)>,
    pub(super) corona_shown: Vec<(ObjectId, Vector, Rotator)>,
    pub(super) mover_muffled: Vec<ObjectId>,
    pub(super) fov: Option<f32>,
    pub(super) show_flags: Option<u32>,
    pub(super) render_mode: Option<p2_vm::RenderMode>,
    pub(super) screen: Option<p2_vm::ScreenEffects>,
    pub(super) movies: Vec<(String, ObjectId, p2_vm::MovieState)>,
    pub(super) paused: bool,
    pub(super) time_dilation: f32,
    pub(super) quit: bool,
    pub(super) times: Vec<(&'static str, Duration)>,
    pub(super) profile: FxHashMap<String, Duration>,
    pub(super) job_buffers: JobBuffers,
}

/// What the host takes at its own pace: a newer frame keeps what is still untaken from the frame before it.
#[derive(Default)]
pub(super) struct Kept {
    pub(super) travel: Option<String>,
    pub(super) spawned: Vec<Spawned>,
    pub(super) projections: Vec<(ProjectorEvent, Option<ProjectorActor>)>,
    pub(super) particles: Vec<ParticleCommand<EmitterProperties>>,
    pub(super) sounds: Vec<(PlayedSound, Option<Vector>)>,
    pub(super) plings: Vec<p2_vm::FluidPling>,
    pub(super) material_switches: Vec<(String, Option<String>)>,
    pub(super) emitter_changes: Vec<(ObjectId, (EmitterProperties, Option<String>))>,
    pub(super) window: Option<p2_vm::WindowRequest>,
    pub(super) projector_actors: Option<FxHashSet<ObjectId>>,
    pub(super) settings: Option<p2_host::settings::Settings>,
    pub(super) zone_fogs: Option<Vec<Option<p2_render::world::scene::ZoneFog>>>,
    pub(super) sky_place: Option<p2_render::world::scene::SkyPlace>,
    pub(super) warp_links: Option<Vec<p2_render::world::scene::WarpLink>>,
    pub(super) set_mouse: Option<[f32; 2]>,
    pub(super) screenshot: bool,
    pub(super) sound_stop: Option<p2_vm::SoundStop>,
}

impl Kept {
    fn clear(&mut self) {
        let Self { travel, spawned, projections, particles, sounds, plings, material_switches, emitter_changes, window, projector_actors, settings, zone_fogs, sky_place, warp_links, set_mouse, screenshot, sound_stop } = self;
        spawned.clear();
        projections.clear();
        particles.clear();
        sounds.clear();
        plings.clear();
        material_switches.clear();
        emitter_changes.clear();
        (*travel, *window, *projector_actors, *settings, *zone_fogs, *sky_place, *warp_links, *set_mouse, *screenshot, *sound_stop) = (None, None, None, None, None, None, None, None, false, None);
    }

    pub(super) fn carry_from(&mut self, old: &mut Self) {
        // No `..`: a new field fails to compile here until it says how it carries.
        let Self { travel, spawned, projections, particles, sounds, plings, material_switches, emitter_changes, window, projector_actors, settings, zone_fogs, sky_place, warp_links, set_mouse, screenshot, sound_stop } = old;
        self.travel = self.travel.take().or_else(|| travel.take());
        self.spawned.splice(0..0, spawned.drain(..));
        self.projections.splice(0..0, projections.drain(..));
        self.particles.splice(0..0, particles.drain(..));
        if let Some(stop) = self.sound_stop {
            sounds.retain(|(played, _)| !stop.stops(played.in_scene));
        }
        self.sounds.splice(0..0, sounds.drain(..));
        self.plings.splice(0..0, plings.drain(..));
        self.material_switches.splice(0..0, material_switches.drain(..));
        self.emitter_changes.splice(0..0, emitter_changes.drain(..));
        self.window = self.window.take().or_else(|| window.take());
        self.projector_actors = self.projector_actors.take().or_else(|| projector_actors.take());
        self.settings = self.settings.take().or_else(|| settings.take());
        self.zone_fogs = self.zone_fogs.take().or_else(|| zone_fogs.take());
        self.sky_place = self.sky_place.take().or_else(|| sky_place.take());
        self.warp_links = self.warp_links.take().or_else(|| warp_links.take());
        self.set_mouse = self.set_mouse.take().or_else(|| set_mouse.take());
        self.screenshot |= *screenshot;
        self.sound_stop = self.sound_stop.max(*sound_stop);
    }
}

pub(super) struct Sent {
    pub(super) frame: ActorSnapshot,
    pub(super) read_at: u64,
    pub(super) steady: bool,
    pub(super) view: ViewKey,
    pub(super) time_dilation: u32,
    pub(super) cull_volume: Option<ObjectId>,
    pub(super) beyond: bool,
    pub(super) others: Vec<ObjectId>,
}

/// Actors a pass may skip: their last pass found nothing to send, and since then no write reached them, no drawn
/// write reached one of their `others` and the key a pass compares stayed the same.
#[derive(Default)]
pub(super) struct Quiet {
    pub(super) actors: FxHashSet<ObjectId>,
    pub(super) key: (ViewKey, u32, Option<ObjectId>),
    pub(super) dependents: FxHashMap<ObjectId, Vec<ObjectId>>,
    pub(super) written: Vec<ObjectId>,
    pub(super) others: Vec<ObjectId>,
    peeked: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct ViewKey {
    pub(super) viewed: Option<ObjectId>,
    pub(super) behind: bool,
    pub(super) hud: u64,
    pub(super) hidden_pawn: Option<ObjectId>,
}

pub(super) enum CanvasModel {
    Static(MeshActor),
    Skeletal(CanvasMesh),
    Nothing,
}

pub struct CanvasMesh {
    pub path: String,
    pub skins: Vec<Option<p2_render::world::level::SkinMaterial>>,
    pub follow: FollowActor,
}

pub(crate) struct MovieStatus {
    pub(crate) movie: ObjectId,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) playing: bool,
}

/// What a zone entry plays: a sound object, or a song by its name in lower case.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ZoneSoundName {
    Sound(ObjectId),
    Song(String),
}

impl ZoneSoundName {
    /// Retail's zone adopts a playing source of the same sound, or a song whose name holds the entry's.
    pub(super) fn adopts(&self, entry: &Self) -> bool {
        match (self, entry) {
            (Self::Sound(playing), Self::Sound(entry)) => playing == entry,
            (Self::Song(playing), Self::Song(entry)) => playing.contains(entry.as_str()),
            _ => false,
        }
    }
}

pub(super) struct ZoneSound {
    pub(super) key: (ObjectId, usize),
    pub(super) name: ZoneSoundName,
    pub(super) sound: Option<String>,
    pub(super) song: Option<Arc<[u8]>>,
    pub(super) volume: f32,
    pub(super) pitch: f32,
    pub(super) fade_in: f32,
    pub(super) fade_out: f32,
}

#[derive(Default)]
pub(super) struct JobBuffers {
    pub(super) held: Vec<&'static str>,
    pub(super) followed: FxHashSet<ObjectId>,
    pub(super) visible: FxHashSet<ObjectId>,
    pub(super) casting: FxHashSet<ObjectId>,
    pub(super) placed: Vec<(ObjectId, BoneFrame)>,
    pub(super) watched: Vec<ObjectId>,
}

impl VmFrame {
    pub(super) fn part(&mut self, name: &'static str, started: Instant) {
        let now = Instant::now();
        p2_host::trace_sink::record_span(p2_host::trace_sink::Lane::Work, name, started, now);
        self.times.push((name, now - started));
    }

    pub(super) fn recycle(mut self, step: f32) -> Self {
        self.sound_files.clear();
        self.ambients.clear();
        self.music.clear();
        self.actor_changes.clear();
        self.native_changes.clear();
        self.poses.clear();
        self.ragdolls.clear();
        self.hud = Arc::default();
        self.canvas_models.clear();
        self.forces.clear();
        self.beam_ends.clear();
        self.dynamic_lights.clear();
        self.glows.clear();
        self.person_hits.clear();
        self.heads_lost.clear();
        self.severed_limbs.clear();
        self.fluid_hits.clear();
        self.fluid_touchers.clear();
        self.corona_shown.clear();
        self.mover_muffled.clear();
        self.movies.clear();
        self.times.clear();
        self.profile.clear();
        self.kept.clear();
        Self { step, view: None, hud_view: None, zone_sounds: None, pointer: Pointer::Captured, fov: None, screen: None, quit: false, ..self }
    }
}

pub(super) struct Job {
    pub(super) frame: VmFrame,
    pub(super) step: f32,
    pub(super) playing: bool,
    pub(super) held: Vec<&'static str>,
    pub(super) mouse: [f32; 2],
    pub(super) typed: String,
    pub(super) key_events: Vec<(&'static str, bool)>,
    pub(super) cursor: Option<[f32; 2]>,
    pub(super) canvas: HudCanvas,
    pub(super) followed: FxHashSet<ObjectId>,
    pub(super) visible: FxHashSet<ObjectId>,
    pub(super) casting: FxHashSet<ObjectId>,
    pub(super) placed: Vec<(ObjectId, BoneFrame)>,
    pub(super) watched: Vec<ObjectId>,
    pub(super) sounding: Vec<ObjectId>,
    pub(super) finished: Vec<ObjectId>,
    pub(super) vm_profile: VmProfile,
    pub(super) forces: bool,
    pub(super) beam_tags: Vec<((ObjectId, usize), Vec<String>)>,
    pub(super) movie_status: Vec<MovieStatus>,
    pub(super) sight: Option<FrameSight>,
}

pub(super) struct Simulation {
    pub(super) vm: Vm<Arc<Loader>>,
    pub(super) player: Option<ObjectId>,
    pub(super) player_pawn: Option<ObjectId>,
    pub(super) view: Option<p2_vm::PlayerView>,
    pub(super) hud_drawn: Vec<ObjectId>,
    pub(super) view_key: ViewKey,
    pub(super) hud_kept: Arc<[CanvasItem]>,
    pub(super) hud_view: Option<p2_vm::PlayerView>,
    pub(super) hud_looks: FxHashMap<ObjectId, u64>,
    pub(super) seen: usize,
    pub(super) logged: FxHashSet<String>,
    pub(super) recent: [Vec<ObjectId>; 2],
    pub(super) recent_read: Vec<ObjectId>,
    pub(super) lights: Vec<ObjectId>,
    pub(super) glows: Vec<ObjectId>,
    pub(super) light_clock: p2_render_cpu::LightClock,
    pub(super) volumes: Vec<ObjectId>,
    pub(super) switches: Vec<(ObjectId, Option<Option<ObjectId>>)>,
    pub(super) fluid_surfaces: Vec<ObjectId>,
    pub(super) corona_lights: Vec<ObjectId>,
    pub(super) corona_quads: FxHashSet<ObjectId>,
    pub(super) actor_zones: ZoneCache,
    pub(super) render_marks: RenderMarks,
    pub(super) posed: FxHashSet<ObjectId>,
    pub(super) animations: FxHashMap<ObjectId, Option<Arc<PlayedAnimation>>>,
    pub(super) sequences: FxHashMap<(ObjectId, p2_vm::NameId), Option<usize>>,
    pub(super) emitter_values: crate::emitter_changes::EmitterValues,
    /// Per beam emitter, the actor found for each end point tag; found again only when the end point count changes.
    pub(super) beam_actors: FxHashMap<(ObjectId, usize), Vec<Option<ObjectId>>>,
    pub(super) sent: FxHashMap<ObjectId, Sent>,
    pub(super) quiet: Quiet,
    pub(super) mirrored: FxHashMap<ObjectId, p2_vm::native::NativeWords>,
    pub(super) mark: u64,
    pub(super) time_dilation: u32,
    pub(super) cull_volume: Option<ObjectId>,
    pub(super) reads: [u32; 3],
    pub(super) reads_by_class: FxHashMap<p2_vm::ClassId, [u32; 2]>,
    pub(super) lower_names: FxHashMap<p2_vm::NameId, Arc<str>>,
    pub(super) settings_sent: bool,
    pub(super) zone_actors: Vec<Option<ObjectId>>,
    pub(super) zone_fogs_sent: Vec<Option<p2_render::world::scene::ZoneFog>>,
    pub(super) warps: Vec<ObjectId>,
    pub(super) warp_links_sent: Vec<p2_render::world::scene::WarpLink>,
    pub(super) sky_fallback: Option<ObjectId>,
    pub(super) sky_sent: Option<p2_render::world::scene::SkyPlace>,
    pub(super) music_dir: PathBuf,
    pub(super) songs: FxHashMap<String, Option<Arc<[u8]>>>,
    pub(super) zone_keys: Vec<((ObjectId, usize), u32)>,
    pub(super) reverb_choice: sound::ReverbChoice,
    pub(super) ambient_paths: FxHashMap<ObjectId, Arc<str>>,
    pub(super) sound_paths: FxHashSet<String>,
    pub(super) work_since: Option<(Instant, u32)>,
    pub(super) work_second: WorkSecond,
    pub(super) census_at: Option<Instant>,
    pub(super) unmeshed: FxHashSet<ObjectId>,
    pub(super) emitterless: FxHashSet<String>,
    pub(super) quit: bool,
}

#[derive(Default)]
pub(super) struct WorkSecond {
    counts: Vec<(&'static str, u64)>,
    functions: HashMap<String, p2_vm::FunctionTime>,
    slowest: Option<(Duration, Vec<(&'static str, u64)>, Vec<(String, p2_vm::FunctionTime)>)>,
}

/// Each actor's zone with the location bits it was found at; the level model never changes while a Simulation lives.
#[derive(Default)]
pub(super) struct ZoneCache(FxHashMap<ObjectId, ([u32; 3], u8)>);

impl ZoneCache {
    pub(super) fn zone(&mut self, actor: ObjectId, at: Vector, find: impl FnOnce(Vector) -> u8) -> u8 {
        let bits = <[f32; 3]>::from(at).map(f32::to_bits);
        match self.0.entry(actor) {
            std::collections::hash_map::Entry::Occupied(held) if held.get().0 == bits => held.get().1,
            entry => entry.insert_entry((bits, find(at))).get().1,
        }
    }
}

pub(super) enum Slot {
    Here(Box<Simulation>),
    Away,
    Lost,
}

pub(super) struct Worker {
    pub(super) jobs: Sender<(Box<Simulation>, Job)>,
    pub(super) done: Mutex<Receiver<(Box<Simulation>, VmFrame)>>,
}

impl Worker {
    pub(super) fn spawn() -> Option<Self> {
        let (jobs, inbox) = std::sync::mpsc::channel::<(Box<Simulation>, Job)>();
        let (outbox, done) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("vm".into()).stack_size(p2_vm::SCRIPT_STACK).spawn(move || {
            while let Ok((mut sim, job)) = inbox.recv() {
                let frame = sim.run(job);
                if outbox.send((sim, frame)).is_err() {
                    break;
                }
            }
        });
        match spawned {
            Ok(_) => Some(Self { jobs, done: Mutex::new(done) }),
            Err(error) => {
                bevy::log::warn!("VM thread: {error}; frames run on the main thread");
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cached_zone_is_found_again_only_when_its_actor_moves_to_other_bits() {
        let (mut zones, mut finds) = (ZoneCache::default(), 0);
        let (a, b) = (ObjectId::from_index(1), ObjectId::from_index(2));
        let mut zone = |actor, at: [f32; 3], answer| {
            zones.zone(actor, at.into(), |_| {
                finds += 1;
                answer
            })
        };
        assert_eq!(zone(a, [1.0, 2.0, 0.0], 4), 4);
        assert_eq!(zone(a, [1.0, 2.0, 0.0], 9), 4);
        assert_eq!(zone(b, [1.0, 2.0, 0.0], 5), 5);
        assert_eq!(zone(a, [1.0, 2.0, -0.0], 6), 6);
        assert_eq!(zone(a, [1.0, 2.0, -0.0], 7), 6);
        assert_eq!(finds, 3);
    }
}

