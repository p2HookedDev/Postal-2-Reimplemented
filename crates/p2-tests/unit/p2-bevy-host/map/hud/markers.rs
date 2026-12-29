use super::*;
use bevy::app::PostUpdate;
use bevy::camera::{Camera, CameraProjection, PerspectiveProjection};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::transform::components::GlobalTransform;
use p2_render::lighting::actor_light::ActorPlace;
use p2_render::world::components::OverlayLook;
use p2_render::world::view::SceneViewSystems;
use p2_script::flags::{CPF_OPTIONAL_PARM, CPF_OUT_PARM, CPF_PARM, CPF_RETURN_PARM, FUNC_EVENT};
use p2_test_package::{PackageBuilder, PropertyType as Ty, Script, token::Token};
use p2_unreal::{CanvasActorSample, PlayerView, Value, classes};

const ENGINE: &str = "Engine";
const PLAYER: &str = "PlayerController";
const ACTOR: &str = "Actor";
const SCREEN: &str = "MapScreen";
const MARKER: &str = "Marker";
const MESH: &str = "Map.Marker";
const PIXEL: &str = "Pixel";
const SHOWN_LOCATION: &str = "ShownLocation";
const SHOWN_ROTATION: &str = "ShownRotation";
const VIEW_READS: &str = "ViewReads";
const MAP_WIDTH: &str = "MapWidth";
const INC_INT: u16 = 163;
const SCALE_VECTOR: u16 = 212;
const ADD_VECTORS: u16 = 215;
const DRAW_ACTOR: u16 = 467;
const OPTIONAL: u32 = CPF_PARM | CPF_OPTIONAL_PARM;
const OUT: u32 = CPF_PARM | CPF_OUT_PARM;
const RETURN: u32 = CPF_PARM | CPF_RETURN_PARM;

type View = (Vector, Rotator);

const FRAMES: [(UVec2, UVec2); 2] = [(UVec2::new(1024, 768), UVec2::new(96, 40)), (UVec2::new(1280, 720), UVec2::new(32, 120))];
const FOVS: [f32; 2] = [70.0, 100.0];
const POINTS: [[f32; 2]; 3] = [[0.12, 0.81], [0.7, 0.23], [0.94, 0.64]];
const VIEWS: [[View; 2]; 2] = [
    [(Vector::new(120.0, -86.0, 34.0), Rotator::new(2100, 9000, 700)), (Vector::new(150.0, -60.0, 20.0), Rotator::new(-900, 14000, -350))],
    [(Vector::new(-210.0, 48.0, -96.0), Rotator::new(-3000, 40000, -1500)), (Vector::new(-180.0, 90.0, -70.0), Rotator::new(1200, 31000, 400))],
];
const CONTROLLER: View = (Vector::new(900.0, 700.0, -500.0), Rotator::new(6000, -12000, 3000));
const MARKER_ROTATION: Rotator = Rotator::new(500, 7000, 12000);
const MARKER_SCALE: Vector = Vector::new(0.5, 0.75, 1.25);
const CENTER: Vec3 = Vec3::new(256.0, -128.0, 512.0);
const MARKER_DEPTH: f32 = 10.0;
const DEPTH_TOLERANCE: f32 = 0.001;
const SCALE_TOLERANCE: f32 = 0.0001;
const PIXEL_TOLERANCE: f32 = 0.25;
const LENS_TOLERANCE: f32 = 0.0001;

#[derive(Clone, Copy, Debug)]
enum Fit {
    FourByThree,
    Stretched,
}

impl Fit {
    fn pixel(self, size: Vec2, [u, v]: [f32; 2]) -> Vec2 {
        let wide = match self {
            Self::FourByThree => size.y * 4.0 / 3.0,
            Self::Stretched => size.x,
        };
        Vec2::new((size.x - wide) / 2.0 + u * wide, v * size.y)
    }
}

struct MapScreen {
    vm: Vm<Arc<Loader>>,
    player: ObjectId,
    screen: ObjectId,
    marker: ObjectId,
}

fn call(receiver: Script, body: impl Fn(Script) -> Script) -> Script {
    let size = body(Script::new()).offset() as u16;
    body(receiver.word(size).byte(0))
}

impl MapScreen {
    fn package() -> PackageBuilder {
        let mut p = PackageBuilder::new(ENGINE);
        let vector = p.struct_type("Vector");
        for axis in ["X", "Y", "Z"] {
            p.property(vector, axis, Ty::Float, 0);
        }
        let rotator = p.struct_type("Rotator");
        for axis in ["Pitch", "Yaw", "Roll"] {
            p.property(rotator, axis, Ty::Int, 0);
        }
        let (vector, rotator) = (Ty::Struct(vector), Ty::Struct(rotator));
        let object = p.class("Object", None);
        let master = p.class("InteractionMaster", Some(object));
        let viewport = p.class("Player", Some(object));
        let controller = p.property(viewport, ACTOR, Ty::Object, 0);
        p.array_property(viewport, "LocalInteractions", Ty::Object, 0);
        p.property(viewport, "InteractionMaster", Ty::ObjectOf(master), 0);
        let actor = p.class(ACTOR, Some(object));
        let location = p.property(actor, "Location", vector, 0);
        p.property(actor, "Rotation", rotator, 0);
        for (name, ty) in [("DrawScale", Ty::Float), ("DrawScale3D", vector), ("DrawType", Ty::Byte), ("Mesh", Ty::Object), ("bUnlit", Ty::Bool)] {
            p.property(actor, name, ty, 0);
        }
        let player = p.class(PLAYER, Some(actor));
        for (name, ty) in [("myHUD", Ty::Object), ("ShowFlags", Ty::Int), ("FovAngle", Ty::Float)] {
            p.property(player, name, ty, 0);
        }
        let reads = p.property(player, VIEW_READS, Ty::Int, 0);
        let calc_view = p.function(player, "PlayerCalcView", FUNC_EVENT);
        p.property(calc_view, "ViewActor", Ty::Object, OUT);
        let mut code = Script::new().native(INC_INT).token(Token::InstanceVariable).object(reads).token(Token::EndFunctionParms);
        for (param, shown, ty) in [("ViewLocation", SHOWN_LOCATION, vector), ("ViewRotation", SHOWN_ROTATION, rotator)] {
            let shown = p.property(player, shown, ty, 0);
            let param = p.property(calc_view, param, ty, OUT);
            code = code.token(Token::Let).token(Token::LocalVariable).object(param).token(Token::InstanceVariable).object(shown);
        }
        p.script(calc_view, code.return_void());
        let canvas = p.class("Canvas", Some(object));
        p.property(canvas, "Viewport", Ty::Object, 0);
        let interaction = p.class("Interaction", Some(object));
        let owner = p.property(interaction, "ViewportOwner", Ty::Object, 0);
        let clip = p.property(canvas, "ClipX", Ty::Float, 0);

        let mut native = |owner, name: &str, index, params: &[(&str, Ty, u32)]| {
            let function = p.native_function(owner, name, index);
            for &(param, ty, flags) in params {
                p.property(function, param, ty, flags);
            }
            function
        };
        native(object, "AddAdd_PreInt", INC_INT, &[("A", Ty::Int, OUT), ("ReturnValue", Ty::Int, RETURN)]);
        native(object, "Multiply_VectorFloat", SCALE_VECTOR, &[("A", vector, CPF_PARM), ("B", Ty::Float, CPF_PARM), ("ReturnValue", vector, RETURN)]);
        native(object, "Add_VectorVector", ADD_VECTORS, &[("A", vector, CPF_PARM), ("B", vector, CPF_PARM), ("ReturnValue", vector, RETURN)]);
        native(canvas, "DrawActor", DRAW_ACTOR, &[
            ("A", Ty::Object, CPF_PARM), ("WireFrame", Ty::Bool, CPF_PARM), ("ClearZ", Ty::Bool, OPTIONAL), ("DisplayFOV", Ty::Float, OPTIONAL),
        ]);
        let to_world = native(interaction, "ScreenToWorld", 0, &[
            ("Point", vector, CPF_PARM), ("CameraLocation", vector, OPTIONAL), ("CameraRotation", rotator, OPTIONAL), ("ReturnValue", vector, RETURN),
        ]);

        let screen = p.class(SCREEN, Some(interaction));
        let [marker, pixel, near, eye, look] = [(MARKER, Ty::Object), (PIXEL, vector), ("Near", vector), ("Eye", vector), ("Look", rotator)]
            .map(|(name, ty)| p.property(screen, name, ty, 0));
        let width = p.property(screen, MAP_WIDTH, Ty::Float, 0);
        let view_actor = p.property(screen, "ViewTarget", Ty::Object, 0);
        let post = p.function(screen, "PostRender", 0);
        let target = p.property(post, "C", Ty::Object, CPF_PARM);
        let field = |s: Script, field| s.token(Token::InstanceVariable).object(field);
        let on_canvas = |s: Script| s.token(Token::Context).token(Token::LocalVariable).object(target);
        let read_camera = |s: Script| {
            let s = field(s.token(Token::FinalFunction).object(calc_view), view_actor);
            field(field(s, eye), look).token(Token::EndFunctionParms)
        };
        let draw = |s: Script| field(s.native(DRAW_ACTOR), marker).token(Token::False).token(Token::EndFunctionParms);

        let code = on_canvas(field(Script::new().token(Token::Let), width)).word(5).byte(4).token(Token::InstanceVariable).object(clip);
        let code = field(code.token(Token::Let), near).native(SCALE_VECTOR).token(Token::FinalFunction).object(to_world);
        let code = field(code, pixel).token(Token::Nothing).token(Token::Nothing).token(Token::EndFunctionParms)
            .token(Token::FloatConst).int(2.0_f32.to_bits() as i32).token(Token::EndFunctionParms);
        let code = call(code.token(Token::Context).context_field(owner, controller, 4), read_camera);
        let code = code.token(Token::Let).context_field(marker, location, 12).native(ADD_VECTORS);
        let code = field(field(code, near), eye).token(Token::EndFunctionParms);
        p.script(post, call(on_canvas(code), draw).return_void());

        let process = p.function(master, "Process_PostRender", FUNC_EVENT);
        let list = p.array_property(process, "InteractionArray", Ty::Object, CPF_PARM);
        let arg = p.property(process, "Canvas", Ty::Object, CPF_PARM);
        let first = Script::new().token(Token::Context).token(Token::DynArrayElement).token(Token::IntZero).token(Token::LocalVariable).object(list);
        let render = |s: Script| s.token(Token::FinalFunction).object(post).token(Token::LocalVariable).object(arg).token(Token::EndFunctionParms);
        p.script(process, call(first, render).return_void());
        p
    }

    fn setup() -> (Self, PlayWorld) {
        let dir = Self::package().write_to_temp("map-marker-overlay").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let loader = Arc::new(loader);
        let play = PlayWorld::new(Vm::new(Arc::clone(&loader)), Arc::clone(&loader), CENTER, None, Default::default());
        let mut vm = Vm::new(loader);
        vm.init_client().unwrap();
        let viewport = vm.viewport().unwrap();
        let [player, screen, marker, hud] = [PLAYER, SCREEN, ACTOR, ACTOR].map(|name| {
            let class = vm.find_class(ENGINE, name).unwrap();
            vm.new_object(class, None)
        });
        let mesh = vm.stub(MESH, p2_assets::SKELETAL_MESH_CLASS);
        let store = &mut vm.store;
        assert!(store.set(viewport, classes::Player::Actor, Value::Object(Some(player))));
        assert!(store.set(viewport, classes::Player::LocalInteractions, Value::Array(vec![Value::Object(Some(screen))])));
        assert!(store.set(player, classes::PlayerController::myHUD, Value::Object(Some(hud))));
        assert!(store.set(player, classes::PlayerController::ShowFlags, Value::Int(p2_unreal::SHOW_ACTORS as i32)));
        assert!(store.set(screen, classes::Interaction::ViewportOwner, Value::Object(Some(viewport))));
        assert!(store.set(screen, MARKER, Value::Object(Some(marker))));
        assert!(store.set(marker, classes::Actor::DrawType, Value::Byte(p2_assets::EDrawType::Mesh as u8)));
        assert!(store.set(marker, classes::Actor::Mesh, Value::Object(Some(mesh))));
        assert!(store.set(marker, classes::Actor::bUnlit, Value::Bool(true)));
        assert!(store.set(marker, classes::Actor::Rotation, Value::Rotator(MARKER_ROTATION)));
        assert!(store.set(marker, classes::Actor::DrawScale3D, Value::Vector(MARKER_SCALE)));
        assert!(store.set(player, classes::Actor::Location, Value::Vector(CONTROLLER.0)));
        assert!(store.set(player, classes::Actor::Rotation, Value::Rotator(CONTROLLER.1)));
        (Self { vm, player, screen, marker }, play)
    }

    fn draw(&mut self, size: Vec2, fov: f32, (eye, look): View, pixel: Vec2) -> (CanvasItem, CanvasActorSample) {
        let store = &mut self.vm.store;
        assert!(store.set(self.player, VIEW_READS, Value::Int(0)));
        assert!(store.set(self.marker, classes::Actor::DrawScale, Value::Float(fov.powi(2) / 6400.0)));
        assert!(store.set(self.player, SHOWN_LOCATION, Value::Vector(eye)));
        assert!(store.set(self.player, SHOWN_ROTATION, Value::Rotator(look)));
        assert!(store.set(self.player, classes::Controller::FovAngle, Value::Float(fov)));
        assert!(store.set(self.screen, PIXEL, Value::Vector(Vector::new(pixel.x, pixel.y, 0.0))));
        let mut items = self.vm.render_hud(self.player, size.x, size.y).unwrap();
        assert_eq!(self.vm.store.get(self.player, VIEW_READS), Some(Value::Int(3)));
        assert_eq!(self.vm.store.get(self.screen, MAP_WIDTH), Some(Value::Float(size.x)));
        let mut taken = self.vm.take_canvas_actors();
        assert_eq!((items.len(), taken.len()), (1, 1));
        (items.remove(0), taken.remove(0))
    }

    fn host_draw(&self, item: &CanvasItem, taken: &CanvasActorSample, model: &Arc<CanvasMesh>) -> CanvasDraw {
        let &CanvasItem::Actor { actor, location, rotation, scale, fov, .. } = item else { panic!("{item:?}") };
        assert_eq!((actor, rotation, scale), (self.marker, MARKER_ROTATION, MARKER_SCALE * (fov.powi(2) / 6400.0)));
        assert_eq!((taken.actor, taken.location, taken.rotation, taken.scale), (actor, location, rotation, scale));
        assert!(taken.parent.is_none() && taken.effect.is_none());
        let drawn = taken.model.as_ref().expect("the VM samples the marker's mesh");
        assert_eq!(self.vm.store.object(drawn.mesh).path, model.path);
        assert_eq!((drawn.static_mesh, drawn.unlit, drawn.skins.len()), (model.static_mesh, model.unlit, model.skins.len()));
        let place = ActorPlace { location: taken.location, rotation: taken.rotation, glow: taken.glow };
        CanvasDraw { place, pre_pivot: taken.pre_pivot, ..sample(model, 0.0) }
    }
}

fn shown_pixel(world: &mut World, fov: f32) -> Vec2 {
    let (marker, slot) = world.query_filtered::<(&GlobalTransform, &RenderLayers), With<CanvasDrawn>>().single(world)
        .map(|(at, layers)| {
            let expected = Vec3::new(MARKER_SCALE.x, MARKER_SCALE.z, MARKER_SCALE.y) * (fov.powi(2) / 6400.0);
            let scale = at.to_scale_rotation_translation().0;
            assert!(scale.distance(expected) < SCALE_TOLERANCE, "marker scale {scale} instead of {expected}");
            (at.translation(), layers.clone())
        }).unwrap();
    let mut cameras = world.query::<(&Camera, &Projection, &GlobalTransform, &RenderLayers)>();
    let drawing: Vec<_> = cameras.iter(world).filter(|(camera, .., layers)| camera.is_active && layers.intersects(&slot)).collect();
    let [(camera, Projection::Perspective(lens), eye, _)] = drawing[..] else { panic!("{} cameras draw the marker", drawing.len()) };
    let viewport = camera.viewport.as_ref().unwrap();
    let size = viewport.physical_size.as_vec2();
    let lens = PerspectiveProjection { aspect_ratio: size.x / size.y, ..lens.clone() };
    let half_width = (lens.fov / 2.0).tan() * lens.aspect_ratio;
    assert!((half_width - (fov.to_radians() / 2.0).tan()).abs() < LENS_TOLERANCE, "the lens is not {fov} degrees wide");
    let clip = lens.get_clip_from_view() * eye.to_matrix().inverse() * marker.extend(1.0);
    assert!((clip.w - MARKER_DEPTH).abs() < DEPTH_TOLERANCE, "marker depth {}", clip.w);
    let inside = clip.x.abs() < clip.w && clip.y.abs() < clip.w && 0.0 < clip.z && clip.z < clip.w;
    assert!(inside, "the camera clips the marker: {clip}");
    viewport.physical_position.as_vec2() + Vec2::new(1.0 + clip.x / clip.w, 1.0 - clip.y / clip.w) / 2.0 * size
}

#[test]
fn a_map_marker_is_displayed_on_the_pixel_its_script_chose() {
    let (mut map, play) = MapScreen::setup();
    let mut app = load::tests::host();
    app.configure_sets(PostUpdate, SceneViewSystems::Overlays.after(MapSystems::Present))
        .add_systems(PostUpdate, present_canvas_actors.in_set(MapSystems::Present));
    app.update();
    let world = app.world_mut();
    let model = register_model(world, MESH);
    world.resource_mut::<Play>().set(Some(play));
    for ((size, offset), inset) in FRAMES.into_iter().flat_map(|frame| [(frame, 0.0), (frame, 80.0)]) {
        map.vm.set_hud_inset(inset);
        world.resource_mut::<MainView>().viewport = Some((offset, size));
        let size = size.as_vec2();
        for (fov, fit) in FOVS.into_iter().flat_map(|fov| [(fov, Fit::FourByThree), (fov, Fit::Stretched)]) {
            for (point, [drawn, held]) in POINTS.into_iter().flat_map(|point| VIEWS.map(|views| (point, views))) {
                let pixel = fit.pixel(size, point);
                let (item, taken) = map.draw(size, fov, drawn, pixel);
                let draw = map.host_draw(&item, &taken, &model);
                assert!(matches!(item, CanvasItem::Actor { fov: lens, view, .. } if lens == fov && view == Some(drawn)), "{item:?}");

                let (location, rotation) = held;
                let eye = SceneView::look_from(location, rotation, -CENTER);
                world.insert_resource(OverlayLook(Some(Transform::from_translation(eye.position).with_rotation(eye.rotation))));
                let mut play = world.resource_mut::<Play>();
                let play = play.world_mut().unwrap();
                play.set_hud_view(PlayerView { actor: None, location, rotation, behind: false, interpolating: false, cutscene: false, bob_time: 0.0 });
                play.show_canvas(vec![item], [((map.marker, 0), draw)].into_iter().collect());
                world.run_schedule(PostUpdate);

                let (expected, actual) = (offset.as_vec2() + pixel, shown_pixel(world, fov));
                assert!(actual.distance(expected) < PIXEL_TOLERANCE, "{size} at {fov} degrees, {fit:?} {point:?}: {actual} instead of {expected}");
            }
        }
    }
}
