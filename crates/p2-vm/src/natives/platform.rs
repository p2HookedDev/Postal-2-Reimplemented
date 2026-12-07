use crate::native_id::group;
use std::path::{Path, PathBuf};

use crate::{ClassId, Error, HostCommand, Kind, LoaderRef, NameId, ObjectId, Value, Vm};
use super::{bool_arg, int_arg, milliseconds_since_2000, name_arg, str_arg};
use crate::classes;

const FIRST_RUN: &str = "FirstRun";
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
    ViewportSetting,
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
    ("getrenderdeviceogl", Form::Whole, Command::Zero),
    ("getcurrentres", Form::Whole, Command::CurrentRes),
    ("getfullscreen", Form::Whole, Command::Fullscreen),
    ("getcurrentcolordepth", Form::Whole, Command::ColorDepth),
    ("getdisplaycount", Form::Whole, Command::DisplayCount),
    ("flush", Form::Whole, Command::Ignored),
    ("togglefullscreen", Form::Whole, Command::ToggleFullscreen),
    ("setfullscreenwindowed", Form::Whole, Command::FullscreenWindowed),
    ("setres", Form::Args, Command::SetRes),
    ("setrenderdeviceogl", Form::Args, Command::Ignored),
    ("brightness", Form::Args, Command::ViewportSetting),
    ("contrast", Form::Args, Command::ViewportSetting),
    ("gamma", Form::Args, Command::ViewportSetting),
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

/// The first entry that matches, in table order, and the text after its word (after the space for `Form::Args`).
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

/// The package whose file sits in the install's System folder.
const ENGINE_PACKAGE: &str = "engine";
const TIMING_BLOCKS: usize = 50;
const SCRIPT_LOG: &str = "ScriptLog";
const SCRIPT_WARNING: &str = "ScriptWarning";
const CORE_SYSTEM: &str = "Core.System";
const SUPPRESS: &str = "Suppress";
const DEFAULT_INIS: [(&str, &str); 2] = [(crate::config::SYSTEM, "Default.ini"), (crate::config::USER, "DefUser.ini")];

static LOG_TIMING: std::sync::Mutex<LogTiming> = std::sync::Mutex::new(LogTiming { depth: -1, begun: [0.0; TIMING_BLOCKS], last: None });

/// Retail keeps these as process globals: the open `!TimeBeg!` blocks and the time of the last `Log`.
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

const SOCIAL_URLS: [&str; 3] = ["https://www.facebook.com/rwsstudiosllc", "https://twitter.com/RWSstudios", "http://www.runningwithscissors.com/"];

pub(super) fn platform_native<L: LoaderRef>(vm: &mut Vm<L>, native: group::Platform, this: Option<ObjectId>, args: &[Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        group::Platform::ConsoleCommand => {
            let (answer, handled) = console_command(vm, str_arg(args, 0))?;
            if this.is_some_and(|this| vm.store.is_a(this, Kind::Interaction)) { Value::Bool(handled) } else { Value::Str(answer.into()) }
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
            let country = system_folder_ini(vm, "Version.ini").and_then(|ini| ini.get("Shell.ShellRootWindow", "InstalledCountry").map(str::to_owned));
            Value::Str(country.unwrap_or_else(|| "None".to_owned()).into())
        }
        group::Platform::SaveConfig | group::Platform::StaticSaveConfig => {
            if let Some(this) = this {
                vm.save_config(this, native == group::Platform::StaticSaveConfig);
            }
            return Ok(None);
        }
        group::Platform::ResetConfig => {
            if let Some(class) = this.and_then(|this| vm.store.object(this).class) {
                reset_config(vm, class);
            }
            return Ok(None);
        }
        group::Platform::FileSize => {
            let path = PathBuf::from(str_arg(args, 0).replace('\\', "/"));
            let path = match vm.loader.find(ENGINE_PACKAGE).and_then(Path::parent) {
                Some(dir) if path.is_relative() => dir.join(path),
                _ => path,
            };
            Value::Int(std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file).map_or(-1, |m| m.len() as i32))
        }
        group::Platform::GetEntryLevel => Value::Object(vm.entry_level().or(vm.level())),
        group::Platform::GetLocalURL => Value::Str(crate::TravelUrl { map: vm.map_name.clone(), options: vm.url_options.clone(), portal: vm.url_portal.clone() }.text().into()),
        group::Platform::GetMillisecondsFrom => Value::Vector(milliseconds_since_2000(vm, this).into()),
        group::Platform::ClientTravel => {
            vm.diagnostics.log.push(format!("ClientTravel {}", str_arg(args, 0)));
            let Some(this) = this.filter(|&this| vm.store.read_or(this, classes::PlayerController::Player, None).is_some()) else { return Ok(None) };
            vm.event(this, crate::states::Event::PreClientTravel, Vec::new())?;
            let url = crate::TravelUrl::parse(str_arg(args, 0)).resolve(&vm.last_url_options, crate::ETravelType::from_byte(int_arg(args, 1) as u8)).text();
            vm.host.commands.push(HostCommand::Travel(url));
            vm.travel_items = bool_arg(args, 2);
            return Ok(None);
        }
        group::Platform::Travel => {
            vm.diagnostics.log.push(format!("Travel {}", str_arg(args, 0)));
            let url = crate::TravelUrl::parse(str_arg(args, 0)).resolve(&vm.last_url_options, crate::ETravelType::Absolute).text();
            vm.host.commands.push(HostCommand::Travel(url));
            vm.travel_items = false;
            return Ok(None);
        }
        group::Platform::Log => {
            let tag = name_arg(args, 1);
            let tag = if tag == NameId::NONE { SCRIPT_LOG } else { vm.store.name(tag) };
            let text = LOG_TIMING.lock().map_or_else(|_| str_arg(args, 0).to_owned(), |mut timing| timing.text(str_arg(args, 0), seconds()));
            if !suppressed(vm, tag) {
                let line = format!("{tag}: {text}");
                vm.diagnostics.log.push(line);
            }
            return Ok(None);
        }
        group::Platform::Warn => {
            if !suppressed(vm, SCRIPT_WARNING) {
                let line = format!("{SCRIPT_WARNING}: {}", vm.frame_text(str_arg(args, 0)));
                vm.diagnostics.log.push(line);
            }
            return Ok(None);
        }
    };
    Ok(Some(value))
}

fn system_folder_ini<L: LoaderRef>(vm: &Vm<L>, file: &str) -> Option<p2_package::Ini> {
    let dir = vm.loader.find(ENGINE_PACKAGE).and_then(Path::parent)?;
    p2_package::Ini::read(dir.join(file)).ok()
}

fn suppressed<L: LoaderRef>(vm: &Vm<L>, tag: &str) -> bool {
    vm.config_values(CORE_SYSTEM, SUPPRESS).any(|name| name.trim().eq_ignore_ascii_case(tag))
}

/// Only System and User config classes reset; others keep their live values, as in retail.
fn reset_config<L: LoaderRef>(vm: &mut Vm<L>, class: ClassId) {
    let Some((file, _)) = vm.class_config(class) else { return };
    let Some(&(_, defaults)) = DEFAULT_INIS.iter().find(|(name, _)| file.eq_ignore_ascii_case(name)) else { return };
    let path = vm.full_class_name(class);
    if let Some(ini) = system_folder_ini(vm, defaults) {
        for (key, value) in ini.section(&path) {
            vm.set_config_string(&file, &path, key, value);
        }
    }
    vm.reload_config(class);
}

#[expect(clippy::too_many_lines, reason = "one arm per console command word of the table")]
fn console_command<L: LoaderRef>(vm: &mut Vm<L>, command: &str) -> Result<(String, bool), Error> {
    if let Some(answer) = vm.input_command(command) {
        return Ok((answer, true));
    }
    let Some((parsed, rest)) = console_word(command) else {
        if !vm.player_console_exec(command)? {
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
            let fullscreen = !vm.is_fullscreen();
            vm.request_window(None, fullscreen);
            String::new()
        }
        Command::FullscreenWindowed => {
            let fullscreen = vm.is_fullscreen();
            vm.request_window(None, fullscreen);
            String::new()
        }
        Command::SetRes => {
            vm.set_res(rest);
            String::new()
        }
        Command::ViewportSetting => {
            let (name, value) = command.split_once(' ').unwrap_or_default();
            vm.set_command(&format!("{} {name} {value}", crate::VIEWPORT_MANAGER));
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
            vm.save_setting(FIRST_RUN, FIRST_RUN, "0");
            String::new()
        }
        Command::NetSpeed => {
            let speed: i32 = rest.trim().parse().unwrap_or(0);
            vm.set_command(&format!("Engine.Player ConfiguredInternetSpeed {speed}"));
            String::new()
        }
        Command::Disconnect => {
            vm.host.commands.push(HostCommand::Travel(crate::entry::ENTRY_MAP.to_owned()));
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
            vm.host.commands.push(HostCommand::Travel(rest.trim().to_owned()));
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
        Command::Set => {
            vm.set_command(rest);
            String::new()
        }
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
    fn console_command_says_whether_it_ran() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        assert_eq!(super::console_command(&mut vm, "flush").unwrap(), (String::new(), true));
        assert_eq!(super::console_command(&mut vm, "nosuchcommand").unwrap(), (String::new(), false));
    }

    #[test]
    fn steam_apps_answer_ownership_and_links_go_to_the_host() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        vm.options.steam_apps = vec![707030];
        let mut owns = |native: &str, app: i32| vm.call_native(native, None, &mut [Value::Int(app)]).unwrap();
        assert_eq!(owns("SteamOwnsGame", 707030), Some(Value::Bool(true)));
        assert_eq!(owns("SteamOwnsDLC", 360960), Some(Value::Bool(false)));
        assert_eq!(owns("SteamOwnsDLC", -1), Some(Value::Bool(false)));
        assert_eq!(vm.call_native("LaunchSocialNetwork", None, &mut [Value::Byte(1)]).unwrap(), Some(Value::Str(String::new().into())));
        vm.call_native("SteamViewStorePage", None, &mut [Value::Int(707030)]).unwrap();
        let urls: Vec<_> = vm.take_commands(|_| true).collect();
        assert_eq!(urls, [HostCommand::OpenUrl("https://twitter.com/RWSstudios".to_owned()), HostCommand::OpenUrl("steam://store/707030".to_owned())]);
    }

    #[test]
    fn platform_answers_follow_retail_without_an_install() {
        let loader = Loader::new(&std::env::temp_dir(), &[]).unwrap();
        let mut vm = Vm::new(&loader);
        let text = |value: &str| Some(Value::Str(value.to_owned().into()));
        assert_eq!(vm.call_native("GetBuildDate", None, &mut []).unwrap(), text("Apr 17 2023 17:33:07"));
        assert_eq!(vm.call_native("GetCountryCode", None, &mut []).unwrap(), text("None"));
        assert_eq!(vm.call_native("FileSize", None, &mut [Value::Str("NoSuchDir\\NoSuchFile.u".to_owned().into())]).unwrap(), Some(Value::Int(-1)));
        vm.map_name = "Suburbs-3".to_owned();
        vm.url_options = vec!["Name=Dude".to_owned(), "load=2".to_owned()];
        vm.url_portal = "FromHouse".to_owned();
        assert_eq!(vm.call_native("GetLocalURL", None, &mut []).unwrap(), text("Suburbs-3?Name=Dude?load=2#FromHouse"));
        vm.last_url_options = vec!["Name=Dude".to_owned()];
        let mut args = [Value::Str("name".to_owned().into()), Value::Str("Bob".to_owned().into()), Value::Bool(false)];
        vm.call_native("UpdateURL", None, &mut args).unwrap();
        let mut args = [Value::Str("Team".to_owned().into()), Value::Str("1".to_owned().into()), Value::Bool(false)];
        vm.call_native("UpdateURL", None, &mut args).unwrap();
        assert_eq!(vm.last_url_options, ["name=Bob", "Team=1"]);
        assert_eq!(vm.url_options, ["Name=Dude", "load=2"]);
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
