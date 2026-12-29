use super::*;
use crate::FunctionProfiling::{Off, On};
use PropertyType as Ty;

const PACKAGE: &str = "Fixture";
const CLASS: &str = "Thing";
const PROBE: &str = "Probe";
const RESULT: &str = "ReturnValue";
const OUT: u32 = CPF_PARM | CPF_OUT_PARM;
const RETURN: u32 = CPF_PARM | CPF_RETURN_PARM;

#[test]
fn save_reads_after_path_evaluation_and_load_can_overwrite_its_path() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let source = "Source";
    let field = p.property(class, source, Ty::Str, 0);
    let [save, load] = ["SaveStringToFile", "LoadFileToString"].map(|name| {
        let native = p.native_function(class, name, 0);
        p.property(native, "Res", Ty::Str, OUT);
        p.property(native, "Path", Ty::Str, CPF_PARM);
        p.property(native, RESULT, Ty::Bool, RETURN);
        native
    });
    let path = p.function(class, "ChoosePath", 0);
    p.property(path, RESULT, Ty::Str, RETURN);
    let file = "note.txt";
    p.script(path, Script::new().token(Token::Let).token(Token::InstanceVariable).object(field)
        .ascii("B").token(Token::Return).ascii(file));
    let probe = p.function(class, PROBE, 0);
    p.script(probe, Script::new().token(Token::Return).token(Token::FinalFunction).object(save)
        .token(Token::InstanceVariable).object(field).token(Token::FinalFunction).object(path)
        .token(Token::EndFunctionParms).token(Token::EndFunctionParms));
    let read = "Read";
    let reader = p.function(class, read, 0);
    p.script(reader, Script::new().token(Token::Return).token(Token::FinalFunction).object(load)
        .token(Token::InstanceVariable).object(field).token(Token::InstanceVariable).object(field)
        .token(Token::EndFunctionParms));
    let (mut vm, class, this) = fixture(p, "save-string-input");
    let data = crate::test_dir::TestDir::new("file-inputs");
    let written = p2_package::mirrored_path(vm.loader.system_dir(), &data, file).unwrap();
    vm.options.data_dir = Some(data.to_path_buf());
    let reader = vm.find_function(class, read).unwrap().unwrap();
    let probe = vm.find_function(class, PROBE).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(this, source, text("A")));
        assert_eq!(vm.call(&probe, Some(this), class, []).unwrap(), Some(Bool(true)));
        assert_eq!(std::fs::read(&written).unwrap(), b"B");
        assert_eq!(vm.store.get(this, source), Some(text("B")));
        for (path, found, result) in [(file, true, "B"), ("missing.txt", false, "")] {
            assert!(vm.store.set(this, source, text(path)));
            assert_eq!(vm.call(&reader, Some(this), class, []).unwrap(), Some(Bool(found)));
            assert_eq!(vm.store.get(this, source), Some(text(result)));
        }
    }
}

#[test]
fn inventory_search_without_a_pawn_keeps_the_weight_set_by_the_prediction_argument() {
    let mut p = PackageBuilder::new(PACKAGE);
    let controller = p.class("Controller", None);
    p.property(controller, "Pawn", Ty::Object, 0);
    let class = p.class(CLASS, Some(controller));
    let weight = "Weight";
    let field = p.property(class, weight, Ty::Float, 0);
    let find = p.native_function(controller, "FindBestInventoryPath", 540);
    p.property(find, "MinWeight", Ty::Float, OUT);
    p.property(find, "bPredictRespawns", Ty::Bool, CPF_PARM);
    p.property(find, RESULT, Ty::Object, RETURN);
    let predict = p.function(class, "Predict", 0);
    p.property(predict, RESULT, Ty::Bool, RETURN);
    p.script(predict, Script::new().token(Token::Let).token(Token::InstanceVariable).object(field)
        .token(Token::FloatConst).int(0.75_f32.to_bits() as i32).token(Token::Return).token(Token::False));
    let probe = p.function(class, PROBE, 0);
    p.script(probe, Script::new().token(Token::Return).byte(0x62).byte(28)
        .token(Token::InstanceVariable).object(field).token(Token::FinalFunction).object(predict)
        .token(Token::EndFunctionParms).token(Token::EndFunctionParms));
    let (mut vm, class, this) = fixture(p, "inventory-weight-input");
    let probe = vm.find_function(class, PROBE).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(this, weight, Float(0.25)));
        assert_eq!(vm.call(&probe, Some(this), class, []).unwrap(), Some(Object(None)));
        assert!(vm.diagnostics.missing_natives.is_empty());
        assert_eq!(vm.store.get(this, weight), Some(Float(0.75)));
    }
}

#[test]
fn indexed_log_and_warning_respect_tags_suppression_and_caller_context() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let log = p.native_function(class, "Log", 231);
    let warn = p.native_function(class, "Warn", 232);
    for native in [log, warn] {
        p.property(native, "S", Ty::Str, CPF_PARM);
    }
    p.property(log, "Tag", Ty::Name, CPF_PARM | CPF_OPTIONAL_PARM);
    p.property(log, "bTimestamp", Ty::Bool, CPF_PARM | CPF_OPTIONAL_PARM);
    const TAG: &str = "Details";
    const WARNING: &str = "ScriptWarning";
    let tag = p.name(TAG) as i32;
    let probe = p.function(class, PROBE, 0);
    p.script(probe, Script::new().native(231).ascii("x").token(Token::NameConst).object(tag).token(Token::EndFunctionParms)
        .native(232).ascii("oops").token(Token::EndFunctionParms).return_void());
    let (mut vm, class, this) = fixture(p, "indexed-log");
    let probe = vm.find_function(class, PROBE).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for suppressed in ["", &TAG.to_ascii_lowercase(), WARNING] {
            let mut config = p2_package::Ini::default();
            config.set("Core.System", "Suppress", suppressed);
            vm.add_config("System", config);
            let start = vm.diagnostics.log.len();
            assert_eq!(vm.call(&probe, Some(this), class, []).unwrap(), None);
            let lines = &vm.diagnostics.log[start..];
            assert_eq!(lines.len(), if suppressed.is_empty() { 2 } else { 1 }, "{lines:?}");
            if !suppressed.eq_ignore_ascii_case(TAG) {
                assert_eq!(lines[0], format!("{TAG}: x"));
            }
            if suppressed != WARNING {
                let warning = lines.last().unwrap();
                assert!(warning.starts_with(&format!("{WARNING}: {CLASS} ")), "{warning}");
                assert!(warning.ends_with(" (Function Fixture.Thing.Probe:0012) oops"), "{warning}");
            }
        }
    }
}
