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
    pub rolloff: f32,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self { music_volume: 1.0, sound_volume: 1.0, ambient_volume: 1.0, channels: 32, reverse_stereo: false, rolloff: 1.0 }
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
            rolloff: Some(volume("Rolloff")).filter(|rolloff| *rolloff > 0.0).unwrap_or(1.0),
        };
        self.host.configs.audio = audio;
        self.play_silent_song();
        let flashes = self.config_value(ConfigFile::System, &self.command_class_path(VIEWPORT_MANAGER), SCREEN_FLASHES);
        self.host.configs.no_screen_flashes = !flashes.is_some_and(|value| ini_truthy(value.trim()));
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
        self.refresh_cached_settings();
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

    fn find_in_any_package(&mut self, path: &str, class: &str) -> Option<ObjectId> {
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

    pub(crate) fn set_property_text(&mut self, object: ObjectId, name: &str, text: &str) {
        let Some(class) = self.store.object(object).class else { return };
        let Some(index) = self.store.property_index(class, name) else { return };
        let ty = self.store.class(class).layout.properties[index].ty.clone();
        if let Some(value) = self.import(&ty, text) {
            self.store.set(object, name, value);
        }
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
        self.refresh_cached_settings();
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
        self.refresh_cached_settings();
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
mod tests {
    mod calls;

    use p2_package::{Ini, Loader, NAME_CLASS, NAME_CORE};
    use p2_script::flags::CLASS_CONFIG;

    use super::{CPF_EDIT, CPF_TRANSIENT, ConfigFile, ConfigFiles, EngineClass, FieldLayout, INPUT_SECTION, ObjectClass, Port, StructLayout, Type, TypeDetail, UNRECOGNIZED_CLASS, UNRECOGNIZED_PROPERTY, WindowRequest, split_top_level, tuple_fields};
    use crate::{HostCommand, LoaderRef, NameId, Value, Vm};

    fn system_written<L: LoaderRef>(vm: &mut Vm<L>) -> Ini {
        let written = vm.take_changed_configs().into_iter().find(|changed| changed.file == Some(ConfigFile::System));
        written.expect("the system ini is written").text
    }

    fn keep_copies(written: Vec<super::ChangedConfig>) {
        for changed in written {
            let copy = changed.copy.expect("a copies folder is set");
            std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
            std::fs::write(copy, p2_package::file_bytes(&changed.text.to_text())).unwrap();
        }
    }

    fn temp_game(name: &str) -> (crate::test_dir::TestDir, std::path::PathBuf, std::path::PathBuf) {
        let root = crate::test_dir::TestDir::new(name);
        let (system, copies) = (root.join("System"), root.join("Copies"));
        for dir in [&system, &copies] {
            std::fs::create_dir_all(dir).unwrap();
        }
        (root, system, copies)
    }

    fn array_fixture(dir: &std::path::Path) {
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        let class = package.class("Thing", None);
        package.class_flags(class, CLASS_CONFIG);
        package.array_property(class, "Items", p2_test_package::PropertyType::Int, super::CPF_CONFIG);
        std::fs::write(dir.join("Engine.u"), package.bytes()).unwrap();
    }

    fn game_vm(system: &std::path::Path, copies: &std::path::Path) -> Vm<std::sync::Arc<Loader>> {
        let mut loader = Loader::open(system).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        vm.set_config_files(ConfigFiles { copies_dir: Some(copies.to_path_buf()), ..ConfigFiles::default() });
        vm
    }

    #[test]
    fn a_saved_ini_is_read_back_from_its_copy_with_an_emptied_array_still_empty_and_the_install_untouched() {
        let (_root, system, copies) = temp_game("config-copy-on-write");
        array_fixture(&system);
        let install = "[Core.System]\nPaths=*.u\n[Engine.Thing]\nItems=1\nItems=2\n";
        std::fs::write(system.join("Postal2.ini"), install).unwrap();
        std::fs::write(system.join("Postal2.exe"), b"").unwrap();
        let mut vm = game_vm(&system, &copies);
        let class = vm.find_class("Engine", "Thing").unwrap();
        assert_eq!(vm.store.default_value(class, "Items"), Some(Value::Array(vec![Value::Int(1), Value::Int(2)])));
        let object = vm.new_object(class, None);
        vm.store.set(object, "Items", Value::Array(Vec::new()));
        vm.call_native("SaveConfig", Some(object), &mut []).unwrap();
        let written = vm.take_changed_configs();
        assert_eq!(written.iter().map(|changed| changed.copy.clone()).collect::<Vec<_>>(), [Some(copies.join("System").join("Postal2.ini"))]);
        keep_copies(written);
        assert_eq!(std::fs::read_to_string(system.join("Postal2.ini")).unwrap(), install);
        let mut restarted = game_vm(&system, &copies);
        let class = restarted.find_class("Engine", "Thing").unwrap();
        assert_eq!(restarted.store.default_value(class, "Items"), Some(Value::Array(Vec::new())));
    }

    #[test]
    fn native_reads_take_each_key_from_its_own_ini_only() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.add_config("User", Ini::parse("[URL]\nPort=1\n[DefaultPlayer]\nName=User\n"));
        vm.add_config("Selectors", Ini::parse("[URL]\nPort=2\n[Engine.Engine]\nLanguage=det\n"));
        vm.add_config("System", Ini::parse("[DefaultPlayer]\nName=System\nTeam=1\n"));
        assert_eq!(vm.config_value(ConfigFile::System, "URL", "Port"), None);
        assert_eq!(vm.config_value(ConfigFile::User, "DefaultPlayer", "Name").as_deref(), Some("User"));
        assert_eq!(vm.resolve_name("usr:DefaultPlayer.Team"), None);
        assert_eq!(vm.host.configs.language, "");
        vm.add_config("System", Ini::parse("[Engine.Engine]\nLanguage=est\n"));
        vm.set_config_string("System", "Engine.Engine", "Language", "det");
        assert_eq!(vm.host.configs.language, "est");
    }

    #[test]
    fn changing_the_user_ini_replaces_warm_path_keys_and_keeps_system_references_separate() {
        let (_root, system, copies) = temp_game("user-ini-keys");
        let loader = Loader::new(&system, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let reference = "usr:Viewer.Options.Target";
        let system_ref = "INI:Viewer.Options.Target";
        assert_eq!(vm.resolve_name(reference), None);
        for (file, value) in [("First.INI", "One"), ("sEcOnD.ini", "Two")] {
            vm.set_config_files(ConfigFiles { user_ini: Some(file.to_owned()), copies_dir: Some(copies.clone()), ..ConfigFiles::default() });
            vm.add_config("User", Ini::parse(&format!("[Viewer.Options]\nTarget={value}\n")));
            vm.add_config("System", Ini::parse("[Viewer.Options]\nTarget=Base\n"));
            assert_eq!(vm.resolve_name(reference).as_deref(), Some(value));
            assert_eq!(vm.resolve_name(system_ref).as_deref(), Some("Base"));
            vm.set_config_string("User", "Viewer.Options", "Target", "Edited");
            assert_eq!(vm.resolve_name(reference).as_deref(), Some("Edited"));
        }
    }

    #[test]
    fn config_names_find_retail_files() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.host.configs.system_ini = Some("Postal2.ini".into());
        vm.host.configs.own_keys.take();
        let configs = &vm.host.configs;
        let names = ["System", "postal2", "User", "Settings", "Foo.int", "Pkg.html", "a.b", "Long.name"].map(|config| configs.file_name(config));
        assert_eq!(names, ["Postal2.ini", "postal2.ini", "User.ini", "Settings.ini", "Foo.int", "Pkg.html", "a.b.ini", "Long.name"]);
        vm.add_config("Postal2", Ini::parse("[Engine.Engine]\nLanguage=det\n"));
        assert_eq!(vm.config_value(ConfigFile::System, "Engine.Engine", "Language").as_deref(), Some("det"));
    }

    #[test]
    fn a_config_name_reads_the_install_ini_of_its_own_system_folder_not_our_saved_settings() {
        let (_root, system, copies) = temp_game("config-own-folder");
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        package.class("Actor", None);
        std::fs::create_dir_all(system.join("../Scripts")).unwrap();
        std::fs::write(system.join("../Scripts/Engine.u"), package.bytes()).unwrap();
        std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=..\\Scripts\\*.u\n").unwrap();
        std::fs::write(system.join("Settings.ini"), "[Engine.Thing]\nCount=1\n").unwrap();
        std::fs::write(copies.join("Settings.ini"), "[Engine.Thing]\nCount=2\n").unwrap();
        let mut loader = Loader::open(&system).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let files = ConfigFiles { copies_dir: Some(copies.clone()), legacy: Ini::parse("[Other]\nCount=4\n"), ..ConfigFiles::default() };
        vm.set_config_files(files.clone());
        assert_eq!(vm.config_file("Settings").ini.get("Engine.Thing", "Count"), Some("1"));
        std::fs::create_dir_all(copies.join("System")).unwrap();
        std::fs::write(copies.join("System/Settings.ini"), "[Engine.Thing]\nCount=5\n").unwrap();
        std::fs::write(copies.join("System/Footsteps.ini"), "[Engine.Thing]\nCount=3\n").unwrap();
        vm.set_config_files(files);
        assert_eq!(vm.config_file("Settings").ini.get("Engine.Thing", "Count"), Some("5"));
        assert_eq!(vm.config_file("Footsteps").ini.get("Engine.Thing", "Count"), Some("3"));
        let size = std::fs::metadata(system.join("Default.ini")).unwrap().len() as i32;
        assert_eq!(vm.call_native("FileSize", None, &mut [Value::Str("Default.ini".into())]).unwrap(), Some(Value::Int(size)));
    }

    #[test]
    fn the_one_file_of_an_earlier_build_moves_into_the_file_each_section_belongs_to() {
        let (_root, system, copies) = temp_game("config-legacy-migrate");
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        let class = package.class("Steps", None);
        package.class_flags(class, CLASS_CONFIG);
        package.class_config(class, "Footsteps");
        package.int_property(class, "Count", super::CPF_CONFIG);
        std::fs::write(system.join("Engine.u"), package.bytes()).unwrap();
        std::fs::write(system.join("Postal2.exe"), b"").unwrap();
        std::fs::write(system.join("Postal2.ini"), "[Core.System]
Paths=*.u
[URL]
Port=7777
").unwrap();
        std::fs::write(system.join("User.ini"), "[DefaultPlayer]
Name=Dude
").unwrap();
        std::fs::write(system.join("SavedGameInfo.ini"), "[FPSGame.SlotInfoMgr]
Slots=(Name=\"Old\")
").unwrap();
        std::fs::write(system.join("Default.ini"), "[FPSGame.SlotInfoMgr]
Slots=
").unwrap();
        let install: Vec<Vec<u8>> = ["Postal2.ini", "User.ini", "SavedGameInfo.ini", "Default.ini"].map(|name| std::fs::read(system.join(name)).unwrap()).into();
        let legacy = Ini::parse("[FPSGame.SlotInfoMgr]
Slots=(Name=\"A\")
Slots=(Name=\"B\")
[Engine.Steps]
Count=3
[URL]
Port=1
[DefaultPlayer]
Name=Saved
[Nobody.Owns]
Key=V
");
        let mut loader = Loader::open(&system).unwrap();
        loader.load_scripts().unwrap();
        let loader = std::sync::Arc::new(loader);
        let mut vm = Vm::new(std::sync::Arc::clone(&loader));
        vm.set_config_files(ConfigFiles { copies_dir: Some(copies.clone()), legacy, ..ConfigFiles::default() });
        vm.migrate_legacy_settings();
        let written = vm.take_changed_configs();
        let copy = |name: &str| written.iter().find(|changed| changed.copy.as_ref().is_some_and(|copy| copy.ends_with(name))).map(|changed| changed.text.clone()).unwrap_or_default();
        assert_eq!(copy("SavedGameInfo.ini").get_all("FPSGame.SlotInfoMgr", "Slots").collect::<Vec<_>>(), ["(Name=\"A\")", "(Name=\"B\")"]);
        assert_eq!(copy("Footsteps.ini").get("Engine.Steps", "Count"), Some("3"));
        assert_eq!((copy("Postal2.ini").get("URL", "Port"), copy("Postal2.ini").get("Nobody.Owns", "Key")), (Some("1"), Some("V")));
        assert_eq!(copy("User.ini").get("DefaultPlayer", "Name"), Some("Saved"));
        assert!(!copy("Postal2.ini").has_section("FPSGame.SlotInfoMgr"));
        let steps = vm.find_class("Engine", "Steps").unwrap();
        assert_eq!(vm.store.default_value(steps, "Count"), Some(Value::Int(3)));
        keep_copies(written);
        let mut vm = Vm::new(loader);
        vm.set_config_files(ConfigFiles { copies_dir: Some(copies), ..ConfigFiles::default() });
        assert_eq!(vm.config_file("SavedGameInfo").ini.get_all("FPSGame.SlotInfoMgr", "Slots").count(), 2, "the save slots stay listed");
        let after: Vec<Vec<u8>> = ["Postal2.ini", "User.ini", "SavedGameInfo.ini", "Default.ini"].map(|name| std::fs::read(system.join(name)).unwrap()).into();
        assert_eq!(after, install, "the install's files are never written");
    }

    #[test]
    fn the_migration_leaves_a_file_our_copy_already_holds() {
        let (_root, system, copies) = temp_game("config-legacy-newer-copy");
        std::fs::write(system.join("Postal2.exe"), b"").unwrap();
        std::fs::write(system.join("Postal2.ini"), "[URL]
Port=7777
").unwrap();
        std::fs::write(system.join("User.ini"), "[DefaultPlayer]
Name=Dude
").unwrap();
        std::fs::create_dir_all(copies.join("System")).unwrap();
        std::fs::write(copies.join("System").join("User.ini"), "[DefaultPlayer]
Name=Newer
").unwrap();
        let loader = Loader::open(&system).unwrap();
        let mut vm = Vm::new(&loader);
        let legacy = Ini::parse("[DefaultPlayer]
Name=Saved
[URL]
Port=1
");
        vm.set_config_files(ConfigFiles { copies_dir: Some(copies), legacy, ..ConfigFiles::default() });
        vm.migrate_legacy_settings();
        assert_eq!(vm.config_value(ConfigFile::User, "DefaultPlayer", "Name").as_deref(), Some("Newer"));
        assert_eq!(vm.config_value(ConfigFile::System, "URL", "Port").as_deref(), Some("1"));
    }

    #[test]
    fn a_config_object_in_a_remapped_package_loads_from_the_target() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let (_root, system, _) = temp_game("config-remap");
        let mut engine = PackageBuilder::new("Engine");
        let class = engine.class("Thing", None);
        engine.class_flags(class, CLASS_CONFIG);
        engine.property(class, "Target", PropertyType::Object, super::CPF_CONFIG);
        let mut new = PackageBuilder::new("New");
        new.class("Prop", None);
        for (file, package) in [("Engine.u", &engine), ("New.u", &new)] {
            std::fs::write(system.join(file), package.bytes()).unwrap();
        }
        std::fs::write(system.join("Postal2.exe"), b"").unwrap();
        std::fs::write(system.join("Postal2.ini"), "[Core.System]
Paths=*.u
[PackageRemap]
Old=New
[Engine.Thing]
Target=Class'Old.Prop'
").unwrap();
        let mut loader = Loader::open(&system).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        vm.set_config_files(ConfigFiles::default());
        let (thing, prop) = (vm.find_class("Engine", "Thing").unwrap(), vm.find_class("New", "Prop").unwrap());
        assert_eq!(vm.store.default_value(thing, "Target"), Some(Value::Object(Some(vm.class_object(prop)))));
    }

    #[test]
    fn modern_settings_keep_their_section_when_another_device_is_chosen_and_saved_games_follow_the_launch_option() {
        let (_root, system, copies) = temp_game("config-modern-section");
        std::fs::write(system.join("Postal2.exe"), b"").unwrap();
        std::fs::write(system.join("Postal2.ini"), "[Engine.Engine]
RenderDevice=D3DDrv.D3DRenderDevice
[D3DDrv.D3DRenderDevice]
ModernBloom=7
").unwrap();
        std::fs::write(system.join("Slots.ini"), "[FPSGame.SlotInfoMgr]
Slots=(Name=\"A\")
").unwrap();
        let loader = Loader::open(&system).unwrap();
        let mut vm = Vm::new(&loader);
        vm.set_config_files(ConfigFiles { copies_dir: Some(copies), saved_game_ini: Some("Slots.ini".into()), ..ConfigFiles::default() });
        assert_eq!(vm.get_command("ini:Engine.Engine.RenderDevice ModernBloom"), "7");
        vm.set_command("ini:Engine.Engine.RenderDevice ModernBloom 3").unwrap();
        vm.save_setting(super::SYSTEM, super::ENGINE_SECTION, "RenderDevice", "OpenGLDrv.OpenGLRenderDevice");
        assert_eq!(vm.get_command("ini:Engine.Engine.RenderDevice ModernBloom"), "3");
        assert_eq!(vm.config_value(ConfigFile::System, p2_handoff::MODERN_SETTINGS_SECTION, "ModernBloom").as_deref(), Some("3"));
        assert_eq!(vm.config_file("SavedGameInfo").ini.get("FPSGame.SlotInfoMgr", "Slots"), Some("(Name=\"A\")"));
    }

    #[test]
    fn settings_an_earlier_build_saved_reach_the_file_each_class_reads() {
        let (_root, system, copies) = temp_game("config-legacy-files");
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        for (name, config) in [("Slots", "SavedGameInfo"), ("Pawn", "User"), ("Game", "System")] {
            let class = package.class(name, None);
            package.class_flags(class, CLASS_CONFIG);
            package.class_config(class, config);
            package.int_property(class, "Count", super::CPF_CONFIG);
        }
        std::fs::write(system.join("Engine.u"), package.bytes()).unwrap();
        std::fs::write(system.join("Postal2.exe"), b"").unwrap();
        std::fs::write(system.join("Postal2.ini"), "[Core.System]\nPaths=*.u\n[URL]\nPort=7777\n").unwrap();
        std::fs::write(system.join("User.ini"), "[DefaultPlayer]\nName=Dude\n").unwrap();
        std::fs::write(system.join("SavedGameInfo.ini"), "[Engine.Slots]\nCount=1\n").unwrap();
        let legacy = Ini::parse("[Engine.Slots]\nCount=7\n[Engine.Pawn]\nCount=8\n[Engine.Game]\nCount=9\n[URL]\nPort=1\n[DefaultPlayer]\nName=Saved\n");
        let mut loader = Loader::open(&system).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        vm.set_config_files(ConfigFiles { copies_dir: Some(copies), legacy, ..ConfigFiles::default() });
        vm.set_config_string(super::SYSTEM, "LevelLoadingData", "Map", "Town");
        let count = |vm: &mut Vm<_>, class: &str| {
            let class = vm.find_class("Engine", class).unwrap();
            vm.store.default_value(class, "Count")
        };
        assert_eq!([count(&mut vm, "Slots"), count(&mut vm, "Pawn"), count(&mut vm, "Game")], [Some(Value::Int(7)), Some(Value::Int(8)), Some(Value::Int(9))]);
        assert_eq!(vm.config_value(ConfigFile::System, "URL", "Port").as_deref(), Some("1"));
        assert_eq!(vm.config_value(ConfigFile::User, "DefaultPlayer", "Name").as_deref(), Some("Saved"));
        assert_eq!(vm.config_value(ConfigFile::System, "Engine.Pawn", "Count"), None);
        assert_eq!(vm.config_value(ConfigFile::User, "Engine.Pawn", "Count").as_deref(), Some("8"));
        let written = vm.take_changed_configs();
        let system_copy = written.iter().find(|changed| changed.file == Some(ConfigFile::System)).expect("the system ini is written");
        assert_eq!(system_copy.text.get("Engine.Game", "Count"), Some("9"), "a class loaded after the first write still reaches our copy");
        assert!(!system_copy.text.has_section("Engine.Slots") && !system_copy.text.has_section("Engine.Pawn"));
    }

    fn imported<L: LoaderRef>(vm: &mut Vm<L>, ty: &Type, detail: TypeDetail<'_>, text: &str, port: Port, start: Value) -> (Value, Option<String>) {
        let mut slot = start;
        let rest = vm.import_text(ty, detail, text, port, &mut slot).map(str::to_owned);
        (slot, rest)
    }

    #[test]
    fn config_text_imports_each_type_as_retail() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let plain = TypeDetail::default();
        let mut import = |ty: &Type, text: &str, port: Port, start: Value| imported(&mut vm, ty, plain, text, port, start);
        assert_eq!(import(&Type::Int, "12abc", Port::Plain, Value::Int(7)), (Value::Int(12), Some("abc".into())));
        assert_eq!(import(&Type::Int, " 5", Port::Plain, Value::Int(7)), (Value::Int(7), Some(" 5".into())));
        assert_eq!(import(&Type::Int, "+5", Port::Plain, Value::Int(7)), (Value::Int(7), Some("+5".into())));
        assert_eq!(import(&Type::Int, "1e3", Port::Plain, Value::Int(7)), (Value::Int(1), Some("e3".into())));
        assert_eq!(import(&Type::Float, "", Port::Plain, Value::Float(2.0)), (Value::Float(0.0), Some("".into())));
        assert_eq!(import(&Type::Float, " 1.5f,x", Port::Plain, Value::Float(2.0)), (Value::Float(1.5), Some(",x".into())));
        assert_eq!(import(&Type::Bool, "True;x", Port::Plain, Value::Bool(false)), (Value::Bool(true), Some(";x".into())));
        assert_eq!(import(&Type::Bool, "yes", Port::Plain, Value::Bool(false)), (Value::Bool(false), None));
        assert_eq!(import(&Type::Bool, " True", Port::Plain, Value::Bool(false)), (Value::Bool(false), None));
        assert_eq!(import(&Type::Byte, "300", Port::Plain, Value::Byte(1)), (Value::Byte(44), Some("".into())));
        assert_eq!(import(&Type::Byte, "x", Port::Plain, Value::Byte(1)), (Value::Byte(1), None));
        assert_eq!(import(&Type::Str, "  padded  ", Port::Plain, Value::Str("".into())), (Value::Str("  padded  ".into()), Some("  padded  ".into())));
        assert_eq!(import(&Type::Str, "\"a,b\",x", Port::Delimited, Value::Str("".into())), (Value::Str("a,b".into()), Some(",x".into())));
        assert_eq!(import(&Type::Str, "a.b", Port::Delimited, Value::Str("".into())), (Value::Str("a".into()), Some(".b".into())));
        assert_eq!(import(&Type::Name, "", Port::Plain, Value::Name(NameId(3))), (Value::Name(NameId::NONE), Some("".into())));
        let long = "A".repeat(1100);
        assert_eq!(import(&Type::Name, &long, Port::Plain, Value::Name(NameId::NONE)), (Value::Name(NameId::NONE), None));
        let bandit = vm.intern("Bandit");
        assert_eq!(imported(&mut vm, &Type::Name, plain, "Bandit #2", Port::Plain, Value::Name(NameId::NONE)), (Value::Name(bandit), Some(" #2".into())));
        let pkg = vm.intern("Pkg");
        assert_eq!(imported(&mut vm, &Type::Name, plain, "Pkg.Thing", Port::Plain, Value::Name(NameId::NONE)), (Value::Name(pkg), Some(".Thing".into())));
        let names: Vec<String> = ["MRL_Low", "MRL_High"].map(str::to_owned).into();
        let levels = TypeDetail { enum_names: Some(names.as_slice()), class: None };
        let mut level = |text: &str| imported(&mut vm, &Type::Byte, levels, text, Port::Plain, Value::Byte(0));
        assert_eq!(level("MRL_High"), (Value::Byte(1), Some("".into())));
        assert_eq!(level("mrl_high,x"), (Value::Byte(1), Some(",x".into())));
        assert_eq!(level("1"), (Value::Byte(0), None));
    }

    fn item_layout() -> std::sync::Arc<StructLayout> {
        let field = |name: &str, ty: Type, array_dim: u32, flags: u32| FieldLayout { name: name.into(), array_dim, flags, ty };
        let fields = vec![
            field("R", Type::Byte, 1, 0),
            field("G", Type::Byte, 1, 0),
            field("Text", Type::Str, 3, 0),
            field("Hidden", Type::Int, 1, CPF_TRANSIENT),
            field("Shown", Type::Int, 1, CPF_TRANSIENT | CPF_EDIT),
        ];
        std::sync::Arc::new(StructLayout::new("Item".into(), fields, 0, None))
    }

    fn item(r: u8, g: u8, text: [&str; 3], hidden: i32, shown: i32) -> Value {
        let text = Value::Array(text.iter().map(|text| Value::Str((*text).into())).collect());
        Value::Struct(vec![Value::Byte(r), Value::Byte(g), text, Value::Int(hidden), Value::Int(shown)])
    }

    #[test]
    fn a_struct_imports_into_its_current_members_and_keeps_what_it_read_before_a_break() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let ty = Type::Struct(item_layout());
        let start = item(1, 2, ["a", "b", "c"], 5, 6);
        let mut import = |text: &str| imported(&mut vm, &ty, TypeDetail::default(), text, Port::Plain, start.clone());
        assert_eq!(import("(R=255)"), (item(255, 2, ["a", "b", "c"], 5, 6), Some("".into())));
        assert_eq!(import("(R=9, G=8)"), (item(9, 2, ["a", "b", "c"], 5, 6), Some("".into())));
        assert_eq!(import("(Text[0]=\"eng\",Text[1]=\"rus\",Text[2]=\"cut"), (item(1, 2, ["eng", "rus", "c"], 5, 6), None));
        assert_eq!(import("(Hidden=1,Shown=2)"), (item(1, 2, ["a", "b", "c"], 5, 2), Some("".into())));
        assert_eq!(import("(Text[3]=\"x\",Odd=(1,2),R=3)tail"), (item(3, 2, ["a", "b", "c"], 5, 6), Some("tail".into())));
        assert_eq!(import("R=1"), (start.clone(), None));
        assert_eq!(import("(R=1"), (item(1, 2, ["a", "b", "c"], 5, 6), None));
        assert_eq!(import("(R=7,G=x)"), (item(7, 2, ["a", "b", "c"], 5, 6), None));
    }

    #[test]
    fn export_writes_enum_names_ported_members_and_each_element() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let vm = Vm::new(&loader);
        let layout = item_layout();
        assert_eq!(vm.export_text(&layout, &item(1, 2, ["a", "b", "c"], 5, 6), None), "(R=1,G=2,Text[0]=\"a\",Text[1]=\"b\",Text[2]=\"c\",Shown=6)");
        let names: Vec<String> = ["MRL_Low", "MRL_High"].map(str::to_owned).into();
        assert_eq!(vm.item_text(&Type::Byte, Some(&names), &Value::Byte(1), Port::Plain, None), "MRL_High");
        assert_eq!(vm.item_text(&Type::Byte, Some(&names), &Value::Byte(5), Port::Plain, None), "(INVALID)");
        let list = Value::Array(vec![Value::Byte(0), Value::Byte(1)]);
        assert_eq!(vm.item_text(&Type::Array(Box::new(Type::Byte)), Some(&names), &list, Port::Plain, None), "(MRL_Low,MRL_High)");
        assert_eq!(vm.item_text(&Type::Str, None, &Value::Str("a b".into()), Port::Plain, None), "a b");
    }

    #[test]
    fn a_class_value_must_name_a_class_under_the_required_parent() {
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.class("Pawn", Some(actor));
        package.class("Other", None);
        let mut vm = fixture_vm(&package, "config-class-import");
        let pawn = vm.find_class("Fixture", "Pawn").unwrap();
        let pawn = Value::Object(Some(vm.class_object(pawn)));
        let actors = ObjectClass { class: NAME_CLASS.into(), meta_class: Some("Actor".into()), travel_actor: false };
        let classes = TypeDetail { enum_names: None, class: Some(&actors) };
        let mut import = |text: &str, start: Value| imported(&mut vm, &Type::Class, classes, text, Port::Plain, start);
        assert_eq!(import("Class'Fixture.Pawn'", Value::Object(None)), (pawn.clone(), Some("".into())));
        assert_eq!(import("Fixture.Pawn)x", Value::Object(None)), (pawn.clone(), Some("x".into())));
        assert_eq!(import("Class'Fixture.Other'", pawn.clone()), (Value::Object(None), Some("".into())));
        assert_eq!(import("Nowhere'Fixture.Pawn'", pawn.clone()), (pawn.clone(), None));
        let textures = ObjectClass { class: "Texture".into(), meta_class: None, travel_actor: false };
        let detail = TypeDetail { enum_names: None, class: Some(&textures) };
        assert_eq!(imported(&mut vm, &Type::Object, detail, "Fixture.Pawn", Port::Plain, pawn.clone()), (Value::Object(None), None));
        let field = |name: &str, ty: Type| FieldLayout { name: name.into(), array_dim: 1, flags: 0, ty };
        let pair = std::sync::Arc::new(StructLayout::new("Pair".into(), vec![field("A", Type::Object), field("B", Type::Int)], 0, None));
        let start = Value::Struct(vec![Value::Object(None), Value::Int(7)]);
        let after_path = imported(&mut vm, &Type::Struct(pair), TypeDetail::default(), "(A=Fixture.Pawn,B=2)", Port::Plain, start);
        assert_eq!(after_path, (Value::Struct(vec![pawn.clone(), Value::Int(7)]), None));
        let list = imported(&mut vm, &Type::Array(Box::new(Type::Object)), TypeDetail::default(), "(Fixture.Pawn,Fixture.Pawn)", Port::Plain, Value::Array(Vec::new()));
        assert_eq!(list, (Value::Array(vec![pawn]), None));
    }

    #[test]
    fn a_reference_to_a_class_only_native_code_declares_is_found_loaded_and_saved() {
        use p2_test_package::PropertyType;
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let sound = package.import("Engine", (NAME_CORE, NAME_CLASS), "Sound");
        package.object(sound, "Line");
        let class = package.class("Thing", None);
        package.class_flags(class, CLASS_CONFIG);
        package.property(class, "Song", PropertyType::ObjectOf(sound), super::CPF_CONFIG);
        let mut vm = fixture_vm(&package, "config-native-class");
        let mut import = |text: &str| imported(&mut vm, &Type::Object, TypeDetail::default(), text, Port::Plain, Value::Int(1));
        let (Value::Object(Some(line)), Some(rest)) = import("Sound'Fixture.Line'") else { panic!("no sound") };
        assert_eq!(rest, "");
        assert_eq!(import("Engine.Sound'Fixture.Line'"), (Value::Object(Some(line)), Some("".into())));
        assert_eq!(import("Core.Sound'Fixture.Line'"), (Value::Int(1), None));
        assert_eq!(vm.store.name(vm.store.object(line).class_name), "Sound");
        vm.add_config("System", Ini::parse("[Fixture.Thing]\nSong=Sound'Fixture.Line'\n"));
        let class = vm.find_class("Fixture", "Thing").unwrap();
        assert_eq!(vm.store.default_value(class, "Song"), Some(Value::Object(Some(line))));
        let object = vm.new_object(class, None);
        vm.call_native("StaticSaveConfig", Some(object), &mut []).unwrap();
        let saved = system_written(&mut vm);
        assert_eq!(saved.get("Fixture.Thing", "Song"), Some("Sound'Fixture.Line'"));
        let mut restarted = fixture_vm(&package, "config-native-class");
        restarted.add_config("System", saved);
        let class = restarted.find_class("Fixture", "Thing").unwrap();
        let Some(Value::Object(Some(song))) = restarted.store.default_value(class, "Song") else { panic!("no song") };
        assert_eq!(restarted.store.object(song).path, "Fixture.Line");
    }

    fn stat_fixture(package: &mut p2_test_package::PackageBuilder) -> i32 {
        use p2_test_package::PropertyType;
        let stat = package.enumeration("EStat", &["STAT_None", "STAT_Kills"]);
        let entry = package.struct_type("Entry");
        package.property(entry, "Kind", PropertyType::Enum(stat), 0);
        package.int_property(entry, "Value", 0);
        let class = package.class("Thing", None);
        package.class_flags(class, CLASS_CONFIG);
        package.property(class, "Level", PropertyType::Enum(stat), super::CPF_CONFIG);
        package.array_property(class, "Levels", PropertyType::Enum(stat), super::CPF_CONFIG);
        package.property(class, "Stat", PropertyType::Struct(entry), super::CPF_CONFIG);
        package.array_property(class, "Stats", PropertyType::Struct(entry), super::CPF_CONFIG);
        class
    }

    #[test]
    fn enums_by_name_and_empty_static_elements_load_as_retail() {
        use p2_test_package::PropertyType;
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        let class = stat_fixture(&mut package);
        let names = package.property(class, "Names", PropertyType::Str, super::CPF_CONFIG);
        package.array_dim(names, 3);
        let speeds = package.property(class, "Speeds", PropertyType::Float, super::CPF_CONFIG);
        package.array_dim(speeds, 2);
        let counts = package.int_property(class, "Counts", super::CPF_CONFIG);
        package.array_dim(counts, 2);
        let mut vm = fixture_vm(&package, "config-enums-static");
        vm.add_config("System", Ini::parse("[Engine.Thing]\nLevel=stat_kills\nLevels=STAT_Kills\nLevels=1\nStat=(Kind=STAT_Kills,Value=2)\nNames[1]=b\nSpeeds[1]=2.5\nCounts[1]=4\n"));
        let class = vm.find_class("Engine", "Thing").unwrap();
        let get = |vm: &Vm<_>, name: &str| vm.store.default_value(class, name);
        let strings = |texts: [&str; 3]| Some(Value::Array(texts.iter().map(|text| Value::Str((*text).into())).collect()));
        assert_eq!(get(&vm, "Level"), Some(Value::Byte(1)));
        assert_eq!(get(&vm, "Levels"), Some(Value::Array(vec![Value::Byte(1), Value::Byte(0)])));
        assert_eq!(get(&vm, "Stat"), Some(Value::Struct(vec![Value::Byte(1), Value::Int(2)])));
        assert_eq!(get(&vm, "Names"), strings(["", "b", ""]));
        assert_eq!(get(&vm, "Speeds"), Some(Value::Array(vec![Value::Float(0.0), Value::Float(2.5)])));
        vm.add_config("System", Ini::parse("[Engine.Thing]\nLevel=STAT_None\n"));
        vm.reset_config(class).unwrap();
        assert_eq!([get(&vm, "Level"), get(&vm, "Levels")], [Some(Value::Byte(0)), Some(Value::Array(Vec::new()))]);
        vm.add_config("System", Ini::parse("[Engine.Thing]\nNames[1]=\nSpeeds[1]=\nCounts[1]=\n"));
        vm.reset_config(class).unwrap();
        assert_eq!(get(&vm, "Names"), strings(["", "", ""]));
        assert_eq!(get(&vm, "Speeds"), Some(Value::Array(vec![Value::Float(0.0), Value::Float(0.0)])));
        assert_eq!(get(&vm, "Counts"), Some(Value::Array(vec![Value::Int(0), Value::Int(4)])));
    }

    #[test]
    fn enum_numbers_and_bare_paths_earlier_builds_saved_are_rewritten_as_retail_text() {
        use p2_test_package::PropertyType;
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        let class = stat_fixture(&mut package);
        package.property(class, "Target", PropertyType::Object, super::CPF_CONFIG);
        let mut vm = fixture_vm(&package, "config-saved-migration");
        std::fs::write(vm.loader.system_dir().join(super::SYSTEM_INI), "[Engine.Thing]\nStat=(Kind=1,Value=5)\nLevel=2\n").unwrap();
        let legacy = Ini::parse("[Engine.Thing]\nLevel=1\nLevels=1\nLevels=STAT_None\nStats=(Kind=1,Value=2)\nStats=(Kind=STAT_None,Value=3)\nTarget=Engine.Thing\n");
        vm.set_config_files(ConfigFiles { legacy, ..ConfigFiles::default() });
        let class = vm.find_class("Engine", "Thing").unwrap();
        let thing = Value::Object(Some(vm.class_object(class)));
        let get = |vm: &Vm<_>, name: &str| vm.store.default_value(class, name);
        let stat = |kind: u8, value: i32| Value::Struct(vec![Value::Byte(kind), Value::Int(value)]);
        assert_eq!(get(&vm, "Stat"), Some(stat(0, 0)));
        assert_eq!(get(&vm, "Level"), Some(Value::Byte(1)));
        assert_eq!(get(&vm, "Levels"), Some(Value::Array(vec![Value::Byte(1), Value::Byte(0)])));
        assert_eq!(get(&vm, "Stats"), Some(Value::Array(vec![stat(1, 2), stat(0, 3)])));
        assert_eq!(get(&vm, "Target"), Some(thing));
        let saved = system_written(&mut vm);
        let saved = |key: &str| saved.get_all("Engine.Thing", key).map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(saved("Level"), ["STAT_Kills"]);
        assert_eq!(saved("Levels"), ["STAT_Kills", "STAT_None"]);
        assert_eq!(saved("Stats"), ["(Kind=STAT_Kills,Value=2)", "(Kind=STAT_None,Value=3)"]);
        assert_eq!(saved("Target"), ["Class'Engine.Thing'"]);
        assert_eq!(vm.config_value(ConfigFile::System, "Engine.Thing", "Stat").as_deref(), Some("(Kind=1,Value=5)"));
    }

    #[test]
    fn config_values_load_and_save_as_retail_text() {
        use super::CPF_CONFIG;
        use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Engine");
        let color = package.struct_type("Color");
        for member in ["R", "G"] {
            package.property(color, member, PropertyType::Byte, 0);
        }
        let class = package.class("Thing", None);
        package.class_flags(class, CLASS_CONFIG);
        package.int_property(class, "Count", CPF_CONFIG);
        for (name, ty) in [("Speed", PropertyType::Float), ("bOn", PropertyType::Bool), ("Tag", PropertyType::Name), ("Msg", PropertyType::Str), ("Long", PropertyType::Str), ("Target", PropertyType::Object), ("Tint", PropertyType::Struct(color))] {
            package.property(class, name, ty, CPF_CONFIG);
        }
        package.array_property(class, "Items", PropertyType::Int, CPF_CONFIG);
        package.default_int(class, "Count", 7);
        package.default_value(class, "Speed", DefaultValue::Float(1.5));
        package.default_value(class, "bOn", DefaultValue::Bool(true));
        let mut vm = fixture_vm(&package, "config-retail-text");
        let long = "x".repeat(1100);
        let system = format!("[Engine.Thing]\nCount= 5\nSpeed=\nbOn=yes\nTag=Bandit #2\nMsg=Say \"hi\"\nLong={long}\nTarget=Class'Engine.Thing'\nItems=1\nItems=x\nTint=(R=1,G=2)\n");
        vm.add_config("System", Ini::parse(&system));
        let class = vm.find_class("Engine", "Thing").unwrap();
        let thing = Value::Object(Some(vm.class_object(class)));
        let bandit = vm.intern("Bandit");
        let get = |vm: &Vm<_>, name: &str| vm.store.default_value(class, name);
        assert_eq!(get(&vm, "Count"), Some(Value::Int(7)));
        assert_eq!(get(&vm, "Speed"), Some(Value::Float(0.0)));
        assert_eq!(get(&vm, "bOn"), Some(Value::Bool(true)));
        assert_eq!(get(&vm, "Tag"), Some(Value::Name(bandit)));
        assert_eq!(get(&vm, "Msg"), Some(Value::Str("Say \"hi\"".into())));
        assert_eq!(get(&vm, "Long"), Some(Value::Str(long[..1023].into())));
        assert_eq!(get(&vm, "Target"), Some(thing));
        assert_eq!(get(&vm, "Items"), Some(Value::Array(vec![Value::Int(1), Value::Int(0)])));
        assert_eq!(get(&vm, "Tint"), Some(Value::Struct(vec![Value::Byte(1), Value::Byte(2)])));
        let object = vm.new_object(class, None);
        vm.call_native("StaticSaveConfig", Some(object), &mut []).unwrap();
        let saved = system_written(&mut vm);
        let saved = |key: &str| saved.get("Engine.Thing", key).map(str::to_owned);
        assert_eq!([saved("Target"), saved("Tint"), saved("Msg")], [Some("Class'Engine.Thing'".into()), Some("(R=1,G=2)".into()), Some("Say \"hi\"".into())]);
    }

    #[test]
    fn a_bare_object_path_is_found_only_among_objects_of_the_property_class() {
        use p2_test_package::PropertyType;
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        let actor = package.class("Actor", None);
        let class = package.class("Thing", None);
        package.class_flags(class, CLASS_CONFIG);
        package.property(class, "Any", PropertyType::Object, super::CPF_CONFIG);
        package.property(class, "One", PropertyType::ObjectOf(actor), super::CPF_CONFIG);
        package.array_property(class, "Many", PropertyType::ObjectOf(actor), super::CPF_CONFIG);
        let mut vm = fixture_vm(&package, "config-object-class");
        vm.add_config("System", Ini::parse("[Engine.Thing]
Any=Engine.Thing
One=Engine.Thing
Many=Engine.Thing
"));
        let class = vm.find_class("Engine", "Thing").unwrap();
        let thing = Value::Object(Some(vm.class_object(class)));
        let values = ["Any", "One", "Many"].map(|name| vm.store.default_value(class, name));
        assert_eq!(values, [Some(thing), Some(Value::Object(None)), Some(Value::Array(vec![Value::Object(None)]))]);
    }

    #[test]
    fn a_config_array_empties_when_its_section_lacks_the_key_and_stays_without_the_section() {
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        let class = package.class("Thing", None);
        package.class_flags(class, CLASS_CONFIG);
        package.array_property(class, "Items", p2_test_package::PropertyType::Int, super::CPF_CONFIG);
        package.int_property(class, "Count", super::CPF_CONFIG);
        let mut vm = fixture_vm(&package, "config-array-section");
        vm.add_config("System", Ini::parse("[Engine.Thing]\nItems=3\nCount=4\n"));
        let class = vm.find_class("Engine", "Thing").unwrap();
        let reload = |vm: &mut Vm<_>, text: &str| {
            vm.add_config("System", Ini::parse(text));
            vm.reset_config(class).unwrap();
            [vm.store.default_value(class, "Items"), vm.store.default_value(class, "Count")]
        };
        assert_eq!(reload(&mut vm, "[Other]\nItems=9\n"), [Some(Value::Array(vec![Value::Int(3)])), Some(Value::Int(4))]);
        assert_eq!(reload(&mut vm, "[Engine.Thing]\n"), [Some(Value::Array(Vec::new())), Some(Value::Int(4))]);
    }

    #[test]
    fn a_config_name_reads_its_ini_from_the_system_folder() {
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        package.class("Actor", None);
        let dir = package.write_to_temp("config-named-ini").unwrap();
        std::fs::write(dir.join("SavedGameInfo.ini"), "[FPSGame.SlotInfoMgr]
Slots=(Name=\"A\")
").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        assert_eq!(vm.config_file("SavedGameInfo").ini.get("FPSGame.SlotInfoMgr", "Slots"), Some("(Name=\"A\")"));
        assert_eq!(vm.config_file("Missing").ini.to_text(), "");
    }

    #[test]
    fn a_duplicated_key_binds_and_sets_its_last_line() {
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        let class = package.class("Thing", None);
        package.class_flags(class, CLASS_CONFIG);
        package.int_property(class, "Count", super::CPF_CONFIG);
        let dir = package.write_to_temp("config-last-line").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        vm.add_config("System", Ini::parse("[Engine.Thing]\nCount=1\nCount=2\n"));
        let class = vm.find_class("Engine", "Thing").unwrap();
        assert_eq!(vm.store.default_value(class, "Count"), Some(Value::Int(2)));
        vm.set_config_string("System", "Engine.Thing", "Count", "3");
        assert_eq!(vm.config_value(ConfigFile::System, "Engine.Thing", "Count").as_deref(), Some("3"));
        assert_eq!(vm.config_values(ConfigFile::System, "Engine.Thing", "Count").collect::<Vec<_>>(), ["1", "3"]);
    }

    #[test]
    fn splits_outside_brackets_and_quotes() {
        assert_eq!(split_top_level("X=1,V=(A=2,B=3),S=\"p,q\""), ["X=1", "V=(A=2,B=3)", "S=\"p,q\""]);
        let fields: Vec<_> = tuple_fields(" (Name=A.B, Desc=\"p,q\",V=(C=1,D=2),bare)").collect();
        assert_eq!(fields, [("Name", "A.B"), ("Desc", "p,q"), ("V", "(C=1,D=2)")]);
    }

    #[test]
    fn imports_lists_in_brackets() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let text = Type::Array(Box::new(Type::Str));
        let strings = |items: &[&str]| Value::Array(items.iter().map(|item| Value::Str((*item).into())).collect());
        assert_eq!(vm.import(&text, r#"("a,b","(c)")"#), Some(strings(&["a,b", "(c)"])));
        assert_eq!(vm.import(&text, "()"), Some(strings(&[])));
        let numbers = Type::Array(Box::new(Type::Int));
        assert_eq!(vm.import(&numbers, "(3,,)"), Some(Value::Array(vec![Value::Int(3), Value::Int(0)])));
        assert_eq!(vm.import(&numbers, "3"), None);
        let nested = Type::Array(Box::new(numbers));
        assert_eq!(vm.import(&nested, "((1),())"), Some(Value::Array(vec![Value::Array(vec![Value::Int(1)]), Value::Array(Vec::new())])));
    }

    #[test]
    fn imports_an_object_with_the_class_written() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let Some(Value::Object(Some(sound))) = vm.import(&Type::Object, "Sound'Pack.Line'") else { panic!("no object") };
        assert_eq!(vm.store.object(sound).path, "Pack.Line");
        assert_eq!(vm.store.name(vm.store.object(sound).class_name), "Sound");
    }

    #[test]
    fn default_player_options_fill_the_url() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.add_config("User", Ini::parse("[DefaultPlayer]\nName=Player\nClass=GameTypes.AWPostalDude\nteam=255\n"));
        let mut url = crate::TravelUrl::parse("?load=20?NAME=Bob#Telepad");
        vm.add_default_player_options(&mut url);
        assert_eq!(url.options, ["load=20", "NAME=Bob", "Class=GameTypes.AWPostalDude", "team=255"]);
        assert_eq!(url.portal, "Telepad");
    }

    #[test]
    fn save_config_without_script_class_saves_nothing() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let stub = vm.stub("Engine.Thing", "Object");
        for name in ["SaveConfig", "StaticSaveConfig"] {
            assert_eq!(vm.call_native(name, Some(stub), &mut []).unwrap(), None);
        }
        assert!(vm.take_changed_configs().is_empty());
    }

    #[test]
    fn rolloff_is_the_setting_and_one_when_not_above_zero() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        assert_eq!(vm.audio().rolloff, 1.0);
        vm.add_config("System", Ini::parse("[ALAudio.ALAudioSubsystem]
Rolloff=0.900000
"));
        assert_eq!(vm.audio().rolloff, 0.9);
        vm.add_config("System", Ini::parse("[ALAudio.ALAudioSubsystem]
Rolloff=0
"));
        assert_eq!(vm.audio().rolloff, 1.0);
    }

    #[test]
    fn music_volume_is_the_setting_unless_overridden() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.add_config("System", Ini::parse("[ALAudio.ALAudioSubsystem]
MusicVolume=0.1
"));
        let play = |vm: &mut Vm<&Loader>, override_volume: f32| {
            let handle = vm.call_native("PlayMusic", None, &mut [Value::Str("song.ogg".into()), Value::Float(0.0), Value::Float(override_volume)]);
            let volumes: Vec<f32> = vm
                .take_commands(|command| matches!(command, HostCommand::Music(_)))
                .filter_map(|command| if let HostCommand::Music(crate::MusicCommand::Play { volume, .. }) = command { Some(volume) } else { None })
                .collect();
            (handle.unwrap(), volumes)
        };
        assert_eq!(play(&mut vm, 0.0).1, [0.1]);
        assert_eq!(play(&mut vm, 0.5).1, [0.5]);
        assert_eq!(play(&mut vm, 3.0).1, [1.0]);
        vm.add_config("System", Ini::parse("[ALAudio.ALAudioSubsystem]
MusicVolume=0
"));
        assert_eq!(play(&mut vm, 0.0), (Some(Value::Int(0)), vec![]));
        let raise = |vm: &mut Vm<&Loader>| {
            vm.add_config("System", Ini::parse("[ALAudio.ALAudioSubsystem]
MusicVolume=0.5
"));
            vm.take_commands(|command| matches!(command, HostCommand::Music(_))).count()
        };
        assert_eq!(raise(&mut vm), 1);
        assert_eq!(raise(&mut vm), 0);
        assert_eq!(vm.call_native("ConsoleCommand", None, &mut [Value::Str("SOUND_REBOOT".into())]).unwrap(), Some(Value::Str(String::new().into())));
        let restarted: Vec<_> = vm.take_commands(|command| matches!(command, HostCommand::Music(_) | HostCommand::StopSounds(_))).collect();
        assert!(matches!(restarted.as_slice(), [HostCommand::StopSounds(_), HostCommand::Music(crate::MusicCommand::Play { .. })]));
    }

    #[test]
    fn a_key_set_from_the_controls_menu_is_bound_at_once_and_after_a_restart() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let user = Ini::parse("[Engine.Input]\nW=MoveForward\nSpace=Jump\n");
        let mut vm = Vm::new(&loader);
        vm.host.configs.enums.insert(crate::client::INPUT_KEYS.to_owned(), ["IK_W", "IK_Space"].map(str::to_owned).into());
        vm.add_config("User", user);
        vm.set_command("Input W Jump").unwrap();
        vm.set_command("input Space ").unwrap();
        assert_eq!((vm.key_binding("w"), vm.key_binding("space")), (Some("Jump"), None));
        let [saved] = <[_; 1]>::try_from(vm.take_changed_configs()).ok().expect("only the user ini is saved");
        assert_eq!(saved.file, Some(ConfigFile::User));
        let saved = saved.text;
        let mut restarted = Vm::new(&loader);
        restarted.add_config("User", saved);
        assert_eq!((restarted.key_binding("w"), restarted.key_binding("space")), (Some("Jump"), None));
    }

    #[test]
    fn screen_flashes_follow_the_client_section_and_are_off_without_the_key() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.add_config("System", Ini::parse("[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n"));
        assert!(!vm.host.configs.screen_flashes());
        vm.add_config("System", Ini::parse("[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n[WinDrv.WindowsClient]\nScreenFlashes=True\n"));
        assert!(vm.host.configs.screen_flashes());
    }

    #[test]
    fn video_menu_commands() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let system = "[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n\
                      [WinDrv.WindowsClient]\nBrightness=0.5\nStartupFullscreen=False\nFullscreenWindowed=True\n";
        vm.add_config("System", Ini::parse(system));
        let run = |vm: &mut Vm<&Loader>, command: &str| match vm.call_native("ConsoleCommand", None, &mut [Value::Str(command.into())]) {
            Ok(Some(Value::Str(answer))) => answer,
            other => panic!("{command}: {other:?}"),
        };
        assert_eq!(run(&mut vm, "get ini:Engine.Engine.ViewportManager Brightness"), "0.5".into());
        run(&mut vm, "set ini:Engine.Engine.ViewportManager Brightness 0.7");
        run(&mut vm, "Gamma 1.2");
        assert_eq!(run(&mut vm, "get ini:Engine.Engine.ViewportManager Brightness"), "0.7".into());
        let saved = system_written(&mut vm);
        assert_eq!((saved.get("WinDrv.WindowsClient", "Brightness"), saved.get("WinDrv.WindowsClient", "Gamma")), (Some("0.7"), Some("1.2")));
        assert!(vm.take_changed_configs().is_empty());
        assert_eq!(run(&mut vm, "GetFullScreen"), "False".into());
        run(&mut vm, "SetRes 1280x720x32f");
        assert_eq!(vm.take_commands(|command| matches!(command, HostCommand::Window(_))).collect::<Vec<_>>(), [HostCommand::Window(WindowRequest { size: Some([1280, 720]), fullscreen: true, borderless: true })]);
        assert_eq!(run(&mut vm, "get ini:Engine.Engine.ViewportManager FullscreenViewportY"), "720".into());
        run(&mut vm, "SetRes 1920x1080 - 16:9xF");
        assert_eq!(vm.take_commands(|command| matches!(command, HostCommand::Window(_))).collect::<Vec<_>>(), [HostCommand::Window(WindowRequest { size: Some([1920, 1080]), fullscreen: true, borderless: true })]);
        run(&mut vm, "ToggleFullScreen");
        assert_eq!(vm.take_commands(|command| matches!(command, HostCommand::Window(_))).collect::<Vec<_>>(), [HostCommand::Window(WindowRequest { size: None, fullscreen: false, borderless: true })]);
        assert_eq!(run(&mut vm, "GetFullScreen"), "False".into());
    }

    #[test]
    fn the_real_window_size_replaces_a_stale_one_in_the_ini() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let system = "[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n\
                      [WinDrv.WindowsClient]\nStartupFullscreen=True\nFullscreenViewportX=1024\nFullscreenViewportY=768\n";
        vm.add_config("System", Ini::parse(system));
        vm.note_viewport([2560, 1440]).expect("noted");
        assert_eq!([vm.viewport_setting("FullscreenViewportX"), vm.viewport_setting("FullscreenViewportY")], ["2560", "1440"]);
        assert_eq!(system_written(&mut vm).get("WinDrv.WindowsClient", "FullscreenViewportX"), Some("2560"));
        vm.note_viewport([2560, 1440]).expect("noted");
        assert!(vm.take_changed_configs().is_empty());
        vm.note_viewport([0, 0]).expect("noted");
        assert_eq!(vm.viewport_setting("FullscreenViewportY"), "1440");
    }

    fn fixture_vm(package: &p2_test_package::PackageBuilder, dir: &str) -> Vm<std::sync::Arc<Loader>> {
        let dir = package.write_to_temp(dir).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        Vm::new(std::sync::Arc::new(loader))
    }

    #[test]
    fn set_tells_each_live_actor_and_puts_a_mover_back_on_its_key() {
        use crate::classes;
        use p2_test_package::token::Token;
        use p2_test_package::{PackageBuilder, PropertyType, Script};
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let actor = package.class("Actor", None);
        package.property(actor, "Location", PropertyType::Struct(vector), 0);
        let edits = package.int_property(actor, "Edits", 0);
        let edited = package.function(actor, "PostEditChange", 0);
        package.script(edited, Script::new().token(Token::Let).token(Token::InstanceVariable).object(edits).token(Token::IntConst).int(1).token(Token::Return).token(Token::Nothing));
        let mover = package.class("Mover", Some(actor));
        package.property(mover, "KeyNum", PropertyType::Byte, 0);
        for name in ["BasePos", "OldPos"] {
            package.property(mover, name, PropertyType::Struct(vector), 0);
        }
        let mut vm = fixture_vm(&package, "set-post-edit-change");
        let (actor, mover) = (vm.find_class("Fixture", "Actor").unwrap(), vm.find_class("Fixture", "Mover").unwrap());
        let (plain, door) = (vm.new_object(actor, None), vm.new_object(mover, None));
        vm.store.set(door, classes::Actor::Location, Value::Vector([10.0, 0.0, 0.0].into()));
        vm.store.set(door, classes::Mover::OldPos, Value::Vector([4.0, 0.0, 0.0].into()));
        vm.set_command("Fixture.Mover KeyNum 9").unwrap();
        assert_eq!([plain, door].map(|object| vm.store.get(object, "Edits")), [Some(Value::Int(0)), Some(Value::Int(1))]);
        assert_eq!(vm.store.read_or(door, classes::Mover::KeyNum, 0_u8), 7);
        assert_eq!([classes::Mover::BasePos, classes::Actor::Location].map(|property| vm.store.vector(door, property)), [p2_math::Vector::new(6.0, 0.0, 0.0); 2]);
        assert_eq!(vm.store.default_value(mover, classes::Mover::KeyNum), Some(Value::Byte(9)));
    }

    #[test]
    fn set_casts_an_edited_projector_again_and_rebuilds_an_edited_fluid_grid() {
        use crate::{ProjectorEvent, classes};
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        let projector = package.class("Projector", Some(actor));
        package.int_property(projector, "MaxTraceDistance", 0);
        let fluid = package.class("FluidSurfaceInfo", Some(actor));
        for name in ["FluidXSize", "FluidYSize"] {
            package.int_property(fluid, name, 0);
        }
        let mut vm = fixture_vm(&package, "set-class-edits");
        let [projector, fluid] = ["Projector", "FluidSurfaceInfo"].map(|name| {
            let class = vm.find_class("Fixture", name).unwrap();
            vm.new_object(class, None)
        });
        vm.set_command("Fixture.Projector MaxTraceDistance 30").unwrap();
        let cast: Vec<ProjectorEvent> = vm.host.commands.iter().filter_map(|command| if let HostCommand::Projector(event) = command { Some(*event) } else { None }).collect();
        assert_eq!(cast, [ProjectorEvent::Detach(projector), ProjectorEvent::Attach(projector)]);
        vm.set_command("Fixture.FluidSurfaceInfo FluidXSize 300").unwrap();
        assert_eq!(vm.store.read_or(fluid, classes::FluidSurfaceInfo::FluidXSize, 0), 256);
        assert_eq!(vm.actor_fx.fluid_inits, [fluid]);
    }

    #[test]
    fn every_mode_change_after_the_first_window_tells_the_player_even_at_the_saved_size() {
        use p2_script::flags::CPF_PARM;
        use p2_test_package::token::Token;
        use p2_test_package::{PackageBuilder, PropertyType, Script};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("PlayerController", None);
        let width = package.int_property(class, "Width", 0);
        let changed = package.function(class, "ChangedResolution", 0);
        let new_x = package.int_property(changed, "NewX", CPF_PARM);
        package.int_property(changed, "NewY", CPF_PARM);
        package.property(changed, "bFullscreen", PropertyType::Bool, CPF_PARM);
        package.script(changed, Script::new().token(Token::Let).token(Token::InstanceVariable).object(width).token(Token::LocalVariable).object(new_x).token(Token::Return).token(Token::Nothing));
        let mut vm = fixture_vm(&package, "changed-resolution");
        let system = "[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\n\
                      [WinDrv.WindowsClient]\nStartupFullscreen=False\nWindowedViewportX=800\nWindowedViewportY=600\n";
        vm.add_config("System", Ini::parse(system));
        let class = vm.find_class("Fixture", "PlayerController").unwrap();
        let player = vm.new_object(class, None);
        vm.set_player(player).unwrap();
        vm.note_viewport([800, 600]).unwrap();
        assert_eq!(vm.store.get(player, "Width"), Some(Value::Int(0)));
        vm.note_viewport([1024, 768]).unwrap();
        assert_eq!(vm.store.get(player, "Width"), Some(Value::Int(1024)));
        vm.store.set(player, "Width", Value::Int(0));
        vm.set_res("1024x768w").unwrap();
        assert_eq!(vm.store.get(player, "Width"), Some(Value::Int(1024)));
    }

    fn system_value<L: LoaderRef>(vm: &Vm<L>, section: &str, key: &str) -> Option<String> {
        vm.config_value(ConfigFile::System, section, key)
    }

    #[test]
    fn a_save_reloads_every_subclass_from_its_own_ini_with_the_ancestor_sections_first() {
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        let base = package.class("Base", None);
        package.int_property(base, "Count", super::CPF_CONFIG);
        package.default_int(base, "Count", 1);
        let child = package.class("Child", Some(base));
        package.default_int(child, "Count", 5);
        let steps = package.class("Steps", Some(base));
        package.class_config(steps, "Steps");
        let late = package.class("Late", Some(base));
        package.default_int(late, "Count", 6);
        for class in [base, child, steps, late] {
            package.class_flags(class, CLASS_CONFIG);
        }
        let mut vm = fixture_vm(&package, "config-save-propagates");
        vm.add_config("Steps", Ini::parse("[Engine.Base]\nCount=9\n"));
        let [base, child, steps] = ["Base", "Child", "Steps"].map(|name| vm.find_class("Engine", name).unwrap());
        let count = |vm: &Vm<_>, class| vm.store.default_value(class, "Count");
        assert_eq!([count(&vm, child), count(&vm, steps)], [Some(Value::Int(5)), Some(Value::Int(1))]);
        let object = vm.new_object(base, None);
        vm.store.set(object, "Count", Value::Int(3));
        vm.call_native("SaveConfig", Some(object), &mut []).unwrap();
        assert_eq!(system_value(&vm, "Engine.Base", "Count").as_deref(), Some("3"));
        let late = vm.find_class("Engine", "Late").unwrap();
        assert_eq!([base, child, steps, late].map(|class| count(&vm, class)), [3, 3, 9, 3].map(|n| Some(Value::Int(n))));
    }

    #[test]
    fn reset_copies_the_default_ini_section_and_reloads_subclasses_and_each_object() {
        use p2_test_package::Script;
        use p2_test_package::token::Token;
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        let edits = package.int_property(actor, "Edits", 0);
        let edited = package.function(actor, "PostEditChange", 0);
        package.script(edited, Script::new().token(Token::Let).token(Token::InstanceVariable).object(edits).token(Token::IntConst).int(1).token(Token::Return).token(Token::Nothing));
        let base = package.class("Base", Some(actor));
        package.int_property(base, "Count", super::CPF_CONFIG);
        let child = package.class("Child", Some(base));
        package.default_int(child, "Count", 5);
        let saved = package.class("Saved", Some(actor));
        package.class_config(saved, "SavedGameInfo");
        package.int_property(saved, "Count", super::CPF_CONFIG);
        for class in [base, child, saved] {
            package.class_flags(class, CLASS_CONFIG);
        }
        let mut vm = fixture_vm(&package, "config-reset");
        std::fs::write(vm.loader.system_dir().join(p2_package::DEFAULT_INI), "[Fixture.Base]\nCount=2\n[Fixture.Saved]\nCount=4\n").unwrap();
        vm.add_config("System", Ini::parse("[Fixture.Base]\nCount=7\n"));
        let [base, child, saved] = ["Base", "Child", "Saved"].map(|name| vm.find_class("Fixture", name).unwrap());
        let objects = [base, child].map(|class| vm.new_object(class, None));
        vm.call_native("ResetConfig", Some(objects[0]), &mut []).unwrap();
        assert_eq!(system_value(&vm, "Fixture.Base", "Count").as_deref(), Some("2"));
        assert_eq!([base, child].map(|class| vm.store.default_value(class, "Count")), [2, 2].map(|n| Some(Value::Int(n))));
        let expected = [Some(Value::Int(2)), Some(Value::Int(1))];
        assert_eq!(objects.map(|object| [vm.store.get(object, "Count"), vm.store.get(object, "Edits")]), [expected.clone(), expected]);
        let other = vm.new_object(saved, None);
        vm.call_native("ResetConfig", Some(other), &mut []).unwrap();
        assert_eq!(vm.store.get(other, "Edits"), Some(Value::Int(0)));
    }

    #[test]
    fn console_set_and_get_find_a_bare_class_import_and_export_as_retail_and_save_the_whole_class() {
        use p2_test_package::PropertyType;
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let level = package.enumeration("ELevel", &["LEVEL_Low", "LEVEL_High"]);
        let color = package.struct_type("Color");
        for member in ["R", "G"] {
            package.property(color, member, PropertyType::Byte, 0);
        }
        let holder = package.class("Holder", None);
        package.int_property(holder, "Shared", super::CPF_CONFIG | super::CPF_GLOBAL_CONFIG);
        let dude = package.class("Dude", Some(holder));
        package.int_property(dude, "Count", super::CPF_CONFIG);
        package.property(dude, "Level", PropertyType::Enum(level), super::CPF_CONFIG);
        package.property(dude, "Tint", PropertyType::Struct(color), super::CPF_CONFIG);
        let names = package.property(dude, "Names", PropertyType::Str, super::CPF_CONFIG);
        package.array_dim(names, 2);
        package.int_property(dude, "Plain", 0);
        package.default_int(dude, "Count", 2);
        for class in [holder, dude] {
            package.class_flags(class, CLASS_CONFIG);
        }
        let mut vm = fixture_vm(&package, "console-set-get");
        let [holder, dude] = ["Holder", "Dude"].map(|name| vm.find_class("Fixture", name).unwrap());
        assert_eq!(vm.set_command("Dude Shared 4").unwrap(), "");
        assert_eq!([system_value(&vm, "Fixture.Holder", "Shared"), system_value(&vm, "Fixture.Dude", "Shared")], [Some("4".into()), None]);
        assert_eq!(vm.store.default_value(holder, "Shared"), Some(Value::Int(4)));
        assert_eq!(system_value(&vm, "Fixture.Dude", "Count").as_deref(), Some("2"));
        vm.set_command("\"Fixture.Dude\" Level LEVEL_High").unwrap();
        vm.set_command("Dude Tint (G=7)").unwrap();
        vm.set_command("Dude Names  two words").unwrap();
        assert_eq!(vm.store.default_value(dude, "Names"), Some(Value::Array(vec![Value::Str("two words".into()), Value::Str("".into())])));
        let get = |vm: &mut Vm<_>, query: &str| vm.get_command(query);
        assert_eq!(["Dude Level", "Dude Tint", "dude names", "Dude Plain"].map(|query| get(&mut vm, query)), ["LEVEL_High", "(R=0,G=7)", "two words", "0"]);
        assert_eq!(system_value(&vm, "Fixture.Dude", "Names[0]").as_deref(), Some("two words"));
        vm.take_changed_configs();
        vm.set_command("Dude Plain 3").unwrap();
        assert_eq!(system_written(&mut vm).get("Fixture.Dude", "Level"), Some("LEVEL_High"), "a property without config still saves the class");
        assert_eq!(vm.set_command("Nowhere Count 1").unwrap(), "Unrecognized class Nowhere");
        assert_eq!(get(&mut vm, "Dude Missing"), "Unrecognized property Missing");
        assert!(vm.take_changed_configs().is_empty());
    }

    #[test]
    fn a_per_object_config_lives_in_the_ini_of_its_outer_and_needs_the_class_config_flag() {
        use p2_test_package::PropertyType;
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let object = package.class("Object", None);
        package.property(object, "Outer", PropertyType::Object, 0);
        let browser = package.class("Browser", Some(object));
        package.class_flags(browser, CLASS_CONFIG | p2_script::flags::CLASS_PER_OBJECT_CONFIG);
        package.int_property(browser, "Count", super::CPF_CONFIG);
        package.default_int(browser, "Count", 1);
        let loose = package.class("Loose", Some(object));
        package.class_flags(loose, p2_script::flags::CLASS_PER_OBJECT_CONFIG);
        package.int_property(loose, "Count", super::CPF_CONFIG);
        package.default_int(loose, "Count", 1);
        let mut vm = fixture_vm(&package, "config-per-object-outer");
        vm.add_config("System", Ini::parse("[Mine]\nCount=3\n[Free]\nCount=4\n[Lone]\nCount=5\n"));
        vm.add_config("Menu", Ini::parse("[Mine]\nCount=5\n"));
        let [object, browser, loose] = ["Object", "Browser", "Loose"].map(|name| vm.find_class("Fixture", name).unwrap());
        let menu = vm.new_object(object, Some("Menu"));
        let mine = vm.allocate_object(browser, Some("Mine"));
        vm.store.set(mine, crate::classes::Object::Outer, Value::Object(Some(menu)));
        vm.load_made_object_config(mine, browser);
        let (free, lone) = (vm.new_object(browser, Some("Free")), vm.new_object(loose, Some("Lone")));
        assert_eq!([mine, free, lone].map(|object| vm.store.get(object, "Count")), [5, 4, 1].map(|n| Some(Value::Int(n))));
        vm.store.set(mine, "Count", Value::Int(8));
        vm.call_native("SaveConfig", Some(mine), &mut []).unwrap();
        let written = vm.take_changed_configs();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].text.get("Mine", "Count"), Some("8"));
        assert_eq!(written[0].file, None);
    }

    #[test]
    fn the_engine_classes_and_the_key_bind_section_follow_the_system_ini() {
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        let [engine, canvas] = ["GameEngine", "Canvas"].map(|name| package.class(name, None));
        package.class("MyEngine", Some(engine));
        package.class("MyCanvas", Some(canvas));
        let native_input = package.import("Engine", (NAME_CORE, NAME_CLASS), "Input");
        let mine = package.class("MyInput", Some(native_input));
        package.class("TheirInput", Some(mine));
        package.class("Unrelated", None);
        let mut vm = fixture_vm(&package, "engine-classes");
        vm.host.configs.enums.insert(crate::client::INPUT_KEYS.to_owned(), ["IK_None", "IK_W", "IK_X"].map(str::to_owned).into());
        let chosen = |vm: &mut Vm<_>| [EngineClass::GameEngine, EngineClass::Canvas, EngineClass::Input].map(|which| vm.engine_class(which).ok().map(|class| vm.full_class_name(class)));
        assert_eq!(chosen(&mut vm), [Some("Engine.GameEngine".to_owned()), Some("Engine.Canvas".to_owned()), None]);
        let binds = |vm: &Vm<_>| ["w", "x"].map(|key| vm.key_binding(key).map(str::to_owned));
        let user = "[Engine.Input]\nW=Fire\nX=Walk\n[Engine.MyInput]\nW=Jump\n[Engine.TheirInput]\nX=Run\n";
        vm.add_config("User", Ini::parse(user));
        assert_eq!(binds(&vm), [Some("Fire".to_owned()), Some("Walk".to_owned())]);
        vm.add_config("System", Ini::parse("[Engine.Engine]\nGameEngine=Engine.MyEngine\nCanvas=Engine.MyEngine\nInput=Engine.TheirInput\n"));
        assert_eq!(chosen(&mut vm), [Some("Engine.MyEngine".to_owned()), Some("Engine.Canvas".to_owned()), Some("Engine.TheirInput".to_owned())]);
        vm.add_config("User", Ini::parse(user));
        assert_eq!(binds(&vm), [Some("Jump".to_owned()), Some("Run".to_owned())]);
        assert_eq!(vm.set_command("Input W Duck").unwrap(), "");
        assert_eq!([INPUT_SECTION, "Engine.MyInput"].map(|section| vm.config_value(ConfigFile::User, section, "W")), [Some("Duck".to_owned()), Some("Jump".to_owned())]);
        assert_eq!((vm.get_command("Engine.Input W"), vm.key_binding("w")), ("Duck".to_owned(), Some("Duck")));
        vm.set_command("MyInput X Crouch").unwrap();
        assert_eq!((vm.config_value(ConfigFile::User, "Engine.MyInput", "X").as_deref(), vm.key_binding("x")), (Some("Crouch"), Some("Crouch")));
        assert_eq!(vm.set_command("input Foo Bar").unwrap(), format!("{UNRECOGNIZED_PROPERTY}Foo"));
        assert_eq!(vm.get_command("Unrelated W"), format!("{UNRECOGNIZED_PROPERTY}W"));
        assert_eq!(vm.config_value(ConfigFile::User, INPUT_SECTION, "Foo"), None);
    }

    #[test]
    fn a_class_only_native_code_declares_is_found_by_its_bare_name_and_needs_a_property() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.add_config("System", Ini::parse("[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\nLanguage=int\n[WinDrv.WindowsClient]\nBrightness=0.5\n"));
        assert_eq!(vm.get_command("WindowsClient Brightness"), "0.5");
        assert_eq!(vm.set_command("windowsclient Brightness 0.7").unwrap(), "");
        assert_eq!(system_value(&vm, "WinDrv.WindowsClient", "Brightness").as_deref(), Some("0.7"));
        assert_eq!(vm.set_command("ini:Engine.Engine.ViewportManager").unwrap(), UNRECOGNIZED_PROPERTY);
        assert_eq!(vm.get_command("int Brightness"), format!("{UNRECOGNIZED_CLASS}int"));
        assert_eq!(system_value(&vm, "WinDrv.WindowsClient", ""), None);
    }

    #[test]
    fn the_opengl_box_and_the_first_run_reset_write_the_system_ini_as_retail() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.add_config("System", Ini::parse("[Engine.Engine]\nRenderDevice=D3DDrv.D3DRenderDevice\n[FirstRun]\nFirstRun=5100\nFirstRun=5100\n"));
        let mut run = |command: &str| match vm.call_native("ConsoleCommand", None, &mut [Value::Str(command.into())]) {
            Ok(Some(Value::Str(answer))) => answer,
            other => panic!("{command}: {other:?}"),
        };
        assert_eq!(run("GETRENDERDEVICEOGL"), "0".into());
        run("SETRENDERDEVICEOGL 1");
        assert_eq!(run("getrenderdeviceogl"), "1".into());
        run("SetRenderDeviceOgl");
        assert_eq!(run("GETRENDERDEVICEOGL"), "0".into());
        run("ResetFirstRun");
        let saved = system_written(&mut vm);
        assert_eq!(saved.get("Engine.Engine", "RenderDevice"), Some("D3DDrv.D3DRenderDevice"));
        assert_eq!(saved.get_all("FirstRun", "FirstRun").collect::<Vec<_>>(), ["5100", "0"]);
    }

    #[test]
    fn localized_defaults_read_the_language_file_then_the_int_file() {
        use p2_test_package::PropertyType;
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let thing = package.class("Thing", None);
        package.class_flags(thing, crate::class_load::CLASS_LOCALIZED);
        for name in ["Title", "Hint"] {
            package.property(thing, name, PropertyType::Str, super::CPF_LOCALIZED);
        }
        let names = package.property(thing, "Names", PropertyType::Str, super::CPF_LOCALIZED);
        package.array_dim(names, 2);
        for name in ["Count", "Level"] {
            package.int_property(thing, name, super::CPF_LOCALIZED);
            package.default_int(thing, name, 2);
        }
        let plain = package.class("Plain", None);
        package.property(plain, "Title", PropertyType::Str, super::CPF_LOCALIZED);
        let dir = package.write_to_temp("localized-defaults").unwrap();
        std::fs::write(dir.join("Fixture.int"), "[Thing]\nTitle=Int title\nHint=Int hint\nNames[1]=Second\nCount=7\nLevel=7\n[Plain]\nTitle=Never\n").unwrap();
        std::fs::write(dir.join("Fixture.det"), "[Thing]\nTitle=Det title\nCount=\n").unwrap();
        let mut vm = fixture_vm(&package, "localized-defaults");
        vm.add_config("System", Ini::parse("[Engine.Engine]\nLanguage=det\n"));
        let [thing, plain] = ["Thing", "Plain"].map(|name| vm.find_class("Fixture", name).unwrap());
        let text = |text: &str| Some(Value::Str(text.into()));
        assert_eq!(["Title", "Hint"].map(|name| vm.store.default_value(thing, name)), [text("Det title"), text("Int hint")]);
        assert_eq!(vm.store.default_value(thing, "Names"), Some(Value::Array(vec![Value::Str("".into()), Value::Str("Second".into())])));
        assert_eq!(["Count", "Level"].map(|name| vm.store.default_value(thing, name)), [2, 7].map(|n| Some(Value::Int(n))), "an empty value keeps the default");
        assert_eq!(vm.store.default_value(plain, "Title"), text(""), "a class without the localized flag reads nothing");
    }

    #[test]
    fn a_subclass_in_another_package_keeps_its_parents_localized_values_unless_its_own_section_has_them() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut base = PackageBuilder::new("Base");
        let parent = base.class("Parent", None);
        base.class_flags(parent, crate::class_load::CLASS_LOCALIZED);
        for name in ["Title", "Hint"] {
            base.property(parent, name, PropertyType::Str, super::CPF_LOCALIZED);
        }
        let dir = base.write_to_temp("localized-inherited").unwrap();
        let mut package = PackageBuilder::new("Fixture");
        let parent = package.import("Base", (NAME_CORE, NAME_CLASS), "Parent");
        let child = package.class("Child", Some(parent));
        package.class_flags(child, crate::class_load::CLASS_LOCALIZED);
        std::fs::write(dir.join("Base.int"), "[Parent]\nTitle=Parent title\nHint=Parent hint\n").unwrap();
        std::fs::write(dir.join("Fixture.int"), "[Child]\nHint=Child hint\n").unwrap();
        let mut vm = fixture_vm(&package, "localized-inherited");
        let [parent, child] = [("Base", "Parent"), ("Fixture", "Child")].map(|(package, name)| vm.find_class(package, name).unwrap());
        let values = |class| ["Title", "Hint"].map(|name| vm.store.default_value(class, name));
        let text = |text: &str| Some(Value::Str(text.into()));
        assert_eq!(values(child), [text("Parent title"), text("Child hint")]);
        assert_eq!(values(parent), [text("Parent title"), text("Parent hint")]);
    }

    #[test]
    fn a_per_object_instance_reads_its_own_section_of_its_outers_file() {
        use p2_test_package::PropertyType;
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let object = package.class("Object", None);
        package.property(object, "Outer", PropertyType::Object, 0);
        let entry = package.class("Entry", Some(object));
        package.class_flags(entry, p2_script::flags::CLASS_PER_OBJECT_CONFIG | crate::class_load::CLASS_LOCALIZED);
        package.property(entry, "Caption", PropertyType::Str, super::CPF_LOCALIZED);
        let dir = package.write_to_temp("localized-per-object").unwrap();
        std::fs::write(dir.join("Fixture.int"), "[Entry]\nCaption=Class caption\n").unwrap();
        std::fs::write(dir.join("Menu.int"), "[Mine]\nCaption=Mine caption\n").unwrap();
        let mut vm = fixture_vm(&package, "localized-per-object");
        let [object, entry] = ["Object", "Entry"].map(|name| vm.find_class("Fixture", name).unwrap());
        let menu = vm.new_object(object, Some("Menu"));
        let mine = vm.allocate_object(entry, Some("Mine"));
        vm.store.set(mine, crate::classes::Object::Outer, Value::Object(Some(menu)));
        vm.load_made_object_config(mine, entry);
        assert_eq!([vm.store.get(mine, "Caption"), vm.store.default_value(entry, "Caption")], ["Mine caption", "Class caption"].map(|text| Some(Value::Str(text.into()))));
    }

    #[test]
    fn a_per_object_instance_reads_its_config_then_its_localized_values() {
        use p2_test_package::PropertyType;
        let mut package = p2_test_package::PackageBuilder::new("Fixture");
        let object = package.class("Object", None);
        package.property(object, "Outer", PropertyType::Object, 0);
        let both = package.class("Both", Some(object));
        package.class_flags(both, CLASS_CONFIG | p2_script::flags::CLASS_PER_OBJECT_CONFIG | crate::class_load::CLASS_LOCALIZED);
        package.int_property(both, "Count", super::CPF_CONFIG);
        package.property(both, "Caption", PropertyType::Str, super::CPF_CONFIG | super::CPF_LOCALIZED);
        let dir = package.write_to_temp("localized-after-config").unwrap();
        std::fs::write(dir.join("Menu.int"), "[Mine]\nCaption=Localized caption\n").unwrap();
        let mut vm = fixture_vm(&package, "localized-after-config");
        vm.add_config("Menu", Ini::parse("[Mine]\nCount=5\nCaption=Config caption\n"));
        let [object, both] = ["Object", "Both"].map(|name| vm.find_class("Fixture", name).unwrap());
        let menu = vm.new_object(object, Some("Menu"));
        let mine = vm.allocate_object(both, Some("Mine"));
        vm.store.set(mine, crate::classes::Object::Outer, Value::Object(Some(menu)));
        vm.load_made_object_config(mine, both);
        assert_eq!([vm.store.get(mine, "Count"), vm.store.get(mine, "Caption")], [Some(Value::Int(5)), Some(Value::Str("Localized caption".into()))]);
    }
}
