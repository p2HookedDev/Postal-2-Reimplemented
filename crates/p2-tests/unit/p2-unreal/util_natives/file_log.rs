use std::fs;
use std::sync::Arc;

use p2_package::Loader;
use p2_test_package::{PackageBuilder, PropertyType};

use crate::classes::FileLog;
use crate::test_dir::TestDir;
use crate::{ObjectId, Value, Vm};

const PACKAGE: &str = "Fixture";
const LOG_CLASS: &str = "FileLog";
const IGNORED: &str = "ignored";
const SYSTEM: &str = "System";
const DATA: &str = "Data";
const OPEN: &str = "OpenLog";
const WRITE: &str = "Logf";
const CLOSE: &str = "CloseLog";
const CLEAN: &str = "stats_day_1.txt";

fn log_fixture() -> (TestDir, Vm<Arc<Loader>>, ObjectId) {
    let dir = TestDir::new("script-logs");
    let system = dir.join(SYSTEM);
    fs::create_dir(&system).unwrap();
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class("Actor", None);
    p.property(actor, "bDeleteMe", PropertyType::Bool, 0);
    let log = p.class(LOG_CLASS, Some(actor));
    p.property(log, "LogFileName", PropertyType::Str, 0);
    p.int_property(log, "LogAr", 0);
    fs::write(system.join(format!("{PACKAGE}.u")), p.bytes()).unwrap();
    let mut loader = Loader::new(&system, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    vm.options.data_dir = Some(dir.join(DATA));
    let class = vm.find_class(PACKAGE, LOG_CLASS).unwrap();
    let log = vm.new_object(class, None);
    (dir, vm, log)
}

fn log_call(vm: &mut Vm<Arc<Loader>>, log: ObjectId, name: &str, text: &str) {
    let mut args = [Value::Str(text.into())];
    let args = if name == CLOSE { &mut [][..] } else { &mut args[..] };
    assert_eq!(vm.call_native(name, Some(log), args).unwrap(), None);
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn file_log_writes_one_byte_per_utf16_unit_and_appends_after_reopening() {
    let (dir, mut vm, log) = log_fixture();
    let path = dir.join(DATA).join(SYSTEM).join(CLEAN);
    for text in ["a\u{ff}\u{100}\u{1f600}", ""] {
        log_call(&mut vm, log, OPEN, "stats\\day.1");
        assert_ne!(vm.store.read_or(log, FileLog::LogAr, 0), 0);
        log_call(&mut vm, log, WRITE, text);
        log_call(&mut vm, log, CLOSE, "");
        assert_eq!(vm.store.read_or(log, FileLog::LogAr, -1), 0);
        assert_eq!(vm.store.get(log, FileLog::LogFileName), Some(Value::Str(CLEAN.into())));
        log_call(&mut vm, log, WRITE, IGNORED);
    }
    assert_eq!(fs::read(path).unwrap(), b"a\xff\x7f\x7f\x7f\r\n\r\n");
    assert!(!dir.join(SYSTEM).join(CLEAN).exists());
}

#[test]
fn file_log_keeps_its_open_file_until_replaced_or_closed() {
    let (dir, mut vm, log) = log_fixture();
    let data = dir.join(DATA).join(SYSTEM);
    let original = data.join("first.txt");
    let old = data.join("old.txt");
    log_call(&mut vm, log, OPEN, "first");
    fs::rename(&original, &old).unwrap();
    fs::write(&original, b"replacement").unwrap();
    log_call(&mut vm, log, WRITE, "one");
    log_call(&mut vm, log, OPEN, "second");
    log_call(&mut vm, log, WRITE, "two");
    fs::create_dir(data.join("blocked.txt")).unwrap();
    log_call(&mut vm, log, OPEN, "blocked");
    assert_eq!(vm.store.read_or(log, FileLog::LogAr, -1), 0);
    assert_eq!(vm.store.get(log, FileLog::LogFileName), Some(Value::Str("blocked.txt".into())));
    log_call(&mut vm, log, WRITE, IGNORED);
    log_call(&mut vm, log, CLOSE, "");
    assert_eq!(fs::read(old).unwrap(), b"one\r\n");
    assert_eq!(fs::read(original).unwrap(), b"replacement");
    assert_eq!(fs::read(data.join("second.txt")).unwrap(), b"two\r\n");
}

#[test]
fn file_log_releases_each_actor_on_destruction_and_travel() {
    let (_dir, mut vm, log) = log_fixture();
    let other = vm.new_object(vm.store.object(log).class.unwrap(), None);
    log_call(&mut vm, log, OPEN, "left");
    log_call(&mut vm, other, OPEN, "right");
    assert!(vm.destroy(log).unwrap());
    assert!(!vm.host.logs.contains_key(&log));
    assert!(vm.host.logs.contains_key(&other));
    vm.leave_level("Next").unwrap();
    assert!(vm.host.logs.is_empty());
}
