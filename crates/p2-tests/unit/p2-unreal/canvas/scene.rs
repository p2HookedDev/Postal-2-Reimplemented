use std::sync::Arc;

use p2_package::Loader;
use p2_script::flags::{CPF_OUT_PARM, CPF_PARM, FUNC_EVENT};
use p2_test_package::{Script, token::Token};

use super::*;
use crate::classes::{Canvas, Controller, PhysicsVolume, Player, PlayerController};

const MISSING_SOCKET: &str = "missing_socket";
const ACTOR: &str = "Actor";
const EMITTER: &str = "Emitter";
const BRUSH: &str = "Brush";
const PLACED_MESH: &str = "StaticMeshActor";
const FLUID: &str = "FluidSurfaceInfo";
const POINT: &str = "ModPoint";
const VOLUME: &str = "PhysicsVolume";
const VIEWPORT: &str = "Viewport";
const CONTROLLER: &str = "PlayerController";
const NEXT_FLAGS: &str = "NextFlags";
const NEXT_MODE: &str = "NextMode";
const NEXT_BEHIND: &str = "NextBehind";
const SCREEN: &str = "Screen";
const REPLACEMENT: &str = "Replacement";
const CAMERA: &str = "Camera";
const ACTORS: i32 = SHOW_ACTORS.cast_signed();
const PARTICLES: i32 = SHOW_PARTICLES.cast_signed();
const MESHES: i32 = SHOW_STATIC_MESHES.cast_signed();
const CULLED: i32 = SHOW_CULLED.cast_signed();
const QUARTER: i32 = 16384;
const LIT: i32 = 5;
const SPRITELESS: i32 = 30;

fn object(id: ObjectId) -> Value {
    Value::Object(Some(id))
}

struct Scene {
    vm: Vm<Arc<Loader>>,
    base: ObjectId,
    mesh: ObjectId,
    texture: ObjectId,
    canvas: ObjectId,
    screen: ObjectId,
    player: ObjectId,
    other: ObjectId,
    camera: ObjectId,
}

impl Scene {
    fn new(tag: &str) -> Self {
        let Rig { mut vm, actor: base, mesh } = Rig::with_fields(tag, |p, class, vector| {
            for field in ["Base", "Owner", "Texture", "Level", VOLUME] {
                p.property(class, field, Ty::Object, 0);
            }
            for field in ["bHidden", "bCorona", "bOwnerNoSee"] {
                p.property(class, field, Ty::Bool, 0);
            }
            for field in ["AttachmentBone", "Tag"] {
                p.property(class, field, Ty::Name, 0);
            }
            for field in ["CullDistance", "LastRenderTime"] {
                p.property(class, field, Ty::Float, 0);
            }
            let rotator = p.struct_type("Rotator");
            for member in ["Pitch", "Yaw", "Roll"] {
                p.property(rotator, member, Ty::Int, 0);
            }
            for (field, ty) in [("Rotation", rotator), ("RelativeRotation", rotator), ("RelativeLocation", vector)] {
                p.property(class, field, Ty::Struct(ty), 0);
            }
            p.array_property(class, "Attached", Ty::Object, 0);
            let level = p.class(LEVEL, Some(class));
            p.property(level, "TimeSeconds", Ty::Float, 0);
            for name in [EMITTER, BRUSH, PLACED_MESH, FLUID] {
                p.class(name, Some(class));
            }
            let volume = p.class(VOLUME, Some(class));
            p.array_property(volume, "CullTag", Ty::Name, 0);
            let point = p.class(INTERPOLATION_POINT, Some(class));
            p.class(POINT, Some(point));
            let canvas = p.class("Canvas", None);
            p.property(canvas, VIEWPORT, Ty::Object, 0);
            let viewport = p.class(VIEWPORT, None);
            let viewport_actor = p.property(viewport, "Actor", Ty::Object, 0);
            let controller = p.class(CONTROLLER, Some(class));
            let [flags, mode, next_flags, next_mode] = ["ShowFlags", "RendMap", NEXT_FLAGS, NEXT_MODE].map(|name| p.int_property(controller, name, 0));
            for field in ["ViewTarget", "Pawn"] {
                p.property(controller, field, Ty::Object, 0);
            }
            let [behind, next_behind] = ["bBehindView", NEXT_BEHIND].map(|name| p.property(controller, name, Ty::Bool, 0));
            let [screen, replacement, camera] = [SCREEN, REPLACEMENT, CAMERA].map(|name| p.property(controller, name, Ty::Object, 0));
            let event = p.function(controller, "PlayerCalcView", FUNC_EVENT);
            let [view_actor, ..] = [("ViewActor", Ty::Object), ("ViewLocation", Ty::Struct(vector)), ("ViewRotation", Ty::Struct(rotator))]
                .map(|(name, ty)| p.property(event, name, ty, CPF_PARM | CPF_OUT_PARM));
            let mut code = Script::new();
            for (assign, to, from) in [(Token::Let, flags, next_flags), (Token::Let, mode, next_mode), (Token::LetBool, behind, next_behind)] {
                code = code.token(assign).token(Token::InstanceVariable).object(to).token(Token::InstanceVariable).object(from);
            }
            p.script(event, code.token(Token::Let).token(Token::LocalVariable).object(view_actor).token(Token::InstanceVariable).object(camera)
                .token(Token::Let).context_field(screen, viewport_actor, 4).token(Token::InstanceVariable).object(replacement).return_void());
        });
        let [canvas, screen, player, other, camera] = ["Canvas", VIEWPORT, CONTROLLER, CONTROLLER, CONTROLLER].map(|name| {
            let class = vm.find_class(PACKAGE, name).unwrap();
            vm.new_object(class, None)
        });
        let texture = vm.stub("Icons.First", "Texture");
        assert!(vm.store.set(canvas, Canvas::Viewport, object(screen)));
        for (field, value) in [(SCREEN, screen), (CAMERA, camera), (REPLACEMENT, player)] {
            assert!(vm.store.set(player, field, object(value)));
        }
        Self { vm, base, mesh, texture, canvas, screen, player, other, camera }
    }

    fn attach(&mut self, base: ObjectId, class: &str, draw_type: EDrawType) -> ObjectId {
        let class = self.vm.find_class(PACKAGE, class).unwrap();
        let child = self.vm.new_object(class, None);
        let socket = self.vm.intern(SOCKET);
        let store = &mut self.vm.store;
        for (field, value) in [(Actor::Base, base), (Actor::Mesh, self.mesh), (Actor::Texture, self.texture)] {
            assert!(store.set(child, field, object(value)));
        }
        assert!(store.set(child, Actor::AttachmentBone, Value::Name(socket)));
        assert!(store.set(child, Actor::DrawType, Value::Byte(draw_type as u8)));
        let attached = store.object_list(base, Actor::Attached).into_iter().chain([child]).map(object).collect();
        assert!(store.set(base, Actor::Attached, Value::Array(attached)));
        child
    }

    fn set_flags(&mut self, flags: i32) {
        for (field, value) in [(NEXT_FLAGS, flags), (NEXT_MODE, LIT)] {
            assert!(self.vm.store.set(self.player, field, Value::Int(value)));
        }
    }

    fn draw(&mut self, root: ObjectId, extra: &[Value]) {
        let mut args = vec![object(root)];
        args.extend_from_slice(extra);
        self.vm.call_native(DRAW_ACTOR, Some(self.canvas), &mut args).unwrap();
    }

    fn drawn(&mut self, root: ObjectId) -> Vec<ObjectId> {
        assert!(self.vm.store.set(self.screen, Player::Actor, object(self.player)));
        self.draw(root, &[]);
        self.vm.take_canvas_actors().iter().map(|sample| sample.actor).collect()
    }

    fn set_offset(&mut self, part: ObjectId, location: [f32; 3], yaw: i32) {
        assert!(self.vm.store.set(part, Actor::RelativeLocation, Value::Vector(location.into())));
        assert!(self.vm.store.set(part, Actor::RelativeRotation, Value::Rotator([0, yaw, 0].into())));
    }

    fn check_place(&self, part: ObjectId, location: [f32; 3], forward: [f32; 3], right: [f32; 3]) {
        let at = self.vm.store.vector(part, Actor::Location);
        assert!((at - location.into()).size() < 0.01, "{at:?} expected {location:?}");
        let [x, y, _] = self.vm.store.rotator_of(part, Actor::Rotation).axes();
        for (axis, expected) in [(x, forward), (y, right)] {
            assert!((axis - expected.into()).size() < 0.01, "{axis:?} expected {expected:?}");
        }
    }
}

#[test]
fn canvas_effects_follow_the_controller_the_camera_callback_leaves_on_the_viewport() {
    const NEITHER: (i32, i32) = (SPRITELESS, ACTORS);
    const BOTH: (i32, i32) = (LIT, ACTORS | PARTICLES);
    let mut scene = Scene::new("canvas-effect-modes");
    let Scene { base, texture, canvas, screen, player, other, camera, .. } = scene;
    let [icon, emitter] = [(ACTOR, EDrawType::Sprite), (EMITTER, EDrawType::Particle)].map(|(class, draw_type)| scene.attach(base, class, draw_type));
    let mut expected = Vec::new();
    for (viewport, next, other_modes, replacement, wireframe, sprites, shown) in [
        (Some(screen), BOTH, NEITHER, Some(player), false, true, Some(true)),
        (Some(screen), NEITHER, BOTH, Some(player), false, false, Some(false)),
        (Some(screen), (SPRITELESS, ACTORS | PARTICLES), NEITHER, Some(player), false, false, Some(true)),
        (Some(screen), NEITHER, BOTH, Some(player), true, true, Some(false)),
        (Some(screen), BOTH, NEITHER, Some(other), false, false, Some(false)),
        (Some(screen), NEITHER, BOTH, Some(other), false, true, Some(true)),
        (Some(screen), NEITHER, NEITHER, None, false, true, None),
        (None, NEITHER, NEITHER, Some(player), false, true, None),
    ] {
        let store = &mut scene.vm.store;
        assert!(store.set(canvas, Canvas::Viewport, Value::Object(viewport)));
        assert!(store.set(player, REPLACEMENT, Value::Object(replacement)));
        assert!(store.set(player, NEXT_MODE, Value::Int(next.0)));
        assert!(store.set(player, NEXT_FLAGS, Value::Int(next.1)));
        for root in [base, icon, emitter] {
            let store = &mut scene.vm.store;
            assert!(store.set(screen, Player::Actor, object(player)));
            for (controller, (mode, flags)) in [(player, other_modes), (other, other_modes), (camera, NEITHER)] {
                assert!(store.set(controller, PlayerController::RendMap, Value::Int(mode)));
                assert!(store.set(controller, PlayerController::ShowFlags, Value::Int(flags)));
            }
            scene.draw(root, &[Value::Bool(wireframe)]);
            let left = if viewport.is_some() { next } else { other_modes };
            for (controller, modes) in [(player, left), (other, other_modes), (camera, NEITHER)] {
                let kept = [PlayerController::RendMap, PlayerController::ShowFlags].map(|field| scene.vm.store.read_or(controller, field, -1));
                assert_eq!(kept, <[i32; 2]>::from(modes));
            }
        }
        let sprite = sprites.then_some(CanvasEffect::Sprite { texture, style: Some(ERenderStyle::Normal) });
        let particle = Some(CanvasEffect::Particle { shown });
        expected.extend([(base, None), (icon, sprite), (emitter, particle), (icon, sprite), (emitter, particle)]);
    }
    let samples = scene.vm.take_canvas_actors();
    assert_eq!(samples.iter().map(|sample| (sample.actor, sample.effect)).collect::<Vec<_>>(), expected);
    assert!(samples.iter().all(|sample| sample.model.is_some() == (sample.actor == base)));
}

#[test]
fn each_actor_drawn_carries_its_own_level_time_when_the_draw_returns() {
    const UNDRAWN: f32 = 0.25;
    let mut scene = Scene::new("canvas-render-times");
    let Scene { base, canvas, screen, player, .. } = scene;
    let icon = scene.attach(base, ACTOR, EDrawType::Sprite);
    let limb = scene.attach(base, ACTOR, EDrawType::Mesh);
    let smoke = scene.attach(base, EMITTER, EDrawType::Particle);
    let [empty, hidden, unresolved] = [(); 3].map(|()| scene.attach(base, ACTOR, EDrawType::Sprite));
    let tip = scene.attach(limb, ACTOR, EDrawType::Sprite);
    let all = [base, icon, limb, smoke, empty, tip, hidden, unresolved];
    let level_class = scene.vm.find_class(PACKAGE, LEVEL).unwrap();
    let [main, entry] = [(); 2].map(|()| scene.vm.new_object(level_class, None));
    let missing = scene.vm.intern(MISSING_SOCKET);
    scene.vm.level = Some(main);
    let store = &mut scene.vm.store;
    assert!(store.set(empty, Actor::DrawType, Value::Byte(DT_NONE)));
    assert!(store.set(hidden, Actor::bHidden, Value::Bool(true)));
    assert!(store.set(unresolved, Actor::AttachmentBone, Value::Name(missing)));
    assert!(store.set(screen, Player::Actor, object(player)));
    scene.set_flags(ACTORS);
    scene.draw(base, &[]);
    scene.vm.take_canvas_actors();
    for actor in all {
        assert!(scene.vm.store.set(actor, Actor::LastRenderTime, Value::Float(UNDRAWN)));
    }
    for (root, [main_time, entry_time], [base_level, smoke_level], expected) in [
        (Some(base), [8.0, 3.0], [main, entry], [8.0, 8.0, 8.0, 3.0, 8.0, 8.0, UNDRAWN, UNDRAWN]),
        (Some(hidden), [9.0, 4.0], [main, entry], [8.0, 8.0, 8.0, 3.0, 8.0, 8.0, 9.0, UNDRAWN]),
        (None, [10.0, 5.0], [main, entry], [8.0, 8.0, 8.0, 3.0, 8.0, 8.0, 9.0, UNDRAWN]),
        (Some(smoke), [11.0, 6.0], [main, entry], [8.0, 8.0, 8.0, 6.0, 8.0, 8.0, 9.0, UNDRAWN]),
        (Some(base), [12.0, 7.0], [entry, main], [7.0, 12.0, 12.0, 12.0, 12.0, 12.0, 9.0, UNDRAWN]),
    ] {
        let store = &mut scene.vm.store;
        for (level, time) in [(main, main_time), (entry, entry_time)] {
            assert!(store.set(level, LevelInfo::TimeSeconds, Value::Float(time)));
        }
        for (actor, level) in [(base, base_level), (smoke, smoke_level)] {
            assert!(store.set(actor, Actor::Level, object(level)));
        }
        store.next_stamp();
        let stamps = |scene: &Scene| all.map(|actor| scene.vm.store.object(actor)).map(|actor| (actor.written(), actor.drawn()));
        let before = stamps(&scene);
        scene.vm.call_native(DRAW_ACTOR, Some(canvas), &mut [Value::Object(root)]).unwrap();
        assert_eq!(all.map(|actor| scene.vm.store.read_or(actor, Actor::LastRenderTime, 0.0)), expected, "main time {main_time}");
        assert_eq!(stamps(&scene), before);
    }
    let samples = scene.vm.take_canvas_actors();
    let suppressed = Some(CanvasEffect::Particle { shown: Some(false) });
    assert_eq!(samples.iter().filter(|sample| sample.actor == smoke).map(|sample| sample.effect).collect::<Vec<_>>(), [suppressed; 3]);
}

#[test]
fn show_flags_filter_the_parts_on_bones_but_never_the_actor_drawn() {
    const FLUIDS: i32 = SHOW_FLUID.cast_signed();
    let mut scene = Scene::new("canvas-show-flags");
    let base = scene.base;
    let fixed = scene.vm.stub("Meshes.Fixed", crate::bones::STATIC_MESH);
    let parts = [
        (ACTOR, EDrawType::Sprite, None, ACTORS),
        (ACTOR, EDrawType::Mesh, None, ACTORS),
        (ACTOR, EDrawType::Sprite, Some(fixed), ACTORS | MESHES),
        (ACTOR, EDrawType::StaticMesh, Some(fixed), MESHES),
        (ACTOR, EDrawType::StaticMesh, None, 0),
        (ACTOR, EDrawType::AntiPortal, None, 0),
        (BRUSH, EDrawType::Sprite, None, 0),
        (BRUSH, EDrawType::Sprite, Some(fixed), MESHES),
        (PLACED_MESH, EDrawType::Sprite, None, 0),
        (PLACED_MESH, EDrawType::StaticMesh, Some(fixed), MESHES),
        (POINT, EDrawType::StaticMesh, Some(fixed), ACTORS),
        (FLUID, EDrawType::Sprite, None, ACTORS | FLUIDS),
        (FLUID, EDrawType::AntiPortal, None, FLUIDS),
    ].map(|(class, draw_type, static_mesh, needs)| {
        let part = scene.attach(base, class, draw_type);
        assert!(scene.vm.store.set(part, Actor::StaticMesh, Value::Object(static_mesh)));
        (part, needs)
    });
    let visible = |flags: i32| std::iter::once(base).chain(parts.iter().filter(|(_, needs)| flags & needs == *needs).map(|&(part, _)| part)).collect::<Vec<_>>();
    let all = ACTORS | MESHES | FLUIDS;
    for flags in [all, MESHES | FLUIDS, ACTORS | FLUIDS, ACTORS | MESHES, ACTORS, MESHES, FLUIDS, 0] {
        scene.set_flags(flags);
        assert_eq!(scene.drawn(base), visible(flags), "flags {flags:#x}");
    }
    for (part, _) in parts {
        assert_eq!(scene.drawn(part), [part]);
    }

    scene.set_flags(all);
    scene.draw(base, &[]);
    for sample in scene.vm.take_canvas_actors() {
        let drawn = match scene.vm.draw_type_of(sample.actor) {
            Some(EDrawType::Mesh) => Some(scene.mesh),
            Some(EDrawType::StaticMesh) => scene.vm.store.read_or(sample.actor, Actor::StaticMesh, None),
            _ => None,
        };
        assert_eq!(sample.model.map(|model| model.mesh), drawn);
    }

    let plain = parts[0].0;
    assert!(scene.vm.store.set(scene.screen, Player::Actor, object(plain)));
    scene.draw(base, &[]);
    assert!(scene.vm.store.set(scene.canvas, Canvas::Viewport, Value::Object(None)));
    scene.draw(base, &[]);
    let unfiltered: Vec<_> = scene.vm.take_canvas_actors().iter().map(|sample| sample.actor).collect();
    assert_eq!(unfiltered, [visible(all), visible(all)].concat());
}

#[test]
fn a_part_hidden_from_its_owner_follows_the_behind_view_of_the_controller_left_on_the_viewport() {
    let mut scene = Scene::new("canvas-behind-view");
    let Scene { base, player, other, camera, .. } = scene;
    let part = scene.attach(base, ACTOR, EDrawType::Sprite);
    assert!(scene.vm.store.set(part, Actor::Owner, object(camera)));
    assert!(scene.vm.store.set(part, Actor::bOwnerNoSee, Value::Bool(true)));
    scene.set_flags(ACTORS);
    assert!(scene.vm.store.set(other, PlayerController::ShowFlags, Value::Int(ACTORS)));
    for (replacement, player_behind, other_behind, visible) in [
        (player, true, false, true),
        (player, false, true, false),
        (other, false, true, true),
        (other, true, false, false),
    ] {
        assert!(scene.vm.store.set(player, REPLACEMENT, object(replacement)));
        assert!(scene.vm.store.set(player, NEXT_BEHIND, Value::Bool(player_behind)));
        for (controller, behind) in [(other, other_behind), (camera, !visible)] {
            assert!(scene.vm.store.set(controller, PlayerController::bBehindView, Value::Bool(behind)));
        }
        for (root, expected) in [(base, if visible { vec![base, part] } else { vec![base] }), (part, vec![part])] {
            assert!(scene.vm.store.set(player, PlayerController::bBehindView, Value::Bool(!player_behind)));
            assert_eq!(scene.drawn(root), expected);
        }
    }
}

#[test]
fn an_attached_corona_is_cleared_for_good_once_the_flags_let_it_through() {
    let mut scene = Scene::new("canvas-coronas");
    let Scene { base, mesh, texture, player, camera, .. } = scene;
    let limb = scene.attach(base, ACTOR, EDrawType::Mesh);
    let flare = scene.attach(base, ACTOR, EDrawType::Sprite);
    let panel = scene.attach(base, ACTOR, EDrawType::Sprite);
    let tip = scene.attach(limb, ACTOR, EDrawType::Sprite);
    let unresolved = scene.attach(base, ACTOR, EDrawType::Sprite);
    let missing = scene.vm.intern(MISSING_SOCKET);
    assert!(scene.vm.store.set(unresolved, Actor::AttachmentBone, Value::Name(missing)));
    let fixed = scene.vm.stub("Meshes.Fixed", crate::bones::STATIC_MESH);
    let store = &mut scene.vm.store;
    for corona in [limb, flare, panel, unresolved] {
        assert!(store.set(corona, Actor::bCorona, Value::Bool(true)));
    }
    assert!(store.set(panel, Actor::StaticMesh, object(fixed)));
    assert!(store.set(flare, Actor::Owner, object(camera)));
    assert!(store.set(flare, Actor::bOwnerNoSee, Value::Bool(true)));
    assert!(store.set(flare, Actor::bHidden, Value::Bool(true)));
    assert!(store.set(flare, Actor::CullDistance, Value::Float(1.0)));
    assert!(store.set(flare, Actor::Location, Value::Vector([500.0, 0.0, 0.0].into())));
    let sprite = Some(CanvasEffect::Sprite { texture, style: Some(ERenderStyle::Normal) });
    let look = |scene: &mut Scene, flags, root| {
        scene.set_flags(flags);
        assert!(scene.vm.store.set(scene.screen, Player::Actor, object(scene.player)));
        scene.draw(root, &[]);
        scene.vm.take_canvas_actors().iter().map(|sample| (sample.actor, sample.model.as_ref().map(|model| model.mesh), sample.effect)).collect::<Vec<_>>()
    };
    let stored = |scene: &Scene| [limb, flare, panel].map(|corona| scene.vm.draw_type_of(corona));
    let original = [Some(EDrawType::Mesh), Some(EDrawType::Sprite), Some(EDrawType::Sprite)];

    assert_eq!(look(&mut scene, CULLED, base), [(base, Some(mesh), None)]);
    assert_eq!(look(&mut scene, 0, flare), [(flare, None, sprite)]);
    assert_eq!(look(&mut scene, ACTORS, limb), [(limb, Some(mesh), None), (tip, None, sprite)]);
    assert_eq!(stored(&scene), original);
    assert_eq!(scene.vm.draw_type_of(unresolved), Some(EDrawType::Sprite));

    let cleared = [(base, Some(mesh), None), (limb, None, None), (flare, None, None)];
    assert_eq!(look(&mut scene, ACTORS | CULLED, base), cleared);
    assert_eq!(stored(&scene), [None, None, original[2]]);
    assert_eq!(scene.vm.draw_type_of(unresolved), None, "filtering precedes socket lookup");
    assert_eq!(scene.vm.store.read_or(player, PlayerController::ViewTarget, None::<ObjectId>), None);
    assert_eq!(look(&mut scene, ACTORS, limb), [(limb, None, None)]);
    assert_eq!(look(&mut scene, ACTORS, flare), [(flare, None, None)]);
    assert_eq!(look(&mut scene, ACTORS, panel), [(panel, None, sprite)]);

    assert_eq!(look(&mut scene, ACTORS | MESHES, base), [&cleared[..], &[(panel, None, None)]].concat());
    assert_eq!(stored(&scene), [None; 3]);
}

#[test]
fn culling_needs_a_show_bit_and_measures_from_the_view_target_of_the_controller_left_on_the_viewport() {
    const LIMIT: f32 = 500.0;
    let mut scene = Scene::new("canvas-culling");
    let Scene { base, player, other, camera, .. } = scene;
    let volume_class = scene.vm.find_class(PACKAGE, VOLUME).unwrap();
    let actor_class = scene.vm.find_class(PACKAGE, ACTOR).unwrap();
    let target = scene.vm.new_object(actor_class, None);
    let [seen_tag, other_tag] = ["SeenTag", "OtherTag"].map(|name| Value::Name(scene.vm.intern(name)));
    let at = |x: f32| Value::Vector([x, 0.0, 0.0].into());
    for (viewer, x, tag) in [(target, 1000.0, &seen_tag), (camera, 0.0, &other_tag)] {
        let volume = scene.vm.new_object(volume_class, None);
        assert!(scene.vm.store.set(volume, PhysicsVolume::CullTag, Value::Array(vec![tag.clone()])));
        assert!(scene.vm.store.set(viewer, Actor::PhysicsVolume, object(volume)));
        assert!(scene.vm.store.set(viewer, Actor::Location, at(x)));
    }
    let [far, close, too_close, tagged, other_tagged] = [(0.0, LIMIT, None), (1000.0, LIMIT, None), (1000.0, -LIMIT, None), (0.0, 0.0, Some(&seen_tag)), (0.0, 0.0, Some(&other_tag))]
        .map(|(x, limit, tag)| {
            let part = scene.attach(base, ACTOR, EDrawType::Sprite);
            assert!(scene.vm.store.set(part, Actor::Location, at(x)));
            assert!(scene.vm.store.set(part, Actor::CullDistance, Value::Float(limit)));
            if let Some(tag) = tag {
                assert!(scene.vm.store.set(part, Actor::Tag, tag.clone()));
            }
            part
        });
    scene.vm.set_cull_view(Some(camera));
    let world = [far, close, too_close, tagged];
    assert_eq!(scene.vm.drawn_attachments(base, None), world);
    let all = [base, far, close, too_close, tagged, other_tagged];
    let culled = [base, close, other_tagged];
    let scatter = |scene: &mut Scene| {
        for (part, x) in [(far, 0.0), (close, 1000.0), (too_close, 1000.0)] {
            assert!(scene.vm.store.set(part, Actor::Location, at(x)));
        }
    };
    for (replacement, spare) in [(player, other), (other, player)] {
        assert!(scene.vm.store.set(player, REPLACEMENT, object(replacement)));
        assert!(scene.vm.store.set(replacement, PlayerController::ViewTarget, object(target)));
        assert!(scene.vm.store.set(spare, PlayerController::ViewTarget, object(camera)));
        for (bits, expected) in [(0, &all[..]), (0x0800, &culled), (0x2000, &culled), (CULLED, &culled)] {
            scene.set_flags(ACTORS | bits);
            assert!(scene.vm.store.set(other, PlayerController::ShowFlags, Value::Int(ACTORS | bits)));
            scatter(&mut scene);
            assert_eq!(scene.drawn(base), expected, "bits {bits:#x}");
            assert_eq!(scene.drawn(far), [far]);
        }
    }

    assert!(scene.vm.store.set(player, REPLACEMENT, object(player)));
    assert!(scene.vm.store.set(player, PlayerController::ViewTarget, Value::Object(None)));
    assert!(scene.vm.store.set(player, Controller::Pawn, object(target)));
    for (flags, root, expected, kept) in [
        (ACTORS, base, &all[..], None),
        (CULLED, base, &[base], None),
        (ACTORS | CULLED, far, &[far], None),
        (ACTORS | CULLED, base, &culled, Some(target)),
    ] {
        scene.set_flags(flags);
        scatter(&mut scene);
        assert_eq!(scene.drawn(root), expected);
        assert_eq!(scene.vm.store.read_or(player, PlayerController::ViewTarget, None), kept);
    }
    assert_eq!(scene.vm.drawn_attachments(base, None), world);
}

#[test]
fn a_part_that_draws_nothing_follows_its_socket_when_the_body_moves_turns_is_stretched_or_mirrored() {
    const OFFSET: [f32; 3] = [2.0, -5.0, -3.0];
    let mut scene = Scene::new("canvas-undrawn-part");
    let base = scene.base;
    let part = scene.attach(base, ACTOR, EDrawType::Sprite);
    assert!(scene.vm.store.set(part, Actor::DrawType, Value::Byte(DT_NONE)));
    scene.set_flags(ACTORS);
    for (body_x, body_yaw, stretch, offset, turn, location, forward, right) in [
        (10.0, 0, [1.0, 1.0, 1.0], [0.0, 5.0, 12.0], 0, [0.0, 6.0, 24.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]),
        (10.0, 0, [1.0, 1.0, 1.0], OFFSET, QUARTER, [20.0, 10.0, -6.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        (110.0, QUARTER, [1.0, 1.0, 1.0], [0.0, 5.0, 12.0], 0, [104.0, -10.0, 24.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        (10.0, 0, [1.0, 0.5, 1.5], OFFSET, QUARTER / 2, [15.0, 10.0, -9.0], [-0.4472, 0.8944, 0.0], [-0.8944, -0.4472, 0.0]),
        (10.0, 0, [-1.0, 1.0, 1.0], OFFSET, 0, [20.0, -10.0, -6.0], [0.0, -1.0, 0.0], [-1.0, 0.0, 0.0]),
        (10.0, 0, [1.0, -1.0, 1.0], OFFSET, 0, [0.0, 10.0, -6.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
    ] {
        let store = &mut scene.vm.store;
        assert!(store.set(base, Actor::Location, Value::Vector([body_x, 0.0, 0.0].into())));
        assert!(store.set(base, Actor::Rotation, Value::Rotator([0, body_yaw, 0].into())));
        assert!(store.set(base, Actor::DrawScale3D, Value::Vector(stretch.into())));
        scene.set_offset(part, offset, turn);
        assert_eq!(scene.drawn(base), [base, part]);
        scene.check_place(part, location, forward, right);
    }
}

#[test]
fn a_turned_bone_turns_the_offset_and_a_bone_scaled_to_nothing_swallows_it() {
    let mut scene = Scene::new("canvas-controlled-bone");
    let base = scene.base;
    let part = scene.attach(base, ACTOR, EDrawType::Sprite);
    let socket = Value::Name(scene.vm.intern(SOCKET));
    assert!(scene.vm.store.set(base, Actor::DrawScale3D, Value::Vector([1.0, 0.5, 1.5].into())));
    scene.set_offset(part, [2.0, -5.0, -3.0], 0);
    scene.set_flags(ACTORS);
    scene.vm.call_native("SetBoneRotation", Some(base), &mut [socket.clone(), Value::Rotator([0, QUARTER, 0].into()), Value::Int(0), Value::Float(1.0)]).unwrap();
    assert_eq!(scene.drawn(base), [base, part]);
    scene.check_place(part, [12.0, -4.0, -9.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);

    scene.vm.call_native("SetBoneScale", Some(base), &mut [Value::Int(0), Value::Float(0.0), socket]).unwrap();
    assert_eq!(scene.drawn(base), [base, part]);
    let at = scene.vm.store.vector(part, Actor::Location);
    assert!((at - Vector::new(10.0, 6.0, 0.0)).size() < 0.01, "{at:?}");
}

#[test]
fn parts_the_draw_leaves_out_keep_their_place() {
    let mut scene = Scene::new("canvas-left-out-parts");
    let base = scene.base;
    let [hidden, unresolved] = [(); 2].map(|()| scene.attach(base, ACTOR, EDrawType::Sprite));
    let missing = scene.vm.intern(MISSING_SOCKET);
    assert!(scene.vm.store.set(hidden, Actor::bHidden, Value::Bool(true)));
    assert!(scene.vm.store.set(unresolved, Actor::AttachmentBone, Value::Name(missing)));
    for part in [hidden, unresolved] {
        scene.set_offset(part, [0.0, 5.0, 12.0], QUARTER);
        assert!(scene.vm.store.set(part, Actor::Location, Value::Vector([1.0, 2.0, 3.0].into())));
    }
    scene.set_flags(ACTORS);
    assert_eq!(scene.drawn(base), [base]);
    scene.vm.place_on_bone(unresolved);
    for part in [hidden, unresolved] {
        scene.check_place(part, [1.0, 2.0, 3.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    }
}

#[test]
fn a_part_on_a_moved_part_is_placed_in_the_same_draw_and_drawn_parts_keep_their_samples() {
    const OFFSET: [f32; 3] = [0.0, 5.0, 12.0];
    let mut scene = Scene::new("canvas-nested-parts");
    let Scene { base, mesh, texture, .. } = scene;
    let limb = scene.attach(base, ACTOR, EDrawType::Mesh);
    let icon = scene.attach(base, ACTOR, EDrawType::Sprite);
    let tip = scene.attach(limb, ACTOR, EDrawType::Sprite);
    assert!(scene.vm.store.set(tip, Actor::DrawType, Value::Byte(DT_NONE)));
    assert!(scene.vm.store.set(limb, Actor::DrawScale, Value::Float(1.0)));
    assert!(scene.vm.store.set(limb, Actor::DrawScale3D, Value::Vector([1.0; 3].into())));
    for part in [icon, tip] {
        scene.set_offset(part, OFFSET, 0);
    }
    scene.set_flags(ACTORS);
    for x in [0.0, 100.0] {
        assert!(scene.vm.store.set(base, Actor::Location, Value::Vector([10.0 + x, 0.0, 0.0].into())));
        assert!(scene.vm.store.set(scene.screen, Player::Actor, object(scene.player)));
        scene.draw(base, &[]);
        scene.check_place(limb, [10.0 + x, 6.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]);
        scene.check_place(icon, [x, 6.0, 24.0],[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]);
        scene.check_place(tip, [7.0 + x, 1.0, 12.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);

        let samples = scene.vm.take_canvas_actors();
        let looks: Vec<_> = samples.iter().map(|sample| (sample.actor, sample.model.as_ref().map(|model| model.mesh), sample.effect)).collect();
        let sprite = Some(CanvasEffect::Sprite { texture, style: Some(ERenderStyle::Normal) });
        assert_eq!(looks, [(base, Some(mesh), None), (limb, Some(mesh), None), (icon, None, sprite), (tip, None, None)]);
        let parents: Vec<_> = samples.iter().filter_map(|sample| sample.parent.as_ref()).map(|parent| (parent.index, parent.relative_location)).collect();
        assert_eq!(parents, [(0, Vector::ZERO), (0, Vector::from(OFFSET)), (1, Vector::from(OFFSET))]);
    }
}

#[test]
fn a_socket_adds_its_own_place_on_the_stretched_bone_and_a_plain_bone_adds_none() {
    let coords = [[1.0, 2.0, 3.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let mut scene = Scene::new("canvas-socket-tag");
    Rig::set_socket(&mut scene.vm, scene.mesh, coords);
    let base = scene.base;
    let part = scene.attach(base, ACTOR, EDrawType::Sprite);
    scene.set_flags(ACTORS);
    assert!(scene.vm.store.set(base, Actor::DrawScale3D, Value::Vector([1.0, 0.5, 1.5].into())));
    scene.set_offset(part, [2.0, -5.0, -3.0], QUARTER);
    for (name, location, forward, right) in [
        ("Socket", [6.0, 18.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]),
        ("tip", [15.0, 10.0, -9.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
    ] {
        let bone = scene.vm.intern(name);
        assert!(scene.vm.store.set(part, Actor::AttachmentBone, Value::Name(bone)));
        assert_eq!(scene.drawn(base), [base, part]);
        scene.check_place(part, location, forward, right);
    }
}
