use p2_math::Vector;
use super::*;
mod after_hud;
pub(crate) use after_hud::keep_changed_configs;
mod census;
mod frame;
pub use frame::*;
mod glow_lights;
mod host_reads;
mod level_lines;
mod particles;
mod render_marks;
pub(super) use render_marks::{FrameSight, MarkSight, RenderMarks};
pub(crate) use render_marks::ParticleSight;
mod run;
mod scene_links;
mod sounds;

pub(super) struct Sent {
    pub(super) frame: ActorSnapshot,
    pub(super) read_at: u64,
    pub(super) steady: bool,
    pub(super) view: ViewKey,
    pub(super) cull_volume: Option<ObjectId>,
    pub(super) beyond: bool,
    pub(super) others: Vec<ObjectId>,
}

#[derive(Default)]
pub(super) struct Quiet {
    pub(super) actors: FxHashSet<ObjectId>,
    pub(super) key: (ViewKey, Option<ObjectId>),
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

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ZoneSoundName {
    Sound(ObjectId),
    Song(String),
}

impl ZoneSoundName {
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

pub(super) struct Job {
    pub(super) submitted: Instant,
    pub(super) first_input: Option<Instant>,
    pub(super) frame: VmFrame,
    pub(super) batch: TickBatch,
    pub(super) playing: bool,
    pub(super) held: Vec<&'static str>,
    pub(super) mouse: [f32; 2],
    pub(super) typed: String,
    pub(super) key_events: Vec<(&'static str, bool)>,
    pub(super) toggle_fullscreen: bool,
    pub(super) cursor: Option<[f32; 2]>,
    pub(super) canvas: HudCanvas,
    pub(super) followed: FxHashSet<ObjectId>,
    pub(super) visible: FxHashSet<ObjectId>,
    pub(super) casting: FxHashSet<ObjectId>,
    pub(super) placed: Vec<(ObjectId, BoneFrame)>,
    pub(super) watched: Vec<ObjectId>,
    pub(super) sounding: Vec<ObjectId>,
    pub(super) emitter_reports: Vec<p2_unreal::emitter::EmitterReport>,
    pub(super) vm_profile: VmProfile,
    pub(super) beam_tags: Arc<[((ObjectId, usize), Vec<String>)]>,
    pub(super) movie_status: Vec<MovieStatus>,
    pub(super) sight: Option<FrameSight>,
}

pub(super) struct Simulation {
    pub(super) vm: Vm<Arc<Loader>>,
    pub(super) player: Option<ObjectId>,
    pub(super) player_pawn: Option<ObjectId>,
    pub(super) view: Option<p2_unreal::PlayerView>,
    pub(super) seen: usize,
    pub(super) recent: [Vec<ObjectId>; 2],
    pub(super) recent_read: Vec<ObjectId>,
    pub(super) settings_sent: bool,
    pub(super) quit: bool,
    pub(super) actors: ActorReads,
    pub(super) poses: PoseReads,
    pub(super) hud: HudReads,
    pub(super) lights: LightReads,
    pub(super) particles: ParticleReads,
    pub(super) level_lines: LevelLineReads,
    pub(super) scene: SceneReads,
    pub(super) audio: AudioReads,
    pub(super) music: MusicReads,
    pub(super) diagnostics: DiagnosticReads,
    pub(super) render_marks: RenderMarks,
}

#[derive(Default)]
pub(super) struct ActorReads {
    sent: FxHashMap<ObjectId, Sent>,
    quiet: Quiet,
    mirrored: FxHashMap<ObjectId, p2_unreal::native::NativeWords>,
    mark: u64,
    time_dilation: u32,
    cull_volume: Option<ObjectId>,
    view_key: ViewKey,
}

#[derive(Default)]
pub(super) struct PoseReads {
    posed: FxHashSet<ObjectId>,
    animations: FxHashMap<ObjectId, Option<Arc<PlayedAnimation>>>,
    sequences: FxHashMap<(ObjectId, p2_unreal::NameId), Option<usize>>,
    lower_names: FxHashMap<p2_unreal::NameId, Arc<str>>,
}

#[derive(Default)]
pub(super) struct HudReads {
    drawn: Vec<ObjectId>,
    kept: Arc<[CanvasItem]>,
    view: Option<p2_unreal::PlayerView>,
    looks: FxHashMap<ObjectId, u64>,
    unmeshed: FxHashSet<ObjectId>,
}

pub(super) struct LightReads {
    dynamic: Vec<ObjectId>,
    glows: Vec<ObjectId>,
    clock: p2_render_cpu::LightClock,
    coronas: Vec<ObjectId>,
    corona_quads: FxHashSet<ObjectId>,
    written: Vec<ObjectId>,
}

pub(super) struct ParticleReads {
    emitter_values: crate::emitter_changes::EmitterValues,
    beam_actors: FxHashMap<(ObjectId, usize), Vec<Option<ObjectId>>>,
    fluid_surfaces: Vec<ObjectId>,
    emitterless: FxHashSet<String>,
}

#[derive(Default)]
pub(super) struct LevelLineReads {
    world: Option<Arc<p2_collision::StaticWorld>>,
    written: Vec<ObjectId>,
    off: FxHashSet<u32>,
    shapes: FxHashMap<u32, p2_collision::LineShape>,
    blockers: FxHashMap<u32, p2_collision::LineShape>,
    sources: FxHashMap<u32, p2_collision::LineSource>,
}

pub(super) struct SceneReads {
    zone_fogs_sent: Vec<Option<p2_render::world::scene::ZoneFog>>,
    warps: Vec<ObjectId>,
    warp_links_sent: Vec<p2_render::world::scene::WarpLink>,
    sky_fallback: Option<ObjectId>,
    sky_sent: Option<p2_render::world::scene::SkyPlace>,
    switches: Vec<(ObjectId, Option<Option<ObjectId>>)>,
}

pub(super) struct AudioReads {
    volumes: Vec<ObjectId>,
    zone_keys: Vec<((ObjectId, usize), u32)>,
    reverb_choice: sound::ReverbChoice,
    ambient_paths: FxHashMap<ObjectId, Arc<str>>,
    sound_paths: FxHashSet<String>,
}

pub(super) struct MusicReads {
    dir: PathBuf,
    songs: FxHashMap<String, Option<Arc<[u8]>>>,
}

#[derive(Default)]
pub(super) struct DiagnosticReads {
    logged: FxHashSet<String>,
    reads: [u32; 3],
    slow_read_at: Option<Instant>,
    collect_reads_by_class: bool,
    reads_by_class: FxHashMap<p2_unreal::ClassId, [u32; 2]>,
    work_since: Option<(Instant, u32)>,
    work_second: WorkSecond,
    census_at: Option<Instant>,
    sampled_at: Option<Instant>,
    last_tick: Duration,
}

impl Simulation {
    pub(super) fn new(vm: Vm<Arc<Loader>>, player: Option<(ObjectId, Option<ObjectId>)>, music_dir: PathBuf) -> Self {
        let mut sim = Self {
            player: player.map(|(controller, _)| controller),
            player_pawn: player.and_then(|(_, pawn)| pawn),
            view: None,
            seen: vm.object_ids().count(),
            recent: Default::default(),
            recent_read: Vec::new(),
            settings_sent: false,
            quit: false,
            actors: ActorReads::default(),
            poses: PoseReads::default(),
            hud: HudReads::default(),
            lights: LightReads::new(&vm),
            particles: ParticleReads::new(&vm),
            level_lines: LevelLineReads::default(),
            scene: SceneReads::new(&vm),
            audio: AudioReads::new(&vm),
            music: MusicReads { dir: music_dir, songs: FxHashMap::default() },
            diagnostics: DiagnosticReads::default(),
            render_marks: RenderMarks::default(),
            vm,
        };
        sim.vm.store.log_writes();
        sim
    }
}

fn track(list: &mut Vec<ObjectId>, new: &[ObjectId], written: &[ObjectId], joins: impl Fn(ObjectId) -> bool, gone: impl Fn(ObjectId) -> bool) {
    list.extend(new.iter().copied().filter(|&actor| joins(actor)));
    for &actor in written {
        if let Err(at) = list.binary_search(&actor)
            && joins(actor)
        {
            list.insert(at, actor);
        }
    }
    list.retain(|&actor| !gone(actor));
}

fn level_time(vm: &Vm<Arc<Loader>>) -> f32 {
    vm.level().map_or(0.0, |level| vm.store.read_or(level, p2_unreal::classes::LevelInfo::TimeSeconds, 0.0))
}

#[derive(Default)]
pub(super) struct WorkSecond {
    counts: Vec<(&'static str, u64)>,
    functions: HashMap<String, p2_unreal::FunctionTime>,
    slowest: Option<(Duration, Vec<(&'static str, u64)>, Vec<(String, p2_unreal::FunctionTime)>)>,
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
        let spawned = std::thread::Builder::new().name("vm".into()).stack_size(p2_unreal::SCRIPT_STACK).spawn(move || {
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
    fn tracked_list_adds_joiners_in_order_and_drops_the_gone() {
        let id = ObjectId::from_index;
        let mut list = vec![id(1), id(4)];
        track(&mut list, &[id(6), id(7), id(8)], &[], |actor| [id(6), id(8)].contains(&actor), |actor| actor == id(4));
        assert_eq!(list, [id(1), id(6), id(8)]);
        track(&mut list, &[], &[], |_| true, |_| false);
        assert_eq!(list, [id(1), id(6), id(8)]);
    }

    #[test]
    fn a_written_object_that_joins_later_takes_its_place_by_id() {
        let id = ObjectId::from_index;
        let mut list = vec![id(2), id(6)];
        track(&mut list, &[id(9)], &[id(4), id(6), id(9), id(5), id(4), id(1)], |actor| actor != id(5), |actor| actor == id(1));
        assert_eq!(list, [id(2), id(4), id(6), id(9)]);
    }

}

