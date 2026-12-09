use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use p2_package::{Ini, NAME_CLASS};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::config::unquote;
use crate::input::INPUT_SECTION;
use crate::native_id::group;
use crate::interp::float;
use crate::natives::{bool_arg, float_arg, int_arg, set_out, str_arg, text_arg};
use crate::{Error, LoaderRef, NameId, ObjectId, PropertyName, Value, Vm};
use crate::classes;

const INTERNATIONAL: &str = "int";
const ENGINE_SECTION: &str = "Engine.Engine";
const LANGUAGE_KEY: &str = "Language";
const MAP_FILE_SUFFIX: &str = ".fuk";
const DEFAULT_PLAYER_SECTION: &str = "DefaultPlayer";
const DEFAULT_PORT: &str = "7777";
const LINE_END: &[u8] = b"\r\n";
const PUBLIC_SECTION: &str = "Public";
const OBJECT_KEY: &str = "Object";
const CORE_PACKAGE: &str = "Core";
const NOT_LANGUAGES: [&str; 3] = ["dll", "u", "ilk"];
const LANGUAGE_CLASS: &str = "Core.Language";
const TEXTURE_CLASS: &str = "Texture";
const OPEN_ARCHIVE: i32 = 1;

static INI_CACHE: Mutex<BTreeMap<PathBuf, Option<Arc<Ini>>>> = Mutex::new(BTreeMap::new());
static REGISTRY_CACHE: Mutex<BTreeMap<(PathBuf, String), Arc<[RegistryEntry]>>> = Mutex::new(BTreeMap::new());
static CLIPBOARD: Mutex<String> = Mutex::new(String::new());

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct RegistryEntry {
    name: String,
    class: String,
    meta_class: String,
    description: String,
}

pub(crate) fn decode(bytes: &[u8]) -> String {
    let units = |rest: &[u8], unit: fn([u8; 2]) -> u16| String::from_utf16_lossy(&rest.as_chunks::<2>().0.iter().map(|&pair| unit(pair)).collect::<Vec<_>>());
    match bytes {
        [0xFF, 0xFE, rest @ ..] if bytes.len().is_multiple_of(2) => units(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] if bytes.len().is_multiple_of(2) => units(rest, u16::from_be_bytes),
        _ => bytes.iter().map(|&byte| char::from(byte)).collect(),
    }
}

fn encode(text: &str) -> Vec<u8> {
    text.chars().map(u8::try_from).collect::<Result<_, _>>().unwrap_or_else(|_| [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect())
}

fn load_ini(path: &Path) -> Option<Arc<Ini>> {
    let mut cache = INI_CACHE.lock().ok()?;
    // Get before insert: entry() would allocate the key on every hit.
    if let Some(ini) = cache.get(path) {
        return ini.clone();
    }
    let ini = std::fs::read(path).ok().map(|bytes| Arc::new(Ini::parse(&decode(&bytes))));
    cache.insert(path.to_path_buf(), ini.clone());
    ini
}

/// As retail, a key matches anywhere in the line, so `Class=` also matches inside `MetaClass=`.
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

pub(crate) fn subtitle_index(tags: Option<&Value>, tag: &str) -> Option<i32> {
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

fn registry(dir: &Path, language: &str) -> Arc<[RegistryEntry]> {
    let key = (dir.to_path_buf(), language.to_owned());
    if let Ok(cache) = REGISTRY_CACHE.lock()
        && let Some(entries) = cache.get(&key)
    {
        return entries.clone();
    }
    let mut files: Vec<(String, String)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| name.rsplit_once('.').map(|(stem, extension)| (stem.to_owned(), extension.to_owned())))
        .collect();
    files.sort_by_cached_key(|(stem, extension)| format!("{stem}.{extension}").to_uppercase());
    let mut entries = Vec::new();
    for (stem, _) in files.iter().filter(|(_, extension)| extension.eq_ignore_ascii_case(INTERNATIONAL)) {
        let localized = load_ini(&dir.join(format!("{stem}.{language}"))).filter(|ini| !ini.section(PUBLIC_SECTION).is_empty());
        if let Some(ini) = localized.or_else(|| load_ini(&dir.join(format!("{stem}.{INTERNATIONAL}")))) {
            entries.extend(ini.get_all(PUBLIC_SECTION, OBJECT_KEY).map(registry_entry));
        }
    }
    let languages = files.iter().filter(|(stem, extension)| stem.eq_ignore_ascii_case(CORE_PACKAGE) && !NOT_LANGUAGES.iter().any(|not| extension.eq_ignore_ascii_case(not)));
    entries.extend(languages.map(|(_, extension)| RegistryEntry { name: extension.clone(), class: NAME_CLASS.to_owned(), meta_class: LANGUAGE_CLASS.to_owned(), description: String::new() }));
    let entries: Arc<[RegistryEntry]> = entries.into();
    if let Ok(mut cache) = REGISTRY_CACHE.lock() {
        cache.insert(key, entries.clone());
    }
    entries
}

fn wildcard(pattern: &str, name: &str) -> bool {
    fn go(p: &[char], n: &[char]) -> bool {
        match p.split_first() {
            None => n.is_empty(),
            Some((&'*', rest)) => (0..=n.len()).any(|skip| go(rest, &n[skip..])),
            Some((&c, rest)) => n.split_first().is_some_and(|(&d, tail)| (c == '?' || c.eq_ignore_ascii_case(&d)) && go(rest, tail)),
        }
    }
    let n: Vec<char> = name.chars().collect();
    let matches = |pattern: &str| go(&pattern.chars().collect::<Vec<_>>(), &n);
    // As on Windows, a trailing ".*" also matches a name without a dot, so "*.*" matches every name.
    matches(pattern) || pattern.strip_suffix(".*").is_some_and(matches)
}

fn eval_curve(points: &[(f32, f32)], x: f32) -> f32 {
    match points {
        [first, .., last] if first.0 <= x && x <= last.0 => points.windows(2).find(|w| x <= w[1].0).map_or(0.0, |w| {
            let alpha = (x - w[0].0) / (w[1].0 - w[0].0);
            (w[1].1 - w[0].1) * alpha + w[0].1
        }),
        _ => 0.0,
    }
}

fn curve_points(value: Option<&Value>) -> Vec<(f32, f32)> {
    let Some(Value::Struct(members)) = value else { return Vec::new() };
    let Some(Value::Array(points)) = members.first() else { return Vec::new() };
    points
        .iter()
        .filter_map(|point| match point {
            Value::Struct(m) => Some((m.first().map_or(0.0, float), m.get(1).map_or(0.0, float))),
            _ => None,
        })
        .collect()
}

fn prefixed_maps(files: Vec<String>, prefix: &str) -> Vec<String> {
    let mut seen = FxHashSet::default();
    files.into_iter().filter(|file| file.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix)) && seen.insert(file.to_ascii_lowercase())).collect()
}

fn step_map(maps: &[String], current: &str, dir: i32) -> String {
    let next = match maps.iter().position(|map| map == current) {
        Some(index) => match index as i64 + i64::from(dir) {
            next if next < 0 => maps.len() as i64 - 1,
            next if next >= maps.len() as i64 => 0,
            next => next,
        },
        None => 0,
    };
    usize::try_from(next).ok().and_then(|i| maps.get(i)).cloned().unwrap_or_default()
}

fn data_path(data_dir: Option<&Path>, path: &str) -> Option<PathBuf> {
    let path = PathBuf::from(path.replace('\\', "/"));
    if path.is_absolute() {
        return None;
    }
    Some(data_dir?.join("System").join(path))
}

fn data_write_path(data_dir: Option<&Path>, path: &str) -> Option<PathBuf> {
    let path = data_path(data_dir, path)?;
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    Some(path)
}

fn data_read_path(data_dir: Option<&Path>, path: &str) -> Option<PathBuf> {
    data_path(data_dir, path).filter(|path| path.exists())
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
    fn script_error(&mut self, this: Option<ObjectId>, text: &str) -> Result<(), Error> {
        let line = format!("Log: {}", self.frame_text(text));
        self.diagnostics.log.push(line);
        if let Some(this) = this {
            self.destroy(this)?;
        }
        Ok(())
    }

    pub(crate) fn frame_text(&self, text: &str) -> String {
        let Some(caller) = self.script_caller else { return text.to_owned() };
        let object = caller.this.map_or_else(
            || p2_package::NAME_NONE.to_owned(),
            |this| {
                let object = self.store.object(this);
                format!("{} {}", self.store.name(object.class_name), object.path)
            },
        );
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

    fn map_exists(&self, wanted: &str) -> bool {
        let at = wanted.len().wrapping_sub(MAP_FILE_SUFFIX.len());
        let wanted = if wanted.get(at..).is_some_and(|end| end.eq_ignore_ascii_case(MAP_FILE_SUFFIX)) { &wanted[..at] } else { wanted };
        self.map_stems().iter().any(|stem| stem.eq_ignore_ascii_case(wanted))
    }

    pub(crate) fn util_native(&mut self, native: group::Util, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        let value = match native {
            // Retail floors through a 32-bit int: out of range or NaN gives i32::MIN.
            group::Util::Floor => Value::Float(match f64::from(float_arg(args, 0)).floor() {
                floored if (-2_147_483_648.0..2_147_483_648.0).contains(&floored) => floored as i32,
                _ => i32::MIN,
            } as f32),
            group::Util::Localize => Value::Str(self.localize(str_arg(args, 0), str_arg(args, 1), str_arg(args, 2)).into()),
            group::Util::InterpCurveEval => Value::Float(eval_curve(&curve_points(args.first()), float_arg(args, 1))),
            group::Util::LoadFileToString => {
                let loaded = std::fs::read(self.read_path(str_arg(args, 1))).ok().map(|bytes| decode(&bytes));
                let found = loaded.is_some();
                set_out(args, 0, Value::Str(loaded.unwrap_or_default().into()));
                Value::Bool(found)
            }
            group::Util::SaveStringToFile => Value::Bool(!str_arg(args, 0).is_empty() && std::fs::write(self.write_path(str_arg(args, 1)), encode(str_arg(args, 0))).is_ok()),
            group::Util::FindFiles => {
                let pattern = str_arg(args, 0).replace('\\', "/");
                let (folder, file_pattern) = pattern.rsplit_once('/').unwrap_or((".", &pattern));
                let (files, dirs) = (bool_arg(args, 1), bool_arg(args, 2));
                let folders = [data_path(self.options.data_dir.as_deref(), folder), Some(self.resolve_path(folder))];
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
                    let path = self.write_path(&name);
                    let opened = std::fs::OpenOptions::new().create(true).append(true).open(&path).is_ok();
                    if opened {
                        self.host.logs.insert(this, path);
                    } else {
                        self.host.logs.remove(&this);
                    }
                    self.store.set(this, classes::FileLog::LogFileName, Value::Str(name.into()));
                    self.store.set(this, classes::FileLog::LogAr, Value::Int(if opened { OPEN_ARCHIVE } else { 0 }));
                }
                return Ok(None);
            }
            group::Util::Logf => {
                let path = this.and_then(|this| self.host.logs.get(&this).cloned());
                if let Some(mut file) = path.and_then(|path| std::fs::OpenOptions::new().append(true).open(path).ok()) {
                    use std::io::Write;
                    let mut line: Vec<u8> = str_arg(args, 0).chars().map(|c| u8::try_from(c).unwrap_or(0x7F)).collect();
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
                self.script_error(this, str_arg(args, 0))?;
                return Ok(None);
            }
            group::Util::GetURLMap | group::Util::GetMapFileName => Value::Str(self.map_name.clone().into()),
            group::Util::GetMapName => Value::Str(self.get_map_name(str_arg(args, 0), str_arg(args, 1), int_arg(args, 2)).into()),
            group::Util::DoesMapExist => Value::Bool(self.map_exists(str_arg(args, 0))),
            group::Util::GetAddressURL => Value::Str(format!(":{}", self.config_value("URL", "Port").unwrap_or_else(|| DEFAULT_PORT.to_owned())).into()),
            group::Util::GetNetworkNumber | group::Util::GetPlayerNetworkAddress => Value::Str(String::new().into()),
            group::Util::GetDefaultURL => Value::Str(self.config_value(DEFAULT_PLAYER_SECTION, str_arg(args, 0)).unwrap_or_default().into()),
            group::Util::UpdateURL => {
                crate::travel::add_option(&mut self.last_url_options, &format!("{}={}", str_arg(args, 0), str_arg(args, 1)));
                if bool_arg(args, 2) {
                    self.save_setting(DEFAULT_PLAYER_SECTION, str_arg(args, 0), str_arg(args, 1));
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
                if this.is_some_and(|this| self.store.read_or(this, classes::PlayerController::Player, None).is_some()) {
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

    pub(crate) fn system_dir(&self) -> Option<PathBuf> {
        self.loader.find("engine").and_then(Path::parent).map(Path::to_path_buf)
    }

    pub(crate) fn resolve_path(&self, path: &str) -> PathBuf {
        let path = PathBuf::from(path.replace('\\', "/"));
        match (path.is_absolute(), self.system_dir()) {
            (false, Some(dir)) => dir.join(path),
            _ => path,
        }
    }

    fn write_path(&self, path: &str) -> PathBuf {
        data_write_path(self.options.data_dir.as_deref(), path).unwrap_or_else(|| self.resolve_path(path))
    }

    fn read_path(&self, path: &str) -> PathBuf {
        data_read_path(self.options.data_dir.as_deref(), path).unwrap_or_else(|| self.resolve_path(path))
    }

    fn language(&self) -> String {
        self.config_value(ENGINE_SECTION, LANGUAGE_KEY).filter(|l| !l.is_empty()).unwrap_or_else(|| INTERNATIONAL.to_owned())
    }

    pub(crate) fn localize(&mut self, section: &str, key: &str, package: &str) -> String {
        let language = self.language();
        if let Some(dir) = self.system_dir() {
            for extension in [language.as_str(), INTERNATIONAL] {
                if let Some(value) = load_ini(&dir.join(format!("{package}.{extension}"))).and_then(|ini| ini.get(section, key).map(|v| unquote(v).to_owned())) {
                    return value;
                }
            }
        }
        let language = if language.eq_ignore_ascii_case(INTERNATIONAL) { language.as_str() } else { INTERNATIONAL };
        self.diagnostics.log.push(format!("No localization: {package}.{section}.{key} ({language})"));
        format!("<?{language}?{package}.{section}.{key}?>")
    }

    fn next_skin_entry(&self, prefix: &str, current: &str, dir: i32) -> Option<RegistryEntry> {
        let entries = registry(&self.system_dir()?, &self.language());
        let textures: Vec<&RegistryEntry> = entries.iter().filter(|e| e.class.eq_ignore_ascii_case(TEXTURE_CLASS) && e.meta_class.is_empty()).collect();
        let index = next_skin(textures.iter().map(|e| e.name.as_str()), prefix, current, dir)?;
        textures.get(index).map(|e| (*e).clone())
    }

    fn registry_entry(&self, class: &str, index: i32) -> Option<RegistryEntry> {
        let meta_class = if class.contains('.') { class.to_owned() } else { format!("{}.{class}", self.class_package(class)?) };
        let entries = registry(&self.system_dir()?, &self.language());
        entries.iter().filter(|e| e.class.eq_ignore_ascii_case(NAME_CLASS) && e.meta_class.eq_ignore_ascii_case(&meta_class)).nth(usize::try_from(index).ok()?).cloned()
    }

    fn map_stems(&self) -> Vec<String> {
        let (mut stems, mut seen) = (Vec::new(), FxHashSet::default());
        for file in self.map_files() {
            let stem = file.rsplit_once('.').map_or(file.as_str(), |(stem, _)| stem).to_owned();
            if seen.insert(stem.to_ascii_lowercase()) {
                stems.push(stem);
            }
        }
        stems
    }

    fn get_map_name(&self, prefix: &str, map_name: &str, dir: i32) -> String {
        step_map(&prefixed_maps(self.map_files(), prefix), map_name, dir)
    }

    fn reset_key_bindings(&mut self) -> Result<(), Error> {
        let Some(defaults) = self.system_dir().and_then(|dir| load_ini(&dir.join("DefUser.ini"))) else { return Ok(()) };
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

    fn subtitle_time(&self) -> f32 {
        self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0))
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
        let now = self.subtitle_time();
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

    pub(crate) fn subtitle_tick(&mut self) -> Result<(), Error> {
        const TIME: usize = 2;
        let (Some(manager), Some(player)) = (self.subtitle_manager(), self.player()) else { return Ok(()) };
        let now = self.subtitle_time();
        let pending_at = |index| self.store.element_of(manager, classes::SubtitleManager::PendingSounds, index);
        if !(0..).map_while(pending_at).any(|entry| has_expired(&entry, TIME, now)) {
            return Ok(());
        }
        let mut pending = self.subtitle_array(manager, classes::SubtitleManager::PendingSounds);
        let due = take_expired(&mut pending, TIME, now);
        self.store.set(manager, classes::SubtitleManager::PendingSounds, Value::Array(pending));
        for entry in due {
            let member = |member| subtitle_member(&entry, member).cloned().unwrap_or(Value::Object(None));
            self.event(player, crate::states::Event::CallSubtitle, [member(0), member(3), member(4), member(1)])?;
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
    fn curve_interpolates_inside_and_answers_zero_outside() {
        let points = [(0.0, 5.0), (1.0, 10.0), (3.0, 30.0)];
        assert_eq!(eval_curve(&points, -1.0), 0.0);
        assert_eq!(eval_curve(&points, 0.0), 5.0);
        assert_eq!(eval_curve(&points, 1.0), 10.0);
        assert_eq!(eval_curve(&points, 2.0), 20.0);
        assert_eq!(eval_curve(&points, 3.0), 30.0);
        assert_eq!(eval_curve(&points, 9.0), 0.0);
        assert_eq!(eval_curve(&[(0.0, 5.0)], 0.0), 0.0);
        assert_eq!(eval_curve(&[], 1.0), 0.0);
    }

    #[test]
    fn map_names_keep_their_extension_and_match_case_exactly() {
        let files = ["DM-a.fuk", "dm-A.FUK", "DM-b.fuk", "CTF-x.fuk", "dm-c.fuk"].map(str::to_owned).to_vec();
        let maps = prefixed_maps(files, "DM-");
        assert_eq!(maps, ["DM-a.fuk", "DM-b.fuk", "dm-c.fuk"]);
        assert_eq!(step_map(&maps, "DM-b.fuk", 1), "dm-c.fuk");
        assert_eq!(step_map(&maps, "dm-c.fuk", 1), "DM-a.fuk");
        assert_eq!(step_map(&maps, "DM-a.fuk", -1), "dm-c.fuk");
        assert_eq!(step_map(&maps, "DM-a.fuk", -5), "dm-c.fuk");
        assert_eq!(step_map(&maps, "DM-a.fuk", 5), "DM-a.fuk");
        assert_eq!(step_map(&maps, "DM-B.fuk", 1), "DM-a.fuk");
        assert_eq!(step_map(&maps, "DM-b", 1), "DM-a.fuk");
        assert_eq!(step_map(&[], "DM-b.fuk", 1), "");
    }

    #[test]
    fn wildcards() {
        assert!(wildcard("*.fuk", "Foo.FUK"));
        assert!(wildcard("a?c*", "abcd"));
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
        let names = |language: &str| registry(&dir, language).iter().map(|entry| (entry.name.clone(), entry.meta_class.clone())).collect::<Vec<_>>();
        let pawn = |name: &str| (name.to_owned(), "Engine.Pawn".to_owned());
        let language = ("int".to_owned(), LANGUAGE_CLASS.to_owned());
        assert_eq!(names("int"), [pawn("A.Int"), pawn("B.Int"), language.clone()]);
        assert_eq!(names("det"), [pawn("A.Det"), pawn("B.Int"), language]);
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
    fn floor_save_and_localize_follow_retail() {
        let empty = std::env::temp_dir();
        let loader = p2_package::Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let call = |vm: &mut Vm<_>, name: &str, args: &mut [Value]| vm.call_native(name, None, args).unwrap();
        assert_eq!(call(&mut vm, "Floor", &mut [Value::Float(-1.5)]), Some(Value::Float(-2.0)));
        assert_eq!(call(&mut vm, "Floor", &mut [Value::Float(1e10)]), Some(Value::Float(-2_147_483_648.0)));
        assert_eq!(call(&mut vm, "Floor", &mut [Value::Float(f32::NAN)]), Some(Value::Float(-2_147_483_648.0)));
        assert_eq!(call(&mut vm, "SaveStringToFile", &mut [Value::Str("".into()), Value::Str("p2-empty.txt".into())]), Some(Value::Bool(false)));
        let mut system = Ini::default();
        system.set(ENGINE_SECTION, LANGUAGE_KEY, "det");
        vm.add_config("System", system);
        let text = |text: &str| Value::Str(text.into());
        assert_eq!(call(&mut vm, "Localize", &mut [text("Sec"), text("Key"), text("Pkg")]), Some(text("<?int?Pkg.Sec.Key?>")));
    }

    #[test]
    fn utf16_files_read_in_either_byte_order() {
        assert_eq!(decode(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
        assert_eq!(decode(&[0xFE, 0xFF, 0]), "\u{FE}\u{FF}\0");
    }

    #[test]
    fn kill_message_and_utf16() {
        assert_eq!(parse_kill_message("A", "B", "%k beat %o"), "A beat B");
        assert_eq!(parse_kill_message("A", "B", "%k and %k"), "A and %k");
        assert_eq!(parse_kill_message("%o", "B", "%k died"), "B died");
        assert_eq!(parse_kill_message("A", "B", "nobody"), "");
        assert_eq!(decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
        assert_eq!(decode(&[0xFF, 0xFE, b'h']), "\u{FF}\u{FE}h");
        assert_eq!(decode(&[b'a', 0xE9]), "a\u{E9}");
    }

    #[test]
    fn saved_text_is_ansi_unless_a_char_needs_utf16() {
        assert_eq!(encode("a\u{E9}"), [b'a', 0xE9]);
        assert_eq!(encode("\u{263A}"), [0xFF, 0xFE, 0x3A, 0x26]);
        assert_eq!(decode(&encode("x\u{263A}")), "x\u{263A}");
    }

    #[test]
    fn writes_go_to_the_data_folder_and_read_back() {
        let data = std::env::temp_dir().join("p2-util-natives-data-folder");
        let written = data_write_path(Some(&data), "Sub\\Note.txt").expect("a relative path has a data path");
        assert_eq!(written, data.join("System").join("Sub/Note.txt"));
        assert!(written.parent().is_some_and(Path::is_dir));
        std::fs::write(&written, "hi").expect("writing the test file");
        assert_eq!(data_read_path(Some(&data), "Sub/Note.txt"), Some(written));
        assert_eq!(data_read_path(Some(&data), "Sub/Other.txt"), None);
        let absolute = std::env::temp_dir().join("x.txt").display().to_string();
        assert_eq!(data_write_path(Some(&data), &absolute), None);
        assert_eq!(data_write_path(None, "Note.txt"), None);
        assert_eq!(data_read_path(None, "Note.txt"), None);
    }
}
