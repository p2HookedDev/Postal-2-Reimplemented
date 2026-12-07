use crate::native_id::Native;
use crate::{Error, HostCommand, Kind, LoaderRef, ObjectId, Value, Vm};
use super::{bool_arg, int_arg, milliseconds_since_2000, str_arg};
use crate::classes;

const FIRST_RUN: &str = "FirstRun";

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
}

#[derive(Clone, Copy)]
enum Form {
    Whole,
    Args,
    Word,
    Prefix,
}

const COMMANDS: [(&str, Form, Command); 39] = [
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

const SOCIAL_URLS: [&str; 3] = ["https://www.facebook.com/rwsstudiosllc", "https://twitter.com/RWSstudios", "http://www.runningwithscissors.com/"];

pub(super) fn platform_native<L: LoaderRef>(vm: &mut Vm<L>, native: Native, this: Option<ObjectId>, args: &[Value]) -> Result<Option<Value>, Error> {
    let value = match native {
        Native::ConsoleCommand => {
            let (answer, handled) = console_command(vm, str_arg(args, 0))?;
            if this.is_some_and(|this| vm.store.is_a(this, Kind::Interaction)) { Value::Bool(handled) } else { Value::Str(answer.into()) }
        }
        Native::IsDemoBuild | Native::PlatformIsSteamDeck | Native::PlatformIsMacOS | Native::PlatformIsUnix | Native::IsSteamBuild => Value::Bool(false),
        Native::SteamOwnsDLC | Native::SteamOwnsGame => Value::Bool(u32::try_from(int_arg(args, 0)).is_ok_and(|app| vm.options.steam_apps.contains(&app))),
        Native::SteamViewStorePage => {
            vm.host.commands.push(HostCommand::OpenUrl(format!("steam://store/{}", int_arg(args, 0))));
            return Ok(None);
        }
        Native::LaunchSocialNetwork => {
            if let Some(url) = usize::try_from(int_arg(args, 0)).ok().and_then(|n| SOCIAL_URLS.get(n)) {
                vm.host.commands.push(HostCommand::OpenUrl((*url).to_owned()));
            }
            Value::Str(String::new().into())
        }
        Native::PlatformIsWindows => Value::Bool(true),
        Native::SteamGetWorkshopStatus | Native::GetBuildDate => Value::Str(String::new().into()),
        Native::GetCountryCode => Value::Str(vm.ini_name("Shell.ShellRootWindow.InstalledCountry").unwrap_or_else(|| "US".to_owned()).into()),
        Native::SaveConfig | Native::StaticSaveConfig => {
            if let Some(this) = this {
                vm.save_config(this, native == Native::StaticSaveConfig);
            }
            return Ok(None);
        }
        Native::ResetConfig => return Ok(None),
        Native::FileSize => {
            let path = str_arg(args, 0).replace('\\', "/");
            let stem = std::path::Path::new(&path).file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
            let size = vm.loader.find(&stem).and_then(|file| std::fs::metadata(file).ok()).map_or(-1, |m| m.len() as i32);
            Value::Int(size)
        }
        Native::GetEntryLevel => Value::Object(vm.level()),
        Native::GetLocalURL => Value::Str(vm.map_name.clone().into()),
        Native::GetMillisecondsFrom => Value::Vector(milliseconds_since_2000(vm, this).into()),
        Native::ClientTravel => {
            vm.diagnostics.log.push(format!("ClientTravel {}", str_arg(args, 0)));
            let url = crate::TravelUrl::parse(str_arg(args, 0)).resolve(&vm.url_options, crate::ETravelType::from_byte(int_arg(args, 1) as u8)).text();
            vm.host.commands.push(HostCommand::Travel(url));
            vm.travel_items = bool_arg(args, 2);
            return Ok(None);
        }
        Native::Travel => {
            vm.diagnostics.log.push(format!("Travel {}", str_arg(args, 0)));
            let url = crate::TravelUrl::parse(str_arg(args, 0)).resolve(&vm.url_options, crate::ETravelType::Absolute).text();
            vm.host.commands.push(HostCommand::Travel(url));
            vm.travel_items = false;
            return Ok(None);
        }
        Native::Log | Native::Warn => {
            vm.diagnostics.log.push(str_arg(args, 0).to_owned());
            return Ok(None);
        }
        _ => return Err(Error::unknown_native(native)),
    };
    Ok(Some(value))
}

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
            let size = |property, default| match vm.media.canvas.object.map_or(0, |canvas| vm.store.int_or(canvas, property, 0)) {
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
            vm.host.commands.push(HostCommand::Travel("Entry".to_owned()));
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
}
