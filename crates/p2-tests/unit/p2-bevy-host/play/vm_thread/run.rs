use super::*;
use bevy::camera::visibility::SetViewVisibility;
use bevy::ecs::{system::SystemState, world::World};
use p2_package::flags::RF_NATIVE;
use p2_script::flags::{CPF_PARM, FUNC_EVENT};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType as Ty, Script, token::Token};
use p2_unreal::{Value, classes::{Actor, Controller, FPSController, FPSPawn, LevelInfo, Object, Pawn}, native::{Declared, Mirror}};

#[path = "run/input.rs"]
mod input;

const PACKAGE: &str = "Fixture";
const TICK_PROBE: u32 = 36;
const ROLE_AUTHORITY: u8 = 4;
const START: Vector = Vector::new(64.0, 0.0, 0.0);
const MOVED: Vector = Vector::new(64.0, 512.0, 0.0);
const SPEED: Vector = Vector::new(0.0, 300.0, 0.0);

fn level(p: PackageBuilder, name: &str, tag: &str) -> PlayWorld {
    let dir = p.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let map = loader.loaded_id(name).unwrap();
    let loader = Arc::new(loader);
    let mut vm = Vm::new(Arc::clone(&loader));
    let game = vm.find_class(name, "GameInfo").unwrap();
    let errors = vm.begin_play(map, game, "").unwrap();
    assert!(errors.is_empty(), "{errors:?}");
    PlayWorld::new(vm, loader, Vec3::ZERO, None)
}

fn stasis_world(tag: &str) -> (PlayWorld, ObjectId, ObjectId) {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class("Actor", None);
    p.property(actor, Actor::LastRenderTime.declared().name, Ty::Float, 0);
    let stasis = p.property(actor, Actor::bStasis.declared().name, Ty::Bool, 0);
    let hidden = p.property(actor, Actor::bHidden.declared().name, Ty::Bool, 0);
    let info = p.class("LevelInfo", Some(actor));
    p.property(info, LevelInfo::TimeSeconds.declared().name, Ty::Float, 0);
    p.object(info, "MapLevel");
    p.class("GameInfo", Some(actor));
    let pawn = p.class("Pawn", Some(actor));
    p.property(pawn, Pawn::Controller.declared().name, Ty::Object, 0);
    let npc = p.class("FPSPawn", Some(pawn));
    p.property(npc, FPSPawn::TimeTillStasis.declared().name, Ty::Float, 0);
    p.property(npc, FPSPawn::bAllowStasis.declared().name, Ty::Bool, 0);
    let hide = p.property(npc, "HideOnTick", Ty::Bool, 0);
    p.probe(npc, TICK_PROBE);
    let tick = p.function(npc, "Tick", FUNC_EVENT);
    p.property(tick, "Delta", Ty::Float, CPF_PARM);
    p.script(tick, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(hidden).token(Token::InstanceVariable).object(hide).return_void());
    p.object(npc, "TestPawn");
    let controller = p.class("Controller", Some(actor));
    p.property(controller, Controller::Pawn.declared().name, Ty::Object, 0);
    let ai = p.class("FPSController", Some(controller));
    p.property(ai, FPSController::bPendingStasis.declared().name, Ty::Bool, 0);
    let wake = p.function(ai, "ComeOutOfStasis", FUNC_EVENT);
    p.property(wake, "bDontRenew", Ty::Bool, CPF_PARM);
    p.script(wake, Script::new().token(Token::LetBool).token(Token::InstanceVariable).object(stasis).token(Token::False).return_void());
    p.object(ai, "TestController");

    let mut play = level(p, PACKAGE, tag);
    let vm = &mut play.sim_mut().unwrap().vm;
    let find = |kind| vm.actors().find(|&id| vm.store.is_a(id, kind)).unwrap();
    let (pawn, ai) = (find(Kind::FPSPawn), find(Kind::Controller));
    assert!(vm.store.set(ai, Controller::Pawn, Value::Object(Some(pawn))));
    assert!(vm.store.set(pawn, Pawn::Controller, Value::Object(Some(ai))));
    assert!(vm.store.set(pawn, FPSPawn::bAllowStasis, Value::Bool(true)));
    assert!(vm.store.set(pawn, FPSPawn::TimeTillStasis, Value::Float(0.05)));
    (play, pawn, ai)
}

#[derive(Clone, Copy, PartialEq)]
enum Sight {
    Camera,
    Shadow,
    Hidden,
}

fn visible_job(play: &mut PlayWorld, pawn: ObjectId, sight: Sight, batch: TickBatch) -> Job {
    let mut world = World::new();
    world.init_resource::<MoversSeen>();
    world.init_resource::<ShadowOnly>();
    let root = world.spawn_empty().id();
    let model = FollowActor { actor: pawn, scale: [1.0; 3].into(), pre_pivot: Vector::ZERO, skeletal: None };
    let entity = world.spawn((model, ChildOf(root), ViewVisibility::default())).id();
    let mut visible = VisibleEntities::default();
    if sight != Sight::Hidden {
        visible.push(entity, TypeId::of::<Mesh3d>());
        world.get_mut::<ViewVisibility>(entity).unwrap().set_visible();
    }
    if sight == Sight::Shadow {
        world.resource_mut::<ShadowOnly>().0.insert(root);
    }
    world.spawn((Camera::default(), visible));
    let mut state = SystemState::<DrawnActors>::new(&mut world);
    let job = next_job(play, state.get_mut(&mut world).unwrap(), &PlayerInput::default(), &mut InputBacklog::default(), &FrameTimes::default(), batch, HudCanvas::default());
    assert_eq!(job.visible.contains(&pawn), sight == Sight::Camera);
    assert_eq!(job.casting.contains(&pawn), sight == Sight::Shadow);
    job
}

#[test]
fn confirmed_draws_wake_a_pawn_and_shadow_only_frames_allow_stasis_during_catch_up() {
    for (tag, batches) in [("sight-frames", &[1, 1, 1, 1][..]), ("sight-pairs", &[2, 2]), ("sight-stall", &[4])] {
        let (mut play, pawn, ai) = stasis_world(tag);
        let run = |play: &mut PlayWorld, sight| {
            for &count in batches {
                let job = visible_job(play, pawn, sight, TickBatch { step: 1.0 / 60.0, count });
                let sim = play.sim_mut().unwrap();
                assert_eq!(sim.run(job).steps, count);
            }
        };
        run(&mut play, Sight::Hidden);
        let vm = &mut play.sim_mut().unwrap().vm;
        assert_eq!(vm.store.get(ai, FPSController::bPendingStasis), Some(Value::Bool(true)));
        assert!(vm.store.set(ai, FPSController::bPendingStasis, Value::Bool(false)));
        assert!(vm.store.set(ai, Actor::bStasis, Value::Bool(true)));
        run(&mut play, Sight::Camera);
        let vm = &play.sim_mut().unwrap().vm;
        assert_eq!(vm.store.get(ai, Actor::bStasis), Some(Value::Bool(false)), "{tag}");
        let last = vm.store.get(pawn, Actor::LastRenderTime);
        assert_eq!(last, vm.store.get(vm.level().unwrap(), LevelInfo::TimeSeconds));
        run(&mut play, Sight::Shadow);
        let vm = &play.sim_mut().unwrap().vm;
        assert_eq!(vm.store.get(pawn, Actor::LastRenderTime), last);
        assert_eq!(vm.store.get(ai, FPSController::bPendingStasis), Some(Value::Bool(true)));
    }
}

#[test]
fn a_pawn_that_hides_itself_during_a_stall_stops_renewing_its_last_draw() {
    let (mut play, pawn, ai) = stasis_world("sight-hidden");
    let job = visible_job(&mut play, pawn, Sight::Camera, TickBatch { step: 1.0 / 60.0, count: 1 });
    let sim = play.sim_mut().unwrap();
    sim.run(job);
    let last = sim.vm.store.get(pawn, Actor::LastRenderTime);
    assert!(sim.vm.store.set(pawn, "HideOnTick", Value::Bool(true)));
    let job = visible_job(&mut play, pawn, Sight::Camera, TickBatch { step: 1.0 / 60.0, count: 4 });
    let sim = play.sim_mut().unwrap();
    sim.run(job);
    assert_eq!(sim.vm.store.get(pawn, Actor::bHidden), Some(Value::Bool(true)));
    assert_eq!(sim.vm.store.get(pawn, Actor::LastRenderTime), last);
    assert_eq!(sim.vm.store.get(ai, FPSController::bPendingStasis), Some(Value::Bool(true)));
    assert!(sim.vm.store.set(pawn, "HideOnTick", Value::Bool(false)));
    let job = visible_job(&mut play, pawn, Sight::Hidden, TickBatch { step: 1.0 / 60.0, count: 1 });
    let sim = play.sim_mut().unwrap();
    sim.run(job);
    assert_eq!(sim.vm.store.get(pawn, Actor::bHidden), Some(Value::Bool(false)));
    assert_eq!(sim.vm.store.get(pawn, Actor::LastRenderTime), last);
}

#[test]
fn an_explicit_canvas_draw_counts_even_if_the_actor_is_hidden_in_the_world() {
    let (mut play, pawn, _) = stasis_world("sight-canvas");
    let job = visible_job(&mut play, pawn, Sight::Camera, TickBatch { step: 1.0 / 60.0, count: 4 });
    let sim = play.sim_mut().unwrap();
    sim.hud.drawn.push(pawn);
    assert!(sim.vm.store.set(pawn, "HideOnTick", Value::Bool(true)));
    sim.run(job);
    assert_eq!(sim.vm.store.get(pawn, Actor::bHidden), Some(Value::Bool(true)));
    let level = sim.vm.level().unwrap();
    assert_eq!(sim.vm.store.get(pawn, Actor::LastRenderTime), sim.vm.store.get(level, LevelInfo::TimeSeconds));
}

#[test]
fn fixed_frame_rates_give_the_same_stasis_transitions_across_an_eighty_ms_stall() {
    let mut baseline = None;
    for hz in [30, 60, 144, 267] {
        let (mut play, pawn, ai) = stasis_world(&format!("sight-{hz}"));
        let mut clock = SimulationClock::default();
        let mut samples = Vec::new();
        for sight in [Sight::Hidden, Sight::Camera, Sight::Shadow, Sight::Camera] {
            let mut elapsed = Duration::ZERO;
            let mut steps = 0;
            let mut frame = 0;
            while elapsed < Duration::from_millis(100) {
                frame += 1;
                let next = if sight == Sight::Shadow && frame == 1 {
                    Duration::from_millis(80)
                } else {
                    (elapsed + Duration::from_secs_f64(1.0 / f64::from(hz))).min(Duration::from_millis(100))
                };
                clock.advance(next - elapsed);
                elapsed = next;
                if let Some(batch) = clock.take() {
                    let job = visible_job(&mut play, pawn, sight, batch);
                    steps += play.sim_mut().unwrap().run(job).steps;
                }
            }
            assert_eq!(steps, 6);
            assert!(clock.drain_dropped().is_zero());
            let vm = &mut play.sim_mut().unwrap().vm;
            let pending = vm.store.read_or(ai, FPSController::bPendingStasis, false);
            assert_eq!(pending, sight != Sight::Camera, "{hz} Hz");
            assert!(!vm.store.read_or(ai, Actor::bStasis, false), "{hz} Hz");
            samples.push(vm.store.get(pawn, Actor::LastRenderTime));
            if pending {
                assert!(vm.store.set(ai, FPSController::bPendingStasis, Value::Bool(false)));
                assert!(vm.store.set(ai, Actor::bStasis, Value::Bool(true)));
            }
        }
        assert_eq!(samples[1], samples[2]);
        assert_ne!(samples[2], samples[3]);
        assert_eq!(baseline.get_or_insert_with(|| samples.clone()), &samples);
    }
}

struct SoundCopies {
    play: PlayWorld,
    followed: ObjectId,
    pair: [ObjectId; 2],
    snapshots: FxHashMap<ObjectId, ActorSnapshot>,
    natives: Mirror,
}

impl SoundCopies {
    fn new(tag: &str) -> Self {
        let native = Actor::Velocity.class();
        let mut p = PackageBuilder::new(native.package);
        let mut structs = FxHashMap::default();
        for (name, members) in [
            ("Vector", &[("X", Ty::Float), ("Y", Ty::Float), ("Z", Ty::Float)][..]),
            ("Rotator", &[("Pitch", Ty::Int), ("Yaw", Ty::Int), ("Roll", Ty::Int)]),
            ("Color", &[("B", Ty::Byte), ("G", Ty::Byte), ("R", Ty::Byte), ("A", Ty::Byte)]),
            ("PointRegion", &[("Zone", Ty::Object), ("iLeaf", Ty::Int), ("ZoneNumber", Ty::Byte)]),
            ("AnimRep", &[("AnimSequence", Ty::Name), ("bAnimLoop", Ty::Bool), ("AnimRate", Ty::Float), ("AnimFrame", Ty::Float), ("TweenRate", Ty::Float)]),
            ("UnEDLine", &[("Line", Ty::Int)]),
            ("ProjectorRenderInfoPtr", &[("Ptr", Ty::Int)]),
            ("LodSM", &[("Lod", Ty::Int)]),
        ] {
            let id = p.struct_type(name);
            for &(member, ty) in members {
                p.property(id, member, ty, 0);
            }
            structs.insert(name, id);
        }
        let declare = |p: &mut PackageBuilder, class: i32, fields: &[Declared]| {
            for field in fields {
                let element = field.ty.strip_prefix("array<").and_then(|ty| ty.strip_suffix('>'));
                let ty = match element.unwrap_or(field.ty) {
                    "bool" => Ty::Bool,
                    "byte" => Ty::Byte,
                    "int" => Ty::Int,
                    "float" => Ty::Float,
                    "name" => Ty::Name,
                    "str" => Ty::Str,
                    "object" => Ty::Object,
                    "class" => Ty::Class,
                    other => Ty::Struct(structs[other.strip_prefix("struct ").unwrap()]),
                };
                let property = if element.is_some() { p.array_property(class, field.name, ty, 0) } else { p.property(class, field.name, ty, 0) };
                p.array_dim(property, field.dim as i32);
            }
        };
        let object = p.class("Object", None);
        declare(&mut p, object, Object::Name.class().fields);
        let actor = p.class(native.name, Some(object));
        p.object_flags(actor, RF_NATIVE);
        declare(&mut p, actor, native.fields);
        p.default_value(actor, Actor::Role.declared().name, DefaultValue::Byte(ROLE_AUTHORITY));
        let info = p.class("LevelInfo", Some(actor));
        p.property(info, LevelInfo::TimeSeconds.declared().name, Ty::Float, 0);
        p.object(info, "MapLevel");
        p.class("GameInfo", Some(actor));

        let mut play = level(p, native.package, tag);
        let sim = play.sim_mut().unwrap();
        sim.view = Some(PlayerView { actor: None, location: Vector::ZERO, rotation: Default::default(), behind: false, interpolating: false, cutscene: false, bob_time: 0.0 });
        let vm = &mut sim.vm;
        let class = vm.find_class(native.package, native.name).unwrap();
        let [followed, sounding, control] = [(); 3].map(|()| vm.spawn(class, None, [Some(Value::Vector(START)), None]).unwrap().unwrap());
        let mut copies = Self { play, followed, pair: [sounding, control], snapshots: FxHashMap::default(), natives: Mirror::default() };
        for _ in 0..3 {
            copies.run(&[]);
        }
        assert_eq!(copies.read(), [(START, Vector::ZERO, false); 2]);
        copies
    }

    fn run(&mut self, sounding: &[ObjectId]) {
        let mut job = visible_job(&mut self.play, self.followed, Sight::Hidden, TickBatch { step: 1.0 / 60.0, count: 1 });
        job.sounding = sounding.to_vec();
        assert!(self.pair.iter().all(|actor| !job.followed.contains(actor) && !job.watched.contains(actor)));
        let frame = self.play.sim_mut().unwrap().run(job);
        self.snapshots.extend(frame.actor_changes);
        for (actor, words) in frame.native_changes {
            self.natives.insert(actor, words);
        }
    }

    fn move_both(&mut self) {
        let store = &mut self.play.sim_mut().unwrap().vm.store;
        for actor in self.pair {
            assert!(store.set(actor, Actor::Location, Value::Vector(MOVED)));
            assert!(store.set(actor, Actor::Velocity, Value::Vector(SPEED)));
        }
    }

    fn read(&self) -> [(Vector, Vector, bool); 2] {
        self.pair.map(|actor| {
            let snapshot = &self.snapshots[&actor];
            (snapshot.location, self.natives.read(actor, Actor::Velocity), snapshot.gone)
        })
    }
}

#[test]
fn a_sounding_actor_without_a_model_sends_its_moves_and_its_deletion() {
    let mut copies = SoundCopies::new("sounding-moves");
    let [sounding, _] = copies.pair;
    copies.move_both();
    copies.run(&[]);
    assert_eq!(copies.read(), [(START, Vector::ZERO, false); 2]);
    copies.run(&[sounding]);
    assert_eq!(copies.read(), [(MOVED, SPEED, false), (START, Vector::ZERO, false)]);
    let vm = &mut copies.play.sim_mut().unwrap().vm;
    for actor in copies.pair {
        assert!(vm.destroy(actor).unwrap());
    }
    copies.run(&[sounding]);
    assert_eq!(copies.read(), [(MOVED, SPEED, true), (START, Vector::ZERO, false)]);
}

#[test]
fn each_map_watches_its_own_zone_owners_and_traces_only_its_spatial_sounds() {
    use bevy::ecs::system::RunSystemOnce;

    let mut world = World::new();
    world.init_resource::<FrameTimes>();
    world.init_resource::<MoversSeen>();
    world.init_resource::<ShadowOnly>();
    world.init_resource::<PlayerInput>();
    let copies = SoundCopies::new("zone-owner-handoff");
    let [emitter, zone] = copies.pair;
    let mut play = Play::default();
    play.set(Some(copies.play));
    world.insert_resource(sound::SoundSources { generation: play.generation(), actors: vec![emitter], zone_owners: vec![zone] });
    world.insert_resource(play);
    world.run_system_once(hand_off).expect("hand off");
    let current = &world.resource::<Play>().world().unwrap().frame.job_buffers;
    assert_eq!(current.sounding, [emitter]);
    assert_eq!(current.watched, [zone]);

    world.resource_mut::<Play>().set(Some(PlayWorld::with_actors([])));
    world.run_system_once(hand_off).expect("hand off");
    let new = world.resource::<Play>().world().unwrap();
    assert!(new.fresh && new.frame.job_buffers.sounding.is_empty() && new.frame.job_buffers.watched.is_empty());
}

#[test]
fn an_unseen_sound_owner_sends_pitch_changes_without_moving() {
    let mut copies = SoundCopies::new("sound-pitch-only");
    let [owner, control] = copies.pair;
    for (pitch, watched) in [(96, false), (64, true), (32, true)] {
        let store = &mut copies.play.sim_mut().unwrap().vm.store;
        for actor in copies.pair {
            assert!(store.set(actor, Actor::SoundPitch, Value::Byte(pitch)));
        }
        let mut job = visible_job(&mut copies.play, copies.followed, Sight::Hidden, TickBatch { step: 1.0 / 60.0, count: 1 });
        if watched {
            job.watched.push(owner);
        } else {
            job.sounding.push(owner);
        }
        let frame = copies.play.sim_mut().unwrap().run(job);
        assert!(frame.actor_changes.iter().all(|(id, _)| *id != owner));
        for (actor, words) in frame.native_changes {
            assert_ne!(actor, control);
            copies.natives.insert(actor, words);
        }
        assert_eq!(copies.natives.copied(owner, Actor::SoundPitch), Some(pitch));
    }
}

#[test]
fn an_actor_whose_new_sound_the_mixer_has_not_reported_sends_its_moves() {
    let mut copies = SoundCopies::new("sounding-before-mix");
    let [started, _] = copies.pair;
    copies.move_both();
    copies.play.sim_mut().unwrap().audio.before_mix.push(started);
    copies.run(&[]);
    assert_eq!(copies.read(), [(MOVED, SPEED, false), (START, Vector::ZERO, false)]);
}
