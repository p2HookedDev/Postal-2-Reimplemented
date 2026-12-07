mod common;

use bevy::app::PluginGroup;
use std::sync::{Arc, Mutex};

use bevy::app::App;
use bevy::asset::{Assets, RenderAssetUsages};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::camera::{Camera, Camera3d, RenderTarget};
use bevy::color::Color;
use bevy::core_pipeline::prepass::DepthPrepass;
use bevy::ecs::observer::On;
use bevy::image::Image;
use bevy::mesh::{Indices, Mesh, Mesh3d, PrimitiveTopology};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::prelude::Transform;
use bevy::render::gpu_readback::{Readback, ReadbackComplete};
use bevy::render::occlusion_culling::OcclusionCulling;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::render::view::{DebandDither, Msaa, Tonemapping};
use p2_render::effects::particle_material::{ParticleMaterial, ParticlePlugin};

const SIZE: u32 = 64;

fn app() -> (App, Arc<Mutex<Vec<Vec<u8>>>>, bevy::asset::Handle<Image>) {
    let mut app = App::new();
    common::headless_renderer(&mut app);
    app.add_plugins((
        ParticlePlugin,
        p2_render::world::translucent_order::TranslucentOrderPlugin,
        p2_render::world::blended::BlendedPlugin,
        p2_render::world::lightmapped::LightmappedPlugin,
        p2_render::lighting::actor_light::ActorLightPlugin,
        p2_render::world::mesh_light::MeshLightPlugin,
    ));
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    let mut target = Image::new_target_texture(SIZE, SIZE, TextureFormat::Rgba8UnormSrgb, None);
    target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
    let target = world.resource_mut::<Assets<Image>>().add(target);
    let frames = Arc::new(Mutex::new(Vec::new()));
    let store = frames.clone();
    world.spawn(Readback::texture(target.clone())).observe(move |event: On<ReadbackComplete>| {
        store.lock().expect("lock").push(event.data.clone());
    });
    (app, frames, target)
}

fn quad(half: f32, z: f32) -> Mesh {
    common::quad(half, z, [1.0; 4])
}

fn red(frame: &[u8], x: u32, y: u32) -> u8 {
    frame[((y * SIZE + x) * 4) as usize]
}

fn frames_without_the_sprite(occlusion: bool) -> (usize, usize) {
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    let mut camera = world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.into()),
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
        DepthPrepass,
    ));
    if occlusion {
        camera.insert(OcclusionCulling);
    }
    let camera = camera.id();
    let wall_mesh = world.resource_mut::<Assets<Mesh>>().add(quad(100.0, -20.0));
    let wall = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color: Color::srgb(0.25, 0.25, 0.25),
        unlit: true,
        ..Default::default()
    });
    world.spawn((Mesh3d(wall_mesh), MeshMaterial3d(wall), Transform::default()));
    let texel = Image::new_fill(
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[255, 255, 255, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    let texture = world.resource_mut::<Assets<Image>>().add(texel);
    let props = p2_particles::EmitterProperties { draw_style: p2_particles::DrawStyle::Translucent, ..Default::default() };
    let material = world.resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::new(texture, &props));
    let sprite = world.resource_mut::<Assets<Mesh>>().add(quad(1.0, -5.0));
    world.spawn((Mesh3d(sprite.clone()), MeshMaterial3d(material), Transform::default(), NoFrustumCulling));
    let mut first = None;
    for frame in 0..600 {
        if let Some(mut mesh) = app.world_mut().resource_mut::<Assets<Mesh>>().get_mut(&sprite) {
            *mesh = quad(1.0 + (frame % 3) as f32 * 0.05, -5.0);
        }
        if let Some(mut transform) = app.world_mut().get_mut::<Transform>(camera) {
            transform.rotation = bevy::math::Quat::from_rotation_y(((frame % 20) as f32 - 10.0) * 0.002);
        }
        app.update();
        let shown = frames.lock().expect("lock").iter().position(|f| red(f, SIZE / 2, SIZE / 2) > 200);
        if first.is_none() && shown.is_some() {
            first = shown;
        }
        if first.is_some_and(|first| frames.lock().expect("lock").len() > first + 120) {
            break;
        }
    }
    let first = first.expect("the sprite never showed");
    let frames = frames.lock().expect("lock");
    let after = &frames[first..];
    (after.iter().filter(|f| red(f, SIZE / 2, SIZE / 2) <= 200).count(), after.len())
}

mod monday {
    use super::*;
    use std::path::Path;
    use std::time::Duration;

    use bevy::app::{PostUpdate, Update};
    use bevy::ecs::prelude::{IntoScheduleConfigs, Local, Res, ResMut};
    use bevy::math::UVec2;
    use bevy::time::TimeUpdateStrategy;
    use p2_bevy_host::animation::AnimationPlugin;
    use p2_bevy_host::map::{MapPresentPlugin, MapSystems, SceneTargets, Session, SpawnedActors};
    use p2_render::world::view::{MainView, SceneView};
    use p2_bevy_host::play::{Play, PlayPlugin, PlaySystems, PlayerInput};

    pub(crate) const W: u32 = 640;
    pub(crate) const H: u32 = 360;

    pub(crate) struct Run {
        pub frames: Vec<Vec<u8>>,
        pub cameras: Vec<Transform>,
    }

    pub(crate) fn run(occlusion: bool, warmup: usize, count: usize, turn: f32) -> Option<Run> {
        run_with(occlusion, warmup, count, |_| (Vec::new(), [turn, 0.0]))
    }

    fn host<M>(size: UVec2, settings: p2_host::settings::Settings, look: impl bevy::app::Plugins<M>) -> Option<(App, bevy::asset::Handle<Image>)> {
        host_map(size, settings, look, Path::new("Maps").join("Suburbs-3.fuk"))
    }

    fn host_map<M>(size: UVec2, settings: p2_host::settings::Settings, look: impl bevy::app::Plugins<M>, map: std::path::PathBuf) -> Option<(App, bevy::asset::Handle<Image>)> {
        let root = common::game_dir()?;
        let mut app = App::new();
        common::headless_renderer(&mut app);
        app.add_plugins((p2_render::P2RenderPlugins.build().disable::<p2_render::post::gamma::GammaPlugin>().disable::<p2_render::modern::ModernGraphicsPlugin>(), PlayPlugin, AnimationPlugin, p2_bevy_host::FrameOrderPlugin, MapPresentPlugin, bevy::render::diagnostic::RenderDiagnosticsPlugin))
        .add_plugins(look)
        .insert_resource(settings)
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 60.0)))
        .insert_resource(Session::new(root).with_fixed_random())
        .add_systems(Update, (|mut play: ResMut<Play>| play.wait_for_tick()).before(PlaySystems::Tick))
        .add_systems(PostUpdate, (|spawned: Res<SpawnedActors>| {
            while spawned.building() {
                std::thread::yield_now();
            }
        })
        .before(MapSystems::Present))
        .add_systems(
            PostUpdate,
            (move |mut session: ResMut<Session>, mut t: SceneTargets, mut view: ResMut<MainView>, mut loaded: Local<bool>| {
                view.viewport = Some((UVec2::ZERO, size));
                t.play.set_canvas_size(size.as_vec2().to_array());
                if !std::mem::replace(&mut *loaded, true)
                    && let Err(error) = session.load_map(&map.display().to_string(), &mut t)
                {
                    eprintln!("LOAD ERROR {}: {error}", map.display());
                }
            })
            .in_set(PlaySystems::Present)
            .after(MapSystems::Present),
        );
        app.finish();
        app.cleanup();
        let world = app.world_mut();
        let mut target = Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
        target.texture_descriptor.usage |= TextureUsages::COPY_SRC;
        let target = world.resource_mut::<Assets<Image>>().add(target);
        world.resource_mut::<PlayerInput>().playing = true;
        Some((app, target))
    }

    fn first_frame(app: &mut App, target: &bevy::asset::Handle<Image>) {
        app.update();
        let world = app.world_mut();
        let cameras: Vec<_> = world.query_filtered::<bevy::ecs::entity::Entity, bevy::ecs::query::With<Camera3d>>().iter(world).collect();
        for camera in cameras {
            world.entity_mut(camera).insert(RenderTarget::Image(target.clone().into()));
        }
    }

    pub(crate) fn run_with(occlusion: bool, warmup: usize, count: usize, input: impl Fn(usize) -> (Vec<&'static str>, [f32; 2])) -> Option<Run> {
        let (mut app, target) = host(UVec2::new(W, H), p2_host::settings::Settings::default(), ())?;
        let world = app.world_mut();
        world.resource_mut::<MainView>().occlusion_culling = occlusion;
        let frames = Arc::new(Mutex::new(Vec::new()));
        let store = frames.clone();
        world.spawn(Readback::texture(target.clone())).observe(move |event: On<ReadbackComplete>| {
            store.lock().expect("lock").push(event.data.clone());
        });
        first_frame(&mut app, &target);
        for _ in 0..warmup {
            app.update();
        }
        let first = 1 + warmup;
        let mut placed = Vec::new();
        for frame in 0..count {
            let (held, mouse) = input(frame);
            let mut player = app.world_mut().resource_mut::<PlayerInput>();
            (player.held, player.mouse) = (held, mouse);
            app.update();
            let world = app.world_mut();
            let camera = world.query_filtered::<&Transform, bevy::ecs::query::With<SceneView>>().iter(world).next().copied();
            placed.push(camera.unwrap_or_default());
        }
        let mut player = app.world_mut().resource_mut::<PlayerInput>();
        (player.held, player.mouse) = (Vec::new(), [0.0; 2]);
        for _ in 0..120 {
            if frames.lock().expect("lock").len() >= first + count {
                break;
            }
            app.update();
        }
        let world = app.world_mut();
        let culling = world.query_filtered::<bevy::ecs::query::Has<OcclusionCulling>, bevy::ecs::query::With<SceneView>>().iter(world).any(|on| on);
        assert_eq!(culling, occlusion, "occlusion culling not as asked");
        let frames: Vec<Vec<u8>> = frames.lock().expect("lock").drain(..).skip(first).take(count).collect();
        assert_eq!(frames.len(), count, "frames read back");
        Some(Run { frames, cameras: placed })
    }

    fn pass_costs(app: &mut App, settle: usize, frames: usize) -> std::collections::BTreeMap<String, f64> {
        use bevy::diagnostic::DiagnosticsStore;
        let mut seen = std::time::Instant::now();
        let mut spent = std::collections::BTreeMap::new();
        for frame in 0..settle + frames {
            app.update();
            let store = app.world().resource::<DiagnosticsStore>();
            let now = std::time::Instant::now();
            for diagnostic in store.iter() {
                let Some(name) = diagnostic.path().as_str().strip_prefix("render/").and_then(|name| name.strip_suffix("/elapsed_gpu")) else { continue };
                let new: f64 = diagnostic.measurements().filter(|sample| sample.time > seen).map(|sample| sample.value).sum();
                if frame >= settle {
                    *spent.entry(name.to_owned()).or_insert(0.0) += new / frames as f64;
                }
            }
            seen = now;
        }
        spent
    }

    fn player_settings(changes: &[(&str, &str)]) -> Option<p2_host::settings::Settings> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../bin/debug/UserData").join(p2_host::settings::SETTINGS_FILE);
        let text = std::fs::read_to_string(path).ok()?;
        let value = |key: &str| {
            let changed = changes.iter().find(|(name, _)| *name == key).map(|&(_, value)| value.to_owned());
            changed.or_else(|| text.lines().filter_map(|line| line.split_once('=')).find(|(name, _)| name.trim().eq_ignore_ascii_case(key)).map(|(_, value)| value.trim().to_owned()))
        };
        Some(p2_host::settings::Settings::read(|query| query.rsplit(' ').next().and_then(value).unwrap_or_default()))
    }

    pub(crate) fn opaque_cost_by_row() -> Option<()> {
        const ROWS: [(&str, &str); 25] = [
            ("ModernGraphics", "False"),
            ("ModernSunShadows", "0"),
            ("ModernSunShadows", "1"),
            ("ModernSunShadows", "2"),
            ("ModernSunShadows", "3"),
            ("ModernShadowDistance", "1"),
            ("ModernLampShadows", "0"),
            ("ModernLampShadows", "2"),
            ("ModernLampSize", "1"),
            ("ModernContactShadows", "0"),
            ("ModernContactShadows", "1"),
            ("ModernAO", "0"),
            ("ModernIndirect", "1"),
            ("ModernReflections", "0"),
            ("ModernMaterials", "0"),
            ("ModernRelief", "False"),
            ("ModernSpecular", "False"),
            ("ModernTemporalAA", "False"),
            ("ModernBloom", "0"),
            ("ModernGodRays", "0"),
            ("ModernSoftParticles", "0"),
            ("ModernParticleLight", "False"),
            ("ModernFadeIn", "0"),
            ("ModernTerrainDetail", "False"),
            ("ModernDecalAging", "False"),
        ];
        let (mut app, target) = host(UVec2::new(2560, 1440), player_settings(&[])?, p2_render::modern::ModernGraphicsPlugin)?;
        app.world_mut().resource_mut::<MainView>().occlusion_culling = true;
        first_frame(&mut app, &target);
        let cost = |app: &mut App, changes: &[(&str, &str)], settle: usize, frames: usize| {
            app.insert_resource(player_settings(changes).expect("the settings file"));
            let costs = pass_costs(app, settle, frames);
            (costs.get("main_opaque_pass_3d").copied().unwrap_or(0.0), costs.values().sum::<f64>())
        };
        cost(&mut app, &[], 240, 1);
        for row in ROWS {
            cost(&mut app, &[row], 60, 1);
        }
        for (row, off) in ROWS {
            let before = cost(&mut app, &[], 90, 60);
            let with = cost(&mut app, &[(row, off)], 90, 60);
            let after = cost(&mut app, &[], 90, 60);
            let base = ((before.0 + after.0) / 2.0, (before.1 + after.1) / 2.0);
            eprintln!("COST {:28} opaque {:+.2} all {:+.2} | as set {:.2} and {:.2}, row {:.2}; all {:.2}", format!("{row}={off}"), with.0 - base.0, with.1 - base.1, before.0, after.0, with.0, base.1);
        }
        Some(())
    }

    pub(crate) fn blood_picture(size: UVec2, close: bool) -> Option<Vec<u8>> {
        use p2_math::{Rotator, Vector};
        use p2_render::world::frame_facts::FrameFacts;
        use p2_render::world::level_collision::LevelCollision;
        use p2_unreal::Value;
        let (mut app, target) = host(size, player_settings(&[])?, p2_render::modern::ModernGraphicsPlugin)?;
        app.world_mut().resource_mut::<MainView>().occlusion_culling = true;
        let latest = Arc::new(Mutex::new(Vec::new()));
        let store = latest.clone();
        app.world_mut().spawn(Readback::texture(target.clone())).observe(move |event: On<ReadbackComplete>| {
            store.lock().expect("lock").clone_from(&event.data);
        });
        first_frame(&mut app, &target);
        for frame in 0..660 {
            let down_from = if close { 520 } else { 620 };
            app.world_mut().resource_mut::<PlayerInput>().mouse = if frame >= down_from { [0.0, -3.0] } else { [0.0; 2] };
            app.update();
        }
        app.world_mut().resource_mut::<PlayerInput>().mouse = [0.0; 2];
        let world = app.world_mut();
        let camera = world.query_filtered::<&Transform, bevy::ecs::query::With<SceneView>>().iter(world).next().copied()?;
        let origin = world.resource::<FrameFacts>().origin;
        let unreal = |at: bevy::math::Vec3| Vector::from(p2_bevy_assets::to_bevy(at - origin));
        let forward = camera.rotation * bevy::math::Vec3::NEG_Z;
        let flat = bevy::math::Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero();
        let side = bevy::math::Vec3::new(-flat.z, 0.0, flat.x);
        let floor_at = |world: &bevy::ecs::world::World, along: f32, across: f32| {
            let above = unreal(camera.translation + flat * along + side * across);
            let collision = world.resource::<LevelCollision>().0.clone()?;
            collision.first_hit(above, above - Vector::new(0.0, 0.0, 400.0)).map(|hit| hit.location)
        };
        let (puddle, splat, spout, shaded) = if close {
            (floor_at(world, 45.0, -12.0)?, floor_at(world, 50.0, 25.0)?, floor_at(world, 40.0, 10.0)?, floor_at(world, 60.0, 8.0)?)
        } else {
            (floor_at(world, 150.0, -40.0)?, floor_at(world, 140.0, 45.0)?, floor_at(world, 110.0, 0.0)?, floor_at(world, 90.0, -110.0)?)
        };
        let mut play = world.resource_mut::<Play>();
        play.world_mut()?.with_vm(|vm| {
            let mut put = |package: &str, name: &str, at: Vector, rotation: Rotator| {
                let class = vm.find_class(package, name).unwrap_or_else(|error| panic!("{package}.{name}: {error}"));
                let made = vm.spawn(class, None, [Some(Value::Vector(at)), Some(Value::Rotator(rotation))]).ok().flatten();
                eprintln!("SPAWN {package}.{name} at {at:?}: {made:?}");
                made.map(|made| (made, class))
            };
            put("FX", "BloodPuddle", puddle + Vector::new(0.0, 0.0, 1.0), Rotator::ZERO);
            put("FX", "BloodPuddle", shaded + Vector::new(0.0, 0.0, 1.0), Rotator::ZERO);
            put("Postal2Game", "BloodMachinegunSplatMaker", splat + Vector::new(0.0, 0.0, 10.0), Rotator { pitch: 16384, yaw: 0, roll: 0 });
            if close {
                for (x, y) in [(0.0, 0.0), (18.0, 6.0), (-16.0, 10.0), (6.0, -18.0), (-10.0, -14.0), (26.0, -10.0)] {
                    put("Postal2Game", "BloodMachinegunSplatMaker", puddle + Vector::new(x, y, 10.0), Rotator { pitch: 16384, yaw: 0, roll: 0 });
                }
            }
            let neck = spout + Vector::new(0.0, 0.0, 45.0);
            if let Some((made, class)) = put("BasePeople", "BloodSpoutFeeder", neck, Rotator::ZERO) {
                let start = vm.find_function(class, "SetStartSpeeds").ok().flatten().expect("SetStartSpeeds");
                eprintln!("CALL SetStartSpeeds: {:?}", vm.call(&start, Some(made), class, [Value::Float(100.0), Value::Float(10.0), Value::Vector(Vector::ZERO)]));
                let aim = vm.find_function(class, "SetDir").ok().flatten().expect("SetDir");
                let way = Vector::new(0.0, 0.0, -1.0);
                eprintln!("CALL SetDir: {:?}", vm.call(&aim, Some(made), class, [Value::Vector(neck), Value::Vector(way), Value::Float(0.0), Value::Bool(true)]));
            }
        })?;
        for _ in 0..240 {
            app.update();
        }
        let frame = latest.lock().expect("lock").clone();
        (frame.len() == (size.x * size.y * 4) as usize).then_some(frame)
    }

    fn fight_scene(size: UVec2, pile: bool) -> Option<(App, f64, bevy::asset::Handle<Image>)> {
        use bevy::ecs::query::With;
        use p2_math::{Rotator, Vector};
        use p2_render::world::frame_facts::FrameFacts;
        use p2_render::world::level_collision::LevelCollision;
        use p2_unreal::Value;
        let (mut app, target) = host(size, player_settings(&[])?, p2_render::modern::ModernGraphicsPlugin)?;
        app.world_mut().resource_mut::<MainView>().occlusion_culling = true;
        first_frame(&mut app, &target);
        for frame in 0..660 {
            app.world_mut().resource_mut::<PlayerInput>().mouse = if frame >= if pile { 560 } else { 630 } { [0.0, -2.0] } else { [0.0; 2] };
            app.update();
        }
        app.world_mut().resource_mut::<PlayerInput>().mouse = [0.0; 2];
        let calm = opaque_cost(&mut app);
        let world = app.world_mut();
        let camera = world.query_filtered::<&Transform, With<SceneView>>().iter(world).next().copied()?;
        let origin = world.resource::<FrameFacts>().origin;
        let collision = world.resource::<LevelCollision>().0.clone()?;
        let forward = camera.rotation * bevy::math::Vec3::NEG_Z;
        let flat = bevy::math::Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero();
        let side = bevy::math::Vec3::new(-flat.z, 0.0, flat.x);
        let mut spots = Vec::new();
        for i in 0..20 {
            for j in 0..15 {
                let (along, across) = if pile { (50.0 + 8.0 * i as f32, -56.0 + 8.0 * j as f32) } else { (80.0 + 36.0 * i as f32, -350.0 + 50.0 * j as f32) };
                let above = Vector::from(p2_bevy_assets::to_bevy(camera.translation + flat * along + side * across - origin));
                spots.extend(collision.first_hit(above, above - Vector::new(0.0, 0.0, 400.0)).map(|hit| hit.location));
            }
        }
        let mut play = world.resource_mut::<Play>();
        play.world_mut()?.with_vm(|vm| {
            let up = Rotator { pitch: 16384, yaw: 0, roll: 0 };
            let splat = vm.find_class("Postal2Game", "BloodMachinegunSplatMaker").expect("the splat maker");
            let puddle = vm.find_class("FX", "BloodPuddle").expect("the puddle");
            for (i, &at) in spots.iter().enumerate() {
                let _ = vm.spawn(splat, None, [Some(Value::Vector(at + Vector::new(0.0, 0.0, 10.0))), Some(Value::Rotator(up))]);
                if i % 37 == 0 {
                    let _ = vm.spawn(puddle, None, [Some(Value::Vector(at + Vector::new(0.0, 0.0, 1.0))), Some(Value::Rotator(Rotator::ZERO))]);
                }
            }
            if pile {
                return;
            }
            vm.find_class("BaseFX", "ShotgunDamage").expect("the shotgun's damage");
            let shot = Value::Object(Some(vm.stub("BaseFX.ShotgunDamage", "Class")));
            let me = vm.player().and_then(|controller| vm.store.read_or(controller, "Pawn", None));
            let person = vm.find_class("BasePeople", "Bystanders").expect("the bystanders");
            for (i, &floor) in spots.iter().step_by(25).enumerate() {
                let Ok(Some(body)) = vm.spawn(person, None, [Some(Value::Vector(floor + Vector::new(0.0, 0.0, 80.0))), Some(Value::Rotator(Rotator::ZERO))]) else { continue };
                let _ = vm.event(body, "SetupController", Vec::new());
                let push = Value::Vector(Vector::new(0.0, 0.0, 20_000.0));
                let _ = match i % 3 {
                    0 => vm.event(body, "ExplodeHead", [Value::Vector(Vector::ZERO), push.clone()]),
                    1 => vm.event(body, "BlowOffHeadAndLimbs", [Value::Object(me), push.clone(), Value::Int(0)]),
                    _ => Ok(()),
                };
                let at = vm.store.vector(body, "Location");
                let _ = vm.event(body, "TakeDamage", [Value::Int(1000), Value::Object(me), Value::Vector(at), push, shot.clone()]);
            }
            let fire_at = spots[spots.len() / 2] + Vector::new(0.0, 0.0, 10.0);
            for name in ["SizeableWoof", "FireSizeableEmitter", "TrailingFireEmitter"] {
                let class = vm.find_class("FX", name).unwrap_or_else(|error| panic!("FX.{name}: {error}"));
                let made = vm.spawn(class, None, [Some(Value::Vector(fire_at)), Some(Value::Rotator(Rotator::ZERO))]).ok().flatten();
                if let (Some(made), "SizeableWoof") = (made, name) {
                    let _ = vm.event(made, "SetSize", [Value::Float(400.0)]);
                }
            }
        })?;
        for _ in 0..360 {
            app.update();
        }
        Some((app, calm, target))
    }

    fn opaque_cost(app: &mut App) -> f64 {
        let start = std::time::Instant::now();
        let costs = pass_costs(app, 90, 60);
        let frame = start.elapsed().as_secs_f64() * 1000.0 / 150.0;
        let tiles = app.world().get_resource::<p2_render::lighting::lamps::MoverTiles>().map(p2_render::lighting::lamps::MoverTiles::counts);
        let opaque = costs.get("main_opaque_pass_3d").copied().unwrap_or(0.0);
        eprintln!("COST frame {frame:.2}, opaque {opaque:.2}, ssao {:.2}, shadow mask {:.2}; mover tiles and the most on a lamp {tiles:?}", costs.get("ssao").copied().unwrap_or(0.0), costs.get("lamp_shadow_mask").copied().unwrap_or(0.0));
        opaque
    }

    pub(crate) fn fight_opaque_cost(pile: bool) -> Option<()> {
        let (mut app, calm, _) = fight_scene(UVec2::new(3840, 2160), pile)?;
        let fought: f64 = (0..16).map(|_| opaque_cost(&mut app)).sum::<f64>() / 16.0;
        eprintln!("FIGHT opaque calm {calm:.2} ms, after the fight {fought:.2} ms");
        let mut spans: Vec<_> = pass_costs(&mut app, 30, 60).into_iter().collect();
        spans.sort_by(|a, b| b.1.total_cmp(&a.1));
        eprintln!("FIGHT every GPU span, {:.2} ms in all: {}", spans.iter().map(|(_, ms)| ms).sum::<f64>(), spans.iter().map(|(name, ms)| format!("{name} {ms:.2}")).collect::<Vec<_>>().join(", "));
        Some(())
    }

    pub(crate) fn map_start_pictures(size: UVec2) -> Option<Vec<(String, Vec<u8>)>> {
        let mut maps: Vec<_> = std::fs::read_dir(common::game_dir()?.join("Maps")).ok()?.flatten().map(|entry| entry.path()).filter(|path| path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("fuk"))).collect();
        maps.sort();
        let mut pictures = Vec::new();
        for map in maps {
            let name = map.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
            let (mut app, target) = host_map(size, p2_host::settings::Settings::default(), (), Path::new("Maps").join(map.file_name()?))?;
            let latest = Arc::new(Mutex::new(Vec::new()));
            let store = latest.clone();
            app.world_mut().spawn(Readback::texture(target.clone())).observe(move |event: On<ReadbackComplete>| {
                store.lock().expect("lock").clone_from(&event.data);
            });
            first_frame(&mut app, &target);
            for _ in 0..180 {
                app.update();
            }
            let frame = latest.lock().expect("lock").clone();
            assert_eq!(frame.len(), (size.x * size.y * 4) as usize, "the frame of {name} read back");
            pictures.push((name, frame));
        }
        Some(pictures)
    }

    #[derive(Clone, Copy)]
    pub(crate) enum Window {
        Mirror,
        Warp,
    }

    #[derive(Clone, Copy, PartialEq)]
    pub(crate) enum ChildScenes {
        Drawn,
        Hidden,
    }

    #[derive(Clone, Copy)]
    pub(crate) enum Look {
        Classic,
        Players,
    }

    pub(crate) fn child_scene_picture(size: UVec2, map: &str, window: Window, side: f32, children: ChildScenes, look: Look) -> Option<(Vec<u8>, bool)> {
        use bevy::camera::visibility::Visibility;
        use bevy::ecs::prelude::{Query, With};
        use bevy::math::Vec3;
        use p2_render::world::view::{ChildCamera, ChildScene, MainViewSystems, SceneViewSystems, Through};
        let (mut app, target) = match look {
            Look::Classic => host_map(size, p2_host::settings::Settings::default(), (), Path::new("Maps").join(map))?,
            Look::Players => host_map(size, player_settings(&[])?, p2_render::modern::ModernGraphicsPlugin, Path::new("Maps").join(map))?,
        };
        let face_it = move |scenes: Query<&ChildScene>, mut eyes: Query<&mut Transform, With<SceneView>>| {
            let Some((scene, normal)) = scenes.iter().find_map(|scene| match (window, scene.through) {
                (Window::Mirror, Through::Mirror { normal, .. }) => Some((scene, normal)),
                (Window::Warp, Through::Warp { this_side, .. }) => Some((scene, this_side[3])),
                _ => None,
            }) else {
                return;
            };
            let normal = Vec3::from(p2_bevy_assets::to_bevy(normal)).normalize_or_zero() * side;
            let centre = (scene.min + scene.max) / 2.0;
            let up = if normal.y.abs() > 0.9 { Vec3::Z } else { Vec3::Y };
            for mut eye in &mut eyes {
                *eye = Transform::from_translation(centre + normal * 160.0).looking_at(centre, up);
            }
        };
        app.add_systems(Update, face_it.after(SceneViewSystems::Place).before(SceneViewSystems::Fog));
        if children == ChildScenes::Hidden {
            let hide = |mut scenes: Query<&mut Visibility, With<ChildScene>>| scenes.iter_mut().for_each(|mut shown| *shown = Visibility::Hidden);
            app.add_systems(Update, hide.after(MainViewSystems::Camera));
        }
        let latest = Arc::new(Mutex::new(Vec::new()));
        let store = latest.clone();
        app.world_mut().spawn(Readback::texture(target.clone())).observe(move |event: On<ReadbackComplete>| {
            store.lock().expect("lock").clone_from(&event.data);
        });
        first_frame(&mut app, &target);
        let mut drew = false;
        let frames = match look {
            Look::Classic => 240,
            Look::Players => 1200,
        };
        for _ in 0..frames {
            app.update();
            let world = app.world_mut();
            drew |= world.query::<(&Camera, &ChildCamera)>().iter(world).any(|(camera, _)| camera.is_active);
        }
        let frame = latest.lock().expect("lock").clone();
        assert_eq!(frame.len(), (size.x * size.y * 4) as usize, "the frame read back");
        Some((frame, drew))
    }

    pub(crate) fn volume_cull_pairs(size: UVec2, map: &str) -> Option<Vec<(String, Vec<u8>, Vec<u8>, bool)>> {
        use bevy::ecs::change_detection::DetectChangesMut;
        use bevy::ecs::prelude::{Query, With};
        use bevy::math::Vec3;
        use p2_math::Vector;
        use p2_render::world::level_collision::LevelCollision;
        use p2_render::world::view::{SceneViewSystems, ShownScene};
        use p2_render::world::world_pass::WorldZoneVolumes;
        let (mut app, target) = host_map(size, p2_host::settings::Settings::default(), (), Path::new("Maps").join(map))?;
        let shot: Arc<Mutex<Option<(Transform, bool)>>> = Arc::new(Mutex::new(None));
        let placing = shot.clone();
        let place = move |mut eyes: Query<&mut Transform, With<SceneView>>| {
            if let Some((placed, _)) = *placing.lock().expect("lock") {
                eyes.iter_mut().for_each(|mut eye| *eye = placed);
            }
        };
        let dropping = shot.clone();
        let drop_volumes = move |mut volumes: ResMut<WorldZoneVolumes>| {
            if dropping.lock().expect("lock").is_some_and(|(_, without)| without) {
                volumes.set_if_neq(WorldZoneVolumes::default());
            }
        };
        app.add_systems(Update, (place.after(SceneViewSystems::Place).before(SceneViewSystems::Fog), drop_volumes.after(SceneViewSystems::Zones)));
        let latest = Arc::new(Mutex::new(Vec::new()));
        let store = latest.clone();
        app.world_mut().spawn(Readback::texture(target.clone())).observe(move |event: On<ReadbackComplete>| {
            store.lock().expect("lock").clone_from(&event.data);
        });
        first_frame(&mut app, &target);
        for _ in 0..240 {
            app.update();
        }
        set_paused(&mut app, true)?;
        let world = app.world_mut();
        let start = world.query_filtered::<&Transform, With<SceneView>>().iter(world).next().copied()?;
        let origin = world.resource::<ShownScene>().origin;
        let collision = world.resource::<LevelCollision>().0.clone()?;
        let unreal = |at: Vec3| Vector::from(p2_bevy_assets::to_bevy(at - origin));
        let mut eyes = Vec::new();
        for heading in 0..8 {
            let turn = heading as f32 * std::f32::consts::FRAC_PI_4;
            let ahead = Vec3::new(turn.cos(), 0.0, turn.sin());
            eyes.push((format!("{heading} at the start"), start.translation, ahead));
            let wall = collision.first_hit(unreal(start.translation), unreal(start.translation + ahead * 4000.0)).map(|hit| Vec3::from(p2_bevy_assets::to_bevy(hit.location)) + origin);
            if let Some(wall) = wall.filter(|wall| wall.distance(start.translation) > 60.0) {
                eyes.push((format!("{heading} 30 from the wall"), wall - ahead * 30.0, ahead));
            }
        }
        let mut pairs = Vec::new();
        for (name, at, ahead) in eyes {
            let mut pictures = Vec::new();
            for without in [false, true] {
                *shot.lock().expect("lock") = Some((Transform::from_translation(at).looking_to(ahead, Vec3::Y), without));
                for _ in 0..16 {
                    app.update();
                }
                pictures.push((latest.lock().expect("lock").clone(), !app.world().resource::<WorldZoneVolumes>().sets.is_empty()));
            }
            let (without, _) = pictures.pop()?;
            let (with, tested) = pictures.pop()?;
            pairs.push((name, with, without, tested));
        }
        Some(pairs)
    }

    pub(crate) struct Sample {
        pub frame: usize,
        pub picture: Option<Vec<u8>>,
        pub flash: Option<(f32, [f32; 3], usize)>,
        pub cutscene: bool,
        pub level_time: Option<f32>,
    }

    pub(crate) fn start_map_samples(size: UVec2, frames: usize) -> Option<Vec<Sample>> {
        let root = common::game_dir()?;
        let ini = p2_package::Ini::read(root.join("System").join("Postal2.ini")).expect("the install's Postal2.ini");
        let map = ini.get("URL", "LocalMap").expect("a start map in Postal2.ini").to_owned();
        let (mut app, target) = host_map(size, p2_host::settings::Settings::default(), (), Path::new("Maps").join(&map))?;
        let latest = Arc::new(Mutex::new(Vec::new()));
        let store = latest.clone();
        app.world_mut().spawn(Readback::texture(target.clone())).observe(move |event: On<ReadbackComplete>| {
            store.lock().expect("lock").clone_from(&event.data);
        });
        first_frame(&mut app, &target);
        let mut samples = Vec::new();
        for frame in 1..=frames {
            app.update();
            if frame % 10 != 0 {
                continue;
            }
            let world = app.world().resource::<Play>().world();
            let flash = world.and_then(|world| world.screen_effects()).map(|screen| (screen.flash.map_or(0.0, |flash| flash.alpha), screen.flash.map_or([0.0; 3], |flash| flash.colour), screen.effects.len()));
            let picture = (frame % 30 == 0).then(|| latest.lock().expect("lock").clone());
            samples.push(Sample { frame, picture, flash, cutscene: world.is_some_and(|world| world.cutscene()), level_time: world.map(|world| world.level_time()) });
        }
        Some(samples)
    }

    pub(crate) fn fight_picture(size: UVec2) -> Option<Vec<u8>> {
        let (mut app, _, target) = fight_scene(size, false)?;
        let latest = Arc::new(Mutex::new(Vec::new()));
        let store = latest.clone();
        app.world_mut().spawn(Readback::texture(target)).observe(move |event: On<ReadbackComplete>| {
            store.lock().expect("lock").clone_from(&event.data);
        });
        for _ in 0..240 {
            app.update();
            if !latest.lock().expect("lock").is_empty() {
                break;
            }
        }
        let frame = latest.lock().expect("lock").clone();
        assert_eq!(frame.len(), (size.x * size.y * 4) as usize, "the frame read back");
        Some(frame)
    }

    pub(crate) fn fight_cost_by_row() -> Option<()> {
        const ROWS: [(&str, &str); 8] = [
            ("ModernSunShadows", "0"),
            ("ModernIndirect", "1"),
            ("ModernAO", "0"),
            ("ModernContactShadows", "0"),
            ("ModernReflections", "0"),
            ("ModernLampShadows", "0"),
            ("ModernLiquids", "0"),
            ("ModernGraphics", "False"),
        ];
        let (mut app, _, _) = fight_scene(UVec2::new(3840, 2160), false)?;
        let cost = |app: &mut App, changes: &[(&str, &str)]| {
            app.insert_resource(player_settings(changes).expect("the settings file"));
            opaque_cost(app)
        };
        for row in ROWS {
            cost(&mut app, &[row]);
        }
        for round in 0..2 {
            for (row, off) in ROWS {
                let before = cost(&mut app, &[]);
                let with = cost(&mut app, &[(row, off)]);
                let after = cost(&mut app, &[]);
                eprintln!("ROW {round} {:26} opaque {:+.2} ms | as set {before:.2} and {after:.2}, row {with:.2}", format!("{row}={off}"), with - (before + after) / 2.0);
            }
        }
        Some(())
    }

    fn armed_hud(size: UVec2) -> Option<(App, bevy::asset::Handle<Image>)> {
        use p2_unreal::Value;
        let (mut app, target) = host(size, player_settings(&[])?, (p2_render::modern::ModernGraphicsPlugin, bevy_egui::EguiPlugin::default(), p2_bevy_host::map::MapCanvasPlugin))?;
        let area = bevy_egui::egui::Rect::from_min_size(bevy_egui::egui::Pos2::ZERO, bevy_egui::egui::vec2(size.x as f32, size.y as f32));
        app.world_mut().resource_mut::<p2_bevy_host::map::CanvasArea>().0 = Some(area);
        first_frame(&mut app, &target);
        for _ in 0..300 {
            app.update();
        }
        app.world_mut().resource_mut::<Play>().world_mut()?.with_vm(|vm| {
            let pawn = vm.player().and_then(|controller| vm.store.read_or(controller, "Pawn", None)).expect("the pawn");
            let create = vm.find_object_function(pawn, "CreateInventory").expect("CreateInventory").expect("CreateInventory");
            let class = vm.store.object(pawn).class.expect("the pawn's class");
            vm.call(&create, Some(pawn), class, vec![Value::Str("Inventory.MachinegunWeapon".into())]).expect("CreateInventory ran");
        })?;
        for _ in 0..10 {
            app.update();
        }
        app.world_mut().resource_mut::<Play>().world_mut()?.with_vm(|vm| {
            let pawn = vm.player().and_then(|controller| vm.store.read_or(controller, "Pawn", None)).expect("the pawn");
            let mut next = vm.store.read_or(pawn, "Inventory", None);
            let mut gun = None;
            for _ in 0..500 {
                let Some(item) = next else { break };
                if vm.store.name(vm.store.object(item).class_name).eq_ignore_ascii_case("MachineGunWeapon") {
                    gun = Some(item);
                    break;
                }
                next = vm.store.read_or(item, "Inventory", None);
            }
            vm.store.set(pawn, "PendingWeapon", Value::Object(Some(gun.expect("the machine gun"))));
            let current = vm.store.read_or(pawn, "Weapon", None).expect("a weapon in hand");
            let put_down = vm.find_object_function(current, "PutDown").expect("PutDown").expect("PutDown");
            let class = vm.store.object(current).class.expect("the weapon's class");
            vm.call(&put_down, Some(current), class, Vec::new()).expect("PutDown ran");
        })?;
        for _ in 0..180 {
            app.update();
        }
        Some((app, target))
    }

    pub(crate) fn hud_cost_by_row() -> Option<()> {
        const ROWS: [(&str, &str); 10] = [
            ("ModernSunShadows", "0"),
            ("ModernLampShadows", "0"),
            ("ModernContactShadows", "0"),
            ("ModernAO", "0"),
            ("ModernRelief", "False"),
            ("ModernSpecular", "False"),
            ("ModernIndirect", "1"),
            ("ModernReflections", "0"),
            ("ModernTemporalAA", "False"),
            ("ModernGraphics", "False"),
        ];
        let (mut app, _) = armed_hud(UVec2::new(2560, 1440))?;
        let hud = |app: &mut App, changes: &[(&str, &str)]| {
            app.insert_resource(player_settings(changes).expect("the settings file"));
            let costs = pass_costs(app, 300, 60);
            (costs.get("hud_slot_pass").copied().unwrap_or(0.0), costs)
        };
        let world = app.world_mut();
        let overlay = bevy::camera::visibility::RenderLayers::from_layers(&p2_render::world::components::OVERLAY_LAYERS);
        let mut items = world.query::<(&Mesh3d, &bevy::camera::visibility::RenderLayers, &bevy::camera::visibility::ViewVisibility)>();
        let items: Vec<_> = items.iter(world).filter(|(_, layers, seen)| layers.intersects(&overlay) && seen.get()).map(|(mesh, ..)| mesh.0.clone()).collect();
        let meshes = world.resource::<Assets<Mesh>>();
        let triangles: usize = items.iter().filter_map(|mesh| meshes.get(mesh)?.indices().map(|indices| indices.len() / 3)).sum();
        let (armed, costs) = hud(&mut app, &[]);
        let mut spans: Vec<_> = costs.into_iter().collect();
        spans.sort_by(|a, b| b.1.total_cmp(&a.1));
        eprintln!("HUD armed {armed:.2}; {} meshes shown, {triangles} triangles; every GPU span: {}", items.len(), spans.iter().map(|(name, ms)| format!("{name} {ms:.2}")).collect::<Vec<_>>().join(", "));
        for (row, off) in ROWS {
            let before = hud(&mut app, &[]).0;
            let with = hud(&mut app, &[(row, off)]).0;
            let after = hud(&mut app, &[]).0;
            eprintln!("HUD ROW {:26} {:+.2} ms | as set {before:.2} and {after:.2}, row {with:.2}", format!("{row}={off}"), with - (before + after) / 2.0);
        }
        Some(())
    }

    pub(crate) fn hud_picture(size: UVec2) -> Option<Vec<u8>> {
        let (mut app, target) = armed_hud(size)?;
        let latest = Arc::new(Mutex::new(Vec::new()));
        let store = latest.clone();
        app.world_mut().spawn(Readback::texture(target)).observe(move |event: On<ReadbackComplete>| {
            store.lock().expect("lock").clone_from(&event.data);
        });
        for _ in 0..240 {
            app.update();
            if !latest.lock().expect("lock").is_empty() {
                break;
            }
        }
        let frame = latest.lock().expect("lock").clone();
        assert_eq!(frame.len(), (size.x * size.y * 4) as usize, "the frame read back");
        Some(frame)
    }

    fn main_thread_costs(app: &mut App, changes: &[(&str, &str)], frames: u32) -> (f64, Vec<(&'static str, f64)>, Vec<(&'static str, f64)>) {
        use p2_host::frame_times::FrameTimes;
        use std::collections::BTreeMap;
        app.insert_resource(player_settings(changes).expect("the settings file"));
        for _ in 0..30 {
            app.update();
        }
        let times = app.world().resource::<FrameTimes>();
        let (main_before, vm_before) = (times.totals.clone(), times.vm_totals.clone());
        let start = std::time::Instant::now();
        for _ in 0..frames {
            app.update();
        }
        let frame = start.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
        let per_frame = |after: &BTreeMap<&'static str, Duration>, before: &BTreeMap<&'static str, Duration>| {
            let mut spans: Vec<(&'static str, f64)> = after.iter().map(|(&name, &total)| (name, (total - before.get(name).copied().unwrap_or_default()).as_secs_f64() * 1000.0 / f64::from(frames))).filter(|&(_, ms)| ms >= 0.005).collect();
            spans.sort_by(|a, b| b.1.total_cmp(&a.1));
            spans
        };
        let times = app.world().resource::<FrameTimes>();
        (frame, per_frame(&times.totals, &main_before), per_frame(&times.vm_totals, &vm_before))
    }

    fn show(spans: &[(&str, f64)]) -> String {
        spans.iter().map(|(name, ms)| format!("{name} {ms:.3}")).collect::<Vec<_>>().join(", ")
    }

    pub(crate) fn fight_liquids_cost() -> Option<()> {
        let (mut app, _, _) = fight_scene(UVec2::new(3840, 2160), false)?;
        let (on, on_spans, _) = main_thread_costs(&mut app, &[], 120);
        let mut gpu: Vec<_> = pass_costs(&mut app, 10, 60).into_iter().collect();
        gpu.sort_by(|a, b| b.1.total_cmp(&a.1));
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 120.0)));
        let fast = pass_costs(&mut app, 10, 120);
        app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(1.0 / 60.0)));
        eprintln!("LIQUIDS at 120 frames a game second: liquid_layer {:.3} ms a frame, opaque {:.3}", fast.get("liquid_layer").copied().unwrap_or(0.0), fast.get("main_opaque_pass_3d").copied().unwrap_or(0.0));
        let (off, off_spans, _) = main_thread_costs(&mut app, &[("ModernLiquids", "0")], 120);
        let mut gpu_off: Vec<_> = pass_costs(&mut app, 10, 60).into_iter().collect();
        gpu_off.sort_by(|a, b| b.1.total_cmp(&a.1));
        eprintln!("LIQUIDS frame as set {on:.2} ms, liquids off {off:.2} ms, difference {:+.2} ms", on - off);
        eprintln!("LIQUIDS main thread as set: {}", show(&on_spans));
        eprintln!("LIQUIDS main thread off: {}", show(&off_spans));
        eprintln!("LIQUIDS GPU as set, {:.2} ms in all: {}", gpu.iter().map(|(_, ms)| ms).sum::<f64>(), gpu.iter().map(|(name, ms)| format!("{name} {ms:.3}")).collect::<Vec<_>>().join(", "));
        eprintln!("LIQUIDS GPU off, {:.2} ms in all: {}", gpu_off.iter().map(|(_, ms)| ms).sum::<f64>(), gpu_off.iter().map(|(name, ms)| format!("{name} {ms:.3}")).collect::<Vec<_>>().join(", "));
        Some(())
    }

    pub(crate) fn heavy_map_cost() -> Option<()> {
        use bevy::camera::visibility::ViewVisibility;
        use bevy::ecs::prelude::Query;
        use bevy::render::RenderApp;
        use bevy::render::mesh::{RenderMesh, RenderMeshBufferInfo};
        use bevy::render::render_asset::RenderAssets;
        use p2_math::{Rotator, Vector};
        use p2_render::lighting::lamps::MoverTiles;
        use p2_render::world::view::{SceneViewSystems, ShownScene};
        let (mut app, target) = host_map(UVec2::new(3840, 2160), player_settings(&[])?, p2_render::modern::ModernGraphicsPlugin, Path::new("Maps").join("Hospital.fuk"))?;
        app.world_mut().resource_mut::<MainView>().occlusion_culling = true;
        let place = |shown: Res<ShownScene>, mut views: Query<&mut SceneView>| {
            let eye = SceneView::look_from(Vector::new(-766.0, -161.0, 598.0), Rotator { pitch: 0, yaw: 12288, roll: 0 }, shown.origin);
            views.iter_mut().for_each(|mut view| *view = eye);
        };
        app.add_systems(Update, place.after(PlaySystems::Tick).before(SceneViewSystems::Place));
        first_frame(&mut app, &target);
        let started = std::time::Instant::now();
        let mut quiet = 0;
        while quiet < 120 {
            assert!(started.elapsed() < Duration::from_secs(900), "Hospital never finished loading and compiling its pipelines");
            app.update();
            let loaded = app.world().resource::<Session>().loading().is_none() && app.world().resource::<Play>().world().is_some();
            quiet = if loaded && !common::compiling(&app) { quiet + 1 } else { 0 };
        }
        for _ in 0..600 {
            app.update();
        }
        let world = app.world_mut();
        let meshes: Vec<_> = world.query::<(&Mesh3d, &ViewVisibility)>().iter(world).map(|(mesh, seen)| (mesh.0.id(), seen.get())).collect();
        let shown: Vec<_> = meshes.iter().filter(|(_, seen)| *seen).collect();
        let tiles = app.world().get_resource::<MoverTiles>().map(MoverTiles::counts);
        let uploaded = app.get_sub_app(RenderApp).expect("the render app").world().resource::<RenderAssets<RenderMesh>>();
        let triangles: u32 = shown
            .iter()
            .filter_map(|(mesh, _)| {
                let mesh = uploaded.get(*mesh)?;
                Some(match mesh.buffer_info { RenderMeshBufferInfo::Indexed { count, .. } => count, RenderMeshBufferInfo::NonIndexed => mesh.vertex_count } / 3)
            })
            .sum();
        eprintln!("HEAVY {} of {} meshes shown, {triangles} triangles in them; mover tiles and the most on a lamp {tiles:?}", shown.len(), meshes.len());
        let (frame, main, vm) = main_thread_costs(&mut app, &[], 600);
        let mut gpu: Vec<_> = pass_costs(&mut app, 30, 600).into_iter().collect();
        gpu.sort_by(|a, b| b.1.total_cmp(&a.1));
        let gpu: Vec<_> = gpu.iter().map(|(name, ms)| (name.as_str(), *ms)).collect();
        eprintln!("HEAVY frame {frame:.2} ms");
        eprintln!("HEAVY main thread: {}", show(&main));
        eprintln!("HEAVY VM: {}", show(&vm));
        eprintln!("HEAVY every GPU span, {:.2} ms in all: {}", gpu.iter().map(|(_, ms)| ms).sum::<f64>(), show(&gpu));
        Some(())
    }

    fn swap_shader(app: &mut App, path: &str, text: &str) {
        use bevy::shader::{Shader, Source};
        let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
        let id = shaders.iter().find(|(_, shader)| shader.path == path).map(|(id, _)| id).expect("the shader");
        shaders.get_mut(id).expect("the shader").source = Source::Wesl(text.to_owned().into());
        let compiling = |app: &App| {
            app.get_sub_app(bevy::render::RenderApp)
                .is_some_and(|render| render.world().resource::<bevy::render::render_resource::PipelineCache>().waiting_pipelines().next().is_some())
        };
        app.update();
        for _ in 0..6000 {
            app.update();
            if !compiling(app) {
                return;
            }
        }
        panic!("{path} never compiled");
    }

    pub(crate) fn fight_projector_ab() -> Option<()> {
        let before = std::fs::read_to_string(std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("projector.before.wesl")).ok()?;
        let now = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/shaders/projector.wesl")).ok()?;
        let (mut app, _, _) = fight_scene(UVec2::new(3840, 2160), false)?;
        set_paused(&mut app, true)?;
        let opaque = |app: &mut App| {
            let costs = pass_costs(app, 400, 240);
            let ssao = costs.get("ssao").copied().unwrap_or(1.0).max(1e-3);
            (costs.get("main_opaque_pass_3d").copied().unwrap_or(0.0) / ssao, ssao)
        };
        let mut rounds = Vec::new();
        for _ in 0..2 {
            let (a, ssao_a) = opaque(&mut app);
            swap_shader(&mut app, "p2_render/projector.wesl", &before);
            let (old, ssao_old) = opaque(&mut app);
            swap_shader(&mut app, "p2_render/projector.wesl", &now);
            let (b, ssao_b) = opaque(&mut app);
            let saved = 1.0 - (a + b) / (2.0 * old);
            eprintln!("AB opaque in SSAO lengths: now {a:.3}, before {old:.3}, now again {b:.3} (ssao {ssao_a:.3} {ssao_old:.3} {ssao_b:.3}): {:.1}% less", saved * 100.0);
            rounds.push(saved);
        }
        eprintln!("AB mean {:.1}% less opaque work", rounds.iter().sum::<f64>() / rounds.len() as f64 * 100.0);
        Some(())
    }

    fn sinks(app: &mut App) -> Vec<(bevy::ecs::entity::Entity, f32, f32, bool, Duration)> {
        use bevy::audio::{AudioSink, AudioSinkPlayback};
        let world = app.world_mut();
        world.query::<(bevy::ecs::entity::Entity, &AudioSink)>().iter(world).map(|(entity, sink)| (entity, sink.volume().to_linear(), sink.speed(), sink.is_paused(), sink.position())).collect()
    }

    fn set_paused(app: &mut App, paused: bool) -> Option<()> {
        use p2_unreal::Value;
        app.world_mut().resource_mut::<Play>().world_mut()?.with_vm(|vm| {
            let level = vm.level().expect("the level");
            let pauser = vm.player().filter(|_| paused);
            vm.store.set(level, "Pauser", Value::Object(pauser));
        })
    }

    pub(crate) fn sound_survey() -> Option<()> {
        let (mut app, _, _) = fight_scene(UVec2::new(640, 360), false)?;
        let before = sinks(&mut app);
        for _ in 0..30 {
            app.update();
        }
        let after = sinks(&mut app);
        let advancing = after.iter().filter(|(entity, .., at)| before.iter().any(|(was, .., then)| was == entity && at > then)).count();
        let speeds: Vec<f32> = after.iter().map(|sink| sink.2).collect();
        let loudest = after.iter().map(|sink| sink.1).fold(0.0, f32::max);
        eprintln!("SOUND {} sinks, {advancing} advancing over 30 frames, loudest {loudest:.3}, speeds {:.4} to {:.4}", after.len(), speeds.iter().copied().fold(f32::MAX, f32::min), speeds.iter().copied().fold(0.0, f32::max));
        assert!(advancing > 0, "no sound advanced: {after:?}");
        set_paused(&mut app, true)?;
        for _ in 0..20 {
            app.update();
        }
        let held = sinks(&mut app);
        let paused = held.iter().filter(|sink| sink.3).count();
        set_paused(&mut app, false)?;
        for _ in 0..20 {
            app.update();
        }
        let resumed = sinks(&mut app);
        let still = resumed.iter().filter(|sink| sink.3).count();
        eprintln!("SOUND paused game: {paused} of {} sinks paused; after it: {still} of {} still paused", held.len(), resumed.len());
        assert!(paused > 0 && still < paused, "pause {paused}, after {still}");
        Some(())
    }

    pub(crate) fn differs(a: &[u8], b: &[u8], i: usize, threshold: u8) -> bool {
        (0..3).any(|c| a[i * 4 + c].abs_diff(b[i * 4 + c]) > threshold)
    }

    pub(crate) fn flickering(frames: &[Vec<u8>]) -> Vec<usize> {
        let pixels = (W * H) as usize;
        frames
            .windows(3)
            .map(|w| (0..pixels).filter(|&i| differs(&w[1], &w[0], i, 40) && differs(&w[1], &w[2], i, 40) && !differs(&w[0], &w[2], i, 12)).count())
            .collect()
    }
}

#[test]
#[ignore = "needs a GPU"]
fn the_stage_marks_fit_the_game_schedule() {
    let mut app = App::new();
    common::headless_renderer(&mut app);
    app.add_plugins((
        bevy_egui::EguiPlugin::default(),
        p2_render::P2RenderPlugins.build().disable::<p2_render::post::gamma::GammaPlugin>().disable::<p2_render::modern::ModernGraphicsPlugin>(),
        p2_bevy_host::play::PlayPlugin,
        p2_bevy_host::animation::AnimationPlugin,
        p2_bevy_host::FrameOrderPlugin,
        p2_bevy_host::map::MapPresentPlugin,
        p2_bevy_host::diagnostics::StageTimingPlugin,
    ))
    .insert_resource(p2_host::settings::Settings::default());
    app.finish();
    app.cleanup();
    for _ in 0..3 {
        app.update();
    }
}

#[test]
#[ignore = "needs a GPU and the game"]
fn monday_still_view_does_not_flicker() {
    let mut counts = Vec::new();
    for occlusion in [false, true] {
        let Some(run) = monday::run(occlusion, 240, 90, 0.0) else { return };
        let flicker = monday::flickering(&run.frames);
        counts.push(flicker.iter().sum::<usize>());
    }
    assert!(counts[1] <= counts[0] + 50, "occlusion culling flickers: {counts:?}");
}

#[test]
#[ignore = "needs a GPU and the game"]
fn monday_occlusion_culling_hides_only_hidden_things() {
    let Some(culled) = monday::run(true, 240, 60, 6.0) else { return };
    let Some(all) = monday::run(false, 240, 60, 6.0) else { return };
    assert_eq!(culled.cameras, all.cameras, "the runs differ: not comparable");
    let pixels = (monday::W * monday::H) as usize;
    let differing: Vec<usize> =
        culled.frames.iter().zip(&all.frames).map(|(a, b)| (0..pixels).filter(|&i| monday::differs(a, b, i, 24)).count()).collect();
    assert!(differing.iter().all(|&n| n < pixels / 200), "{differing:?}");
}

#[test]
#[ignore = "benchmark: prints only; needs a GPU, the game and the player's settings file"]
fn monday_opaque_pass_cost_by_row() {
    monday::opaque_cost_by_row();
}

#[test]
#[ignore = "benchmark: prints only; needs a GPU, the game and the player's settings file"]
fn monday_fight_opaque_cost() {
    monday::fight_opaque_cost(false);
}

#[test]
#[ignore = "benchmark: prints only; needs a GPU, the game and the player's settings file"]
fn monday_pile_opaque_cost() {
    monday::fight_opaque_cost(true);
}

#[test]
#[ignore = "needs a GPU and the game; writes a picture of every map's start to look at"]
fn map_start_pictures() {
    let size = bevy::math::UVec2::new(monday::W, monday::H);
    let Some(pictures) = monday::map_start_pictures(size) else { return };
    for (name, frame) in pictures {
        let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("map_start_{name}.rgba"));
        std::fs::write(&path, &frame).expect("the picture written");
        eprintln!("PICTURE {} {}x{}", path.display(), size.x, size.y);
    }
}

#[test]
#[ignore = "needs a GPU and the game; writes pictures to look at and prints the screen flash"]
fn start_map_fades() {
    let size = bevy::math::UVec2::new(320, 180);
    let Some(samples) = monday::start_map_samples(size, 900) else { return };
    for sample in samples {
        eprintln!("SAMPLE frame {} level time {:?} flash {:?} cutscene {}", sample.frame, sample.level_time, sample.flash, sample.cutscene);
        if let Some(picture) = sample.picture.filter(|picture| !picture.is_empty()) {
            let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("start_{:04}.rgba", sample.frame));
            std::fs::write(&path, picture).expect("the picture written");
        }
    }
}

#[test]
#[ignore = "needs a GPU and the game; writes a picture to look at"]
fn child_scene_pictures() {
    use monday::{ChildScenes, Look, Window};
    let size = bevy::math::UVec2::new(monday::W, monday::H);
    let shots = [
        ("Hospital.fuk", Window::Mirror, 1.0, ChildScenes::Drawn, Look::Classic, "mirror_hospital"),
        ("Hospital.fuk", Window::Mirror, 1.0, ChildScenes::Hidden, Look::Classic, "mirror_hospital_without"),
        ("DogPound.fuk", Window::Warp, 1.0, ChildScenes::Drawn, Look::Classic, "warp_dogpound_front"),
        ("DogPound.fuk", Window::Warp, -1.0, ChildScenes::Drawn, Look::Classic, "warp_dogpound_back"),
        ("Hospital.fuk", Window::Mirror, 1.0, ChildScenes::Drawn, Look::Players, "mirror_hospital_modern"),
        ("DogPound.fuk", Window::Warp, 1.0, ChildScenes::Drawn, Look::Players, "warp_dogpound_modern"),
    ];
    for (map, window, side, children, look, name) in shots {
        let Some((frame, drew)) = monday::child_scene_picture(size, map, window, side, children, look) else { return };
        let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.rgba"));
        std::fs::write(&path, &frame).expect("the picture written");
        eprintln!("PICTURE {} {}x{}", path.display(), size.x, size.y);
        assert!(drew, "no child scene camera drew for {name}");
    }
}

#[test]
#[ignore = "needs a GPU and the game; writes the most differing pair to look at"]
fn volume_cull_hides_only_hidden_things() {
    let size = bevy::math::UVec2::new(monday::W, monday::H);
    let pixels = (size.x * size.y) as usize;
    for map in ["Hospital.fuk", "Greenbelt1.fuk", "suburbs-3.fuk", "DogPound.fuk"] {
        let Some(pairs) = monday::volume_cull_pairs(size, map) else { return };
        let counts: Vec<(usize, &str)> = pairs.iter().map(|(name, with, without, _)| ((0..pixels).filter(|&i| monday::differs(with, without, i, 24)).count(), name.as_str())).collect();
        let tested = pairs.iter().filter(|pair| pair.3).count();
        eprintln!("VOLUME CULL {map}: {} views, {tested} with view volumes, differing pixels {counts:?}", pairs.len());
        assert!(tested > 0, "{map}: no view had view volumes to test");
        if let Some((_, with, without, _)) = pairs.iter().max_by_key(|(_, with, without, _)| (0..pixels).filter(|&i| monday::differs(with, without, i, 24)).count()) {
            for (side, frame) in [("with", with), ("without", without)] {
                let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("volume_cull_{map}_{side}.rgba"));
                std::fs::write(&path, frame).expect("the picture written");
                eprintln!("PICTURE {} {}x{}", path.display(), size.x, size.y);
            }
        }
        assert!(counts.iter().all(|&(n, _)| n < pixels / 400), "{map}: {counts:?}");
    }
}

#[test]
#[ignore = "needs a GPU, the game and the player's settings file; writes a picture to look at"]
fn monday_fight_picture() {
    let size = bevy::math::UVec2::new(3840, 2160);
    let Some(frame) = monday::fight_picture(size) else { return };
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("monday_fight.rgba");
    std::fs::write(&path, &frame).expect("the picture written");
    eprintln!("PICTURE {} {}x{}", path.display(), size.x, size.y);
}

#[test]
#[ignore = "benchmark: prints only; needs a GPU, the game, the player's settings file and projector.before.wesl in the test's temporary folder"]
fn monday_fight_projector_ab() {
    monday::fight_projector_ab();
}

#[test]
#[ignore = "benchmark: prints only; needs a GPU, the game and the player's settings file"]
fn monday_fight_liquids_cost() {
    monday::fight_liquids_cost();
}

#[test]
#[ignore = "benchmark: prints only; needs a GPU, the game and the player's settings file"]
fn heavy_map_4k_cost() {
    monday::heavy_map_cost();
}

#[test]
#[ignore = "needs a GPU, the game and the player's settings file; writes a picture to look at"]
fn monday_hud_picture() {
    let size = bevy::math::UVec2::new(2560, 1440);
    let Some(frame) = monday::hud_picture(size) else { return };
    let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("monday_hud.rgba");
    std::fs::write(&path, &frame).expect("the picture written");
    eprintln!("PICTURE {} {}x{}", path.display(), size.x, size.y);
}

#[test]
#[ignore = "benchmark: prints only; needs a GPU, the game and the player's settings file"]
fn monday_hud_cost_by_row() {
    monday::hud_cost_by_row();
}

#[test]
#[ignore = "benchmark: prints only; needs a GPU, the game and the player's settings file"]
fn monday_fight_cost_by_row() {
    monday::fight_cost_by_row();
}

#[test]
#[ignore = "needs a GPU, an audio output, the game and the player's settings file"]
fn monday_fight_sounds_play_pan_and_pause() {
    monday::sound_survey();
}

#[test]
#[ignore = "survey: prints only; needs a GPU and the game"]
fn monday_peeing_flicker_report() {
    let input = |frame: usize| -> (Vec<&'static str>, [f32; 2]) {
        match frame {
            0 => (vec!["R"], [0.0; 2]),
            1..90 => (Vec::new(), [0.0, if frame < 20 { -2.0 } else { 0.0 }]),
            _ => (vec!["LeftMouse"], [0.0; 2]),
        }
    };
    for occlusion in [false, true] {
        let Some(run) = monday::run_with(occlusion, 600, 270, input) else { return };
        let flicker = monday::flickering(&run.frames[150..]);
        eprintln!("peeing, occlusion {occlusion}: flickering pixels per frame {flicker:?}");
    }
}

#[test]
#[ignore = "needs a GPU and the game; writes a picture to look at"]
fn monday_blood_picture() {
    let size = bevy::math::UVec2::new(1280, 720);
    for (close, name) in [(false, "monday_blood.rgba"), (true, "monday_blood_close.rgba")] {
        let Some(frame) = monday::blood_picture(size, close) else { return };
        let path = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        std::fs::write(&path, &frame).expect("the picture written");
        eprintln!("PICTURE {} {}x{}", path.display(), size.x, size.y);
    }
}

fn sprite_in_fog(fogged: bool) -> [u8; 3] {
    use bevy::pbr::{DistanceFog, FogFalloff};
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.into()),
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
        DistanceFog { color: Color::srgb(0.0, 0.0, 1.0), falloff: FogFalloff::Linear { start: 1.0, end: 10.0 }, ..Default::default() },
    ));
    let texel = Image::new_fill(
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[255, 255, 255, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    let texture = world.resource_mut::<Assets<Image>>().add(texel);
    let props = p2_particles::EmitterProperties { draw_style: p2_particles::DrawStyle::AlphaBlend, disable_fogging: !fogged, ..Default::default() };
    let material = world.resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::new(texture, &props));
    let sprite = world.resource_mut::<Assets<Mesh>>().add(quad(30.0, -20.0));
    world.spawn((Mesh3d(sprite), MeshMaterial3d(material), Transform::default(), NoFrustumCulling));
    let pixel = || frames.lock().expect("lock").last().map(|f| [0, 1, 2].map(|c| f[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize + c]));
    let mut last = None;
    let mut same = 0;
    for _ in 0..2000 {
        app.update();
        if common::compiling(&app) {
            same = 0;
            continue;
        }
        let Some(now) = pixel().filter(|&p| p != [43, 44, 47]) else { continue };
        same = if last == Some(now) { same + 1 } else { 0 };
        last = Some(now);
        if same >= 30 {
            break;
        }
    }
    last.expect("no read back")
}

#[test]
#[ignore = "needs a GPU"]
fn particles_take_the_scene_fog() {
    let fogged = sprite_in_fog(true);
    let clear = sprite_in_fog(false);
    assert!(fogged[0] < 8 && fogged[1] < 8 && fogged[2] > 240, "fogged {fogged:?}");
    assert!(clear.iter().all(|&c| c > 240), "DisableFogging {clear:?}");
}

fn blended_layer_under_a_transparent_decal(blended: bool) -> ([u8; 3], [u8; 3]) {
    use bevy::light::ClusteredDecal;
    use bevy::material::AlphaMode;
    use p2_render::world::blended::{BlendedMaterial, OpaqueDecals};
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.into()),
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
    ));
    let floor_mesh = world.resource_mut::<Assets<Mesh>>().add(quad(100.0, -20.0));
    let floor = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color: Color::srgb_u8(128, 128, 128),
        unlit: true,
        ..Default::default()
    });
    world.spawn((Mesh3d(floor_mesh), MeshMaterial3d(floor), Transform::default()));
    let layer_mesh = world.resource_mut::<Assets<Mesh>>().add(quad(100.0, -19.0));
    let layer = StandardMaterial { base_color: Color::srgba(0.9, 0.9, 0.9, 0.5), alpha_mode: AlphaMode::Blend, unlit: true, ..Default::default() };
    if blended {
        let material = world.resource_mut::<Assets<BlendedMaterial>>().add(BlendedMaterial { base: layer, extension: OpaqueDecals::default() });
        world.spawn((Mesh3d(layer_mesh), MeshMaterial3d(material), Transform::default()));
    } else {
        let material = world.resource_mut::<Assets<StandardMaterial>>().add(layer);
        world.spawn((Mesh3d(layer_mesh), MeshMaterial3d(material), Transform::default()));
    }
    let image = Image::new_fill(
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[0, 0, 0, 0],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    let texture = world.resource_mut::<Assets<Image>>().add(image);
    world.spawn((ClusteredDecal { base_color_texture: Some(texture), ..Default::default() }, Transform::from_xyz(0.0, 0.0, -20.0).with_scale(bevy::math::Vec3::splat(6.0))));
    let pixel = |f: &[u8], x: u32, y: u32| [0, 1, 2].map(|c| f[((y * SIZE + x) * 4) as usize + c]);
    let read = || frames.lock().expect("lock").last().map(|f| (pixel(f, SIZE / 2, SIZE / 2), pixel(f, 1, 1)));
    let mut last = None;
    let mut same = 0;
    let drawn = |p: &[u8; 3]| *p != [43, 44, 47] && *p != [128, 128, 128];
    for _ in 0..2000 {
        app.update();
        if common::compiling(&app) {
            same = 0;
            continue;
        }
        let Some(now) = read().filter(|(middle, corner)| drawn(middle) && drawn(corner)) else { continue };
        same = if last == Some(now) { same + 1 } else { 0 };
        last = Some(now);
        if same >= 30 {
            break;
        }
    }
    last.expect("no read back")
}

#[test]
#[ignore = "needs a GPU"]
fn blended_layers_have_no_decal_squares() {
    let (middle, corner) = blended_layer_under_a_transparent_decal(false);
    assert!((0..3).any(|c| middle[c] + 4 < corner[c]), "Bevy's darker decal box no longer shows: {middle:?} {corner:?}");
    let (middle, corner) = blended_layer_under_a_transparent_decal(true);
    assert!((0..3).all(|c| middle[c].abs_diff(corner[c]) <= 1), "middle {middle:?}, corner {corner:?}");
}

fn projected_floor(vertex_lit: bool, floor: u8, texel: [u8; 3]) -> [u8; 3] {
    use bevy::light::ClusteredDecal;
    use p2_render::world::blended::{BlendedMaterial, OpaqueDecals};
    use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
    use p2_render::world::shader_layers::Layers;
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.into()),
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
    ));
    let floor_mesh = world.resource_mut::<Assets<Mesh>>().add(quad(100.0, -20.0));
    let base = StandardMaterial { base_color: Color::srgb_u8(floor, floor, floor), unlit: true, ..Default::default() };
    if vertex_lit {
        let extension = DynamicLit::new(&Layers::new(None, 1.0, None, Vec::new(), false));
        let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base, extension });
        world.spawn((Mesh3d(floor_mesh), MeshMaterial3d(material), Transform::default()));
    } else {
        let material = world.resource_mut::<Assets<BlendedMaterial>>().add(BlendedMaterial { base, extension: OpaqueDecals::default() });
        world.spawn((Mesh3d(floor_mesh), MeshMaterial3d(material), Transform::default()));
    }
    let image = Image::new_fill(
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[texel[0], texel[1], texel[2], 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    let texture = world.resource_mut::<Assets<Image>>().add(image);
    let tag = 0x8000_0000 | 0xc_0000 | 1;
    world.spawn((ClusteredDecal { base_color_texture: Some(texture), tag, ..Default::default() }, Transform::from_xyz(0.0, 0.0, -20.0).with_scale(bevy::math::Vec3::splat(30.0))));
    let pixel = |f: &[u8]| [0, 1, 2].map(|c| f[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize + c]);
    let mut last = None;
    let mut same = 0;
    for _ in 0..2000 {
        app.update();
        if common::compiling(&app) {
            same = 0;
            continue;
        }
        let Some(now) = frames.lock().expect("lock").last().map(|f| pixel(f)).filter(|p| *p != [43, 44, 47]) else { continue };
        same = if last == Some(now) { same + 1 } else { 0 };
        last = Some(now);
        if same >= 30 {
            break;
        }
    }
    last.expect("no read back")
}

#[test]
#[ignore = "needs a GPU"]
fn projectors_draw_on_standard_and_vertex_lit_floors() {
    for vertex_lit in [false, true] {
        for (floor, texel, expected) in [(128u8, [95u8, 0, 0], [95u8, 0, 0]), (128, [128; 3], [128; 3]), (64, [128; 3], [64; 3])] {
            let drawn = projected_floor(vertex_lit, floor, texel);
            assert!((0..3).all(|c| drawn[c].abs_diff(expected[c]) <= 6), "texel {texel:?} on {floor}: drawn {drawn:?}, expected {expected:?}");
        }
    }
}

fn floor_sprite_hidden_share(lift: f32) -> f32 {
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    let camera = world
        .spawn((
            Camera3d::default(),
            Camera::default(),
            RenderTarget::Image(target.into()),
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Off,
            bevy::camera::Projection::Perspective(bevy::camera::PerspectiveProjection { near: 1.0, far: 500_000.0, ..Default::default() }),
            Transform::from_xyz(0.0, 60.0, 0.0).looking_at(bevy::math::Vec3::new(0.0, 0.0, -600.0), bevy::math::Vec3::Y),
            DepthPrepass,
        ))
        .id();
    let flat = |half: f32, y: f32, z: f32, flip: bool| {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        let corners = [[-half, y, z - half], [half, y, z - half], [half, y, z + half], [-half, y, z + half]];
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, corners.to_vec());
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 4]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.5, 0.5]; 4]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.5, 0.5]; 4]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0; 4]; 4]);
        mesh.insert_indices(Indices::U32(if flip { vec![0, 3, 1, 1, 3, 2] } else { vec![0, 2, 1, 0, 3, 2] }));
        mesh
    };
    let floor_mesh = world.resource_mut::<Assets<Mesh>>().add(flat(5000.0, 0.0, -1000.0, false));
    let floor = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color: Color::srgb(0.25, 0.25, 0.25),
        unlit: true,
        cull_mode: None,
        ..Default::default()
    });
    world.spawn((Mesh3d(floor_mesh), MeshMaterial3d(floor), Transform::default()));
    let texel = Image::new_fill(
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[255, 255, 255, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    let texture = world.resource_mut::<Assets<Image>>().add(texel);
    let props = p2_particles::EmitterProperties { draw_style: p2_particles::DrawStyle::Translucent, ..Default::default() };
    let material = world.resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::new(texture, &props));
    let sprite = world.resource_mut::<Assets<Mesh>>().add(flat(100.0, lift, -600.0, true));
    world.spawn((Mesh3d(sprite), MeshMaterial3d(material.clone()), Transform::default(), NoFrustumCulling));
    let marker = world.resource_mut::<Assets<Mesh>>().add(flat(30.0, 20.0, -400.0, true));
    world.spawn((Mesh3d(marker), MeshMaterial3d(material), Transform::from_xyz(-100.0, 0.0, 0.0), NoFrustumCulling));
    let window: Vec<(u32, u32)> = (SIZE / 2 - 4..SIZE / 2 + 4).flat_map(|x| (SIZE / 2 - 1..SIZE / 2 + 2).map(move |y| (x, y))).collect();
    let lit = |frame: &[u8], &(x, y): &(u32, u32)| red(frame, x, y) > 200;
    let mut first = None;
    for frame in 0..900 {
        if let Some(mut transform) = app.world_mut().get_mut::<Transform>(camera) {
            let sway = (frame as f32 * 0.37).sin() * 3.0;
            *transform = Transform::from_xyz(sway, 60.0 + (frame as f32 * 0.21).cos(), 0.0).looking_at(bevy::math::Vec3::new(0.0, 0.0, -600.0), bevy::math::Vec3::Y);
        }
        app.update();
        let frames = frames.lock().expect("lock");
        if first.is_none() {
            let marked = |f: &Vec<u8>| (0..SIZE / 3).any(|x| (0..SIZE).any(|y| red(f, x, y) > 200)) && red(f, SIZE / 2, SIZE - 1) != 43;
            first = frames.iter().position(marked);
        }
        if first.is_some_and(|first| frames.len() > first + 200) {
            break;
        }
    }
    let first = first.expect("the sprite never showed");
    let frames = frames.lock().expect("lock");
    let after = &frames[first..];
    let hidden: usize = after.iter().map(|f| window.iter().filter(|p| !lit(f, p)).count()).sum();
    hidden as f32 / (after.len() * window.len()) as f32
}

#[test]
#[ignore = "needs a GPU"]
fn floor_sprites_do_not_z_fight() {
    for lift in [0.0, -5.0] {
        let hidden = floor_sprite_hidden_share(lift);
        if lift == 0.0 {
            assert!(hidden < 0.01, "z-fighting: {hidden}");
        }
        if lift == -5.0 {
            assert!(hidden > 0.99, "shows through the floor: {hidden}");
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn particles_drawn_every_frame_with_occlusion_culling() {
    let (missing, _) = frames_without_the_sprite(false);
    assert_eq!(missing, 0);
    let (missing, _) = frames_without_the_sprite(true);
    assert_eq!(missing, 0);
}

fn decal_frames_changing(gpu_clustering: bool, frames_wanted: usize) -> (Vec<usize>, usize) {
    use bevy::light::ClusteredDecal;
    use bevy::light::cluster::GlobalClusterSettings;
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    if !gpu_clustering {
        world.resource_mut::<GlobalClusterSettings>().gpu_clustering = None;
    }
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.into()),
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
    ));
    let floor_mesh = world.resource_mut::<Assets<Mesh>>().add(quad(100.0, -20.0));
    let floor = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color: Color::srgb_u8(128, 128, 128),
        unlit: true,
        ..Default::default()
    });
    world.spawn((Mesh3d(floor_mesh), MeshMaterial3d(floor), Transform::default()));
    let colours: Vec<_> = [[200u8, 20, 20, 128], [20, 200, 20, 128], [20, 20, 200, 128], [220, 220, 30, 128], [30, 220, 220, 128], [10, 10, 10, 160]]
        .into_iter()
        .map(|texel| {
            let image = Image::new_fill(
                Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                TextureDimension::D2,
                &texel,
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::default(),
            );
            world.resource_mut::<Assets<Image>>().add(image)
        })
        .collect();
    for i in 0..300 {
        let (x, y) = (((i * 37) % 41) as f32 - 20.0, ((i * 53) % 43) as f32 - 21.0);
        let texture = colours[i % colours.len()].clone();
        world.spawn((
            ClusteredDecal { base_color_texture: Some(texture), ..Default::default() },
            Transform::from_xyz(x * 0.4, y * 0.4, -20.0).with_scale(bevy::math::Vec3::new(8.0, 8.0, 4.0)),
        ));
    }
    let centre = |f: &Vec<u8>| [0, 1, 2].map(|c| f[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize + c]);
    let mut first = None;
    for _ in 0..3000 {
        app.update();
        let frames = frames.lock().expect("lock");
        if first.is_none() {
            first = frames.iter().position(|f| centre(f) != [43, 44, 47] && centre(f) != [128, 128, 128]).map(|k| k + 30);
        }
        if first.is_some_and(|first| frames.len() > first + frames_wanted) {
            break;
        }
    }
    let first = first.expect("decals never showed");
    let frames = frames.lock().expect("lock");
    let after = &frames[first..first + frames_wanted];
    (after.windows(2).enumerate().filter(|(_, pair)| pair[0] != pair[1]).map(|(at, _)| at + 1).collect(), after.len() - 1)
}

#[test]
#[ignore = "needs a GPU"]
fn overlapping_decals_are_steady() {
    let (changed, of) = decal_frames_changing(true, 120);
    eprintln!("GPU clustering: {} of {of} frames differ from the one before", changed.len());
    let (changed, of) = decal_frames_changing(false, 120);
    assert!(changed.is_empty(), "CPU clustering: of {of} frames these differ from the one before: {changed:?}");
}

fn overlapping_emitters_centre(actor_order: bool) -> [u8; 2] {
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.into()),
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
    ));
    let texel = Image::new_fill(
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &[255, 255, 255, 255],
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    let texture = world.resource_mut::<Assets<Image>>().add(texel);
    let props = p2_particles::EmitterProperties { draw_style: p2_particles::DrawStyle::AlphaBlend, ..Default::default() };
    let quads = |at: &[(f32, f32)], color: [f32; 4]| {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        let positions: Vec<[f32; 3]> = at.iter().flat_map(|&(x, z)| [[x - 4.0, -4.0, z], [x + 4.0, -4.0, z], [x + 4.0, 4.0, z], [x - 4.0, 4.0, z]]).collect();
        let n = positions.len();
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; n]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.5, 0.5]; n]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.5, 0.5]; n]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![color; n]);
        mesh.insert_indices(Indices::U32((0..n as u32 / 4).flat_map(|q| [0, 1, 2, 0, 2, 3].map(|i| q * 4 + i)).collect()));
        mesh
    };
    let mut meshes = [quads(&[(0.0, -10.0)], [1.0, 0.0, 0.0, 0.5]), quads(&[(0.0, -10.0), (1000.0, -300.0)], [0.0, 1.0, 0.0, 0.5])];
    if actor_order {
        use bevy::camera::primitives::MeshAabb;
        let bounds: Vec<_> = meshes.iter().filter_map(|mesh| mesh.get_aabb()).collect();
        let min = bounds.iter().map(|b| bevy::math::Vec3::from(b.min())).reduce(bevy::math::Vec3::min).expect("bounds");
        let max = bounds.iter().map(|b| bevy::math::Vec3::from(b.max())).reduce(bevy::math::Vec3::max).expect("bounds");
        for mesh in &mut meshes {
            p2_render::effects::particle_draw::bounds::pad_bounds(mesh, min, max);
        }
    }
    let actor = world.spawn_empty().id();
    for (index, mesh) in meshes.into_iter().enumerate() {
        let material = world.resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::new(texture.clone(), &props));
        let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
        let mut drawn = world.spawn((Mesh3d(mesh), MeshMaterial3d(material), Transform::default(), NoFrustumCulling));
        if actor_order {
            drawn.insert(p2_render::world::translucent_order::TranslucentDraw::Part { actor, order: index as u32 });
        }
    }
    let pixel = || frames.lock().expect("lock").last().map(|f| [0, 1, 2].map(|c| f[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize + c]));
    let (mut last, mut same) = (None, 0);
    for _ in 0..2000 {
        app.update();
        if common::compiling(&app) {
            same = 0;
            continue;
        }
        let Some(now) = pixel().filter(|p| p[0] > 60 && p[1] > 60) else { continue };
        same = if last == Some(now) { same + 1 } else { 0 };
        last = Some(now);
        if same >= 30 {
            break;
        }
    }
    let [r, g, _] = last.expect("no read back");
    [r, g]
}

#[test]
#[ignore = "needs a GPU"]
fn emitters_of_an_actor_draw_in_array_order() {
    let [r, g] = overlapping_emitters_centre(false);
    eprintln!("own centres: red {r}, green {g}");
    let [r, g] = overlapping_emitters_centre(true);
    eprintln!("actor bounds and array order: red {r}, green {g}");
    assert!(g > r + 20, "emitter 1 (green) not on top: red {r}, green {g}");
}
fn floor_decal_box(x: f32, z: f32, side: f32, top: f32, trace: f32) -> Transform {
    use bevy::math::{Mat4, Vec4};
    let centre = Vec4::new(x, top - trace / 2.0, z, 1.0);
    Transform::from_matrix(Mat4::from_cols(Vec4::X * side, Vec4::Z * side, Vec4::Y * trace, centre))
}

struct DecalCheck {
    missing: usize,
    extra: usize,
    unstable: usize,
    checked: usize,
}

fn spawn_floor_and_decals(world: &mut bevy::ecs::world::World, decal_box: impl Fn(f32, f32, f32) -> Transform) -> Vec<Transform> {
    use bevy::light::ClusteredDecal;
    let mut floor = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
    let half = 5000.0;
    floor.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[-half, 0.0, -half], [half, 0.0, -half], [half, 0.0, half], [-half, 0.0, half]]);
    floor.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 4]);
    floor.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.5, 0.5]; 4]);
    floor.insert_indices(Indices::U32(vec![0, 2, 1, 0, 3, 2]));
    let floor = world.resource_mut::<Assets<Mesh>>().add(floor);
    let grey = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color: Color::srgb_u8(128, 128, 128),
        unlit: true,
        ..Default::default()
    });
    world.spawn((Mesh3d(floor), MeshMaterial3d(grey), Transform::default()));
    let colours: Vec<_> = [[200u8, 20, 20, 255], [20, 200, 20, 255], [20, 20, 200, 255], [220, 220, 30, 255], [30, 220, 220, 255], [10, 10, 10, 255]]
        .into_iter()
        .map(|texel| {
            let image = Image::new_fill(
                Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                TextureDimension::D2,
                &texel,
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::default(),
            );
            world.resource_mut::<Assets<Image>>().add(image)
        })
        .collect();
    let boxes: Vec<Transform> = (0..50)
        .map(|i| decal_box(((i * 37) % 23) as f32 * 25.0 - 275.0, -150.0 - ((i * 53) % 19) as f32 * 25.0, 60.0 + (i % 4) as f32 * 10.0))
        .collect();
    for (i, transform) in boxes.iter().enumerate() {
        world.spawn((ClusteredDecal { base_color_texture: Some(colours[i % colours.len()].clone()), ..Default::default() }, *transform));
    }
    boxes
}

fn turning_over_decals(gpu_clustering: bool, decal_box: impl Fn(f32, f32, f32) -> Transform) -> DecalCheck {
    use bevy::light::cluster::GlobalClusterSettings;
    use bevy::math::{EulerRot, Quat, Vec3};
    const PERIOD: usize = 120;
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    if !gpu_clustering {
        world.resource_mut::<GlobalClusterSettings>().gpu_clustering = None;
    }
    let eye = Vec3::new(0.0, 60.0, 0.0);
    let pose = |k: usize| {
        let phase = (k % PERIOD) as f32 / PERIOD as f32;
        let yaw = 1.1 * (4.0 * (phase - 0.5).abs() - 1.0);
        Transform::from_translation(eye).with_rotation(Quat::from_euler(EulerRot::YXZ, yaw, -0.3, 0.0))
    };
    let camera = world
        .spawn((
            Camera3d::default(),
            Camera::default(),
            RenderTarget::Image(target.into()),
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Off,
            bevy::camera::Projection::Perspective(bevy::camera::PerspectiveProjection { near: 1.0, far: 500_000.0, ..Default::default() }),
            pose(0),
            DepthPrepass,
        ))
        .id();
    let boxes = spawn_floor_and_decals(world, decal_box);
    let inverses: Vec<_> = boxes.iter().map(|t| t.to_matrix().inverse()).collect();
    let tan = (std::f32::consts::FRAC_PI_4 / 2.0).tan();
    let expected = |k: usize, x: u32, y: u32| -> Option<bool> {
        let ndc = [(x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0];
        let dir = pose(k).rotation * Vec3::new(ndc[0] * tan, ndc[1] * tan, -1.0);
        let along = -eye.y / dir.y;
        if dir.y >= 0.0 || along * dir.length() > 2500.0 {
            return None;
        }
        let hit = eye + dir * along;
        let locals: Vec<Vec3> = inverses.iter().map(|m| m.transform_point3(hit)).collect();
        if locals.iter().any(|l| l.x.abs() <= 0.45 && l.y.abs() <= 0.45) {
            Some(true)
        } else if locals.iter().all(|l| l.x.abs() > 0.55 || l.y.abs() > 0.55) {
            Some(false)
        } else {
            None
        }
    };
    let bare = |f: &[u8], x: u32, y: u32| (0..3).all(|c| f[((y * SIZE + x) * 4) as usize + c].abs_diff(128) <= 3);
    let mut shown = 0;
    for tries in 0.. {
        assert!(tries < 4000, "the floor never showed");
        if shown == 30 {
            break;
        }
        app.update();
        if shown > 0 || frames.lock().expect("lock").last().is_some_and(|f| (0..SIZE).any(|x| bare(f, x, SIZE - 1))) {
            shown += 1;
        }
    }
    let first = frames.lock().expect("lock").len();
    for k in 0..3 * PERIOD + 4 {
        if let Some(mut transform) = app.world_mut().get_mut::<Transform>(camera) {
            *transform = pose(k);
        }
        app.update();
    }
    let frames = frames.lock().expect("lock");
    let mismatches = |lag: usize, k: usize| {
        let f = &frames[first + k + lag];
        let (mut missing, mut extra, mut checked) = (0, 0, 0);
        for y in 0..SIZE {
            for x in 0..SIZE {
                match expected(k, x, y) {
                    Some(true) if bare(f, x, y) => missing += 1,
                    Some(false) if !bare(f, x, y) => extra += 1,
                    _ => {}
                }
                checked += usize::from(expected(k, x, y).is_some());
            }
        }
        (missing, extra, checked)
    };
    let poses = PERIOD..3 * PERIOD;
    let lag = (0..3).min_by_key(|&lag| poses.clone().map(|k| mismatches(lag, k).0 + mismatches(lag, k).1).sum::<usize>()).unwrap_or(0);
    let (mut missing, mut extra, mut checked) = (0, 0, 0);
    for k in poses.clone() {
        let (m, e, c) = mismatches(lag, k);
        (missing, extra, checked) = (missing + m, extra + e, checked + c);
    }
    let unstable = poses
        .take(PERIOD)
        .map(|k| {
            let (a, b) = (&frames[first + k + lag], &frames[first + k + PERIOD + lag]);
            (0..SIZE * SIZE).filter(|&i| (0..3).any(|c| a[i as usize * 4 + c] != b[i as usize * 4 + c])).count()
        })
        .sum();
    DecalCheck { missing, extra, unstable, checked }
}

#[test]
#[ignore = "needs a GPU"]
fn decals_stay_while_the_camera_turns() {
    let splat = |x: f32, z: f32, side: f32| p2_bevy_host::map::projector_box([x, z, 0.0].into(), [-16384, 0, 0].into(), side, (-2.0, 32.0));
    let at_the_face = |x: f32, z: f32, side: f32| floor_decal_box(x, z, side, 0.0, 32.0);
    for (name, gpu, make) in [("GPU clustering", true, &splat as &dyn Fn(f32, f32, f32) -> Transform), ("box face on the floor", false, &at_the_face), ("CPU clustering", false, &splat)] {
        let DecalCheck { missing, extra, unstable, checked } = turning_over_decals(gpu, make);
        eprintln!("{name}: {missing} splat pixels bare, {extra} bare pixels with a splat, {unstable} unstable, of {checked}");
        if name == "CPU clustering" {
            assert_eq!((missing, extra, unstable), (0, 0, 0));
        }
    }
}

fn skinned_lit_quad(toward: Option<bool>) -> [u8; 3] {
    use p2_render::lighting::actor_light::{ActorLitMaterial, HardwareLightUniform, HardwareLighting, SkinnedLighting};
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.into()),
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
    ));
    let mut lighting = SkinnedLighting { ambient: bevy::math::Vec3::splat(0.25), ..Default::default() };
    if let Some(toward) = toward {
        lighting.count = 1;
        lighting.lights[0] = HardwareLightUniform {
            direction: bevy::math::Vec3::new(0.0, 0.0, if toward { -1.0 } else { 1.0 }),
            kind: 2,
            color: bevy::math::Vec4::new(0.25, 0.25, 0.25, 0.0),
            ..Default::default()
        };
    }
    let base = StandardMaterial { unlit: true, ..Default::default() };
    let material = world.resource_mut::<Assets<ActorLitMaterial>>().add(ActorLitMaterial { base, extension: HardwareLighting { lighting, ..Default::default() } });
    let mesh = world.resource_mut::<Assets<Mesh>>().add(quad(100.0, -20.0));
    world.spawn((Mesh3d(mesh), MeshMaterial3d(material), Transform::default()));
    let pixel = |f: &[u8]| [0, 1, 2].map(|c| f[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize + c]);
    let mut last = None;
    let mut same = 0;
    for _ in 0..2000 {
        app.update();
        if common::compiling(&app) {
            same = 0;
            continue;
        }
        let Some(now) = frames.lock().expect("lock").last().map(|f| pixel(f)).filter(|p| *p != [43, 44, 47]) else { continue };
        same = if last == Some(now) { same + 1 } else { 0 };
        last = Some(now);
        if same >= 30 {
            break;
        }
    }
    last.expect("no read back")
}

#[test]
#[ignore = "needs a GPU"]
fn skinned_actors_lit_like_the_driver() {
    let ambient = skinned_lit_quad(None);
    let front = skinned_lit_quad(Some(true));
    let back = skinned_lit_quad(Some(false));
    assert!(ambient.iter().all(|&c| c.abs_diff(128) <= 2), "{ambient:?}");
    assert!(front.iter().all(|&c| c >= 253), "{front:?}");
    assert_eq!(back, ambient);
}

fn bsp_lit_quad(light_z: Option<f32>) -> [u8; 3] {
    use p2_render::world::lightmapped::{BakedLight, LightmappedMaterial};
    dynamic_lit_quad(light_z, quad(100.0, -20.0), |world, mesh| {
        let material = world.resource_mut::<Assets<LightmappedMaterial>>().add(LightmappedMaterial { base: StandardMaterial::default(), extension: BakedLight::default() });
        world.spawn((mesh, MeshMaterial3d(material), Transform::default()));
    })
}

fn dynamic_lit_quad(light_z: Option<f32>, mesh: Mesh, surface: impl FnOnce(&mut bevy::ecs::world::World, Mesh3d)) -> [u8; 3] {
    use p2_render::lighting::bsp_light::DynamicLight;
    let (mut app, frames, target) = app();
    let world = app.world_mut();
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.into()),
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
    ));
    if let Some(z) = light_z {
        let light = bevy::light::PointLight {
            color: Color::LinearRgba(bevy::color::LinearRgba::rgb(0.25, 0.25, 0.25)),
            intensity: 4.0 * std::f32::consts::PI,
            range: 100.0,
            shadow_maps_enabled: false,
            ..Default::default()
        };
        world.spawn((DynamicLight, light, Transform::from_xyz(0.0, 0.0, z)));
    }
    let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
    surface(world, Mesh3d(mesh));
    let pixel = |f: &[u8]| [0, 1, 2].map(|c| f[((SIZE / 2 * SIZE + SIZE / 2) * 4) as usize + c]);
    let mut last = None;
    let mut same = 0;
    for _ in 0..2000 {
        app.update();
        if common::compiling(&app) {
            same = 0;
            continue;
        }
        let Some(now) = frames.lock().expect("lock").last().map(|f| pixel(f)).filter(|p| *p != [43, 44, 47]) else { continue };
        same = if last == Some(now) { same + 1 } else { 0 };
        last = Some(now);
        if same >= 30 {
            break;
        }
    }
    last.expect("no read back")
}

#[test]
#[ignore = "needs a GPU"]
fn bsp_lit_by_dynamic_lights_like_retail() {
    let dark = bsp_lit_quad(None);
    let front = bsp_lit_quad(Some(-10.0));
    let back = bsp_lit_quad(Some(-30.0));
    assert!(dark.iter().all(|&c| c <= 2), "{dark:?}");
    assert!(front.iter().all(|&c| c.abs_diff(58) <= 3), "{front:?}");
    assert_eq!(back, front);
}

#[test]
#[ignore = "needs a GPU"]
fn vertex_lit_meshes_take_dynamic_lights() {
    use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
    let lit_quad = |light_z| {
        let mut mesh = quad(100.0, -20.0);
        let baked = 0.5f32.powf(2.2);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[baked, baked, baked, 1.0]; 4]);
        dynamic_lit_quad(light_z, mesh, |world, mesh| {
            let base = StandardMaterial { unlit: true, ..StandardMaterial::default() };
            let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base, extension: DynamicLit::default() });
            world.spawn((mesh, MeshMaterial3d(material), Transform::default()));
        })
    };
    let dark = lit_quad(None);
    let front = lit_quad(Some(-10.0));
    let back = lit_quad(Some(-30.0));
    assert!(dark.iter().all(|&c| c.abs_diff(128) <= 2), "{dark:?}");
    assert!(front.iter().all(|&c| c.abs_diff(251) <= 3), "{front:?}");
    assert_eq!(back, dark);
}

#[test]
#[ignore = "needs a GPU"]
fn shader_layers_like_the_driver() {
    use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
    use p2_render::world::shader_layers::Layers;
    use p2_bevy_assets::library::{SpecularCoords, SpecularMode, SpecularParams};
    let texel = |world: &mut bevy::ecs::world::World, rgba: [u8; 4]| {
        let size = Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
        let image = Image::new_fill(size, TextureDimension::D2, &rgba, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::RENDER_WORLD);
        world.resource_mut::<Assets<Image>>().add(image)
    };
    let layered_quad = |detail: bool, glow: bool, specular: Option<SpecularCoords>, premultiplied: bool| {
        let mut mesh = quad(100.0, -20.0);
        let baked = 0.5f32.powf(2.2);
        let alpha = if premultiplied { 0.5 } else { 1.0 };
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[baked, baked, baked, alpha]; 4]);
        dynamic_lit_quad(None, mesh, |world, mesh| {
            let detail = detail.then(|| texel(world, [64, 64, 64, 255]));
            let glow = glow.then(|| texel(world, [255, 0, 0, 255]));
            let emissive = if glow.is_some() { bevy::color::LinearRgba::WHITE } else { bevy::color::LinearRgba::BLACK };
            let alpha_mode = if premultiplied { bevy::material::AlphaMode::Blend } else { bevy::material::AlphaMode::Opaque };
            let base = StandardMaterial { unlit: true, emissive, emissive_texture: glow, alpha_mode, ..StandardMaterial::default() };
            let face: &[[u8; 4]] = &[[64, 64, 64, 255]];
            let image = specular.map(|coords| {
                let image = if coords == SpecularCoords::Cube { world.resource_mut::<Assets<Image>>().add(p2_bevy_assets::cube_image([(1, 1, face); 6])) } else { texel(world, face[0]) };
                (image, SpecularParams { mode: SpecularMode::Add, world: false, constant: 1.0, coords })
            });
            let layers = Layers::new(detail, 1.0, image, Vec::new(), premultiplied);
            let (base, extension) = (layers.lit(base), DynamicLit::new(&layers));
            let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base, extension });
            world.spawn((mesh, MeshMaterial3d(material), Transform::default()));
        })
    };
    let plain = layered_quad(false, false, None, false);
    let detailed = layered_quad(true, false, None, false);
    let glowing = layered_quad(false, true, None, false);
    let shiny = layered_quad(false, false, Some(SpecularCoords::Cube), false);
    let flat_env = layered_quad(false, false, Some(SpecularCoords::EnvMap), false);
    let flat_uv = layered_quad(false, false, Some(SpecularCoords::BaseUv), false);
    let glass = layered_quad(false, false, Some(SpecularCoords::Cube), true);
    assert!(plain.iter().all(|&c| c.abs_diff(128) <= 2), "{plain:?}");
    assert!(detailed.iter().all(|&c| c.abs_diff(64) <= 3), "{detailed:?}");
    assert!(glowing[0] >= 253 && glowing[1..].iter().all(|&c| c.abs_diff(128) <= 2), "{glowing:?}");
    assert!(shiny.iter().all(|&c| c.abs_diff(192) <= 5), "{shiny:?}");
    assert_eq!(flat_env, shiny);
    assert_eq!(flat_uv, shiny);
    assert!(glass.iter().all(|&c| c.abs_diff(163) <= 5), "{glass:?}");
}
