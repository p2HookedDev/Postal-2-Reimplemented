use super::*;
use p2_math::Rotator;

const ADD_ROTATORS: u16 = 316;
const FRAME_MS: u64 = 8;
const FRAMES_PER_REPORT: usize = 2;
const SETTLED: usize = 2 * LOOK_SAMPLES;
const TURN_PER_COUNT: [i32; 2] = [20, 16];
const FULL_TURN: i32 = 0x10000;
const SEEN_FROM: &str = "SeenFrom";
const OWN_TURN: &str = "OwnTurn";
const LOCKED: Rotator = Rotator::new(-700, 12000, 0);
const TURNED_ASIDE: Rotator = Rotator::new(900, -5000, 0);
const SHAKES: [Rotator; 6] = [
    Rotator::new(900, -700, 250),
    Rotator::new(-1300, 400, -90),
    Rotator::ZERO,
    Rotator::new(FULL_TURN - 900, 1800, 0),
    Rotator::new(350, 536 - FULL_TURN, 30),
    Rotator::new(-500, -1500, -400),
];

pub(super) fn script_camera(p: &mut PackageBuilder, object: i32, actor: i32, player: i32) {
    let vector = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vector, axis, Ty::Float, 0);
    }
    let rotator = p.struct_type("Rotator");
    for axis in ["Pitch", "Yaw", "Roll"] {
        p.property(rotator, axis, Ty::Int, 0);
    }
    let add = p.native_function(object, "Add_RotatorRotator", ADD_ROTATORS);
    for arg in ["A", "B"] {
        p.property(add, arg, Ty::Struct(rotator), CPF_PARM);
    }
    let normalize = p.native_function(object, "Normalize", 0);
    p.property(normalize, "Rot", Ty::Struct(rotator), CPF_PARM);
    p.property(normalize, "ReturnValue", Ty::Struct(rotator), CPF_PARM | CPF_RETURN_PARM);
    let rotation = p.property(actor, Actor::Rotation.declared().name, Ty::Struct(rotator), 0);
    let shake = p.property(player, PlayerController::ShakeRot.declared().name, Ty::Struct(rotator), 0);
    p.property(player, PlayerController::bBehindView.declared().name, Ty::Bool, 0);
    let seen_from = p.property(player, SEEN_FROM, Ty::Object, 0);
    let own_turn = p.property(player, OWN_TURN, Ty::Struct(rotator), 0);
    let event = p.function(player, "PlayerCalcView", FUNC_EVENT);
    let [view_actor, _, view_rotation] = [("ViewActor", Ty::Object), ("ViewLocation", Ty::Struct(vector)), ("ViewRotation", Ty::Struct(rotator))]
        .map(|(name, ty)| p.property(event, name, ty, CPF_PARM | CPF_OUT_PARM));
    p.script(event, Script::new().token(Token::Let).token(Token::LocalVariable).object(view_actor).token(Token::InstanceVariable).object(seen_from)
        .token(Token::Let).token(Token::LocalVariable).object(view_rotation).token(Token::FinalFunction).object(normalize)
        .native(ADD_ROTATORS).native(ADD_ROTATORS).token(Token::InstanceVariable).object(rotation).token(Token::InstanceVariable).object(shake)
        .token(Token::EndFunctionParms).token(Token::InstanceVariable).object(own_turn).token(Token::EndFunctionParms)
        .token(Token::EndFunctionParms).return_void());
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SeenFrom {
    Pawn,
    Behind,
    OtherActor,
}

struct CameraTurn {
    shake: Rotator,
    own: Rotator,
}

fn still(_: usize, _: Rotator) -> CameraTurn {
    CameraTurn { shake: Rotator::ZERO, own: Rotator::ZERO }
}

fn shaken(report: usize, _: Rotator) -> CameraTurn {
    CameraTurn { shake: SHAKES[report % SHAKES.len()], own: Rotator::ZERO }
}

fn without_the_shake(report: usize, rotation: Rotator) -> CameraTurn {
    let CameraTurn { shake, .. } = shaken(report, rotation);
    CameraTurn { shake, own: Rotator::ZERO - shake }
}

fn swayed(report: usize, rotation: Rotator) -> CameraTurn {
    CameraTurn { own: SHAKES[(report + 1) % SHAKES.len()] + TURNED_ASIDE, ..shaken(report, rotation) }
}

fn locked(report: usize, rotation: Rotator) -> CameraTurn {
    let CameraTurn { shake, .. } = shaken(report, rotation);
    CameraTurn { shake, own: LOCKED - rotation - shake }
}

fn turned_aside(_: usize, _: Rotator) -> CameraTurn {
    CameraTurn { shake: Rotator::ZERO, own: TURNED_ASIDE }
}

fn turned_aside_every_other_report(report: usize, rotation: Rotator) -> CameraTurn {
    if report.is_multiple_of(2) { shaken(report, rotation) } else { turned_aside(report, rotation) }
}

struct ScriptedLook {
    world: World,
    jobs: Receiver<(Box<Simulation>, Job)>,
    done: Sender<(Box<Simulation>, VmFrame)>,
    away: Option<(Box<Simulation>, Job)>,
    frames: usize,
    reports: usize,
    camera: fn(usize, Rotator) -> CameraTurn,
    seen_from: SeenFrom,
    rotation: Rotator,
    view: Rotator,
    sent: [i32; 2],
    waiting: [i32; 2],
}

impl ScriptedLook {
    fn new(tag: &str, first_yaw: i32) -> Self {
        let (mut world, ..) = input_world(tag);
        world.init_resource::<OverlayLook>();
        world.spawn(SceneView::default());
        let (jobs, inbox) = std::sync::mpsc::channel();
        let (outbox, done) = std::sync::mpsc::channel();
        let mut play = world.resource_mut::<Play>();
        (play.threaded, play.fixed) = (true, None);
        let shown = play.world_mut().unwrap();
        shown.worker = Some(Worker { jobs, done: Mutex::new(done) });
        shown.presented = true;
        Self {
            world,
            jobs: inbox,
            done: outbox,
            away: None,
            frames: 0,
            reports: 0,
            camera: still,
            seen_from: SeenFrom::Pawn,
            rotation: Rotator::new(0, first_yaw, 0),
            view: Rotator::ZERO,
            sent: [0; 2],
            waiting: [0; 2],
        }
    }

    fn learned(tag: &str, first_yaw: i32) -> Self {
        let mut look = Self::new(tag, first_yaw);
        look.pass(SETTLED);
        look.check_ahead(SETTLED);
        look
    }

    fn pass(&mut self, reports: usize) {
        for _ in 0..reports * FRAMES_PER_REPORT {
            self.frame();
        }
    }

    fn frame(&mut self) -> bevy::math::Quat {
        let due = self.frames.is_multiple_of(FRAMES_PER_REPORT);
        if let Some((mut sim, job)) = self.away.take_if(|_| due) {
            self.script_turn(&mut sim, job.mouse);
            let report = sim.run(job);
            self.done.send((sim, report)).unwrap();
        }
        let counts = [10 + (self.frames % 3) as i32, -3 - (self.frames % 4) as i32];
        self.frames += 1;
        self.world.resource_mut::<PlayerInput>().mouse = counts.map(|count| count as f32);
        frame(&mut self.world, FRAME_MS);
        self.world.run_system_once(look_ahead).unwrap();
        self.waiting = [0, 1].map(|axis| self.waiting[axis] + counts[axis]);
        if let Ok(job) = self.jobs.try_recv() {
            self.sent = std::mem::take(&mut self.waiting);
            self.away = Some(job);
        }
        if self.reports > 0 {
            let overlay = self.world.resource::<OverlayLook>().0.map(|look| look.rotation);
            assert_eq!(overlay, Some(camera(self.view)), "frame {}: the overlay keeps the script's view", self.frames);
        }
        self.world.query::<&SceneView>().single(&self.world).unwrap().rotation
    }

    fn script_turn(&mut self, sim: &mut Simulation, counts: [f32; 2]) {
        let [yaw, pitch] = [0, 1].map(|axis| counts[axis] as i32 * TURN_PER_COUNT[axis]);
        self.rotation = (self.rotation + Rotator::new(pitch, yaw, 0)).map(|angle| angle & (FULL_TURN - 1));
        let CameraTurn { shake, own } = (self.camera)(self.reports, self.rotation);
        self.reports += 1;
        self.view = (self.rotation + shake + own).map(|angle| shortest_turn(0, angle));
        let vm = &mut sim.vm;
        let player = vm.player().unwrap();
        let pawn = vm.store.read_or(player, Controller::Pawn, None);
        let seen_from = if self.seen_from == SeenFrom::OtherActor { vm.level() } else { pawn };
        assert!(vm.store.set(player, Actor::Rotation, Value::Rotator(self.rotation)));
        assert!(vm.store.set(player, PlayerController::ShakeRot, Value::Rotator(shake)));
        assert!(vm.store.set(player, OWN_TURN, Value::Rotator(own)));
        assert!(vm.store.set(player, SEEN_FROM, Value::Object(seen_from)));
        assert!(vm.store.set(player, PlayerController::bBehindView, Value::Bool(self.seen_from == SeenFrom::Behind)));
    }

    fn check_ahead(&mut self, reports: usize) {
        for _ in 0..reports * FRAMES_PER_REPORT {
            let shown = self.frame();
            let [yaw, pitch] = [0, 1].map(|axis| (self.sent[axis] + self.waiting[axis]) * TURN_PER_COUNT[axis]);
            assert_eq!(shown, camera(self.view + Rotator::new(pitch, yaw, 0)), "frame {}: the camera runs ahead of {:?} by the mouse's {yaw} yaw and {pitch} pitch", self.frames, self.view);
        }
    }

    fn check_not_ahead(&mut self, reports: usize) {
        for _ in 0..reports * FRAMES_PER_REPORT {
            let shown = self.frame();
            let world = self.world.resource::<Play>().world.as_ref().unwrap();
            let (_, glided) = world.shown.view((Vector::ZERO, self.view));
            assert_eq!(shown, camera(glided), "frame {}: the camera only moves between the script's views, now {:?}", self.frames, self.view);
        }
    }
}

fn camera(rotation: Rotator) -> bevy::math::Quat {
    SceneView::look_from(Vector::ZERO, rotation, Vec3::ZERO).rotation
}

#[test]
fn script_shake_in_every_report_keeps_the_learned_turn_ahead_in_yaw_and_pitch() {
    for (tag, wrap) in [("look-half-turn", FULL_TURN / 2), ("look-full-turn", FULL_TURN)] {
        let mut look = ScriptedLook::learned(tag, wrap - 14000);
        for camera in [shaken, still, shaken] {
            look.camera = camera;
            look.check_ahead(2 * SHAKES.len());
        }
    }
}

#[test]
fn the_turn_is_learned_anew_under_shake_after_a_view_from_elsewhere() {
    for (tag, seen_from) in [("look-back-behind", SeenFrom::Behind), ("look-back-other", SeenFrom::OtherActor)] {
        let mut look = ScriptedLook::learned(tag, 0);
        (look.camera, look.seen_from) = (shaken, seen_from);
        look.pass(SETTLED);
        look.seen_from = SeenFrom::Pawn;
        look.pass(LOOK_SAMPLES + 2);
        look.check_ahead(SHAKES.len());
    }
}

#[test]
fn a_mod_camera_that_comes_and_goes_with_the_shake_adds_no_false_turn() {
    let mut look = ScriptedLook::learned("look-changing", 0);
    look.camera = turned_aside_every_other_report;
    look.check_ahead(2 * SHAKES.len());
}

#[test]
fn a_camera_that_leaves_the_shake_out_keeps_the_learned_turn_ahead() {
    let mut look = ScriptedLook::learned("look-unshaken", 0);
    look.camera = without_the_shake;
    look.check_ahead(2 * SHAKES.len());
}

#[test]
fn a_camera_a_mod_turns_is_judged_by_its_own_view() {
    let mut look = ScriptedLook::learned("look-mod", 0);
    for own_camera in [swayed, locked] {
        look.camera = own_camera;
        look.pass(SETTLED);
        look.check_not_ahead(SHAKES.len());
        look.camera = turned_aside;
        look.pass(SETTLED);
        look.check_ahead(SHAKES.len());
    }
}

#[test]
fn a_shaken_view_from_behind_or_from_another_actor_never_runs_ahead() {
    for (tag, seen_from) in [("look-behind", SeenFrom::Behind), ("look-other", SeenFrom::OtherActor)] {
        let mut look = ScriptedLook::learned(tag, 0);
        (look.camera, look.seen_from) = (shaken, seen_from);
        look.pass(SETTLED);
        look.check_not_ahead(2 * SHAKES.len());
    }
}

#[test]
fn only_an_exact_pawn_view_from_the_active_controller_supplies_a_turn() {
    let (mut world, controller, _) = input_level("look-exact");
    let sim = world.sim_mut().unwrap();
    let pawn = sim.vm.store.read_or(controller, Controller::Pawn, None).unwrap();
    let rotation = Rotator::new(-200, 65400, 13);
    let shake = Rotator::new(700, 500, -30);
    assert!(sim.vm.store.set(controller, SEEN_FROM, Value::Object(Some(pawn))));
    assert!(sim.vm.store.set(controller, Actor::Rotation, Value::Rotator(rotation)));
    assert!(sim.vm.store.set(controller, PlayerController::ShakeRot, Value::Rotator(shake)));
    let view = sim.vm.player_view().unwrap().unwrap();
    assert_eq!(view.rotation, Rotator::new(500, 364, -17));
    assert_eq!(sim.unshaken_rotation(&view), Some(rotation));
    for delta in [Rotator::new(1, 0, 0), Rotator::new(0, -1, 0), Rotator::new(0, 0, 1)] {
        let shifted = PlayerView { rotation: view.rotation + delta, ..view };
        assert_eq!(sim.unshaken_rotation(&shifted), None);
    }
    assert_eq!(sim.unshaken_rotation(&PlayerView { actor: Some(controller), ..view }), None);
    assert_eq!(sim.unshaken_rotation(&PlayerView { behind: true, ..view }), None);
    assert_eq!(sim.unshaken_rotation(&PlayerView { interpolating: true, ..view }), None);
    let viewport = sim.vm.viewport().unwrap();
    assert!(sim.vm.store.set(viewport, Player::Actor, Value::Object(None)));
    assert_eq!(sim.unshaken_rotation(&view), None);
    let frame = VmFrame { view: Some(view), unshaken: Some(rotation), ..VmFrame::default() }.recycle(0.01);
    assert!(frame.view.is_none() && frame.unshaken.is_none());
}
