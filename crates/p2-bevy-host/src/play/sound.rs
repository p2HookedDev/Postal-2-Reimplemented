use super::*;
use bevy::audio::AddAudioSource;
use p2_unreal::{ESoundOcclusion, SoundPlace};

mod occlusion;
mod panned;
mod reverb;
mod watch;
use occlusion::Muffling;
use panned::{Pan, PannedSound};
pub(super) use reverb::{ReverbChoice, ReverbSetting};
use watch::{watch_audio, watch_output_device};

pub(super) struct SoundPlugin;

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum SoundSystems {
    Stop,
    Start,
    Mix,
}

impl Plugin for SoundPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SoundSources>()
            .configure_sets(Update, (SoundSystems::Stop, SoundSystems::Start, SoundSystems::Mix).chain().in_set(PlaySystems::Tick));
        if !app.is_plugin_added::<bevy::audio::AudioPlugin>() {
            app.add_systems(Update, discard_sounds.in_set(SoundSystems::Start).after(hand_off).before(look_ahead));
            return;
        }
        app.add_plugins(reverb::ReverbPlugin)
            .init_resource::<SoundBook>()
            .add_audio_source::<PannedSound>()
            .add_systems(Startup, watch_output_device)
            .add_systems(Update, watch_audio)
            .add_systems(Update, change_level.in_set(SoundSystems::Stop))
            .add_systems(Update, start_sounds.in_set(SoundSystems::Start).after(look_ahead))
            .add_systems(Update, (heard_volume, sound_limits, fade_sounds, pause_movie_sound, pause_with_game).chain().in_set(SoundSystems::Mix));
    }
}

fn discard_sounds(mut play: ResMut<Play>) {
    if let Some(world) = play.world.as_mut().filter(|world| world.fresh) {
        let audio = &mut world.frame.audio;
        audio.commands.clear();
        audio.sound_files.clear();
        (audio.zone_sounds, audio.sound_stop) = (None, None);
    }
}

struct ScriptSong {
    entity: Entity,
    name: ZoneSoundName,
    start: u64,
}

struct PlayingZoneSound {
    entries: Vec<(ObjectId, usize)>,
    name: ZoneSoundName,
    entity: Option<Entity>,
    volume: f32,
    fade_out: f32,
}

struct PlayingAmbient {
    entity: Entity,
    settings: crate::actors::AmbientActor,
}

#[derive(Resource, Default)]
pub(crate) struct SoundBook {
    generation: u64,
    songs: HashMap<i32, ScriptSong>,
    zone_sounds: Vec<PlayingZoneSound>,
    waiting_zones: Option<Vec<ZoneSound>>,
    ambients: FxHashMap<ObjectId, PlayingAmbient>,
    heard_now: FxHashSet<ObjectId>,
    voices: FxHashMap<(ObjectId, u8), Entity>,
    sounds: HashMap<String, Option<LoadedSound>>,
    flashbang: Option<(Entity, f32)>,
    flashbang_fade_in: Option<f32>,
    weakest_kept: Option<f32>,
    last_start: u64,
}

impl SoundBook {
    fn next_start(&mut self) -> u64 {
        self.last_start += 1;
        self.last_start
    }

    fn retain_songs(&mut self, keep: impl Fn(Entity) -> bool) {
        self.songs.retain(|_, song| keep(song.entity));
        self.zone_sounds.retain_mut(|playing| {
            playing.entity = playing.entity.filter(|&entity| keep(entity));
            playing.entity.is_some() || !playing.entries.is_empty()
        });
    }

    fn forget_song(&mut self, entity: Entity) {
        self.retain_songs(|other| other != entity);
    }

    fn add_sound_file(&mut self, path: String, file: Option<p2_assets::Sound>) {
        if file.is_none() {
            bevy::log::warn!("sound {path}: not found in a loaded package or its package file");
        }
        let loaded = file.and_then(|sound| loaded_sound(&path, sound));
        self.sounds.entry(path).or_insert(loaded);
    }

    fn sound(&self, path: &str) -> Option<LoadedSound> {
        self.sounds.get(path).cloned().flatten()
    }
}

fn start_sounds(
    mut commands: Commands,
    mut play: ResMut<Play>,
    mut book: ResMut<SoundBook>,
    mut panned: ResMut<Assets<PannedSound>>,
    statics: Option<Res<LevelStatics>>,
    cameras: Query<&SceneView>,
    playing: Query<(Entity, Has<SceneSound>), With<AudioPlayer<PannedSound>>>,
) {
    let generation = play.generation;
    let Some(world) = play.world.as_mut().filter(|world| world.fresh) else { return };
    book.flashbang = book.flashbang.filter(|&(entity, until)| world.seconds < until && commands.get_entity(entity).is_ok());
    if let Some(stop) = world.frame.audio.sound_stop.take() {
        let stopped: FxHashSet<Entity> = playing.iter().filter(|&(_, in_scene)| stop.stops(in_scene)).map(|(entity, _)| entity).collect();
        for &entity in &stopped {
            commands.entity(entity).despawn();
        }
        book.flashbang = book.flashbang.filter(|(entity, _)| !stopped.contains(entity));
        book.ambients.retain(|_, ambient| !stopped.contains(&ambient.entity));
        book.retain_songs(|entity| !stopped.contains(&entity));
        book.voices.retain(|_, entity| !stopped.contains(entity));
    }
    let eye = cameras.iter().next().copied();
    let level = statics.as_deref().map(|statics| &**statics.world()).zip(world.view_location());
    let hearing = Hearing { eye, level, generation, panned: &mut panned, stereo: world.frame.audio.stereo, rolloff: world.frame.audio.rolloff };
    play_world_sounds(&mut commands, world, &mut book, hearing);
}

#[derive(Component)]
struct SceneSound;

#[derive(Component)]
struct FlashbangSound;

#[derive(Component)]
struct PlainSound;

struct Hearing<'a> {
    eye: Option<SceneView>,
    level: Option<(&'a p2_collision::StaticWorld, p2_math::Vector)>,
    generation: u64,
    panned: &'a mut Assets<PannedSound>,
    stereo: Stereo,
    rolloff: f32,
}

impl Hearing<'_> {
    fn pan(&self, at: Option<Vec3>) -> Pan {
        let pan = Pan::default();
        if let (Some(at), Some(eye)) = (at, &self.eye) {
            pan.set(side_of(eye, at, self.stereo));
        }
        pan
    }

    fn panned(&mut self, bytes: &Arc<[u8]>, pan: &Pan) -> AudioPlayer<PannedSound> {
        AudioPlayer(self.panned.add(PannedSound { bytes: Arc::clone(bytes), pan: pan.clone() }))
    }
}

#[derive(Component)]
pub(crate) struct MovieSound(pub(crate) ObjectId);

fn pause_movie_sound(play: Res<Play>, sinks: Query<(&MovieSound, &AudioSink)>) {
    let Some(world) = play.world.as_ref() else { return };
    for (sound, sink) in &sinks {
        let script_paused = world.movies().iter().any(|(_, movie, state)| *movie == sound.0 && state.paused);
        if world.game_paused() || script_paused { sink.pause() } else { sink.play() }
    }
}

#[derive(Component)]
pub(crate) struct Pausable;

#[derive(Component)]
pub(crate) struct PausedWithGame;

fn pause_with_game(
    mut commands: Commands,
    play: Res<Play>,
    mut was_paused: Local<bool>,
    mut voices: Query<(Entity, &mut PlaybackSettings, Option<&AudioSink>, Has<PausedWithGame>), With<Pausable>>,
) {
    if play.retaining_scene {
        return;
    }
    let paused = play.world.as_ref().is_some_and(PlayWorld::game_paused);
    if paused == *was_paused {
        return;
    }
    *was_paused = paused;
    for (entity, mut settings, sink, held) in &mut voices {
        if paused {
            if sink.map_or(settings.paused, AudioSinkPlayback::is_paused) {
                continue;
            }
            if let Some(sink) = sink {
                sink.pause();
            }
            settings.paused = true;
            commands.entity(entity).try_insert(PausedWithGame);
        } else if held {
            if let Some(sink) = sink {
                sink.play();
            }
            settings.paused = false;
            commands.entity(entity).try_remove::<PausedWithGame>();
        }
    }
}

#[derive(Component)]
pub(crate) struct Channel {
    priority: f32,
    volume: f32,
    bonus: f32,
    start: u64,
    generation: u64,
    actor: Option<ObjectId>,
}

#[derive(Component)]
enum Background {
    Music,
    ZoneEffect(ObjectId),
}

impl Background {
    fn channel(&self, book: &mut SoundBook, world: &PlayWorld, volume: f32) -> Channel {
        let bonus = match self {
            Self::Music => STREAMED_MUSIC_BONUS + CENTRED_BONUS,
            Self::ZoneEffect(_) => CENTRED_BONUS,
        };
        let radius = if matches!(self, Self::Music) { MUSIC_RADIUS } else { 1.0 };
        let priority = sound_priority(volume, world.view_target_location().map(|at| at.size()), radius, bonus);
        Channel { priority, volume, bonus, start: book.next_start(), generation: book.generation, actor: None }
    }

    fn refresh(&self, world: &PlayWorld, channel: &mut Channel) {
        let (position, radius) = match *self {
            Self::Music => (p2_math::Vector::ZERO, MUSIC_RADIUS),
            Self::ZoneEffect(owner) => (world.actor(owner).map_or(p2_math::Vector::ZERO, |actor| actor.location), 1.0),
        };
        let distance = world.view_target_location().map(|at| (at - position).size());
        channel.priority = sound_priority(channel.volume, distance, radius, channel.bonus);
    }
}

pub(super) const SLOT_AMBIENT: u8 = 4;

#[derive(Component)]
pub(crate) struct BaseVolume(f32);

#[derive(Component)]
pub(crate) struct Fade {
    from: f32,
    to: f32,
    seconds: f32,
    elapsed: f32,
    end: FadeEnd,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FadeEnd {
    Keep,
    SetVolume,
    Despawn,
}

impl Fade {
    fn new(from: f32, to: f32, seconds: f32, end: FadeEnd) -> Self {
        Self { from, to, seconds, elapsed: 0.0, end }
    }

    fn progress(&self) -> f32 {
        if self.seconds > 0.0 { (self.elapsed / self.seconds).min(1.0) } else { 1.0 }
    }

    fn level(&self) -> f32 {
        self.from + (self.to - self.from) * self.progress()
    }
}

fn stop_fading(commands: &mut Commands, entity: Entity, seconds: f32) {
    if seconds <= 0.0 {
        commands.entity(entity).try_despawn();
        return;
    }
    commands.entity(entity).queue(move |mut entity: EntityWorldMut| {
        let from = entity.get::<Fade>().filter(|fade| fade.end != FadeEnd::SetVolume).map_or(1.0, Fade::level);
        entity.insert(Fade::new(from, 0.0, seconds, FadeEnd::Despawn));
    });
}

fn fade_to(commands: &mut Commands, entity: Entity, volume: f32, seconds: f32) {
    commands.entity(entity).queue(move |mut entity: EntityWorldMut| {
        if let Some(mut channel) = entity.get_mut::<Channel>() {
            channel.volume = volume;
        }
        if let Some(mut heard) = entity.get_mut::<HeardSound>() {
            heard.volume *= heard.fade;
            heard.fade = 1.0;
            let now = heard.volume;
            entity.insert(Fade::new(now, volume, seconds, FadeEnd::SetVolume));
        } else {
            let base = entity.get::<BaseVolume>().map_or(1.0, |base| base.0);
            let now = base * entity.get::<Fade>().map_or(1.0, Fade::level);
            entity.insert((BaseVolume(1.0), Fade::new(now, volume, seconds, FadeEnd::Keep)));
        }
    });
}

fn fade_sounds(mut commands: Commands, time: Res<Time>, mut book: ResMut<SoundBook>, mut fades: Query<(Entity, &mut Fade, Option<&mut BaseVolume>, Option<&mut AudioSink>)>, mut heard: Query<&mut HeardSound>) {
    for (entity, mut fade, base, sink) in &mut fades {
        if base.is_some() && sink.is_none() {
            continue;
        }
        fade.elapsed += time.delta_secs();
        let finished = fade.progress() >= 1.0;
        let level = if finished { fade.to } else { fade.level() };
        if let (Some(mut base), Some(mut sink)) = (base, sink) {
            let volume = base.0 * level;
            sink.set_volume(Volume::Linear(volume));
            if finished && fade.end == FadeEnd::Keep {
                base.0 = volume;
            }
        }
        if let Ok(mut heard) = heard.get_mut(entity) {
            if fade.end == FadeEnd::SetVolume {
                heard.volume = level;
            } else {
                heard.fade = level;
            }
        }
        if finished {
            if fade.end == FadeEnd::Despawn {
                book.forget_song(entity);
                commands.entity(entity).despawn();
            } else {
                commands.entity(entity).remove::<Fade>();
            }
        }
    }
}

fn sound_limits(
    mut commands: Commands,
    play: Res<Play>,
    mut book: ResMut<SoundBook>,
    channels: Query<(Entity, &Channel, Has<PlainSound>)>,
    sounds: Query<(Entity, Has<PlainSound>, Option<&Fade>), (With<AudioPlayer<PannedSound>>, Without<FlashbangSound>)>,
    mut playing: Local<Vec<(Entity, f32, u64)>>,
) {
    let flash = book.flashbang_fade_in.take();
    if let Some(seconds) = flash {
        for (entity, plain, fade) in &sounds {
            if plain {
                commands.entity(entity).despawn();
            } else if fade.is_none_or(|fade| fade.end == FadeEnd::Keep) {
                commands.entity(entity).insert(Fade::new(0.0, 1.0, seconds, FadeEnd::Keep));
            }
        }
    }
    let Some(world) = play.world.as_ref() else { return };
    playing.clear();
    for (entity, channel, plain) in &channels {
        if flash.is_some() && plain {
            continue;
        }
        if channel.generation == play.generation && channel.actor.is_some_and(|actor| world.is_gone(actor)) {
            commands.entity(entity).despawn();
        } else {
            let priority = if book.flashbang.is_some_and(|(active, _)| active == entity) { f32::INFINITY } else { channel.priority };
            playing.push((entity, priority, channel.start));
        }
    }
    let limit = world.frame.audio.channels;
    book.weakest_kept = None;
    if limit > 0 && playing.len() >= limit {
        playing.sort_unstable_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.2.cmp(&a.2)));
        let dropped = playing.len() - limit;
        for &(entity, _, _) in &playing[..dropped] {
            book.forget_song(entity);
            commands.entity(entity).despawn();
        }
        book.weakest_kept = Some(playing[dropped].1);
    }
}

pub(super) fn pitch_factor(pitch: f32) -> f32 {
    pitch.clamp(0.5, 2.0)
}

fn source_gain(channels: rodio::ChannelCount, distance: f32, radius: f32, rolloff: f32) -> f32 {
    if channels.get() == 1 { distance_gain(distance, radius, rolloff) } else { 1.0 }
}

#[derive(Component)]
pub(crate) struct HeardSound {
    actor: Option<ObjectId>,
    position: Vec3,
    volume: f32,
    radius: f32,
    fade: f32,
    speed: f32,
    channels: rodio::ChannelCount,
    centred: bool,
    stream: StreamFade,
    pan: Pan,
    place: SoundPlace,
}

#[derive(Clone, Copy, PartialEq)]
enum StreamFade {
    No,
    Legacy,
    FromVolume,
}

impl StreamFade {
    fn factor(self, volume: f32, distance: f32, reach: f32) -> f32 {
        let basis = match self {
            Self::No => return 1.0,
            Self::Legacy => 1.0,
            Self::FromVolume => volume,
        };
        if distance <= reach {
            basis
        } else if distance >= AUDIO_MAX_RADIUS_MULTIPLIER * reach {
            0.0
        } else {
            (basis - (distance - reach) / ((AUDIO_MAX_RADIUS_MULTIPLIER - 1.0) * reach)).clamp(0.0, 1.0)
        }
    }
}

#[derive(Resource, Default)]
pub(super) struct SoundSources {
    pub(super) generation: u64,
    pub(super) actors: Vec<ObjectId>,
}

fn heard_volume(
    time: Res<Time>,
    play: Res<Play>,
    statics: Option<Res<LevelStatics>>,
    cameras: Query<&SceneView>,
    mut sounds: Query<(&mut HeardSound, Option<&mut AudioSink>, Option<&mut Muffling>, &mut Channel, Option<&mut PlaybackSettings>)>,
    mut unpositioned: Query<(&mut Channel, Option<&Background>, Has<AudioSink>), Without<HeardSound>>,
    mut sources: ResMut<SoundSources>,
) {
    sources.generation = play.generation;
    sources.actors.clear();
    let Some(world) = &play.world else { return };
    for (mut channel, background, playing) in &mut unpositioned {
        if channel.generation == play.generation {
            sources.actors.extend(channel.actor);
            if playing && let Some(source) = background {
                source.refresh(world, &mut channel);
            }
        }
    }
    let Some(camera) = cameras.iter().next() else { return };
    let view = world.view_location();
    let target = world.view_target_location().map(|target| world.scene_position(target));
    let level = statics.as_deref().map(|statics| &**statics.world()).zip(view);
    for (mut heard, sink, mut muffling, mut channel, settings) in &mut sounds {
        let follows = heard.place == SoundPlace::FollowsActor;
        let current = channel.generation == play.generation;
        if !current || heard.actor.is_some_and(|actor| world.is_gone(actor)) {
            heard.actor = None;
        }
        let traced = heard.actor.filter(|_| follows && !heard.centred);
        if current {
            sources.actors.extend(traced.or(channel.actor));
        }
        let Some(mut sink) = sink else {
            if current && heard.stream == StreamFade::Legacy && let Some(mut settings) = settings {
                let distance = camera.position.distance(heard.position);
                settings.volume = Volume::Linear(world.heard_level(&heard, muffling.as_deref_mut(), level, distance, 0.0).gain);
            }
            continue;
        };
        if follows && let Some(actor) = heard.actor && let Some(snapshot) = world.actor(actor) {
            let location = world.place(actor).map_or(snapshot.location, |(at, _)| at);
            heard.position = world.scene_position(location);
        }
        let mut speed = heard.speed;
        if heard.channels.get() == 1 {
            heard.pan.set(if heard.centred { 0.0 } else { side_of(camera, heard.position, world.frame.audio.stereo) });
            if let (Some(actor), Some(listener)) = (traced, view) {
                let source = world.natives.read(actor, p2_unreal::classes::Actor::Velocity);
                let velocity = source - world.listener_velocity;
                speed *= doppler_shift(velocity, listener - world.level_position(heard.position));
            }
        }
        if sink.speed() != speed {
            sink.set_speed(speed);
        }
        let distance = camera.position.distance(heard.position);
        let mix = world.heard_level(&heard, muffling.as_deref_mut(), level, distance, time.delta_secs());
        sink.set_volume(Volume::Linear(mix.gain));
        if current {
            let radius = muffling.and_then(|muffling| muffling.reach).unwrap_or(heard.radius);
            let distance = target.map(|target| target.distance(heard.position));
            channel.priority = sound_priority(mix.stream_volume.unwrap_or(channel.volume), distance, radius, channel.bonus);
        }
    }
}

fn change_level(
    mut commands: Commands,
    play: Res<Play>,
    mut book: ResMut<SoundBook>,
    mut channels: Query<(Entity, &mut Channel, Option<&Background>, Option<&mut HeardSound>)>,
) {
    if book.generation == play.generation {
        return;
    }
    let (keep_music, offset) = match play.world.as_ref() {
        Some(world) => match world.music_from {
            MusicFrom::Fresh => (false, None),
            MusicFrom::Returned { generation } => (generation == book.generation, None),
            MusicFrom::Travel { generation, origin } => (generation == book.generation, Some(world.origin - origin)),
        },
        None => (play.retaining_scene, None),
    };
    for (entity, mut channel, background, heard) in &mut channels {
        let song = matches!(background, Some(Background::Music)) || heard.as_ref().is_some_and(|heard| heard.stream != StreamFade::No);
        if !keep_music || !song || channel.generation != book.generation {
            commands.entity(entity).despawn();
        } else if !play.retaining_scene {
            channel.generation = play.generation;
            if let (Some(mut heard), Some(offset)) = (heard, offset) {
                heard.actor = None;
                heard.position += offset;
            }
        }
    }
    // A failed load returns to the same actors. Keep their generation until the loader answers.
    if play.retaining_scene {
        return;
    }
    let mut next = SoundBook { generation: play.generation, last_start: book.last_start, ..Default::default() };
    if keep_music {
        next.songs = std::mem::take(&mut book.songs);
        next.zone_sounds = std::mem::take(&mut book.zone_sounds);
        next.zone_sounds.retain(|playing| matches!(playing.name, ZoneSoundName::Song(_)));
    }
    *book = next;
}

fn set_music_volume(world: &mut bevy::ecs::world::World, generation: u64, volume: f32) {
    let mut songs = world.query::<(&mut Channel, Option<&Background>, Option<&mut BaseVolume>, Option<&mut HeardSound>, Option<&Fade>, &mut PlaybackSettings, Option<&mut AudioSink>)>();
    for (mut channel, source, base, heard, fade, mut settings, sink) in songs.iter_mut(world) {
        if channel.generation != generation {
            continue;
        }
        if let (Some(Background::Music), Some(mut base)) = (source, base) {
            channel.volume = volume;
            base.0 = volume;
            settings.volume = Volume::Linear(volume * fade.map_or(1.0, Fade::level));
            if let Some(mut sink) = sink {
                sink.set_volume(settings.volume);
            }
        } else if let Some(mut heard) = heard && heard.stream == StreamFade::Legacy {
            channel.volume = volume;
            heard.volume = volume;
        }
    }
}

fn apply_audio_commands(commands: &mut Commands, world: &mut PlayWorld, book: &mut SoundBook, hearing: &mut Hearing) {
    let (camera, generation) = (hearing.eye.map(|eye| eye.position), hearing.generation);
    book.voices.retain(|_, &mut entity| commands.get_entity(entity).is_ok());
    let mut queued = std::mem::take(&mut world.frame.audio.commands);
    for command in queued.drain(..) {
        match command {
            AudioCommand::Sound(played, position) => play_sound(commands, world, book, hearing, played, position),
            AudioCommand::Music(MusicCommand::Play { handle, actor, volume, radius, pitch, fade_in, legacy, in_scene, allow_pause, song: name }, position, song) => {
                if book.flashbang.is_some() {
                    continue;
                }
                let Some(song) = song else { continue };
                let bytes = song.bytes;
                let heard_at = position.map(|position| world.scene_position(position)).filter(|_| radius > 0.0);
                let settings = PlaybackSettings::LOOP.with_volume(Volume::Linear(volume)).with_speed(pitch_factor(pitch));
                let entity = match heard_at {
                    Some(position) => {
                        let fading_in = fade_in > 0.0;
                        let stream = if legacy { StreamFade::Legacy } else { StreamFade::FromVolume };
                        let pan = hearing.pan(Some(position));
                        let player = hearing.panned(&bytes, &pan);
                        let heard = HeardSound { actor, position, volume, radius, fade: if fading_in { 0.0 } else { 1.0 }, speed: pitch_factor(pitch), channels: song.channels, centred: false, stream, pan, place: SoundPlace::FollowsActor };
                        let mut muffling = Muffling::new();
                        let distance = camera.map_or(0.0, |camera| camera.distance(position));
                        let started = world.heard_level(&heard, Some(&mut muffling), hearing.level, distance, 0.0);
                        let target_distance = world.view_target_location().map(|at| (world.level_position(position) - at).size());
                        let bonus = STREAMED_MUSIC_BONUS;
                        let priority = sound_priority(volume, target_distance, muffling.to.unwrap_or(radius), bonus);
                        let channel = Channel { priority, volume, bonus, start: book.next_start(), generation, actor: None };
                        let entity = commands.spawn((player, settings.with_volume(Volume::Linear(started.gain)), heard, muffling, channel)).id();
                        if fading_in {
                            commands.entity(entity).insert(Fade::new(0.0, 1.0, fade_in, FadeEnd::Keep));
                        }
                        entity
                    }
                    None => {
                        let source = Background::Music;
                        let channel = source.channel(book, world, volume);
                        let settings = if fade_in > 0.0 { settings.with_volume(Volume::SILENT) } else { settings };
                        let mut entity = commands.spawn((hearing.panned(&bytes, &Pan::default()), settings, BaseVolume(volume), source, channel));
                        if fade_in > 0.0 {
                            entity.insert(Fade::new(0.0, 1.0, fade_in, FadeEnd::Keep));
                        }
                        entity.id()
                    }
                };
                if in_scene {
                    commands.entity(entity).insert(SceneSound);
                }
                if allow_pause {
                    commands.entity(entity).insert(Pausable);
                }
                let song = ScriptSong { entity, name: ZoneSoundName::Song(name.to_lowercase()), start: book.last_start };
                if let Some(old) = book.songs.insert(handle, song) {
                    book.forget_song(old.entity);
                    stop_fading(commands, old.entity, 0.0);
                }
            }
            AudioCommand::Music(MusicCommand::SetVolume { volume }, ..) => {
                // Earlier plays may still be queued for insertion. Apply the level in command order.
                commands.queue(move |world: &mut bevy::ecs::world::World| set_music_volume(world, generation, volume));
            }
            AudioCommand::Music(MusicCommand::StopAll { fade_out }, ..) => {
                let zone_songs = book.zone_sounds.iter_mut().filter(|zone| matches!(zone.name, ZoneSoundName::Song(_))).filter_map(|zone| zone.entity.take());
                let songs: FxHashSet<_> = book.songs.drain().map(|(_, song)| song.entity).chain(zone_songs).collect();
                for entity in songs {
                    stop_fading(commands, entity, fade_out);
                }
            }
            AudioCommand::Music(MusicCommand::Stop { handle, fade_out }, ..) => {
                if let Some(song) = book.songs.remove(&handle) {
                    book.forget_song(song.entity);
                    stop_fading(commands, song.entity, fade_out);
                }
            }
        }
    }
    world.frame.audio.commands = queued;
}

fn play_world_sounds(commands: &mut Commands, world: &mut PlayWorld, book: &mut SoundBook, mut hearing: Hearing) {
    for (path, file) in world.frame.audio.sound_files.drain(..) {
        book.add_sound_file(path, file);
    }
    apply_audio_commands(commands, world, book, &mut hearing);
    play_ambients(commands, world, book, &mut hearing);
    play_zone_sounds(commands, world, book, &mut hearing);
}

fn play_ambients(commands: &mut Commands, world: &mut PlayWorld, book: &mut SoundBook, hearing: &mut Hearing) {
    let generation = hearing.generation;
    let mut ambients = std::mem::take(&mut world.frame.audio.ambients);
    let mut heard_now = std::mem::take(&mut book.heard_now);
    heard_now.clear();
    book.ambients.retain(|_, playing| commands.get_entity(playing.entity).is_ok());
    let target = world.view_target_location();
    for (actor, ambient, path) in ambients.drain(..) {
        heard_now.insert(actor);
        let position = world.scene_position(ambient.location);
        let radius = p2_unreal::sound_radius(ambient.radius);
        let speed = pitch_factor(ambient.pitch);
        if let Some(playing) = book.ambients.get_mut(&actor)
            && playing.settings.sound == ambient.sound
        {
            if playing.settings != ambient {
                let mut entity = commands.entity(playing.entity);
                entity.queue(move |mut held: EntityWorldMut| {
                    if let Some(mut heard) = held.get_mut::<HeardSound>() {
                        heard.position = position;
                        heard.volume = ambient.volume;
                        heard.radius = radius;
                        heard.speed = speed;
                        heard.centred = ambient.attached;
                    }
                    if let Some(mut channel) = held.get_mut::<Channel>() {
                        channel.volume = ambient.priority_volume;
                        channel.bonus = if ambient.attached { CENTRED_BONUS } else { 0.0 };
                    }
                });
                if playing.settings.attached != ambient.attached {
                    entity.try_remove::<Muffling>();
                    if !ambient.attached {
                        entity.try_insert(Muffling::new());
                    }
                }
                playing.settings = ambient;
            }
            continue;
        }
        if let Some(old) = book.ambients.remove(&actor) {
            commands.entity(old.entity).despawn();
        }
        let muffle = hearing.level.filter(|_| !ambient.attached).and_then(|(statics, listener)| {
            world.muffle(statics, listener, Some(actor), SoundPlace::FollowsActor, ambient.location)
        });
        let bonus = if ambient.attached { CENTRED_BONUS } else { 0.0 };
        let priority = sound_priority(ambient.priority_volume, target.map(|target| (ambient.location - target).size()), Muffling::target(muffle, radius), bonus);
        if ambient.priority_volume <= 0.0 || book.flashbang.is_some() || book.weakest_kept.is_some_and(|weakest| priority <= weakest) {
            continue;
        }
        let Some(loaded) = book.sound(&path) else { continue };
        let settings = PlaybackSettings::LOOP.with_volume(Volume::SILENT).with_speed(speed);
        let pan = hearing.pan((!ambient.attached).then_some(position));
        let player = hearing.panned(&loaded.bytes, &pan);
        let heard = HeardSound {
            actor: Some(actor), position, volume: ambient.volume, radius, fade: 1.0, speed, channels: loaded.channels,
            centred: ambient.attached, stream: StreamFade::No, pan, place: SoundPlace::FollowsActor,
        };
        let channel = Channel { priority, volume: ambient.priority_volume, bonus, start: book.next_start(), generation, actor: None };
        let entity = commands.spawn((player, settings, heard, channel, Pausable)).id();
        if !ambient.attached {
            commands.entity(entity).insert(Muffling::new());
        }
        book.ambients.insert(actor, PlayingAmbient { entity, settings: ambient });
    }
    book.ambients.retain(|actor, playing| {
        let keep = heard_now.contains(actor);
        if !keep {
            commands.entity(playing.entity).despawn();
        }
        keep
    });
    world.frame.audio.ambients = ambients;
    book.heard_now = heard_now;
}

fn play_zone_sounds(commands: &mut Commands, world: &mut PlayWorld, book: &mut SoundBook, hearing: &mut Hearing) {
    if book.flashbang.is_some() && world.frame.audio.zone_sounds.is_none() {
        return;
    }
    let Some(heard) = world.frame.audio.zone_sounds.take().or_else(|| book.waiting_zones.take()) else { return };
    let mut held = vec![Vec::new(); book.zone_sounds.len()];
    let mut waiting = false;
    for zone_sound in &heard {
        let existing = book.zone_sounds.iter().position(|playing| playing.entries.contains(&zone_sound.key) && playing.name.adopts(&zone_sound.name));
        let shared = existing.or_else(|| book.zone_sounds.iter().position(|playing| playing.entity.is_some() && playing.name.adopts(&zone_sound.name)));
        if let Some(index) = shared {
            held[index].push(zone_sound.key);
            let playing = &mut book.zone_sounds[index];
            playing.fade_out = zone_sound.fade_out;
            if playing.entries.is_empty() || playing.volume != zone_sound.volume {
                playing.volume = zone_sound.volume;
                if let Some(entity) = playing.entity {
                    fade_to(commands, entity, zone_sound.volume, zone_sound.fade_in);
                }
            }
            continue;
        }
        if let Some(song) = book.songs.values().filter(|song| song.name.adopts(&zone_sound.name)).min_by_key(|song| song.start) {
            fade_to(commands, song.entity, zone_sound.volume, zone_sound.fade_in);
            book.zone_sounds.push(PlayingZoneSound {
                entries: Vec::new(), name: song.name.clone(), entity: Some(song.entity), volume: zone_sound.volume, fade_out: zone_sound.fade_out,
            });
            held.push(vec![zone_sound.key]);
            continue;
        }
        if book.flashbang.is_some() {
            waiting = true;
            continue;
        }
        let bytes = match (&zone_sound.song, &zone_sound.sound) {
            (Some(song), _) => &song.bytes,
            (None, Some(path)) => {
                let Some(Some(loaded)) = book.sounds.get(path) else { continue };
                &loaded.bytes
            }
            (None, None) => continue,
        };
        let player = hearing.panned(bytes, &Pan::default());
        let (fade_in, fade_out) = (zone_sound.fade_in, zone_sound.fade_out);
        let settings = PlaybackSettings::LOOP.with_volume(Volume::SILENT).with_speed(zone_sound.pitch);
        let faded = (BaseVolume(zone_sound.volume), Fade::new(0.0, 1.0, fade_in, FadeEnd::Keep));
        let background = match zone_sound.name {
            ZoneSoundName::Song(_) => Background::Music,
            ZoneSoundName::Sound(_) => Background::ZoneEffect(zone_sound.key.0),
        };
        let channel = background.channel(book, world, zone_sound.volume);
        let entity = commands.spawn((player, settings, faded, Pausable, background, channel)).id();
        book.zone_sounds.push(PlayingZoneSound { entries: Vec::new(), name: zone_sound.name.clone(), entity: Some(entity), volume: zone_sound.volume, fade_out });
        held.push(vec![zone_sound.key]);
    }
    // The VM only sends a new list when the listener changes zones or a script edits an entry.
    book.waiting_zones = waiting.then_some(heard);
    let mut held = held.into_iter();
    book.zone_sounds.retain_mut(|playing| {
        let was_held = !playing.entries.is_empty();
        playing.entries = held.next().unwrap_or_default();
        if !playing.entries.is_empty() {
            return true;
        }
        let Some(entity) = playing.entity else { return false };
        if was_held {
            stop_fading(commands, entity, playing.fade_out);
            if playing.fade_out <= 0.0 {
                book.songs.retain(|_, song| song.entity != entity);
                return false;
            }
        }
        true
    });
}

struct SoundMix {
    gain: f32,
    stream_volume: Option<f32>,
}

impl PlayWorld {
    fn heard_level(&self, heard: &HeardSound, muffling: Option<&mut Muffling>, level: Option<(&p2_collision::StaticWorld, p2_math::Vector)>, distance: f32, seconds: f32) -> SoundMix {
        let (mut reach, mut reference) = (heard.radius, heard.radius);
        if let (Some(muffling), Some((statics, listener))) = (muffling, level) {
            let muffle = self.muffle(statics, listener, heard.actor, heard.place, self.level_position(heard.position));
            reach = muffle.map_or(heard.radius, |zone| heard.radius * zone);
            reference = muffling.heard_radius(muffle, heard.radius, seconds);
            let earlier = muffling.reach.replace(reach);
            if heard.stream == StreamFade::Legacy {
                reach = earlier.unwrap_or(reach);
            }
        }
        if heard.centred {
            return SoundMix { gain: heard.volume * heard.fade, stream_volume: None };
        }
        let rolled_off = source_gain(heard.channels, distance, reference, self.frame.audio.rolloff);
        let volume = match heard.stream {
            StreamFade::No => return SoundMix { gain: heard.volume * heard.fade * rolled_off, stream_volume: None },
            _ if reach <= 0.0 => return SoundMix { gain: 0.0, stream_volume: None },
            StreamFade::Legacy => heard.volume,
            StreamFade::FromVolume => heard.volume * reference / reach,
        };
        let gain = (volume * heard.stream.factor(volume, distance, reach) * heard.fade).clamp(0.0, 1.0) * rolled_off;
        SoundMix { gain, stream_volume: Some(volume) }
    }

    pub(crate) fn play_particle_hit(&mut self, emitter: ObjectId, sound: String, hit: &p2_particles::HitSound) {
        let audio = &mut self.frame.audio;
        let volume = (hit.volume * audio.sound_volume).clamp(0.0, 1.0);
        if volume <= 0.0 {
            return;
        }
        let occlusion = ESoundOcclusion::from_byte(self.natives.read(emitter, p2_unreal::classes::Actor::SoundOcclusion));
        let location = Some(hit.location);
        let played = PlayedSound {
            actor: Some(emitter), sound, slot: 0, volume, radius: p2_unreal::sound_radius(hit.radius), pitch: hit.pitch, attenuate: true,
            no_override: false, allow_pause: true, occlusion, flashbang: None, location, max_priority: false, in_scene: audio.scene_running, place: SoundPlace::Fixed,
        };
        audio.commands.push(AudioCommand::Sound(played, location));
    }
}

fn play_sound(commands: &mut Commands, world: &PlayWorld, book: &mut SoundBook, hearing: &mut Hearing, played: PlayedSound, position: Option<p2_math::Vector>) {
    let (camera, generation) = (hearing.eye.map(|eye| eye.position), hearing.generation);
    if played.volume <= 0.0 || book.flashbang.is_some() {
        return;
    }
    let Some(loaded) = book.sound(&played.sound) else { return };
    if let Some(override_duration) = played.flashbang {
        book.flashbang_fade_in = Some(override_duration * FLASHBANG_FADE_IN_SCALE);
        let settings = PlaybackSettings::DESPAWN.with_volume(Volume::Linear(played.volume)).with_speed(pitch_factor(played.pitch));
        let channel = Channel { priority: played.volume + CENTRED_BONUS, volume: played.volume, bonus: CENTRED_BONUS, start: book.next_start(), generation, actor: None };
        let mut flashbang = commands.spawn((hearing.panned(&loaded.bytes, &Pan::default()), settings, FlashbangSound, channel));
        book.flashbang = Some((flashbang.id(), world.seconds + loaded.duration.min(override_duration)));
        if played.allow_pause {
            flashbang.insert(Pausable);
        }
        if played.in_scene {
            flashbang.insert(SceneSound);
        }
        return;
    }
    let voice = played.actor.filter(|_| played.slot != 0).map(|actor| (actor, played.slot));
    if let Some(mut playing) = voice.and_then(|voice| book.voices.get(&voice)).and_then(|&entity| commands.get_entity(entity).ok()) {
        if played.no_override {
            return;
        }
        playing.despawn();
    }
    let source = position.map(|position| world.scene_position(position));
    let heard_at = source.filter(|_| played.attenuate);
    let mut muffling = Muffling::new();
    let muffle = position.filter(|_| played.attenuate && played.occlusion != ESoundOcclusion::None)
        .zip(hearing.level).and_then(|(at, (statics, listener))| world.muffle(statics, listener, played.actor, played.place, at));
    let radius = Muffling::target(muffle, played.radius);
    let reference = muffling.heard_radius(muffle, played.radius, 0.0);
    let gain = camera.zip(heard_at).map_or(1.0, |(camera, at)| source_gain(loaded.channels, camera.distance(at), reference, hearing.rolloff));
    let mode = if loaded.looping { PlaybackSettings::LOOP } else { PlaybackSettings::DESPAWN };
    let settings = mode.with_volume(Volume::Linear(played.volume * gain)).with_speed(pitch_factor(played.pitch));
    let distance = position.zip(world.view_target_location()).map(|(at, target)| (at - target).size());
    let mut bonus = if played.max_priority { MAX_PRIORITY_BONUS } else { 0.0 };
    if heard_at.is_none() {
        bonus += CENTRED_BONUS;
    }
    let priority = sound_priority(played.volume, distance, radius, bonus);
    let channel = Channel { priority, volume: played.volume, bonus, start: book.next_start(), generation, actor: played.actor.filter(|_| played.slot == SLOT_AMBIENT) };
    let pan = hearing.pan(heard_at);
    let player = hearing.panned(&loaded.bytes, &pan);
    let entity = match source {
        Some(position) => {
            let heard = HeardSound {
                actor: played.actor, position, volume: played.volume, radius: played.radius, fade: 1.0, speed: pitch_factor(played.pitch),
                channels: loaded.channels, centred: !played.attenuate, stream: StreamFade::No, pan, place: played.place,
            };
            let entity = commands.spawn((player, settings, heard, channel)).id();
            if played.attenuate && (played.occlusion != ESoundOcclusion::None || played.actor.is_some()) {
                commands.entity(entity).insert(muffling);
            }
            if played.attenuate && played.place == SoundPlace::FollowsActor && !played.in_scene && !played.max_priority {
                commands.entity(entity).insert(PlainSound);
            }
            entity
        }
        None => commands.spawn((player, settings, channel, BaseVolume(played.volume * gain))).id(),
    };
    if let Some((weapon, _)) = world.weapon_shot()
        && played.actor == Some(weapon)
        && p2_host::trace_sink::is_collecting()
        && let Some(timing) = world.report_timing()
    {
        p2_host::trace_sink::counter("shot VM ready to weapon audio command ms", timing.finished.elapsed().as_secs_f64() * 1000.0);
    }
    if played.allow_pause {
        commands.entity(entity).insert(Pausable);
    }
    if played.in_scene {
        commands.entity(entity).insert(SceneSound);
    }
    if let Some(voice) = voice {
        book.voices.insert(voice, entity);
    }
}

pub(crate) fn distance_gain(distance: f32, radius: f32, rolloff: f32) -> f32 {
    (radius / (radius + rolloff * (distance.max(radius) - radius))).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Stereo {
    #[default]
    Normal,
    Reversed,
}

fn side_of(camera: &SceneView, at: Vec3, stereo: Stereo) -> f32 {
    let side = (at - camera.position).normalize_or_zero().dot(camera.rotation * Vec3::X);
    match stereo {
        Stereo::Normal => side,
        Stereo::Reversed => -side,
    }
}

const SPEED_OF_SOUND: f32 = 343.3;
const UNITS_TO_METRES: f32 = 0.0127;
const FASTEST_DOPPLER: f32 = 300.0;

fn doppler_shift(velocity: p2_math::Vector, to_listener: p2_math::Vector) -> f32 {
    let distance = to_listener.size();
    if velocity.size() > FASTEST_DOPPLER || distance <= 0.0 {
        return 1.0;
    }
    SPEED_OF_SOUND / (SPEED_OF_SOUND - velocity.dot(to_listener) / distance * UNITS_TO_METRES)
}

pub(super) const AUDIO_MAX_RADIUS_MULTIPLIER: f32 = 100.0;
const CENTRED_BONUS: f32 = 1.0;
const STREAMED_MUSIC_BONUS: f32 = 3.0;
const MUSIC_RADIUS: f32 = 1000.0;
const MAX_PRIORITY_BONUS: f32 = 9999.0;
const FLASHBANG_FADE_IN_SCALE: f32 = 2.0;

fn sound_priority(volume: f32, distance: Option<f32>, radius: f32, bonus: f32) -> f32 {
    let reach = distance.filter(|_| radius != 0.0).map_or(1.0, |distance| (1.0 - (distance / (AUDIO_MAX_RADIUS_MULTIPLIER * radius)).powi(2)).clamp(0.01, 1.0));
    volume * reach + bonus
}

pub(crate) fn ambient_gain(volume: f32, ambient_volume: f32, sound_volume: f32) -> f32 {
    (volume * ambient_volume * sound_volume).clamp(0.0, 1.0)
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/play/sound.rs"]
mod tests;
