use super::*;
use crate::bones::controls::{PACKAGE, Rig};
use crate::classes::{Actor, LevelInfo};
use crate::{CanvasItem, Value};
use p2_test_package::PropertyType as Ty;

mod scene;

const DRAW_ACTOR: &str = "DrawActor";
const SOCKET: &str = "socket";
const LEVEL: &str = "LevelInfo";
const DT_NONE: u8 = 0;

#[test]
fn a_leftover_mesh_is_drawn_only_under_the_mesh_draw_type() {
    let Rig { mut vm, actor: base, mesh } = Rig::with_fields("canvas-draw-type", |p, class, _| {
        p.property(class, "Base", Ty::Object, 0);
        p.property(class, "AttachmentBone", Ty::Name, 0);
        p.property(class, "bHidden", Ty::Bool, 0);
        p.property(class, "bStatic", Ty::Bool, 0);
        p.array_property(class, "Attached", Ty::Object, 0);
    });
    let class = vm.find_class(PACKAGE, "Actor").unwrap();
    let part = vm.new_object(class, None);
    let canvas = vm.stub("Fixture.Display", "Canvas");
    let other = vm.stub("Meshes.Other", p2_assets::SKELETAL_MESH_CLASS);
    let fixed = vm.stub("Meshes.Fixed", crate::bones::STATIC_MESH);
    let socket = vm.intern(SOCKET);
    let object = |id| Value::Object(Some(id));
    assert!(vm.store.set(base, Actor::bHidden, Value::Bool(true)));
    assert!(vm.store.set(base, Actor::Attached, Value::Array(vec![object(part)])));
    assert!(vm.store.set(part, Actor::Base, object(base)));
    assert!(vm.store.set(part, Actor::AttachmentBone, Value::Name(socket)));
    let shown = |sample: &CanvasActorSample| sample.model.as_ref().map(|model| (model.mesh, model.static_mesh));
    let [skeletal, solid, sprite, particle] = [EDrawType::Mesh, EDrawType::StaticMesh, EDrawType::Sprite, EDrawType::Particle].map(|kind| kind as u8);
    for (draw_type, static_mesh) in [(skeletal, Some(fixed)), (solid, Some(fixed)), (solid, None), (sprite, Some(fixed)), (particle, None), (DT_NONE, Some(fixed))] {
        let animated = draw_type == skeletal;
        let expected = |leftover| if animated { Some((leftover, false)) } else { static_mesh.filter(|_| draw_type == solid).map(|mesh| (mesh, true)) };
        assert!(vm.store.set(part, Actor::Mesh, object(mesh)));
        assert!(vm.valid_channel(part, 0).is_some());
        assert!(vm.store.set(part, Actor::Mesh, object(other)));
        assert!(vm.store.set(part, Actor::DrawType, Value::Byte(draw_type)));
        assert!(vm.store.set(part, Actor::StaticMesh, Value::Object(static_mesh)));
        assert!(vm.store.set(base, Actor::DrawType, Value::Byte(skeletal)));
        vm.call_native(DRAW_ACTOR, Some(canvas), &mut [object(base)]).unwrap();
        let samples = vm.take_canvas_actors();
        assert_eq!(samples.iter().map(|sample| sample.actor).collect::<Vec<_>>(), [base, part]);
        assert_eq!(shown(&samples[0]), Some((mesh, false)));
        assert_eq!(shown(&samples[1]), expected(other), "attached with draw type {draw_type}");
        assert_eq!(samples[1].pose.is_some(), animated);
        assert!(vm.store.set(part, Actor::Mesh, object(mesh)));
        assert_eq!(vm.channel(part, 0).is_none(), animated);

        assert!(vm.valid_channel(base, 0).is_some());
        assert!(vm.store.set(base, Actor::DrawType, Value::Byte(draw_type)));
        assert!(vm.store.set(base, Actor::StaticMesh, Value::Object(static_mesh)));
        vm.call_native(DRAW_ACTOR, Some(canvas), &mut [object(base)]).unwrap();
        let samples = vm.take_canvas_actors();
        assert_eq!(samples.len(), if animated { 2 } else { 1 });
        assert_eq!(shown(&samples[0]), expected(mesh), "drawn directly with draw type {draw_type}");
        assert_eq!(samples[0].pose.is_some(), animated);
        let [CanvasItem::Actor { actor: first, .. }, CanvasItem::Actor { actor: second, .. }] = std::mem::take(&mut vm.media.canvas.items)[..] else {
            panic!("two draw commands")
        };
        assert_eq!([first, second], [base; 2]);
    }

    assert!(vm.store.set(base, Actor::DrawType, Value::Byte(skeletal)));
    assert!(vm.store.set(part, Actor::bHidden, Value::Bool(true)));
    assert!(vm.store.set(part, Actor::bStatic, Value::Bool(true)));
    assert!(vm.store.set(part, Actor::StaticMesh, object(fixed)));
    assert!(vm.store.set(part, Actor::DrawType, Value::Byte(solid)));
    vm.call_native(DRAW_ACTOR, Some(canvas), &mut [object(base)]).unwrap();
    vm.call_native(DRAW_ACTOR, Some(canvas), &mut [object(part)]).unwrap();
    let samples = vm.take_canvas_actors();
    assert_eq!(samples.iter().map(|sample| sample.actor).collect::<Vec<_>>(), [base, part]);
    assert!(samples.iter().all(|sample| sample.parent.is_none()));
    assert_eq!(shown(&samples[1]), Some((fixed, true)));
}

#[test]
fn one_callback_draws_each_sprite_as_it_was_before_the_script_changed_it() {
    use p2_script::flags::CPF_PARM;
    use p2_test_package::{PackageBuilder, Script, token::Token};

    const ENGINE: &str = "Engine";
    const PREVIEW: &str = "Preview";
    const SEEN: &str = "SeenRenderTime";
    const START: [f32; 3] = [1.0, 2.0, 3.0];
    const MOVED: [f32; 3] = [40.0, 50.0, 60.0];
    const SIZE: [f32; 3] = [1.0, 2.0, 1.0];
    const GROWN: [f32; 3] = [3.0, 4.0, 5.0];

    let mut p = PackageBuilder::new(ENGINE);
    let vector = p.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        p.property(vector, member, Ty::Float, 0);
    }
    let canvas = p.class("Canvas", None);
    let draw_actor = p.native_function(canvas, DRAW_ACTOR, 0);
    p.property(draw_actor, "A", Ty::Object, CPF_PARM);
    let class = p.class("Actor", None);
    p.property(class, "Mesh", Ty::Object, 0);
    let [draw_type, style] = ["DrawType", "Style"].map(|name| p.property(class, name, Ty::Byte, 0));
    let [texture, other, saved] = ["Texture", "OtherTexture", "SavedTexture"].map(|name| p.property(class, name, Ty::Object, 0));
    let [location, size] = ["Location", "DrawScale3D"].map(|name| p.property(class, name, Ty::Struct(vector), 0));
    let [rendered, seen] = ["LastRenderTime", SEEN].map(|name| p.property(class, name, Ty::Float, 0));
    let level = p.class(LEVEL, Some(class));
    p.property(level, "TimeSeconds", Ty::Float, 0);
    let preview = p.function(class, PREVIEW, 0);
    let param = p.property(preview, "C", Ty::Object, CPF_PARM);
    let set = |s: Script, field| s.token(Token::Let).token(Token::InstanceVariable).object(field);
    let set_byte = |s, field, value| set(s, field).token(Token::ByteConst).byte(value);
    let set_vector = |s, field, value: [f32; 3]| value.iter().fold(set(s, field).token(Token::VectorConst), |s, v| s.int(v.to_bits().cast_signed()));
    let draw = |s: Script| s.token(Token::Context).token(Token::LocalVariable).object(param).word(7).byte(0)
        .token(Token::FinalFunction).object(draw_actor).token(Token::SelfObject).token(Token::EndFunctionParms);
    let s = set(draw(Script::new()), seen).token(Token::InstanceVariable).object(rendered);
    let s = set(s, texture).token(Token::InstanceVariable).object(other);
    let s = set_byte(s, style, ERenderStyle::Translucent as u8);
    let s = draw(set_vector(set_vector(s, location, MOVED), size, GROWN));
    let s = draw(set_byte(s, draw_type, EDrawType::Mesh as u8));
    let s = draw(set_byte(s, draw_type, EDrawType::Particle as u8));
    let s = draw(set_byte(s, draw_type, DT_NONE));
    let s = set(set_byte(s, draw_type, EDrawType::Sprite as u8), texture).token(Token::NoObject);
    let s = set(draw(s), texture).token(Token::InstanceVariable).object(saved);
    let s = set_byte(s, style, ERenderStyle::Normal as u8);
    let s = draw(set_vector(set_vector(s, location, START), size, SIZE));
    p.script(preview, s.return_void());

    let dir = p.write_to_temp("canvas-sprite-repeats").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let [canvas_class, class] = ["Canvas", "Actor"].map(|name| vm.find_class(ENGINE, name).unwrap());
    let [canvas, actor] = [canvas_class, class].map(|class| vm.new_object(class, None));
    let [first, second] = ["Icons.First", "Icons.Second"].map(|path| vm.stub(path, "Texture"));
    let mesh = vm.stub("Meshes.Old", p2_assets::SKELETAL_MESH_CLASS);
    let object = |id| Value::Object(Some(id));
    assert!(vm.store.set(actor, Actor::DrawType, Value::Byte(EDrawType::Sprite as u8)));
    assert!(vm.store.set(actor, Actor::Style, Value::Byte(ERenderStyle::Normal as u8)));
    assert!(vm.store.set(actor, Actor::Mesh, object(mesh)));
    assert!(vm.store.set(actor, Actor::Texture, object(first)));
    assert!(vm.store.set(actor, "SavedTexture", object(first)));
    assert!(vm.store.set(actor, "OtherTexture", object(second)));
    assert!(vm.store.set(actor, Actor::Location, Value::Vector(START.into())));
    assert!(vm.store.set(actor, Actor::DrawScale3D, Value::Vector(SIZE.into())));
    let level_class = vm.find_class(ENGINE, LEVEL).unwrap();
    let level = vm.new_object(level_class, None);
    vm.level = Some(level);
    assert!(vm.store.set(level, LevelInfo::TimeSeconds, Value::Float(3.25)));
    let preview = vm.find_function(class, PREVIEW).unwrap().unwrap();
    vm.call(&preview, Some(actor), class, [object(canvas)]).unwrap();
    assert_eq!(vm.store.read_or(actor, SEEN, 0.0), 3.25);
    assert!(vm.diagnostics.missing_natives.is_empty());

    let sprite = |texture, style| Some(CanvasEffect::Sprite { texture, style: Some(style) });
    let original = sprite(first, ERenderStyle::Normal);
    let expected = [
        (original, None, START, SIZE),
        (sprite(second, ERenderStyle::Translucent), None, MOVED, GROWN),
        (None, Some(mesh), MOVED, GROWN),
        (None, None, MOVED, GROWN),
        (None, None, MOVED, GROWN),
        (None, None, MOVED, GROWN),
        (original, None, START, SIZE),
    ];
    let samples = vm.take_canvas_actors();
    assert_eq!(samples.len(), expected.len());
    for (call, (sample, (effect, model, location, scale))) in samples.iter().zip(expected).enumerate() {
        assert_eq!(sample.actor, actor);
        assert_eq!(sample.effect, effect, "draw {call}");
        assert_eq!(sample.model.as_ref().map(|model| model.mesh), model, "draw {call}");
        assert_eq!(sample.location, location.into(), "draw {call}");
        assert_eq!(sample.scale, scale.into(), "draw {call}");
        assert!(model.is_some() || sample.pose.is_none());
    }
    assert_eq!(vm.media.canvas.items.len(), expected.len());
}

#[test]
fn attached_sprites_and_emitters_are_sampled_and_only_direct_draws_ignore_hidden() {
    const SMOKE: &str = "SmokeEmitter";
    let Rig { mut vm, actor: base, mesh } = Rig::with_fields("canvas-effects", |p, class, _| {
        for field in ["Base", "Texture"] {
            p.property(class, field, Ty::Object, 0);
        }
        p.property(class, "AttachmentBone", Ty::Name, 0);
        p.property(class, "Style", Ty::Byte, 0);
        p.property(class, "bHidden", Ty::Bool, 0);
        p.array_property(class, "Attached", Ty::Object, 0);
        let emitter = p.class("Emitter", Some(class));
        p.class(SMOKE, Some(emitter));
    });
    let [plain, smoke] = ["Actor", SMOKE].map(|name| vm.find_class(PACKAGE, name).unwrap());
    let [icon, not_emitter, hidden] = [(); 3].map(|()| vm.new_object(plain, None));
    let [emitter, hidden_emitter] = [(); 2].map(|()| vm.new_object(smoke, None));
    let canvas = vm.stub("Fixture.Display", "Canvas");
    let [first, second] = ["Icons.First", "Icons.Second"].map(|path| vm.stub(path, "Texture"));
    let socket = vm.intern(SOCKET);
    let object = |id| Value::Object(Some(id));
    let [sprite, particle] = [EDrawType::Sprite, EDrawType::Particle].map(|kind| Value::Byte(kind as u8));
    let children = [
        (icon, &sprite, false), (not_emitter, &particle, false), (emitter, &particle, false), (hidden, &sprite, true), (hidden_emitter, &particle, true),
    ];
    assert!(vm.store.set(base, Actor::Texture, object(first)));
    assert!(vm.store.set(base, Actor::Attached, Value::Array(children.iter().map(|&(child, ..)| object(child)).collect())));
    for (child, draw_type, is_hidden) in children {
        assert!(vm.store.set(child, Actor::Base, object(base)));
        assert!(vm.store.set(child, Actor::AttachmentBone, Value::Name(socket)));
        assert!(vm.store.set(child, Actor::DrawType, draw_type.clone()));
        assert!(vm.store.set(child, Actor::Texture, object(first)));
        assert!(vm.store.set(child, Actor::Style, Value::Byte(ERenderStyle::Masked as u8)));
        assert!(vm.store.set(child, Actor::Mesh, object(mesh)));
        assert!(vm.store.set(child, Actor::bHidden, Value::Bool(is_hidden)));
    }
    vm.call_native(DRAW_ACTOR, Some(canvas), &mut [object(base)]).unwrap();
    assert!(vm.store.set(icon, Actor::Texture, object(second)));
    assert!(vm.store.set(icon, Actor::Style, Value::Byte(ERenderStyle::Modulated as u8)));
    assert!(vm.store.set(emitter, Actor::DrawType, sprite));
    vm.call_native(DRAW_ACTOR, Some(canvas), &mut [object(base)]).unwrap();
    for root in [hidden, hidden_emitter] {
        vm.call_native(DRAW_ACTOR, Some(canvas), &mut [object(root)]).unwrap();
    }

    let shown = |texture, style| Some(CanvasEffect::Sprite { texture, style: Some(style) });
    let masked = shown(first, ERenderStyle::Masked);
    let samples = vm.take_canvas_actors();
    let effects: Vec<_> = samples.iter().map(|sample| (sample.actor, sample.parent.as_ref().map(|parent| parent.index), sample.effect)).collect();
    assert_eq!(effects, [
        (base, None, None),
        (icon, Some(0), masked),
        (not_emitter, Some(0), None),
        (emitter, Some(0), Some(CanvasEffect::Particle { shown: None })),
        (base, None, None),
        (icon, Some(4), shown(second, ERenderStyle::Modulated)),
        (not_emitter, Some(4), None),
        (emitter, Some(4), masked),
        (hidden, None, masked),
        (hidden_emitter, None, Some(CanvasEffect::Particle { shown: None })),
    ]);
    for sample in &samples {
        assert_eq!(sample.model.as_ref().map(|model| model.mesh), (sample.actor == base).then_some(mesh));
    }
}
