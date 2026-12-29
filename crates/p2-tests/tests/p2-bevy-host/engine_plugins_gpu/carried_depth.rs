use std::time::Instant;

use bevy::app::App;
use bevy::asset::{Assets, Handle};
use bevy::camera::visibility::RenderLayers;
use bevy::color::Color;
use bevy::material::AlphaMode;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MaterialExtension, MeshMaterial3d, StandardMaterial};
use bevy::prelude::Transform;
use bevy::render::RenderApp;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor};
use bevy::shader::{Shader, ShaderRef};
use p2_handoff::SlotPlan;
use p2_render::world::frame_facts::HudView;
use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
use p2_render::world::view::FIRST_OVERLAY_LAYER;

use super::super::carried::DEPTH_LABEL;
use super::super::{COMPILE_TIMEOUT, common, run_until_compiled};
use super::{CELLS, CLASSIC, MODERN, display, hud_app, marker, objects, readback};

const REAR: [bool; 4] = [false, false, true, true];
const FRONT: [bool; 4] = [true, true, false, false];

fn depth_without_colour(app: &App, front: &Handle<Shader>) -> bool {
    let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
    let pending = cache.pipelines().find_map(|pipeline| {
        let PipelineDescriptor::RenderPipelineDescriptor(desc) = &pipeline.descriptor else { return None };
        let matches = desc.fragment.as_ref().is_some_and(|fs| fs.shader == *front);
        (matches && !matches!(pipeline.state, CachedPipelineState::Ok(_))).then_some(desc)
    });
    let Some(desc) = pending else { return false };
    let mut depth = (**desc).clone();
    depth.fragment = None;
    depth.label = Some(DEPTH_LABEL.into());
    cache.pipelines().any(|pipeline| {
        matches!(&pipeline.descriptor, PipelineDescriptor::RenderPipelineDescriptor(check) if **check == depth) && matches!(pipeline.state, CachedPipelineState::Ok(_))
    })
}

fn wait_for_item(app: &mut App, wanted: [bool; 4]) {
    run_until_compiled(app, |app| {
        let picture = readback(app).ok_or("no picture")?;
        marker(app, &picture)?;
        let seen = objects(&picture);
        if seen == wanted { Ok(()) } else { Err(format!("expected {wanted:?}, saw {seen:?}")) }
    });
}

fn rear_item(app: &mut App) -> Handle<Mesh> {
    let world = app.world_mut();
    let square = common::quad(100.0, -400.0, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_UV_1);
    let mesh = world.resource_mut::<Assets<Mesh>>().add(square);
    let blue = StandardMaterial { base_color: Color::srgb(0.0, 0.0, 1.0), unlit: true, ..Default::default() };
    let rear = world.resource_mut::<Assets<StandardMaterial>>().add(blue);
    world.resource_mut::<HudView>().overlays = vec![SlotPlan { fov: 90.0, clear_z: true }];
    world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(rear), Transform::IDENTITY, RenderLayers::layer(FIRST_OVERLAY_LAYER)));
    wait_for_item(app, REAR);
    mesh
}

#[test]
#[ignore = "needs a GPU"]
fn a_carried_item_waiting_for_colour_does_not_hide_the_ready_item_behind_it() {
    let mut app = hud_app(CLASSIC);
    let mesh = rear_item(&mut app);

    let ShaderRef::Handle(front_shader) = DynamicLit::fragment_shader() else { panic!("no mesh fragment handle") };
    let world = app.world_mut();
    let held = world.resource_mut::<Assets<Shader>>().remove(front_shader.id()).expect("the mesh fragment");
    let green = StandardMaterial { base_color: Color::srgb(0.0, 1.0, 0.0), unlit: true, ..Default::default() };
    let front = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base: green, extension: DynamicLit::default() });
    world.spawn((Mesh3d(mesh), MeshMaterial3d(front), Transform::from_xyz(0.0, 0.0, 130.0), RenderLayers::layer(FIRST_OVERLAY_LAYER)));

    let started = Instant::now();
    let mut checked = [false; CELLS as usize];
    while checked.contains(&false) {
        app.update();
        let picture = readback(&mut app).expect("a fresh image");
        let frame = marker(&app, &picture).expect("the HUD is still drawing");
        assert!(started.elapsed() < COMPILE_TIMEOUT, "the matching depth pipeline never became ready");
        if depth_without_colour(&app, &front_shader) {
            let cell = frame % CELLS;
            assert_eq!(objects(&picture), REAR, "an invisible front item occluded the rear with the marker at cell {cell}");
            checked[cell as usize] = true;
        }
    }

    app.world_mut().resource_mut::<Assets<Shader>>().insert(front_shader.id(), held).expect("restore the fragment shader");
    wait_for_item(&mut app, FRONT);
}

#[test]
#[ignore = "needs a GPU"]
fn transparent_samples_leave_the_rear_item_visible() {
    for (format, samples) in [(CLASSIC, 1), (CLASSIC, 4), (MODERN, 4)] {
        let mut app = hud_app(format);
        app.world_mut().insert_resource(display(format, samples));
        let mesh = rear_item(&mut app);
        let world = app.world_mut();
        let green = StandardMaterial {
            base_color: Color::srgb(0.0, 1.0, 0.0),
            alpha_mode: AlphaMode::AlphaToCoverage,
            unlit: true,
            ..Default::default()
        };
        let front = world.resource_mut::<Assets<StandardMaterial>>().add(green);
        world.spawn((Mesh3d(mesh), MeshMaterial3d(front.clone()), Transform::from_xyz(0.0, 0.0, 130.0), RenderLayers::layer(FIRST_OVERLAY_LAYER)));
        wait_for_item(&mut app, FRONT);
        app.world_mut().resource_mut::<Assets<StandardMaterial>>().get_mut(&front).unwrap().base_color = Color::srgba(0.0, 1.0, 0.0, 0.0);
        run_until_compiled(&mut app, |app| {
            let picture = readback(app).ok_or("no picture")?;
            marker(app, &picture)?;
            if objects(&picture) == FRONT { Err("the opaque front is still showing".to_owned()) } else { Ok(()) }
        });
        for _ in 0..8 {
            app.update();
            let picture = readback(&mut app).expect("a fresh image");
            assert_eq!(objects(&picture), REAR, "{format:?}, Classic samples {samples}");
        }
    }
}
