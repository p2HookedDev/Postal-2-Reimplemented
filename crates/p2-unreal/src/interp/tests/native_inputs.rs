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
fn save_string_reads_the_source_after_evaluating_the_path() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(CLASS, None);
    let source = "Source";
    let field = p.property(class, source, Ty::Str, 0);
    let save = p.native_function(class, "SaveStringToFile", 0);
    p.property(save, "Res", Ty::Str, OUT);
    p.property(save, "Path", Ty::Str, CPF_PARM);
    p.property(save, RESULT, Ty::Bool, RETURN);
    let path = p.function(class, "ChoosePath", 0);
    p.property(path, RESULT, Ty::Str, RETURN);
    let file = "note.txt";
    let mut code = Script::new().token(Token::Let).token(Token::InstanceVariable).object(field)
        .token(Token::StringConst).byte(b'B').byte(0).token(Token::Return).token(Token::StringConst);
    for byte in file.bytes() {
        code = code.byte(byte);
    }
    p.script(path, code.byte(0));
    let probe = p.function(class, PROBE, 0);
    p.script(probe, Script::new().token(Token::Return).token(Token::FinalFunction).object(save)
        .token(Token::InstanceVariable).object(field).token(Token::FinalFunction).object(path)
        .token(Token::EndFunctionParms).token(Token::EndFunctionParms));
    let (mut vm, class, this) = fixture(p, "save-string-input");
    let data = vm.loader.system_dir().join(format!("data-{}", std::process::id()));
    let written = p2_package::mirrored_path(vm.loader.system_dir(), &data, file).unwrap();
    vm.options.data_dir = Some(data);
    let probe = vm.find_function(class, PROBE).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(this, source, text("A")));
        assert_eq!(vm.call(&probe, Some(this), class, []).unwrap(), Some(Bool(true)));
        let contents = std::fs::read(&written).unwrap();
        std::fs::remove_file(&written).unwrap();
        assert_eq!(contents, b"B");
        assert_eq!(vm.store.get(this, source), Some(text("B")));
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
