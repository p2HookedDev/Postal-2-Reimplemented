use super::*;
use p2_unreal::classes;

impl AudioReads {
    pub(super) fn new(vm: &Vm<Arc<Loader>>) -> Self {
        Self {
            volumes: vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::Volume) && !vm.store.is_deleted(actor)).collect(),
            zone_keys: Vec::new(),
            reverb_choice: sound::ReverbChoice::default(),
            ambient_paths: FxHashMap::default(),
            sound_paths: FxHashSet::default(),
        }
    }

    pub(super) fn update_volumes(&mut self, vm: &Vm<Arc<Loader>>, new: &[ObjectId]) {
        track(&mut self.volumes, new, &[], |actor| vm.store.is_a(actor, Kind::Volume), |actor| vm.store.is_deleted(actor));
    }

    fn zone_sounds(&mut self, vm: &mut Vm<Arc<Loader>>, music: &mut MusicReads, listener: Vector) -> Option<Vec<ZoneSound>> {
        let mut sources: Vec<ObjectId> = vm.zone_at(listener).into_iter().collect();
        sources.extend(self.volumes.iter().copied().filter(|&volume| matches!(vm.store.get(volume, classes::Volume::ZoneSounds), Some(p2_unreal::Value::Array(ref entries)) if !entries.is_empty()) && vm.encompasses(volume, listener)));
        let (sound_volume, music_volume) = (vm.audio().sound_volume, vm.audio().music_volume);
        let mut heard: Vec<(ZoneSound, Option<ObjectId>)> = Vec::new();
        for source in sources {
            let Some(p2_unreal::Value::Array(entries)) = vm.store.get(source, (classes::ZoneInfo::ZoneSounds, classes::Volume::ZoneSounds)) else { continue };
            let pitch = match vm.store.get(source, classes::Actor::SoundPitch) {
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
                let song = song_name.and_then(|name| music.song(vm.loader(), name));
                if sound.is_none() && song.is_none() {
                    continue;
                }
                let volume = if song.is_some() { music_volume } else { entry_volume * sound_volume };
                let float = |n: usize| match fields.get(n) {
                    Some(p2_unreal::Value::Float(value)) => *value,
                    _ => 0.0,
                };
                let name = match (sound, song_name) {
                    (Some(sound), _) => ZoneSoundName::Sound(sound),
                    (None, name) => ZoneSoundName::Song(name.map(|name| name.to_lowercase()).unwrap_or_default()),
                };
                heard.push((ZoneSound { key: (source, index), name, sound: None, song, volume: volume.clamp(0.0, 1.0), pitch, fade_in: float(3), fade_out: float(4) }, sound));
            }
        }
        if heard.iter().map(|(zone_sound, _)| (zone_sound.key, zone_sound.volume.to_bits())).eq(self.zone_keys.iter().copied()) {
            return None;
        }
        self.zone_keys.clear();
        self.zone_keys.extend(heard.iter().map(|(zone_sound, _)| (zone_sound.key, zone_sound.volume.to_bits())));
        Some(heard.into_iter().map(|(zone_sound, sound)| ZoneSound { sound: sound.map(|sound| vm.store.object(sound).path.clone()), ..zone_sound }).collect())
    }

    fn send_sound_files(&mut self, vm: &mut Vm<Arc<Loader>>, frame: &mut AudioFrame, ambient_paths: &[Arc<str>]) {
        let mut named: Vec<String> = Vec::new();
        let paths = frame
            .sounds
            .iter()
            .map(|(played, _)| played.sound.as_str())
            .chain(ambient_paths.iter().map(|path| &**path))
            .chain(frame.zone_sounds.iter().flatten().filter_map(|zone_sound| zone_sound.sound.as_deref()));
        for path in paths {
            if !self.sound_paths.contains(path) {
                self.sound_paths.insert(path.to_owned());
                named.push(path.to_owned());
            }
        }
        for path in named {
            let file = vm.sound_file(&path);
            frame.sound_files.push((path, file));
        }
    }
}

impl MusicReads {
    pub(super) fn song(&mut self, loader: &Loader, song: &str) -> Option<Arc<[u8]>> {
        if song.is_empty() {
            return None;
        }
        self.songs.entry(song.to_owned()).or_insert_with(|| read_song(&self.dir, loader, song)).clone()
    }
}

impl Simulation {
    /// New and ambient sounds are tested in the frame that starts them, so a hidden sound starts muffled.
    fn read_muffling(&mut self, frame: &mut AudioFrame, sounding: &[ObjectId]) {
        let Some(listener) = self.view.as_ref().map(|view| view.location) else { return };
        let started = frame.sounds.iter().filter(|(played, at)| played.attenuate && at.is_some()).filter_map(|(played, _)| played.actor);
        let ambients = frame.ambients.iter().filter(|(_, ambient, _)| !ambient.attached).map(|&(actor, ..)| actor);
        let mut actors: Vec<ObjectId> = sounding.iter().copied().chain(started).chain(ambients).collect();
        actors.sort_unstable();
        actors.dedup();
        let vm = &mut self.vm;
        frame.muffling.extend(actors.into_iter().filter_map(|actor| {
            if vm.store.is_deleted(actor) {
                return None;
            }
            let at = vm.store.location(actor);
            let occlusion = p2_unreal::ESoundOcclusion::of(vm, Some(actor));
            let hidden = !vm.is_audible_at(at, listener, Some(actor), occlusion);
            Some((actor, hidden.then(|| vm.zone_radius_multiplier(listener, at))))
        }));
        let zone = vm.zone_number(listener);
        frame.zone_multipliers.extend((0..=u8::MAX).map(|to| p2_collision::radius_multiplier(vm.zone_hops_between(zone, to))));
    }

    pub(super) fn read_audio(&mut self, frame: &mut AudioFrame, sounding: &[ObjectId]) {
        let (ambient_volume, sound_volume, dilation) = (self.vm.audio().ambient_volume, self.vm.audio().sound_volume, self.vm.time_dilation());
        let mut new_paths: Vec<Arc<str>> = Vec::new();
        let (vm, ambient_paths, view) = (&self.vm, &mut self.audio.ambient_paths, self.view.as_ref());
        let listener = view.map(|view| (view.location, vm.zone_number(view.location)));
        for actor in vm.actors() {
            let Some(ambient) = crate::actors::ambient_actor(vm, actor) else { continue };
            let radius = if ambient.radius > 0.0 { ambient.radius } else { p2_unreal::AUDIO_DEFAULT_RADIUS };
            let beyond = listener.is_some_and(|(listener, listener_zone)| {
                let (distance, reach) = ((ambient.location - listener).size(), radius * AUDIO_MAX_RADIUS_MULTIPLIER);
                distance > reach || distance > reach * p2_collision::radius_multiplier(vm.zone_hops_between(vm.zone_number_of(actor), listener_zone))
            });
            if beyond {
                continue;
            }
            let attached = view.and_then(|view| view.actor).is_some_and(|target| owner_chain_holds(vm, actor, target));
            let path = ambient_paths.entry(ambient.sound).or_insert_with(|| {
                let path: Arc<str> = Arc::from(vm.store.object(ambient.sound).path.as_str());
                new_paths.push(Arc::clone(&path));
                path
            });
            let path = Arc::clone(path);
            let volume = ambient_gain(ambient.volume, ambient_volume, sound_volume);
            frame.ambients.push((actor, crate::actors::AmbientActor { volume, pitch: ambient.pitch * dilation, attached, ..ambient }, path));
        }
        self.read_muffling(frame, sounding);
        frame.zone_sounds = self.view.and_then(|view| self.audio.zone_sounds(&mut self.vm, &mut self.music, view.location));
        frame.zone_reverb = self.view.and_then(|view| self.audio.reverb_choice.choose(&mut self.vm, view.location));
        self.audio.send_sound_files(&mut self.vm, frame, &new_paths);
        frame.channels = self.vm.audio().channels;
        frame.rolloff = self.vm.audio().rolloff;
        frame.stereo = if self.vm.audio().reverse_stereo { sound::Stereo::Reversed } else { sound::Stereo::Normal };
    }
}

const LONGEST_OWNER_CHAIN: usize = 16;

fn owner_chain_holds(vm: &Vm<Arc<Loader>>, actor: ObjectId, target: ObjectId) -> bool {
    std::iter::successors(Some(actor), |&held| vm.store.read_or(held, classes::Actor::Owner, None)).take(LONGEST_OWNER_CHAIN).any(|held| held == target)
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

fn read_song(music_dir: &Path, loader: &Loader, song: &str) -> Option<Arc<[u8]>> {
    match song_path(music_dir, loader, song).map_or_else(|| Err(std::io::ErrorKind::NotFound.into()), std::fs::read) {
        Ok(bytes) => {
            let bytes: Arc<[u8]> = bytes.into();
            let opened = opens(&bytes);
            if !opened {
                bevy::log::warn!("music {song}: the audio decoder cannot open it; not played");
            }
            opened.then_some(bytes)
        }
        Err(_) => {
            bevy::log::warn!("music {song} not found");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_missing_from_the_music_folder_is_found_on_an_ogg_search_path() {
        let root = std::env::temp_dir().join(format!("p2-song-path-{}", std::process::id()));
        let (system, music, extra) = (root.join("System"), root.join("Music"), root.join("ExtraMusic"));
        for dir in [&system, &music, &extra] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(music.join("Here.ogg"), b"").unwrap();
        std::fs::write(extra.join("Away.ogg"), b"").unwrap();
        std::fs::write(extra.join("Package.u"), b"").unwrap();
        let loader = Loader::new(&system, &[r"..\ExtraMusic\*.ogg".to_owned(), r"..\ExtraMusic\*.u".to_owned()]).unwrap();
        assert_eq!(song_path(&music, &loader, "Here"), Some(music.join("Here.ogg")));
        assert_eq!(song_path(&music, &loader, "away.ogg").and_then(|path| path.file_name().map(|name| name.to_ascii_lowercase())), Some("away.ogg".into()));
        assert_eq!(song_path(&music, &loader, "Package"), None);
        assert_eq!(song_path(&music, &loader, "Nowhere"), None);
    }
}
