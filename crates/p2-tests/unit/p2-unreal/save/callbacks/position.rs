use super::*;
use p2_script::flags::CPF_OPTIONAL_PARM;

const SAVING: &str = "Saving";
const BEGIN: &str = "Begin";
const LATER: &str = "Later";
const STARTED: &str = "Started";
const FINISHED: &str = "Finished";
const ENTERED: &str = "Entered";
const STEP: &str = "Step";
const INPUT: &str = "Input";
const PENDING: &str = "Pending";
const RETURN: &str = "ReturnValue";
type TestVm = Vm<Arc<Loader>>;

struct Saver {
    p: PackageBuilder,
    class: i32,
    state: i32,
    console: i32,
    started: i32,
    finished: i32,
    step: i32,
}

fn saver() -> Saver {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let level = p.class(LEVEL, Some(actor));
    p.object(level, "SavedLevel");
    let sleep = p.native_function(actor, "Sleep", 256);
    p.property(sleep, "Seconds", Ty::Float, CPF_PARM);
    let console = p.native_function(actor, "ConsoleCommand", 0);
    p.property(console, "Command", Ty::Str, CPF_PARM);
    p.property(console, RETURN, Ty::Str, CPF_PARM | CPF_RETURN_PARM);
    p.post_increment(actor);
    let class = p.class(CHILD, Some(actor));
    let [started, finished, step] = [STARTED, FINISHED, STEP].map(|field| p.int_property(class, field, 0));
    let state = p.state(class, SAVING);
    Saver { p, class, state, console, started, finished, step }
}

impl Saver {
    fn save(&self, code: Script) -> Script {
        code.token(Token::EatString).token(Token::FinalFunction).object(self.console).ascii("SaveGame 3").token(Token::EndFunctionParms)
    }

    fn after_sleep(&self) -> Script {
        count(Script::new().sleep(0.0), self.started)
    }

    fn finish(&mut self, body: Script) {
        let begin = self.p.name(BEGIN);
        self.p.script(self.state, count(body, self.finished).token(Token::Stop).label_table(&[(begin, 0)]));
    }

    fn spawn(self, tag: &str) -> (TestVm, ObjectId) {
        let mut vm = save_fixture(self.p, tag);
        let class = vm.find_class(PACKAGE, CHILD).unwrap();
        let id = vm.new_object(class, None);
        let state = vm.intern(SAVING);
        vm.goto_state(id, state, NameId::NONE).unwrap();
        (vm, id)
    }
}

fn count(code: Script, field: i32) -> Script {
    code.native(165).token(Token::InstanceVariable).object(field).token(Token::EndFunctionParms)
}

fn counts(vm: &TestVm, id: ObjectId) -> [i32; 3] {
    [STARTED, FINISHED, STEP].map(|field| vm.store.read_or(id, field, 0))
}

fn saves(vm: &TestVm) -> usize {
    vm.host.commands.iter().filter(|command| matches!(command, HostCommand::SaveGame { .. })).count()
}

fn load_save_made_by_state(vm: &mut TestVm, id: ObjectId) -> (TestVm, ObjectId) {
    vm.tick(id, 0.125).unwrap();
    assert_eq!((counts(vm, id), saves(vm)), ([0; 3], 0));
    vm.tick(id, 0.125).unwrap();
    assert_eq!(saves(vm), 1);
    let mut loaded = load_queued_save(vm, |_| {});
    let id = loaded.actors().find(|&id| loaded.store.is_a(id, CHILD)).unwrap();
    assert!(loaded.finish_load().is_empty());
    assert_eq!(saves(&loaded), 0);
    (loaded, id)
}

#[test]
fn a_save_statement_in_state_code_resumes_at_the_next_statement() {
    let mut saver = saver();
    let body = saver.save(saver.after_sleep());
    saver.finish(body);
    let (mut vm, id) = saver.spawn("save-direct-statement");
    let (mut loaded, copy) = load_save_made_by_state(&mut vm, id);
    assert_eq!(counts(&vm, id), [1, 1, 0]);
    assert_eq!(counts(&loaded, copy), [1, 0, 0]);
    for _ in 0..2 {
        loaded.tick(copy, 0.125).unwrap();
        assert_eq!((counts(&loaded, copy), saves(&loaded)), ([1, 1, 0], 0));
    }
}

#[test]
fn a_save_inside_a_called_function_does_not_replay_earlier_state_code() {
    for (tag, depth) in [("save-called-function", 1), ("save-nested-call", 2)] {
        let mut saver = saver();
        let entered = saver.p.int_property(saver.class, ENTERED, 0);
        let mut body = saver.save(count(Script::new(), entered));
        for level in 1..=depth {
            let advance = saver.p.function(saver.class, &format!("Advance{level}"), 0);
            saver.p.property(advance, "Count", Ty::Int, CPF_PARM);
            saver.p.script(advance, count(body, saver.step).return_void());
            let caller = if level == depth { Script::new().sleep(0.0) } else { count(Script::new(), entered) };
            body = count(caller.token(Token::FinalFunction).object(advance), saver.started).token(Token::EndFunctionParms);
        }
        saver.finish(body);
        let (mut vm, id) = saver.spawn(tag);
        let (mut loaded, copy) = load_save_made_by_state(&mut vm, id);
        assert_eq!((counts(&vm, id), vm.store.read_or(id, ENTERED, 0)), ([depth, 1, depth], depth), "{tag}");
        assert_eq!((counts(&loaded, copy), loaded.store.read_or(copy, ENTERED, 0)), ([depth, 0, 0], depth), "{tag}");
        for _ in 0..2 {
            loaded.tick(copy, 0.125).unwrap();
            assert_eq!((counts(&loaded, copy), loaded.store.read_or(copy, ENTERED, 0), saves(&loaded)), ([depth, 1, 0], depth, 0), "{tag}");
        }
    }
}

#[test]
fn a_save_used_as_an_argument_keeps_the_call_that_consumes_its_result() {
    let mut saver = saver();
    let apply = saver.p.function(saver.class, "Apply", 0);
    saver.p.property(apply, "Result", Ty::Str, CPF_PARM);
    saver.p.script(apply, count(Script::new(), saver.step).return_void());
    let body = saver.after_sleep().token(Token::FinalFunction).object(apply)
        .token(Token::FinalFunction).object(saver.console).ascii("SaveGame 3").token(Token::EndFunctionParms)
        .token(Token::EndFunctionParms);
    saver.finish(body);
    let (mut vm, id) = saver.spawn("save-inside-argument");
    let (mut loaded, copy) = load_save_made_by_state(&mut vm, id);
    assert_eq!(counts(&vm, id), [1, 1, 1]);
    assert_eq!(counts(&loaded, copy), [1, 0, 0]);
    loaded.tick(copy, 0.125).unwrap();
    assert_eq!(counts(&loaded, copy), [1, 1, 1]);
}

fn call_delegate(code: Script, delegate: i32, name: usize) -> Script {
    code.token(Token::DelegateFunction).object(delegate).object(name as i32)
}

#[test]
fn a_save_inside_a_bound_delegate_does_not_replay_the_state_call() {
    const LISTENER: &str = "Listener";
    const FALLBACK: &str = "OnAdvance";
    const BOUND: &str = "Advance";
    let mut saver = saver();
    let entered = saver.p.int_property(saver.class, ENTERED, 0);
    let advance = saver.p.function(saver.class, BOUND, 0);
    let input = saver.p.int_property(advance, INPUT, CPF_PARM);
    let received = Script::new().token(Token::Let).token(Token::InstanceVariable).object(entered).token(Token::LocalVariable).object(input);
    saver.p.script(advance, count(saver.save(received), saver.step).return_void());
    let fallback = saver.p.function(saver.class, FALLBACK, 0);
    saver.p.int_property(fallback, INPUT, CPF_PARM);
    saver.p.script(fallback, Script::new().return_void());
    let listener = saver.p.delegate_property(saver.class, LISTENER, fallback);
    let name = saver.p.name(FALLBACK);
    let body = count(call_delegate(saver.after_sleep(), listener, name), saver.started).token(Token::EndFunctionParms);
    saver.finish(body);
    let (mut vm, id) = saver.spawn("save-bound-delegate");
    let function = vm.intern(BOUND);
    assert!(vm.store.set(id, LISTENER, Value::Delegate { object: Some(id), function }));
    let (mut loaded, copy) = load_save_made_by_state(&mut vm, id);
    assert_eq!((counts(&vm, id), vm.store.read_or(id, ENTERED, 0)), ([2, 1, 1], 1));
    assert_eq!((counts(&loaded, copy), loaded.store.read_or(copy, ENTERED, 0)), ([2, 0, 0], 1));
    for _ in 0..2 {
        loaded.tick(copy, 0.125).unwrap();
        assert_eq!((counts(&loaded, copy), loaded.store.read_or(copy, ENTERED, 0), saves(&loaded)), ([2, 1, 0], 1, 0));
    }
}

#[test]
fn a_save_inside_a_delegate_argument_keeps_the_delegate_that_consumes_its_result() {
    let mut saver = saver();
    let [fetch, apply] = ["Fetch", "Apply"].map(|name| {
        let function = saver.p.function(saver.class, name, 0);
        (function, saver.p.delegate_property(saver.class, &format!("On{name}"), function), saver.p.name(name))
    });
    saver.p.int_property(fetch.0, RETURN, CPF_PARM | CPF_RETURN_PARM);
    saver.p.script(fetch.0, saver.save(Script::new()).token(Token::Return).token(Token::IntOne));
    let input = saver.p.int_property(apply.0, INPUT, CPF_PARM);
    let receive = Script::new().token(Token::Let).token(Token::InstanceVariable).object(saver.step).token(Token::LocalVariable).object(input);
    saver.p.script(apply.0, receive.return_void());
    let body = call_delegate(call_delegate(saver.after_sleep(), apply.1, apply.2), fetch.1, fetch.2)
        .token(Token::EndFunctionParms).token(Token::EndFunctionParms);
    saver.finish(body);
    let (mut vm, id) = saver.spawn("save-delegate-argument");
    let (mut loaded, copy) = load_save_made_by_state(&mut vm, id);
    assert_eq!(counts(&vm, id), [1, 1, 1]);
    assert_eq!(counts(&loaded, copy), [1, 0, 0]);
    for _ in 0..2 {
        loaded.tick(copy, 0.125).unwrap();
        assert_eq!(counts(&loaded, copy), [1, 1, 1]);
    }
}

#[test]
fn a_guarded_save_inside_a_condition_finishes_once_without_saving_again() {
    let mut saver = saver();
    let pending = saver.p.property(saver.class, PENDING, Ty::Bool, 0);
    let clear = |code: Script| code.token(Token::LetBool).token(Token::InstanceVariable).object(pending).token(Token::False);
    let busy = saver.p.function(saver.class, "StillBusy", 0);
    saver.p.property(busy, RETURN, Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    let save = |end| clear(saver.save(Script::new().token(Token::JumpIfNot).word(end).token(Token::InstanceVariable).object(pending)));
    let code = save(save(0).offset() as u16).token(Token::Return).token(Token::False);
    saver.p.script(busy, code);
    let loaded = saver.p.function(saver.class, LOADED, FUNC_EVENT);
    saver.p.script(loaded, clear(Script::new()).return_void());

    let begin = saver.p.name(BEGIN) as i32;
    let retry = |end| saver.after_sleep().token(Token::JumpIfNot).word(end)
        .token(Token::FinalFunction).object(busy).token(Token::EndFunctionParms)
        .token(Token::GotoLabel).token(Token::NameConst).object(begin);
    let body = retry(retry(0).offset() as u16);
    saver.finish(body);
    let (mut vm, id) = saver.spawn("save-guarded-condition");
    assert!(vm.store.set(id, PENDING, Value::Bool(true)));
    let (mut loaded, copy) = load_save_made_by_state(&mut vm, id);
    assert_eq!(counts(&vm, id), [1, 1, 0]);
    for _ in 0..2 {
        loaded.tick(copy, 0.125).unwrap();
        assert_eq!((counts(&loaded, copy), saves(&loaded)), ([1, 1, 0], 0));
    }
}

#[test]
fn a_label_jump_before_the_snapshot_replaces_the_saving_statement() {
    let mut saver = saver();
    let goto = saver.p.native_function(saver.class, "GotoState", 113);
    for name in ["NewState", "Label"] {
        saver.p.property(goto, name, Ty::Name, CPF_PARM | CPF_OPTIONAL_PARM);
    }
    let [state, begin, later] = [SAVING, BEGIN, LATER].map(|name| saver.p.name(name));
    let before = saver.p.function(saver.class, BEFORE, FUNC_EVENT);
    saver.p.script(before, Script::new().native(113).token(Token::NameConst).object(state as i32)
        .token(Token::NameConst).object(later as i32).token(Token::EndFunctionParms).return_void());
    let code = count(saver.save(saver.after_sleep()), saver.finished).token(Token::Stop);
    let target = code.offset();
    let code = count(code, saver.step).token(Token::Stop).label_table(&[(begin, 0), (later, target)]);
    saver.p.script(saver.state, code);
    let (mut vm, id) = saver.spawn("save-label-jump");
    let (mut loaded, copy) = load_save_made_by_state(&mut vm, id);
    assert_eq!(counts(&vm, id), [1, 0, 1]);
    assert_eq!(counts(&loaded, copy), [1, 0, 0]);
    for _ in 0..2 {
        loaded.tick(copy, 0.125).unwrap();
        assert_eq!((counts(&loaded, copy), saves(&loaded)), ([1, 0, 1], 0));
    }
}
