use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

pub use p2_handoff::WindowRequest;
use p2_package::{Ini, PackageId};
pub use p2_package::ini_truthy;
pub(crate) use p2_package::atoi;
use rustc_hash::{FxHashMap, FxHashSet};
use p2_script::flags::{CPF_CONFIG, CPF_EDIT, CPF_GLOBAL_CONFIG, CPF_NATIVE, CPF_TRANSIENT};
use p2_script::{FieldLayout, ObjectClass, StructLayout, Type};

use crate::client::EngineClass;
use crate::input::{INPUT_CLASS, INPUT_SECTION};
use crate::memory::Mem;
use crate::object::Stamp;
use crate::objects::TargetFailure;
use crate::{ClassId, Error, HostCommand, Kind, LoaderRef, NameId, ObjectId, Value, Vm, classes};

pub(crate) const USER: &str = "User";
pub(crate) const SYSTEM: &str = "System";
const SYSTEM_INI: &str = "System.ini";
const USER_INI: &str = "User.ini";
const SAVED_GAME_INFO_INI: &str = "SavedGameInfo.ini";
const MODERN_PREFIX: &str = "Modern";
pub(crate) const DEF_USER_INI: &str = "DefUser.ini";
const INI_EXTENSION: &str = ".ini";
const EXTENSION_DOT: usize = 4;
pub const VIEWPORT_MANAGER: &str = "ini:Engine.Engine.ViewportManager";
const SCREEN_FLASHES: &str = "ScreenFlashes";
pub const RENDER_DEVICE: &str = "ini:Engine.Engine.RenderDevice";
pub const LEVEL_LOADING_DATA: &str = "LevelLoadingData";
pub(crate) const ENGINE_SECTION: &str = "Engine.Engine";
const DEFAULT_INIS: [(&str, &str); 2] = [(SYSTEM, p2_package::DEFAULT_INI), (USER, DEF_USER_INI)];
const UNRECOGNIZED_CLASS: &str = "Unrecognized class ";
const UNRECOGNIZED_PROPERTY: &str = "Unrecognized property ";
pub(crate) const NONE_TEXT: &str = p2_package::NAME_NONE;
const UNEXPORTED_MEMBER: &str = "Class";
const INI_PREFIX: &str = "ini:";
const USER_PREFIX: &str = "usr:";
const PRIMITIVE: &str = "Primitive";
const KVEHICLE: &str = "KVehicle";
const INVALID_ENUM: &str = "(INVALID)";
const CONFIG_VALUE_MAX: usize = 1023;
const TOKEN_MAX: usize = 1024;
const STRING_TOKEN_MAX: usize = 4096;
const MEMBER_NAME_MAX: usize = 63;
pub(crate) const CPF_LOCALIZED: u32 = 0x8000;

#[derive(Clone, Copy)]
pub(crate) enum ObjectPath<'a> {
    Literal(&'a str),
    Setting(ConfigFile, &'a str),
}

impl<'a> ObjectPath<'a> {
    pub(crate) fn parse(name: &'a str) -> Self {
        match name.get(..INI_PREFIX.len()) {
            Some(prefix) if prefix.eq_ignore_ascii_case(INI_PREFIX) => Self::Setting(ConfigFile::System, &name[INI_PREFIX.len()..]),
            Some(prefix) if prefix.eq_ignore_ascii_case(USER_PREFIX) => Self::Setting(ConfigFile::User, &name[USER_PREFIX.len()..]),
            _ => Self::Literal(name),
        }
    }

    fn read<'b>(&'b self, configs: &'b Configs) -> Option<&'b str> {
        match *self {
            Self::Literal(path) => Some(path),
            Self::Setting(file, reference) => {
                let (section, key) = reference.rsplit_once('.')?;
                configs.ini(file)?.get(section, key)
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ObjectFilter<'a> {
    Named(&'a str),
    Class(Option<ObjectId>),
}

impl ObjectFilter<'_> {
    fn name<'a>(&'a self, store: &'a crate::ObjectStore) -> &'a str {
        match *self {
            Self::Named(name) => name,
            Self::Class(Some(class)) => store.name(store.object(class).name),
            Self::Class(None) => "",
        }
    }

    fn matches(self, vm: &Vm<impl LoaderRef>, object: ObjectId) -> bool {
        let class = self.name(&vm.store);
        class.is_empty() || vm.store.name(vm.store.object(object).class_name).eq_ignore_ascii_case(class) || vm.store.is_a(object, class) || vm.stub_is_a(object, class)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum ConfigSection<'a> {
    Class { path: &'a str, super_class: Option<ClassId> },
    Object(&'a str),
}

#[derive(Clone, Copy)]
pub(crate) enum ConfigOf {
    Defaults(ClassId),
    Object(ObjectId),
}

enum ConsoleTarget {
    Property(ClassId, usize),
    Ini(ConfigFile, String),
    Unrecognized(String),
}

#[derive(Clone, Default)]
pub struct ConfigFiles {
    pub user_ini: Option<String>,
    pub saved_game_ini: Option<String>,
    /// Where the copy of each ini the game writes is kept; the install's own file is never written.
    pub copies_dir: Option<PathBuf>,
    pub machine: Ini,
    pub legacy: Ini,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFile {
    System,
    User,
}

impl ConfigFile {
    fn config_name(self) -> &'static str {
        match self {
            Self::System => SYSTEM,
            Self::User => USER,
        }
    }
}

pub struct ChangedConfig {
    pub file: Option<ConfigFile>,
    pub copy: Option<PathBuf>,
    pub text: Ini,
    pub written: Ini,
}

#[derive(Default)]
struct ConfigText {
    name: String,
    ini: Ini,
    from_copy: bool,
    saved: bool,
    written: Vec<(String, String)>,
}

impl ConfigText {
    fn mark_written(&mut self, section: &str, key: &str) {
        self.saved = true;
        if !self.written.iter().any(|(s, k)| s.eq_ignore_ascii_case(section) && k.eq_ignore_ascii_case(key)) {
            self.written.push((section.to_owned(), key.to_owned()));
        }
    }
}

#[derive(Default)]
pub(crate) struct Configs {
    files: BTreeMap<String, ConfigText>,
    paths: ConfigFiles,
    system_ini: Option<String>,
    own_keys: OnceLock<[String; 2]>,
    pub(crate) language: String,
    audio: AudioSettings,
    no_screen_flashes: bool,
    enums: FxHashMap<String, Arc<[String]>>,
    propagated: FxHashMap<ClassId, FxHashSet<PackageId>>,
}

impl Configs {
    pub(crate) fn screen_flashes(&self) -> bool {
        !self.no_screen_flashes
    }

    fn file_name(&self, config: &str) -> String {
        let chars: Vec<char> = config.chars().collect();
        let dotted = chars.len() > EXTENSION_DOT && [EXTENSION_DOT, EXTENSION_DOT + 1].iter().any(|back| chars.get(chars.len() - back) == Some(&'.'));
        let name = if dotted { config.to_owned() } else { format!("{config}{INI_EXTENSION}") };
        let saved_games = self.paths.saved_game_ini.as_deref().unwrap_or(SAVED_GAME_INFO_INI);
        let aliases = [(USER_INI, self.own_name(ConfigFile::User)), (SYSTEM_INI, self.own_name(ConfigFile::System)), (SAVED_GAME_INFO_INI, saved_games)];
        aliases.into_iter().find(|(alias, _)| name.eq_ignore_ascii_case(alias)).map_or(name, |(_, file)| file.to_owned())
    }

    fn own_name(&self, file: ConfigFile) -> &str {
        match file {
            ConfigFile::System => self.system_ini.as_deref().unwrap_or(SYSTEM_INI),
            ConfigFile::User => self.paths.user_ini.as_deref().unwrap_or(USER_INI),
        }
    }

    fn own_file(&self, name: &str) -> Option<ConfigFile> {
        [ConfigFile::System, ConfigFile::User].into_iter().find(|&file| name.eq_ignore_ascii_case(self.own_name(file)))
    }

    fn ini(&self, file: ConfigFile) -> Option<&Ini> {
        let keys = self.own_keys.get_or_init(|| [ConfigFile::System, ConfigFile::User].map(|f| self.own_name(f).to_ascii_lowercase()));
        self.files.get(&keys[file as usize]).map(|text| &text.ini)
    }
}

pub struct AudioSettings {
    pub music_volume: f32,
    pub sound_volume: f32,
    pub ambient_volume: f32,
    pub channels: usize,
    pub reverse_stereo: bool,
    pub disable_pitch: bool,
    pub rolloff: f32,
}

impl AudioSettings {
    pub fn music_gain(&self, override_volume: f32) -> f32 {
        if override_volume > 0.0 { override_volume } else { self.music_volume }
    }
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self { music_volume: 1.0, sound_volume: 1.0, ambient_volume: 1.0, channels: 32, reverse_stereo: false, disable_pitch: false, rolloff: 1.0 }
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn set_config_files(&mut self, files: ConfigFiles) {
        self.host.configs.system_ini = self.loader.system_ini().file_name().map(|name| name.to_string_lossy().into_owned());
        self.host.configs.paths = files;
        self.host.configs.own_keys.take();
        self.host.configs.files.clear();
        for config in [USER, SYSTEM] {
            self.config_file(config);
        }
        self.read_language();
        self.rebind_keys();
        self.refresh_cached_settings();
    }

    pub fn config_files(&self) -> &ConfigFiles {
        &self.host.configs.paths
    }

    pub fn add_config(&mut self, name: &str, ini: Ini) {
        let name = self.host.configs.file_name(name);
        let own = self.host.configs.own_file(&name);
        self.host.configs.files.insert(name.to_ascii_lowercase(), ConfigText { name, ini, ..ConfigText::default() });
        match own {
            Some(ConfigFile::System) => self.read_language(),
            Some(ConfigFile::User) => self.rebind_keys(),
            None => {}
        }
        self.refresh_cached_settings();
    }

    fn config_file(&mut self, config: &str) -> &mut ConfigText {
        let name = self.host.configs.file_name(config);
        let key = name.to_ascii_lowercase();
        let text = (!self.host.configs.files.contains_key(&key)).then(|| self.config_text(name));
        self.host.configs.files.entry(key).or_insert_with(|| text.unwrap_or_default())
    }

    fn config_text(&self, name: String) -> ConfigText {
        let configs = &self.host.configs;
        let dir = self.loader.system_dir();
        let own = configs.own_file(&name);
        let copy = configs.paths.copies_dir.as_ref().and_then(|copies| p2_package::mirrored_path(dir, copies, &name)).filter(|copy| copy.is_file());
        let from_copy = copy.is_some();
        let source = copy.unwrap_or_else(|| match (dir.join(&name), own) {
            (install, Some(ConfigFile::System)) => p2_package::system_ini_source(dir, &install),
            (install, Some(ConfigFile::User)) if !install.is_file() => dir.join(DEF_USER_INI),
            (install, _) => install,
        });
        let mut ini = Ini::read(source).unwrap_or_default();
        if !from_copy {
            ini.overlay_keys(&configs.paths.legacy, |_, held| held);
        }
        if own == Some(ConfigFile::System) {
            ini.overlay_keys(&configs.paths.machine, |_, _| true);
        }
        ConfigText { name, ini, from_copy, ..ConfigText::default() }
    }

    fn lay_legacy_sections(&mut self, file_key: &str, sections: &[(usize, String)]) {
        let Configs { files, paths, .. } = &mut self.host.configs;
        let Some(text) = files.get_mut(file_key).filter(|text| !text.from_copy) else { return };
        for (_, section) in sections {
            if text.ini.has_section(section) || !paths.legacy.has_section(section) {
                continue;
            }
            text.ini.overlay_keys(&paths.legacy, |name, _| name.eq_ignore_ascii_case(section));
            if text.saved {
                for (key, _) in paths.legacy.section(section) {
                    text.mark_written(section, key);
                }
            }
        }
    }

    pub fn migrate_legacy_settings(&mut self) {
        let legacy = self.host.configs.paths.legacy.clone();
        let inis = self.install_inis();
        for section in legacy.section_names() {
            let held = inis.iter().find(|name| self.config_file(name).ini.has_section(section)).cloned();
            let class = || section.split_once('.').and_then(|(package, name)| self.class_config_name(package, name));
            let file = held.or_else(class).unwrap_or_else(|| SYSTEM.to_owned());
            if self.config_file(&file).from_copy {
                continue;
            }
            let mut keys: Vec<&str> = Vec::new();
            for (key, _) in legacy.section(section) {
                if !keys.iter().any(|seen| seen.eq_ignore_ascii_case(key)) {
                    keys.push(key);
                }
            }
            for key in keys {
                let values: Vec<String> = legacy.get_all(section, key).map(str::to_owned).collect();
                self.write_config(&file, section, key, &values);
            }
        }
        self.host.configs.paths.legacy = Ini::default();
        self.rebind_keys();
        self.refresh_cached_settings();
    }

    fn install_inis(&self) -> Vec<String> {
        let configs = &self.host.configs;
        let own = [ConfigFile::System, ConfigFile::User].map(|file| configs.own_name(file).to_owned());
        let skip: Vec<&str> = DEFAULT_INIS.iter().map(|(_, file)| *file).chain(own.iter().map(String::as_str)).collect();
        let entries = std::fs::read_dir(self.loader.system_dir()).into_iter().flatten().filter_map(|entry| entry.ok()?.file_name().into_string().ok());
        let mut found: Vec<String> = entries
            .filter(|name| name.len() > INI_EXTENSION.len() && name.get(name.len() - INI_EXTENSION.len()..).is_some_and(|end| end.eq_ignore_ascii_case(INI_EXTENSION)))
            .filter(|name| !skip.iter().any(|skip| name.eq_ignore_ascii_case(skip)))
            .collect();
        found.sort_by_key(|name| name.to_ascii_lowercase());
        own.into_iter().chain(found).collect()
    }

    fn write_config(&mut self, config: &str, section: &str, key: &str, values: &[String]) {
        let file = self.config_file(config);
        file.ini.set_all(section, key, values);
        file.mark_written(section, key);
    }

    fn rebind_keys(&mut self) {
        let sections = self.input_sections();
        let layers: Vec<&Ini> = self.host.configs.ini(ConfigFile::User).into_iter().collect();
        self.host.input.bind(&layers, &sections);
    }

    fn input_sections(&mut self) -> Vec<String> {
        let mut sections = vec![INPUT_SECTION.to_owned()];
        if let Ok(class) = self.engine_class(EngineClass::Input) {
            let levels: Vec<String> = self.store.ancestors(class).map(|level| self.full_class_name(level)).collect();
            sections.extend(levels.into_iter().rev().filter(|name| !name.eq_ignore_ascii_case(INPUT_SECTION)));
        }
        sections
    }

    fn refresh_cached_settings(&mut self) {
        let value = |key: &str| self.config_value(ConfigFile::System, "ALAudio.ALAudioSubsystem", key);
        let volume = |key: &str| value(key).and_then(|v| v.trim().parse().ok()).unwrap_or(1.0);
        let audio = AudioSettings {
            music_volume: volume("MusicVolume"),
            sound_volume: volume("SoundVolume"),
            ambient_volume: volume("AmbientVolume"),
            channels: value("Channels").and_then(|v| v.trim().parse().ok()).unwrap_or(32),
            reverse_stereo: value("ReverseStereo").is_some_and(|v| ini_truthy(v.trim())),
            disable_pitch: value("DisablePitch").is_some_and(|v| ini_truthy(v.trim())),
            rolloff: Some(volume("Rolloff")).filter(|rolloff| *rolloff > 0.0).unwrap_or(1.0),
        };
        self.host.configs.audio = audio;
        let flashes = self.config_value(ConfigFile::System, &self.command_class_path(VIEWPORT_MANAGER), SCREEN_FLASHES);
        self.host.configs.no_screen_flashes = !flashes.is_some_and(|value| ini_truthy(value.trim()));
    }

    fn refresh_live_settings(&mut self) {
        let old = self.audio().music_volume;
        self.refresh_cached_settings();
        let volume = self.audio().music_volume;
        if old != volume {
            self.host.commands.push(HostCommand::Music(crate::MusicCommand::SetVolume { volume: volume.clamp(0.0, 1.0) }));
        }
    }

    pub fn take_changed_configs(&mut self) -> Vec<ChangedConfig> {
        let system_dir = self.loader.system_dir();
        let configs = &mut self.host.configs;
        let own = [ConfigFile::System, ConfigFile::User].map(|file| (file, configs.own_name(file).to_ascii_lowercase()));
        let copies = configs.paths.copies_dir.as_deref();
        let changed = configs.files.iter_mut().filter(|(_, text)| !text.written.is_empty());
        changed
            .map(|(key, text)| {
                let mut written = Ini::default();
                for (section, line) in std::mem::take(&mut text.written) {
                    let values: Vec<String> = text.ini.get_all(&section, &line).map(str::to_owned).collect();
                    written.set_all(&section, &line, &values);
                }
                let file = own.iter().find(|(_, name)| name == key).map(|(file, _)| *file);
                let copy = copies.and_then(|copies| p2_package::mirrored_path(system_dir, copies, &text.name));
                ChangedConfig { file, copy, text: text.ini.clone(), written }
            })
            .collect()
    }

    pub fn config_value(&self, file: ConfigFile, section: &str, key: &str) -> Option<String> {
        self.host.configs.ini(file)?.get(section, key).map(str::to_owned)
    }

    pub(crate) fn config_values(&self, file: ConfigFile, section: &str, key: &str) -> impl Iterator<Item = &str> {
        self.host.configs.ini(file).into_iter().flat_map(move |ini| ini.get_all(section, key))
    }

    pub(crate) fn set_config_string(&mut self, file: &str, section: &str, key: &str, value: &str) {
        let mut values: Vec<String> = self.config_file(file).ini.get_all(section, key).map(str::to_owned).collect();
        match values.last_mut() {
            Some(last) => value.clone_into(last),
            None => values.push(value.to_owned()),
        }
        self.write_config(file, section, key, &values);
    }

    pub(crate) fn load_config_chain(&mut self, file: &str, class: ClassId, object: Option<&str>, mem: &mut Mem) {
        let chain: Vec<ClassId> = self.store.ancestors(class).take_while(|&level| self.store.class(level).config).collect();
        for level in chain.into_iter().rev() {
            self.load_config_level(file, level, object, mem);
        }
    }

    fn load_config_level(&mut self, file: &str, level: ClassId, object: Option<&str>, mem: &mut Mem) {
        let class = self.store.class(level);
        let (layout, mem_layout, super_class) = (Arc::clone(&class.layout), class.mem, class.super_class);
        let path = self.full_class_name(level);
        let section = object.map_or(ConfigSection::Class { path: &path, super_class }, ConfigSection::Object);
        self.load_config(file, section, &layout, mem_layout, mem);
    }

    pub(crate) fn load_object_config(&mut self, object: ObjectId, class: ClassId, mem: &mut Mem) {
        let name = self.store.name(self.store.object(object).name).to_owned();
        if self.store.class(class).config {
            let file = self.config_file_of(class, Some(object));
            self.load_config_level(&file, class, Some(&name), mem);
        }
        if self.store.class(class).localized
            && let Some(outer) = self.outer_name(object)
        {
            let (layout, mem_layout) = (Arc::clone(&self.store.class(class).layout), self.store.class(class).mem);
            self.load_localized(&name, &outer, &layout, mem_layout, mem);
        }
    }

    fn outer_name(&self, object: ObjectId) -> Option<String> {
        match self.store.read_or(object, classes::Object::Outer, None) {
            Some(outer) => Some(self.store.name(self.store.object(outer).name).to_owned()),
            None => {
                let (outer, _) = self.store.object(object).path.rsplit_once('.')?;
                Some(outer.rsplit('.').next().unwrap_or(outer).to_owned())
            }
        }
    }

    fn config_file_of(&self, class: ClassId, object: Option<ObjectId>) -> String {
        let transient = crate::objects::TRANSIENT.strip_suffix('.').unwrap_or_default();
        let outer = object.filter(|_| self.store.class(class).per_object_config).and_then(|object| self.outer_name(object)).filter(|name| !name.eq_ignore_ascii_case(transient));
        outer.unwrap_or_else(|| self.store.class(class).config_name.clone())
    }

    fn derives(&self, class: ClassId, base: ClassId) -> bool {
        self.store.ancestors(class).any(|ancestor| ancestor == base)
    }

    fn reload_class_configs(&mut self, base: ClassId) {
        let loaded: Vec<PackageId> = self.loader.package_names().filter_map(|package| self.loader.loaded_id(package)).collect();
        self.host.configs.propagated.entry(base).or_default().extend(loaded);
        let classes: Vec<ClassId> = (0..self.store.classes.len()).map(|index| ClassId(index as u32)).filter(|&class| self.derives(class, base)).collect();
        for class in classes {
            let file = self.store.class(class).config_name.clone();
            let mut defaults = self.store.class(class).defaults.clone();
            self.load_config_chain(&file, class, None, &mut defaults);
            self.store.classes[class.0 as usize].defaults = defaults;
        }
    }

    pub(crate) fn config_propagated(&self, super_class: ClassId, package: PackageId) -> bool {
        let propagated = &self.host.configs.propagated;
        !propagated.is_empty() && self.store.ancestors(super_class).any(|ancestor| propagated.get(&ancestor).is_some_and(|packages| packages.contains(&package)))
    }

    pub(crate) fn reset_config(&mut self, class: ClassId) -> Result<(), Error> {
        let file = self.store.class(class).config_name.clone();
        let Some(&(_, defaults)) = DEFAULT_INIS.iter().find(|(name, _)| file.eq_ignore_ascii_case(name)) else { return Ok(()) };
        let path = self.full_class_name(class);
        if let Ok(ini) = Ini::read(self.loader.system_dir().join(defaults)) {
            for (key, value) in ini.section(&path) {
                self.set_config_string(&file, &path, key, value);
            }
        }
        self.reload_class_configs(class);
        let objects: Vec<ObjectId> = self.object_ids().filter(|&object| self.store.object(object).class.is_some_and(|of| self.derives(of, class))).collect();
        for object in objects {
            let Some(of) = self.store.object(object).class else { continue };
            let file = self.config_file_of(of, Some(object));
            let name = self.store.class(of).per_object_config.then(|| self.store.name(self.store.object(object).name).to_owned());
            let mut mem = self.store.object(object).mem().clone();
            self.load_config_chain(&file, of, name.as_deref(), &mut mem);
            if let Some((_, slot)) = self.store.mem_mut(object, Stamp::Drawn) {
                *slot = mem;
            }
            self.post_edit_change(object)?;
        }
        self.refresh_live_settings();
        Ok(())
    }

    pub(crate) fn add_default_player_options(&self, url: &mut crate::TravelUrl) {
        let Some(user) = self.host.configs.ini(ConfigFile::User) else { return };
        for (key, value) in user.section("DefaultPlayer") {
            let set = url.options.iter().any(|option| option.split('=').next().is_some_and(|k| k.trim().eq_ignore_ascii_case(key)));
            if !set {
                url.options.push(format!("{key}={value}"));
            }
        }
    }

    pub fn audio(&self) -> &AudioSettings {
        &self.host.configs.audio
    }

    pub(crate) fn ini_name(&self, reference: &str) -> Option<String> {
        let (section, key) = reference.rsplit_once('.')?;
        self.config_value(ConfigFile::System, section, key)
    }

    fn command_class_path(&self, path: &str) -> String {
        match path.get(..INI_PREFIX.len()).filter(|prefix| prefix.eq_ignore_ascii_case(INI_PREFIX)) {
            Some(_) => self.ini_name(&path[INI_PREFIX.len()..]).unwrap_or_default(),
            None => path.to_owned(),
        }
    }

    pub fn get_command(&mut self, query: &str) -> String {
        let (class, rest) = parse_token(query);
        let (property, _) = parse_token(rest);
        match self.console_target(&class, &property) {
            ConsoleTarget::Property(class, index) => self.default_text(class, index),
            ConsoleTarget::Ini(file, section) => self.config_value(file, &section, &property).unwrap_or_default(),
            ConsoleTarget::Unrecognized(warning) => warning,
        }
    }

    fn console_target(&mut self, class: &str, property: &str) -> ConsoleTarget {
        let modern = property.get(..MODERN_PREFIX.len()).is_some_and(|prefix| prefix.eq_ignore_ascii_case(MODERN_PREFIX));
        if modern && class.eq_ignore_ascii_case(RENDER_DEVICE) {
            return ConsoleTarget::Ini(ConfigFile::System, p2_handoff::MODERN_SETTINGS_SECTION.to_owned());
        }
        let path = self.resolve_name(class).unwrap_or_default();
        let native_input = [INPUT_CLASS, INPUT_SECTION].iter().any(|name| path.eq_ignore_ascii_case(name));
        let found = match path.split_once('.') {
            _ if native_input => None,
            Some((package, name)) => self.find_class(package, name).ok(),
            None => self.class_package(&path).and_then(|package| self.find_class(&package, &path).ok()),
        };
        let (file, section) = match found {
            Some(found) if self.extends(found, EngineClass::Input) => (ConfigFile::User, self.full_class_name(found)),
            Some(found) => {
                return match self.store.property_index(found, property) {
                    Some(index) => ConsoleTarget::Property(found, index),
                    None => ConsoleTarget::Unrecognized(format!("{UNRECOGNIZED_PROPERTY}{property}")),
                };
            }
            None if native_input => (ConfigFile::User, INPUT_SECTION.to_owned()),
            None => match self.engine_device(&path) {
                Some(device) => (ConfigFile::System, device),
                None => return ConsoleTarget::Unrecognized(format!("{UNRECOGNIZED_CLASS}{class}")),
            },
        };
        let known = if file == ConfigFile::User { self.input_property(property) } else { !property.is_empty() };
        if known { ConsoleTarget::Ini(file, section) } else { ConsoleTarget::Unrecognized(format!("{UNRECOGNIZED_PROPERTY}{property}")) }
    }

    fn engine_device(&self, path: &str) -> Option<String> {
        let ini = self.host.configs.ini(ConfigFile::System)?;
        let named = |value: &str| value.rsplit_once('.').is_some_and(|(_, name)| value.eq_ignore_ascii_case(path) || (!path.contains('.') && name.eq_ignore_ascii_case(path)));
        ini.section(ENGINE_SECTION).iter().find(|(_, value)| named(value)).map(|(_, value)| value.clone())
    }

    fn default_text(&self, class: ClassId, index: usize) -> String {
        let class = self.store.class(class);
        let field = &class.layout.properties[index];
        let slot = self.store.memory.get(class.mem).fields[index];
        let first = match self.store.memory.read_field(&slot, &class.defaults) {
            Value::Array(items) if field.array_dim > 1 => items.into_iter().next(),
            value => Some(value),
        };
        first.map_or_else(String::new, |value| self.item_text(&field.ty, class.layout.enum_names(index), &value, Port::Plain, None))
    }

    pub(crate) fn value_text(&self, value: &Value) -> String {
        match value {
            Value::Bool(value) => if *value { "True" } else { "False" }.to_owned(),
            Value::Int(value) => value.to_string(),
            Value::Float(value) => format!("{value:.6}"),
            Value::Byte(value) => value.to_string(),
            Value::Str(value) => value.to_string(),
            &Value::Name(name) => self.store.name(name).to_owned(),
            &Value::Object(object) => object.map_or_else(|| NONE_TEXT.to_owned(), |o| self.store.object(o).path.clone()),
            _ => String::new(),
        }
    }

    fn export_text(&self, layout: &StructLayout, value: &Value, default: Option<&Value>) -> String {
        let members = struct_members(layout, value);
        let defaults = default.map(|value| struct_members(layout, value)).unwrap_or_default();
        let mut texts = Vec::new();
        for (index, (field, member)) in layout.properties.iter().zip(&members).enumerate().filter(|(_, (field, _))| ported(field)) {
            let names = layout.enum_names(index);
            let default = defaults.get(index);
            match member {
                Value::Array(items) if field.array_dim > 1 => {
                    for (i, item) in items.iter().enumerate() {
                        let base = match default {
                            Some(Value::Array(values)) => values.get(i),
                            _ => None,
                        };
                        if base != Some(item) {
                            let text = self.item_text(&field.ty, names, item, Port::Delimited, base);
                            texts.push(format!("{}[{i}]={text}", field.name));
                        }
                    }
                }
                member if default != Some(member) => {
                    let text = self.item_text(&field.ty, names, member, Port::Delimited, default);
                    texts.push(format!("{}={text}", field.name));
                }
                _ => {}
            }
        }
        format!("({})", texts.join(","))
    }

    fn object_export_text(&self, object: ObjectId) -> String {
        let object = self.store.object(object);
        format!("{}'{}'", self.store.name(object.class_name), object.path)
    }

    pub(crate) fn property_text(&self, object: ObjectId, name: &str) -> String {
        let Some(class) = self.store.object(object).class else { return String::new() };
        let Some(index) = self.store.property_index(class, name) else { return String::new() };
        let layout = &self.store.class(class).layout;
        let field = &layout.properties[index];
        let value = if field.array_dim > 1 { self.store.element_of(object, name, 0) } else { self.store.get(object, name) };
        let Some(value) = value else { return String::new() };
        self.item_text(&field.ty, layout.enum_names(index), &value, Port::Plain, None)
    }

    pub(crate) fn item_text(&self, ty: &Type, enum_names: Option<&[String]>, value: &Value, port: Port, default: Option<&Value>) -> String {
        match (ty, value) {
            (Type::Byte, &Value::Byte(byte)) if enum_names.is_some() => {
                enum_names.and_then(|names| names.get(usize::from(byte))).map_or_else(|| INVALID_ENUM.to_owned(), Clone::clone)
            }
            (Type::Object | Type::Class, &Value::Object(Some(object))) => self.object_export_text(object),
            (Type::Str | Type::String, Value::Str(text)) if port == Port::Delimited => format!("\"{text}\""),
            (Type::Name, &Value::Name(name)) if port == Port::Delimited => format!("\"{}\"", self.store.name(name)),
            (Type::Struct(layout), _) => self.export_text(layout, value, default),
            (Type::Array(inner), Value::Array(items)) => {
                let defaults = match default {
                    Some(Value::Array(values)) => values.as_slice(),
                    _ => &[],
                };
                let items: Vec<String> = items.iter().enumerate().map(|(i, item)| self.item_text(inner, enum_names, item, Port::Delimited, defaults.get(i))).collect();
                format!("({})", items.join(","))
            }
            _ => self.value_text(value),
        }
    }

    pub(crate) fn import_property_text(&mut self, object: ObjectId, name: &str, text: &str) {
        let Some(class) = self.store.object(object).class else { return };
        let Some(index) = self.store.property_index(class, name) else { return };
        self.import_element_text(object, class, index, 0, text);
    }

    pub(crate) fn import_element_text(&mut self, object: ObjectId, class: ClassId, index: usize, element: usize, text: &str) {
        let layout = Arc::clone(&self.store.class(class).layout);
        let field = &layout.properties[index];
        let fixed = field.array_dim > 1;
        let current = if fixed { self.store.element_of(object, &*field.name, element) } else { self.store.property_at(object, index) };
        let Some(mut value) = current else { return };
        self.import_text(&field.ty, TypeDetail::of(&layout, index), text, Port::Plain, &mut value);
        if fixed {
            self.store.set_element(object, &*field.name, element, value);
        } else {
            self.store.set_property_at(object, index, value);
        }
    }

    /// Retail's text import into `slot`: what was read stays written even when the text then fails (`None`).
    fn import_text<'t>(&mut self, ty: &Type, detail: TypeDetail<'_>, text: &'t str, port: Port, slot: &mut Value) -> Option<&'t str> {
        let number = |c: char| c == '-' || c.is_ascii_digit();
        match ty {
            Type::Int => {
                if text.starts_with(number) {
                    *slot = Value::Int(atoi(text));
                }
                Some(text.trim_start_matches(number))
            }
            Type::Float => {
                *slot = Value::Float(atof(text));
                Some(text.trim_start_matches(|c| !matches!(c, '\0' | ',' | ')' | '\r' | '\n')))
            }
            Type::Byte => {
                let mut rest = text;
                if let Some(names) = detail.enum_names {
                    let (token, after) = read_token(text, TokenDots::End, TOKEN_MAX)?;
                    let named = names.iter().position(|name| name.eq_ignore_ascii_case(&token)).filter(|_| !token.eq_ignore_ascii_case(NONE_TEXT));
                    if let Some(index) = named {
                        *slot = Value::Byte(index as u8);
                        return Some(after);
                    }
                    rest = after;
                }
                if !rest.starts_with(|c: char| c.is_ascii_digit()) {
                    return None;
                }
                *slot = Value::Byte(atoi(rest) as u8);
                Some(rest.trim_start_matches(|c: char| c.is_ascii_digit()))
            }
            Type::Bool => {
                let (token, rest) = read_token(text, TokenDots::End, TOKEN_MAX)?;
                *slot = Value::Bool(match token.to_ascii_lowercase().as_str() {
                    "1" | "true" => true,
                    "0" | "false" => false,
                    _ => return None,
                });
                Some(rest)
            }
            Type::Str | Type::String if port == Port::Plain => {
                *slot = Value::Str(text.into());
                Some(text)
            }
            Type::Str | Type::String => {
                let (token, rest) = read_token(text, TokenDots::End, STRING_TOKEN_MAX)?;
                *slot = Value::Str(token.into());
                Some(rest)
            }
            Type::Name => {
                let (token, rest) = read_token(text, TokenDots::End, TOKEN_MAX)?;
                *slot = Value::Name(if token.is_empty() { NameId::NONE } else { self.intern(&token) });
                Some(rest)
            }
            Type::Object | Type::Class => self.import_object_text(ty, detail.class, text, slot),
            Type::Struct(layout) => {
                let mut members = struct_members(layout, slot);
                let rest = self.import_members(layout, text, &mut members);
                *slot = Value::of_struct(layout, members);
                rest
            }
            Type::Array(inner) => {
                let mut rest = text.strip_prefix('(')?;
                let mut items = Vec::new();
                let complete = loop {
                    if rest.starts_with(')') {
                        break true;
                    }
                    let mut item = crate::zero_slot(inner, 1);
                    let after = self.import_text(inner, detail, rest, Port::Delimited, &mut item);
                    items.push(item);
                    let Some(after) = after else { break false };
                    rest = after;
                    match rest.strip_prefix(',') {
                        Some(next) => rest = next,
                        None => break true,
                    }
                };
                *slot = Value::Array(items);
                rest.strip_prefix(')').filter(|_| complete)
            }
            Type::FixedArray(..) | Type::Map | Type::Delegate => None,
        }
    }

    fn import_members<'t>(&mut self, layout: &StructLayout, text: &'t str, members: &mut [Value]) -> Option<&'t str> {
        let mut rest = text.strip_prefix('(')?;
        loop {
            if let Some(after) = rest.strip_prefix(')') {
                return Some(after);
            }
            let stop = rest.find(['=', '[', '\0']).unwrap_or(rest.len());
            let end = rest.char_indices().nth(MEMBER_NAME_MAX).map_or(stop, |(at, _)| stop.min(at));
            let name = &rest[..end];
            rest = &rest[end..];
            let mut element = 0;
            if let Some(after) = rest.strip_prefix('[') {
                let digits = after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len());
                element = atoi(&after[..digits]);
                rest = after[digits..].strip_prefix(']')?;
            }
            rest = rest.strip_prefix('=')?;
            let mut parsed = false;
            for (index, field) in layout.properties.iter().enumerate() {
                let Ok(at) = usize::try_from(element) else { break };
                if !field.name.eq_ignore_ascii_case(name) || !ported(field) || at >= field.array_dim as usize {
                    continue;
                }
                let member = match members.get_mut(index) {
                    Some(Value::Array(items)) if field.array_dim > 1 => items.get_mut(at),
                    member => member,
                };
                let Some(member) = member else { continue };
                rest = self.import_text(&field.ty, TypeDetail::of(layout, index), rest, Port::Delimited, member)?;
                parsed = true;
            }
            if !parsed {
                rest = skip_member(rest)?;
            }
            match rest.strip_prefix(',') {
                Some(after) => rest = after,
                None if rest.starts_with(')') => {}
                None => return None,
            }
        }
    }

    fn import_object_text<'t>(&mut self, ty: &Type, class: Option<&ObjectClass>, text: &'t str, slot: &mut Value) -> Option<&'t str> {
        let (token, after) = read_token(text, TokenDots::Allowed, TOKEN_MAX)?;
        if token.eq_ignore_ascii_case(NONE_TEXT) {
            *slot = Value::Object(None);
            return Some(after);
        }
        let after = after.trim_start_matches(' ');
        let (found, rest) = match after.strip_prefix('\'') {
            None => {
                let found = self.find_in_any_package(&token, class.map_or("", |class| &class.class));
                *slot = Value::Object(found);
                let mut rest = after.chars();
                rest.next();
                (found?, rest.as_str())
            }
            Some(quoted) => {
                let (path, rest) = read_token(quoted, TokenDots::Allowed, TOKEN_MAX)?;
                let rest = rest.strip_prefix('\'')?;
                let written = token.rsplit('.').next().unwrap_or_default();
                let known = written.eq_ignore_ascii_case(p2_package::NAME_CLASS)
                    || crate::interp::intrinsic_subclasses(PRIMITIVE).iter().any(|intrinsic| intrinsic.eq_ignore_ascii_case(written))
                    || match token.split_once('.') {
                        Some((package, name)) => self.find_class(package, name).is_ok() || self.class_imported(Some(package), name),
                        None => self.class_package(&token).is_some() || self.class_imported(None, &token),
                    };
                if !known {
                    return None;
                }
                let found = self.find_or_load(&path, written);
                *slot = Value::Object(found);
                (found?, rest)
            }
        };
        if let (Type::Class, Some(meta_class)) = (ty, class.and_then(|class| class.meta_class.as_deref()))
            && !self.class_child_of(found, meta_class)
        {
            *slot = Value::Object(None);
        }
        Some(rest)
    }

    fn class_child_of(&mut self, object: ObjectId, parent: &str) -> bool {
        let is_class = self.store.name(self.store.object(object).class_name).eq_ignore_ascii_case(p2_package::NAME_CLASS);
        let class = if is_class { self.class_of_object(object).ok().flatten() } else { None };
        class.is_some_and(|class| self.store.ancestors(class).any(|ancestor| self.store.name(self.store.class(ancestor).name).eq_ignore_ascii_case(parent)))
    }

    fn class_imported(&self, package: Option<&str>, name: &str) -> bool {
        self.loader.package_names().filter_map(|loaded| self.loader.loaded_id(loaded)).any(|id| {
            let pkg = &self.loader.package(id).package;
            pkg.imports.iter().any(|import| {
                let outer = usize::try_from(-1 - import.package_index).ok().and_then(|outer| pkg.imports.get(outer));
                pkg.name(import.class_name).eq_ignore_ascii_case(p2_package::NAME_CLASS)
                    && pkg.name(import.object_name).eq_ignore_ascii_case(name)
                    && package.is_none_or(|package| outer.is_some_and(|outer| pkg.name(outer.object_name).eq_ignore_ascii_case(package)))
            })
        })
    }

    fn find_or_load(&mut self, path: &str, class: &str) -> Option<ObjectId> {
        self.find_in_any_package(path, class).or_else(|| self.static_load_object(path, class, TargetFailure::Skipped).ok().flatten())
    }

    pub(crate) fn find_in_any_package(&mut self, path: &str, class: &str) -> Option<ObjectId> {
        let filter = ObjectFilter::Named(class);
        if path.contains('.') {
            return self.find_object_by_path(ObjectPath::Literal(path), filter);
        }
        let name = crate::lower_lookup(&self.store.name_ids, path)?;
        self.newest_registered(filter, |object| object.name == name)
    }

    fn newest_registered(&self, filter: ObjectFilter<'_>, matches: impl Fn(&crate::Object) -> bool) -> Option<ObjectId> {
        // Registrations go to the head of the name chain. Departed objects still have slots.
        self.store.object_ids.values().copied().filter(|&id| matches(self.store.object(id)) && filter.matches(self, id)).max()
    }

    pub(crate) fn enum_name(&mut self, enumeration: ObjectId, index: i32) -> NameId {
        let Ok(index) = usize::try_from(index) else { return NameId::NONE };
        if !ObjectFilter::Named("Enum").matches(self, enumeration) {
            return NameId::NONE;
        }
        let path = self.store.object(enumeration).path.clone();
        let Some(names) = self.enum_names(&path) else { return NameId::NONE };
        names.get(index).map_or(NameId::NONE, |name| self.intern(name))
    }

    pub(crate) fn enum_names(&mut self, path: &str) -> Option<Arc<[String]>> {
        if let Some(names) = self.host.configs.enums.get(path) {
            return Some(names.clone());
        }
        let loader = self.loader.clone();
        let (package, export) = loader.loaded_export_by_path(path)?;
        let loaded = loader.package(package);
        let p2_script::ScriptObject::Enum(e) = p2_script::read_export(&loaded.package, &loaded.data, export).ok()?? else { return None };
        let names: Arc<[String]> = e.names.iter().map(|&n| loaded.package.name(n).to_owned()).collect();
        self.host.configs.enums.insert(path.to_owned(), names.clone());
        Some(names)
    }

    pub(crate) fn find_object_by_path(&mut self, name: ObjectPath<'_>, filter: ObjectFilter<'_>) -> Option<ObjectId> {
        let path = name.read(&self.host.configs)?;
        let key = &mut self.script.lookups.object_path_key;
        key.clear();
        key.push_str(path);
        key.make_ascii_lowercase();
        let &first = self.store.object_ids.get(key.as_str())?;
        if filter.matches(self, first) {
            return Some(first);
        }
        self.newest_registered(filter, |object| object.path.eq_ignore_ascii_case(path))
    }

    pub(crate) fn resolve_name<'a>(&self, name: &'a str) -> Option<Cow<'a, str>> {
        match ObjectPath::parse(name) {
            ObjectPath::Literal(path) => Some(Cow::Borrowed(path)),
            setting => Some(Cow::Owned(setting.read(&self.host.configs)?.to_owned())),
        }
    }

    pub(crate) fn config_section(&self, from: Option<ClassId>, name: &str, flags: u32, section: &str) -> String {
        if flags & CPF_GLOBAL_CONFIG == 0 {
            return section.to_owned();
        }
        let owner = from.and_then(|from| {
            self.store.ancestors(from).filter(|&id| self.store.class(id).layout.properties.iter().any(|f| f.name.eq_ignore_ascii_case(name))).last()
        });
        owner.map_or_else(|| section.to_owned(), |id| self.full_class_name(id))
    }

    pub(crate) fn full_class_name(&self, class: ClassId) -> String {
        let class = self.store.class(class);
        format!("{}.{}", self.loader.package(class.package).name, self.store.name(class.name))
    }

    pub(crate) fn load_config(&mut self, file: &str, owner: ConfigSection, layout: &StructLayout, mem_layout: crate::memory::LayoutId, defaults: &mut Mem) {
        let file_key = self.config_file(file).name.to_ascii_lowercase();
        let sections: Vec<(usize, String)> = layout
            .properties
            .iter()
            .enumerate()
            .filter(|(_, f)| f.flags & CPF_CONFIG != 0)
            .map(|(index, field)| match owner {
                ConfigSection::Class { path, super_class } => (index, self.config_section(super_class, &field.name, field.flags, path)),
                ConfigSection::Object(name) => (index, name.to_owned()),
            })
            .collect();
        self.lay_legacy_sections(&file_key, &sections);
        for (index, section) in &sections {
            self.migrate_saved_texts(&file_key, section, layout, *index);
        }
        let empty = Ini::default();
        let file = self.host.configs.files.get(&file_key).map_or(&empty, |text| &text.ini);
        let values = |section: &str, key: &str| file.get_all(section, key).map(str::to_owned).collect::<Vec<_>>();
        let mut found: Vec<(usize, Vec<Option<String>>)> = Vec::new();
        for (index, section) in &sections {
            let (index, field) = (*index, &layout.properties[*index]);
            let section = section.as_str();
            if !file.has_section(section) {
                continue;
            }
            let last = |key: &str| values(section, key).pop();
            let texts: Vec<Option<String>> = match (&field.ty, field.array_dim) {
                (Type::Array(_), _) => values(section, &field.name).into_iter().map(Some).collect(),
                (_, dim) if dim > 1 => (0..dim).map(|i| last(&format!("{}[{i}]", field.name))).collect(),
                _ => vec![last(&field.name)],
            };
            if matches!(field.ty, Type::Array(_)) || texts.iter().any(Option::is_some) {
                found.push((index, texts));
            }
        }
        for (index, texts) in found {
            let field = &layout.properties[index];
            let slot = self.store.memory.get(mem_layout).fields[index];
            let detail = TypeDetail::of(layout, index);
            let value = match &field.ty {
                Type::Array(inner) => Value::Array(
                    texts
                        .iter()
                        .flatten()
                        .map(|text| {
                            let mut item = crate::zero_slot(inner, 1);
                            self.import_text(inner, detail, text, Port::Plain, &mut item);
                            item
                        })
                        .collect(),
                ),
                ty => {
                    let mut value = self.store.memory.read_field(&slot, defaults);
                    let elements: Vec<&mut Value> = match &mut value {
                        Value::Array(items) if field.array_dim > 1 => items.iter_mut().collect(),
                        value => vec![value],
                    };
                    for (element, text) in elements.into_iter().zip(&texts) {
                        if let Some(text) = text {
                            let text = text.char_indices().nth(CONFIG_VALUE_MAX).map_or(text.as_str(), |(at, _)| &text[..at]);
                            self.import_text(ty, detail, text, Port::Plain, element);
                        }
                    }
                    value
                }
            };
            self.store.memory.write_field(&slot, defaults, value);
        }
    }

    pub(crate) fn load_localized(&mut self, section: &str, package: &str, layout: &StructLayout, mem_layout: crate::memory::LayoutId, mem: &mut Mem) {
        for (index, field) in layout.properties.iter().enumerate().filter(|(_, field)| field.flags & CPF_LOCALIZED != 0) {
            let slot = self.store.memory.get(mem_layout).fields[index];
            let detail = TypeDetail::of(layout, index);
            let mut value = self.store.memory.read_field(&slot, mem);
            let elements: Vec<&mut Value> = match &mut value {
                Value::Array(items) if field.array_dim > 1 => items.iter_mut().collect(),
                value => vec![value],
            };
            for (at, element) in elements.into_iter().enumerate() {
                let key = if field.array_dim > 1 { format!("{}[{at}]", field.name) } else { field.name.to_string() };
                let Some(text) = self.localized(section, &key, package).filter(|text| !text.is_empty()) else { continue };
                let text = text.char_indices().nth(CONFIG_VALUE_MAX).map_or(text.as_str(), |(at, _)| &text[..at]);
                self.import_text(&field.ty, detail, text, Port::Plain, element);
            }
            self.store.memory.write_field(&slot, mem, value);
        }
    }

    fn migrate_saved_texts(&mut self, file: &str, section: &str, layout: &StructLayout, index: usize) {
        if !self.host.configs.paths.legacy.has_section(section) {
            return;
        }
        let field = &layout.properties[index];
        let keys: Vec<String> = match field.array_dim {
            dim if dim > 1 => (0..dim).map(|i| format!("{}[{i}]", field.name)).collect(),
            _ => vec![field.name.to_string()],
        };
        let ty = match &field.ty {
            Type::Array(inner) => &**inner,
            ty => ty,
        };
        let detail = TypeDetail::of(layout, index);
        for key in keys {
            let configs = &self.host.configs;
            let texts: Vec<String> = configs.paths.legacy.get_all(section, &key).map(str::to_owned).collect();
            let current: Vec<&str> = configs.files.get(file).map(|text| text.ini.get_all(section, &key).collect()).unwrap_or_default();
            if texts.is_empty() || current != texts {
                continue;
            }
            let migrated: Vec<Option<String>> = texts.iter().map(|text| self.retail_saved_text(ty, detail, text)).collect();
            if migrated.iter().all(Option::is_none) {
                continue;
            }
            let texts: Vec<String> = texts.into_iter().zip(migrated).map(|(text, migrated)| migrated.unwrap_or(text)).collect();
            self.write_config(file, section, &key, &texts);
        }
    }

    fn retail_saved_text(&mut self, ty: &Type, detail: TypeDetail<'_>, text: &str) -> Option<String> {
        match ty {
            Type::Byte if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) => detail.enum_names?.get(usize::try_from(atoi(text)).ok()?).cloned(),
            Type::Object | Type::Class if !text.is_empty() && !text.contains('\'') && !text.eq_ignore_ascii_case(NONE_TEXT) => {
                let found = self.find_or_load(text, detail.class.map_or("", |class| &class.class))?;
                Some(self.object_export_text(found))
            }
            Type::Struct(layout) => {
                let mut changed = false;
                let members: Vec<String> = split_top_level(text.strip_prefix('(')?.strip_suffix(')')?)
                    .into_iter()
                    .map(|member| {
                        let migrated = member.split_once('=').and_then(|(name, value)| {
                            let index = layout.properties.iter().position(|field| field.name.eq_ignore_ascii_case(name))?;
                            let value = self.retail_saved_text(&layout.properties[index].ty, TypeDetail::of(layout, index), value)?;
                            Some(format!("{name}={value}"))
                        });
                        changed |= migrated.is_some();
                        migrated.unwrap_or_else(|| member.to_owned())
                    })
                    .collect();
                changed.then(|| format!("({})", members.join(",")))
            }
            _ => None,
        }
    }

    pub fn set_command(&mut self, query: &str) -> Result<String, Error> {
        let (class, rest) = parse_token(query);
        let (property, rest) = parse_token(rest);
        let text = rest.trim_start_matches(' ');
        match self.console_target(&class, &property) {
            ConsoleTarget::Property(class, index) => self.set_class_property(class, index, text)?,
            ConsoleTarget::Ini(file, section) => {
                self.save_setting(file.config_name(), &section, &property, text);
                if file == ConfigFile::User && self.input_sections().iter().any(|live| live.eq_ignore_ascii_case(&section)) {
                    self.host.input.bind_key(&property, text);
                }
            }
            ConsoleTarget::Unrecognized(warning) => return Ok(warning),
        }
        Ok(String::new())
    }

    fn set_class_property(&mut self, class: ClassId, index: usize, text: &str) -> Result<(), Error> {
        let layout = Arc::clone(&self.store.class(class).layout);
        let field = &layout.properties[index];
        let objects: Vec<ObjectId> = self.object_ids().filter(|&object| self.store.object(object).class.is_some_and(|of| self.derives(of, class))).collect();
        for object in objects {
            self.import_property_text(object, &field.name, text);
            self.post_edit_change(object)?;
        }
        let slot = self.store.memory.get(self.store.class(class).mem).fields[index];
        let mut value = self.store.memory.read_field(&slot, &self.store.class(class).defaults);
        let element = match &mut value {
            Value::Array(items) if field.array_dim > 1 => items.first_mut(),
            value => Some(value),
        };
        if let Some(element) = element {
            self.import_text(&field.ty, TypeDetail::of(&layout, index), text, Port::Plain, element);
        }
        self.store.memory.write_field(&slot, &mut self.store.classes[class.0 as usize].defaults, value);
        if field.name.eq_ignore_ascii_case("SubSound") {
            self.media.subtitle_sounds = crate::util_natives::SubtitleSounds::default();
        }
        self.save_config(ConfigOf::Defaults(class));
        Ok(())
    }

    fn post_edit_change(&mut self, object: ObjectId) -> Result<(), Error> {
        if !self.store.is_a(object, Kind::Actor) {
            return Ok(());
        }
        self.store.edit_words(object, classes::Actor::Attached, |words| words.retain(|&word| crate::memory::object(word).is_some()));
        self.event(object, crate::states::Event::PostEditChange, Vec::new())?;
        self.forget_placed_shape(object);
        self.volume_moved(object);
        if self.store.is_a(object, KVEHICLE) {
            self.event(object, crate::states::Event::KVehicleUpdateParams, Vec::new())?;
        } else if self.store.is_a(object, Kind::Mover) {
            self.mover_edit_change(object);
        } else if self.store.is_a(object, Kind::Projector) {
            self.detach_projector(object);
            self.attach_projector(object);
        } else if self.store.is_a(object, Kind::SceneManager) {
            self.prepare_path(object);
        } else if self.store.is_a(object, Kind::FluidSurfaceInfo) {
            self.reinit_fluid_surface(object);
        }
        Ok(())
    }

    pub fn viewport_setting(&mut self, key: &str) -> String {
        self.get_command(&format!("{VIEWPORT_MANAGER} {key}"))
    }

    pub(crate) fn modern_setting(&mut self, key: &str) -> bool {
        let mut setting = |key: &str| self.get_command(&format!("{RENDER_DEVICE} {key}"));
        let (graphics, own) = (setting("ModernGraphics"), setting(key));
        let own = own.trim();
        ini_truthy(graphics.trim()) && (own.is_empty() || own.parse::<u8>().map_or_else(|_| ini_truthy(own), |level| level > 0))
    }

    pub(crate) fn is_fullscreen(&mut self) -> bool {
        match self.host.fullscreen {
            Some(fullscreen) => fullscreen,
            None => ini_truthy(&self.viewport_setting("StartupFullscreen")),
        }
    }

    pub(crate) fn request_window(&mut self, size: Option<[u32; 2]>, fullscreen: bool) {
        self.host.fullscreen = Some(fullscreen);
        let borderless = ini_truthy(&self.viewport_setting("FullscreenWindowed"));
        self.host.commands.push(HostCommand::Window(WindowRequest { size, fullscreen, borderless }));
    }

    pub fn toggle_fullscreen(&mut self) {
        let fullscreen = !self.is_fullscreen();
        self.request_window(None, fullscreen);
    }

    /// `SetRes WxH[xDepth][w|f]`: `w` windowed, `f` fullscreen; size saved to that mode's viewport keys (unverified).
    /// Retail reports every applied mode, so a mode the window already has is reported here: no resize will follow.
    pub(crate) fn set_res(&mut self, text: &str) -> Result<(), Error> {
        let text = text.trim().to_ascii_lowercase();
        let fullscreen = match text.chars().last() {
            Some('w') => false,
            Some('f') => true,
            _ => self.is_fullscreen(),
        };
        // Numbers read as C's atoi, so the menu's "1920x1080 - 16:9xF" gives 1920 by 1080.
        let width = u32::try_from(atoi(&text)).unwrap_or(0);
        let height = text.split_once('x').map_or(0, |(_, rest)| u32::try_from(atoi(rest)).unwrap_or(0));
        let size = (width > 0 && height > 0).then_some([width, height]);
        if let Some(size) = size {
            self.save_viewport_size(size, fullscreen)?;
        }
        let unchanged = size.filter(|&size| self.host.viewport == Some((size, fullscreen)));
        self.request_window(size, fullscreen);
        match unchanged {
            Some(size) => self.changed_resolution(size, fullscreen),
            None => Ok(()),
        }
    }

    fn save_viewport_size(&mut self, size: [u32; 2], fullscreen: bool) -> Result<(), Error> {
        for (key, value) in viewport_size_keys(fullscreen).into_iter().zip(size) {
            self.set_command(&format!("{VIEWPORT_MANAGER} {key} {value}"))?;
        }
        Ok(())
    }

    /// The script reads the screen's aspect from the ini, so every resize writes the real size there, as retail.
    pub fn note_viewport(&mut self, size: [u32; 2]) -> Result<(), Error> {
        let fullscreen = self.is_fullscreen();
        if size.contains(&0) || self.host.viewport == Some((size, fullscreen)) {
            return Ok(());
        }
        let first = self.host.viewport.replace((size, fullscreen)).is_none();
        let saved = viewport_size_keys(fullscreen).map(|key| self.viewport_setting(&key).trim().parse::<u32>().ok());
        let stale = saved != size.map(Some);
        if stale {
            self.save_viewport_size(size, fullscreen)?;
        }
        if first && !stale {
            return Ok(());
        }
        self.changed_resolution(size, fullscreen)
    }

    fn changed_resolution(&mut self, size: [u32; 2], fullscreen: bool) -> Result<(), Error> {
        let Some(player) = self.player() else { return Ok(()) };
        let [x, y] = size.map(|value| Value::Int(i32::try_from(value).unwrap_or(i32::MAX)));
        self.event(player, crate::states::Event::ChangedResolution, [x, y, Value::Bool(fullscreen)])
    }

    pub(crate) fn save_setting(&mut self, file: &str, section: &str, key: &str, value: &str) {
        self.set_config_string(file, section, key, value);
        self.refresh_live_settings();
    }

    pub(crate) fn save_config(&mut self, of: ConfigOf) {
        let (class, object) = match of {
            ConfigOf::Defaults(class) => (class, None),
            ConfigOf::Object(object) => match self.store.object(object).class {
                Some(class) => (class, Some(object)),
                None => return,
            },
        };
        let file = self.config_file_of(class, object);
        let per_object = object.filter(|_| self.store.class(class).per_object_config).map(|object| self.store.name(self.store.object(object).name).to_owned());
        let own = self.full_class_name(class);
        let (layout, mem_layout) = (Arc::clone(&self.store.class(class).layout), self.store.class(class).mem);
        let mem = match object {
            Some(object) => self.store.object(object).mem().clone(),
            None => self.store.class(class).defaults.clone(),
        };
        for (index, field) in layout.properties.iter().enumerate().filter(|(_, field)| field.flags & CPF_CONFIG != 0) {
            let section = per_object.clone().unwrap_or_else(|| self.config_section(Some(class), &field.name, field.flags, &own));
            let slot = self.store.memory.get(mem_layout).fields[index];
            let names = layout.enum_names(index);
            match (&field.ty, self.store.memory.read_field(&slot, &mem)) {
                (Type::Array(inner), Value::Array(items)) => {
                    let texts: Vec<String> = items.iter().map(|item| self.item_text(inner, names, item, Port::Plain, None)).collect();
                    self.write_config(&file, &section, &field.name, &texts);
                }
                (ty, Value::Array(items)) if field.array_dim > 1 => {
                    for (i, item) in items.iter().enumerate() {
                        let text = self.item_text(ty, names, item, Port::Plain, None);
                        self.set_config_string(&file, &section, &format!("{}[{i}]", field.name), &text);
                    }
                }
                (ty, value) => {
                    let text = self.item_text(ty, names, &value, Port::Plain, None);
                    self.set_config_string(&file, &section, &field.name, &text);
                }
            }
        }
        let base = self.store.ancestors(class).skip(1).take_while(|&ancestor| self.store.class(ancestor).config).last().unwrap_or(class);
        self.reload_class_configs(base);
        self.refresh_live_settings();
    }

    pub(crate) fn import(&mut self, ty: &Type, text: &str) -> Option<Value> {
        let text = text.trim();
        Some(match ty {
            Type::Int => Value::Int(text.parse().ok().or_else(|| text.parse::<f32>().ok().map(|f| f as i32))?),
            Type::Float => Value::Float(text.parse().ok()?),
            Type::Byte => Value::Byte(text.parse().ok()?),
            Type::Bool => Value::Bool(match text.to_ascii_lowercase().as_str() {
                "true" | "1" | "yes" | "on" => true,
                "false" | "0" | "no" | "off" => false,
                _ => return None,
            }),
            Type::Str | Type::String => Value::Str(text.trim_matches('"').into()),
            Type::Name => Value::Name(self.intern(text.trim_matches('"'))),
            Type::Object | Type::Class => {
                let (written, path) = text.split_once('\'').map_or(("", text), |(class, rest)| (class, rest.trim_end_matches('\'')));
                if path.eq_ignore_ascii_case(NONE_TEXT) {
                    Value::Object(None)
                } else {
                    let class = match ty {
                        Type::Class => "Class",
                        _ if !written.is_empty() => written,
                        _ => "Object",
                    };
                    Value::Object(Some(self.stub(path, class)))
                }
            }
            Type::Struct(layout) => {
                let inner = text.strip_prefix('(')?.strip_suffix(')')?;
                let mut members: Vec<Value> = layout.properties.iter().map(|f| crate::zero_slot(&f.ty, f.array_dim)).collect();
                for part in split_top_level(inner) {
                    let Some((name, value)) = part.split_once('=') else { continue };
                    let Some(index) = layout.properties.iter().position(|f| f.name.eq_ignore_ascii_case(name.trim())) else { continue };
                    if let Some(value) = self.import(&layout.properties[index].ty, value) {
                        members[index] = value;
                    }
                }
                Value::of_struct(layout, members)
            }
            // `(a,b)`: an empty place is a zero item; a comma before `)` adds none: `(,,)` has two (unverified).
            Type::Array(inner) => {
                let mut parts = split_top_level(text.strip_prefix('(')?.strip_suffix(')')?);
                if parts.last().is_some_and(|last| last.trim().is_empty()) {
                    parts.pop();
                }
                Value::Array(parts.into_iter().map(|part| self.import(inner, part).unwrap_or_else(|| crate::zero_slot(inner, 1))).collect())
            }
            Type::FixedArray(..) | Type::Map | Type::Delegate => return None,
        })
    }
}

pub(crate) fn unquote(value: &str) -> &str {
    value.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(value)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Port {
    Plain,
    Delimited,
}

#[derive(Clone, Copy, Default)]
struct TypeDetail<'a> {
    enum_names: Option<&'a [String]>,
    class: Option<&'a ObjectClass>,
}

impl<'a> TypeDetail<'a> {
    fn of(layout: &'a StructLayout, index: usize) -> Self {
        Self { enum_names: layout.enum_names(index), class: layout.object_class(index) }
    }
}

pub(crate) fn ported(field: &FieldLayout) -> bool {
    field.array_dim > 0 && (field.flags & CPF_EDIT != 0 || field.flags & (CPF_NATIVE | CPF_TRANSIENT) == 0) && !field.name.eq_ignore_ascii_case(UNEXPORTED_MEMBER)
}

fn struct_members(layout: &StructLayout, value: &Value) -> Vec<Value> {
    match value {
        Value::Vector(v) => vec![Value::Float(v.x), Value::Float(v.y), Value::Float(v.z)],
        Value::Rotator(r) => vec![Value::Int(r.pitch), Value::Int(r.yaw), Value::Int(r.roll)],
        Value::Struct(members) => members.clone(),
        _ => layout.properties.iter().map(|f| crate::zero_slot(&f.ty, f.array_dim)).collect(),
    }
}

fn skip_member(text: &str) -> Option<&str> {
    let mut depth = 0_u32;
    for (at, c) in text.char_indices() {
        match c {
            '\0' | '\n' | '\r' => return None,
            ',' | ')' if depth == 0 => return Some(&text[at..]),
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenDots {
    Allowed,
    End,
}

/// Retail's token reader; a token as long as `max` less one fails.
fn read_token(text: &str, dots: TokenDots, max: usize) -> Option<(String, &str)> {
    if let Some(quoted) = text.strip_prefix('"') {
        let (mut token, mut count, mut chars) = (String::new(), 0, quoted.char_indices());
        while let Some((at, c)) = chars.next() {
            if count + 1 >= max {
                return None;
            }
            match c {
                '"' => return Some((token, &quoted[at + 1..])),
                '\0' | '\r' | '\n' => return None,
                '\\' => match chars.next() {
                    Some((_, '\\')) => token.push('\\'),
                    high => {
                        let digit = |c: Option<(usize, char)>| c.and_then(|(_, c)| c.to_digit(16)).unwrap_or(0);
                        let low = chars.next();
                        token.extend(char::from_u32((digit(high) << 4) | digit(low)));
                    }
                },
                c => token.push(c),
            }
            count += 1;
        }
        return None;
    }
    let Some(first) = text.chars().next() else { return Some((String::new(), text)) };
    if !first.is_ascii_alphanumeric() {
        return Some((first.to_string(), text));
    }
    let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || (dots == TokenDots::Allowed && c == '.'))).unwrap_or(text.len());
    (end + 1 < max).then(|| (text[..end].to_owned(), &text[end..]))
}

pub(crate) fn atof(text: &str) -> f32 {
    let text = text.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let bytes = text.as_bytes();
    let digits = |from: usize| bytes.get(from..).map_or(0, |rest| rest.iter().take_while(|byte| byte.is_ascii_digit()).count());
    let mut end = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let whole = digits(end);
    end += whole;
    let mut fraction = 0;
    if bytes.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        end += 1 + fraction;
    }
    if whole + fraction == 0 {
        return 0.0;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    text[..end].parse::<f64>().map_or(0.0, |value| value as f32)
}

pub(crate) fn tuple_fields(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let text = text.trim();
    let inner = text.strip_prefix('(').unwrap_or(text);
    let inner = inner.strip_suffix(')').unwrap_or(inner);
    split_top_level(inner).into_iter().filter_map(|field| field.split_once('=')).map(|(key, value)| (key.trim(), unquote(value.trim())))
}

pub(crate) fn split_top_level(text: &str) -> Vec<&str> {
    let (mut parts, mut depth, mut quoted, mut start) = (Vec::new(), 0usize, false, 0);
    for (i, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth = depth.saturating_sub(1),
            ',' if !quoted && depth == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn parse_token(text: &str) -> (String, &str) {
    let text = text.trim_start_matches([' ', '\t']);
    let Some(quoted) = text.strip_prefix('"') else {
        let end = text.find([' ', '\t']).unwrap_or(text.len());
        return (text[..end].to_owned(), &text[end..]);
    };
    let (mut token, mut chars) = (String::new(), quoted.char_indices());
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return (token, &quoted[at + 1..]),
            '\\' => match chars.next() {
                Some((_, kept)) => token.push(kept),
                None => break,
            },
            c => token.push(c),
        }
    }
    (token, "")
}

fn viewport_size_keys(fullscreen: bool) -> [String; 2] {
    let mode = if fullscreen { "Fullscreen" } else { "Windowed" };
    ["X", "Y"].map(|axis| format!("{mode}Viewport{axis}"))
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/config/mod.rs"]
mod tests;
