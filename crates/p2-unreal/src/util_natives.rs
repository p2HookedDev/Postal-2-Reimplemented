use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use p2_package::{Ini, MAP_EXTENSION, NAME_CLASS, file_bytes, file_text};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::config::ConfigFile;
use crate::input::INPUT_SECTION;
use crate::native_id::group;
use crate::interp::float;
use crate::natives::{bool_arg, float_arg, int_arg, set_out, str_arg, text_arg};
use crate::{Error, LoaderRef, NameId, ObjectId, PropertyName, Value, Vm};
use crate::classes;

#[cfg(test)]
mod file_log;
#[cfg(test)]
mod maps;

const INTERNATIONAL: &str = "int";
const ENGINE_SECTION: &str = "Engine.Engine";
const LANGUAGE_KEY: &str = "Language";
const MAP_FILE_SUFFIX: &str = ".fuk";
pub(crate) const DEFAULT_PLAYER_SECTION: &str = "DefaultPlayer";
const LINE_END: &[u8] = b"\r\n";
const PUBLIC_SECTION: &str = "Public";
const OBJECT_KEY: &str = "Object";
const CORE_PACKAGE: &str = "Core";
const WILDCARD_EXTENSION: &str = "*.";
const NOT_LANGUAGES: [&str; 3] = ["dll", "u", "ilk"];
const LANGUAGE_CLASS: &str = "Core.Language";
const TEXTURE_CLASS: &str = "Texture";
const OPEN_ARCHIVE: i32 = 1;

static INI_CACHE: Mutex<BTreeMap<PathBuf, Option<Arc<Ini>>>> = Mutex::new(BTreeMap::new());
static REGISTRY_CACHE: Mutex<BTreeMap<(PathBuf, Vec<String>, String), Arc<[RegistryEntry]>>> = Mutex::new(BTreeMap::new());
static CLIPBOARD: Mutex<String> = Mutex::new(String::new());

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RegistryEntry {
    name: String,
    class: String,
    meta_class: String,
    description: String,
}

fn load_ini(path: &Path) -> Option<Arc<Ini>> {
    let mut cache = INI_CACHE.lock().ok()?;
    if let Some(ini) = cache.get(path) {
        return ini.clone();
    }
    let ini = std::fs::read(path).ok().map(|bytes| Arc::new(Ini::from_bytes(&bytes)));
    cache.insert(path.to_path_buf(), ini.clone());
    ini
}

fn registry_entry(value: &str) -> RegistryEntry {
    let value = value.strip_prefix('(').unwrap_or(value);
    let value = value.strip_suffix(')').unwrap_or(value);
    let lower = value.to_ascii_lowercase();
    let field = |key: &str| {
        let Some(at) = lower.find(&key.to_ascii_lowercase()) else { return String::new() };
        let rest = &value[at + key.len()..];
        match rest.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next(),
            None => rest.split([' ', '\t', '\r', '\n', ',']).next(),
        }
        .unwrap_or_default()
        .to_owned()
    };
    RegistryEntry { name: field("Name="), class: field("Class="), meta_class: field("MetaClass="), description: field("Description=") }
}

fn subtitle_index(tags: Option<&Value>, tag: &str) -> Option<i32> {
    let Some(Value::Array(tags)) = tags else { return None };
    if tag.is_empty() {
        return None;
    }
    let index = tags.iter().position(|t| matches!(t, Value::Str(t) if t.eq_ignore_ascii_case(tag)))?;
    i32::try_from(index).ok()
}

#[derive(Debug, Default)]
pub(crate) struct SubtitleSounds {
    manager: Option<ObjectId>,
    by_path: FxHashMap<String, (usize, ObjectId)>,
}

const SUBTITLE_DELAY: f32 = 0.3;

fn subtitle_member(entry: &Value, member: usize) -> Option<&Value> {
    let Value::Struct(members) = entry else { return None };
    members.get(member)
}

fn has_expired(entry: &Value, time: usize, now: f32) -> bool {
    subtitle_member(entry, time).is_some_and(|time| float(time) < now)
}

fn take_expired(entries: &mut Vec<Value>, time: usize, now: f32) -> Vec<Value> {
    let (mut expired, mut at) = (Vec::new(), 0);
    while at < entries.len() {
        if has_expired(&entries[at], time, now) {
            expired.push(entries.remove(at));
        }
        at += 1;
    }
    expired
}

fn valid_sound(invalid: &mut Vec<Value>, sound: Option<ObjectId>, now: f32) -> bool {
    take_expired(invalid, 1, now);
    !invalid.iter().any(|entry| subtitle_member(entry, 0) == Some(&Value::Object(sound)))
}

fn insert_pending(pending: &mut Vec<Value>, actor: Option<ObjectId>, entry: Value) {
    match pending.iter().position(|old| subtitle_member(old, 1) == Some(&Value::Object(actor))) {
        Some(at) => pending[at] = entry,
        None => pending.push(entry),
    }
}

fn next_skin<'a>(names: impl Iterator<Item = &'a str>, prefix: &str, current: &str, dir: i32) -> Option<usize> {
    let (mut first, mut last, mut take_next) = (None, None, false);
    for (index, name) in names.enumerate() {
        if !name.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix)) {
            continue;
        }
        if take_next {
            return Some(index);
        }
        first.get_or_insert(index);
        if name.eq_ignore_ascii_case(current) {
            match dir {
                -1 => return last,
                0 => return Some(index),
                _ => take_next = true,
            }
        }
        last = Some(index);
    }
    if take_next { first } else { last }
}

fn split_search_path(path: &str) -> (&str, &str) {
    path.split_at(path.rfind(['/', '\\']).map_or(0, |at| at + 1))
}

fn find_files(folder: &Path, pattern: &str) -> Vec<String> {
    let mut names: Vec<String> = matching_files(folder, pattern).collect();
    names.sort_by_cached_key(|name| name.to_uppercase());
    names
}

fn matching_files<'a>(folder: &Path, pattern: &'a str) -> impl Iterator<Item = String> + use<'a> {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(move |name| wildcard(pattern, name))
}

fn registry(system_dir: &Path, paths: &[String], language: &str) -> Arc<[RegistryEntry]> {
    let key = (system_dir.to_path_buf(), paths.to_vec(), language.to_owned());
    if let Ok(cache) = REGISTRY_CACHE.lock()
        && let Some(entries) = cache.get(&key)
    {
        return entries.clone();
    }
    let mut entries = Vec::new();
    for prefix in paths.iter().filter_map(|entry| entry.find(WILDCARD_EXTENSION).map(|at| &entry[..at])) {
        let (folder, base) = split_search_path(prefix);
        for name in find_files(&system_dir.join(folder.replace('\\', "/")), &format!("{base}{WILDCARD_EXTENSION}{INTERNATIONAL}")) {
            let stem = format!("{prefix}{}", &name[..name.len() - INTERNATIONAL.len() - 1]);
            let public = |extension: &str| load_ini(&system_dir.join(format!("{stem}.{extension}").replace('\\', "/"))).filter(|ini| ini.has_section(PUBLIC_SECTION));
            if let Some(ini) = public(language).or_else(|| public(INTERNATIONAL)) {
                entries.extend(ini.get_all(PUBLIC_SECTION, OBJECT_KEY).map(registry_entry));
            }
        }
    }
    let languages = find_files(system_dir, &format!("{CORE_PACKAGE}.*")).into_iter().filter_map(|file| {
        let (_, extension) = file.rsplit_once('.')?;
        let (_, name) = file.split_once('.')?;
        (!NOT_LANGUAGES.iter().any(|not| extension.eq_ignore_ascii_case(not))).then(|| name.to_owned())
    });
    entries.extend(languages.map(|name| RegistryEntry { name, class: NAME_CLASS.to_owned(), meta_class: LANGUAGE_CLASS.to_owned(), description: String::new() }));
    let entries: Arc<[RegistryEntry]> = entries.into();
    if let Ok(mut cache) = REGISTRY_CACHE.lock() {
        cache.insert(key, entries.clone());
    }
    entries
}

fn wildcard(pattern: &str, name: &str) -> bool {
    let matches = |pattern: &str| {
        let mut mask = pattern.chars();
        let mut text = name.chars().peekable();
        let mut retry = None;
        while let Some(&c) = text.peek() {
            match mask.next() {
                Some('*') => retry = Some((mask.clone(), text.clone())),
                Some(p) if p == '?' || p.eq_ignore_ascii_case(&c) => { text.next(); }
                _ => {
                    let Some((suffix, start)) = &mut retry else { return false };
                    start.next();
                    mask = suffix.clone();
                    text = start.clone();
                }
            }
        }
        mask.all(|c| c == '*')
    };
    matches(pattern) || pattern.strip_suffix(".*").is_some_and(matches)
}

fn eval_curve(curve: Option<&Value>, x: f32) -> Result<f32, Error> {
    let Some(Value::Struct(members)) = curve else { return Ok(0.0) };
    let Some(Value::Array(values)) = members.first() else { return Ok(0.0) };
    let mut points = values.iter().filter_map(|value| match value {
        Value::Struct(fields) => Some(fields.as_slice()),
        _ => None,
    });
    let Some(mut left) = points.next() else { return Ok(0.0) };
    let mut start = float_arg(left, 0);
    // A NaN endpoint does not reject the whole curve.
    if start > x || points.clone().next_back().is_none_or(|last| x > float_arg(last, 0)) {
        return Ok(0.0);
    }
    for right in points {
        let end = float_arg(right, 0);
        if x <= end {
            let alpha = (x - start) / (end - start);
            if !(0.0..=1.0).contains(&alpha) {
                return Err(Error::AssertFailed { function: "FInterpCurve::Eval".into(), line: 520 });
            }
            let y = float_arg(left, 1);
            return Ok((float_arg(right, 1) - y) * alpha + y);
        }
        left = right;
        start = end;
    }
    Ok(0.0)
}

fn step_map(maps: &[String], current: &str, dir: i32) -> String {
    let Some(index) = maps.iter().position(|map| map == current) else { return maps.first().cloned().unwrap_or_default() };
    let next = (index as i32).wrapping_add(dir);
    let index = if next < 0 { maps.len() - 1 } else if next as usize >= maps.len() { 0 } else { next as usize };
    maps[index].clone()
}

fn parse_kill_message(killer: &str, victim: &str, message: &str) -> String {
    let replace = |text: &str, tag: &str, name: &str| text.split_once(tag).map(|(head, tail)| format!("{head}{name}{tail}"));
    let killed = replace(message, "%k", killer);
    replace(killed.as_deref().unwrap_or(message), "%o", victim).or(killed).unwrap_or_default()
}

#[cfg(not(test))]
fn os_clipboard() -> Option<arboard::Clipboard> {
    arboard::Clipboard::new().ok()
}

#[cfg(test)]
fn os_clipboard() -> Option<arboard::Clipboard> {
    None
}

fn copy_to_clipboard(text: String) {
    match os_clipboard() {
        Some(mut clipboard) => {
            clipboard.set_text(text).ok();
        }
        None => {
            if let Ok(mut clipboard) = CLIPBOARD.lock() {
                *clipboard = text;
            }
        }
    }
}

fn paste_from_clipboard() -> String {
    match os_clipboard() {
        Some(mut clipboard) => clipboard.get_text().unwrap_or_default(),
        None => CLIPBOARD.lock().map(|clipboard| clipboard.clone()).unwrap_or_default(),
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn object_full_name(&self, id: ObjectId) -> String {
        let object = self.store.object(id);
        format!("{} {}", self.store.name(object.class_name), object.path)
    }

    pub(crate) fn frame_text(&self, text: &str) -> String {
        let Some(caller) = self.script_caller else { return text.to_owned() };
        let object = caller.this.map_or_else(|| p2_package::NAME_NONE.to_owned(), |this| self.object_full_name(this));
        let loaded = self.loader.package(caller.package);
        let pkg = &loaded.package;
        let mut parts = Vec::new();
        let mut entry = pkg.exports.get(caller.export);
        while let Some(export) = entry
            && parts.len() <= pkg.exports.len()
        {
            parts.push(pkg.name(export.object_name));
            entry = usize::try_from(export.package_index).ok().and_then(|outer| pkg.exports.get(outer.checked_sub(1)?));
        }
        parts.push(loaded.name.as_str());
        parts.reverse();
        let kind = pkg.exports.get(caller.export).and_then(|export| pkg.object_name(export.class_index)).unwrap_or_default();
        format!("{object} ({kind} {}:{:04X}) {text}", parts.join("."), caller.offset)
    }

    pub(crate) fn util_native(&mut self, native: group::Util, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        let value = match native {
            group::Util::Localize => Value::Str(self.localize(str_arg(args, 0), str_arg(args, 1), str_arg(args, 2)).into()),
            group::Util::InterpCurveEval => Value::Float(eval_curve(args.first(), float_arg(args, 1))?),
            group::Util::LoadFileToString => {
                let loaded = std::fs::read(self.read_path(str_arg(args, 1))).ok().map(|bytes| file_text(&bytes));
                let found = loaded.is_some();
                set_out(args, 0, Value::Str(loaded.unwrap_or_default().into()));
                Value::Bool(found)
            }
            group::Util::SaveStringToFile => Value::Bool(!str_arg(args, 0).is_empty() && self.write_path(str_arg(args, 1)).is_some_and(|path| std::fs::write(path, file_bytes(str_arg(args, 0))).is_ok())),
            group::Util::FindFiles => {
                let pattern = str_arg(args, 0).replace('\\', "/");
                let (folder, file_pattern) = pattern.rsplit_once('/').unwrap_or((".", &pattern));
                let (files, dirs) = (bool_arg(args, 1), bool_arg(args, 2));
                let folders = [self.data_path(folder), Some(self.resolve_path(folder))];
                let mut names: Vec<String> = folders
                    .into_iter()
                    .flatten()
                    .flat_map(|folder| std::fs::read_dir(folder).into_iter().flatten().flatten())
                    .filter(|entry| entry.file_type().is_ok_and(|t| if t.is_dir() { dirs } else { files }))
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .filter(|name| wildcard(file_pattern, name))
                    .collect();
                names.sort_by_cached_key(|name| name.to_uppercase());
                names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
                Value::Array(names.into_iter().map(|name| Value::Str(name.into())).collect())
            }
            group::Util::OpenLog => {
                if let Some(this) = this {
                    let name = format!("{}.txt", str_arg(args, 0).replace(['\\', '.'], "_"));
                    let file = self.write_path(&name).and_then(|path| std::fs::OpenOptions::new().create(true).append(true).open(path).ok());
                    let opened = file.is_some();
                    if let Some(file) = file {
                        self.host.logs.insert(this, file);
                    } else {
                        self.host.logs.remove(&this);
                    }
                    self.store.set(this, classes::FileLog::LogFileName, Value::Str(name.into()));
                    self.store.set(this, classes::FileLog::LogAr, Value::Int(if opened { OPEN_ARCHIVE } else { 0 }));
                }
                return Ok(None);
            }
            group::Util::Logf => {
                if let Some(file) = this.and_then(|this| self.host.logs.get_mut(&this)) {
                    use std::io::Write;
                    let mut line: Vec<u8> = str_arg(args, 0).encode_utf16().map(|unit| u8::try_from(unit).unwrap_or(0x7F)).collect();
                    line.extend_from_slice(LINE_END);
                    let _ = file.write_all(&line);
                }
                return Ok(None);
            }
            group::Util::CloseLog => {
                if let Some(this) = this {
                    self.host.logs.remove(&this);
                    self.store.set(this, classes::FileLog::LogAr, Value::Int(0));
                }
                return Ok(None);
            }
            group::Util::Error => {
                self.log_frame("Log", str_arg(args, 0));
                if let Some(this) = this {
                    self.destroy(this)?;
                }
                return Ok(None);
            }
            group::Util::GetURLMap => Value::Str(self.last_url.map.as_str().into()),
            group::Util::GetMapFileName => Value::Str(self.receiver_map(this).into()),
            group::Util::GetMapName => Value::Str(self.get_map_name(str_arg(args, 0), str_arg(args, 1), int_arg(args, 2)).into()),
            group::Util::DoesMapExist => Value::Bool(self.map_exists(str_arg(args, 0))),
            group::Util::GetAddressURL => Value::Str(self.address_url(this)),
            group::Util::GetNetworkNumber | group::Util::GetPlayerNetworkAddress => Value::Str(String::new().into()),
            group::Util::GetDefaultURL => Value::Str(self.config_value(ConfigFile::User, DEFAULT_PLAYER_SECTION, str_arg(args, 0)).unwrap_or_default().into()),
            group::Util::UpdateURL => {
                crate::travel::add_option(&mut self.last_url.options, &format!("{}={}", str_arg(args, 0), str_arg(args, 1)));
                if bool_arg(args, 2) {
                    self.save_setting(crate::config::USER, DEFAULT_PLAYER_SECTION, str_arg(args, 0), str_arg(args, 1));
                }
                return Ok(None);
            }
            group::Util::GetNextInt => Value::Str(self.registry_entry(str_arg(args, 0), int_arg(args, 1)).map(|e| e.name).unwrap_or_default().into()),
            group::Util::GetNextIntDesc => {
                let entry = self.registry_entry(str_arg(args, 0), int_arg(args, 1)).unwrap_or_default();
                set_out(args, 2, Value::Str(entry.name.into()));
                set_out(args, 3, Value::Str(entry.description.into()));
                return Ok(None);
            }
            group::Util::GetNextSkin => {
                let entry = self.next_skin_entry(str_arg(args, 0), str_arg(args, 1), int_arg(args, 2)).unwrap_or_default();
                set_out(args, 3, Value::Str(entry.name.into()));
                set_out(args, 4, Value::Str(entry.description.into()));
                return Ok(None);
            }
            group::Util::ParseKillMessage => Value::Str(parse_kill_message(str_arg(args, 0), str_arg(args, 1), str_arg(args, 2)).into()),
            group::Util::DeleteSave => Value::Bool(self.delete_save(int_arg(args, 0))),
            group::Util::IsWorkshopBuild => Value::Bool(true),
            group::Util::IsSteamDeck | group::Util::SteamGetAchievement | group::Util::LaunchDLC => Value::Bool(false),
            group::Util::SteamGetStatFloat => Value::Float(-1.0),
            group::Util::SteamGetStatInt => Value::Int(-1),
            group::Util::SteamUnlockAchievement | group::Util::SteamLockAchievement | group::Util::SteamRequestStats | group::Util::SteamSetStatInt | group::Util::SteamSetStatFloat
            | group::Util::SteamResetStats | group::Util::SteamIndicateAchievementProgress | group::Util::SteamPurgeWorkshop => {
                return Ok(None);
            }
            group::Util::ResetKeyboard => {
                if this.and_then(|this| self.store.read_or(this, classes::PlayerController::Player, None)).is_some_and(|player| self.is_viewport(player)) {
                    self.reset_key_bindings()?;
                }
                return Ok(None);
            }
            group::Util::CopyToClipboard => {
                copy_to_clipboard(text_arg(args, 0));
                return Ok(None);
            }
            group::Util::PasteFromClipboard => Value::Str(paste_from_clipboard().into()),
        };
        Ok(Some(value))
    }

    pub(crate) fn resolve_path(&self, path: &str) -> PathBuf {
        let path = PathBuf::from(path.replace('\\', "/"));
        if path.is_absolute() { path } else { self.loader.system_dir().join(path) }
    }

    fn data_path(&self, path: &str) -> Option<PathBuf> {
        p2_package::mirrored_path(self.loader.system_dir(), self.options.data_dir.as_deref()?, path)
    }

    fn write_path(&self, path: &str) -> Option<PathBuf> {
        let path = self.data_path(path)?;
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        Some(path)
    }

    pub(crate) fn read_path(&self, path: &str) -> PathBuf {
        self.data_path(path).filter(|path| path.exists()).unwrap_or_else(|| self.resolve_path(path))
    }

    pub(crate) fn read_language(&mut self) {
        self.host.configs.language = self.config_value(ConfigFile::System, ENGINE_SECTION, LANGUAGE_KEY).unwrap_or_default();
    }

    fn language(&self) -> String {
        Some(&self.host.configs.language).filter(|l| !l.is_empty()).map_or_else(|| INTERNATIONAL.to_owned(), String::clone)
    }

    pub(crate) fn localized(&self, section: &str, key: &str, package: &str) -> Option<String> {
        let (language, dir) = (self.language(), self.loader.system_dir());
        [language.as_str(), INTERNATIONAL].into_iter().find_map(|extension| load_ini(&dir.join(format!("{package}.{extension}")))?.get(section, key).map(str::to_owned))
    }

    pub(crate) fn localize(&mut self, section: &str, key: &str, package: &str) -> String {
        if let Some(value) = self.localized(section, key, package) {
            return value;
        }
        let language = self.language();
        let language = if language.eq_ignore_ascii_case(INTERNATIONAL) { language.as_str() } else { INTERNATIONAL };
        self.diagnostics.log.push(format!("No localization: {package}.{section}.{key} ({language})"));
        format!("<?{language}?{package}.{section}.{key}?>")
    }

    fn next_skin_entry(&self, prefix: &str, current: &str, dir: i32) -> Option<RegistryEntry> {
        let entries = registry(self.loader.system_dir(), self.loader.paths(), &self.language());
        let textures: Vec<&RegistryEntry> = entries.iter().filter(|e| e.class.eq_ignore_ascii_case(TEXTURE_CLASS) && e.meta_class.is_empty()).collect();
        let index = next_skin(textures.iter().map(|e| e.name.as_str()), prefix, current, dir)?;
        textures.get(index).map(|e| (*e).clone())
    }

    fn registry_entry(&mut self, class: &str, index: i32) -> Option<RegistryEntry> {
        let index = usize::try_from(index).ok()?;
        let class = self.resolve_name(class)?;
        let meta_class = if let Some(id) = self.find_in_any_package(&class, NAME_CLASS) {
            self.store.object(id).path.clone()
        } else if class.eq_ignore_ascii_case(LANGUAGE_CLASS) || class.eq_ignore_ascii_case(LANGUAGE_KEY) {
            // The engine registers this class even without a script export.
            LANGUAGE_CLASS.to_owned()
        } else if class.contains('.') {
            self.loader.loaded_export_by_path_of_class(&class, NAME_CLASS)?;
            class.into_owned()
        } else {
            format!("{}.{class}", self.class_package(&class)?)
        };
        let entries = registry(self.loader.system_dir(), self.loader.paths(), &self.language());
        entries.iter().filter(|e| e.class.eq_ignore_ascii_case(NAME_CLASS) && e.meta_class.eq_ignore_ascii_case(&meta_class)).nth(index).cloned()
    }

    fn map_paths(&self) -> impl Iterator<Item = &str> {
        let mut paths = self.config_values(ConfigFile::System, "Core.System", "Paths").peekable();
        let fallback = if paths.peek().is_none() { self.loader.paths() } else { &[] };
        paths.chain(fallback.iter().map(String::as_str))
    }

    fn map_folders(&self, folder: &str) -> impl Iterator<Item = PathBuf> + use<L> {
        self.data_path(folder).into_iter().chain([self.resolve_path(folder)])
    }

    fn map_exists(&self, wanted: &str) -> bool {
        // Existence checks use the fixed suffix even when the map browser uses a different extension.
        let mut pattern = wanted.to_ascii_lowercase();
        if !pattern.ends_with(MAP_FILE_SUFFIX) {
            pattern.push_str(MAP_FILE_SUFFIX);
        }
        self.map_paths().any(|path| {
            let (folder, _) = split_search_path(path);
            self.map_folders(folder).any(|dir| matching_files(&dir, &pattern).next().is_some())
        })
    }

    pub(crate) fn map_files(&self, prefix: &str) -> Vec<String> {
        let ext = self.config_value(ConfigFile::System, "URL", "MapExt");
        let ext = ext.as_deref().filter(|ext| !ext.is_empty()).unwrap_or(MAP_EXTENSION);
        let wildcard = format!("{WILDCARD_EXTENSION}{ext}");
        let mut files = Vec::new();
        for path in self.map_paths() {
            let Some((base, _)) = path.split_once(&wildcard) else { continue };
            let (folder, stem) = split_search_path(base);
            let pattern = format!("{stem}{prefix}{wildcard}");
            for dir in self.map_folders(folder) {
                files.extend(find_files(&dir, &pattern));
            }
        }
        files
    }

    fn get_map_name(&self, prefix: &str, map_name: &str, dir: i32) -> String {
        let mut files = self.map_files(prefix);
        let mut seen = FxHashSet::default();
        files.retain(|name| seen.insert(name.to_ascii_lowercase()));
        step_map(&files, map_name, dir)
    }

    fn reset_key_bindings(&mut self) -> Result<(), Error> {
        let Some(defaults) = load_ini(&self.loader.system_dir().join(crate::config::DEF_USER_INI)) else { return Ok(()) };
        for (key, value) in defaults.section(INPUT_SECTION) {
            self.set_command(&format!("{INPUT_SECTION} {key} {value}"))?;
        }
        Ok(())
    }
}

impl<L: LoaderRef> Vm<L> {
    fn subtitle_manager(&self) -> Option<ObjectId> {
        self.store.read_or(self.player()?, classes::PlayerController::SubtitleManager, None)
    }

    fn subtitle_array(&self, manager: ObjectId, array: impl PropertyName) -> Vec<Value> {
        match self.store.get(manager, array) {
            Some(Value::Array(items)) => items,
            _ => Vec::new(),
        }
    }

    fn subtitle_sound(&mut self, manager: ObjectId, sound: &str) -> Option<(usize, ObjectId)> {
        if self.media.subtitle_sounds.manager != Some(manager) {
            let mut by_path = FxHashMap::default();
            for (index, entry) in self.subtitle_array(manager, classes::SubtitleManager::SubSound).iter().enumerate() {
                if let &Value::Object(Some(found)) = entry {
                    by_path.entry(self.store.object(found).path.to_ascii_lowercase()).or_insert((index, found));
                }
            }
            self.media.subtitle_sounds = SubtitleSounds { manager: Some(manager), by_path };
        }
        self.media.subtitle_sounds.by_path.get(&sound.to_ascii_lowercase()).copied()
    }

    fn subtitle_actor_index(&self, manager: ObjectId, actor: ObjectId) -> i32 {
        let Some(Value::Name(id)) = self.store.get(actor, classes::Actor::ActorID) else { return -1 };
        let Some(class) = self.store.object(manager).class else { return -1 };
        let Some(index) = classes::SubtitleManager::ActorID.slot_in(&self.store, class) else { return -1 };
        if id == NameId::NONE {
            return -1;
        }
        let field = self.store.memory.get(self.store.class(class).mem).fields[index];
        let Value::Array(ids) = self.store.memory.read_field(&field, self.store.object(manager).mem()) else { return -1 };
        let name = self.store.name(id);
        ids.iter().rposition(|entry| matches!(entry, Value::Name(entry) if self.store.name(*entry).eq_ignore_ascii_case(name))).map_or(-1, |at| at as i32)
    }

    pub(crate) fn subtitle_insert_sound(&mut self, actor: Option<ObjectId>, sound: &str) {
        let Some(manager) = self.subtitle_manager() else { return };
        let now = self.level_seconds();
        let subtitled = self.subtitle_sound(manager, sound);
        let mut invalid = self.subtitle_array(manager, classes::SubtitleManager::InvalidSounds);
        let before = invalid.len();
        let mut added = false;
        if valid_sound(&mut invalid, subtitled.map(|(_, found)| found), now)
            && let Some((index, found)) = subtitled
        {
            added = true;
            invalid.push(Value::Struct(vec![Value::Object(Some(found)), Value::Float(now + self.store.read_or(manager, classes::SubtitleManager::InvalidTime, 0.0))]));
            let actor_index = actor.map_or(-1, |actor| self.subtitle_actor_index(manager, actor));
            let mut pending = self.subtitle_array(manager, classes::SubtitleManager::PendingSounds);
            let entry = Value::Struct(vec![Value::Object(Some(found)), Value::Object(actor), Value::Float(now + SUBTITLE_DELAY), Value::Int(index as i32), Value::Int(actor_index)]);
            insert_pending(&mut pending, actor, entry);
            self.store.set(manager, classes::SubtitleManager::PendingSounds, Value::Array(pending));
        }
        if added || invalid.len() != before {
            self.store.set(manager, classes::SubtitleManager::InvalidSounds, Value::Array(invalid));
        }
    }

    pub(crate) fn show_subtitle(&mut self, manager: ObjectId, tag: &str) -> Result<(), Error> {
        let mut invalid = self.subtitle_array(manager, classes::SubtitleManager::InvalidSounds);
        let before = invalid.len();
        let valid = valid_sound(&mut invalid, None, self.level_seconds());
        if invalid.len() != before {
            self.store.set(manager, classes::SubtitleManager::InvalidSounds, Value::Array(invalid));
        }
        if valid
            && let Some(index) = subtitle_index(self.store.get(manager, classes::SubtitleManager::SubTag).as_ref(), tag)
        {
            self.call_subtitle([Value::Object(None), Value::Int(index), Value::Int(-1), Value::Object(None)])?;
        }
        Ok(())
    }

    fn call_subtitle(&mut self, args: [Value; 4]) -> Result<(), Error> {
        use std::ops::Bound::{Excluded, Unbounded};
        let mut start = Unbounded;
        while let Some(controller) = self.store.actor_ids.range((start, Unbounded)).copied().find(|&actor| {
            self.store.is_a(actor, crate::Kind::PlayerController)
                && self.store.read_or(actor, classes::PlayerController::Player, None)
                    .is_some_and(|player| self.is_viewport(player))
        }) {
            start = Excluded(controller);
            self.event(controller, crate::states::Event::CallSubtitle, args.clone())?;
        }
        Ok(())
    }

    pub(crate) fn subtitle_tick(&mut self) -> Result<(), Error> {
        const TIME: usize = 2;
        let Some(manager) = self.subtitle_manager() else { return Ok(()) };
        let Some(field) = self.store.field(manager, classes::SubtitleManager::PendingSounds) else { return Ok(()) };
        let (crate::memory::Shape::Array(elem), 1) = (field.shape, field.dim) else { return Ok(()) };
        for index in 0.. {
            let Some(entry) = self.store.element_of(manager, classes::SubtitleManager::PendingSounds, index) else { break };
            if !has_expired(&entry, TIME, self.level_seconds()) {
                continue;
            }
            let member = |member| subtitle_member(&entry, member).cloned().unwrap_or(Value::Object(None));
            self.call_subtitle([member(0), member(3), member(4), member(1)])?;
            // Script may replace the queue. Consume the same slot and skip the entry shifted into it.
            let span = crate::object::Span::of(&field);
            let stamp = self.store.stamp_at(manager, span);
            if let Some((memory, mem)) = self.store.mem_mut(manager, stamp)
                && let Some(crate::memory::Heap::Array(array)) = mem.heap.get_mut(field.heap as usize)
            {
                memory.remove(elem, array, index, 1);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_skin_walks_the_names_with_the_prefix() {
        let next = |current: &str, dir: i32| next_skin(["Skin.A1", "Skin.B1", "Other.X", "Skin.C1"].into_iter(), "skin.", current, dir);
        assert_eq!(next("Skin.B1", 1), Some(3));
        assert_eq!(next("skin.b1", -1), Some(0));
        assert_eq!(next("Skin.B1", 0), Some(1));
        assert_eq!(next("Skin.C1", 1), Some(0), "past the end wraps to the first");
        assert_eq!(next("Skin.A1", -1), None, "nothing before the first");
        assert_eq!(next("Unknown", 1), Some(3), "an unknown current gives the last");
        assert_eq!(next_skin(["Other.X"].into_iter(), "skin.", "", 1), None);
    }

    fn pending_sound(sound: u32, actor: u32, time: f32) -> Value {
        Value::Struct(vec![Value::Object(Some(ObjectId(sound))), Value::Object(Some(ObjectId(actor))), Value::Float(time), Value::Int(0), Value::Int(-1)])
    }

    #[test]
    fn take_expired_steps_over_the_entry_after_a_removal() {
        let mut entries = vec![pending_sound(1, 1, 1.0), pending_sound(2, 2, 1.0), pending_sound(3, 3, 9.0)];
        assert_eq!(take_expired(&mut entries, 2, 5.0), [pending_sound(1, 1, 1.0)]);
        assert_eq!(entries, [pending_sound(2, 2, 1.0), pending_sound(3, 3, 9.0)]);
        assert_eq!(take_expired(&mut entries, 2, 5.0), [pending_sound(2, 2, 1.0)]);
    }

    #[test]
    fn a_time_equal_to_now_has_not_expired() {
        let mut entries = vec![pending_sound(1, 1, 5.0)];
        assert!(take_expired(&mut entries, 2, 5.0).is_empty());
    }

    #[test]
    fn something_is_taken_exactly_when_an_entry_has_expired() {
        let entries = vec![pending_sound(1, 1, 9.0), pending_sound(2, 2, 1.0), pending_sound(3, 3, 1.0)];
        for now in [0.5, 1.0, 5.0, 10.0] {
            assert_eq!(entries.iter().any(|entry| has_expired(entry, 2, now)), !take_expired(&mut entries.clone(), 2, now).is_empty());
        }
    }

    #[test]
    fn valid_sound_refuses_a_remembered_sound_until_it_expires() {
        let filter = |sound, time| Value::Struct(vec![Value::Object(Some(ObjectId(sound))), Value::Float(time)]);
        let mut invalid = vec![filter(1, 10.0)];
        assert!(!valid_sound(&mut invalid, Some(ObjectId(1)), 5.0));
        assert!(valid_sound(&mut invalid, Some(ObjectId(2)), 5.0));
        assert!(valid_sound(&mut invalid, None, 5.0));
        assert!(valid_sound(&mut invalid, Some(ObjectId(1)), 11.0));
        assert!(invalid.is_empty());
    }

    #[test]
    fn an_actor_has_one_pending_subtitle() {
        let mut pending = vec![pending_sound(1, 7, 1.0)];
        insert_pending(&mut pending, Some(ObjectId(8)), pending_sound(2, 8, 2.0));
        insert_pending(&mut pending, Some(ObjectId(7)), pending_sound(3, 7, 3.0));
        assert_eq!(pending, [pending_sound(3, 7, 3.0), pending_sound(2, 8, 2.0)]);
    }

    #[test]
    fn subtitle_index_finds_a_tag_in_any_case() {
        let tags = Value::Array(vec![Value::Str("Intro".into()), Value::Str("Outro".into())]);
        assert_eq!(subtitle_index(Some(&tags), "outro"), Some(1));
        assert_eq!(subtitle_index(Some(&tags), "Missing"), None);
        assert_eq!(subtitle_index(Some(&tags), ""), None);
        assert_eq!(subtitle_index(None, "Intro"), None);
    }

    #[test]
    fn curve_rejects_an_undefined_weight_and_skips_non_points() {
        use Value::{Array, Float, Struct};
        let curve = |points| Struct(vec![Array(points)]);
        let point = |x, y| Struct(vec![Float(x), Float(y)]);
        let duplicate = curve(vec![point(1.0, 3.0), point(1.0, 4.0)]);
        assert!(matches!(eval_curve(Some(&duplicate), 1.0), Err(Error::AssertFailed { line: 520, .. })));
        let gaps = curve(vec![Value::Map, point(0.0, 3.0), Value::Map, point(2.0, 5.0), Value::Map]);
        assert_eq!(eval_curve(Some(&gaps), 1.0).unwrap(), 4.0);
        assert_eq!(eval_curve(None, 1.0).unwrap(), 0.0);
    }

    #[test]
    fn wildcards() {
        assert!(wildcard("*.fuk", "Foo.FUK"));
        assert!(wildcard("a?c*", "abcd"));
        assert!(wildcard("a*b*?d", "aBabcd"));
        assert!(!wildcard(&format!("{}z", "*a".repeat(32)), &"a".repeat(64)));
        assert!(!wildcard("*.fuk", "foo.u"));
        assert!(wildcard("*.*", "README"));
        assert!(wildcard("Foo.*", "foo"));
        assert!(!wildcard("Foo.*", "foobar"));
    }

    #[test]
    fn registry_line() {
        let entry = registry_entry("(Name=Pkg.Cls,Class=Class,MetaClass=Engine.Pawn,Description=\"A, b\")");
        assert_eq!((entry.name.as_str(), entry.meta_class.as_str(), entry.description.as_str()), ("Pkg.Cls", "Engine.Pawn", "A, b"));
        let entry = registry_entry("(Name=Pkg.Cls,MetaClass=Engine.Pawn,Class=Class,Description=Two words)");
        assert_eq!((entry.class.as_str(), entry.description.as_str()), ("Engine.Pawn", "Two"));
    }

    #[test]
    fn the_registry_reads_one_file_per_package_and_lists_core_languages() {
        let dir = std::env::temp_dir().join("p2-util-natives-registry");
        std::fs::create_dir_all(&dir).expect("making the test folder");
        for (file, text) in [
            ("A.int", "[Public]\nObject=(Name=A.Int,Class=Class,MetaClass=Engine.Pawn)\n"),
            ("A.det", "[Public]\nObject=(Name=A.Det,Class=Class,MetaClass=Engine.Pawn)\n"),
            ("B.int", "[Public]\nObject=(Name=B.Int,Class=Class,MetaClass=Engine.Pawn)\n"),
            ("B.det", "[Other]\nKey=1\n"),
            ("Core.int", ""),
            ("Core.u", ""),
        ] {
            std::fs::write(dir.join(file), text).expect("writing a test file");
        }
        let names = |language: &str| registry(&dir, &["*.u".into()], language).iter().map(|entry| (entry.name.clone(), entry.meta_class.clone())).collect::<Vec<_>>();
        let pawn = |name: &str| (name.to_owned(), "Engine.Pawn".to_owned());
        let language = ("int".to_owned(), LANGUAGE_CLASS.to_owned());
        assert_eq!(names("int"), [pawn("A.Int"), pawn("B.Int"), language.clone()]);
        assert_eq!(names("det"), [pawn("A.Det"), pawn("B.Int"), language]);
    }

    #[test]
    fn the_registry_walks_every_paths_entry_in_order_and_keeps_repeats() {
        let root = crate::test_dir::TestDir::new("util-natives-registry-paths");
        let (system, extra) = (root.join("System"), root.join("Extra"));
        let object = |name: &str| format!("[Public]\nObject=(Name={name},Class=Class,MetaClass=Engine.Pawn)\n");
        for (file, text) in [
            (system.join("A.int"), object("A.Int")),
            (system.join("Core.int"), String::new()),
            (system.join("Core.det"), String::new()),
            (system.join("Core.u"), String::new()),
            (extra.join("B.int"), object("B.Int")),
            (extra.join("B.det"), "[Public]\n".to_owned()),
            (extra.join("C.int"), object("C.Int")),
            (extra.join("C.det"), "[Other]\nKey=1\n".to_owned()),
        ] {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let paths = ["..\\Extra\\*.u", "*.u", "..\\Extra\\*.utx", "..\\Extra\\Loose.u", "..\\Extra\\B*.u"].map(str::to_owned);
        let names = |language: &str| registry(&system, &paths, language).iter().map(|entry| entry.name.clone()).collect::<Vec<_>>();
        assert_eq!(names("int"), ["B.Int", "C.Int", "A.Int", "B.Int", "C.Int", "det", "int"]);
        assert_eq!(names("det"), ["C.Int", "A.Int", "C.Int", "det", "int"], "a language file with the section wins even when empty");
    }

    #[test]
    fn get_next_int_finds_a_short_meta_class_in_any_package() {
        let mut package = p2_test_package::PackageBuilder::new("Engine");
        package.class("Pawn", None);
        let dir = package.write_to_temp("registry-int-meta-class").unwrap();
        let lines = "[Public]\nObject=(Name=Extras.Hero,Class=Class,MetaClass=Engine.Pawn)\nObject=(Name=Extras.Skin,Class=Texture,MetaClass=Engine.Pawn)\n";
        std::fs::write(dir.join("Extras.int"), lines).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let next = |vm: &mut Vm<_>, class: &str, index: i32| vm.call_native("GetNextInt", None, &mut [Value::Str(class.into()), Value::Int(index)]).unwrap();
        assert_eq!(next(&mut vm, "Pawn", 0), Some(Value::Str("Extras.Hero".into())));
        assert_eq!(next(&mut vm, "engine.pawn", 0), Some(Value::Str("Extras.Hero".into())));
        assert_eq!(next(&mut vm, "Pawn", 1), Some(Value::Str("".into())));
        assert_eq!(next(&mut vm, "Missing", 0), Some(Value::Str("".into())));
    }

    #[test]
    fn localize_reads_the_configured_language_then_international_then_reports_a_miss() {
        let dir = crate::test_dir::TestDir::new("localize-fallback");
        std::fs::write(dir.join("Pkg.det"), "[Sec]\nBoth=Localized\n").unwrap();
        std::fs::write(dir.join("Pkg.int"), "[Sec]\nBoth=International\nQuoted=\"\"Word\"\"\n").unwrap();
        let loader = p2_package::Loader::new(&dir, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let mut system = Ini::default();
        system.set(ENGINE_SECTION, LANGUAGE_KEY, "det");
        vm.add_config("System", system);
        let before = vm.diagnostics.log.len();
        for (key, expected) in [("Both", "Localized"), ("Quoted", "\"Word\""), ("Unknown", "<?int?Pkg.Sec.Unknown?>")] {
            let input = ["Sec", key, "Pkg"].map(|s| Value::Str(s.into()));
            let mut args = input.clone();
            assert_eq!(vm.call_native("Localize", None, &mut args).unwrap(), Some(Value::Str(expected.into())));
            assert_eq!(args, input);
        }
        assert_eq!(vm.diagnostics.log[before..], ["No localization: Pkg.Sec.Unknown (int)"]);
    }

    #[test]
    fn file_natives_measure_the_same_bytes_they_read() {
        use Value::{Array, Bool, Int, Str};
        let root = crate::test_dir::TestDir::new("native-files");
        let system = root.join("System");
        let folder = system.join("Notes");
        std::fs::create_dir_all(folder.join("Subdir")).unwrap();
        let note = "Journal.txt";
        let path = format!("Notes\\{note}");
        let other = "Other.txt";
        std::fs::write(folder.join(note), b"old").unwrap();
        std::fs::write(folder.join(other), [0xfe, 0xff, 0x03, 0x94]).unwrap();
        let loader = p2_package::Loader::new(&system, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.options.data_dir = Some(root.join("Data"));
        let text = |s: &str| Str(s.into());
        let size = |vm: &mut Vm<_>, file: &str| vm.call_native("FileSize", None, &mut [text(file)]).unwrap();
        let load = |vm: &mut Vm<_>, file: &str| {
            let mut args = [text("Previous"), text(file)];
            let loaded = vm.call_native("LoadFileToString", None, &mut args).unwrap();
            assert_eq!(args[1], text(file));
            (loaded, args[0].clone())
        };
        assert_eq!(size(&mut vm, &path), Some(Int(3)));
        assert_eq!(load(&mut vm, &format!("Notes/{other}")), (Some(Bool(true)), text("\u{394}")));
        let missing = "Notes/Missing.txt";
        assert_eq!(load(&mut vm, missing), (Some(Bool(false)), text("")));
        assert_eq!(size(&mut vm, missing), Some(Int(-1)));
        for (source, bytes) in [("caf\u{e9}", 4), ("\u{394}\u{1f9ed}", 8)] {
            let input = [text(source), text(&path)];
            let mut args = input.clone();
            assert_eq!(vm.call_native(SAVE_TEXT, None, &mut args).unwrap(), Some(Bool(true)));
            assert_eq!(args, input);
            assert_eq!(load(&mut vm, &path), (Some(Bool(true)), text(source)));
            assert_eq!(size(&mut vm, &path), Some(Int(bytes)));
            assert_eq!(std::fs::read(folder.join(note)).unwrap(), b"old");
        }
        assert_eq!(vm.call_native(SAVE_TEXT, None, &mut [text(""), text(&path)]).unwrap(), Some(Bool(false)));
        assert_eq!(size(&mut vm, &path), Some(Int(8)));
        for (mask, files, dirs, names) in [
            ("Notes\\*.TXT", true, false, vec![note, other]),
            ("Notes/*.*", false, true, vec!["Subdir"]),
            ("Notes/*", false, false, vec![]),
        ] {
            let mut args = [text(mask), Bool(files), Bool(dirs)];
            let result = vm.call_native("FindFiles", None, &mut args).unwrap();
            assert_eq!(result, Some(Array(names.into_iter().map(text).collect())));
        }
    }

    const SAVE_TEXT: &str = "SaveStringToFile";

    #[test]
    fn kill_message_replaces_one_killer_then_one_victim_in_the_intermediate_text() {
        let root = crate::test_dir::TestDir::new("kill-message");
        let loader = p2_package::Loader::new(&root, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        for (killer, victim, template, expected) in [
            ("A", "B", "%k beat %o", "A beat B"),
            ("A", "B", "%k and %k", "A and %k"),
            ("%o", "B", "%k died %o", "B died %o"),
            ("A", "%k", "%o and %o", "%k and %o"),
            ("A", "B", "%K and %O", ""),
            ("A", "B", "nobody", ""),
        ] {
            let mut args = [killer, victim, template].map(|s| Value::Str(s.into()));
            let result = vm.call_native("ParseKillMessage", None, &mut args).unwrap();
            assert_eq!(result, Some(Value::Str(expected.into())));
        }
    }

    #[test]
    fn writes_stay_in_the_data_folder_and_never_reach_the_install() {
        let root = crate::test_dir::TestDir::new("util-natives-data");
        let (system, data) = (root.join("System"), root.join("Data"));
        std::fs::create_dir_all(&system).expect("making the test folder");
        let loader = p2_package::Loader::new(&system, &[]).expect("an empty loader");
        let mut vm = Vm::new(&loader);
        let saved = vm.call_native(SAVE_TEXT, None, &mut [Value::Str("hi".into()), Value::Str("Note.txt".into())]).expect("the native runs");
        assert_eq!(saved, Some(Value::Bool(false)));
        assert!(!system.join("Note.txt").exists());
        vm.options.data_dir = Some(data.clone());
        let written = vm.write_path("Sub\\Note.txt").expect("a relative path has a data path");
        assert_eq!(written, data.join("System").join("Sub").join("Note.txt"));
        assert!(written.parent().is_some_and(Path::is_dir));
        std::fs::write(&written, "hi").expect("writing the test file");
        assert_eq!(vm.read_path("Sub/Note.txt"), written);
        assert_eq!(vm.read_path("Sub/Other.txt"), system.join("Sub/Other.txt"));
        let absolute = std::env::temp_dir().join("x.txt").display().to_string();
        assert_eq!([vm.write_path(&absolute), vm.write_path("..\\..\\..\\Escape.txt")], [None, None]);
    }
}
