use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::audio::{AudioPlayer, AudioSource, PlaybackSettings};
use bevy::ecs::prelude::{Commands, Entity};
use bevy::image::Image;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::tasks::{AsyncComputeTaskPool, Task, block_on};
use bevy_egui::EguiContexts;
use p2_bevy_assets::library::MovieTexture;
use p2_movie::{RoqDecoder, SAMPLE_RATE};
use p2_render::effects::animated_images::{AnimatedImages, MovieFrame};
use p2_unreal::{MovieState, ObjectId};
use rustc_hash::FxHashMap;

use super::AssetStores;
use crate::play::{MovieSound, Play};

const MOVIES_FOLDER: &str = "Movies";

struct Opened {
    bytes: Arc<[u8]>,
    decoder: RoqDecoder,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AtEnd {
    Stop,
    Rewind,
}

#[derive(Debug, PartialEq, Eq)]
enum Advance {
    Unchanged,
    NewFrame,
    Ended,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sizes {
    Any,
    PowersOfTwo,
}

impl Sizes {
    fn allow(self, [width, height]: [u32; 2]) -> bool {
        self == Self::Any || (width.is_power_of_two() && height.is_power_of_two())
    }
}

enum Next {
    Decode,
    Rewind,
    End,
}

struct Player {
    bytes: Arc<[u8]>,
    decoder: RoqDecoder,
    sizes: Sizes,
    frame_rate: f32,
    frames: u32,
    clock: f32,
    next: Next,
}

impl Player {
    fn new(opened: Opened, sizes: Sizes, frame_rate: i32) -> Self {
        let Opened { bytes, decoder } = opened;
        Self { bytes, decoder, sizes, frame_rate: frame_rate.max(1) as f32, frames: 0, clock: 0.0, next: Next::Decode }
    }

    fn advance(&mut self, delta: f32, at_end: AtEnd) -> Advance {
        match self.next {
            Next::Decode => {}
            Next::Rewind if at_end == AtEnd::Stop => return Advance::Ended,
            Next::Rewind => {
                let Ok(decoder) = RoqDecoder::from_shared(Arc::clone(&self.bytes)) else { return Advance::Ended };
                (self.decoder, self.next) = (decoder, Next::Decode);
            }
            Next::End => return Advance::Ended,
        }
        self.clock += delta;
        let due = ((self.clock * self.frame_rate) as u32).saturating_add(1);
        let mut advance = Advance::Unchanged;
        while self.frames < due {
            let size = self.size();
            let decoded = self.decoder.advance_frame();
            if decoded == Ok(true) && self.sizes.allow(self.size()) {
                self.frames += 1;
                advance = Advance::NewFrame;
                continue;
            }
            if decoded == Ok(true) || self.size() != size {
                return Advance::Ended;
            }
            if decoded == Ok(false) && at_end == AtEnd::Rewind && self.frames > 0 {
                (self.frames, self.clock, self.next) = (0, 0.0, Next::Rewind);
            } else if advance == Advance::NewFrame {
                self.next = Next::End;
            } else {
                advance = Advance::Ended;
            }
            break;
        }
        advance
    }

    fn size(&self) -> [u32; 2] {
        [self.decoder.width(), self.decoder.height()]
    }
}

struct Shown {
    player: Player,
    sound: Option<Entity>,
}

enum Slot {
    Opening(u32, Task<Option<(Opened, Option<Vec<u8>>)>>),
    Shown(u32, Box<Shown>),
    Ended(u32),
}

impl Slot {
    fn plays(&self) -> u32 {
        match self {
            Self::Opening(plays, _) | Self::Shown(plays, _) | Self::Ended(plays) => *plays,
        }
    }

    fn stop(&mut self, commands: &mut Commands) {
        if let Self::Shown(_, shown) = self
            && let Some(sound) = shown.sound.take()
        {
            commands.entity(sound).try_despawn();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Drawn {
    Nothing,
    Before,
    Now,
}

struct ScriptPicture {
    image: Handle<Image>,
    drawn: Drawn,
}

impl ScriptPicture {
    fn draw(&mut self, player: &Player, images: &mut Assets<Image>) {
        let Some(mut image) = images.get_mut(&self.image) else { return };
        let [width, height] = player.size();
        image.texture_descriptor.size = Extent3d { width, height, depth_or_array_layers: 1 };
        let data = image.data.get_or_insert_default();
        data.clear();
        data.extend_from_slice(player.decoder.pixels());
        self.drawn = Drawn::Now;
    }
}

enum SceneState {
    Opening(Task<Option<Opened>>),
    Playing(Box<Player>),
    Failed,
}

struct SceneMovie {
    movie: MovieTexture,
    state: SceneState,
}

impl SceneMovie {
    fn start(root: &Path, movie: MovieTexture) -> Self {
        let state = match movie_file(root, &movie.file) {
            Some(path) => SceneState::Opening(AsyncComputeTaskPool::get().spawn(async move { open(&path) })),
            None => {
                bevy::log::warn!("Movie {} of {} is not a path inside the {MOVIES_FOLDER} folder", movie.file, movie.path);
                SceneState::Failed
            }
        };
        Self { movie, state }
    }

    fn update(&mut self, delta: f32, commands: &mut Commands, images: &mut Assets<Image>, animated: &mut AnimatedImages) {
        let Self { movie, state } = self;
        match state {
            SceneState::Opening(task) if task.is_finished() => {
                *state = match block_on(task).map(|opened| Player::new(opened, Sizes::PowersOfTwo, movie.frame_rate)) {
                    Some(player) if player.sizes.allow(player.size()) => SceneState::Playing(Box::new(player)),
                    Some(_) => {
                        bevy::log::warn!("Movie {} of {}: a movie texture plays only sizes that are powers of two", movie.file, movie.path);
                        SceneState::Failed
                    }
                    None => {
                        bevy::log::warn!("Movie {} of {} not found or not a RoQ file", movie.file, movie.path);
                        SceneState::Failed
                    }
                };
            }
            SceneState::Playing(player) => {
                let advance = player.advance(delta, AtEnd::Rewind);
                if advance == Advance::Ended {
                    bevy::log::warn!("Movie {} of {} is damaged or has no frames", movie.file, movie.path);
                    *state = SceneState::Failed;
                    return;
                }
                let frame = MovieFrame { path: &movie.path, size: player.size(), rgba: player.decoder.pixels(), changed: advance == Advance::NewFrame };
                animated.present_movie(images, commands, frame);
            }
            _ => {}
        }
    }
}

#[derive(Default)]
pub(super) struct Movies {
    playing: FxHashMap<ObjectId, Slot>,
    pictures: FxHashMap<ObjectId, ScriptPicture>,
    painted: FxHashMap<String, (Handle<Image>, [u32; 2])>,
    scenes: Vec<SceneMovie>,
    last: Option<Instant>,
}

impl Movies {
    pub(super) fn stop(&mut self, commands: &mut Commands) {
        for slot in self.playing.values_mut() {
            slot.stop(commands);
        }
        self.playing.clear();
        self.pictures.clear();
        self.painted.clear();
        self.scenes.clear();
        self.last = None;
    }

    pub(super) fn update(
        &mut self,
        root: &Path,
        contexts: &mut EguiContexts,
        play: &mut Play,
        commands: &mut Commands,
        assets: &mut AssetStores,
        painter: &mut p2_render::hud::canvas::CanvasPainter,
    ) {
        let now = Instant::now();
        let delta = self.last.map_or(0.0, |last| now.duration_since(last).as_secs_f32());
        self.last = Some(now);
        let scripted = !self.playing.is_empty() || play.world().is_some_and(|world| !world.movies().is_empty());
        if !scripted && self.pictures.is_empty() && self.scenes.is_empty() && assets.animated.movies().next().is_none() {
            return;
        }
        let movies: Vec<(String, ObjectId, MovieState)> = play.world().map(|world| world.movies().to_vec()).unwrap_or_default();
        let state = |movie: ObjectId| movies.iter().find(|(_, m, _)| *m == movie);
        self.playing.retain(|&movie, slot| {
            let keep = state(movie).is_some_and(|(_, _, s)| s.plays == slot.plays() && (s.playing || matches!(slot, Slot::Ended(_))));
            if !keep {
                slot.stop(commands);
            }
            keep
        });
        for (texture, movie, s) in &movies {
            if !s.playing || self.playing.contains_key(movie) {
                continue;
            }
            bevy::log::info!("Movie {} starting on {texture}, sound {}, looping {}", s.file, s.use_sound, s.looping);
            let (path, use_sound) = (root.join(MOVIES_FOLDER).join(&s.file), s.use_sound);
            let task = AsyncComputeTaskPool::get().spawn(async move {
                let opened = open(&path)?;
                let sound = if use_sound { sound_wav(&opened.bytes) } else { None };
                Some((opened, sound))
            });
            self.pictures.remove(movie);
            self.playing.insert(*movie, Slot::Opening(s.plays, task));
        }
        let mut reports = Vec::new();
        for (&movie, slot) in &mut self.playing {
            let Some((_, _, s)) = state(movie) else { continue };
            match slot {
                Slot::Opening(plays, task) if task.is_finished() => {
                    let plays = *plays;
                    *slot = match block_on(task) {
                        Some((opened, sound)) => {
                            let frame_rate = opened.decoder.frame_rate();
                            let sizes = if s.needs_power_of_two { Sizes::PowersOfTwo } else { Sizes::Any };
                            let player = Player::new(opened, sizes, s.frame_rate);
                            let [width, height] = player.size();
                            let playing = sizes.allow([width, height]);
                            reports.push(crate::play::MovieStatus { movie, plays, width: width as i32, height: height as i32, playing });
                            if playing {
                                bevy::log::info!("Movie {} opened: {width}x{height} at {frame_rate} fps", s.file);
                                let image = assets.images.add(black_image(width, height));
                                self.pictures.insert(movie, ScriptPicture { image, drawn: Drawn::Nothing });
                                let sound = sound.and_then(|wav| start_sound(wav, movie, s, commands, assets));
                                Slot::Shown(plays, Box::new(Shown { player, sound }))
                            } else {
                                bevy::log::warn!("Movie {} is {width}x{height}: a movie texture plays only sizes that are powers of two", s.file);
                                Slot::Ended(plays)
                            }
                        }
                        None => {
                            bevy::log::warn!("Movie {} not found or not a RoQ file", s.file);
                            reports.push(crate::play::MovieStatus { movie, plays, width: 0, height: 0, playing: false });
                            Slot::Ended(plays)
                        }
                    };
                }
                Slot::Shown(plays, shown) if !s.paused => {
                    let at_end = if s.looping { AtEnd::Rewind } else { AtEnd::Stop };
                    let before = shown.player.size();
                    let advance = shown.player.advance(delta, at_end);
                    let size = shown.player.size();
                    if advance == Advance::Ended || size != before {
                        let [width, height] = size.map(|side| side as i32);
                        reports.push(crate::play::MovieStatus { movie, plays: *plays, width, height, playing: advance != Advance::Ended });
                    }
                    if advance == Advance::NewFrame
                        && let Some(picture) = self.pictures.get_mut(&movie)
                    {
                        picture.draw(&shown.player, &mut assets.images);
                    }
                    if advance == Advance::Ended {
                        let plays = *plays;
                        slot.stop(commands);
                        *slot = Slot::Ended(plays);
                    }
                }
                _ => {}
            }
        }
        if let Some(world) = play.world_mut() {
            world.movie_status.extend(reports);
        }
        for path in self.present_scripted(&movies, commands, &mut assets.images, &mut assets.animated) {
            if let Some((image, size)) = self.painted.get(&path) {
                painter.set_image(path, image, size.map(|side| side as f32), contexts);
            }
        }
        self.update_scenes(root, delta, &movies, commands, &mut assets.images, &mut assets.animated);
    }

    /// Returns the paths whose image or size the canvas does not know yet.
    fn present_scripted(
        &mut self,
        scripted: &[(String, ObjectId, MovieState)],
        commands: &mut Commands,
        images: &mut Assets<Image>,
        animated: &mut AnimatedImages,
    ) -> Vec<String> {
        let mut attached = Vec::new();
        self.pictures.retain(|movie, _| scripted.iter().any(|(_, reported, _)| reported == movie));
        for (movie, picture) in &mut self.pictures {
            let Some(image) = images.get_mut_untracked(&picture.image) else { continue };
            let size = image.size().to_array();
            let Some(rgba) = image.data.take() else { continue };
            for (path, _, _) in scripted.iter().filter(|(_, reported, _)| reported == movie) {
                let new = self.painted.get(path).is_none_or(|(image, texels)| *image != picture.image || *texels != size);
                if new {
                    self.painted.insert(path.clone(), (picture.image.clone(), size));
                    attached.push(path.clone());
                }
                if picture.drawn != Drawn::Nothing {
                    animated.present_movie(images, commands, MovieFrame { path, size, rgba: &rgba, changed: new || picture.drawn == Drawn::Now });
                }
            }
            if let Some(image) = images.get_mut_untracked(&picture.image) {
                image.data = Some(rgba);
            }
            if picture.drawn == Drawn::Now {
                picture.drawn = Drawn::Before;
            }
        }
        attached
    }

    fn update_scenes(
        &mut self,
        root: &Path,
        delta: f32,
        scripted: &[(String, ObjectId, MovieState)],
        commands: &mut Commands,
        images: &mut Assets<Image>,
        animated: &mut AnimatedImages,
    ) {
        let automatic = |movie: &&MovieTexture| !scripted.iter().any(|(texture, _, _)| texture.eq_ignore_ascii_case(&movie.path));
        self.scenes.retain(|scene| animated.movies().filter(automatic).any(|movie| movie.path.eq_ignore_ascii_case(&scene.movie.path)));
        for movie in animated.movies().filter(automatic) {
            if !self.scenes.iter().any(|scene| scene.movie.path.eq_ignore_ascii_case(&movie.path)) {
                self.scenes.push(SceneMovie::start(root, movie.clone()));
            }
        }
        for scene in &mut self.scenes {
            scene.update(delta, commands, images, animated);
        }
    }
}

fn black_image(width: u32, height: u32) -> Image {
    let size = Extent3d { width, height, depth_or_array_layers: 1 };
    let black = vec![0; width as usize * height as usize * 4];
    Image::new(size, TextureDimension::D2, black, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default())
}

fn start_sound(wav: Vec<u8>, movie: ObjectId, state: &MovieState, commands: &mut Commands, assets: &mut AssetStores) -> Option<Entity> {
    let source = assets.audio.as_mut()?.add(AudioSource { bytes: wav.into() });
    let settings = if state.looping { PlaybackSettings::LOOP } else { PlaybackSettings::DESPAWN };
    Some(commands.spawn((AudioPlayer::new(source), settings, MovieSound(movie))).id())
}

fn movie_file(root: &Path, name: &str) -> Option<PathBuf> {
    name.split(['/', '\\']).try_fold(root.join(MOVIES_FOLDER), |path, part| {
        // Windows drops trailing dots and spaces, so "..  " would still climb out.
        let safe = !part.contains(':') && !part.trim_end_matches(['.', ' ']).is_empty();
        safe.then(|| path.join(part))
    })
}

fn open(path: &Path) -> Option<Opened> {
    let bytes: Arc<[u8]> = std::fs::read(path).ok()?.into();
    let decoder = RoqDecoder::from_shared(Arc::clone(&bytes)).ok()?;
    Some(Opened { bytes, decoder })
}

fn sound_wav(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = RoqDecoder::new(bytes).ok()?;
    let (mut samples, mut channels) = (Vec::new(), 0u16);
    while let Ok(Some((audio, frame_channels))) = decoder.next_sound() {
        if frame_channels != 0 {
            channels = frame_channels;
        }
        samples.extend_from_slice(&audio);
    }
    if channels == 0 || samples.is_empty() {
        return None;
    }
    let data = u32::try_from(samples.len() * 2).ok()?;
    let mut wav = Vec::with_capacity(44 + samples.len() * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&channels.to_le_bytes());
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * u32::from(channels) * 2).to_le_bytes());
    wav.extend_from_slice(&(channels * 2).to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        wav.extend_from_slice(&sample.to_le_bytes());
    }
    Some(wav)
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/map/movie.rs"]
mod tests;
