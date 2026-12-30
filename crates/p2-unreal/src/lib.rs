#![forbid(unsafe_code)]

mod actor_natives;
mod actors;
mod bolton;
mod bullet_hole;
mod bones;
mod ai_move;
mod ai_natives;
mod canvas;
mod client;
mod collision;
mod config;
mod damage;
mod entry;
pub use entry::{ENTRY_MAP, is_entry_map};
mod enums;
mod anim;
mod game_natives;
mod hash;
mod hearing;
mod injuries;
mod input;
pub mod interp;
mod matinee;
mod screen;
mod karma;
mod limbs;
mod links;
mod memory;
mod mover;
mod movement_natives;
mod native_id;
mod operators;
mod natives;
mod object_store;
mod object_table;
mod nav;
mod nav_jump;
mod pawn_anim;
mod physics;
mod projectile;
pub use p2_handoff::projector;
pub mod emitter;
mod gaps;
pub mod native;
pub use native::classes;

pub const HIGH_DETAIL_ACTORS: bool = true;
mod props;
mod ragdoll;
mod save;
mod script_hooks;
mod senses;
mod show;
mod stats;
mod side_packages;
mod find_spot;
mod states;
#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/test_dir.rs"]
mod test_dir;
mod travel;
mod util_natives;
mod deco_list;
mod volumes;
mod web;
pub use volumes::{coords_of, warp_clip_plane, warp_view};
mod profiling;
mod script_trace;
pub use script_trace::{LoggedCall, ScriptFrame, ScriptTracing, Slice};
mod world;
pub use world::LineBlocking;
mod class_load;
mod host_api;
mod objects;

use std::ops::Deref;
use std::sync::Arc;

use p2_package::flags::{RF_LOAD_FOR_ANY, RF_LOAD_FOR_GAME};
use p2_package::{Loader, Package, PackageId};
use rustc_hash::{FxHashMap, FxHashSet};
pub use actor_natives::{ActorFx, FluidHit, FluidPling, HeadLoss, MovieState, NEAR_CLIPPING_PLANE, PersonHit};
pub use canvas::{CanvasActorSample, CanvasEffect, CanvasItem, CanvasModel, CanvasParent, DrawSkin, SlotPlan, actor_calls, call_slots, slot_plans};
pub use enums::{ERenderStyle, ESoundOcclusion, FluidType};
pub use input::{DEFAULT_FOV, KeyChange, PlayerView, ViewScene};
pub use config::{AudioSettings, ChangedConfig, ConfigFile, ConfigFiles, LEVEL_LOADING_DATA, RENDER_DEVICE, VIEWPORT_MANAGER, WindowRequest, ini_truthy};
use p2_script::{Layouts, StructLayout, Type};

pub use anim::{AnimChannel, BoneControl, BoneDirection, PoseChannel, PoseSample};
pub use bones::MeshAnimations;
pub use game_natives::{ParticleCommand, ParticleSpawn};
pub use natives::{orthogonal_rotation, sound_radius};
pub use screen::{CameraEffect, Flash, MotionBlur, Overlay, ScreenEffects, Title};
pub use save::{SaveError, SaveGame, save_file_name, save_map};
pub use actors::Encroachment;
pub use client::{InteractionOrder, Pointer, VideoMode};
pub use travel::{ETravelType, TravelUrl};
pub use limbs::SeveredLimb;
pub use stats::StatTime;
pub use show::{RenderMode, SHOW_ACTORS, SHOW_CORONAS, SHOW_FOG, SHOW_PARTICLES, SHOW_SKY, SHOW_TERRAIN, show_bit_on};
pub use gaps::{GapUse, RetailGaps, UnknownUse, property_owner_and_name, script_properties};
pub use native::{NativeRead, ROWS};
pub use props::{ClassName, Kind, Prop, PropertyName, Slot};
pub use profiling::{FunctionProfiling, FunctionTime};

/// Must match each program's `/STACK:67108864` linker flag.
pub const SCRIPT_STACK: usize = 64 << 20;
pub use memory::Mem as PropertyBlock;
pub use object_store::{ObjectStore, Word};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Script(#[from] p2_script::Error),
    #[error(transparent)]
    Package(#[from] p2_package::Error),
    #[error("package {0} is not loaded")]
    PackageNotLoaded(String),
    #[error("class {0} not found")]
    ClassNotFound(String),
    #[error("native class layout {0}")]
    NativeLayout(String),
    #[error("export {0} is missing")]
    BadExport(usize),
    #[error("not supported yet: {0}")]
    Unsupported(String),
    #[error("native function {0} is not implemented")]
    UnknownNative(String),
    #[error("assertion failed in {function}, line {line}")]
    AssertFailed { function: String, line: u16 },
    #[error("invalid script jump target {0:#x}")]
    BadJump(u16),
    #[error("context skip of {skip} bytes does not span the {member_size}-byte member")]
    BadContextSkip { skip: u16, member_size: u32 },
    #[error("script array length {0} exceeds addressable storage")]
    ArrayTooLarge(usize),
    #[error("not supported yet: Infinite script recursion ({calls} calls) detected in {}", .chain.join(" <- "))]
    Recursion { calls: u32, chain: Vec<String> },
}

impl Error {
    pub(crate) fn unknown_native(native: impl std::fmt::Debug) -> Self {
        Self::UnknownNative(format!("{native:?}"))
    }
}

pub use p2_handoff::{NameId, ObjectId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClassId(u32);

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Byte(u8),
    Int(i32),
    Bool(bool),
    Float(f32),
    Object(Option<ObjectId>),
    Name(NameId),
    Str(Arc<str>),
    Array(Vec<Self>),
    Struct(Vec<Self>),
    Vector(p2_math::Vector),
    Rotator(p2_math::Rotator),
    Delegate { object: Option<ObjectId>, function: NameId },
    Map,
}

impl Value {
    pub(crate) fn of_struct(layout: &StructLayout, members: Vec<Self>) -> Self {
        let float = |i: usize| members.get(i).map_or(0.0, interp::float);
        let int = |i: usize| members.get(i).map_or(0, interp::int);
        match memory::StructKind::of(layout) {
            memory::StructKind::Vector => Self::Vector(p2_math::Vector::new(float(0), float(1), float(2))),
            memory::StructKind::Rotator => Self::Rotator(p2_math::Rotator::new(int(0), int(1), int(2))),
            memory::StructKind::Other => Self::Struct(members),
        }
    }
}

mod object;
pub use object::Object;

#[derive(Debug)]
#[expect(clippy::struct_excessive_bools, reason = "independent retail class flags, each read by name")]
pub struct Class {
    pub name: NameId,
    pub package: PackageId,
    pub export: usize,
    pub super_class: Option<ClassId>,
    probes: states::ProbeMasks,
    pub layout: Arc<StructLayout>,
    pub(crate) mem: memory::LayoutId,
    pub(crate) defaults: memory::Mem,
    index: FxHashMap<String, usize>,
    lower_index: std::sync::OnceLock<FxHashMap<String, usize>>,
    resolved: props::Resolved,
    natives: Arc<[u16]>,
    native_words: u32,
    class_object: Option<ObjectId>,
    name_slot: Option<usize>,
    class_slot: Option<usize>,
    config_name: String,
    config: bool,
    per_object_config: bool,
    localized: bool,
    abstract_class: bool,
    foreign_slots: native::ForeignSlots,
    input_slots: std::sync::OnceLock<Box<[u32]>>,
}

impl Class {
    pub(crate) fn is_actor(&self) -> bool {
        self.resolved.kinds() & (1 << Kind::Actor as u32) != 0
    }

    pub(crate) fn reads_object_config(&self) -> bool {
        self.per_object_config && (self.config || self.localized)
    }

    fn slot_named(&self, name: &str) -> Option<usize> {
        self.index.get(name).copied().or_else(|| lower_lookup(self.lower_index.get_or_init(|| lowercase_index(&self.layout)), name))
    }
}

pub trait LoaderRef: Deref<Target = Loader> + Clone + Send + Sync {
    fn with_package(&self, name: &str) -> Option<Result<Self, p2_package::ResolveError>>;
}

impl LoaderRef for Arc<Loader> {
    fn with_package(&self, name: &str) -> Option<Result<Self, p2_package::ResolveError>> {
        let mut loader = Loader::clone(self);
        Some(loader.load(name).and_then(|id| loader.load_imports(id)).map(|()| Self::new(loader)))
    }
}

impl LoaderRef for &Loader {
    fn with_package(&self, _: &str) -> Option<Result<Self, p2_package::ResolveError>> {
        None
    }
}

#[derive(Default)]
pub struct Diagnostics {
    pub log: Vec<String>,
    pub missing_natives: std::collections::BTreeMap<String, usize>,
    reported_native_gaps: FxHashSet<(PackageId, usize)>,
    pub retail_gaps: Option<RetailGaps>,
    pub tick_profile: Option<FxHashMap<String, std::time::Duration>>,
    pub count_work: bool,
    pub(crate) function_profile: Option<profiling::FunctionProfile>,
    pub(crate) script_trace: Option<script_trace::ScriptTrace>,
    pub(crate) script_named: FxHashMap<PackageId, FxHashSet<(String, String)>>,
    pub(crate) failed_imports: FxHashSet<(PackageId, usize)>,
}

impl Diagnostics {
    pub(crate) fn missing_native(&mut self, name: &str) {
        match self.missing_natives.get_mut(name) {
            Some(count) => *count += 1,
            None => {
                self.missing_natives.insert(name.to_owned(), 1);
            }
        }
    }
}

#[derive(Default)]
pub struct VmOptions {
    pub player_physics: bool,
    pub data_dir: Option<std::path::PathBuf>,
    pub steam_apps: Vec<u32>,
    pub native_layout: native::NativeLayout,
    pub level_loading: Option<LevelLoading>,
    pub songs: Option<Box<SongReader>>,
}

pub type SongReader = dyn FnMut(&Loader, &str) -> Option<SongData> + Send + Sync;

#[derive(Clone)]
pub struct SongData {
    pub bytes: Arc<[u8]>,
    pub channels: std::num::NonZeroU16,
}

pub struct LevelLoading {
    pub actors: usize,
    pub on_actor: Box<dyn FnMut(usize) + Send + Sync>,
}

#[derive(Default)]
pub(crate) struct Media {
    pub(crate) anims: anim::Anims,
    pub(crate) bone_data: bones::BoneData,
    pub(crate) canvas: canvas::Canvas,
    pub(crate) subtitle_sounds: util_natives::SubtitleSounds,
    pub(crate) texture_sizes: FxHashMap<ObjectId, [i32; 2]>,
    pub(crate) sound_durations: FxHashMap<ObjectId, Option<f32>>,
}

#[derive(Default)]
pub(crate) struct HostIo {
    pub(crate) commands: Vec<HostCommand>,
    pending_travel: Option<(travel::TravelSource, travel::TravelItems)>,
    pub(crate) input: input::Input,
    pub(crate) logs: FxHashMap<ObjectId, std::fs::File>,
    pub(crate) client: client::Client,
    pub(crate) configs: config::Configs,
    pub(crate) fullscreen: Option<bool>,
    pub(crate) viewport: Option<([u32; 2], bool)>,
    pub(crate) music_handle: i32,
    pub(crate) pending_song: Option<String>,
    pub(crate) save_dir: Option<std::path::PathBuf>,
    pub(crate) saved_slots: FxHashSet<i32>,
    pub(crate) links: links::Links,
    pub(crate) web: web::Web,
}

#[derive(Default)]
pub(crate) struct ScriptRuntime {
    pub(crate) frame_pool: Vec<memory::Mem>,
    pub(crate) arg_pool: Vec<Vec<Value>>,
    pub(crate) out_pool: Vec<Vec<(usize, interp::Place)>>,
    pub(crate) functions: FxHashMap<(PackageId, usize), Arc<interp::Function>>,
    pub(crate) lookups: Lookups,
    pub(crate) children: FxHashMap<(PackageId, usize), FxHashMap<(String, bool), (PackageId, usize)>>,
    pub(crate) overlays: FxHashMap<(PackageId, usize), (PackageId, usize)>,
    pub(crate) script_depth: u32,
    pub(crate) in_singular: FxHashSet<ObjectId>,
    pub(crate) slot_lists: std::sync::Mutex<FxHashMap<(ClassId, &'static str), props::SlotList>>,
    pub(crate) states: states::States,
}

pub struct Vm<L> {
    loader: L,
    layouts: Layouts<L>,
    nav_graph: Option<nav::Graph>,
    hash: hash::CollisionHash,
    level: Option<ObjectId>,
    entry: entry::EntryLevel,
    rng: p2_math::Rng,
    travel_items: travel::TravelItems,
    travelling: Vec<travel::TravelActor>,
    left_hub_stack_level: i32,
    level_url: TravelUrl,
    level_address: Option<travel::LevelAddress>,
    last_url: TravelUrl,
    pending_load: Option<travel::PendingLoad>,
    script_caller: Option<interp::Caller>,
    pub actor_fx: ActorFx,
    side_packages: FxHashMap<String, Option<Arc<side_packages::SidePackage>>>,
    world: world::World,
    karma: karma::Karma,
    injuries: injuries::Injuries,
    compiled: Vec<Option<Arc<interp::compile::Code<L>>>>,
    pub diagnostics: Diagnostics,
    pub options: VmOptions,
    media: Media,
    host: HostIo,
    pub store: ObjectStore,
    script: ScriptRuntime,
}

#[derive(Debug, Clone, PartialEq)]
pub enum HostCommand {
    Sound(PlayedSound),
    Music(MusicCommand),
    Projector(ProjectorEvent),
    Particle(ParticleCommand),
    Travel(String),
    Window(WindowRequest),
    Quit,
    SetMouse([i32; 2]),
    SaveGame { slot: i32, dir: Option<std::path::PathBuf>, save: Box<SaveGame> },
    OpenUrl(String),
    Screenshot,
    StopSounds(SoundStop),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SoundStop {
    Scene,
    All,
}

impl SoundStop {
    pub fn stops(self, in_scene: bool) -> bool {
        self == Self::All || in_scene
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProjectorEvent {
    Attach(ObjectId),
    Detach(ObjectId),
    Abandon(ObjectId, f32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum MusicCommand {
    Play {
        handle: i32,
        song: String,
        actor: Option<ObjectId>,
        fade_in: f32,
        volume: f32,
        radius: f32,
        pitch: f32,
        legacy: bool,
        in_scene: bool,
        allow_pause: bool,
    },
    SetVolume { volume: f32 },
    Stop { handle: i32, fade_out: f32 },
    StopAll { fade_out: f32 },
}

#[derive(Debug, Clone, PartialEq)]
#[expect(clippy::struct_excessive_bools, reason = "mirrors retail `PlaySound`'s independent flags")]
pub struct PlayedSound {
    pub actor: Option<ObjectId>,
    pub sound: String,
    pub slot: u8,
    pub volume: f32,
    pub radius: f32,
    pub pitch: f32,
    pub attenuate: bool,
    pub no_override: bool,
    pub allow_pause: bool,
    pub occlusion: ESoundOcclusion,
    pub flashbang: Option<f32>,
    pub location: Option<p2_math::Vector>,
    pub max_priority: bool,
    pub in_scene: bool,
    pub place: SoundPlace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundPlace {
    FollowsActor,
    Fixed,
}

#[derive(Default)]
pub(crate) struct Lookups {
    pub(crate) object_path_key: String,
    pub(crate) members: FxHashMap<(ClassId, PackageId, i32), Option<usize>>,
    pub(crate) names: FxHashMap<(PackageId, usize), NameId>,
    pub(crate) object_consts: FxHashMap<(PackageId, i32), ObjectId>,
    pub(crate) object_const_generation: u32,
    pub(crate) class_objects: FxHashMap<ObjectId, Option<ClassId>>,
    pub(crate) hole_splats: FxHashMap<u32, Option<ClassId>>,
    pub(crate) casts: FxHashMap<(ClassId, PackageId, i32, bool), bool>,
    pub(crate) cast_targets: FxHashMap<(PackageId, i32), NameId>,
    pub(crate) class_tests: FxHashMap<ClassId, Vec<u8>>,
    pub(crate) functions: FxHashMap<(ClassId, u32, NameId), Option<Arc<interp::Function>>>,
    pub(crate) function_table: Vec<Arc<interp::Function>>,
    pub(crate) states: FxHashMap<(PackageId, usize), states::StateInfo>,
    pub(crate) class_states: FxHashMap<(ClassId, NameId), Option<(PackageId, usize)>>,
    pub(crate) auto_states: FxHashMap<ClassId, Option<((PackageId, usize), NameId)>>,
    pub(crate) event_names: FxHashMap<String, (NameId, Option<u32>)>,
    pub(crate) events: Vec<(NameId, Option<u32>)>,
    pub(crate) native_declarations: FxHashMap<u16, (PackageId, usize)>,
    pub(crate) stub_calls: FxHashMap<(NameId, PackageId, usize), String>,
    pub(crate) tag_indices: FxHashMap<memory::LayoutId, Arc<FxHashMap<String, usize>>>,
    pub(crate) class_names: ClassNames,
    pub(crate) fluid_puddle_known: bool,
}

#[derive(Default)]
pub(crate) struct ClassNames {
    pub(crate) anim_notify_scripted: NameId,
    pub(crate) anim_notify_script: NameId,
    pub(crate) anim_notify_sound: NameId,
    pub(crate) anim_notify_destroy_effect: NameId,
    pub(crate) anim_notify_effect: NameId,
    pub(crate) anim_notify_mat_sub_action: NameId,
    pub(crate) particle_emitter: NameId,
    pub(crate) fluid_surface_info: NameId,
    pub(crate) canvas: NameId,
    pub(crate) hud: NameId,
    pub(crate) limb: NameId,
    pub(crate) bolton_part: NameId,
    pub(crate) path_node: NameId,
    pub(crate) home_node: NameId,
    pub(crate) class: NameId,
    pub(crate) auto: NameId,
    pub(crate) begin: NameId,
}

impl ClassNames {
    fn new(mut intern: impl FnMut(&str) -> NameId) -> Self {
        Self {
            anim_notify_scripted: intern("AnimNotify_Scripted"),
            anim_notify_script: intern("AnimNotify_Script"),
            anim_notify_sound: intern("AnimNotify_Sound"),
            anim_notify_destroy_effect: intern("AnimNotify_DestroyEffect"),
            anim_notify_effect: intern("AnimNotify_Effect"),
            anim_notify_mat_sub_action: intern("AnimNotify_MatSubAction"),
            particle_emitter: intern("ParticleEmitter"),
            fluid_surface_info: intern("FluidSurfaceInfo"),
            canvas: intern("Canvas"),
            hud: intern("HUD"),
            limb: intern("Limb"),
            bolton_part: intern("BoltonPart"),
            path_node: intern("PathNode"),
            home_node: intern("HomeNode"),
            class: intern("Class"),
            auto: intern("Auto"),
            begin: intern("Begin"),
        }
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn new(loader: L) -> Self {
        let mut vm = Self {
            layouts: Layouts::new(loader.clone()),
            loader,
            travel_items: travel::TravelItems::Nothing,
            travelling: Vec::new(),
            left_hub_stack_level: 0,
            level_url: TravelUrl::default(),
            level_address: None,
            last_url: TravelUrl::default(),
            pending_load: None,
            script_caller: None,
            nav_graph: None,
            hash: hash::CollisionHash::default(),
            level: None,
            entry: entry::EntryLevel::default(),
            rng: p2_math::Rng::new(1),
            actor_fx: ActorFx::default(),
            world: world::World::default(),
            karma: karma::Karma::default(),
            injuries: injuries::Injuries::default(),
            compiled: Vec::new(),
            side_packages: FxHashMap::default(),
            diagnostics: Diagnostics::default(),
            options: VmOptions::default(),
            media: Media::default(),
            host: HostIo::default(),
            store: ObjectStore::default(),
            script: ScriptRuntime::default(),
        };
        vm.intern("None");
        let class_names = ClassNames::new(|name| vm.intern(name));
        vm.script.lookups.class_names = class_names;
        let events = states::EVENT_NAMES.iter().map(|name| (vm.intern(name), states::probe_bit(name))).collect();
        vm.script.lookups.events = events;
        vm
    }

    pub fn loader(&self) -> &Loader {
        &self.loader
    }

    pub fn open_song(&mut self, song: &str) -> Option<SongData> {
        self.options.songs.as_mut()?(&self.loader, song)
    }

    pub fn level_change_requested(&self) -> bool {
        self.host.commands.iter().any(|command| matches!(command, HostCommand::Travel(_) | HostCommand::Quit))
    }

    pub fn take_commands(&mut self, mut pick: impl FnMut(&HostCommand) -> bool) -> impl Iterator<Item = HostCommand> {
        let pending = &mut self.host.pending_travel;
        let items = &mut self.travel_items;
        let base = &self.last_url;
        self.host.commands.extract_if(.., move |command| {
            let (HostCommand::Travel(raw), Some((source, carried))) = (&*command, *pending) else { return pick(command) };
            // Only a successful host selection consumes the request. Other drains may precede UpdateURL.
            let resolved = source.browse(raw, base).map(|url| HostCommand::Travel(url.text()));
            if !pick(resolved.as_ref().unwrap_or(command)) {
                return false;
            }
            if let Some(resolved) = resolved {
                *command = resolved;
            }
            *items = carried;
            *pending = None;
            true
        })
    }

    pub fn intern(&mut self, name: &str) -> NameId {
        if let Some(id) = lower_lookup(&self.store.name_ids, name) {
            return id;
        }
        let id = NameId(self.store.names.len() as u32);
        self.store.names.push(name.to_owned());
        self.store.name_ids.insert(name.to_ascii_lowercase(), id);
        id
    }

    pub fn actors(&self) -> impl Iterator<Item = ObjectId> + '_ {
        self.store.actor_ids.iter().copied()
    }

    pub fn object_ids(&self) -> impl Iterator<Item = ObjectId> + use<L> {
        (0..self.store.objects.len() as u32).map(ObjectId)
    }
}

const MAX_CLASS_DEPTH: u32 = 256;

fn editor_only(pkg: &Package, export: usize) -> bool {
    pkg.exports.get(export).is_some_and(|e| e.object_flags & RF_LOAD_FOR_ANY != 0 && e.object_flags & RF_LOAD_FOR_GAME == 0)
}

fn lowercase_index(layout: &StructLayout) -> FxHashMap<String, usize> {
    let mut index = FxHashMap::default();
    for (i, field) in layout.properties.iter().enumerate() {
        index.entry(field.name.to_ascii_lowercase()).or_insert(i);
    }
    index
}

fn lower_lookup<T: Copy>(index: &FxHashMap<String, T>, name: &str) -> Option<T> {
    let mut lower = [0u8; 64];
    match lower.get_mut(..name.len()) {
        Some(lower) => {
            lower.copy_from_slice(name.as_bytes());
            lower.make_ascii_lowercase();
            index.get(std::str::from_utf8(lower).ok()?).copied()
        }
        None => index.get(&name.to_ascii_lowercase()).copied(),
    }
}

fn class_export_index<'a>(exports: impl Iterator<Item = (i32, &'a str)>) -> FxHashMap<String, usize> {
    let mut index = FxHashMap::default();
    for (i, (class_index, name)) in exports.enumerate() {
        if class_index == 0 {
            index.entry(name.to_ascii_lowercase()).or_insert(i);
        }
    }
    index
}

fn zero_slot(ty: &Type, array_dim: u32) -> Value {
    if array_dim > 1 {
        return Value::Array((0..array_dim).map(|_| zero(ty)).collect());
    }
    zero(ty)
}

fn zero(ty: &Type) -> Value {
    match ty {
        Type::Byte => Value::Byte(0),
        Type::Int => Value::Int(0),
        Type::Bool => Value::Bool(false),
        Type::Float => Value::Float(0.0),
        Type::Object | Type::Class => Value::Object(None),
        Type::Name => Value::Name(NameId::NONE),
        Type::Delegate => Value::Delegate { object: None, function: NameId::NONE },
        Type::Str | Type::String => Value::Str(String::new().into()),
        Type::Array(_) => Value::Array(Vec::new()),
        Type::FixedArray(inner, count) => Value::Array((0..*count).map(|_| zero(inner)).collect()),
        Type::Struct(layout) => Value::of_struct(layout, layout.properties.iter().map(|f| zero_slot(&f.ty, f.array_dim)).collect()),
        Type::Map => Value::Map,
    }
}

fn set_element(slot: &mut Value, ty: &Type, array_dim: u32, index: u32, value: Value) {
    let index = index as usize;
    match slot {
        Value::Array(elements) if array_dim > 1 => {
            if let Some(element) = elements.get_mut(index) {
                *element = value;
            }
        }
        Value::Array(elements) if !matches!(value, Value::Array(_)) => {
            if index >= memory::MAX_TAGGED_ELEMENTS {
                return;
            }
            if elements.len() <= index {
                let element = if let Type::Array(inner) = ty { zero(inner) } else { Value::Map };
                elements.resize(index + 1, element);
            }
            elements[index] = value;
        }
        _ => *slot = value,
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/class_export_index_tests.rs"]
mod class_export_index_tests;
