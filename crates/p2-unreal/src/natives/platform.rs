use crate::native_id::group;

use crate::{Error, HostCommand, Kind, LoaderRef, NameId, ObjectId, Value, Vm};
use super::{Source, bool_arg, int_arg, milliseconds_since_2000, name_arg, str_arg};
use crate::classes;
use crate::config::{ConfigFile, ConfigOf, ENGINE_SECTION};
use crate::travel::{TravelItems, TravelSource};

const FIRST_RUN: &str = "FirstRun";
const RENDER_DEVICE_KEY: &str = "RenderDevice";
const OPENGL_DEVICE: &str = "OpenGLDrv.OpenGLRenderDevice";
const D3D_DEVICE: &str = "D3DDrv.D3DRenderDevice";
const VERSION_INI: &str = "Version.ini";
const BUILD_DATE: &str = "Apr 17 2023 17:33:07";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Command {
    Zero,
    CurrentRes,
    Fullscreen,
    ColorDepth,
    DisplayCount,
    Ignored,
    ToggleFullscreen,
    FullscreenWindowed,
    SetRes,
    RenderDeviceOgl,
    SetRenderDeviceOgl,
    Picture(Picture),
    Cinematics,
    CinematicsRatio,
    SetMouse,
    SupportedResolution,
    FileTime,
    ResetFirstRun,
    NetSpeed,
    Disconnect,
    ShowMouse,
    HideMouse,
    Shot,
    Quit,
    Open,
    SaveGame,
    CheckSaveGame,
    GmTime,
    IsKeyBind,
    Set,
    Get,
    SoundReboot,
    Stat,
    Show,
    ShowActors,
    HideActors,
}

#[derive(Clone, Copy)]
enum Form {
    Whole,
    Args,
    Word,
    Prefix,
}

const COMMANDS: [(&str, Form, Command); 43] = [
    ("getping", Form::Whole, Command::Zero),
    ("getcurrentdisplaynumber", Form::Whole, Command::Zero),
    ("getrenderdeviceogl", Form::Whole, Command::RenderDeviceOgl),
    ("getcurrentres", Form::Whole, Command::CurrentRes),
    ("getfullscreen", Form::Whole, Command::Fullscreen),
    ("getcurrentcolordepth", Form::Whole, Command::ColorDepth),
    ("getdisplaycount", Form::Whole, Command::DisplayCount),
    ("flush", Form::Whole, Command::Ignored),
    ("togglefullscreen", Form::Whole, Command::ToggleFullscreen),
    ("setfullscreenwindowed", Form::Whole, Command::FullscreenWindowed),
    ("setres", Form::Args, Command::SetRes),
    ("setrenderdeviceogl", Form::Word, Command::SetRenderDeviceOgl),
    ("brightness", Form::Word, Command::Picture(Picture::Brightness)),
    ("contrast", Form::Word, Command::Picture(Picture::Contrast)),
    ("gamma", Form::Word, Command::Picture(Picture::Gamma)),
    ("cinematics", Form::Word, Command::Cinematics),
    ("cinematicsratio", Form::Word, Command::CinematicsRatio),
    ("setmouse", Form::Args, Command::SetMouse),
    ("getsupportedresolution", Form::Prefix, Command::SupportedResolution),
    ("getfiletimestr", Form::Args, Command::FileTime),
    ("menucancel", Form::Whole, Command::Ignored),
    ("toggleime", Form::Prefix, Command::Ignored),
    ("resetfirstrun", Form::Whole, Command::ResetFirstRun),
    ("netspeed", Form::Args, Command::NetSpeed),
    ("disconnect", Form::Whole, Command::Disconnect),
    ("showmouse", Form::Whole, Command::ShowMouse),
    ("hidemouse", Form::Whole, Command::HideMouse),
    ("shot", Form::Whole, Command::Shot),
    ("exit", Form::Whole, Command::Quit),
    ("quit", Form::Whole, Command::Quit),
    ("open", Form::Args, Command::Open),
    ("start", Form::Args, Command::Open),
    ("savegame", Form::Args, Command::SaveGame),
    ("checksavegame", Form::Args, Command::CheckSaveGame),
    ("getgmtime", Form::Whole, Command::GmTime),
    ("iskeybind", Form::Args, Command::IsKeyBind),
    ("set", Form::Args, Command::Set),
    ("get", Form::Args, Command::Get),
    ("sound_reboot", Form::Whole, Command::SoundReboot),
    ("stat", Form::Args, Command::Stat),
    ("showactors", Form::Word, Command::ShowActors),
    ("hideactors", Form::Word, Command::HideActors),
    ("show", Form::Args, Command::Show),
];

fn console_word(command: &str) -> Option<(Command, &str)> {
    let lower = command.to_ascii_lowercase();
    COMMANDS.iter().find_map(|&(word, form, parsed)| {
        let rest = lower.strip_prefix(word)?;
        let matched = match form {
            Form::Whole => rest.is_empty(),
            Form::Args => rest.starts_with(' '),
            Form::Word => rest.is_empty() || rest.starts_with(' '),
            Form::Prefix => true,
        };
        matched.then(|| (parsed, &command[word.len() + usize::from(matches!(form, Form::Args))..]))
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Picture {
    Brightness,
    Contrast,
    Gamma,
}

const PICTURE_STEP: f32 = 0.1;

impl Picture {
    fn key(self) -> &'static str {
        match self {
            Self::Brightness => "Brightness",
            Self::Contrast => "Contrast",
            Self::Gamma => "Gamma",
        }
    }

    fn value(self, arg: &str, now: f32) -> f32 {
        let (wrap_at, wrap_to, reset, low, high) = match self {
            Self::Brightness => (0.9, 0.0, 0.5, 0.0, 1.0),
            Self::Contrast => (0.9, 0.0, 0.5, 0.0, 2.0),
            Self::Gamma => (2.4, 0.5, 1.7, 0.5, 2.5),
        };
        let arg = arg.trim();
        if arg.starts_with('+') {
            if now >= wrap_at { wrap_to } else { now + PICTURE_STEP }
        } else if arg.is_empty() {
            reset
        } else {
            crate::config::atof(arg).clamp(low, high)
        }
    }

    fn message(self, value: f32) -> String {
        match self {
            Self::Gamma => format!("{} {value:.1}", self.key()),
            Self::Brightness | Self::Contrast => format!("{} {}", self.key(), (value * 10.0) as i32),
        }
    }
}

fn picture_command<L: LoaderRef>(vm: &mut Vm<L>, picture: Picture, arg: &str) -> Result<(), Error> {
    let key = picture.key();
    let now = vm.viewport_setting(key).trim().parse().unwrap_or(0.0);
    let value = picture.value(arg, now);
    vm.set_command(&format!("{} {key} {value}", crate::VIEWPORT_MANAGER))?;
    let Some(player) = vm.player() else { return Ok(()) };
    vm.event(player, crate::states::Event::ClientMessage, [Value::Str(picture.message(value).into()), Value::Name(NameId::NONE)])
}

const TIMING_BLOCKS: usize = 50;
const SCRIPT_LOG: &str = "ScriptLog";
const SCRIPT_WARNING: &str = "ScriptWarning";
const CORE_SYSTEM: &str = "Core.System";
const SUPPRESS: &str = "Suppress";

static LOG_TIMING: std::sync::Mutex<LogTiming> = std::sync::Mutex::new(LogTiming { depth: -1, begun: [0.0; TIMING_BLOCKS], last: None });

struct LogTiming {
    depth: i32,
    begun: [f64; TIMING_BLOCKS],
    last: Option<f64>,
}

impl LogTiming {
    fn text(&mut self, text: &str, now: f64) -> String {
        let last = self.last.replace(now).unwrap_or(now);
        let marker = |name: &str| text.find(name).map(|at| (at, at + name.len()));
        let made = if let Some(at) = marker("!TimeBeg!") {
            usize::try_from(self.depth + 1).ok().filter(|&depth| depth < TIMING_BLOCKS).map(|depth| {
                self.depth += 1;
                self.begun[depth] = now;
                (at, format!("[Begin timing block #{depth}]"))
            })
        } else if let Some(at) = marker("!TimeEnd!") {
            usize::try_from(self.depth).ok().map(|depth| {
                self.depth -= 1;
                (at, format!("[End timing block #{depth}: {:.5} seconds]", now - self.begun[depth]))
            })
        } else if let Some(at) = marker("!TimeLog!") {
            Some((at, format!("{:.5}", now - last)))
        } else {
            marker("!TimeAbs!").map(|at| (at, format!("{now:.5}")))
        };
        match made {
            Some(((start, end), made)) => format!("{}{made}{}", &text[..start], &text[end..]),
            None => text.to_owned(),
        }
    }
}

fn seconds() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64() + 16_777_216.0
}

const MASTERLESS_INTERACTION: &str = "Attempt to execute a console command through an Interaction that is without a master";

const SOCIAL_URLS: [&str; 3] = ["https://www.facebook.com/rwsstudiosllc", "https://twitter.com/RWSstudios", "http://www.runningwithscissors.com/"];

pub(super) fn platform_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Platform, source: Source<'_>, this: Option<ObjectId>, args: &[Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        group::Platform::ConsoleCommand => {
            let command = str_arg(args, 0);
            if let Some(interaction) = this.filter(|&this| vm.store.is_a(this, Kind::Interaction)) {
                let Some(master) = vm.store.read_or(interaction, classes::Interaction::Master, None) else {
                    vm.diagnostics.log.push(MASTERLESS_INTERACTION.to_owned());
                    return Ok(Some(Value::Bool(false)));
                };
                if vm.host.client.master != Some(master) || vm.viewport().is_none() {
                    return Ok(Some(Value::Bool(false)));
                }
                let (answer, handled) = console_command(vm, command, ExecChain::Viewport)?;
                if !answer.is_empty() {
                    vm.process_message(&answer, crate::client::LOG_MESSAGE_LIFE)?;
                }
                return Ok(Some(Value::Bool(handled)));
            }
            let chain = console_chain(vm, source, this);
            Value::Str(console_command(vm, command, chain)?.0.into())
        }
        group::Platform::IsDemoBuild | group::Platform::PlatformIsSteamDeck | group::Platform::PlatformIsMacOS | group::Platform::PlatformIsUnix | group::Platform::IsSteamBuild => Value::Bool(false),
        group::Platform::SteamOwnsDLC | group::Platform::SteamOwnsGame => Value::Bool(u32::try_from(int_arg(args, 0)).is_ok_and(|app| vm.options.steam_apps.contains(&app))),
        group::Platform::SteamViewStorePage => {
            vm.host.commands.push(HostCommand::OpenUrl(format!("steam://store/{}", int_arg(args, 0))));
            return Ok(None);
        }
        group::Platform::LaunchSocialNetwork => {
            if let Some(url) = usize::try_from(int_arg(args, 0)).ok().and_then(|n| SOCIAL_URLS.get(n)) {
                vm.host.commands.push(HostCommand::OpenUrl((*url).to_owned()));
            }
            Value::Str(String::new().into())
        }
        group::Platform::PlatformIsWindows => Value::Bool(true),
        group::Platform::SteamGetWorkshopStatus => Value::Str(String::new().into()),
        group::Platform::GetBuildDate => Value::Str(BUILD_DATE.to_owned().into()),
        group::Platform::GetCountryCode => {
            let country = system_folder_ini(vm, VERSION_INI).and_then(|ini| ini.get("Shell.ShellRootWindow", "InstalledCountry").map(str::to_owned));
            Value::Str(country.unwrap_or_else(|| "None".to_owned()).into())
        }
        group::Platform::SaveConfig => {
            if let Some(this) = this {
                vm.save_config(ConfigOf::Object(this));
            }
            return Ok(None);
        }
        group::Platform::StaticSaveConfig | group::Platform::ResetConfig => {
            if let Some(class) = vm.context_class(this)? {
                if native == group::Platform::StaticSaveConfig {
                    vm.save_config(ConfigOf::Defaults(class));
                } else {
                    vm.reset_config(class)?;
                }
            }
            return Ok(None);
        }
        group::Platform::FileSize => {
            let path = vm.read_path(str_arg(args, 0));
            Value::Int(std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file).map_or(-1, |m| m.len() as i32))
        }
        group::Platform::GetEntryLevel => Value::Object(vm.entry_level()),
        group::Platform::GetLocalURL => Value::Str(vm.local_url(this).into()),
        group::Platform::GetMillisecondsFrom => Value::Vector(milliseconds_since_2000(vm, this).into()),
        group::Platform::ClientTravel => {
            let Some(this) = this.filter(|&this| vm.store.read_or(this, classes::PlayerController::Player, None).is_some()) else { return Ok(None) };
            vm.event(this, crate::states::Event::PreClientTravel, [])?;
            // The callback can change Player. Skip invalid viewport casts instead of aborting.
            if !vm.store.read_or(this, classes::PlayerController::Player, None).is_some_and(|player| vm.is_viewport(player)) {
                return Ok(None);
            }
            vm.diagnostics.log.push(format!("ClientTravel {}", str_arg(args, 0)));
            let kind = crate::ETravelType::from_byte(int_arg(args, 1) as u8);
            vm.queue_travel(str_arg(args, 0), TravelSource::Client(kind), TravelItems::from(bool_arg(args, 2)));
            return Ok(None);
        }
        group::Platform::Travel => {
            if this.is_none() || this != vm.host.client.master || vm.viewport().is_none() {
                return Ok(None);
            }
            vm.diagnostics.log.push(format!("Travel {}", str_arg(args, 0)));
            vm.queue_travel(str_arg(args, 0), TravelSource::Client(crate::ETravelType::Absolute), TravelItems::Nothing);
            return Ok(None);
        }
        group::Platform::Log => {
            let tag = name_arg(args, 1);
            let tag = if tag == NameId::NONE { SCRIPT_LOG } else { vm.store.name(tag) };
            let now = seconds();
            let text = LOG_TIMING.lock().map_or_else(|_| str_arg(args, 0).to_owned(), |mut timing| timing.text(str_arg(args, 0), now));
            if !suppressed(vm, tag) {
                let line = if bool_arg(args, 2) { format!("{tag}: [{now:.6}] {text}") } else { format!("{tag}: {text}") };
                vm.diagnostics.log.push(line);
            }
            return Ok(None);
        }
        group::Platform::Warn => {
            vm.log_frame(SCRIPT_WARNING, str_arg(args, 0));
            return Ok(None);
        }
    };
    Ok(Some(value))
}

fn system_folder_ini<L: LoaderRef>(vm: &Vm<L>, file: &str) -> Option<p2_package::Ini> {
    p2_package::Ini::read(vm.loader.system_dir().join(file)).ok()
}

fn suppressed<L: LoaderRef>(vm: &Vm<L>, tag: &str) -> bool {
    vm.config_values(ConfigFile::System, CORE_SYSTEM, SUPPRESS).any(|name| name.trim().eq_ignore_ascii_case(tag))
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn log_frame(&mut self, tag: &str, text: &str) {
        if !suppressed(self, tag) {
            let line = format!("{tag}: {}", self.frame_text(text));
            self.diagnostics.log.push(line);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExecChain {
    Engine,
    Viewport,
}

fn console_chain<L: LoaderRef>(vm: &Vm<L>, source: Source<'_>, this: Option<ObjectId>) -> ExecChain {
    let Some(actor) = this else { return ExecChain::Viewport };
    if !vm.store.is_a(actor, Kind::PlayerController) || vm.store.read_or(actor, classes::PlayerController::Player, None).is_none() {
        return ExecChain::Engine;
    }
    // A controller can explicitly call the base declaration and bypass its player.
    if let Source::Declared(f, _) = source {
        let package = &vm.loader.package(f.package).package;
        if package.object_name(package.exports[f.export].package_index).is_some_and(|name| name.eq_ignore_ascii_case("Actor")) {
            return ExecChain::Engine;
        }
    }
    ExecChain::Viewport
}

#[expect(clippy::too_many_lines, reason = "one arm per console command word of the table")]
fn console_command<L: LoaderRef>(vm: &mut Vm<L>, command: &str, chain: ExecChain) -> Result<(String, bool), Error> {
    if chain == ExecChain::Viewport
        && let Some(answer) = vm.input_command(command)
    {
        return Ok((answer, true));
    }
    let Some((parsed, rest)) = console_word(command) else {
        if chain == ExecChain::Engine || !vm.player_console_exec(command)? {
            vm.diagnostics.log.push(format!("ConsoleCommand: {command}"));
            return Ok((String::new(), false));
        }
        return Ok((String::new(), true));
    };
    let answer = match parsed {
        Command::Zero => "0".to_owned(),
        Command::CurrentRes => {
            let size = |property, default| match vm.media.canvas.object.map_or(0, |canvas| vm.store.read_or(canvas, property, 0)) {
                size if size > 0 => size,
                _ => default,
            };
            format!("{}x{}", size(classes::Canvas::SizeX, 1024), size(classes::Canvas::SizeY, 768))
        }
        Command::Fullscreen => (if vm.is_fullscreen() { "True" } else { "False" }).to_owned(),
        Command::ColorDepth => "32".to_owned(),
        Command::DisplayCount => "1".to_owned(),
        Command::Ignored => String::new(),
        Command::ToggleFullscreen => {
            vm.toggle_fullscreen();
            String::new()
        }
        Command::FullscreenWindowed => {
            let fullscreen = vm.is_fullscreen();
            vm.request_window(None, fullscreen);
            String::new()
        }
        Command::SetRes => {
            vm.set_res(rest)?;
            String::new()
        }
        Command::RenderDeviceOgl => {
            let device = vm.config_value(ConfigFile::System, ENGINE_SECTION, RENDER_DEVICE_KEY);
            (if device.is_some_and(|device| device.eq_ignore_ascii_case(OPENGL_DEVICE)) { "1" } else { "0" }).to_owned()
        }
        Command::SetRenderDeviceOgl => {
            let device = if crate::config::atoi(rest.trim_start()) == 0 { D3D_DEVICE } else { OPENGL_DEVICE };
            vm.set_config_string(crate::config::SYSTEM, ENGINE_SECTION, RENDER_DEVICE_KEY, device);
            String::new()
        }
        Command::Picture(picture) => {
            picture_command(vm, picture, rest)?;
            String::new()
        }
        Command::Cinematics => {
            let arg = rest.trim();
            let on = &mut vm.host.client.cinematics;
            *on = if arg.is_empty() { !*on } else { arg.parse::<f64>().map_or(0, |v| v as i32) != 0 };
            String::new()
        }
        Command::CinematicsRatio => {
            vm.host.client.cinematics_ratio = Some(rest.trim().parse().unwrap_or(0.0));
            String::new()
        }
        Command::SetMouse => {
            let mut numbers = rest.split_whitespace().map(|n| n.parse().unwrap_or(0));
            vm.host.commands.push(HostCommand::SetMouse([numbers.next().unwrap_or(0), numbers.next().unwrap_or(0)]));
            String::new()
        }
        Command::SupportedResolution => vm.supported_resolution(&command.to_ascii_lowercase()),
        Command::FileTime => vm.file_time_text(rest.trim()),
        Command::ResetFirstRun => {
            vm.save_setting(crate::config::SYSTEM, FIRST_RUN, FIRST_RUN, "0");
            String::new()
        }
        Command::NetSpeed => {
            let speed: i32 = rest.trim().parse().unwrap_or(0);
            vm.set_command(&format!("Engine.Player ConfiguredInternetSpeed {speed}"))?;
            String::new()
        }
        Command::Disconnect => {
            vm.queue_travel(&format!("{}?{}", crate::entry::ENTRY_MAP, crate::travel::DISCONNECT), TravelSource::Verbatim, TravelItems::Nothing);
            String::new()
        }
        Command::ShowMouse | Command::HideMouse => {
            if let Some(viewport) = vm.viewport() {
                vm.store.set(viewport, classes::Player::bShowWindowsMouse, Value::Bool(parsed == Command::ShowMouse));
            }
            String::new()
        }
        Command::Shot => {
            vm.host.commands.push(HostCommand::Screenshot);
            String::new()
        }
        Command::Quit => {
            vm.host.commands.push(HostCommand::Quit);
            String::new()
        }
        Command::Open => {
            vm.queue_travel(rest.trim(), TravelSource::Verbatim, TravelItems::Nothing);
            String::new()
        }
        Command::SaveGame => {
            let saved = match rest.trim().parse() {
                Ok(slot) => vm.save_game(slot)?,
                Err(_) => false,
            };
            (if saved { "1" } else { "0" }).to_owned()
        }
        Command::CheckSaveGame => {
            let found = rest.trim().parse().is_ok_and(|slot| vm.save_exists(slot));
            (if found { "1" } else { "0" }).to_owned()
        }
        Command::GmTime => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs()).to_string(),
        Command::IsKeyBind => (if vm.is_key_bound(rest) { "1" } else { "0" }).to_owned(),
        Command::Set => vm.set_command(rest)?,
        Command::Get => vm.get_command(rest),
        Command::SoundReboot => {
            vm.host.commands.push(HostCommand::StopSounds(crate::SoundStop::All));
            if let Some(silent) = vm.host.silent_song.as_mut() {
                silent.playing = false;
            }
            vm.play_silent_song();
            String::new()
        }
        Command::Stat => return Ok((String::new(), vm.stat_command(rest)?)),
        Command::Show => {
            vm.show_command(rest);
            String::new()
        }
        Command::ShowActors | Command::HideActors => {
            vm.show_actors(parsed == Command::ShowActors);
            String::new()
        }
    };
    Ok((answer, true))
}

#[cfg(test)]
mod travel_results;

#[cfg(test)]
mod tests {
    use p2_package::Loader;

    use crate::{HostCommand, Value, Vm};

    #[test]
    fn console_words_match_whole_with_arguments_as_a_word_or_as_a_prefix() {
        use super::{Command, console_word};
        assert_eq!(console_word("GetPing"), Some((Command::Zero, "")));
        assert_eq!(console_word("getping now"), None);
        assert_eq!(console_word("SetRes 800x600w"), Some((Command::SetRes, "800x600w")));
        assert_eq!(console_word("setresx"), None);
        assert_eq!(console_word("Cinematics"), Some((Command::Cinematics, "")));
        assert_eq!(console_word("cinematicsratio 1.5"), Some((Command::CinematicsRatio, " 1.5")));
        assert_eq!(console_word("ToggleIMEnow"), Some((Command::Ignored, "now")));
        assert_eq!(console_word("SOUND_REBOOT"), Some((Command::SoundReboot, "")));
        assert_eq!(console_word("set A B C"), Some((Command::Set, "A B C")));
        assert_eq!(console_word("STAT FPS"), Some((Command::Stat, "FPS")));
        assert_eq!(console_word("ShowActors"), Some((Command::ShowActors, "")));
        assert_eq!(console_word("show actors"), Some((Command::Show, "actors")));
        assert_eq!(console_word("showmouse"), Some((Command::ShowMouse, "")));
    }

    #[test]
    fn picture_settings_step_wrap_reset_and_clamp_like_retail() {
        use super::{Command, Picture, console_word};
        assert_eq!(console_word("Brightness"), Some((Command::Picture(Picture::Brightness), "")));
        assert!((Picture::Brightness.value(" +", 0.5) - 0.6).abs() < 1e-6);
        assert_eq!(Picture::Brightness.value("+", 0.9), 0.0);
        assert_eq!(Picture::Brightness.value("", 0.2), 0.5);
        assert_eq!(Picture::Contrast.value(" 5", 0.0), 2.0);
        assert_eq!(Picture::Contrast.value(" 1.25x", 0.0), 1.25);
        assert_eq!(Picture::Gamma.value("+", 2.4), 0.5);
        assert_eq!(Picture::Gamma.value(" 0.1", 1.0), 0.5);
        assert_eq!(Picture::Gamma.value("", 0.0), 1.7);
        assert_eq!([Picture::Brightness.message(0.69), Picture::Contrast.message(2.0), Picture::Gamma.message(1.7)], ["Brightness 6", "Contrast 20", "Gamma 1.7"]);
    }

    #[test]
    fn console_command_says_whether_it_ran() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        assert_eq!(super::console_command(&mut vm, "flush", super::ExecChain::Viewport).unwrap(), (String::new(), true));
        assert_eq!(super::console_command(&mut vm, "nosuchcommand", super::ExecChain::Viewport).unwrap(), (String::new(), false));
    }

    #[test]
    fn a_masterless_interaction_runs_no_command_and_an_actor_asks_only_the_engine() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let interaction = package.class("Interaction", None);
        package.property(interaction, "Master", PropertyType::Object, 0);
        package.class("Actor", None);
        let dir = package.write_to_temp("console-callers").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let [interaction, actor] = ["Interaction", "Actor"].map(|name| {
            let class = vm.find_class("Fixture", name).unwrap();
            vm.new_object(class, None)
        });
        let ask = |vm: &mut Vm<std::sync::Arc<Loader>>, this: crate::ObjectId, text: &str| vm.call_native("ConsoleCommand", Some(this), &mut [Value::Str(text.into())]).unwrap();
        assert_eq!(ask(&mut vm, interaction, "CINEMATICS 1"), Some(Value::Bool(false)));
        assert_eq!(vm.cinematics(), None);
        assert_eq!(ask(&mut vm, actor, "ISKEYDOWN 18"), Some(Value::Str(String::new().into())));
        assert_eq!(super::console_command(&mut vm, "ISKEYDOWN 18", super::ExecChain::Viewport).unwrap(), ("0".to_owned(), true));
        assert_eq!(ask(&mut vm, actor, "CINEMATICS 1"), Some(Value::Str(String::new().into())));
        assert_eq!(vm.cinematics(), Some(1.66));
    }

    #[test]
    fn a_log_with_a_timestamp_puts_the_engine_seconds_after_the_tag() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.call_native("Log", None, &mut [Value::Str("hello".to_owned().into()), Value::Name(crate::NameId::NONE), Value::Bool(true)]).unwrap();
        let line = vm.diagnostics.log.last().unwrap();
        let stamp = line.strip_prefix("ScriptLog: [").and_then(|rest| rest.strip_suffix("] hello")).unwrap();
        assert_eq!(stamp.split_once('.').map(|(_, decimals)| decimals.len()), Some(6));
    }

    #[test]
    fn steam_apps_use_host_ownership_and_queue_store_requests() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let app = 707030;
        for native in ["SteamOwnsGame", "SteamOwnsDLC"] {
            vm.options.steam_apps.clear();
            assert_eq!(vm.call_native(native, None, &mut [Value::Int(app)]).unwrap(), Some(Value::Bool(false)));
            vm.options.steam_apps = vec![app as u32, u32::MAX];
            for (id, expected) in [(app, true), (360960, false), (-1, false)] {
                assert_eq!(vm.call_native(native, None, &mut [Value::Int(id)]).unwrap(), Some(Value::Bool(expected)));
            }
        }
        assert_eq!(vm.call_native("SteamViewStorePage", None, &mut [Value::Int(app)]).unwrap(), None);
        let requests: Vec<_> = vm.take_commands(|_| true).collect();
        assert_eq!(requests, [HostCommand::OpenUrl("steam://store/707030".to_owned())]);
    }

    #[test]
    fn social_links_queue_only_known_destinations_and_dlc_needs_a_client() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        for id in [0, 1, 2, 3, 255] {
            let result = vm.call_native("LaunchSocialNetwork", None, &mut [Value::Byte(id)]).unwrap();
            assert_eq!(result, Some(Value::Str(String::new().into())));
        }
        let requests: Vec<_> = vm.take_commands(|_| true).collect();
        assert_eq!(requests, [
            HostCommand::OpenUrl("https://www.facebook.com/rwsstudiosllc".to_owned()),
            HostCommand::OpenUrl("https://twitter.com/RWSstudios".to_owned()),
            HostCommand::OpenUrl("http://www.runningwithscissors.com/".to_owned()),
        ]);
        vm.options.steam_apps = vec![360960];
        for shortcut in [None, Some(false), Some(true)] {
            let mut args = vec![Value::Int(360960)];
            args.extend(shortcut.map(Value::Bool));
            assert_eq!(vm.call_native("LaunchDLC", None, &mut args).unwrap(), Some(Value::Bool(false)));
        }
        assert!(vm.host.commands.is_empty());
    }

    #[test]
    fn menu_platform_flags_stay_offline_even_with_host_app_ids() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        for apps in [vec![], vec![707030]] {
            vm.options.steam_apps = apps;
            for (name, value) in [("IsDemoBuild", false), ("IsSteamBuild", false), ("IsSteamDeck", false), ("IsWorkshopBuild", true)] {
                assert_eq!(vm.call_native(name, None, &mut []).unwrap(), Some(Value::Bool(value)), "{name}");
            }
            assert_eq!(vm.call_native("SteamGetWorkshopStatus", None, &mut []).unwrap(), Some(Value::Str(String::new().into())));
        }
        assert!(vm.host.commands.is_empty());
        assert!(vm.diagnostics.missing_natives.is_empty());
    }

    #[test]
    fn offline_stats_return_typed_defaults_and_leave_readiness_to_script() {
        use p2_test_package::{PackageBuilder, PropertyType, Script, token::Token};
        use crate::classes::LevelInfo;
        use Value::{Bool, Float, Int, Str};

        let dir = crate::test_dir::TestDir::new("offline-stats");
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("LevelInfo", None);
        let valid = package.property(class, "bStatsValid", PropertyType::Bool, 0);
        let ready = "SteamStatsReady";
        let callback = package.function(class, ready, p2_script::flags::FUNC_EVENT);
        package.script(callback, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(valid)
            .token(Token::True).token(Token::Return).token(Token::Nothing));
        std::fs::write(dir.join("Fixture.u"), package.bytes()).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(&loader);
        let class = vm.find_class("Fixture", "LevelInfo").unwrap();
        let level = vm.new_object(class, None);
        let key = Str("Sample".into());
        let mut call = |name: &str, args: &mut [Value]| vm.call_native(name, Some(level), args).unwrap();
        assert_eq!(call("SteamRequestStats", &mut []), None);
        assert_eq!(call("SteamSetStatInt", &mut [key.clone(), Int(30)]), None);
        assert_eq!(call("SteamSetStatFloat", &mut [key.clone(), Float(1.25)]), None);
        assert_eq!(call("SteamGetStatInt", &mut [key.clone()]), Some(Int(-1)));
        assert_eq!(call("SteamGetStatFloat", &mut [key.clone()]), Some(Float(-1.0)));
        for action in ["SteamUnlockAchievement", "SteamLockAchievement"] {
            assert_eq!(call(action, &mut [key.clone()]), None);
            assert_eq!(call("SteamGetAchievement", &mut [key.clone()]), Some(Bool(false)));
        }
        assert_eq!(call("SteamIndicateAchievementProgress", &mut [key, Int(3), Int(5)]), None);
        for reset_achievements in [false, true] {
            assert_eq!(call("SteamResetStats", &mut [Bool(reset_achievements)]), None);
        }
        assert_eq!(call("SteamPurgeWorkshop", &mut []), None);
        assert!(!vm.store.read_or(level, LevelInfo::bStatsValid, true));
        assert!(vm.host.commands.is_empty());
        assert!(vm.diagnostics.missing_natives.is_empty());
        vm.event(level, ready, []).unwrap();
        assert!(vm.store.read_or(level, LevelInfo::bStatsValid, false));
    }

    #[test]
    fn platform_answers_follow_retail_without_an_install() {
        let dir = crate::test_dir::TestDir::new("platform-answers");
        let loader = Loader::new(&dir, &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let text = |value: &str| Some(Value::Str(value.to_owned().into()));
        assert_eq!(vm.call_native("GetBuildDate", None, &mut []).unwrap(), text("Apr 17 2023 17:33:07"));
        let country = "GetCountryCode";
        assert_eq!(vm.call_native(country, None, &mut []).unwrap(), text("None"));
        std::fs::write(dir.join(super::VERSION_INI), "[Shell.ShellRootWindow]\nInstalledCountry=LT\n").unwrap();
        assert_eq!(vm.call_native(country, None, &mut []).unwrap(), text("LT"));
        assert_eq!(vm.call_native("FileSize", None, &mut [Value::Str("NoSuchDir\\NoSuchFile.u".to_owned().into())]).unwrap(), Some(Value::Int(-1)));
        let local = "Suburbs-3?Name=Dude?load=2#FromHouse";
        vm.level_url = crate::TravelUrl::parse(local);
        assert_eq!(vm.call_native("GetLocalURL", None, &mut []).unwrap(), text(local));
        vm.last_url.options = vec!["Name=Dude".to_owned()];
        let mut args = [Value::Str("name".to_owned().into()), Value::Str("Bob".to_owned().into()), Value::Bool(false)];
        vm.call_native("UpdateURL", None, &mut args).unwrap();
        let mut args = [Value::Str("Team".to_owned().into()), Value::Str("1".to_owned().into()), Value::Bool(false)];
        vm.call_native("UpdateURL", None, &mut args).unwrap();
        assert_eq!(vm.last_url.options, ["name=Bob", "Team=1"]);
        assert_eq!(vm.level_url.options, ["Name=Dude", "load=2"]);
    }

    #[test]
    fn timing_markers_become_retail_timing_text() {
        use super::{LogTiming, TIMING_BLOCKS};
        let mut timing = LogTiming { depth: -1, begun: [0.0; TIMING_BLOCKS], last: None };
        assert_eq!(timing.text("a !TimeBeg! b", 1.0), "a [Begin timing block #0] b");
        assert_eq!(timing.text("!TimeLog!", 1.5), "0.50000");
        assert_eq!(timing.text("done !TimeEnd!", 3.25), "done [End timing block #0: 2.25000 seconds]");
        assert_eq!(timing.text("!TimeEnd!", 4.0), "!TimeEnd!");
        assert_eq!(timing.text("at !TimeAbs!.", 5.0), "at 5.00000.");
        for _ in 0..TIMING_BLOCKS {
            timing.text("!TimeBeg!", 6.0);
        }
        assert_eq!(timing.text("!TimeBeg!", 7.0), "!TimeBeg!");
        assert_eq!(timing.depth, 49);
    }

    #[test]
    fn client_travel_needs_a_player() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.call_native("ClientTravel", None, &mut [Value::Str("Suburbs-1".to_owned().into()), Value::Byte(0), Value::Bool(false)]).unwrap();
        assert_eq!(vm.take_commands(|command| matches!(command, HostCommand::Travel(_))).count(), 0);
    }

    #[test]
    fn log_lines_carry_their_tag_like_retail() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.call_native("Log", None, &mut [Value::Str("hello".to_owned().into())]).unwrap();
        vm.call_native("Warn", None, &mut [Value::Str("careful".to_owned().into())]).unwrap();
        assert_eq!(vm.diagnostics.log[vm.diagnostics.log.len() - 2..], ["ScriptLog: hello".to_owned(), "ScriptWarning: careful".to_owned()]);
    }
}
