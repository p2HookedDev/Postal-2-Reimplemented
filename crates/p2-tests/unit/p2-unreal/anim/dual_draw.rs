use super::*;
use crate::CanvasItem;
use crate::classes::PlayerController;

const CANVAS: &str = "Canvas";
const RIGHT: &str = "RightHand";
const LEFT: &str = "LeftHand";
const DRAW_INDEX: u16 = 467;
const DISPLAY_FOV: f32 = 75.0;
const TICK: f32 = 0.125;

fn overlay_fixture() -> Vm<Arc<Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let canvas = p.class(CANVAS, None);
    let draw = p.native_function(canvas, "DrawActor", DRAW_INDEX);
    for (name, ty, flags) in [
        ("A", Ty::Object, CPF_PARM), ("WireFrame", Ty::Bool, CPF_PARM),
        ("ClearZ", Ty::Bool, CPF_PARM | CPF_OPTIONAL_PARM), ("DisplayFOV", Ty::Float, CPF_PARM | CPF_OPTIONAL_PARM),
    ] {
        p.property(draw, name, ty, flags);
    }
    let actor = p.class(CLASS, None);
    for (name, ty) in [("Mesh", Ty::Object), ("DrawType", Ty::Byte), ("myHUD", Ty::Object), ("ShowFlags", Ty::Int)] {
        p.property(actor, name, ty, 0);
    }
    let post = p.function(actor, "PostRender", 0);
    let target = p.property(post, "C", Ty::Object, CPF_PARM);
    let on_canvas = |s: Script, size: u32| s.token(Token::Context).token(Token::LocalVariable).object(target).word(size as u16).byte(0);
    let clear = |s: Script| s.native(DRAW_INDEX).token(Token::NoObject).token(Token::False).token(Token::True).token(Token::EndFunctionParms);
    let show = |s: Script, hand| s.native(DRAW_INDEX).token(Token::InstanceVariable).object(hand).token(Token::False).token(Token::False)
        .token(Token::FloatConst).int(DISPLAY_FOV.to_bits() as i32).token(Token::EndFunctionParms);
    let mut code = Script::new();
    for name in [RIGHT, LEFT] {
        let hand = p.property(actor, name, Ty::Object, 0);
        code = clear(on_canvas(code, clear(Script::new()).offset()));
        code = show(on_canvas(code, show(Script::new(), hand).offset()), hand);
    }
    p.script(post, code.return_void());
    let dir = p.write_to_temp("canvas-two-hands").unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    Vm::new(Arc::new(loader))
}

#[derive(Debug, PartialEq)]
struct Hand {
    actor: ObjectId,
    mesh: ObjectId,
    playing: Option<(ObjectId, NameId, f32)>,
}

fn draw_hands(vm: &mut Vm<Arc<Loader>>, player: ObjectId) -> Vec<Hand> {
    let items = vm.render_hud(player, 640.0, 480.0).unwrap();
    let samples = vm.take_canvas_actors();
    assert_eq!(items.len(), samples.len());
    items.iter().zip(&samples).map(|(item, sample)| {
        let &CanvasItem::Actor { actor, wireframe: false, clear_z: true, fov: DISPLAY_FOV, .. } = item else { panic!("{item:?}") };
        assert_eq!(sample.actor, actor);
        let playing = sample.pose.as_ref().and_then(|pose| pose.base.as_ref()).map(|base| (base.animation, base.sequence, base.frame));
        Hand { actor, mesh: sample.model.as_ref().unwrap().mesh, playing }
    }).collect()
}

#[test]
fn swapping_one_hand_mesh_during_playback_leaves_the_other_draw_and_channel_alone() {
    let mut vm = overlay_fixture();
    let [canvas, class] = [CANVAS, CLASS].map(|name| vm.find_class(PACKAGE, name).unwrap());
    vm.media.canvas.object = Some(vm.new_object(canvas, None));
    let [player, right, left] = [(); 3].map(|()| vm.new_object(class, None));
    let mesh = vm.stub("Meshes.Body", p2_assets::SKELETAL_MESH_CLASS);
    let default = vm.stub("Moves.Default", crate::bones::MESH_ANIMATION);
    let (other, extra) = alternate_body(&mut vm);
    let [idle, step] = [IDLE, STEP].map(|name| vm.intern(name));
    let sequences = [idle, step].map(|name| Sequence { name, groups: vec![], frames: 8.0, rate: 8.0, has_notifies: false, notifies: vec![] });
    vm.media.anims.default_anims.insert(mesh, Some(default));
    vm.media.anims.sequences.insert(default, Some(Arc::from(sequences)));
    assert!(vm.store.set(player, PlayerController::myHUD, Object(Some(player))));
    assert!(vm.store.set(player, PlayerController::ShowFlags, Int(crate::SHOW_ACTORS as i32)));
    for (field, hand) in [(RIGHT, right), (LEFT, left)] {
        assert!(vm.store.set(player, field, Object(Some(hand))));
        assert!(vm.store.set(hand, Actor::DrawType, Byte(EDrawType::Mesh as u8)));
        assert!(vm.store.set(hand, Actor::Mesh, Object(Some(mesh))));
    }
    let right_hand = |mesh, playing| Hand { actor: right, mesh, playing };
    let left_hand = |frame| Hand { actor: left, mesh, playing: Some((default, idle, frame)) };
    let play = |vm: &mut Vm<Arc<Loader>>, hand, name, rate, frame| {
        vm.call_native(AT, Some(hand), &mut [Name(name), Float(rate), Float(0.0), Int(0), Float(frame)]).unwrap();
    };
    let link = |vm: &mut Vm<Arc<Loader>>, mesh, keep| {
        vm.call_native(SWAP, Some(right), &mut [Object(Some(mesh)), Bool(keep)]).unwrap();
    };
    let tick = |vm: &mut Vm<Arc<Loader>>| {
        for hand in [right, left] {
            vm.update_animation(hand, TICK).unwrap();
        }
    };
    for (mode, keep) in [FunctionProfiling::Off, FunctionProfiling::On].into_iter().flat_map(|mode| [(mode, false), (mode, true)]) {
        vm.profile_functions(mode);
        play(&mut vm, right, step, 1.0, 0.125);
        play(&mut vm, left, idle, 0.5, 0.25);
        assert_eq!(draw_hands(&mut vm, player), [right_hand(mesh, Some((default, step, 0.125))), left_hand(0.25)]);
        tick(&mut vm);
        link(&mut vm, mesh, keep);
        assert_eq!(draw_hands(&mut vm, player), [right_hand(mesh, Some((default, step, 0.25))), left_hand(0.3125)]);

        let untouched = vm.channel(left, 0).cloned();
        link(&mut vm, other, keep);
        assert_eq!(vm.channel(left, 0), untouched.as_ref());
        assert_eq!(draw_hands(&mut vm, player), [right_hand(other, None), left_hand(0.3125)]);
        tick(&mut vm);
        assert_eq!(draw_hands(&mut vm, player), [right_hand(other, None), left_hand(0.375)]);

        play(&mut vm, right, idle, 1.0, 0.125);
        assert_eq!(draw_hands(&mut vm, player), [right_hand(other, Some((extra, idle, 0.125))), left_hand(0.375)]);
        tick(&mut vm);
        assert_eq!(draw_hands(&mut vm, player), [right_hand(other, Some((extra, idle, 0.5))), left_hand(0.4375)]);
        link(&mut vm, mesh, keep);
        assert_eq!(draw_hands(&mut vm, player), [right_hand(mesh, None), left_hand(0.4375)]);
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
