use super::*;
use crate::FunctionProfiling::{Off, On};
use crate::classes::{Actor, Controller, Interaction, PlayerController};

mod mesh_flags;
mod mesh_motion;

const PACKAGE: &str = "Fixture";
const CLASS: &str = "Thing";
const ACTOR: &str = "Actor";
const PLAYER: &str = "Player";
const CONTROLLER: &str = "PlayerController";
const CONSOLE: &str = "ConsoleCommand";
const BASE: &str = "ThroughActor";
const VIRTUAL: &str = "ThroughPlayer";
const PAWN: &str = "Pawn";
const DELETED: &str = "bDeleteMe";
const HIT: &str = "Hit";
const NORMAL: &str = "Normal";
const SURFACE: &str = "Surface";
const TEXTURE: &str = "Texture";
const SCRIPTED_TEXTURE: &str = "ScriptedTexture";
const INPUT: &str = "Input";
const END: &str = "EndPoint";
const RAY_END: &str = "End";
const RAY_START: &str = "Start";
const CLEAR_RAY: &str = "ClearRay";
const ALIAS: &str = "Shared";
const SEPARATE: &str = "Separate";
const VIEWPORT: &str = "Fixture.Viewport";
const RESULT: &str = "ReturnValue";
const SET_TARGET: &str = "SetViewTarget";
const KEY_STATE: &str = "ISKEYDOWN 18";
const HIT_LOCATION: &str = "HitLocation";
const HIT_NORMAL: &str = "HitNormal";
const EXTENT: &str = "Extent";
const OUTPUT: u32 = CPF_PARM | CPF_OUT_PARM;
const OPTIONAL: u32 = CPF_PARM | CPF_OPTIONAL_PARM;

#[test]
fn scripted_texture_dimensions_follow_live_bitmap_fields_without_a_mip_export() {
    use crate::classes::BitmapMaterial;
    let mut p = PackageBuilder::new(PACKAGE);
    let bitmap = p.class("BitmapMaterial", None);
    let scripted = p.class(SCRIPTED_TEXTURE, Some(bitmap));
    let class = p.class(CLASS, Some(scripted));
    p.property(class, Actor::DrawScale.declared().name, PropertyType::Float, 0);
    let fields = [BitmapMaterial::USize, BitmapMaterial::VSize];
    let queries = ["WidthOf", "HeightOf"];
    for (field, name) in fields.into_iter().zip(queries) {
        let prop = p.int_property(bitmap, field.declared().name, 0);
        let f = p.function(class, name, 0);
        p.script(f, Script::new().token(Token::Return).token(Token::InstanceVariable).object(prop));
    }
    let (mut vm, class, this) = fixture(p, "bitmap-size");
    assert!(vm.store.set(this, Actor::DrawScale, Float(1.0)));
    let missing = vm.stub("Missing.Panel", TEXTURE);
    assert_eq!(vm.texture_size(missing), [0, 0]);
    for size in [[0, 0], [512, 64], [32, 128], [0, 0]] {
        for ((field, name), dim) in fields.into_iter().zip(queries).zip(size) {
            assert!(vm.store.set(this, field, Int(dim)));
            let f = vm.find_function(class, name).unwrap().unwrap();
            assert_eq!(vm.call(&f, Some(this), class, []).unwrap(), Some(Int(dim)));
        }
        assert_eq!(vm.texture_size(this), size);
        let projected = vm.projector_frustum(this, this);
        if size == [0, 0] {
            assert!(projected.is_none());
        } else {
            let radius = (size[0] as f32).hypot(size[1] as f32) * 0.5;
            assert!((projected.unwrap().vertices[0].size() - radius).abs() < 0.001);
        }
    }
}

const FORMAT: &str = "Format";
const DXT1: u8 = 3;
const UNKNOWN_FORMAT: u8 = 12;

fn texture_class(p: &mut PackageBuilder) -> i32 {
    let class = p.class(TEXTURE, None);
    p.property(class, FORMAT, PropertyType::Byte, 0);
    class
}

fn textured(p: &mut PackageBuilder, class: i32, name: &str, format: u8, mips: &[([u32; 2], Vec<u8>)]) -> usize {
    let texture = p.texture(class, name, mips.to_vec());
    p.default_value(texture, FORMAT, p2_test_package::DefaultValue::Byte(format));
    texture as usize - 1
}

#[test]
fn a_texture_size_agrees_with_the_whole_texture_and_copies_no_mip() {
    use p2_assets::{read_texture, read_texture_size};
    use p2_script::{Objects, Source};
    const TOP: usize = 128 * 128 / 2;
    let mips = [([128, 128], vec![12; TOP]), ([64, 64], vec![20; TOP / 4]), ([32, 32], Vec::new())];
    let payload: usize = mips.iter().map(|(_, data)| data.len()).sum();
    let loader = Loader::default();
    let read = |format, mips: &[_], lower_patch: Option<(usize, i32)>| {
        let mut p = PackageBuilder::new(PACKAGE);
        let class = texture_class(&mut p);
        let export = textured(&mut p, class, "Wall", format, mips);
        let mut data = p.bytes();
        if let Some((at, value)) = lower_patch {
            let top = data.windows(TOP).position(|bytes| bytes.iter().all(|&byte| byte == 12)).unwrap();
            let at = top + TOP + 10 + at;
            data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        let package = p2_package::Package::parse(&data).unwrap();
        let source = Source { package: &package, data: &data };
        let (mut whole, mut size) = (None, None);
        let whole_bytes = allocation_counter::measure(|| whole = Some(read_texture(&mut Objects::new(&loader), source, export))).bytes_total;
        let size_bytes = allocation_counter::measure(|| size = Some(read_texture_size(&mut Objects::new(&loader), source, export))).bytes_total;
        let whole = whole.unwrap().map(|texture| texture.mips.first().map(|mip| [mip.width, mip.height])).map_err(|error| error.to_string());
        let size = size.unwrap().map_err(|error| error.to_string());
        assert_eq!(size, whole);
        (size, whole_bytes, size_bytes)
    };
    let (size, whole_bytes, size_bytes) = read(DXT1, &mips, None);
    assert_eq!(size, Ok(Some([128, 128])));
    assert!(size_bytes + payload as u64 <= whole_bytes, "{size_bytes} bytes for the size, {whole_bytes} for the texture");
    assert_eq!(read(DXT1, &[], None).0, Ok(None));
    assert_eq!(read(DXT1, &mips[2..], None).0, Ok(Some([32, 32])));
    let lower_width = 4 + 2 + TOP / 4;
    for (format, patch, fault) in [
        (UNKNOWN_FORMAT, None, "unknown texture format 12"),
        (DXT1, Some((0, 0)), "invalid lazy array skip offset"),
        (DXT1, Some((0, i32::MAX)), "unexpected end of data"),
        (DXT1, Some((lower_width, -1)), "invalid mip size"),
    ] {
        let error = read(format, &mips, patch).0.unwrap_err();
        assert!(error.starts_with(fault), "{error}");
    }
}

#[test]
fn texture_sizes_come_from_loaded_and_side_packages_once() {
    let mut p = PackageBuilder::new(PACKAGE);
    let class = texture_class(&mut p);
    textured(&mut p, class, "Own", DXT1, &[([64, 32], vec![0; 8]), ([32, 16], vec![0; 8])]);
    let mut side = PackageBuilder::new("Walls");
    let class = texture_class(&mut side);
    textured(&mut side, class, "Brick", DXT1, &[([16, 8], vec![0; 8])]);
    textured(&mut side, class, "Bare", DXT1, &[]);
    textured(&mut side, class, "Odd", UNKNOWN_FORMAT, &[([16, 8], vec![0; 8])]);
    let dir = p.write_to_temp("texture-sizes").unwrap();
    std::fs::write(dir.join("Walls.utx"), side.bytes()).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into(), "*.utx".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    for (path, size) in [("Fixture.Own", [64, 32]), ("Walls.Brick", [16, 8]), ("Walls.Bare", [0, 0]), ("Walls.Odd", [0, 0])] {
        let texture = vm.stub(path, TEXTURE);
        assert_eq!(vm.texture_size(texture), size, "{path}");
        assert_eq!(vm.media.texture_sizes.insert(texture, [3, 5]), Some(size));
        assert_eq!(vm.texture_size(texture), [3, 5]);
    }
}

#[test]
fn texture_fallback_preserves_size_outputs_and_reports_unrecognized_mod_calls() {
    let mut p = PackageBuilder::new(PACKAGE);
    let texture = p.class(SCRIPTED_TEXTURE, None);
    let class = p.class(CLASS, Some(texture));
    let width = "Width";
    let height = "Height";
    let [x, y] = [width, height].map(|name| p.property(class, name, PropertyType::Float, 0));
    let size = p.native_function(texture, "TextSize", 476);
    p.property(size, "Text", PropertyType::Str, CPF_PARM);
    for name in ["XL", "YL"] {
        p.property(size, name, PropertyType::Float, OUTPUT);
    }
    p.property(size, "Font", PropertyType::Object, CPF_PARM);
    let probe = "Measure";
    for (entry, second) in [(probe, y), (ALIAS, x)] {
        let f = p.function(class, entry, 0);
        let input = p.property(f, "Caption", PropertyType::Str, CPF_PARM);
        p.script(f, Script::new().byte(0x61).byte(220).token(Token::LocalVariable).object(input)
            .token(Token::InstanceVariable).object(x).token(Token::InstanceVariable).object(second)
            .token(Token::NoObject).token(Token::EndFunctionParms).token(Token::Return).token(Token::Nothing));
    }
    let drawing = [("DrawText", 472), ("DrawTile", 473), ("DrawColoredText", 474), ("ReplaceTexture", 475)];
    for (name, index) in drawing {
        p.native_function(texture, name, index);
    }
    let unknown = "NewDrawingOp";
    p.native_function(texture, unknown, 0);
    let (mut vm, class, this) = fixture(p, "texture-slots");
    for (name, _) in drawing {
        let f = vm.find_function(class, name).unwrap().unwrap();
        assert_eq!(f.native_id, Some(crate::native_id::Native::DrawColoredText));
        assert_eq!(vm.call(&f, Some(this), class, []).unwrap(), None);
    }
    assert!(vm.store.set(this, width, Float(31.0)));
    assert!(vm.store.set(this, height, Float(17.0)));
    for entry in [probe, ALIAS] {
        let measure = vm.find_function(class, entry).unwrap().unwrap();
        vm.call(&measure, Some(this), class, [text("abc")]).unwrap();
    }
    assert_eq!(vm.store.get(this, width), Some(Float(31.0)));
    assert_eq!(vm.store.get(this, height), Some(Float(17.0)));
    assert!(vm.diagnostics.missing_natives.is_empty());
    let f = vm.find_function(class, unknown).unwrap().unwrap();
    for _ in 0..2 {
        vm.call(&f, Some(this), class, []).unwrap();
    }
    assert_eq!(vm.diagnostics.missing_natives[unknown], 2);
    assert_eq!(vm.diagnostics.log.iter().filter(|line| line.contains(unknown)).count(), 1);
}

#[test]
fn commandlet_and_demo_events_report_missing_routes_but_a_base_constraint_can_update() {
    let mut p = PackageBuilder::new(PACKAGE);
    p.class(CLASS, None);
    let cases = [("Commandlet", "Main", Some(Int(0))), (ACTOR, "DemoPlaySound", None)];
    for (owner, name, result) in &cases {
        let class = p.class(owner, None);
        let function = p.function(class, name, FUNC_NATIVE | p2_script::flags::FUNC_EVENT);
        if result.is_some() {
            p.property(function, "Parms", PropertyType::Str, CPF_PARM);
            p.int_property(function, RESULT, CPF_PARM | CPF_RETURN_PARM);
        }
    }
    let constraint = "KConstraint";
    let update = "KUpdateConstraintParams";
    let joint = p.class(constraint, None);
    p.native_function(joint, update, 0);
    let (mut vm, _, _) = fixture(p, "native-exceptions");
    for (owner, name, result) in cases {
        let class = vm.find_class(PACKAGE, owner).unwrap();
        let this = vm.new_object(class, None);
        let f = vm.find_function(class, name).unwrap().unwrap();
        let args = result.as_ref().map(|_| text("test"));
        assert_eq!(vm.call(&f, Some(this), class, args).unwrap(), result);
        assert_eq!(vm.diagnostics.missing_natives[name], 1);
    }
    let class = vm.find_class(PACKAGE, constraint).unwrap();
    let this = vm.new_object(class, None);
    let f = vm.find_function(class, update).unwrap().unwrap();
    assert_eq!(vm.call(&f, Some(this), class, []).unwrap(), None);
    assert!(!vm.diagnostics.missing_natives.contains_key(update));
}

#[test]
fn console_route_tracks_the_declaration_and_current_player() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let base = p.native_function(actor, CONSOLE, 0);
    let pc = p.class(CONTROLLER, Some(actor));
    p.property(pc, PLAYER, PropertyType::Object, 0);
    let command = p.override_function(pc, CONSOLE, FUNC_NATIVE, base);
    for f in [base, command] {
        p.property(f, "Command", PropertyType::Str, CPF_PARM);
        p.property(f, RESULT, PropertyType::Str, CPF_PARM | CPF_RETURN_PARM);
    }
    let class = p.class(CLASS, Some(pc));
    let name = p.name(CONSOLE) as i32;
    for (entry, token, operand) in [(BASE, Token::FinalFunction, base), (VIRTUAL, Token::VirtualFunction, name)] {
        let f = p.function(class, entry, 0);
        let input = p.property(f, INPUT, PropertyType::Str, CPF_PARM);
        p.script(f, Script::new().token(Token::Return).token(token).object(operand)
            .token(Token::LocalVariable).object(input).token(Token::EndFunctionParms));
    }
    let (mut vm, class, this) = fixture(p, "console-owner");
    let player = vm.stub(VIEWPORT, PLAYER);
    let [base, virtual_call] = [BASE, VIRTUAL].map(|entry| vm.find_function(class, entry).unwrap().unwrap());
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (current, expected) in [(None, ""), (Some(player), "0"), (None, "")] {
            assert!(vm.store.set(this, PlayerController::Player, Object(current)));
            for (f, result) in [(&virtual_call, expected), (&base, "")] {
                assert_eq!(vm.call(f, Some(this), class, [text(KEY_STATE)]).unwrap(), Some(text(result)), "{}", f.object_name);
            }
        }
    }
}

#[test]
fn interaction_requires_a_viewport_and_returns_handled_even_without_text() {
    let mut p = PackageBuilder::new(PACKAGE);
    let interaction = p.class("Interaction", None);
    p.property(interaction, "Master", PropertyType::Object, 0);
    p.class(CLASS, Some(interaction));
    let master_name = "InteractionMaster";
    let master = p.class(master_name, None);
    p.array_property(master, "GlobalInteractions", PropertyType::Object, 0);
    let received = "Received";
    let output = p.property(master, received, PropertyType::Str, 0);
    let message = p.function(master, "Process_Message", p2_script::flags::FUNC_EVENT);
    let input = p.property(message, "Msg", PropertyType::Str, CPF_PARM);
    p.property(message, "MsgLife", PropertyType::Float, CPF_PARM);
    p.array_property(message, "InteractionArray", PropertyType::Object, CPF_PARM);
    p.script(message, Script::new().token(Token::Let).token(Token::InstanceVariable).object(output)
        .token(Token::LocalVariable).object(input).token(Token::Return).token(Token::Nothing));
    let (mut vm, _, this) = fixture(p, "interaction-command");
    let master_class = vm.find_class(PACKAGE, master_name).unwrap();
    let master = vm.new_object(master_class, None);
    let viewport = vm.stub(VIEWPORT, PLAYER);
    let ask = |vm: &mut Vm<Arc<Loader>>, s| vm.call_native(CONSOLE, Some(this), &mut [text(s)]).unwrap();
    let command = "CINEMATICS 1";
    assert!(vm.store.set(this, Interaction::Master, Object(Some(master))));
    vm.host.client.master = Some(master);
    assert_eq!(ask(&mut vm, command), Some(Bool(false)));
    assert_eq!(vm.cinematics(), None);
    vm.host.client.viewport = Some(viewport);
    assert_eq!(ask(&mut vm, "NoSuchCommand"), Some(Bool(false)));
    assert_eq!(vm.store.get(master, received), Some(text("")));
    assert_eq!(ask(&mut vm, KEY_STATE), Some(Bool(true)));
    assert_eq!(vm.store.get(master, received), Some(text("0")));
    assert_eq!(ask(&mut vm, command), Some(Bool(true)));
    assert_eq!(vm.cinematics(), Some(1.66));
}

#[test]
fn set_view_target_only_checks_the_pawn_when_filling_an_empty_target() {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    for flag in [DELETED, "bPendingDelete"] {
        p.property(actor, flag, PropertyType::Bool, 0);
    }
    p.class(PAWN, Some(actor));
    let controller = p.class("Controller", Some(actor));
    p.property(controller, PAWN, PropertyType::Object, 0);
    let pc = p.class(CONTROLLER, Some(controller));
    p.property(pc, "ViewTarget", PropertyType::Object, 0);
    let set = p.native_function(pc, SET_TARGET, 0);
    p.property(set, "NewViewTarget", PropertyType::Object, CPF_PARM);
    p.class(CLASS, Some(pc));
    let (mut vm, class, this) = fixture(p, "view-target");
    let pawn_class = vm.find_class(PACKAGE, PAWN).unwrap();
    let pawn = vm.new_object(pawn_class, None);
    let set = vm.find_function(class, SET_TARGET).unwrap().unwrap();
    let check = |vm: &mut Vm<Arc<Loader>>, target, expected| {
        assert_eq!(vm.call(&set, Some(this), class, [Object(target)]).unwrap(), None);
        assert_eq!(vm.store.get(this, PlayerController::ViewTarget), Some(Object(Some(expected))));
    };
    check(&mut vm, None, this);
    assert!(vm.store.set(this, Controller::Pawn, Object(Some(pawn))));
    check(&mut vm, None, pawn);
    check(&mut vm, Some(this), this);
    for flag in [Actor::bPendingDelete, Actor::bDeleteMe] {
        assert!(vm.store.set(pawn, flag, Bool(true)));
        check(&mut vm, Some(pawn), pawn);
        check(&mut vm, None, this);
        assert!(vm.store.set(pawn, flag, Bool(false)));
    }
}

pub(super) fn trace_package() -> (PackageBuilder, i32, i32, PropertyType) {
    let mut p = PackageBuilder::new(PACKAGE);
    let vec = p.struct_type("Vector");
    for axis in ["X", "Y", "Z"] {
        p.property(vec, axis, PropertyType::Float, 0);
    }
    let actor = p.class(ACTOR, None);
    p.property(actor, "Location", PropertyType::Struct(vec), 0);
    for flag in [DELETED, "bCollideActors", "bProjTarget", "bBlockZeroExtentTraces"] {
        p.property(actor, flag, PropertyType::Bool, 0);
    }
    for dim in ["CollisionRadius", "CollisionHeight"] {
        p.property(actor, dim, PropertyType::Float, 0);
    }
    let class = p.class(CLASS, Some(actor));
    (p, actor, class, PropertyType::Struct(vec))
}

pub(super) fn trace_target(vm: &mut Vm<Arc<Loader>>, class: ClassId) -> ObjectId {
    let other = vm.new_object(class, None);
    for flag in [Actor::bCollideActors, Actor::bProjTarget, Actor::bBlockZeroExtentTraces] {
        assert!(vm.store.set(other, flag, Bool(true)));
    }
    assert!(vm.store.set(other, Actor::CollisionRadius, Float(10.0)));
    assert!(vm.store.set(other, Actor::CollisionHeight, Float(10.0)));
    assert!(vm.store.set(other, Actor::Location, vector(50.0, 0.0, 0.0)));
    other
}

fn add_trace_calls(p: &mut PackageBuilder, actor: i32, class: i32, vec: PropertyType) {
    let trace = p.native_function(actor, "Trace", 277);
    for (name, flags) in [(HIT_LOCATION, OUTPUT), (HIT_NORMAL, OUTPUT), ("TraceEnd", CPF_PARM), ("TraceStart", OPTIONAL)] {
        p.property(trace, name, vec, flags);
    }
    p.property(trace, "bTraceActors", PropertyType::Bool, OPTIONAL);
    p.property(trace, EXTENT, vec, OPTIONAL);
    p.property(trace, "Material", PropertyType::Object, OPTIONAL | CPF_OUT_PARM);
    p.property(trace, RESULT, PropertyType::Object, CPF_PARM | CPF_RETURN_PARM);
    let [hit, normal, end] = [HIT, NORMAL, END].map(|name| p.property(class, name, vec, 0));
    let fast = p.native_function(actor, "FastTrace", 548);
    p.property(fast, RAY_END, vec, CPF_PARM);
    p.property(fast, RAY_START, vec, OPTIONAL);
    p.property(fast, RESULT, PropertyType::Bool, CPF_PARM | CPF_RETURN_PARM);
    let clear = p.function(class, CLEAR_RAY, 0);
    p.script(clear, Script::new().token(Token::Return).native(548).token(Token::InstanceVariable).object(end).token(Token::EndFunctionParms));
    let surface = p.property(class, SURFACE, PropertyType::Object, 0);
    for (entry, second) in [(ALIAS, hit), (SEPARATE, normal)] {
        let f = p.function(class, entry, 0);
        let mut code = Script::new().token(Token::Return).byte(0x61).byte(0x15);
        for field in [hit, second, end] {
            code = code.token(Token::InstanceVariable).object(field);
        }
        code = code.token(Token::Nothing).token(Token::Nothing).token(Token::Nothing);
        if entry == SEPARATE {
            code = code.token(Token::InstanceVariable).object(surface);
        } else {
            code = code.token(Token::Nothing);
        }
        p.script(f, code.token(Token::EndFunctionParms));
    }
}

#[test]
fn trace_writes_location_then_normal_and_clears_stale_outputs() {
    let (mut p, actor, class, vec) = trace_package();
    add_trace_calls(&mut p, actor, class, vec);
    let (mut vm, class, this) = fixture(p, "trace-outputs");
    let other = trace_target(&mut vm, class);
    assert!(vm.store.set(this, END, vector(100.0, 0.0, 0.0)));
    let [separate, shared] = [SEPARATE, ALIAS].map(|name| vm.find_function(class, name).unwrap().unwrap());
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for target in [Some(other), None] {
            assert!(vm.store.set(this, Actor::bCollideActors, Bool(target.is_some())));
            assert!(vm.store.set(this, SURFACE, Object(Some(other))));
            assert_eq!(vm.call(&separate, Some(this), class, []).unwrap(), Some(Object(target)));
            let normal = if target.is_some() { vector(-1.0, 0.0, 0.0) } else { Value::Vector(Vector::ZERO) };
            assert_eq!(vm.store.get(this, NORMAL), Some(normal.clone()));
            assert_eq!(vm.store.get(this, SURFACE), Some(Object(None)));
            let Some(Value::Vector(location)) = vm.store.get(this, HIT) else { panic!() };
            if target.is_some() {
                assert!(location.x > 0.0 && location.x <= 40.0);
            } else {
                assert_eq!(location, Vector::ZERO);
            }
            assert!(vm.store.set(this, SURFACE, Object(Some(other))));
            assert_eq!(vm.call(&shared, Some(this), class, []).unwrap(), Some(Object(target)));
            assert_eq!(vm.store.get(this, HIT), Some(normal));
            assert_eq!(vm.store.get(this, SURFACE), Some(Object(Some(other))));
        }
    }
}

fn mesh_trace_package() -> (PackageBuilder, i32, i32, PropertyType) {
    let (mut p, actor, class, vec) = trace_package();
    add_trace_calls(&mut p, actor, class, vec);
    p.property(actor, crate::bones::STATIC_MESH, PropertyType::Object, 0);
    p.property(actor, "DrawScale", PropertyType::Float, 0);
    p.property(actor, "DrawScale3D", vec, 0);
    p.property(actor, "PrePivot", vec, 0);
    p.property(actor, "bNetDirty", PropertyType::Bool, 0);
    p.property(actor, "bBlockNonZeroExtentTraces", PropertyType::Bool, 0);
    p.property(actor, "bWorldGeometry", PropertyType::Bool, 0);
    p.property(actor, "bStatic", PropertyType::Bool, 0);
    p.array_property(actor, "Skins", PropertyType::Object, 0);
    (p, actor, class, vec)
}

fn mesh_setter(p: &mut PackageBuilder, actor: i32, class: i32, native: &str, wrapper: &str, ty: PropertyType) {
    let setter = p.native_function(actor, native, 0);
    p.property(setter, "NewValue", ty, CPF_PARM);
    let entry = p.function(class, wrapper, 0);
    let input = p.property(entry, INPUT, ty, CPF_PARM);
    p.script(entry, Script::new().token(Token::FinalFunction).object(setter)
        .token(Token::LocalVariable).object(input).token(Token::EndFunctionParms).return_void());
}

fn mesh_wall(vm: &mut Vm<Arc<Loader>>, class: ClassId) -> ObjectId {
    let wall = vm.new_object(class, None);
    for flag in [Actor::bWorldGeometry, Actor::bCollideActors, Actor::bBlockZeroExtentTraces, Actor::bBlockNonZeroExtentTraces] {
        assert!(vm.store.set(wall, flag, Bool(true)));
    }
    assert!(vm.store.set(wall, Actor::DrawScale, Float(1.0)));
    assert!(vm.store.set(wall, Actor::DrawScale3D, vector(1.0, 1.0, 1.0)));
    wall
}

#[test]
fn live_mesh_scale_repositions_offset_line_and_box_shapes_on_the_first_query() {
    let (mut p, actor, class, vec) = mesh_trace_package();
    let (uniform, axes) = ("Uniform", "Axes");
    mesh_setter(&mut p, actor, class, "SetDrawScale", uniform, PropertyType::Float);
    mesh_setter(&mut p, actor, class, "SetDrawScale3D", axes, vec);
    let (mut vm, class, caller) = fixture(p, "scale-pivot");
    let [uniform, axes, trace] = [uniform, axes, SEPARATE].map(|name| vm.find_function(class, name).unwrap().unwrap());
    let wall = mesh_wall(&mut vm, class);
    let mesh = vm.stub("Offset", crate::bones::STATIC_MESH);
    let skin = Object(Some(vm.stub("Paint", TEXTURE)));
    assert!(vm.store.set(wall, Actor::StaticMesh, Object(Some(mesh))));
    assert!(vm.store.set(wall, Actor::Skins, Value::Array(vec![skin.clone()])));
    assert!(vm.store.set(wall, Actor::PrePivot, vector(128.0, 0.0, 0.0)));
    vm.world.primitives.seed_mesh(mesh, 192.0, 1152.0, 0);
    let extent = Vector::new(1.0, 1.0, 1.0);
    for (fixed, mode) in [(false, Off), (false, On), (true, Off), (true, On)] {
        vm.profile_functions(mode);
        assert!(vm.store.set(wall, Actor::bStatic, Bool(fixed)));
        vm.cache_world_shapes(p2_collision::StaticWorld::default());
        assert_eq!(vm.static_line_cached(wall), fixed);
        let mut previous = 1.0;
        let mut replaced = false;
        for (setter, value, scale) in [
            (&uniform, Float(1.0), 1.0_f32),
            (&uniform, Float(2.0), 2.0),
            (&axes, vector(-1.0, 1.0, 1.0), -2.0),
            (&axes, vector(-1.0, -1.0, 1.0), -2.0),
            (&uniform, Float(-1.0), 1.0),
            (&axes, vector(1.0, 1.0, 1.0), -1.0),
            (&uniform, Float(1.0), 1.0),
        ] {
            assert!(vm.store.set(wall, Actor::bNetDirty, Bool(false)));
            assert_eq!(vm.call(setter, Some(wall), class, [value.clone()]).unwrap(), None);
            let stored = if matches!(value, Float(_)) { vm.store.get(wall, Actor::DrawScale) } else { vm.store.get(wall, Actor::DrawScale3D) };
            assert_eq!(stored, Some(value));
            assert_eq!(vm.store.get(wall, Actor::bNetDirty), Some(Bool(true)));
            replaced |= fixed && previous != scale;
            assert_eq!(vm.static_shape_replaced(wall), replaced);
            let x = 1024.0 * scale;
            assert!(vm.store.set(caller, Actor::Location, vector(x, 0.0, 32.0)));
            assert!(vm.store.set(caller, END, vector(x, 0.0, -32.0)));
            assert_eq!(vm.call(&trace, Some(caller), class, []).unwrap(), Some(Object(Some(wall))), "fixed {fixed}, line at {x}");
            assert_eq!(vm.store.get(caller, SURFACE), Some(skin.clone()));
            let (min, max) = vm.placed_bounds(wall).unwrap();
            let center = 64.0 * scale;
            assert_eq!([min.x, max.x], [center - 16.0 * scale.abs(), center + 16.0 * scale.abs()]);
            let sweep = |vm: &mut Vm<Arc<Loader>>, x| vm.first_world_hit(Vector::new(x, 0.0, 32.0), Vector::new(x, 0.0, -32.0), extent, None);
            assert!(sweep(&mut vm, center).is_some());
            assert!(vm.world_encroached(Vector::new(center, 0.0, 0.0), extent, None));
            if previous != scale {
                let old = 64.0 * previous;
                assert!(sweep(&mut vm, old).is_none());
                assert!(!vm.world_encroached(Vector::new(old, 0.0, 0.0), extent, None));
                let old = 1024.0 * previous;
                assert!(vm.first_world_hit(Vector::new(old, 0.0, 32.0), Vector::new(old, 0.0, -32.0), Vector::ZERO, None).is_none());
            }
            previous = scale;
        }
    }
}

#[test]
fn stationary_mesh_swap_updates_the_first_script_trace_and_box_sweep() {
    let (mut p, actor, class, _) = mesh_trace_package();
    let swap = "Swap";
    mesh_setter(&mut p, actor, class, "SetStaticMesh", swap, PropertyType::Object);
    let (mut vm, class, caller) = fixture(p, "stationary-swap");
    let wall = mesh_wall(&mut vm, class);
    let [a, b] = ["A", "B"].map(|name| vm.stub(name, crate::bones::STATIC_MESH));
    let skins = ["Wood", "Stone"].map(|name| Object(Some(vm.stub(name, TEXTURE))));
    assert!(vm.store.set(wall, Actor::Skins, Value::Array(skins.to_vec())));
    vm.world.primitives.seed_mesh(a, 32.0, 32.0, 0);
    vm.world.primitives.seed_mesh(b, 96.0, 2048.0, 1);
    let swap = vm.find_function(class, swap).unwrap().unwrap();
    let trace = vm.find_function(class, SEPARATE).unwrap().unwrap();
    for (fixed, mode) in [(false, Off), (false, On), (true, Off), (true, On)] {
        vm.profile_functions(mode);
        if fixed {
            assert!(vm.store.set(wall, Actor::bStatic, Bool(true)));
            assert!(vm.store.set(wall, Actor::StaticMesh, Object(Some(a))));
            vm.cache_world_shapes(p2_collision::StaticWorld::default());
            assert!(vm.static_line_cached(wall));
        }
        for (mesh, x, slot, box_x) in [(Some(a), 32.0, 0, 32.0), (Some(b), 2048.0, 1, 96.0), (None, 2048.0, 1, 96.0)] {
            assert_eq!(vm.call(&swap, Some(wall), class, [Object(mesh)]).unwrap(), None);
            assert_eq!(vm.store.get(wall, Actor::StaticMesh), Some(Object(mesh)));
            assert_eq!(vm.static_line_cached(wall), fixed && mesh == Some(a));
            assert_eq!(vm.static_shape_replaced(wall), fixed && mesh != Some(a));
            let expected = Object(mesh.map(|_| wall));
            assert!(vm.store.set(caller, Actor::Location, vector(x, 0.0, 32.0)));
            assert!(vm.store.set(caller, END, vector(x, 0.0, -32.0)));
            assert_eq!(vm.call(&trace, Some(caller), class, []).unwrap(), Some(expected), "line at {x}");
            assert_eq!(vm.store.get(caller, SURFACE), Some(if mesh.is_some() { skins[slot].clone() } else { Object(None) }));
            if mesh == Some(b) {
                assert!(vm.placed_reach(wall).unwrap() >= x);
                assert!(vm.placed_bounds(wall).unwrap().1.x < x);
            }
            let extent = Vector::new(1.0, 1.0, 1.0);
            let sweep = |vm: &mut Vm<Arc<Loader>>, x| vm.line_check(Vector::new(x, 0.0, 32.0), Vector::new(x, 0.0, -32.0), extent, None, crate::world::trace::WORLD);
            assert_eq!(sweep(&mut vm, box_x).first().and_then(|hit| hit.0), mesh.map(|_| wall));
            if mesh != Some(a) {
                assert!(sweep(&mut vm, 32.0).is_empty());
                assert!(vm.first_world_hit(Vector::new(32.0, 0.0, 32.0), Vector::new(32.0, 0.0, -32.0), Vector::ZERO, None).is_none());
            }
            if mesh.is_none() {
                for field in [HIT, NORMAL] {
                    assert_eq!(vm.store.get(caller, field), Some(Value::Vector(Vector::ZERO)));
                }
            }
        }
    }
}

#[test]
fn trace_iterator_overwrites_aliases_only_for_matching_hits_and_clears_the_actor_at_exhaustion() {
    let (mut p, actor, class, vec) = trace_package();
    let each = p.native_function(actor, "TraceActors", 309);
    p.property(each, "BaseClass", PropertyType::Object, CPF_PARM);
    p.property(each, ACTOR, PropertyType::Object, OUTPUT);
    for name in [HIT_LOCATION, HIT_NORMAL] {
        p.property(each, name, vec, OUTPUT);
    }
    p.property(each, RAY_END, vec, CPF_PARM);
    p.property(each, RAY_START, vec, OPTIONAL);
    p.property(each, EXTENT, vec, OPTIONAL);
    let current = "Current";
    let seen = "Seen";
    let out = p.property(class, current, PropertyType::Object, 0);
    let copy = p.property(class, seen, PropertyType::Object, 0);
    let shared = p.property(class, HIT, vec, 0);
    let end = p.property(class, END, vec, 0);
    let run = "Walk";
    let f = p.function(class, run, 0);
    let filter = p.property(f, "Filter", PropertyType::Object, CPF_PARM);
    let mut code = Script::new().token(Token::Iterator).byte(0x61).byte(53).token(Token::LocalVariable).object(filter);
    for field in [out, shared, shared, end] {
        code = code.token(Token::InstanceVariable).object(field);
    }
    let code = code.token(Token::Nothing).token(Token::Nothing).token(Token::EndFunctionParms);
    let pop = code.offset() as u16 + 14;
    let code = code.word(pop).token(Token::Let).token(Token::InstanceVariable).object(copy)
        .token(Token::InstanceVariable).object(out).token(Token::IteratorNext);
    assert_eq!(code.offset(), u32::from(pop));
    p.script(f, code.token(Token::IteratorPop).token(Token::Return).token(Token::Nothing));
    let (mut vm, class, this) = fixture(p, "trace-iterator");
    let actor = vm.find_class(PACKAGE, ACTOR).unwrap();
    let other = trace_target(&mut vm, actor);
    let filter = vm.class_object(class);
    let walk = vm.find_function(class, run).unwrap().unwrap();
    assert!(vm.store.set(this, END, vector(100.0, 0.0, 0.0)));
    let guard = vector(7.0, 8.0, 9.0);
    for (base, observed, last) in [(None, other, vector(-1.0, 0.0, 0.0)), (Some(filter), this, guard.clone())] {
        assert!(vm.store.set(this, current, Object(Some(this))));
        assert!(vm.store.set(this, seen, Object(None)));
        assert!(vm.store.set(this, HIT, guard.clone()));
        vm.call(&walk, Some(this), class, [Object(base)]).unwrap();
        assert_eq!(vm.store.get(this, seen), Some(Object(Some(observed))));
        assert_eq!(vm.store.get(this, current), Some(Object(None)));
        assert_eq!(vm.store.get(this, HIT), Some(last));
    }
}

#[test]
fn timer_expires_before_dispatch_and_preserves_a_callback_rearm() {
    const SET_TIMER: u16 = 280;
    const CALLS: &str = "Calls";
    const REARM: &str = "Rearm";
    const ARM: &str = "Arm";
    const CANCEL: &str = "Cancel";
    const SEEN: [&str; 2] = ["SeenRate", "SeenCounter"];
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let fields = ["TimerRate", "TimerCounter"].map(|name| p.property(actor, name, PropertyType::Float, 0));
    p.property(actor, "bTimerLoop", PropertyType::Bool, 0);
    p.property(actor, "Physics", PropertyType::Byte, 0);
    let set = p.native_function(actor, "SetTimer", SET_TIMER);
    p.property(set, "NewTimerRate", PropertyType::Float, CPF_PARM);
    p.property(set, "bLoop", PropertyType::Bool, CPF_PARM);
    let class = p.class(CLASS, Some(actor));
    p.probe(class, 8);
    p.post_increment(class);
    let calls = p.int_property(class, CALLS, 0);
    let rearm = p.property(class, REARM, PropertyType::Bool, 0);
    let schedule = |code: Script, rate: f32, looping| code.native(SET_TIMER).token(Token::FloatConst).int(rate.to_bits() as i32)
        .token(looping).token(Token::EndFunctionParms);
    for (name, rate) in [(ARM, 0.125), (CANCEL, -1.0)] {
        let f = p.function(class, name, 0);
        p.script(f, schedule(Script::new(), rate, Token::False).return_void());
    }
    let mut callback = Script::new().native(165).token(Token::InstanceVariable).object(calls).token(Token::EndFunctionParms);
    for (name, field) in SEEN.into_iter().zip(fields) {
        let seen = p.property(class, name, PropertyType::Float, 0);
        callback = callback.token(Token::Let).token(Token::InstanceVariable).object(seen).token(Token::InstanceVariable).object(field);
    }
    let timer = p.function(class, "Timer", 0);
    p.script(timer, run_once(callback, rearm, |code| schedule(code, 0.0625, Token::True)).return_void());

    let (mut vm, class, _) = fixture(p, "timer-rearm");
    let [arm, cancel] = [ARM, CANCEL].map(|name| vm.find_function(class, name).unwrap().unwrap());
    for mode in [Off, On] {
        vm.profile_functions(mode);
        let this = vm.new_object(class, None);
        let snapshot = |vm: &Vm<Arc<Loader>>| (
            vm.store.read_or(this, Actor::TimerRate, f32::NAN),
            vm.store.read_or(this, Actor::TimerCounter, f32::NAN),
            vm.store.read_or(this, Actor::bTimerLoop, false),
            vm.store.get(this, CALLS),
        );
        assert!(vm.store.set(this, REARM, Bool(true)));
        vm.tick_actor(this, 0.25).unwrap();
        vm.call(&arm, Some(this), class, []).unwrap();
        vm.tick_actor(this, 0.0625).unwrap();
        assert_eq!(snapshot(&vm), (0.125, 0.0625, false, Some(Int(0))));
        vm.tick_actor(this, 0.21875).unwrap();
        assert_eq!(SEEN.map(|name| vm.store.get(this, name)), [Some(Float(0.0)), Some(Float(0.03125))]);
        assert_eq!(snapshot(&vm), (0.0625, 0.0, true, Some(Int(1))));
        vm.tick_actor(this, 0.21875).unwrap();
        assert_eq!(snapshot(&vm), (0.0625, 0.03125, true, Some(Int(2))));
        vm.call(&cancel, Some(this), class, []).unwrap();
        vm.tick_actor(this, 0.25).unwrap();
        assert_eq!(snapshot(&vm), (-1.0, 0.0, false, Some(Int(2))));
    }
}

#[test]
fn viewport_cast_and_isa_distinguish_instances_across_warm_calls() {
    const VIEW: &str = "Viewport";
    const MOD: &str = "ModViewport";
    const CAST: &str = "AsViewport";
    let mut p = PackageBuilder::new(PACKAGE);
    let player = p.class(PLAYER, None);
    let view = p.class(VIEW, Some(player));
    p.class(MOD, Some(view));
    let caller = p.class(CLASS, None);
    let cast = p.function(caller, CAST, 0);
    let input = p.property(cast, "Candidate", PropertyType::Object, CPF_PARM);
    p.script(cast, Script::new().token(Token::Return).token(Token::DynamicCast).object(view)
        .token(Token::LocalVariable).object(input));
    let (mut vm, class, this) = fixture(p, "viewport-identity");
    let [first, second, child] = [PLAYER, PLAYER, MOD].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    let function = vm.find_function(class, CAST).unwrap().unwrap();
    let lazy = vm.stub("Fixture.Lazy", MOD);
    let name = vm.intern(VIEW);
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for host in [Some(first), Some(second), None] {
            vm.host.client.viewport = host;
            for candidate in [first, second, second, child, lazy, first] {
                let matches = Some(candidate) == host || candidate == child || candidate == lazy;
                let result = vm.call(&function, Some(this), class, [Object(Some(candidate))]).unwrap();
                assert_eq!(result, Some(Object(matches.then_some(candidate))));
                assert_eq!(vm.call_native("IsA", Some(candidate), &mut [Name(name)]).unwrap(), Some(Bool(matches)));
            }
        }
    }
}
