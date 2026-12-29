use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_PARM, CPF_RETURN_PARM};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};

use super::{CLOCK_FIELDS, since_2000};
use crate::FunctionProfiling::{Off, On};
use crate::{Value, Vm};

const PACKAGE: &str = "Fixture";
const LEVEL: &str = "LevelInfo";
const VEHICLE: &str = "KVehicle";
const PROBE: &str = "Probe";
const RESULT: &str = "ReturnValue";

fn measurement_vm(p: PackageBuilder, tag: &str) -> Vm<Arc<Loader>> {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

#[test]
fn clock_result_uses_the_fields_refreshed_by_the_same_call() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(LEVEL, None);
    for field in CLOCK_FIELDS {
        p.int_property(class, field.declared().name, 0);
    }
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let native = p.native_function(class, "GetMillisecondsFrom", 0);
    let caller = p.function(class, PROBE, 0);
    let mut code = Script::new().token(Token::Return).token(Token::FinalFunction).object(native);
    for name in ["InYear", "InMonth", "InDay", "InMinute", "InSecond", "InMillisecond"] {
        p.int_property(native, name, CPF_PARM);
        code = code.token(Token::IntConst).int(-1);
    }
    for f in [native, caller] {
        p.property(f, RESULT, Ty::Struct(vector), CPF_PARM | CPF_RETURN_PARM);
    }
    p.script(caller, code.token(Token::EndFunctionParms));
    let mut vm = measurement_vm(p, "level-clock");
    let class = vm.find_class(PACKAGE, LEVEL).unwrap();
    let level = vm.new_object(class, None);
    let probe = vm.find_function(class, PROBE).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for field in CLOCK_FIELDS {
            assert!(vm.store.set(level, field, Value::Int(-1)));
        }
        let value = vm.call(&probe, Some(level), class, []).unwrap();
        let fields = CLOCK_FIELDS.map(|field| vm.store.read_or(level, field, -1));
        assert!(fields.iter().all(|&x| x >= 0));
        assert_eq!(value, Some(Value::Vector(since_2000(fields).into())));
        assert!(vm.diagnostics.missing_natives.is_empty());
    }
}

#[test]
fn graph_data_evaluates_its_sample_without_dispatching_a_game_command() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = p.class(VEHICLE, None);
    let native = p.native_function(class, "GraphData", 0);
    p.property(native, "DataName", Ty::Str, CPF_PARM);
    p.property(native, "DataValue", Ty::Float, CPF_PARM);
    let marker = p.int_property(class, "Sampled", 0);
    let sample = p.function(class, "Sample", 0);
    p.property(sample, RESULT, Ty::Float, CPF_PARM | CPF_RETURN_PARM);
    p.script(sample, Script::new().token(Token::Let).token(Token::InstanceVariable).object(marker).token(Token::IntOne)
        .token(Token::Return).token(Token::FloatConst).int(1.5_f32.to_bits() as i32));
    let caller = p.function(class, PROBE, 0);
    p.int_property(caller, RESULT, CPF_PARM | CPF_RETURN_PARM);
    p.script(caller, Script::new().token(Token::FinalFunction).object(native).ascii("Speed")
        .token(Token::FinalFunction).object(sample).token(Token::EndFunctionParms).token(Token::EndFunctionParms)
        .token(Token::Return).token(Token::InstanceVariable).object(marker));
    let mut vm = measurement_vm(p, "vehicle-graph");
    let class = vm.find_class(PACKAGE, VEHICLE).unwrap();
    let probe = vm.find_function(class, PROBE).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        let vehicle = vm.new_object(class, None);
        assert_eq!(vm.call(&probe, Some(vehicle), class, []).unwrap(), Some(Value::Int(1)));
        assert!(vm.diagnostics.missing_natives.is_empty());
        assert!(vm.host.commands.is_empty());
    }
}
