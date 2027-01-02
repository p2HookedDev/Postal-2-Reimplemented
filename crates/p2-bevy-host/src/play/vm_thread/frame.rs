use p2_math::{Rotator, Vector};
use super::*;
use p2_render::world::scene::{SkyPlace, WarpLink, ZoneFog};

#[derive(Default)]
pub struct VmFrame {
    pub(in crate::play) steps: u32,
    pub(in crate::play) step: f32,
    pub(in crate::play) view: Option<p2_unreal::PlayerView>,
    pub(in crate::play) unshaken: Option<Rotator>,
    pub(in crate::play) level_time: f32,
    pub(in crate::play) paused: bool,
    pub(in crate::play) time_dilation: f32,
    pub(in crate::play) quit: bool,
    pub(in crate::play) actor_changes: Vec<(ObjectId, ActorSnapshot)>,
    pub(in crate::play) native_changes: Vec<(ObjectId, p2_unreal::native::NativeWords)>,
    pub(in crate::play) poses: FxHashMap<ObjectId, Option<ActorPose>>,
    pub(in crate::play) ragdolls: FxHashMap<ObjectId, Vec<p2_assets::pose::Frame>>,
    pub(in crate::play) kept: Kept,
    pub(in crate::play) audio: AudioFrame,
    pub(in crate::play) lights: LightFrame,
    pub(in crate::play) hud: HudFrame,
    pub(in crate::play) scene: SceneFrame,
    pub(in crate::play) render: RenderFrame,
    pub(in crate::play) particles: ParticleFrame,
    pub(in crate::play) diagnostics: DiagnosticFrame,
    pub(in crate::play) job_buffers: JobBuffers,
}

#[derive(Default)]
pub(in crate::play) struct Kept {
    pub(in crate::play) travel: Option<String>,
    pub(in crate::play) spawned: Vec<Spawned>,
    pub(in crate::play) window: Option<p2_unreal::WindowRequest>,
    pub(in crate::play) settings: Option<p2_host::settings::Settings>,
    pub(in crate::play) set_mouse: Option<[f32; 2]>,
    pub(in crate::play) screenshot: bool,
}

#[derive(Default)]
pub(in crate::play) struct AudioFrame {
    pub(in crate::play) target_location: Option<Vector>,
    pub(in crate::play) sound_files: Vec<(String, Option<p2_assets::Sound>)>,
    pub(in crate::play) ambients: Vec<(ObjectId, crate::actors::AmbientActor, Arc<str>)>,
    pub(in crate::play) zone_sounds: Option<Vec<ZoneSound>>,
    pub(in crate::play) zone_reverb: Option<sound::ReverbSetting>,
    pub(in crate::play) sound_volume: f32,
    pub(in crate::play) scene_running: bool,
    pub(in crate::play) channels: usize,
    pub(in crate::play) stereo: sound::Stereo,
    pub(in crate::play) disable_pitch: bool,
    pub(in crate::play) rolloff: f32,
    pub(in crate::play) muffling: Vec<(ObjectId, Option<f32>)>,
    pub(in crate::play) zone_multipliers: Vec<f32>,
    pub(in crate::play) commands: Vec<AudioCommand>,
    pub(in crate::play) sound_stop: Option<p2_unreal::SoundStop>,
}

pub(in crate::play) enum AudioCommand {
    Sound(PlayedSound, Option<Vector>),
    Music(MusicCommand, Option<Vector>, Option<p2_unreal::SongData>),
}

impl AudioCommand {
    pub(super) fn stopped_by(&self, stop: p2_unreal::SoundStop) -> bool {
        match self {
            Self::Sound(PlayedSound { in_scene, .. }, _) | Self::Music(MusicCommand::Play { in_scene, .. }, ..) => stop.stops(*in_scene),
            Self::Music(MusicCommand::Defer { .. }, ..) => stop == p2_unreal::SoundStop::All,
            Self::Music(..) => false,
        }
    }
}

#[derive(Default)]
pub(in crate::play) struct LightFrame {
    pub(in crate::play) dynamic_lights: Vec<(ObjectId, p2_render_cpu::MeshLight)>,
    pub(in crate::play) glows: Vec<p2_render::world::frame_facts::GlowSource>,
    pub(in crate::play) corona_shown: Vec<(ObjectId, Vector, Rotator)>,
}

#[derive(Default)]
pub(in crate::play) struct HudFrame {
    pub(in crate::play) items: Arc<[CanvasItem]>,
    pub(in crate::play) view: Option<p2_unreal::PlayerView>,
    pub(in crate::play) draws: Arc<CanvasDraws>,
    pub(in crate::play) pointer: Pointer,
}

#[derive(Default)]
pub(in crate::play) struct SceneFrame {
    pub(in crate::play) volume_fog: Option<ZoneFog>,
    pub(in crate::play) material_switches: Vec<(String, Option<String>)>,
    pub(in crate::play) zone_fogs: Option<Vec<Option<ZoneFog>>>,
    pub(in crate::play) sky_place: Option<SkyPlace>,
    pub(in crate::play) warp_links: Option<Vec<WarpLink>>,
    pub(in crate::play) filtered_antiportals: p2_render::world::frame_facts::FilteredAntiportals,
}

#[derive(Default)]
pub(in crate::play) struct RenderFrame {
    pub(in crate::play) fov: Option<f32>,
    pub(in crate::play) show_flags: Option<u32>,
    pub(in crate::play) render_mode: Option<p2_unreal::RenderMode>,
    pub(in crate::play) screen: Option<p2_unreal::ScreenEffects>,
    pub(in crate::play) movies: Vec<(String, ObjectId, p2_unreal::MovieState)>,
    pub(in crate::play) shot: Option<(ObjectId, f32)>,
    pub(in crate::play) person_hits: Vec<p2_unreal::PersonHit>,
    pub(in crate::play) heads_lost: Vec<p2_unreal::HeadLoss>,
    pub(in crate::play) severed_limbs: Vec<p2_unreal::SeveredLimb>,
    pub(in crate::play) fluid_hits: Vec<p2_unreal::FluidHit>,
    pub(in crate::play) projections: Vec<(ProjectorEvent, Option<ProjectorActor>)>,
    pub(in crate::play) projector_actors: Option<FxHashSet<ObjectId>>,
}

#[derive(Default)]
pub(in crate::play) struct ParticleFrame {
    pub(in crate::play) retired_reports: Vec<p2_unreal::emitter::EmitterReport>,
    pub(in crate::play) forces: Vec<(ObjectId, Arc<[ActorForce]>)>,
    pub(in crate::play) beam_ends: Vec<BeamTargets>,
    pub(in crate::play) fluid_touchers: Vec<(ObjectId, Vec<p2_particles::FluidToucher>)>,
    pub(in crate::play) commands: Vec<ParticleCommand<EmitterProperties>>,
    pub(in crate::play) plings: Vec<p2_unreal::FluidPling>,
    pub(in crate::play) fluid_inits: Vec<crate::actors::FluidActor>,
    pub(in crate::play) emitter_changes: Vec<crate::emitter_changes::EmitterBatch>,
    pub(in crate::play) emitter_settings: Vec<(ObjectId, p2_particles::EmitterSettings)>,
    pub(in crate::play) level_lines: Option<Arc<p2_collision::LineOverlay>>,
}

#[derive(Default)]
pub(in crate::play) struct DiagnosticFrame {
    pub(in crate::play) timing: Option<ReportTiming>,
    pub(in crate::play) times: Vec<(&'static str, Duration)>,
    pub(in crate::play) profile: FxHashMap<String, Duration>,
}

#[derive(Clone, Copy)]
pub(crate) struct ReportTiming {
    pub(crate) first_input: Option<Instant>,
    pub(crate) submitted: Instant,
    pub(crate) finished: Instant,
}

impl VmFrame {
    pub(in crate::play) fn takes_mouse_look(&self) -> bool {
        !self.paused && self.hud.pointer == Pointer::Captured
    }

    pub(in crate::play) fn part(&mut self, name: &'static str, started: Instant) {
        let now = Instant::now();
        p2_host::trace_sink::record_span(p2_host::trace_sink::Lane::Work, name, started, now);
        self.diagnostics.times.push((name, now - started));
    }

    pub(in crate::play) fn recycle(mut self, step: f32) -> Self {
        self.actor_changes.clear();
        self.native_changes.clear();
        self.poses.clear();
        self.ragdolls.clear();
        self.kept.recycle();
        self.audio.recycle();
        self.lights.recycle();
        self.hud.recycle();
        self.scene.recycle();
        self.render.recycle();
        self.particles.recycle();
        self.diagnostics.recycle();
        Self { step, view: None, unshaken: None, quit: false, ..self }
    }

    pub(in crate::play) fn carry_from(&mut self, old: &mut Self) {
        self.kept.carry_from(&mut old.kept);
        self.audio.carry_from(&mut old.audio);
        self.scene.carry_from(&mut old.scene);
        self.render.carry_from(&mut old.render);
        self.particles.carry_from(&mut old.particles);
    }
}

impl Kept {
    fn recycle(&mut self) {
        let Self { travel, spawned, window, settings, set_mouse, screenshot } = self;
        spawned.clear();
        (*travel, *window, *settings, *set_mouse, *screenshot) = (None, None, None, None, false);
    }

    fn carry_from(&mut self, old: &mut Self) {
        let Self { travel, spawned, window, settings, set_mouse, screenshot } = old;
        self.travel = self.travel.take().or_else(|| travel.take());
        self.spawned.splice(0..0, spawned.drain(..));
        self.window = self.window.take().or_else(|| window.take());
        self.settings = self.settings.take().or_else(|| settings.take());
        self.set_mouse = self.set_mouse.take().or_else(|| set_mouse.take());
        self.screenshot |= *screenshot;
    }
}

impl AudioFrame {
    fn recycle(&mut self) {
        let Self { target_location, sound_files, ambients, zone_sounds, zone_reverb: _, sound_volume: _, scene_running: _, channels: _, stereo: _, disable_pitch: _, rolloff: _, muffling, zone_multipliers, commands, sound_stop } = self;
        sound_files.clear();
        ambients.clear();
        muffling.clear();
        zone_multipliers.clear();
        commands.clear();
        (*target_location, *zone_sounds, *sound_stop) = (None, None, None);
    }

    pub(in crate::play) fn carry_from(&mut self, old: &mut Self) {
        let Self { target_location: _, sound_files, ambients: _, zone_sounds, zone_reverb: _, sound_volume: _, scene_running: _, channels: _, stereo: _, disable_pitch: _, rolloff: _, muffling: _, zone_multipliers: _, commands, sound_stop } = old;
        if let Some(stop) = self.sound_stop {
            commands.retain(|command| !command.stopped_by(stop));
        }
        self.commands.splice(0..0, commands.drain(..));
        self.sound_files.splice(0..0, sound_files.drain(..));
        self.zone_sounds = self.zone_sounds.take().or_else(|| zone_sounds.take());
        self.sound_stop = self.sound_stop.max(*sound_stop);
    }
}

impl LightFrame {
    fn recycle(&mut self) {
        let Self { dynamic_lights, glows, corona_shown } = self;
        dynamic_lights.clear();
        glows.clear();
        corona_shown.clear();
    }
}

impl HudFrame {
    fn recycle(&mut self) {
        let Self { items, view, draws, pointer } = self;
        *draws = Arc::default();
        (*items, *view, *pointer) = (Arc::default(), None, Pointer::Captured);
    }
}

impl SceneFrame {
    fn recycle(&mut self) {
        let Self { volume_fog: _, material_switches, zone_fogs, sky_place, warp_links, filtered_antiportals } = self;
        material_switches.clear();
        filtered_antiportals.main.clear();
        filtered_antiportals.child.clear();
        (*zone_fogs, *sky_place, *warp_links) = (None, None, None);
    }

    fn carry_from(&mut self, old: &mut Self) {
        let Self { volume_fog: _, material_switches, zone_fogs, sky_place, warp_links, filtered_antiportals: _ } = old;
        self.material_switches.splice(0..0, material_switches.drain(..));
        self.zone_fogs = self.zone_fogs.take().or_else(|| zone_fogs.take());
        self.sky_place = self.sky_place.take().or_else(|| sky_place.take());
        self.warp_links = self.warp_links.take().or_else(|| warp_links.take());
    }
}

impl RenderFrame {
    fn recycle(&mut self) {
        let Self { fov, show_flags: _, render_mode: _, screen, movies, shot, person_hits, heads_lost, severed_limbs, fluid_hits, projections, projector_actors } = self;
        movies.clear();
        *shot = None;
        person_hits.clear();
        heads_lost.clear();
        severed_limbs.clear();
        fluid_hits.clear();
        projections.clear();
        (*fov, *screen, *projector_actors) = (None, None, None);
    }

    fn carry_from(&mut self, old: &mut Self) {
        let Self { fov: _, show_flags: _, render_mode: _, screen: _, movies: _, shot: _, person_hits: _, heads_lost: _, severed_limbs: _, fluid_hits: _, projections, projector_actors } = old;
        self.projections.splice(0..0, projections.drain(..));
        self.projector_actors = self.projector_actors.take().or_else(|| projector_actors.take());
    }
}

impl ParticleFrame {
    fn recycle(&mut self) {
        let Self { retired_reports, forces, beam_ends, fluid_touchers, commands, plings, fluid_inits, emitter_changes, emitter_settings, level_lines } = self;
        retired_reports.clear();
        forces.clear();
        beam_ends.clear();
        fluid_touchers.clear();
        commands.clear();
        plings.clear();
        fluid_inits.clear();
        emitter_changes.clear();
        emitter_settings.clear();
        *level_lines = None;
    }

    fn carry_from(&mut self, old: &mut Self) {
        let Self { retired_reports: _, forces: _, beam_ends: _, fluid_touchers: _, commands, plings, fluid_inits, emitter_changes, emitter_settings, level_lines } = old;
        self.commands.splice(0..0, commands.drain(..));
        self.plings.splice(0..0, plings.drain(..));
        self.fluid_inits.splice(0..0, fluid_inits.drain(..));
        self.emitter_changes.splice(0..0, emitter_changes.drain(..));
        self.emitter_settings.splice(0..0, emitter_settings.drain(..));
        self.level_lines = self.level_lines.take().or_else(|| level_lines.take());
    }
}

impl DiagnosticFrame {
    fn recycle(&mut self) {
        let Self { timing, times, profile } = self;
        *timing = None;
        times.clear();
        profile.clear();
    }
}
