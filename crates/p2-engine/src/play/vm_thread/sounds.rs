use super::*;
use p2_vm::classes;

impl Simulation {
    fn zone_sounds(&mut self, listener: Vector) -> Option<Vec<ZoneSound>> {
        let vm = &mut self.vm;
        let mut sources: Vec<ObjectId> = vm.zone_at(listener).into_iter().collect();
        sources.extend(self.volumes.iter().copied().filter(|&volume| matches!(vm.store.get(volume, classes::Volume::ZoneSounds), Some(p2_vm::Value::Array(ref entries)) if !entries.is_empty()) && vm.encompasses(volume, listener)));
        let (sound_volume, music_volume) = (vm.audio().sound_volume, vm.audio().music_volume);
        let mut heard: Vec<(ZoneSound, Option<ObjectId>)> = Vec::new();
        for source in sources {
            let Some(p2_vm::Value::Array(entries)) = vm.store.get(source, (classes::ZoneInfo::ZoneSounds, classes::Volume::ZoneSounds)) else { continue };
            let pitch = match vm.store.get(source, classes::Actor::SoundPitch) {
                Some(p2_vm::Value::Byte(pitch)) => pitch_factor(f32::from(pitch) / 64.0),
                _ => 1.0,
            };
            for (index, entry) in entries.iter().enumerate() {
                let p2_vm::Value::Struct(fields) = entry else { continue };
                let sound = match fields.first() {
                    Some(p2_vm::Value::Object(Some(sound))) => Some(*sound),
                    _ => None,
                };
                let song_name = match fields.get(1) {
                    Some(p2_vm::Value::Str(song)) if sound.is_none() && !song.is_empty() => Some(song),
                    _ => None,
                };
                let entry_volume = match fields.get(2) {
                    Some(p2_vm::Value::Float(volume)) => *volume,
                    _ => 0.0,
                };
                let song = song_name.and_then(|name| song_bytes(&mut self.songs, &self.music_dir, vm.loader(), name));
                if sound.is_none() && song.is_none() {
                    continue;
                }
                let volume = if song.is_some() { music_volume } else { entry_volume * sound_volume };
                let float = |n: usize| match fields.get(n) {
                    Some(p2_vm::Value::Float(value)) => *value,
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
        let vm = &self.vm;
        Some(heard.into_iter().map(|(zone_sound, sound)| ZoneSound { sound: sound.map(|sound| vm.store.object(sound).path.clone()), ..zone_sound }).collect())
    }

    fn send_sound_files(&mut self, frame: &mut VmFrame, ambient_paths: &[Arc<str>]) {
        let mut named: Vec<String> = Vec::new();
        let paths = frame.kept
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
            let file = self.vm.sound_file(&path);
            frame.sound_files.push((path, file));
        }
    }

    pub(super) fn read_audio(&mut self, frame: &mut VmFrame, sounding: &[ObjectId]) {
        if let Some(listener) = self.view.as_ref().map(|view| view.location) {
            let vm = &mut self.vm;
            frame.mover_muffled.extend(sounding.iter().copied().filter(|&actor| !vm.store.is_deleted(actor) && vm.mover_between(vm.store.location(actor), listener, actor)));
            frame.mover_muffled.sort_unstable();
        }
        let (ambient_volume, sound_volume, dilation) = (self.vm.audio().ambient_volume, self.vm.audio().sound_volume, self.vm.time_dilation());
        let mut new_paths: Vec<Arc<str>> = Vec::new();
        let (vm, ambient_paths, actor_zones, view) = (&self.vm, &mut self.ambient_paths, &mut self.actor_zones, self.view.as_ref());
        let listener = view.map(|view| (view.location, vm.zone_number(view.location)));
        for actor in vm.actors() {
            let Some(ambient) = crate::actors::ambient_actor(vm, actor) else { continue };
            let radius = if ambient.radius > 0.0 { ambient.radius } else { p2_vm::AUDIO_DEFAULT_RADIUS };
            let beyond = listener.is_some_and(|(listener, listener_zone)| {
                let (distance, reach) = ((ambient.location - listener).size(), radius * AUDIO_MAX_RADIUS_MULTIPLIER);
                distance > reach || distance > reach * p2_collision::radius_multiplier(vm.zone_hops_between(actor_zones.zone(actor, ambient.location, |at| vm.zone_number(at)), listener_zone))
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
        frame.zone_sounds = self.view.and_then(|view| self.zone_sounds(view.location));
        frame.zone_reverb = self.view.and_then(|view| self.reverb_choice.choose(&mut self.vm, view.location));
        self.send_sound_files(frame, &new_paths);
        frame.audio_channels = self.vm.audio().channels;
        frame.rolloff = self.vm.audio().rolloff;
        frame.stereo = if self.vm.audio().reverse_stereo { sound::Stereo::Reversed } else { sound::Stereo::Normal };
    }
}

const LONGEST_OWNER_CHAIN: usize = 16;

fn owner_chain_holds(vm: &Vm<Arc<Loader>>, actor: ObjectId, target: ObjectId) -> bool {
    std::iter::successors(Some(actor), |&held| vm.store.read_or(held, classes::Actor::Owner, None)).take(LONGEST_OWNER_CHAIN).any(|held| held == target)
}

/// A song's file, read and probed once a map for zone songs and `PlayMusic` alike.
pub(super) fn song_bytes(songs: &mut FxHashMap<String, Option<Arc<[u8]>>>, music_dir: &Path, loader: &Loader, song: &str) -> Option<Arc<[u8]>> {
    if song.is_empty() {
        return None;
    }
    songs.entry(song.to_owned()).or_insert_with(|| read_song(music_dir, loader, song)).clone()
}

const SONG_EXTENSION: &str = "ogg";

/// As retail: the music folder first, then the folders of the ini's search paths for `.ogg` files.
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
        let (system, music, extra) = (root.join("System"), root.join("Music"), root.join("ModMusic"));
        for dir in [&system, &music, &extra] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(music.join("Here.ogg"), b"").unwrap();
        std::fs::write(extra.join("Away.ogg"), b"").unwrap();
        std::fs::write(extra.join("Package.u"), b"").unwrap();
        let loader = Loader::new(&system, &[r"..\ModMusic\*.ogg".to_owned(), r"..\ModMusic\*.u".to_owned()]).unwrap();
        assert_eq!(song_path(&music, &loader, "Here"), Some(music.join("Here.ogg")));
        assert_eq!(song_path(&music, &loader, "away.ogg").and_then(|path| path.file_name().map(|name| name.to_ascii_lowercase())), Some("away.ogg".into()));
        assert_eq!(song_path(&music, &loader, "Package"), None);
        assert_eq!(song_path(&music, &loader, "Nowhere"), None);
    }
}
