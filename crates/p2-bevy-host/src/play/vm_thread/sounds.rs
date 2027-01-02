use super::*;
use p2_unreal::classes;
use crate::actors::AmbientActor;

impl AudioReads {
    pub(super) fn new(vm: &Vm<Arc<Loader>>) -> Self {
        Self {
            nearby: Vec::new(),
            trace_actors: Vec::new(),
            before_mix: Vec::new(),
            volumes: vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::Volume) && !vm.store.is_deleted(actor)).collect(),
            zone_keys: None,
            reverb_choice: sound::ReverbChoice::default(),
            deferred_song: None,
            ambient_paths: FxHashMap::default(),
            sound_paths: FxHashSet::default(),
        }
    }

    pub(super) fn update_volumes(&mut self, vm: &Vm<Arc<Loader>>, new: &[ObjectId]) {
        track(&mut self.volumes, new, &[], |actor| vm.store.is_a(actor, Kind::Volume), |actor| vm.store.is_deleted(actor));
    }

    fn zone_sounds(&mut self, vm: &mut Vm<Arc<Loader>>, zone: Option<ObjectId>, target: Vector) -> Option<Vec<ZoneSound>> {
        let mut sources: Vec<ObjectId> = zone.into_iter().collect();
        sources.extend(self.volumes.iter().copied().filter(|&volume| matches!(vm.store.get(volume, classes::Volume::ZoneSounds), Some(p2_unreal::Value::Array(ref entries)) if !entries.is_empty()) && vm.encompasses(volume, target)));
        let mut heard = Vec::new();
        for source in sources {
            // Even a muted ambient sound takes the place of the zone sounds.
            if vm.store.read_or(source, classes::Actor::AmbientSound, None).is_some() {
                continue;
            }
            let Some(p2_unreal::Value::Array(entries)) = vm.store.get(source, (classes::ZoneInfo::ZoneSounds, classes::Volume::ZoneSounds)) else { continue };
            let sound_pitch = match vm.store.get(source, classes::Actor::SoundPitch) {
                Some(p2_unreal::Value::Byte(pitch)) => pitch_factor(f32::from(pitch) / 64.0),
                _ => 1.0,
            };
            for (index, entry) in entries.iter().enumerate() {
                let p2_unreal::Value::Struct(fields) = entry else { continue };
                let sound = match fields.first() {
                    Some(p2_unreal::Value::Object(Some(sound))) => Some(*sound),
                    _ => None,
                };
                let song_name = match fields.get(1) {
                    Some(p2_unreal::Value::Str(song)) if sound.is_none() && !song.is_empty() => Some(song),
                    _ => None,
                };
                let entry_volume = match fields.get(2) {
                    Some(p2_unreal::Value::Float(volume)) => *volume,
                    _ => 0.0,
                };
                let song = song_name.and_then(|name| vm.open_song(name));
                if sound.is_none() && song_name.is_none() {
                    continue;
                }
                let (volume, pitch) = if song_name.is_some() {
                    (vm.audio().music_gain(entry_volume), 1.0)
                } else {
                    (entry_volume * vm.audio().sound_volume, sound_pitch)
                };
                let float = |n: usize| match fields.get(n) {
                    Some(p2_unreal::Value::Float(value)) => *value,
                    _ => 0.0,
                };
                let name = match (sound, song_name) {
                    (Some(sound), _) => ZoneSoundName::Sound(sound),
                    (None, name) => ZoneSoundName::Song(name.map(|name| name.to_lowercase()).unwrap_or_default()),
                };
                heard.push((ZoneSound { key: (source, index), name, sound: None, song, entry_volume, volume: volume.clamp(0.0, 1.0), pitch, fade_in: float(3), fade_out: float(4) }, sound));
            }
        }
        if let Some(keys) = &self.zone_keys
            && heard.iter().map(|(entry, _)| (entry.key, &entry.name, entry.entry_volume.to_bits())).eq(keys.iter().map(|(key, name, raw)| (*key, name, *raw)))
        {
            return None;
        }
        let keys = self.zone_keys.get_or_insert_default();
        keys.clear();
        keys.extend(heard.iter().map(|(entry, _)| (entry.key, entry.name.clone(), entry.entry_volume.to_bits())));
        Some(heard.into_iter().map(|(zone_sound, sound)| ZoneSound { sound: sound.map(|sound| vm.store.object(sound).path.clone()), ..zone_sound }).collect())
    }

    fn send_sound_files(&mut self, vm: &mut Vm<Arc<Loader>>, frame: &mut VmFrame, ambient_paths: &[Arc<str>]) {
        let mut named: Vec<String> = Vec::new();
        let effects = frame.audio.commands.iter().filter_map(|command| match command {
            AudioCommand::Sound(played, _) => Some(played.sound.as_str()),
            AudioCommand::Music(..) => None,
        });
        let paths = effects
            .chain(ambient_paths.iter().map(|path| &**path))
            .chain(frame.audio.zone_sounds.iter().flatten().filter_map(|zone_sound| zone_sound.sound.as_deref()))
            .chain(frame.collision_clips());
        for path in paths {
            if !self.sound_paths.contains(path) {
                self.sound_paths.insert(path.to_owned());
                named.push(path.to_owned());
            }
        }
        for path in named {
            let file = vm.sound_file(&path);
            frame.audio.sound_files.push((path, file));
        }
    }
}

impl VmFrame {
    fn collision_clips(&self) -> impl Iterator<Item = &str> {
        let spawned = self.kept.spawned.iter().filter_map(|actor| actor.emitter.as_ref())
            .flat_map(|group| group.emitters.iter().map(|(props, _)| props));
        let changed = self.particles.emitter_changes.iter().flat_map(|batch| batch.children.iter().map(|child| &child.props));
        let reset = self.particles.commands.iter().filter_map(|command| match command {
            ParticleCommand::Reset { properties, .. } => Some(properties),
            _ => None,
        });
        spawned.chain(changed).chain(reset)
            .filter(|props| props.collision_sound != p2_particles::CollisionSound::None)
            .flat_map(|props| props.sounds.iter().filter_map(|slot| slot.sound.as_deref()))
    }
}

pub(crate) fn song_reader(dir: Option<PathBuf>) -> Box<p2_unreal::SongReader> {
    let mut songs = FxHashMap::<String, Option<p2_unreal::SongData>>::default();
    Box::new(move |loader, song| {
        let dir = dir.as_deref()?;
        if song.is_empty() {
            return None;
        }
        if let Some(cached) = songs.get(song) {
            return cached.clone();
        }
        let result = read_song(dir, loader, song);
        songs.insert(song.to_owned(), result.clone());
        result
    })
}

impl Simulation {
    fn read_muffling(&mut self, frame: &mut AudioFrame, sounding: &[ObjectId]) {
        let started = frame.commands.iter().filter_map(|command| match command {
            AudioCommand::Sound(played, Some(_)) if played.attenuate || played.slot == sound::SLOT_AMBIENT => played.actor,
            AudioCommand::Music(MusicCommand::Play { actor, .. }, Some(_), Some(_)) => *actor,
            _ => None,
        });
        let ambients = self.audio.nearby.iter().filter(|(_, ambient)| !ambient.attached).map(|&(actor, _)| actor);
        let actors = &mut self.audio.trace_actors;
        actors.clear();
        // The worker can start the next step before the mixer reports these new voices.
        actors.append(&mut self.audio.before_mix);
        self.audio.before_mix.extend(started);
        actors.extend(sounding.iter().chain(&self.audio.before_mix).copied().chain(ambients));
        actors.sort_unstable();
        actors.dedup();
        let Some(listener) = self.view.as_ref().map(|view| view.location) else { return };
        let vm = &mut self.vm;
        // Playback reads from the source to the listener. Controller hearing reads the reverse direction.
        let listener_zone = vm.zone_number(listener);
        frame.zone_multipliers.extend((0..=u8::MAX).map(|from| p2_collision::radius_multiplier(vm.zone_hops_between(from, listener_zone))));
        frame.muffling.extend(actors.iter().filter_map(|&actor| {
            if vm.store.is_deleted(actor) {
                return None;
            }
            let at = vm.store.location(actor);
            let occlusion = p2_unreal::ESoundOcclusion::of(vm, Some(actor));
            let hidden = !vm.is_audible_at(at, listener, Some(actor), occlusion);
            Some((actor, hidden.then(|| frame.zone_multipliers[usize::from(vm.zone_number(at))])))
        }));
    }

    pub(super) fn read_audio(&mut self, out: &mut VmFrame, sounding: &[ObjectId]) {
        let frame = &mut out.audio;
        let (ambient_volume, sound_volume, dilation) = (self.vm.audio().ambient_volume, self.vm.audio().sound_volume, self.vm.time_dilation());
        let mut new_paths: Vec<Arc<str>> = Vec::new();
        let target = self.view.and_then(|view| self.vm.audio_target(view));
        let (vm, view) = (&self.vm, self.view);
        frame.target_location = target.map(|actor| vm.store.location(actor));
        let within = |ambient: &AmbientActor, radius: f32| view.is_none_or(|view| {
            let reach = radius * AUDIO_MAX_RADIUS_MULTIPLIER;
            (ambient.location - view.location).size_squared() <= reach * reach
        });
        self.audio.nearby.extend(vm.actors().filter_map(|actor| {
            let ambient = crate::actors::ambient_actor(vm, actor)?;
            let in_range = within(&ambient, ambient.radius);
            // An attached loop with a zero radius still starts within the default reach.
            if !in_range && (ambient.radius != 0.0 || !within(&ambient, p2_unreal::sound_radius(ambient.radius))) {
                return None;
            }
            let attached = target.is_some_and(|target| vm.is_owned_by(actor, target));
            (attached || (in_range && !vm.store.is_a(actor, Kind::ZoneInfo))).then_some((actor, AmbientActor { attached, ..ambient }))
        }));
        self.read_muffling(frame, sounding);
        let (vm, ambient_paths) = (&self.vm, &mut self.audio.ambient_paths);
        for (actor, ambient) in self.audio.nearby.drain(..) {
            if !ambient.attached
                && let Ok(index) = frame.muffling.binary_search_by_key(&actor, |&(id, _)| id)
                && let Some(zone_multiplier) = frame.muffling[index].1
                && !within(&ambient, ambient.radius * zone_multiplier)
            {
                continue;
            }
            let path = ambient_paths.entry(ambient.sound).or_insert_with(|| {
                let path: Arc<str> = Arc::from(vm.store.object(ambient.sound).path.as_str());
                new_paths.push(Arc::clone(&path));
                path
            });
            let path = Arc::clone(path);
            let volume = ambient_gain(ambient.volume, ambient_volume, sound_volume);
            // `clamp` keeps NaN, which would outrank every channel. `max` makes it silent.
            let priority_volume = (ambient.candidate_volume * sound_volume).clamp(0.0, f32::MAX).max(0.0);
            frame.ambients.push((actor, AmbientActor { volume, priority_volume, pitch: ambient.pitch * dilation, ..ambient }, path));
        }
        frame.zone_sounds = view.and_then(|view| {
            let at = frame.target_location.unwrap_or(view.location);
            let zone = target.and_then(|actor| self.vm.region_zone(actor)).or_else(|| self.vm.zone_at(at));
            self.audio.zone_sounds(&mut self.vm, zone, at)
        });
        for ((owner, _), name, _) in self.audio.zone_keys.iter().flatten() {
            if matches!(name, ZoneSoundName::Sound(_)) && !self.audio.trace_actors.contains(owner) {
                self.audio.trace_actors.push(*owner);
            }
        }
        if frame.sound_stop == Some(p2_unreal::SoundStop::All) {
            self.audio.reverb_choice = sound::ReverbChoice::default();
        }
        frame.zone_reverb = self.view.and_then(|view| self.audio.reverb_choice.choose(&mut self.vm, view.location));
        frame.sound_volume = sound_volume;
        frame.scene_running = self.vm.running_scene().is_some();
        frame.channels = self.vm.audio().channels;
        frame.rolloff = self.vm.audio().rolloff;
        frame.stereo = if self.vm.audio().reverse_stereo { sound::Stereo::Reversed } else { sound::Stereo::Normal };
        frame.disable_pitch = self.vm.audio().disable_pitch;
        self.audio.send_sound_files(&mut self.vm, out, &new_paths);
    }
}

const SONG_EXTENSION: &str = "ogg";

fn song_path(music_dir: &Path, loader: &Loader, song: &str) -> Option<PathBuf> {
    let file = if Path::new(song).extension().is_some() { song.to_owned() } else { format!("{song}.{SONG_EXTENSION}") };
    let in_music = Some(music_dir.join(&file)).filter(|path| path.is_file());
    in_music.or_else(|| {
        let found = loader.find(Path::new(&file).file_stem()?.to_str()?)?;
        found.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(SONG_EXTENSION)).then(|| found.to_path_buf())
    })
}

fn read_song(music_dir: &Path, loader: &Loader, song: &str) -> Option<p2_unreal::SongData> {
    match song_path(music_dir, loader, song).map_or_else(|| Err(std::io::ErrorKind::NotFound.into()), std::fs::read) {
        Ok(bytes) => {
            let bytes: Arc<[u8]> = bytes.into();
            let Some(channels) = channel_count(&bytes) else {
                bevy::log::warn!("music {song}: the audio decoder cannot open it; not played");
                return None;
            };
            Some(p2_unreal::SongData { bytes, channels })
        }
        Err(_) => {
            bevy::log::warn!("music {song} not found");
            None
        }
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/vm_thread/sounds.rs"]
mod tests;
