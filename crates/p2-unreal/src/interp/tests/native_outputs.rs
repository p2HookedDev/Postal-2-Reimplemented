use super::*;
use crate::classes::{Actor, Canvas, Controller, KarmaParams, KarmaParamsRBFull, LevelInfo, Player, WarpZoneInfo};
use crate::FunctionProfiling::{Off, On};
use PropertyType as Ty;
use Argument::{Input, Output};

mod cache;

const GET_CACHE_ENTRY: &str = "GetCacheEntry";
const PACKAGE: &str = "Fixture";
const CLASS: &str = "Thing";
const FLUID: &str = "Fluid";
const ACTOR: &str = "Actor";
const ROTATION: &str = "Rotation";
const LOCATION: &str = "Location";
const PLAYER_CONTROLLER: &str = "PlayerController";
const CAMERA: &str = "GetCameraLocation";
const VIEWPORT: &str = "Viewport";
const CANVAS: &str = "Canvas";
const FIRST: &str = "First";
const SECOND: &str = "Second";
const EXTRA: &str = "Extra";
const SEPARATE: &str = "Separate";
const SHARED: &str = "Shared";
const OUT: u32 = CPF_PARM | CPF_OUT_PARM;

enum Argument {
    Input(Ty),
    Output(&'static str, Ty),
}

fn spatial_types(p: &mut PackageBuilder) -> (Ty, Ty) {
    let v = p.struct_type("Vector");
    for name in ["X", "Y", "Z"] {
        p.property(v, name, Ty::Float, 0);
    }
    let r = p.struct_type("Rotator");
    for name in ["Pitch", "Yaw", "Roll"] {
        p.property(r, name, Ty::Int, 0);
    }
    (Ty::Struct(v), Ty::Struct(r))
}

fn probes(p: &mut PackageBuilder, owner: i32, name: &str, index: u16, args: &[Argument], result: Option<Ty>) {
    let class = p.class(CLASS, Some(owner));
    let native = p.native_function(owner, name, index);
    let mut fields = Vec::new();
    for (i, arg) in args.iter().enumerate() {
        let (ty, flags) = match *arg {
            Input(ty) => (ty, CPF_PARM),
            Output(field, ty) => {
                fields.push((field, p.property(class, field, ty, 0)));
                (ty, OUT)
            }
        };
        p.property(native, &format!("Arg{i}"), ty, flags);
    }
    if let Some(ty) = result {
        p.property(native, "ReturnValue", ty, CPF_PARM | CPF_RETURN_PARM);
    }
    let entries = if fields.iter().any(|(name, _)| *name == SECOND) { &[SEPARATE, SHARED][..] } else { &[SEPARATE][..] };
    for &entry in entries {
        let f = p.function(class, entry, 0);
        let mut code = Script::new();
        if result.is_some() {
            code = code.token(Token::Return);
        }
        code = if index == 0 {
            code.token(Token::FinalFunction).object(native)
        } else {
            code.native(index)
        };
        for (i, arg) in args.iter().enumerate() {
            code = match *arg {
                Input(ty) => code.token(Token::LocalVariable).object(p.property(f, &format!("In{i}"), ty, CPF_PARM)),
                Output(field, _) => {
                    let target = if entry == SHARED && field == SECOND { FIRST } else { field };
                    let (_, slot) = fields.iter().find(|(name, _)| *name == target).unwrap();
                    code.token(Token::InstanceVariable).object(*slot)
                }
            };
        }
        code = code.token(Token::EndFunctionParms);
        if result.is_none() {
            code = code.token(Token::Return).token(Token::Nothing);
        }
        p.script(f, code);
    }
}

fn invoke(vm: &mut Vm<Arc<Loader>>, this: ObjectId, entry: &str, args: impl IntoIterator<Item = Value>) -> Option<Value> {
    let class = vm.store.object(this).class.unwrap();
    let f = vm.find_function(class, entry).unwrap().unwrap();
    let result = vm.call(&f, Some(this), class, args).unwrap();
    assert!(vm.diagnostics.missing_natives.is_empty());
    result
}

fn pair(vm: &Vm<Arc<Loader>>, this: ObjectId) -> [Value; 2] {
    [FIRST, SECOND].map(|field| vm.store.get(this, field).unwrap())
}

#[test]
fn animation_clears_missing_channels_and_writes_rate_last() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    p.property(actor, "Mesh", Ty::Object, 0);
    probes(&mut p, actor, "GetAnimParams", 0, &[Input(Ty::Int), Output(EXTRA, Ty::Name), Output(FIRST, Ty::Float), Output(SECOND, Ty::Float)], None);
    let (mut vm, _, this) = fixture(p, "out-animation");
    let mesh = vm.stub("Meshes.Doll", p2_assets::SKELETAL_MESH_CLASS);
    vm.store.set(this, Actor::Mesh, Object(Some(mesh)));
    let idle = vm.intern("Idle");
    let state = vm.valid_channel(this, 0).unwrap();
    state.sequence = idle;
    state.frame = 0.25;
    state.rate = 3.0;
    state.orig_rate = 2.0;
    for mode in [Off, On] {
        vm.profile_functions(mode);
        invoke(&mut vm, this, SEPARATE, [Int(0)]);
        assert_eq!(pair(&vm, this), [Float(0.25), Float(1.5)]);
        assert_eq!(vm.store.get(this, EXTRA), Some(Name(idle)));
        invoke(&mut vm, this, SHARED, [Int(0)]);
        assert_eq!(vm.store.get(this, FIRST), Some(Float(1.5)));
        invoke(&mut vm, this, SEPARATE, [Int(4)]);
        assert_eq!(pair(&vm, this), [Float(0.0), Float(0.0)]);
        assert_eq!(vm.store.get(this, EXTRA), Some(Name(NameId::NONE)));
    }
}

#[test]
fn cache_and_registry_write_the_description_or_filename_last_and_clear_misses() {
    let skin_a = "Skin.A";
    let skin_b = "Skin.B";
    let prefix = "skin.";
    let meta = "Fixture.Actor";
    for (name, index, input, result, hits, miss) in [
        (GET_CACHE_ENTRY, 0, vec![Ty::Int], Some(Ty::Bool), vec![(vec![Int(0)], "ABC", "Town.fuk")], vec![Int(1)]),
        ("GetNextIntDesc", 0, vec![Ty::Str, Ty::Int], None, vec![(vec![text(meta), Int(0)], "Extras.Hero", "Hero")], vec![text(meta), Int(1)]),
        ("GetNextSkin", 545, vec![Ty::Str, Ty::Str, Ty::Int], None, vec![
            (vec![text(prefix), text(""), Int(1)], skin_b, "Beta"),
            (vec![text(prefix), text(skin_b), Int(1)], skin_a, "Alpha"),
            (vec![text(prefix), text(skin_b), Int(-1)], skin_a, "Alpha"),
        ], vec![text(prefix), text(skin_a), Int(-1)]),
    ] {
        let mut p = PackageBuilder::new(PACKAGE);
        let actor = p.class(ACTOR, None);
        let mut params: Vec<_> = input.into_iter().map(Input).collect();
        params.extend([Output(FIRST, Ty::Str), Output(SECOND, Ty::Str)]);
        probes(&mut p, actor, name, index, &params, result);
        let dir = p.write_to_temp(&format!("out-{name}")).unwrap();
        std::fs::write(dir.join("cache.ini"), "[Cache]\nEmpty=\nABC=Town.fuk\n").unwrap();
        std::fs::write(dir.join("Extras.int"), format!("[Public]\nObject=(Name=Extras.Hero,Class=Class,MetaClass={meta},Description=Hero)\nObject=(Name=Skin.A,Class=Texture,Description=Alpha)\nObject=(Name=Skin.B,Class=Texture,Description=Beta)\n")).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        vm.add_config("System", p2_package::Ini::parse("[Core.System]\nCachePath=.\n"));
        let class = vm.find_class(PACKAGE, CLASS).unwrap();
        let this = vm.new_object(class, None);
        for (args, first, second) in hits {
            assert_eq!(invoke(&mut vm, this, SEPARATE, args.clone()), result.map(|_| Bool(true)), "{name}");
            assert_eq!(pair(&vm, this), [text(first), text(second)], "{name}");
            assert_eq!(invoke(&mut vm, this, SHARED, args), result.map(|_| Bool(true)));
            assert_eq!(vm.store.get(this, FIRST), Some(text(second)), "{name}");
            assert_eq!(invoke(&mut vm, this, SEPARATE, miss.clone()), result.map(|_| Bool(false)));
            assert_eq!(pair(&vm, this), [text(""), text("")], "{name}");
        }
    }
}

#[test]
fn fluid_projection_keeps_the_fraction_and_a_degenerate_line_writes_nothing() {
    let mut p = PackageBuilder::new(PACKAGE);
    let fluid = p.class(FLUID, None);
    let (v, _) = spatial_types(&mut p);
    probes(&mut p, fluid, "PointToLineDist", 0, &[Input(v), Input(v), Input(v), Output(FIRST, Ty::Float), Output(SECOND, Ty::Float)], Some(Ty::Bool));
    let (mut vm, _, this) = fixture(p, "out-fluid");
    let line = || [vector(0.0, 0.0, 0.0), vector(4.0, 0.0, 0.0), vector(1.0, 3.0, 0.0)];
    assert_eq!(invoke(&mut vm, this, SEPARATE, line()), Some(Bool(true)));
    assert_eq!(pair(&vm, this), [Float(3.0), Float(0.25)]);
    assert_eq!(invoke(&mut vm, this, SEPARATE, [(); 3].map(|()| Value::Vector(Vector::ZERO))), Some(Bool(false)));
    assert_eq!(pair(&vm, this), [Float(3.0), Float(0.25)]);
    for (x, fraction) in [(-2.0, -0.5), (6.0, 1.5)] {
        let [start, end, _] = line();
        let beyond = [start, end, vector(x, 3.0, -4.0)];
        assert_eq!(invoke(&mut vm, this, SEPARATE, beyond), Some(Bool(true)));
        assert_eq!(pair(&vm, this), [Float(5.0), Float(fraction)]);
    }
    assert_eq!(invoke(&mut vm, this, SHARED, line()), Some(Bool(true)));
    assert_eq!(vm.store.get(this, FIRST), Some(Float(0.25)));
}

#[test]
fn fluid_fuzz_uses_strict_per_axis_limits_even_for_diagonals() {
    let mut p = PackageBuilder::new(PACKAGE);
    let fluid = p.class(FLUID, None);
    let (v, _) = spatial_types(&mut p);
    probes(&mut p, fluid, "VectorsInFuzz", 0, &[Input(v), Input(v), Input(Ty::Float)], Some(Ty::Bool));
    let (mut vm, _, this) = fixture(p, "fluid-fuzz");
    let centre = vector(3.0, -2.0, 4.0);
    for (point, fuzz, expected) in [
        (vector(3.75, -2.75, 4.75), 1.0, true),
        (vector(4.0, -2.0, 4.0), 1.0, false),
        (vector(3.0, -3.0, 4.0), 1.0, false),
        (vector(3.0, -2.0, 5.0), 1.0, false),
        (centre.clone(), 0.0, false),
        (centre.clone(), -1.0, false),
    ] {
        assert_eq!(invoke(&mut vm, this, SEPARATE, [point, centre.clone(), Float(fuzz)]), Some(Bool(expected)));
    }
}

#[test]
fn fluid_pling_preserves_order_and_defaults_the_omitted_radius_to_zero() {
    use crate::FluidPling;
    let mut p = PackageBuilder::new(PACKAGE);
    let surface = p.class("FluidSurfaceInfo", None);
    let class = p.class(CLASS, Some(surface));
    let (v, _) = spatial_types(&mut p);
    let pling = p.native_function(surface, "Pling", 0);
    p.property(pling, "Position", v, CPF_PARM);
    p.property(pling, "Strength", Ty::Float, CPF_PARM);
    p.property(pling, "Radius", Ty::Float, CPF_PARM | CPF_OPTIONAL_PARM);
    let entry = "Ripple";
    let ripple = p.function(class, entry, 0);
    let position = p.property(ripple, "At", v, CPF_PARM);
    let mut code = Script::new();
    for (strength, radius) in [(2.0_f32, Some(4.5_f32)), (-0.5, None)] {
        code = code.token(Token::FinalFunction).object(pling).token(Token::LocalVariable).object(position)
            .token(Token::FloatConst).int(strength.to_bits() as i32);
        if let Some(value) = radius {
            code = code.token(Token::FloatConst).int(value.to_bits() as i32);
        }
        code = code.token(Token::EndFunctionParms);
    }
    p.script(ripple, code.token(Token::Return).token(Token::Nothing));
    let (mut vm, _, surface) = fixture(p, "fluid-pling");
    let position = Vector::new(1.0, -2.0, 3.0);
    assert_eq!(invoke(&mut vm, surface, entry, [Value::Vector(position)]), None);
    assert_eq!(vm.actor_fx.plings, [
        FluidPling { surface, position, strength: 2.0, radius: 4.5 },
        FluidPling { surface, position, strength: -0.5, radius: 0.0 },
    ]);
}

#[test]
fn damping_and_inertia_have_opposite_store_order_and_require_params() {
    let full = "KarmaParamsRBFull";
    for (name, first, second) in [
        ("KGetDampingProps", Float(0.25), Float(0.75)),
        ("KGetInertiaTensor", vector(4.0, 5.0, 6.0), vector(1.0, 2.0, 3.0)),
    ] {
        let mut p = PackageBuilder::new(PACKAGE);
        let actor = p.class(ACTOR, None);
        p.property(actor, "KParams", Ty::Object, 0);
        let base = p.class("KarmaParams", None);
        for field in ["KLinearDamping", "KAngularDamping"] {
            p.property(base, field, Ty::Float, 0);
        }
        let params = p.class(full, Some(base));
        let tensor = p.property(params, "KInertiaTensor", Ty::Float, 0);
        p.array_dim(tensor, 6);
        let inertia = matches!(first, Value::Vector(_));
        let ty = if inertia { spatial_types(&mut p).0 } else { Ty::Float };
        probes(&mut p, actor, name, 0, &[Output(FIRST, ty), Output(SECOND, ty)], None);
        let (mut vm, _, this) = fixture(p, &format!("out-{name}"));
        let class = vm.find_class(PACKAGE, full).unwrap();
        let k = vm.new_object(class, None);
        vm.store.set(k, KarmaParams::KLinearDamping, Float(0.25));
        vm.store.set(k, KarmaParams::KAngularDamping, Float(0.75));
        for i in 0..6 {
            assert!(vm.store.set_element(k, KarmaParamsRBFull::KInertiaTensor, i, Float((i + 1) as f32)));
        }
        vm.store.set(this, Actor::KParams, Object(Some(k)));
        invoke(&mut vm, this, SEPARATE, []);
        assert_eq!(pair(&vm, this), [first.clone(), second.clone()]);
        vm.store.set(this, Actor::KParams, Object(None));
        invoke(&mut vm, this, SEPARATE, []);
        assert_eq!(pair(&vm, this), [first.clone(), second.clone()]);
        vm.store.set(this, Actor::KParams, Object(Some(k)));
        vm.store.set(this, FIRST, if inertia { second.clone() } else { first.clone() });
        invoke(&mut vm, this, SHARED, []);
        assert_eq!(vm.store.get(this, FIRST), Some(if inertia { first } else { second }), "{name}");
    }
}

#[test]
fn canvas_measurement_keeps_height_and_missing_font_preserves_text_size() {
    let caption = "abc";
    for (name, index) in [("StrLen", 464), ("TextSize", 470)] {
        let mut p = PackageBuilder::new(PACKAGE);
        let canvas = p.class(CANVAS, None);
        p.property(canvas, "Font", Ty::Object, 0);
        for field in ["ClipX", "ClipY", "FontScaleX", "FontScaleY", "CurX", "CurY"] {
            p.property(canvas, field, Ty::Float, 0);
        }
        probes(&mut p, canvas, name, index, &[Input(Ty::Str), Output(FIRST, Ty::Float), Output(SECOND, Ty::Float)], None);
        let (mut vm, _, this) = fixture(p, &format!("out-{name}"));
        let font = vm.stub("Fixture.Face", "Font");
        vm.store.set(this, Canvas::Font, Object(Some(font)));
        for field in [Canvas::ClipX, Canvas::ClipY] {
            vm.store.set(this, field, Float(500.0));
        }
        for field in [Canvas::FontScaleX, Canvas::FontScaleY] {
            vm.store.set(this, field, Float(1.0));
        }
        vm.store.set(this, Canvas::CurX, Float(-2.75));
        vm.store.set(this, Canvas::CurY, Float(4.5));
        invoke(&mut vm, this, SEPARATE, [text(caption)]);
        assert_eq!(pair(&vm, this), [Float(24.0), Float(16.0)], "{name}");
        if index == 464 {
            assert_eq!(vm.store.get(this, Canvas::CurX), Some(Float(-2.0)));
            assert_eq!(vm.store.get(this, Canvas::CurY), Some(Float(4.0)));
        } else {
            vm.store.set(this, Canvas::Font, Object(None));
            invoke(&mut vm, this, SEPARATE, [text("")]);
            assert_eq!(pair(&vm, this), [Float(24.0), Float(16.0)]);
            assert!(vm.diagnostics.log.iter().any(|s| s.contains("TextSize: No font")));
            vm.store.set(this, Canvas::Font, Object(Some(font)));
        }
        invoke(&mut vm, this, SHARED, [text(caption)]);
        assert_eq!(vm.store.get(this, FIRST), Some(Float(16.0)), "{name}");
    }
}

fn canvas_type(p: &mut PackageBuilder) -> i32 {
    let canvas = p.class(CANVAS, None);
    p.property(canvas, VIEWPORT, Ty::Object, 0);
    let view = p.class(VIEWPORT, None);
    p.property(view, ACTOR, Ty::Object, 0);
    canvas
}

fn view_event(p: &mut PackageBuilder, pc: i32, v: Ty, r: Ty) -> (i32, i32) {
    let event = p.function(pc, "PlayerCalcView", p2_script::flags::FUNC_EVENT);
    p.property(event, "ViewActor", Ty::Object, OUT);
    p.property(event, "ViewLocation", v, OUT);
    (event, p.property(event, "ViewRotation", r, OUT))
}

#[test]
fn camera_uses_the_canvas_viewport_and_seeds_the_view_event() {
    let mut p = PackageBuilder::new(PACKAGE);
    let (v, r) = spatial_types(&mut p);
    let canvas = canvas_type(&mut p);
    let pc = p.class(PLAYER_CONTROLLER, None);
    p.property(pc, LOCATION, v, 0);
    p.property(pc, ROTATION, r, 0);
    let desired = "Desired";
    let desired_rotation = p.property(pc, desired, r, 0);
    let (event, rotation) = view_event(&mut p, pc, v, r);
    p.script(event, Script::new().token(Token::Let).token(Token::LocalVariable).object(rotation)
        .token(Token::InstanceVariable).object(desired_rotation).token(Token::Return).token(Token::Nothing));
    probes(&mut p, canvas, CAMERA, 0, &[Output(FIRST, v), Output(EXTRA, r)], None);
    let (mut vm, _, this) = fixture(p, "out-camera");
    let [view, pc] = [VIEWPORT, PLAYER_CONTROLLER].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    vm.store.set(this, Canvas::Viewport, Object(Some(view)));
    vm.store.set(view, Player::Actor, Object(Some(pc)));
    vm.store.set(pc, Actor::Location, vector(1.0, 2.0, 3.0));
    vm.store.set(pc, Actor::Rotation, rot(1, 2, 3));
    vm.store.set(pc, desired, rot(7, 8, 9));
    invoke(&mut vm, this, SEPARATE, []);
    assert_eq!(vm.store.get(this, FIRST), Some(vector(1.0, 2.0, 3.0)));
    assert_eq!(vm.store.get(this, EXTRA), Some(rot(7, 8, 9)));
    vm.store.set(this, Canvas::Viewport, Object(None));
    invoke(&mut vm, this, SEPARATE, []);
    assert_eq!(vm.store.get(this, FIRST), Some(Value::Vector(Vector::ZERO)));
    assert_eq!(vm.store.get(this, EXTRA), Some(Value::Rotator(Rotator::ZERO)));
}

#[test]
fn camera_clears_and_seeds_destinations_before_the_view_callback() {
    let mut p = PackageBuilder::new(PACKAGE);
    let (v, r) = spatial_types(&mut p);
    let canvas = canvas_type(&mut p);
    let native = p.native_function(canvas, CAMERA, 0);
    p.property(native, "CameraLocation", v, OUT);
    p.property(native, "CameraRotation", r, OUT);
    let player = p.class(PLAYER_CONTROLLER, None);
    let pc = p.class(CLASS, Some(player));
    let location = p.property(pc, LOCATION, v, 0);
    let rotation = p.property(pc, ROTATION, r, 0);
    let output = p.property(pc, FIRST, v, 0);
    let angle = p.property(pc, EXTRA, r, 0);
    let seen = p.property(pc, "Seen", v, 0);
    let seen_angle = p.property(pc, "SeenAngle", r, 0);
    let (event, _) = view_event(&mut p, pc, v, r);
    let mut code = Script::new();
    for (to, from) in [(seen, output), (seen_angle, angle)] {
        code = code.token(Token::Let).token(Token::InstanceVariable).object(to)
            .token(Token::InstanceVariable).object(from);
    }
    p.script(event, code.token(Token::Return).token(Token::Nothing));
    for (entry, point, turn) in [(SEPARATE, output, angle), (SHARED, location, rotation)] {
        let f = p.function(pc, entry, 0);
        let target = p.property(f, CANVAS, Ty::Object, CPF_PARM);
        p.script(f, Script::new().token(Token::Context).token(Token::LocalVariable).object(target)
            .word(16).byte(0).token(Token::FinalFunction).object(native)
            .token(Token::InstanceVariable).object(point).token(Token::InstanceVariable).object(turn)
            .token(Token::EndFunctionParms).token(Token::Return).token(Token::Nothing));
    }
    let (mut vm, _, pc) = fixture(p, "camera-live");
    let [canvas, view] = [CANVAS, VIEWPORT].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    let pos = vector(1.0, 2.0, 3.0);
    let dir = rot(4, 5, 6);
    vm.store.set(canvas, Canvas::Viewport, Object(Some(view)));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        vm.store.set(view, Player::Actor, Object(Some(pc)));
        vm.store.set(pc, Actor::Location, pos.clone());
        vm.store.set(pc, Actor::Rotation, dir.clone());
        invoke(&mut vm, pc, SEPARATE, [Object(Some(canvas))]);
        assert_eq!(vm.store.get(pc, "Seen"), Some(pos.clone()));
        assert_eq!(vm.store.get(pc, "SeenAngle"), Some(dir.clone()));
        invoke(&mut vm, pc, SHARED, [Object(Some(canvas))]);
        assert_eq!(vm.store.get(pc, Actor::Location), Some(Value::Vector(Vector::ZERO)));
        assert_eq!(vm.store.get(pc, Actor::Rotation), Some(Value::Rotator(Rotator::ZERO)));
        vm.store.set(view, Player::Actor, Object(None));
        invoke(&mut vm, pc, SEPARATE, [Object(Some(canvas))]);
        assert_eq!(vm.store.get(pc, FIRST), Some(Value::Vector(Vector::ZERO)));
        assert_eq!(vm.store.get(pc, EXTRA), Some(Value::Rotator(Rotator::ZERO)));
    }
}

#[test]
fn warp_velocity_reads_the_transformed_point_only_when_it_shares_storage() {
    for (name, index, point, velocity, shared) in [
        ("Warp", 314, [6.0, 3.0], [-4.0, 3.0], [-3.0, 6.0]),
        ("UnWarp", 315, [4.0, 7.0], [4.0, -3.0], [7.0, -4.0]),
    ] {
        let mut p = PackageBuilder::new(PACKAGE);
        let (v, r) = spatial_types(&mut p);
        let coords = p.struct_type("Coords");
        for field in ["Origin", "XAxis", "YAxis", "ZAxis"] {
            p.property(coords, field, v, 0);
        }
        let zone = p.class("WarpZoneInfo", None);
        p.property(zone, "WarpCoords", Ty::Struct(coords), 0);
        probes(&mut p, zone, name, index, &[Output(FIRST, v), Output(SECOND, v), Output(EXTRA, r)], None);
        let (mut vm, _, this) = fixture(p, &format!("out-{name}"));
        let xy = |[x, y]: [f32; 2]| vector(x, y, 0.0);
        let axes = vec![xy([10.0, 0.0]), xy([0.0, 1.0]), xy([-1.0, 0.0]), vector(0.0, 0.0, 1.0)];
        assert!(vm.store.set(this, WarpZoneInfo::WarpCoords, Value::Struct(axes)));
        for mode in [Off, On] {
            vm.profile_functions(mode);
            for (entry, expected) in [(SEPARATE, [point, velocity]), (SHARED, [shared, [3.0, 4.0]])] {
                for field in [FIRST, SECOND] {
                    vm.store.set(this, field, xy([3.0, 4.0]));
                }
                invoke(&mut vm, this, entry, []);
                assert_eq!(pair(&vm, this), expected.map(xy), "{name} {entry}");
            }
        }
    }
}

#[test]
fn target_selection_compares_against_the_previous_distance_when_outputs_alias() {
    let pawn = "Pawn";
    let level = "LevelInfo";
    let health = "Health";
    for (name, index) in [("PickTarget", 531), ("PickAnyTarget", 534)] {
        let mut p = PackageBuilder::new(PACKAGE);
        let (v, _) = spatial_types(&mut p);
        let actor = p.class(ACTOR, None);
        p.property(actor, LOCATION, v, 0);
        p.property(actor, "bProjTarget", Ty::Bool, 0);
        let body = p.class(pawn, Some(actor));
        p.property(body, health, Ty::Int, 0);
        let info = p.class(level, Some(actor));
        p.property(info, "ControllerList", Ty::Object, 0);
        let controller = p.class("Controller", Some(actor));
        p.property(controller, pawn, Ty::Object, 0);
        p.property(controller, "nextController", Ty::Object, 0);
        let fov = p.property(controller, "FovAngle", Ty::Float, 0);
        let player = p.class(PLAYER_CONTROLLER, Some(controller));
        p.property(player, "DefaultFOV", Ty::Float, 0);
        let zoom = "PickIntoFov";
        if index == 531 {
            let f = p.function(player, zoom, 0);
            let aim = p.property(f, "Aim", Ty::Float, CPF_PARM);
            p.script(f, Script::new().token(Token::Return).byte(0x62).byte(19)
                .token(Token::LocalVariable).object(aim).token(Token::InstanceVariable).object(fov)
                .token(Token::VectorConst).int(1.0_f32.to_bits() as i32).int(0).int(0)
                .token(Token::VectorConst).int(0).int(0).int(0).token(Token::EndFunctionParms));
        }
        probes(&mut p, player, name, index, &[Output(FIRST, Ty::Float), Output(SECOND, Ty::Float), Input(v), Input(v)], Some(Ty::Object));
        let (mut vm, class, this) = fixture(p, &format!("out-{name}"));
        let level_class = vm.find_class(PACKAGE, level).unwrap();
        let info = vm.new_object(level_class, None);
        vm.level = Some(info);
        let body = vm.find_class(PACKAGE, pawn).unwrap();
        let mine = vm.new_object(body, None);
        vm.store.set(this, Controller::Pawn, Object(Some(mine)));
        let target = if index == 531 { body } else { vm.find_class(PACKAGE, ACTOR).unwrap() };
        let [a, b] = [vector(4.0, 3.0, 0.0), vector(10.0, 0.0, 0.0)].map(|position| {
            let actor = vm.new_object(target, None);
            vm.store.set(actor, Actor::Location, position);
            vm.store.set(actor, Actor::bProjTarget, Bool(true));
            if target == body {
                vm.store.set(actor, health, Int(100));
            }
            actor
        });
        let [c, d] = [a, b].map(|actor| {
            let controller = vm.new_object(class, None);
            vm.store.set(controller, Controller::Pawn, Object(Some(actor)));
            controller
        });
        vm.store.set(info, LevelInfo::ControllerList, Object(Some(c)));
        vm.store.set(c, Controller::nextController, Object(Some(d)));
        let fire = || [vector(1.0, 0.0, 0.0), Value::Vector(Vector::ZERO)];
        for mode in [Off, On] {
            vm.profile_functions(mode);
            for (entry, chosen, expected) in [(SEPARATE, b, [1.0, 10.0]), (SHARED, a, [5.0, -1.0])] {
                vm.store.set(this, FIRST, Float(0.5));
                vm.store.set(this, SECOND, Float(-1.0));
                assert_eq!(invoke(&mut vm, this, entry, fire()), Some(Object(Some(chosen))), "{name} {entry}");
                assert_eq!(pair(&vm, this), expected.map(Float));
                assert_eq!(invoke(&mut vm, this, entry, fire()), Some(Object(None)));
                assert_eq!(pair(&vm, this), expected.map(Float));
            }
        }
        if target == body {
            vm.store.set(this, FIRST, Float(0.9));
            let weak = [vector(0.8, 0.0, 0.6), Value::Vector(Vector::ZERO)];
            assert_eq!(invoke(&mut vm, this, SEPARATE, weak), Some(Object(Some(b))));
            assert_eq!(pair(&vm, this), [Float(0.9), Float(10.0)]);
            vm.store.set(b, Actor::Location, vector(5000.0, 0.0, 0.0));
            for mode in [Off, On] {
                vm.profile_functions(mode);
                for (initial, expected, distance) in [(90.0, b, 5000.0), (5.0, a, 5.0)] {
                    assert!(vm.store.set(this, Controller::FovAngle, Float(initial)));
                    assert!(vm.store.set(this, crate::classes::PlayerController::DefaultFOV, Float(initial)));
                    assert_eq!(invoke(&mut vm, this, zoom, [Float(0.5)]), Some(Object(Some(expected))));
                    assert_eq!(vm.store.get(this, Controller::FovAngle), Some(Float(distance)));
                }
            }
        }
    }
}
