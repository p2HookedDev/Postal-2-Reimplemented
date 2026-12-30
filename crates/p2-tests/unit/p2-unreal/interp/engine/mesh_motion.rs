use super::*;

const TURN: &str = "Turn";
const WARP: &str = "Warp";
const SHIFT: &str = "Shift";
const OFFSET: &str = "Offset";
const AIM: &str = "Aim";
const SCALE: &str = "ScaleUniform";
const STRETCH: &str = "ScaleAxes";
const VETO: &str = "RejectChild";
const PREVIOUS: &str = "PreviousChild";
const LAST: &str = "LastChild";
const NOTIFIED: &str = "NotifiedBy";
const MOVER: &str = "Mover";
const SWITCHED: &str = "SwitchedActor";
const SOLID: &str = "bSolid";
const ARMED: &str = "bSwitches";
const ON_TOUCH: &str = "bSwitchOnTouch";
const TOUCHED: &str = "TouchedBy";
const JOINS: &str = "bJoins";
const LEAVES: &str = "bLeaves";
const JOINED: i32 = 7;
const QUARTER: i32 = 16384;
const UP: Vector = Vector::new(0.0, 0.0, 32.0);
const EXT: Vector = Vector::new(1.0, 1.0, 1.0);

struct Motion {
    vm: Vm<Arc<Loader>>,
    class: ClassId,
    caller: ObjectId,
    wall: ObjectId,
    skin: ObjectId,
}

impl Motion {
    fn new(tag: &str) -> Self {
        Self::with_panel(tag, CLASS)
    }

    fn with_panel(tag: &str, panel: &str) -> Self {
        let (mut p, actor, class, vec) = mesh_trace_package();
        let mover = p.class(MOVER, Some(class));
        let rotation = structure(&mut p, "Rotator", &["Pitch", "Yaw", "Roll"], PropertyType::Int);
        for field in ["Rotation", "RelativeRotation"] {
            p.property(actor, field, rotation, 0);
        }
        let [.., collides] = ["bMovable", "bJustTeleported", "bBlockActors", "bCollideWorld"].map(|field| p.property(actor, field, PropertyType::Bool, 0));
        let joined_tag = p.int_property(actor, Actor::JoinedTag.declared().name, 0);
        let destroy = p.native_function(actor, "Destroy", 279);
        p.property(destroy, RESULT, PropertyType::Bool, CPF_PARM | CPF_RETURN_PARM);
        p.property(actor, "DrawType", PropertyType::Byte, 0);
        p.property(actor, "RelativeLocation", vec, 0);
        p.property(actor, "Base", PropertyType::Object, 0);
        p.array_property(actor, "Attached", PropertyType::Object, 0);
        p.array_property(actor, "Touching", PropertyType::Object, 0);
        let [veto, previous, last, switched] = [VETO, PREVIOUS, LAST, SWITCHED].map(|field| p.property(class, field, PropertyType::Object, 0));
        let [solid, armed, joins, leaves] = [SOLID, ARMED, JOINS, LEAVES].map(|field| p.property(class, field, PropertyType::Bool, 0));
        let equal = p.native_function(actor, "EqualEqual_ObjectObject", 114);
        for arg in ["A", "B"] {
            p.property(equal, arg, PropertyType::Object, CPF_PARM);
        }
        let event = "EncroachingOn";
        let notify = "EncroachedBy";
        if let Some(bit) = crate::states::probe_bit(notify) {
            p.probe(class, bit);
        }
        let notified = p.property(class, NOTIFIED, PropertyType::Object, 0);
        let receive = p.function(class, notify, p2_script::flags::FUNC_EVENT);
        let source = p.property(receive, "Source", PropertyType::Object, CPF_PARM);
        p.script(receive, Script::new()
            .token(Token::Let).token(Token::InstanceVariable).object(notified).token(Token::LocalVariable).object(source)
            .token(Token::Return).token(Token::Nothing));
        if let Some(bit) = crate::states::probe_bit(event) {
            p.probe(class, bit);
            p.probe(mover, bit);
        }
        let callback = p.function(class, event, p2_script::flags::FUNC_EVENT);
        let other = p.property(callback, "Other", PropertyType::Object, CPF_PARM);
        p.property(callback, RESULT, PropertyType::Bool, CPF_PARM | CPF_RETURN_PARM);
        let switch = |s: Script| s.token(Token::LetBool).context_field(switched, collides, 4).token(Token::InstanceVariable).object(solid);
        let on_touch = p.property(class, ON_TOUCH, PropertyType::Bool, 0);
        let touched = p.property(class, TOUCHED, PropertyType::Object, 0);
        if let Some(bit) = crate::states::probe_bit("Touch") {
            p.probe(class, bit);
            p.probe(mover, bit);
        }
        let touch = p.function(class, "Touch", p2_script::flags::FUNC_EVENT);
        let contact = p.property(touch, "Other", PropertyType::Object, CPF_PARM);
        p.script(touch, run_once(Script::new(), on_touch, switch)
            .token(Token::Let).token(Token::InstanceVariable).object(touched).token(Token::LocalVariable).object(contact)
            .return_void());
        let join = |s: Script| s.token(Token::Let).context_field(switched, joined_tag, 4).token(Token::IntConst).int(JOINED);
        let leave = |s: Script| s.native(279).token(Token::EndFunctionParms);
        p.script(callback, run_once(run_once(run_once(Script::new(), armed, switch), joins, join), leaves, leave)
            .token(Token::Let).token(Token::InstanceVariable).object(previous).token(Token::InstanceVariable).object(last)
            .token(Token::Let).token(Token::InstanceVariable).object(last).token(Token::LocalVariable).object(other)
            .token(Token::Return).native(114).token(Token::LocalVariable).object(other)
            .token(Token::InstanceVariable).object(veto).token(Token::EndFunctionParms));
        for (wrapper, native, slot, ty) in [
            (TURN, "SetRotation", 299, rotation),
            (WARP, "SetLocation", 267, vec),
            (SHIFT, "Move", 266, vec),
            (OFFSET, "SetRelativeLocation", 0, vec),
            (AIM, "SetRelativeRotation", 0, rotation),
        ] {
            let setter = p.native_function(actor, native, slot);
            p.property(setter, "NewPlacement", ty, CPF_PARM);
            if wrapper == WARP {
                p.property(setter, "bIgnoreEncroachment", PropertyType::Bool, OPTIONAL);
            }
            p.property(setter, RESULT, PropertyType::Bool, CPF_PARM | CPF_RETURN_PARM);
            let f = p.function(class, wrapper, 0);
            let input = p.property(f, INPUT, ty, CPF_PARM);
            let code = Script::new().token(Token::Return);
            let code = if slot == 0 { code.token(Token::FinalFunction).object(setter) } else { code.native(slot) };
            p.script(f, code.token(Token::LocalVariable).object(input).token(Token::EndFunctionParms));
        }
        mesh_setter(&mut p, actor, class, "SetDrawScale", SCALE, PropertyType::Float);
        mesh_setter(&mut p, actor, class, "SetDrawScale3D", STRETCH, vec);
        let (mut vm, class, caller) = fixture(p, tag);
        let panel = vm.find_class(PACKAGE, panel).unwrap();
        let wall = mesh_wall(&mut vm, panel);
        let mesh = vm.stub("Panel", crate::bones::STATIC_MESH);
        let skin = vm.stub("Coating", TEXTURE);
        assert!(vm.store.set(wall, Actor::StaticMesh, Object(Some(mesh))));
        assert!(vm.store.set(wall, Actor::DrawType, Byte(p2_assets::EDrawType::StaticMesh as u8)));
        assert!(vm.store.set(wall, Actor::Skins, Value::Array(vec![Object(Some(skin))])));
        assert!(vm.store.set(wall, Actor::PrePivot, vector(128.0, 0.0, 0.0)));
        assert!(vm.store.set(wall, Actor::DrawScale3D, vector(-1.0, 2.0, 1.0)));
        assert!(vm.store.set(wall, Actor::bMovable, Bool(true)));
        vm.world.primitives.seed_mesh(mesh, 192.0, 2176.0, 0);
        Self { vm, class, caller, wall, skin }
    }

    fn door(&mut self, target: Vector, solid: [bool; 2]) -> (ObjectId, [ObjectId; 2]) {
        let class = self.vm.find_class(PACKAGE, MOVER).unwrap();
        let mover = mesh_wall(&mut self.vm, class);
        let mesh = self.vm.store.get(self.wall, Actor::StaticMesh).unwrap();
        assert!(self.vm.store.set(mover, Actor::StaticMesh, mesh));
        assert!(self.vm.store.set(mover, Actor::DrawType, Byte(p2_assets::EDrawType::StaticMesh as u8)));
        assert!(self.vm.store.set(mover, Actor::PrePivot, vector(128.0, 0.0, 0.0)));
        for (flag, on) in [(Actor::bWorldGeometry, false), (Actor::bMovable, true), (Actor::bBlockActors, true)] {
            assert!(self.vm.store.set(mover, flag, Bool(on)));
        }
        assert!(self.vm.store.set(mover, Actor::JoinedTag, Int(JOINED)));
        let blockers = [0, 1].map(|i| {
            let blocker = self.vm.new_object(self.class, None);
            let at = target + X * 64.0 + Y * [-4.0, 4.0][i];
            assert!(self.vm.store.set(blocker, Actor::Location, Value::Vector(at)));
            for (flag, on) in [(Actor::bCollideActors, true), (Actor::bBlockNonZeroExtentTraces, true), (Actor::bCollideWorld, solid[i])] {
                assert!(self.vm.store.set(blocker, flag, Bool(on)));
            }
            for field in [Actor::CollisionRadius, Actor::CollisionHeight] {
                assert!(self.vm.store.set(blocker, field, Float(1.0)));
            }
            blocker
        });
        self.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        assert!(self.vm.is_encroacher(mover));
        assert_eq!(blockers.map(|id| self.vm.is_encroacher(id)), [false; 2]);
        assert_eq!(blockers.map(|id| self.vm.is_blocked_by(mover, id)), solid);
        (mover, blockers)
    }

    fn invoke(&mut self, actor: ObjectId, name: &str, value: Value) -> Option<Value> {
        let f = self.vm.find_function(self.class, name).unwrap().unwrap();
        self.vm.call(&f, Some(actor), self.class, [value]).unwrap()
    }

    fn attach(&mut self) -> ObjectId {
        let base = self.vm.new_object(self.class, None);
        assert!(self.vm.store.set(base, Actor::bMovable, Bool(true)));
        self.vm.set_base(self.wall, Some(base), Vector::new(0.0, 0.0, 1.0)).unwrap();
        base
    }

    fn check(&mut self, at: Vector, axis: Vector) {
        let vm = &mut self.vm;
        let line = at - axis * 2048.0;
        let center = at - axis * 64.0;
        let trace = vm.find_function(self.class, SEPARATE).unwrap().unwrap();
        assert!(vm.store.set(self.caller, Actor::Location, Value::Vector(line + UP)));
        assert!(vm.store.set(self.caller, END, Value::Vector(line - UP)));
        assert_eq!(vm.call(&trace, Some(self.caller), self.class, []).unwrap(), Some(Object(Some(self.wall))), "line at {line:?}");
        assert_eq!(vm.store.get(self.caller, SURFACE), Some(Object(Some(self.skin))));
        assert!((vm.store.vector(self.wall, Actor::Location) - at).size() < 0.001);
        let half = Vector::new(16.0 + 16.0 * axis.y.abs(), 16.0 + 16.0 * axis.x.abs(), 0.0);
        let (min, max) = vm.placed_bounds(self.wall).unwrap();
        assert!((min - (center - half)).size() < 0.001 && (max - (center + half)).size() < 0.001, "{min:?} {max:?}");
        assert!(vm.first_world_hit(center + UP, center - UP, EXT, None).is_some());
        assert!(vm.world_encroached(center, EXT, None));
    }

    fn clear(&mut self, at: Vector, axis: Vector) {
        for (distance, extent) in [(2048.0, Vector::ZERO), (64.0, EXT)] {
            let p = at - axis * distance;
            assert!(self.vm.first_world_hit(p + UP, p - UP, extent, None).is_none());
            assert!(!self.vm.world_encroached(p, EXT, None));
        }
    }
}

const X: Vector = Vector::new(1.0, 0.0, 0.0);
const Y: Vector = Vector::new(0.0, 1.0, 0.0);

#[test]
fn blocked_mesh_move_obeys_the_script_veto_before_committing_the_pose() {
    let mut m = Motion::with_panel("blocked-panel", MOVER);
    let base = m.wall;
    assert!(m.vm.is_encroacher(base));
    let blocker = m.vm.new_object(m.class, None);
    let target = X * 4096.0;
    assert!(m.vm.store.set(base, Actor::bBlockActors, Bool(true)));
    assert!(m.vm.store.set(blocker, Actor::Location, Value::Vector(target - X * 64.0)));
    for flag in [Actor::bCollideWorld, Actor::bCollideActors, Actor::bBlockZeroExtentTraces, Actor::bBlockNonZeroExtentTraces] {
        assert!(m.vm.store.set(blocker, flag, Bool(true)));
    }
    for field in [Actor::CollisionRadius, Actor::CollisionHeight] {
        assert!(m.vm.store.set(blocker, field, Float(1.0)));
    }
    m.vm.cache_world_shapes(p2_collision::StaticWorld::default());
    m.vm.relocate(blocker);
    assert!(m.vm.store.set(base, VETO, Object(Some(blocker))));
    assert!(!m.vm.move_encroacher(base, target, Rotator::ZERO).unwrap());
    assert_eq!(m.vm.store.get(base, LAST), Some(Object(Some(blocker))));
    assert_eq!(m.vm.store.get(blocker, NOTIFIED), Some(Object(None)));
    m.check(Vector::ZERO, X);
    assert!(m.vm.store.set(base, VETO, Object(None)));
    assert!(m.vm.move_encroacher(base, target, Rotator::ZERO).unwrap());
    assert_eq!(m.vm.store.get(base, PREVIOUS), Some(Object(Some(blocker))));
    assert_eq!(m.vm.store.get(blocker, NOTIFIED), Some(Object(Some(base))));
    m.check(target, X);
    m.clear(Vector::ZERO, X);
}

#[derive(Clone, Copy)]
enum Change {
    Blocking(usize),
    Join(usize),
    DestroyMover,
}

#[test]
fn mesh_mover_rechecks_blocking_after_each_encroachment_callback() {
    let target = X * 4096.0;
    let seen = [
        ([true, true], None, Some(1)),
        ([true, true], Some(Change::Blocking(1)), Some(1)),
        ([true, true], Some(Change::Blocking(0)), None),
        ([true, false], Some(Change::Blocking(1)), Some(1)),
        ([true, true], Some(Change::Join(1)), Some(1)),
        ([true, true], Some(Change::Join(0)), None),
        ([true, true], Some(Change::DestroyMover), None),
    ].map(|(solid, change, veto): ([bool; 2], Option<Change>, Option<usize>)| {
        let mut m = Motion::new("switched-blocker");
        let (mover, blockers) = m.door(target, solid);
        let mut after = solid;
        if let Some(Change::Blocking(i) | Change::Join(i)) = change {
            assert!(m.vm.store.set(mover, SWITCHED, Object(Some(blockers[i]))));
        }
        let flag = match change {
            None => None,
            Some(Change::Blocking(i)) => {
                after[i] = !solid[i];
                assert!(m.vm.store.set(mover, SOLID, Bool(after[i])));
                Some(ARMED)
            }
            Some(Change::Join(_)) => Some(JOINS),
            Some(Change::DestroyMover) => Some(LEAVES),
        };
        if let Some(flag) = flag {
            assert!(m.vm.store.set(mover, flag, Bool(true)));
        }
        assert!(m.vm.store.set(mover, VETO, Object(veto.map(|i| blockers[i]))));
        let moved = m.invoke(mover, SHIFT, Value::Vector(target)) == Some(Bool(true));
        assert_eq!(blockers.map(|id| m.vm.is_blocked_by(mover, id)), after);
        assert_eq!(m.vm.store.is_deleted(mover), matches!(change, Some(Change::DestroyMover)));
        assert_eq!([0, 1].map(|i| m.vm.is_joined_to(blockers[i], mover)), [0, 1].map(|i| matches!(change, Some(Change::Join(j)) if i == j)));
        let asked = [PREVIOUS, LAST].map(|field| blockers.iter().position(|&id| m.vm.store.get(mover, field) == Some(Object(Some(id)))));
        let notified = blockers.map(|id| m.vm.store.get(id, NOTIFIED) == Some(Object(Some(mover))));
        (moved, m.vm.store.vector(mover, Actor::Location), asked, notified)
    });
    assert_eq!(seen, [
        (false, Vector::ZERO, [Some(0), Some(1)], [false, false]),
        (true, target, [None, Some(0)], [true, false]),
        (true, target, [Some(0), Some(1)], [false, true]),
        (false, Vector::ZERO, [Some(0), Some(1)], [false, false]),
        (true, target, [None, Some(0)], [true, false]),
        (true, target, [Some(0), Some(1)], [false, true]),
        (false, Vector::ZERO, [None, Some(0)], [false, false]),
    ]);
}

#[test]
fn door_touch_can_change_the_next_notification_but_never_runs_on_veto() {
    let target = X * 4096.0;
    for (blocks, veto) in [(true, true), (true, false), (false, false)] {
        let mut m = Motion::new("door-touch");
        let (door, [first, second]) = m.door(target, [false, blocks]);
        assert!(m.vm.store.set(door, SWITCHED, Object(Some(second))));
        assert!(m.vm.store.set(door, SOLID, Bool(!blocks)));
        assert!(m.vm.store.set(door, ON_TOUCH, Bool(true)));
        if veto {
            assert!(m.vm.store.set(door, VETO, Object(Some(second))));
        }
        assert_eq!(m.invoke(door, SHIFT, Value::Vector(target)), Some(Bool(!veto)));
        assert_eq!(m.vm.store.get(door, LAST) == Some(Object(Some(second))), blocks);
        assert_eq!(m.vm.is_blocked_by(door, second), if veto { blocks } else { !blocks });
        assert_eq!(m.vm.store.get(second, NOTIFIED) == Some(Object(Some(door))), !veto && !blocks);
        let contacts = |id| m.vm.store.object_list(id, Actor::Touching);
        if veto {
            assert!(contacts(door).is_empty() && contacts(first).is_empty() && contacts(second).is_empty());
            continue;
        }
        assert_eq!(contacts(door), if blocks { vec![first, second] } else { vec![first] });
        assert_eq!(contacts(first), [door]);
        assert_eq!(contacts(second), if blocks { vec![door] } else { Vec::new() });
        assert_eq!(m.invoke(door, SHIFT, Value::Vector(target * -1.0)), Some(Bool(true)));
        for id in [door, first, second] {
            assert!(m.vm.store.object_list(id, Actor::Touching).is_empty());
        }
    }
}

#[test]
fn door_touches_the_pivoted_mesh_that_reaches_it_even_when_its_cylinder_misses() {
    let target = X * 4096.0;
    let mut m = Motion::new("door-contact-box");
    let (door, [outside, inside]) = m.door(target, [false; 2]);
    for actor in [outside, inside] {
        let mesh = m.vm.store.get(door, Actor::StaticMesh).unwrap();
        assert!(m.vm.store.set(actor, Actor::StaticMesh, mesh));
        assert!(m.vm.store.set(actor, Actor::DrawType, Byte(p2_assets::EDrawType::StaticMesh as u8)));
        assert!(m.vm.store.set(actor, Actor::DrawScale, Float(1.0)));
        assert!(m.vm.store.set(actor, Actor::DrawScale3D, Value::Vector(EXT)));
        assert!(m.vm.store.set(actor, Actor::Rotation, rot(QUARTER / 2, 0, 0)));
    }
    assert!(m.vm.store.set(inside, Actor::PrePivot, vector(192.0, 0.0, 0.0)));
    assert!(m.vm.store.set(inside, Actor::Location, Value::Vector(target + Vector::new(64.0, 4.0, 4.0))));
    m.vm.cache_world_shapes(p2_collision::StaticWorld::default());
    let [(a, _), (b, c)] = [outside, inside].map(|actor| m.vm.placed_bounds(actor).unwrap());
    assert!(a[2] > 100.0 && b[2] < 0.0 && c[2] > 0.0);
    assert_eq!(m.invoke(door, SHIFT, Value::Vector(target)), Some(Bool(true)));
    assert_eq!([outside, inside].map(|id| m.vm.shapes_overlap(door, id)), [false, true]);
    assert_eq!([outside, inside].map(|id| m.vm.store.get(id, TOUCHED) == Some(Object(Some(door)))), [false, true]);
    assert_eq!(m.vm.store.object_list(door, Actor::Touching), [inside]);
    assert_eq!(m.vm.store.object_list(inside, Actor::Touching), [door]);
    assert!(m.vm.store.object_list(outside, Actor::Touching).is_empty());
}

#[test]
fn mesh_flags_second_child_veto_restores_base_but_only_undoes_prior_translation() {
    let delta = X * 4096.0;
    for (name, value, attempted, axis) in [(SHIFT, Value::Vector(delta), delta, X), (TURN, rot(0, QUARTER, 0), Vector::ZERO, Y)] {
        let mut m = Motion::new("panel-veto");
        let base = m.wall;
        assert!(m.vm.store.set(base, Actor::bWorldGeometry, Bool(false)));
        assert!(m.vm.store.set(base, Actor::bBlockActors, Bool(true)));
        let [first, second] = [-4.0, 4.0].map(|y| {
            let child = m.vm.new_object(m.class, None);
            assert!(m.vm.store.set(child, Actor::Location, vector(-64.0, y, 0.0)));
            for flag in [Actor::bMovable, Actor::bBlockActors, Actor::bCollideActors, Actor::bBlockZeroExtentTraces] {
                assert!(m.vm.store.set(child, flag, Bool(true)));
            }
            for field in [Actor::CollisionRadius, Actor::CollisionHeight] {
                assert!(m.vm.store.set(child, field, Float(1.0)));
            }
            m.vm.set_base(child, Some(base), Vector::new(0.0, 0.0, 1.0)).unwrap();
            child
        });
        assert!(m.vm.store.set(base, VETO, Object(Some(second))));
        assert_eq!(m.vm.store.object_list(base, Actor::Attached), [first, second]);
        m.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        let hits = |vm: &mut Vm<Arc<Loader>>, center: Vector, axis: Vector| {
            [(2048.0, Vector::ZERO), (64.0, EXT)].map(|(distance, extent)| {
                let at = center - axis * distance;
                vm.line_check(at + UP, at - UP, extent, None, crate::world::trace::OTHERS).first().and_then(|hit| hit.0)
            })
        };
        assert_eq!(hits(&mut m.vm, Vector::ZERO, X), [Some(base); 2]);
        let bounds = m.vm.placed_bounds(base).unwrap();
        let child_hit = |vm: &mut Vm<Arc<Loader>>, at: Vector| {
            vm.line_check(at + UP, at - UP, Vector::ZERO, Some(base), crate::world::trace::OTHERS).first().and_then(|hit| hit.0)
        };
        let old = [first, second].map(|child| {
            let (at, extent) = m.vm.encroach_box(child);
            assert_eq!(extent, EXT);
            assert_eq!(child_hit(&mut m.vm, at), Some(child));
            at
        });
        assert_eq!(m.invoke(base, name, value), Some(Bool(false)));
        assert_eq!([PREVIOUS, LAST].map(|field| m.vm.store.get(base, field)), [first, second].map(|id| Some(Object(Some(id)))), "{name}");
        assert_eq!(m.vm.store.vector(base, Actor::Location), Vector::ZERO);
        assert_eq!(m.vm.store.rotator_of(base, Actor::Rotation), Rotator::ZERO);
        assert_eq!(hits(&mut m.vm, Vector::ZERO, X), [Some(base); 2]);
        assert_eq!(hits(&mut m.vm, attempted, axis), [None; 2]);
        assert_eq!(m.vm.placed_bounds(base), Some(bounds));
        let side = if name == SHIFT { Y } else { -X };
        for (child, start, target) in [(first, old[0], -axis * 64.0 - side * 4.0), (second, old[1], attempted - axis * 64.0 + side * 4.0)] {
            let (at, extent) = m.vm.encroach_box(child);
            assert!((at - target).size() < 0.001);
            assert_eq!(extent, EXT);
            assert_eq!(child_hit(&mut m.vm, target), Some(child));
            if start != target {
                assert_eq!(child_hit(&mut m.vm, start), None);
            }
            assert_eq!(m.vm.store.rotator_of(child, Actor::Rotation).yaw, if name == SHIFT { 0 } else { QUARTER });
        }
    }
}

#[test]
fn mesh_motion_turn_warp_and_move_respect_mobility_and_refresh_both_shapes() {
    for (mode, fixed, movable) in [(Off, false, true), (On, false, true), (On, true, true), (Off, false, false)] {
        let mut m = Motion::new("mesh-world-motion");
        m.vm.profile_functions(mode);
        assert!(m.vm.store.set(m.wall, Actor::bStatic, Bool(fixed)));
        assert!(m.vm.store.set(m.wall, Actor::bMovable, Bool(movable)));
        assert!(m.vm.store.set(m.wall, Actor::bBlockActors, Bool(true)));
        m.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        let allowed = movable && !fixed;
        let mut at = Vector::ZERO;
        let mut axis = X;
        m.check(at, axis);
        let target = Vector::new(4096.0, -256.0, 96.0);
        let delta = Vector::new(-512.0, 2048.0, -32.0);
        for (name, value, position, direction) in [
            (TURN, rot(0, QUARTER, 0), Vector::ZERO, Y),
            (TURN, rot(0, QUARTER, 0), Vector::ZERO, Y),
            (SHIFT, Value::Vector(delta), delta, Y),
            (WARP, Value::Vector(target), target, Y),
            (TURN, rot(0, 0, 0), target, X),
        ] {
            assert_eq!(m.invoke(m.wall, name, value), Some(Bool(allowed)), "{name}");
            let old = (at, axis);
            if allowed {
                (at, axis) = (position, direction);
            }
            m.check(at, axis);
            if old != (at, axis) {
                m.clear(old.0, old.1);
            }
            assert_eq!(m.vm.static_line_cached(m.wall), fixed);
            assert_eq!(m.vm.store.read_or(m.wall, Actor::bJustTeleported, false), allowed && at == target);
        }
    }
}

#[test]
fn mesh_motion_relative_placement_composes_with_a_turned_base_then_detaches() {
    let mut m = Motion::new("mesh-relative-motion");
    m.vm.cache_world_shapes(p2_collision::StaticWorld::default());
    let offset = vector(512.0, 0.0, 0.0);
    assert_eq!(m.invoke(m.wall, OFFSET, offset.clone()), Some(Bool(false)));
    m.check(Vector::ZERO, X);
    let base = m.attach();
    assert_eq!(m.invoke(base, TURN, rot(0, QUARTER, 0)), Some(Bool(true)));
    m.check(Vector::ZERO, Y);
    assert_eq!(m.invoke(m.wall, OFFSET, offset), Some(Bool(true)));
    let at = Y * 512.0;
    m.check(at, Y);
    m.clear(Vector::ZERO, Y);
    assert_eq!(m.vm.store.vector(m.wall, Actor::RelativeLocation), m.vm.store.vector(m.wall, Actor::Location));
    assert_eq!(m.invoke(m.wall, AIM, rot(0, QUARTER, 0)), Some(Bool(true)));
    m.check(at, -X);
    m.clear(at, Y);
    assert_eq!(m.vm.store.rotator_of(m.wall, Actor::RelativeRotation).yaw & 65535, QUARTER);
    assert_eq!(m.invoke(m.wall, WARP, Value::Vector(Vector::ZERO)), Some(Bool(true)));
    m.check(Vector::ZERO, -X);
    assert_eq!(m.vm.store.get(m.wall, Actor::Base), Some(Object(None)));
    assert!(m.vm.store.object_list(base, Actor::Attached).is_empty());
}

#[test]
fn mesh_motion_parent_turn_changes_child_reach_even_without_translation() {
    let mut m = Motion::new("mesh-carry-turn");
    let base = m.attach();
    for actor in [base, m.wall] {
        assert!(m.vm.store.set(actor, Actor::Rotation, rot(QUARTER, 0, 0)));
    }
    m.vm.cache_world_shapes(p2_collision::StaticWorld::default());
    m.clear(Vector::ZERO, X);
    assert_eq!(m.invoke(base, TURN, rot(0, 0, 0)), Some(Bool(true)));
    assert_eq!(m.vm.store.get(m.wall, Actor::Rotation), Some(rot(0, 0, 0)));
    m.check(Vector::ZERO, X);
}

#[test]
fn mesh_motion_parent_turn_propagates_through_a_stationary_joint_and_respects_fixed_children() {
    for movable in [true, false] {
        let mut m = Motion::new("mesh-joint");
        let joint = m.attach();
        let base = m.vm.new_object(m.class, None);
        assert!(m.vm.store.set(base, Actor::bMovable, Bool(true)));
        assert!(m.vm.store.set(m.wall, Actor::bMovable, Bool(movable)));
        m.vm.set_base(joint, Some(base), Vector::new(0.0, 0.0, 1.0)).unwrap();
        m.vm.cache_world_shapes(p2_collision::StaticWorld::default());
        m.check(Vector::ZERO, X);
        assert_eq!(m.invoke(base, TURN, rot(0, QUARTER, 0)), Some(Bool(true)));
        assert_eq!(m.vm.store.get(joint, Actor::Rotation), Some(rot(0, QUARTER, 0)));
        let (current, absent) = if movable { (Y, X) } else { (X, Y) };
        m.check(Vector::ZERO, current);
        m.clear(Vector::ZERO, absent);
    }
}

#[test]
fn mesh_motion_collapsed_scale_clears_the_old_surface_and_restores_it() {
    let mut m = Motion::new("mesh-collapse");
    assert!(m.vm.store.set(m.wall, Actor::bStatic, Bool(true)));
    m.vm.cache_world_shapes(p2_collision::StaticWorld::default());
    m.check(Vector::ZERO, X);
    for (setter, collapsed, restored) in [
        (SCALE, Float(0.0), Float(1.0)),
        (STRETCH, vector(0.0, 2.0, 1.0), vector(-1.0, 2.0, 1.0)),
    ] {
        assert_eq!(m.invoke(m.wall, setter, collapsed), None);
        m.clear(Vector::ZERO, X);
        let (min, max) = m.vm.placed_bounds(m.wall).unwrap();
        assert_eq!((min.x, max.x), (0.0, 0.0));
        assert_eq!(m.invoke(m.wall, setter, restored), None);
        m.check(Vector::ZERO, X);
    }
}
