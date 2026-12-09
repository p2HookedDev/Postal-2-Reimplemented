use std::sync::Arc;

pub use p2_handoff::VideoMode;
use rustc_hash::FxHashMap;

use crate::Prop;
use crate::enums::EInputAction;
use crate::{ClassId, Error, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const PROCESS_MESSAGE: &str = "Process_Message";
/// Retail passes a viewport message's type number as its life; console output has type Log, number 760.
pub(crate) const LOG_MESSAGE_LIFE: f32 = 760.0;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pointer {
    #[default]
    Captured,
    Drawn,
    System,
}

#[derive(Debug, Default)]
pub(crate) struct Client {
    pub master: Option<ObjectId>,
    pub viewport: Option<ObjectId>,
    pub engine: Option<ObjectId>,
    keys: Option<Arc<[String]>>,
    key_codes: FxHashMap<String, u8>,
    pub cinematics: bool,
    pub cinematics_ratio: Option<f32>,
    pub menu_exclusive: i32,
    pub video_modes: &'static [VideoMode],
}

const CINEMATICS_RATIO: f32 = 1.66;
const GAME_ENGINE: &str = "GameEngine";
const CANVAS: &str = "Canvas";
const ENGINE: &str = "Engine";
pub(crate) const INPUT_KEYS: &str = "Engine.Interactions.EInputKey";

#[derive(Clone, Copy)]
pub(crate) enum EngineClass {
    GameEngine,
    Canvas,
    Input,
}

impl EngineClass {
    fn name(self) -> &'static str {
        match self {
            Self::GameEngine => GAME_ENGINE,
            Self::Canvas => CANVAS,
            Self::Input => crate::input::INPUT_CLASS,
        }
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn init_client(&mut self) -> Result<(), Error> {
        let class = self.find_class("Engine", "InteractionMaster")?;
        let master = self.new_object(class, None);
        self.host.client.master = Some(master);
        let console = self.add_interaction(master, "ini:Engine.Engine.Console", None)?;
        if console.is_some() {
            self.store.set(master, classes::InteractionMaster::Console, Value::Object(console));
        }
        let class = self.find_class("Engine", "Player")?;
        let viewport = self.new_object(class, None);
        self.store.set(viewport, classes::Player::InteractionMaster, Value::Object(Some(master)));
        self.host.client.viewport = Some(viewport);
        let menu = self.add_interaction(master, "ini:Engine.Engine.BaseMenu", Some(viewport))?;
        if menu.is_some() {
            self.store.set(master, classes::InteractionMaster::BaseMenu, Value::Object(menu));
        }
        self.add_interaction(master, "ini:Engine.Engine.DefaultPlayerMenu", Some(viewport))?;
        Ok(())
    }

    pub fn add_viewport_interaction(&mut self, package: &str, class: &str) -> Result<bool, Error> {
        let (Some(master), Some(viewport)) = (self.host.client.master, self.host.client.viewport) else { return Ok(false) };
        if self.find_class(package, class).is_err() {
            return Ok(false);
        }
        Ok(self.add_interaction(master, &format!("{package}.{class}"), Some(viewport))?.is_some())
    }

    pub fn viewport(&self) -> Option<ObjectId> {
        self.host.client.viewport
    }

    pub(crate) fn engine(&mut self) -> Result<ObjectId, Error> {
        if let Some(engine) = self.host.client.engine {
            return Ok(engine);
        }
        let class = self.engine_class(EngineClass::GameEngine)?;
        let engine = self.new_object(class, None);
        self.host.client.engine = Some(engine);
        Ok(engine)
    }

    pub(crate) fn engine_class(&mut self, which: EngineClass) -> Result<ClassId, Error> {
        let configured = self.ini_name(&format!("{}.{}", crate::config::ENGINE_SECTION, which.name())).and_then(|path| {
            let (package, name) = path.split_once('.')?;
            self.load_package(package);
            self.find_class(package, name).ok()
        });
        match configured.filter(|&class| self.extends(class, which)) {
            Some(class) => Ok(class),
            None => self.find_class(ENGINE, which.name()),
        }
    }

    /// A script class may extend an Engine class only native code declares, so its top loaded class has no parent
    /// here and the parent its package imports decides.
    pub(crate) fn extends(&self, class: ClassId, which: EngineClass) -> bool {
        let native_parent = || {
            let root = self.store.class(self.store.ancestors(class).last()?);
            let loaded = self.loader.package(root.package);
            let index = loaded.package.exports.get(root.export)?.super_index;
            (index < 0).then(|| p2_package::import_path(&loaded.package, index.unsigned_abs() as usize - 1))
        };
        self.class_is_a(class, which.name()) || native_parent().is_some_and(|path| path.eq_ignore_ascii_case(&format!("{ENGINE}.{}", which.name())))
    }

    pub fn set_mouse_position(&mut self, x: f32, y: f32) {
        let Some(viewport) = self.host.client.viewport else { return };
        self.store.set(viewport, classes::Player::bWindowsMouseAvailable, Value::Bool(true));
        self.store.set(viewport, classes::Player::WindowsMouseX, Value::Float(x));
        self.store.set(viewport, classes::Player::WindowsMouseY, Value::Float(y));
    }

    pub fn cinematics(&self) -> Option<f32> {
        let client = &self.host.client;
        client.cinematics.then(|| client.cinematics_ratio.unwrap_or(CINEMATICS_RATIO))
    }

    pub fn shows_mouse(&self) -> bool {
        self.host.client.viewport.is_some_and(|viewport| self.store.read_or(viewport, classes::Player::bShowWindowsMouse, false))
    }

    pub fn pointer(&self) -> Pointer {
        let menu = self.host.client.master.and_then(|master| self.store.read_or(master, classes::InteractionMaster::BaseMenu, None));
        match (self.shows_mouse(), menu.is_some_and(|menu| self.store.read_or(menu, Prop::bWindowVisible, false))) {
            (false, _) => Pointer::Captured,
            (true, false) => Pointer::Drawn,
            (true, true) => Pointer::System,
        }
    }

    pub fn set_video_modes(&mut self, modes: &'static [VideoMode]) {
        self.host.client.video_modes = modes;
    }

    pub(crate) fn supported_resolution(&self, command: &str) -> String {
        let Some((_, number)) = command.split_once("index=") else { return String::new() };
        let index = number.split_whitespace().next().and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
        self.host.client.video_modes.get(index).map_or(String::new(), |mode| format!("{}x{}x{}x{}", mode.width, mode.height, mode.refresh_rate, mode.bit_depth))
    }

    fn add_interaction(&mut self, master: ObjectId, name: &str, owner: Option<ObjectId>) -> Result<Option<ObjectId>, Error> {
        let Some(function) = self.find_object_function(master, "AddInteraction")? else { return Ok(None) };
        let Some(class) = self.store.object(master).class else { return Ok(None) };
        let args = vec![Value::Str(name.into()), Value::Object(owner)];
        Ok(match self.call(&function, Some(master), class, args)? {
            Some(Value::Object(interaction)) => interaction,
            _ => None,
        })
    }

    pub(crate) fn interactions_key_event(&mut self, key: &str, action: EInputAction, delta: f32) -> Result<bool, Error> {
        let (Some(master), Some(key)) = (self.host.client.master, self.input_key(key)) else { return Ok(false) };
        let Some(function) = self.find_object_function(master, "Process_KeyEvent")? else { return Ok(false) };
        let Some(class) = self.store.object(master).class else { return Ok(false) };
        for list in self.interaction_lists(master).into_iter().flatten() {
            let args = vec![list, Value::Byte(key), Value::Byte(action as u8), Value::Float(delta)];
            if self.call(&function, Some(master), class, args)?.as_ref().is_some_and(crate::interp::truthy) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn typed(&mut self, text: &str) -> Result<(), Error> {
        let Some(master) = self.host.client.master else { return Ok(()) };
        let Some(function) = self.find_object_function(master, "Process_KeyType")? else { return Ok(()) };
        let Some(class) = self.store.object(master).class else { return Ok(()) };
        for c in text.chars().filter(|c| !c.is_control()) {
            let key = u8::try_from(u32::from(c)).unwrap_or(0);
            for list in self.interaction_lists(master).into_iter().flatten() {
                let args = vec![list, Value::Byte(key), Value::Str(c.to_string().into())];
                if self.call(&function, Some(master), class, args)?.as_ref().is_some_and(crate::interp::truthy) {
                    break;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn is_key_bound(&mut self, query: &str) -> bool {
        let mut parts = query.split_whitespace();
        let (Some(Ok(code)), Some(command)) = (parts.next().map(str::parse::<usize>), parts.next()) else { return false };
        self.load_keys();
        let Some(key) = self.host.client.keys.as_ref().and_then(|keys| keys.get(code)).map(|k| k.to_ascii_lowercase()) else { return false };
        self.key_binding(&key).is_some_and(|binding| binding.to_ascii_lowercase().contains(&command.to_ascii_lowercase()))
    }

    pub(crate) fn input_command(&mut self, command: &str) -> Option<String> {
        let (verb, rest) = input_verb(command)?;
        self.load_keys();
        let keys = self.host.client.keys.clone().unwrap_or_default();
        let commands = |vm: &Self, key: &str| -> Vec<String> {
            vm.key_binding(&key.to_ascii_lowercase()).map(|b| b.split('|').map(|c| c.trim().to_ascii_uppercase()).collect()).unwrap_or_default()
        };
        let nth = |vm: &Self, n: usize, test: &dyn Fn(&str) -> bool| {
            keys.iter().enumerate().filter(|(_, key)| commands(vm, key).iter().any(|c| test(c))).nth(n).map(|(i, key)| (i, key.clone()))
        };
        let quoted = |rest: &str| -> (String, usize) {
            let (text, tail) = match rest.strip_prefix('"').and_then(|r| r.split_once('"')) {
                Some((text, tail)) => (text.to_owned(), tail),
                None => rest.split_once(char::is_whitespace).map_or_else(|| (rest.to_owned(), ""), |(a, b)| (a.to_owned(), b)),
            };
            (text, tail.trim().parse().unwrap_or(0))
        };
        Some(match verb {
            InputVerb::KeyName => keys.get(rest.parse::<usize>().ok()?).cloned().unwrap_or_default(),
            InputVerb::KeyNo => self.input_key(rest).map_or(String::new(), |k| k.to_string()),
            InputVerb::KeyBinding => self.key_binding(&rest.to_ascii_lowercase()).unwrap_or_default().to_owned(),
            InputVerb::IsKeyDown => {
                let down = keys.get(rest.parse::<usize>().unwrap_or(0)).is_some_and(|key| self.key_down(key));
                (if down { "1" } else { "0" }).to_owned()
            }
            InputVerb::MenuExclusiveMode => match rest.split_whitespace().next() {
                Some(number) => {
                    self.host.client.menu_exclusive = number.parse().unwrap_or(0);
                    "1".to_owned()
                }
                None => "0".to_owned(),
            },
            InputVerb::Binding2KeyStr | InputVerb::Binding2KeyVal => {
                let (wanted, n) = quoted(rest);
                let wanted = wanted.to_ascii_uppercase();
                let found = nth(self, n, &|c| c == wanted);
                match (verb, found) {
                    (InputVerb::Binding2KeyVal, Some((i, _))) => i.to_string(),
                    (InputVerb::Binding2KeyVal, None) => "0".to_owned(),
                    (_, found) => found.map(|(_, key)| key).unwrap_or_default(),
                }
            }
            InputVerb::FindAxis => {
                let (axis, n) = quoted(rest);
                let prefix = format!("AXIS {}", axis.to_ascii_uppercase());
                nth(self, n, &|c| c.starts_with(&prefix)).map(|(i, _)| i.to_string()).unwrap_or_default()
            }
            InputVerb::MoveBind | InputVerb::LookBind => {
                const MOVE: [&str; 6] = ["MOVEFORWARD", "MOVEBACKWARD", "STRAFELEFT", "STRAFERIGHT", "AXIS ABASEY", "AXIS ASTRAFE"];
                const LOOK: [&str; 8] =
                    ["LOOKUP", "LOOKDOWN", "TURNLEFT", "TURNRIGHT", "AXIS AMOUSEX", "AXIS AMOUSEY", "AXIS ALOOKUP", "AXIS ABASEX"];
                let list: &[&str] = if verb == InputVerb::MoveBind { &MOVE } else { &LOOK };
                let n = rest.parse().unwrap_or(0);
                nth(self, n, &|c| list.iter().any(|w| c.starts_with(w))).map(|(_, key)| key).unwrap_or_default()
            }
        })
    }

    fn input_key(&mut self, key: &str) -> Option<u8> {
        self.load_keys();
        self.host.client.key_codes.get(&key.to_ascii_lowercase()).copied()
    }

    pub(crate) fn input_property(&mut self, property: &str) -> bool {
        self.load_keys();
        let name = property.split_once('[').map_or(property, |(name, _)| name);
        name.eq_ignore_ascii_case(crate::input::ALIASES) || (name.len() == property.len() && self.host.client.key_codes.contains_key(&property.to_ascii_lowercase()))
    }

    fn load_keys(&mut self) {
        if self.host.client.keys.is_none() {
            let names = self.enum_names(INPUT_KEYS);
            let names: Arc<[String]> = names.map(|names| names.iter().map(|name| name.strip_prefix("IK_").unwrap_or(name).to_owned()).collect()).unwrap_or_default();
            let mut codes = FxHashMap::default();
            for (code, name) in names.iter().enumerate() {
                if let Ok(code) = u8::try_from(code) {
                    codes.entry(name.to_ascii_lowercase()).or_insert(code);
                }
            }
            self.host.client.key_codes = codes;
            self.host.client.keys = Some(names);
        }
    }

    fn interaction_lists(&self, master: ObjectId) -> [Option<Value>; 2] {
        let global = self.store.get(master, classes::InteractionMaster::GlobalInteractions);
        let local = self.host.client.viewport.and_then(|viewport| self.store.get(viewport, classes::Player::LocalInteractions));
        [global, local]
    }

    pub(crate) fn process_message(&mut self, text: &str, life: f32) -> Result<(), Error> {
        let Some(master) = self.host.client.master else { return Ok(()) };
        for list in self.interaction_lists(master).into_iter().flatten() {
            self.event(master, PROCESS_MESSAGE, [Value::Str(text.into()), Value::Float(life), list])?;
        }
        Ok(())
    }

    pub fn process_interactions(&mut self, event: &str, argument: Value, order: InteractionOrder) -> Result<(), Error> {
        let Some(master) = self.host.client.master else { return Ok(()) };
        let [global, local] = self.interaction_lists(master);
        let lists = match order {
            InteractionOrder::LocalFirst => [local, global],
            InteractionOrder::GlobalFirst => [global, local],
        };
        for list in lists.into_iter().flatten() {
            self.event(master, event, [list, argument.clone()])?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionOrder {
    GlobalFirst,
    LocalFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InputVerb {
    KeyName,
    KeyNo,
    KeyBinding,
    Binding2KeyStr,
    Binding2KeyVal,
    FindAxis,
    MoveBind,
    LookBind,
    IsKeyDown,
    MenuExclusiveMode,
}

const INPUT_VERBS: [(&str, InputVerb); 10] = [
    ("KEYNAME", InputVerb::KeyName),
    ("KEYNO", InputVerb::KeyNo),
    ("KEYBINDING", InputVerb::KeyBinding),
    ("BINDING2KEYSTR", InputVerb::Binding2KeyStr),
    ("BINDING2KEYVAL", InputVerb::Binding2KeyVal),
    ("FINDAXIS", InputVerb::FindAxis),
    ("MOVEBIND", InputVerb::MoveBind),
    ("LOOKBIND", InputVerb::LookBind),
    ("ISKEYDOWN", InputVerb::IsKeyDown),
    ("MENUEXCLUSIVEMODE", InputVerb::MenuExclusiveMode),
];

fn input_verb(command: &str) -> Option<(InputVerb, &str)> {
    let command = command.trim();
    let (verb, rest) = command.split_once(char::is_whitespace).unwrap_or((command, ""));
    INPUT_VERBS.iter().find(|(word, _)| word.eq_ignore_ascii_case(verb)).map(|&(_, parsed)| (parsed, rest.trim()))
}

#[cfg(test)]
mod tests {
    use p2_package::Loader;

    use crate::{Value, Vm};

    #[test]
    fn input_verbs_match_the_whole_first_word_in_any_case() {
        use super::{InputVerb, input_verb};
        assert_eq!(input_verb("  keyname 5 "), Some((InputVerb::KeyName, "5")));
        assert_eq!(input_verb("BINDING2KEYVAL \"Fire\" 1"), Some((InputVerb::Binding2KeyVal, "\"Fire\" 1")));
        assert_eq!(input_verb("MoveBind"), Some((InputVerb::MoveBind, "")));
        assert_eq!(input_verb("KEYNAMES 5"), None);
    }

    #[test]
    fn cinematics_command() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let command = |vm: &mut Vm<&Loader>, text: &str| {
            assert_eq!(vm.call_native("ConsoleCommand", None, &mut [Value::Str(text.into())]).unwrap(), Some(Value::Str(String::new().into())), "{text}");
        };
        assert_eq!(vm.cinematics(), None);
        command(&mut vm, "CINEMATICS 1");
        assert_eq!(vm.cinematics(), Some(1.66));
        command(&mut vm, "CINEMATICS 0");
        assert_eq!(vm.cinematics(), None);
        command(&mut vm, "cinematics");
        assert_eq!(vm.cinematics(), Some(1.66));
        command(&mut vm, "CINEMATICSRATIO 2.35");
        assert_eq!(vm.cinematics(), Some(2.35));
        command(&mut vm, "CINEMATICS");
        assert_eq!(vm.cinematics(), None);
    }

    #[test]
    fn console_command_answers() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let answer = |vm: &mut Vm<&Loader>, text: &str| match vm.call_native("ConsoleCommand", None, &mut [Value::Str(text.into())]).unwrap() {
            Some(Value::Str(answer)) => answer,
            other => panic!("{text}: {other:?}"),
        };
        assert_eq!(answer(&mut vm, "ISKEYDOWN 18"), "0".into());
        assert_eq!(answer(&mut vm, "MENUEXCLUSIVEMODE 1"), "1".into());
        assert_eq!(vm.host.client.menu_exclusive, 1);
        assert_eq!(answer(&mut vm, "MENUEXCLUSIVEMODE 0"), "1".into());
        assert_eq!(vm.host.client.menu_exclusive, 0);
        assert_eq!(answer(&mut vm, "MENUEXCLUSIVEMODE"), "0".into());

        vm.set_video_modes(&[
            crate::VideoMode { width: 1024, height: 768, refresh_rate: 60, bit_depth: 32 },
            crate::VideoMode { width: 1920, height: 1080, refresh_rate: 144, bit_depth: 32 },
        ]);
        assert_eq!(answer(&mut vm, "GETSUPPORTEDRESOLUTION INDEX=0"), "1024x768x60x32".into());
        assert_eq!(answer(&mut vm, "GETSUPPORTEDRESOLUTION INDEX=1"), "1920x1080x144x32".into());
        assert_eq!(answer(&mut vm, "GETSUPPORTEDRESOLUTION INDEX=2"), "".into());
        assert_eq!(answer(&mut vm, "GETSUPPORTEDRESOLUTION"), "".into());

        assert_eq!(answer(&mut vm, "SETMOUSE 12 34"), "".into());
        assert!(vm.host.commands.iter().any(|command| matches!(command, crate::HostCommand::SetMouse([12, 34]))));
        assert_eq!(answer(&mut vm, "MenuCancel"), "".into());

        let exe = std::env::current_exe().unwrap();
        vm.set_save_dir(exe.parent().unwrap().to_path_buf());
        let time = answer(&mut vm, &format!("GETFILETIMESTR {}", exe.file_name().unwrap().to_str().unwrap()));
        assert_eq!((time.len(), &time[4..5], &time[10..13], &time[15..16]), (18, "-", " : ", ":"), "{time}");
        assert_eq!(answer(&mut vm, "GETFILETIMESTR Save9999.usa"), "".into());
    }
}
