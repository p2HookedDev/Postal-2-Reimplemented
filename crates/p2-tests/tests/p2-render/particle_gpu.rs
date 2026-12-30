mod common;

use bevy::app::App;
use bevy::asset::{Assets, Handle, RenderAssetUsages};
use bevy::camera::visibility::NoFrustumCulling;
use bevy::camera::{Camera3d, RenderTarget};
use bevy::image::Image;
use bevy::math::Vec3;
use bevy::mesh::{Indices, Mesh, Mesh3d, PrimitiveTopology};
use bevy::pbr::{MeshInputUniform, MeshMaterial3d, MeshUniform, RenderMeshInstances, StandardMaterial};
use bevy::prelude::{AlphaMode, Transform};
use bevy::render::RenderApp;
use bevy::render::batching::gpu_preprocessing::BatchedInstanceBuffers;
use bevy::render::mesh::allocator::MeshAllocator;
use bevy::render::render_resource::TextureFormat;
use bevy::render::sync_world::MainEntity;
use bevy::render::view::{DebandDither, Msaa, Tonemapping};

fn quads(mesh: &mut Mesh, count: usize, shift: f32) {
    let mut positions = Vec::new();
    let mut indices = Vec::new();
    for i in 0..count {
        let c = Vec3::new(i as f32 + shift, 0.0, -5.0);
        let base = positions.len() as u32;
        positions.extend([c, c + Vec3::X, c + Vec3::X + Vec3::Y, c + Vec3::Y].map(|v| v.to_array()));
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let n = positions.len();
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; n]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; n]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0; 4]; n]);
    mesh.insert_indices(Indices::U32(indices));
}

#[test]
#[ignore = "needs a GPU"]
fn rewritten_meshes_are_drawn_from_the_current_frame() {
    let mut app = App::new();
    common::headless_renderer(&mut app);
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    let target = world.resource_mut::<Assets<Image>>().add(Image::new_target_texture(64, 64, TextureFormat::Rgba8UnormSrgb, None));
    world.spawn((Camera3d::default(), RenderTarget::Image(target.into()), Tonemapping::None, DebandDither::Disabled, Transform::default()));
    let material = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial { unlit: true, alpha_mode: AlphaMode::Add, ..Default::default() });
    let mut meshes = Vec::new();
    for _ in 0..2 {
        let mesh: Handle<Mesh> = world.resource_mut::<Assets<Mesh>>().add(Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default()));
        let entity = world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone()), Transform::default(), NoFrustumCulling)).id();
        meshes.push((entity, mesh));
    }
    for frame in 0..12 {
        for (i, (_, mesh)) in meshes.iter().enumerate() {
            let count = if i == 0 { 1 + frame } else { 1 + (frame * 7) % 5 };
            if let Some(mut m) = app.world_mut().resource_mut::<Assets<Mesh>>().get_mut(mesh) {
                quads(&mut m, count, frame as f32 * 0.1);
            }
        }
        app.update();
        let render = app.sub_app_mut(RenderApp).world_mut();
        let allocator = render.resource::<MeshAllocator>();
        let instances = render.resource::<RenderMeshInstances>();
        let RenderMeshInstances::GpuBuilding(_) = instances else {
            eprintln!("no GPU preprocessing on this device: draw ranges come from the mesh allocator at draw time");
            return;
        };
        let inputs = render.resource::<BatchedInstanceBuffers<MeshUniform, MeshInputUniform>>();
        for (entity, mesh) in &meshes {
            let vertices = allocator.mesh_vertex_slice(&mesh.id()).expect("vertices").range;
            let indices = allocator.mesh_index_slice(&mesh.id()).expect("indices").range;
            let index = instances.render_mesh_queue_data(MainEntity::from(*entity)).expect("instance").current_uniform_index;
            let input = inputs.current_input_buffer.get(index.0).expect("input");
            assert_eq!(
                (input.first_vertex_index, input.first_index_index, input.index_count),
                (vertices.start, indices.start, indices.end - indices.start),
                "frame {frame}"
            );
        }
    }
}

fn drawn_over(style: p2_particles::DrawStyle, texel: [u8; 4], background: f32) -> [u8; 3] {
    use std::sync::{Arc, Mutex};
    use bevy::camera::Camera;
    use bevy::color::Color;
    use bevy::ecs::observer::On;
    use bevy::render::gpu_readback::{Readback, ReadbackComplete};
    use bevy::render::render_resource::{Extent3d, TextureDimension};
    use p2_render::effects::particle_material::{ParticleMaterial, ParticlePlugin};

    let mut app = App::new();
    common::headless_renderer(&mut app);
    app.add_plugins(ParticlePlugin);
    app.finish();
    app.cleanup();
    let world = app.world_mut();
    let mut target = Image::new_target_texture(64, 64, TextureFormat::Rgba8UnormSrgb, None);
    target.texture_descriptor.usage |= bevy::render::render_resource::TextureUsages::COPY_SRC;
    let target = world.resource_mut::<Assets<Image>>().add(target);
    world.spawn((
        Camera3d::default(),
        Camera::default(),
        RenderTarget::Image(target.clone().into()),
        Tonemapping::None,
        DebandDither::Disabled,
        Msaa::Off,
        Transform::default(),
    ));
    let quad = |z: f32| {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        let corners = [[-10.0, -10.0, z], [10.0, -10.0, z], [10.0, 10.0, z], [-10.0, 10.0, z]];
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, corners.to_vec());
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; 4]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.5, 0.5]; 4]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.5, 0.5]; 4]);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0; 4]; 4]);
        mesh.insert_indices(Indices::U32(vec![0, 1, 2, 0, 2, 3]));
        mesh
    };
    let back_mesh = world.resource_mut::<Assets<Mesh>>().add(quad(-6.0));
    let front_mesh = world.resource_mut::<Assets<Mesh>>().add(quad(-5.0));
    let back = world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
        base_color: Color::srgb(background, background, background),
        unlit: true,
        ..Default::default()
    });
    world.spawn((Mesh3d(back_mesh), MeshMaterial3d(back), Transform::default()));
    let mut image = Image::new_fill(
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        &texel,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = bevy::image::ImageSampler::nearest();
    let texture = world.resource_mut::<Assets<Image>>().add(image);
    let props = p2_particles::EmitterProperties { draw_style: style, ..Default::default() };
    let material = world.resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::new(texture, &props));
    let pixels = Arc::new(Mutex::new(Vec::new()));
    let store = pixels.clone();
    world.spawn(Readback::texture(target)).observe(move |event: On<ReadbackComplete>| {
        store.lock().expect("lock").clone_from(&event.data);
    });
    let at = (32 * 64 + 32) * 4;
    let bare = [(background * 255.0).round() as u8; 3];
    let pixel = || pixels.lock().expect("lock").get(at..at + 3).map(|p| [p[0], p[1], p[2]]);
    for _ in 0..2000 {
        app.update();
        if pixel().is_some_and(|p| p.iter().zip(bare).all(|(&a, b)| a.abs_diff(b) <= 1)) {
            break;
        }
    }
    app.world_mut().spawn((Mesh3d(front_mesh), MeshMaterial3d(material), Transform::default()));
    let mut last = None;
    let mut same = 0;
    for _ in 0..2000 {
        app.update();
        let Some(now) = pixel() else { continue };
        same = if last == Some(now) { same + 1 } else { 0 };
        last = Some(now);
        if same >= 10 && now.iter().zip(bare).any(|(&a, b)| a.abs_diff(b) > 1) {
            break;
        }
    }
    last.expect("no readback")
}

#[test]
#[ignore = "needs a GPU"]
fn fire_sprites_on_the_gpu_match_the_engine() {
    use p2_particles::DrawStyle;
    let texel = [255, 153, 51, 102];
    for style in [DrawStyle::Translucent, DrawStyle::Brighten] {
        for background in [64u8, 90, 115, 150] {
            let d = f32::from(background) / 255.0;
            let engine = [255u8, 153, 51].map(|s| {
                let s = f32::from(s) / 255.0;
                let out = if style == DrawStyle::Translucent { s + d } else { s + d * (1.0 - s) };
                (out.min(1.0) * 255.0).round() as u8
            });
            let gpu = drawn_over(style, texel, d);
            let tolerance = if background == 64 { 3 } else { 40 };
            for c in 0..3 {
                assert!(gpu[c].abs_diff(engine[c]) <= tolerance, "{style:?} over {background}: GPU {gpu:?} vs engine {engine:?}");
            }
        }
    }
}

mod emitter_drawing {
    use std::ops::RangeInclusive;
    use std::time::{Duration, Instant};

    use bevy::app::App;
    use bevy::asset::{Assets, RenderAssetUsages};
    use bevy::camera::visibility::Visibility;
    use bevy::camera::{Camera, Camera3d, ClearColorConfig};
    use bevy::color::Color;
    use bevy::ecs::prelude::{Entity, With, World};
    use bevy::image::Image;
    use bevy::math::Vec3;
    use bevy::mesh::Mesh;
    use bevy::pbr::{DistanceFog, FogFalloff, Material, MeshMaterial3d, StandardMaterial};
    use bevy::prelude::Transform;
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    use bevy::render::view::{DebandDither, Msaa, Tonemapping};
    use p2_bevy_assets::from_bevy;
    use p2_host::settings::{MODERN_GRAPHICS, MODERN_PARTICLE_LIGHT, Settings};
    use p2_particles::{
        BeamEnd, BeamEndPoint, BeamProperties, DrawStyle, Emitter, EmitterKind, EmitterProperties, EmitterSettings, MeshParticle, Range, RangeVector, ShapeExtend, SparkProperties,
        View,
    };
    use p2_render::effects::particle_draw::ParticleDrawPlugin;
    use p2_render::effects::particle_frame::{DrawnActor, DrawnEmitter, DrawnParticles, EmitterLook, EmitterShape, MeshEmitterLook};
    use p2_render::effects::particle_material::{ParticleMaterial, ParticlePlugin};
    use p2_render::modern::ModernFlags;
    use p2_render::world::blended::{BlendedMaterial, BlendedPlugin};
    use p2_render::world::scene::{MaterialImages, SectionView};
    use p2_render::world::translucent_order::TranslucentDraw;

    use super::common;

    const SIZE: u32 = 64;
    const CLEAR: [u8; 3] = [0, 255, 0];
    const FOG: [u8; 3] = [0, 0, 255];
    const TEXEL: [u8; 3] = [255, 128, 0];
    const DEPTH: f32 = 20.0;
    const ROWS: [f32; 3] = [5.0, 0.0, -5.0];
    const COLUMNS: [f32; 2] = [-4.0, 4.0];

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Look {
        Classic,
        Modern,
    }

    fn solid(world: &mut World, [r, g, b]: [u8; 3]) -> MaterialImages {
        let size = Extent3d { width: 1, height: 1, depth_or_array_layers: 1 };
        let image = Image::new_fill(size, TextureDimension::D2, &[r, g, b, 255], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
        MaterialImages { image: world.resource_mut::<Assets<Image>>().add(image), ..Default::default() }
    }

    fn scene() -> App {
        let mut app = App::new();
        common::headless_renderer(&mut app);
        app.add_plugins((ParticlePlugin, ParticleDrawPlugin, BlendedPlugin));
        app.finish();
        app.cleanup();
        let world = app.world_mut();
        let target = common::CapturedFrame::target(world, SIZE);
        let [r, g, b] = CLEAR;
        world.spawn((
            Camera3d::default(),
            Camera { clear_color: ClearColorConfig::Custom(Color::srgb_u8(r, g, b)), ..Default::default() },
            target,
            Tonemapping::None,
            DebandDither::Disabled,
            Msaa::Off,
            Transform::default(),
            DistanceFog { color: Color::srgb_u8(FOG[0], FOG[1], FOG[2]), falloff: FogFalloff::Linear { start: 1.0, end: DEPTH / 2.0 }, ..Default::default() },
        ));
        app
    }

    fn pixel_at(frame: &[u8], x: f32, y: f32) -> [u8; 3] {
        let half_height = DEPTH * std::f32::consts::FRAC_PI_8.tan();
        let texel = |along: f32| ((along / half_height + 1.0) * 0.5 * SIZE as f32) as usize;
        let at = (texel(-y) * SIZE as usize + texel(x)) * 4;
        [frame[at], frame[at + 1], frame[at + 2]]
    }

    fn still_frame(app: &mut App, ready: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let start = Instant::now();
        let (mut last, mut same) = (Vec::new(), 0);
        while start.elapsed() < Duration::from_secs(60) {
            app.update();
            let frame = common::CapturedFrame::take(app.world_mut());
            if common::compiling(app) {
                same = 0;
                continue;
            }
            let Some(frame) = frame else { continue };
            same = if frame == last { same + 1 } else { 0 };
            last = frame;
            if same >= 10 && ready(&last) {
                return last;
            }
        }
        assert!(same >= 10, "the picture never held still: {}", common::stuck_pipelines(app));
        last
    }

    fn settled(app: &mut App) -> [[[u8; 3]; 2]; 3] {
        let children = |frame: &[u8]| ROWS.map(|y| COLUMNS.map(|x| pixel_at(frame, x, y)));
        children(&still_frame(app, |frame| !children(frame).as_flattened().contains(&CLEAR)))
    }

    fn drawn_with<M: Material>(world: &mut World) -> usize {
        world.query_filtered::<&MeshMaterial3d<M>, With<TranslucentDraw>>().iter(world).count()
    }

    fn drawn_children(world: &mut World, parents: [Entity; 3]) -> [[Entity; 2]; 3] {
        let drawn: Vec<(Entity, TranslucentDraw)> = world.query::<(Entity, &TranslucentDraw)>().iter(world).map(|(entity, &part)| (entity, part)).collect();
        assert_eq!(drawn.len(), 6, "one mesh for each child");
        parents.map(|actor| {
            [0, 1].map(|order| drawn.iter().find(|(_, part)| *part == TranslucentDraw::Part { actor, order }).expect("a mesh for the child").0)
        })
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn sibling_mesh_emitters_keep_their_own_fog_as_it_changes() {
        let mut app = scene();
        let world = app.world_mut();
        let mesh = world.resource_mut::<Assets<Mesh>>().add(common::quad(2.0, 0.0, [1.0; 4]));
        let (texture, black) = (solid(world, TEXEL), solid(world, [0; 3]));
        let plain = SectionView::textured(mesh, Some(texture));
        let glowing = SectionView { glow: Some(black.image), ..plain.clone() };
        let rows = [(plain.clone(), true), (glowing, true), (plain, false)];
        let parents = ROWS.map(|_| world.spawn((Transform::default(), Visibility::default())).id());
        let child = |x, y| {
            let particle = MeshParticle { location: from_bevy([x, y, -DEPTH]).into(), spin: [0; 3].into(), frame: [0; 3].into(), size: [1.0; 3].into(), color: [255; 4] };
            DrawnEmitter { meshes: vec![particle], ..DrawnEmitter::default() }
        };
        world.resource_mut::<DrawnParticles>().actors = parents
            .iter()
            .zip(ROWS)
            .map(|(&parent, y)| DrawnActor { parent, seen: true, drawn: true, emitters: COLUMNS.map(|x| child(x, y)).into(), ..DrawnActor::default() })
            .collect();

        let mut held: Option<([bool; 2], [[Entity; 2]; 3])> = None;
        for look in [Look::Classic, Look::Modern] {
            if look == Look::Modern {
                app.insert_resource(ModernFlags { bits: 1, ..Default::default() });
                app.insert_resource(Settings::read(|query| if query == MODERN_GRAPHICS { "True".to_owned() } else { String::new() }));
            }
            for fogless in [[false, false], [false, true], [true, false], [true, true]] {
                let kept = |order: usize| held.filter(|(was, _)| was[order] == fogless[order]).map(|(_, children)| children);
                let mut drawn = app.world_mut().resource_mut::<DrawnParticles>();
                for (&parent, (section, use_mesh_blend_mode)) in parents.iter().zip(&rows) {
                    for (order, disable_fogging) in fogless.into_iter().enumerate().filter(|&(order, _)| kept(order).is_none()) {
                        let props = EmitterProperties {
                            kind: EmitterKind::Mesh,
                            draw_style: DrawStyle::Regular,
                            use_mesh_blend_mode: *use_mesh_blend_mode,
                            disable_fogging,
                            ..EmitterProperties::default()
                        };
                        drawn.born_meshes.push(MeshEmitterLook { parent, order: order as u32, sections: vec![section.clone()], props });
                    }
                }

                let shown = settled(&mut app);
                let expected = fogless.map(|clear| if clear { TEXEL } else { FOG });
                for (row, pixels) in ["StandardMaterial", "BlendedMaterial", "ParticleMaterial"].into_iter().zip(shown) {
                    let near = pixels.as_flattened().iter().zip(expected.as_flattened()).all(|(&a, &b)| a.abs_diff(b) <= 2);
                    assert!(near, "{look:?}, {row}, DisableFogging {fogless:?}: drawn {pixels:?}, expected {expected:?}");
                }

                let world = app.world_mut();
                assert_eq!([drawn_with::<StandardMaterial>(world), drawn_with::<BlendedMaterial>(world), drawn_with::<ParticleMaterial>(world)], [2; 3]);
                let children = drawn_children(world, parents);
                for order in 0..2 {
                    if let Some(before) = kept(order) {
                        assert_eq!(children.map(|row| row[order]), before.map(|row| row[order]), "{look:?}, {fogless:?}: child {order} did not change");
                    }
                }
                held = Some((fogless, children));
            }
        }
    }

    const WHOLE: [f32; 4] = [-9.0, 9.0, -9.0, 9.0];
    const KINDS: [(EmitterKind, [u8; 3], [f32; 4], RangeInclusive<usize>); 5] = [
        (EmitterKind::Sprite, [255, 0, 0], [-4.0, -1.0, 0.5, 3.5], 40..=80),
        (EmitterKind::SuperSprite, [255; 3], [1.0, 4.0, 0.5, 3.5], 40..=80),
        (EmitterKind::Strip, [255, 255, 0], WHOLE, 300..=1000),
        (EmitterKind::Beam, [255, 0, 255], [-4.5, -0.5, -3.0, -1.0], 30..=65),
        (EmitterKind::Spark, [0, 255, 255], [0.0, 5.0, -2.5, -1.5], 12..=34),
    ];
    const ARCH: [[f32; 2]; 4] = [[-7.0, -7.0], [-5.0, 5.0], [5.0, 5.0], [7.0, -7.0]];

    fn near(pixel: [u8; 3], color: [u8; 3]) -> bool {
        pixel.iter().zip(color).all(|(&a, b)| a.abs_diff(b) <= 2)
    }

    fn covered(frame: &[u8], color: [u8; 3], [left, right, bottom, top]: [f32; 4]) -> usize {
        let half_height = DEPTH * std::f32::consts::FRAC_PI_8.tan();
        let along = |texel: usize| ((texel as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0) * half_height;
        let pixels = frame.as_chunks::<4>().0.iter().enumerate();
        pixels
            .filter(|&(i, &[r, g, b, _])| {
                let (x, y) = (along(i % SIZE as usize), -along(i / SIZE as usize));
                (left..=right).contains(&x) && (bottom..=top).contains(&y) && near([r, g, b], color)
            })
            .count()
    }

    fn exactly(v: [f32; 3]) -> RangeVector {
        let [x, y, z] = v.map(|v| Range::new(v, v));
        RangeVector { x, y, z }
    }

    fn simulated() -> Emitter {
        let at = |x: f32, y: f32| from_bevy([x, y, 0.0]);
        let on_plane = |[x, y]: [f32; 2]| from_bevy([x, y, -DEPTH]);
        let [sprite, super_sprite, strip, beam, spark] = KINDS.map(|(kind, color, ..)| EmitterProperties {
            kind,
            draw_style: DrawStyle::Regular,
            disable_fogging: true,
            max_particles: 1,
            automatic_initial_spawning: false,
            initial_particles_per_second: 1.0,
            lifetime_range: Range::new(100.0, 100.0),
            seconds_before_inactive: 0.0,
            start_size_range: RangeVector::splat(1.0, 1.0),
            color_multiplier_range: exactly(color.map(|c| f32::from(c) / 255.0)),
            ..EmitterProperties::default()
        });
        let line = on_plane([2.5, 2.0]).into();
        let end = BeamEndPoint { actor_tag: String::new(), offset: exactly(at(3.0, 0.0)), weight: 1.0 };
        let children = vec![
            EmitterProperties { start_location_offset: at(-2.5, 2.0).into(), ..sprite },
            EmitterProperties { location_shape_extend: ShapeExtend::Line, line_start: line, line_end: line, ..super_sprite },
            EmitterProperties { max_particles: 5, start_size_range: RangeVector::splat(0.7, 0.7), ..strip },
            EmitterProperties {
                start_location_offset: at(-4.0, -2.0).into(),
                start_size_range: RangeVector::splat(0.5, 0.5),
                beam: BeamProperties { end_by: BeamEnd::Offset, end_points: vec![end], ..BeamProperties::default() },
                ..beam
            },
            EmitterProperties {
                start_location_offset: at(0.5, -2.0).into(),
                start_velocity_range: exactly(at(1.0, 0.0)),
                spark: SparkProperties { time_between_segments_range: Range::new(1.0, 1.0), ..SparkProperties::default() },
                ..spark
            },
        ];
        let mut simulation = Emitter::new(EmitterSettings::default(), children, 1);
        for place in [[0.0; 2]].into_iter().chain(ARCH) {
            simulation.tick(1.0, on_plane(place).into(), [0; 3].into());
        }
        simulation
    }

    fn drawn_child(simulation: &Emitter, index: usize) -> DrawnEmitter {
        let props = simulation.emitters()[index].props();
        let shape = EmitterShape { kind: props.kind, facing: None, beam_scale: [props.beam.u_scale, props.beam.v_scale], sheets: props.beam.sheets() };
        let mut drawn = DrawnEmitter { shape, ..DrawnEmitter::default() };
        if matches!(props.kind, EmitterKind::Sprite | EmitterKind::SuperSprite) {
            let view = View { location: [0.0; 3].into(), right: from_bevy([1.0, 0.0, 0.0]).into(), up: from_bevy([0.0, 1.0, 0.0]).into() };
            drawn.sprites.extend(simulation.sprites(index, view));
        }
        simulation.strip_into(index, &mut drawn.strip);
        simulation.beams_into(index, &mut drawn.beams);
        simulation.sparks_into(index, &mut drawn.sparks);
        drawn
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn sprite_pixels_follow_live_particle_lighting_without_confusing_dark_and_unlit() {
        use p2_host::settings::MODERN_SOFT_PARTICLES;
        use p2_render::lighting::actor_light::LightEnvironment;
        use p2_render::world::{frame_facts::FrameFacts, view::ShownScene};

        let mut app = scene();
        let simulation = simulated();
        let world = app.world_mut();
        let image = solid(world, [255; 3]).image;
        let parent = world.spawn((Transform::default(), Visibility::default())).id();
        let props = simulation.emitters()[1].props().clone();
        let emitters = vec![drawn_child(&simulation, 1)];
        let mut drawn = world.resource_mut::<DrawnParticles>();
        drawn.born.push(EmitterLook { parent, order: 0, after_serial: 0, image, props, name: String::new(), fogless: false });
        drawn.actors = vec![DrawnActor { parent, seen: true, drawn: true, emitters, ..DrawnActor::default() }];

        let check = |app: &mut App, expected, why: &str| {
            let at = |frame: &[u8]| pixel_at(frame, 2.5, 2.0);
            let shown = at(&still_frame(app, |frame| at(frame) != CLEAR));
            assert!(near(shown, expected), "{why} gave {shown:?}, expected {expected:?}");
        };
        let modern = |level: &str| Settings::read(|query| match query {
            MODERN_GRAPHICS => "True".to_owned(),
            MODERN_PARTICLE_LIGHT => level.to_owned(),
            MODERN_SOFT_PARTICLES => "0".to_owned(),
            _ => String::new(),
        });
        let room = |color| ShownScene {
            lighting: Some(LightEnvironment::new(Default::default(), vec![color], 1.0).into()),
            ..Default::default()
        };
        app.insert_resource(FrameFacts { in_play: true, ..Default::default() });
        app.insert_resource(room([0.0; 3]));
        check(&mut app, [255; 3], "Classic");
        app.insert_resource(ModernFlags { bits: 1, ..Default::default() });
        app.insert_resource(modern("1"));
        check(&mut app, [255; 3], "Modern before the first light sample");
        app.world_mut().resource_mut::<DrawnParticles>().actors[0].place = Some([0.0; 3].into());
        check(&mut app, [0; 3], "a dark room");
        app.insert_resource(room([0.25, 0.5, 0.125]));
        app.world_mut().resource_mut::<DrawnParticles>().actors[0].place = Some([32.0, 0.0, 0.0].into());
        check(&mut app, [64, 128, 32], "zone ambient");
        app.insert_resource(modern("0"));
        check(&mut app, [255; 3], "lighting off");
        app.insert_resource(modern("1"));
        check(&mut app, [64, 128, 32], "lighting back on");
        app.insert_resource(ModernFlags::default());
        app.insert_resource(Settings::default());
        check(&mut app, [255; 3], "Classic again");
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn simulated_sprites_strips_beams_and_sparks_draw_in_place_then_clear() {
        let mut app = scene();
        let simulation = simulated();
        let world = app.world_mut();
        let texture = solid(world, [255; 3]).image;
        let parent = world.spawn((Transform::default(), Visibility::default())).id();
        let emitters = (0..KINDS.len()).map(|index| drawn_child(&simulation, index)).collect();
        world.resource_mut::<DrawnParticles>().actors = vec![DrawnActor { parent, seen: true, drawn: true, eye: Some(Vec3::ZERO), emitters, ..DrawnActor::default() }];
        let pixels = (SIZE * SIZE) as usize;

        for look in [Look::Classic, Look::Modern] {
            if look == Look::Modern {
                app.insert_resource(ModernFlags { bits: 1, ..Default::default() });
                app.insert_resource(Settings::read(|query| match query {
                    MODERN_GRAPHICS => "True".to_owned(),
                    MODERN_PARTICLE_LIGHT => "False".to_owned(),
                    _ => String::new(),
                }));
            }
            let born = (0..).zip(simulation.emitters()).map(|(order, child)| EmitterLook {
                parent,
                order,
                after_serial: 0,
                image: texture.clone(),
                props: child.props().clone(),
                name: String::new(),
                fogless: false,
            });
            app.world_mut().resource_mut::<DrawnParticles>().born.extend(born);
            let frame = still_frame(&mut app, |frame| KINDS.iter().all(|(_, color, ..)| covered(frame, *color, WHOLE) > 0));
            let mut total = covered(&frame, CLEAR, WHOLE);
            for (kind, color, region, expected) in KINDS {
                let (inside, all) = (covered(&frame, color, region), covered(&frame, color, WHOLE));
                assert!(expected.contains(&inside), "{look:?} {kind:?}: {inside} pixels in its place, expected {expected:?}, {all} in the picture");
                assert_eq!(inside, all, "{look:?} {kind:?} is drawn outside its place");
                total += all;
            }
            assert_eq!(total, pixels, "{look:?}: pixels of no child's colour");
            let strip_at = |y| near(pixel_at(&frame, 0.0, y), [255, 255, 0]);
            assert_eq!((strip_at(5.0), strip_at(6.4)), (look == Look::Classic, look == Look::Modern), "{look:?}: the strip's top, straight and curved");

            app.world_mut().resource_mut::<DrawnParticles>().cleared.extend((0..).take(KINDS.len()).map(|order| (parent, order)));
            let frame = still_frame(&mut app, |frame| covered(frame, CLEAR, WHOLE) == pixels);
            assert_eq!(covered(&frame, CLEAR, WHOLE), pixels, "{look:?}: something is left of the cleared children");
            let world = app.world_mut();
            assert_eq!(world.query::<&TranslucentDraw>().iter(world).count(), 0, "{look:?}: a cleared child keeps its mesh");
        }
    }
}
