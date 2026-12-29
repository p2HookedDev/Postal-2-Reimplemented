use super::*;

#[test]
fn a_function_run_more_than_twice_a_frame_turns_steady() {
    assert!(!steady(60, 0));
    assert!(steady(61, 0));
    assert!(!steady(80, 10));
    assert!(steady(2 * 1000 + 61, 1000));
}

#[test]
fn tick_phases_reach_the_frame_only_while_tracing() {
    let empty = std::env::temp_dir();
    let loader = Loader::new(&empty, &[]).unwrap();
    let mut vm = Vm::new(&loader);
    vm.trace_phase("phase", Instant::now());
    assert!(vm.take_script_frame().is_none());
    vm.trace_scripts(ScriptTracing::On);
    vm.trace_phase("phase", Instant::now());
    let frame = vm.take_script_frame().unwrap();
    assert_eq!(frame.slices.iter().map(|slice| &*slice.name).collect::<Vec<_>>(), ["phase"]);
    assert!(vm.take_script_frame().unwrap().slices.is_empty());
    vm.trace_scripts(ScriptTracing::Off);
    assert!(vm.take_script_frame().is_none());
}
