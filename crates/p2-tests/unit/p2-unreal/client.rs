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
