use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;

use super::*;
use crate::world::components::SceneView;
use p2_host::settings::MODERN_GRAPHICS;

struct Wired {
    world: World,
    ramped: Handle<Image>,
    portal: Handle<Image>,
    ramp_camera: Entity,
    cameras: [Entity; 3],
}

fn wired(modern: &str, brightness: &str) -> Wired {
    let mut world = World::new();
    world.insert_resource(Settings::read(|query| match query {
        MODERN_GRAPHICS => modern.to_owned(),
        BRIGHTNESS => brightness.to_owned(),
        _ => String::new(),
    }));
    let mut images = Assets::<Image>::default();
    let ramped = images.add(Image::new_target_texture(1, 1, TextureFormat::Rgba8UnormSrgb, None));
    let portal = images.add(Image::new_target_texture(1, 1, TextureFormat::Rgba8UnormSrgb, None));
    let mut materials = Assets::<GammaMaterial>::default();
    let material = materials.add(GammaMaterial { ramp: Vec4::new(0.5, 0.5, 1.0, 0.0), scene: ramped.clone() });
    world.insert_resource(images);
    world.insert_resource(materials);
    let ramp_camera = world.spawn((Camera2d, Camera { is_active: false, ..Default::default() })).id();
    world.insert_resource(Gamma { image: ramped.clone(), material, camera: ramp_camera, ramp: None });
    world.spawn((Window::default(), PrimaryWindow));
    let portal_target = RenderTarget::Image(ImageRenderTarget { handle: portal.clone(), scale_factor: 1.0 });
    let cameras = [
        world.spawn((Camera3d::default(), SceneView::default())).id(),
        world.spawn((Camera3d::default(), CanvasLayer(0))).id(),
        world.spawn((Camera3d::default(), portal_target)).id(),
    ];
    Wired { world, ramped, portal, ramp_camera, cameras }
}

impl Wired {
    fn apply(&mut self) -> ([Option<Handle<Image>>; 3], bool) {
        self.world.run_system_once(apply).expect("runs");
        let targets = self.cameras.map(|camera| match self.world.get::<RenderTarget>(camera) {
            Some(RenderTarget::Image(image)) => Some(image.handle.clone()),
            _ => None,
        });
        (targets, self.world.get::<Camera>(self.ramp_camera).is_some_and(|camera| camera.is_active))
    }
}

#[test]
fn the_hud_camera_ramps_the_finished_frame_so_no_camera_is_retargeted() {
    for modern in ["False", "True"] {
        for (brightness, ramp) in [("", None), ("0.7", Some(HudRamp { ramp: Vec4::new(0.7, 0.5, 1.0, 0.0) }))] {
            let mut wired = wired(modern, brightness);
            let hud = wired.world.spawn((Camera3d::default(), HudCamera)).id();
            let (targets, ramp_camera_on) = wired.apply();
            assert_eq!((targets, ramp_camera_on), ([None, None, Some(wired.portal.clone())], false));
            assert_eq!(wired.world.get::<HudRamp>(hud).copied(), ramp);
        }
    }
}

#[test]
fn without_a_hud_camera_the_world_draws_into_the_ramp_image_only_while_it_is_on() {
    let mut off = wired("True", "");
    assert_eq!(off.apply(), ([None, None, Some(off.portal.clone())], false));
    let mut on = wired("True", "0.7");
    let ramped = Some(on.ramped.clone());
    assert_eq!(on.apply(), ([ramped.clone(), ramped, Some(on.portal.clone())], true));
}

#[test]
fn the_world_and_the_hud_take_the_ramp_from_one_function() {
    let module = naga::front::wgsl::parse_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/gamma.wgsl"))).expect("parses");
    let ramp = module.functions.iter().find(|(_, function)| function.name.as_deref() == Some("ramp")).map(|(handle, _)| handle).expect("a ramp function");
    for entry in ["fragment", "hud_fragment"] {
        let point = module.entry_points.iter().find(|point| point.name == entry).expect("an entry point");
        let calls_ramp = point.function.body.iter().any(|statement| matches!(statement, naga::Statement::Call { function, .. } if *function == ramp));
        assert!(calls_ramp, "{entry}");
    }
}

#[test]
fn gamma_shader_is_valid_wgsl() {
    let module = naga::front::wgsl::parse_str(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/gamma.wgsl"))).expect("parses");
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .expect("validates");
}

#[test]
fn rust_structs_match_the_shader_structs() {
    use crate::gpu::shader_layouts::shader_layout;
    shader_layout!(HudRamp as "Params" in FILE, { ramp });
}
