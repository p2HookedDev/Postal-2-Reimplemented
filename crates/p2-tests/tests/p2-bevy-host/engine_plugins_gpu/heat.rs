#[path = "../../p2-render/common/alpha_bitmap.rs"]
mod alpha_bitmap;

use bevy::app::{App, PluginGroup};
use bevy::asset::{Assets, Handle};
use bevy::color::Color;
use bevy::ecs::prelude::{Entity, With, World};
use bevy::math::{UVec2, Vec3};
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::prelude::Transform;
use p2_bevy_assets::from_bevy;
use p2_host::settings::{
    MODERN_ANTI_ALIASING, MODERN_AO, MODERN_BLOOM, MODERN_CONTACT_SHADOWS, MODERN_FIRE_LIGHT, MODERN_GRAPHICS, MODERN_INDIRECT, MODERN_REFLECTIONS, MODERN_SHARPEN, MODERN_VIGNETTE, Settings,
};
use p2_render::P2RenderPlugins;
use p2_render::world::frame_facts::{FrameFacts, Glow, GlowSource};
use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
use p2_render::world::view::{MainView, SceneView};

use super::{common, run_until_compiled, started_engine};

const SIDE: u32 = 512;
const FOV: f32 = 90.0;
const BRIGHT: f32 = 0.85;
const BRIGHT_BYTE: u8 = 200;
const FAINT_BYTE: u8 = 24;

const BARS: [f32; 3] = [-11.0, 0.0, 11.0];
const BAR_DEPTH: f32 = 70.0;
const BAR_HALF: Vec3 = Vec3::new(2.3, 40.0, 1.0);
const GREEN_DEPTH: f32 = 200.0;
const BLUE_DEPTH: f32 = 199.0;
const BLUE_STEP: f32 = 6.4;
const BLUE_HALF: Vec3 = Vec3::new(1.6, 240.0, 1.0);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Fire {
    Behind,
    Aside,
    InFront,
}
const FIRES_AT_ONCE: usize = 8;

const BESIDE: usize = 12;
const NEAR_FIRE_FROM: usize = 440;
const MOVED: usize = 100;

fn is_bar([red, green, blue, _]: [u8; 4]) -> bool {
    red > BRIGHT_BYTE && green.max(blue) < FAINT_BYTE
}

fn is_background([red, green, blue, _]: [u8; 4]) -> bool {
    red < FAINT_BYTE && green.max(blue) > BRIGHT_BYTE && green.min(blue) < FAINT_BYTE
}

fn moved(still: [u8; 4], heated: [u8; 4]) -> bool {
    still.iter().zip(heated).any(|(&before, after)| before.abs_diff(after) > FAINT_BYTE)
}

fn pixels(app: &mut App) -> Option<Vec<u8>> {
    let frame = common::CapturedFrame::take(app.world_mut())?;
    assert_eq!(frame.len(), (SIDE * SIDE * 4) as usize);
    Some(frame)
}

fn unlit(world: &mut World, base_color: Color) -> MeshMaterial3d<StandardMaterial> {
    MeshMaterial3d(world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial { base_color, unlit: true, ..Default::default() }))
}

enum Bars {
    Opaque,
    AlphaTexture,
}

fn fill_scene(world: &mut World, bars: Bars) {
    let square: Handle<Mesh> = world.resource_mut::<Assets<Mesh>>().add(common::quad(1.0, 0.0, [1.0; 4]));
    let green = unlit(world, Color::srgb(0.0, BRIGHT, 0.0));
    let blue = unlit(world, Color::srgb(0.0, 0.0, BRIGHT));
    world.spawn((Mesh3d(square.clone()), green, Transform::from_xyz(0.0, 0.0, -GREEN_DEPTH).with_scale(Vec3::splat(240.0))));
    for stripe in -36..=36 {
        world.spawn((Mesh3d(square.clone()), blue.clone(), Transform::from_xyz(stripe as f32 * BLUE_STEP, 0.0, -BLUE_DEPTH).with_scale(BLUE_HALF)));
    }
    let places = BARS.map(|x| Transform::from_xyz(x, 0.0, -BAR_DEPTH).with_scale(BAR_HALF));
    match bars {
        Bars::Opaque => {
            let red = unlit(world, Color::srgb(BRIGHT, 0.0, 0.0));
            for place in places {
                world.spawn((Mesh3d(square.clone()), red.clone(), place));
            }
        }
        Bars::AlphaTexture => {
            let section = alpha_bitmap::section(world, square, vec![([4, 4], alpha_bitmap::block(0xf800, 0xff).to_vec())]);
            let base = section.layers.lit(StandardMaterial { base_color_texture: section.texture, alpha_mode: section.alpha_mode, unlit: true, ..Default::default() });
            let red = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base, extension: DynamicLit::new(&section.layers) });
            for place in places {
                world.spawn((Mesh3d(section.mesh.clone()), MeshMaterial3d(red.clone()), place));
            }
        }
    }
}

fn fires(source: Fire) -> [GlowSource; FIRES_AT_ONCE] {
    let at = match source {
        Fire::Behind => [0.0, -57.6, -160.0],
        Fire::Aside => [156.0, 0.0, -130.0],
        Fire::InFront => [0.0, -57.6, -130.0],
    };
    [GlowSource { location: from_bevy(at).into(), kind: Glow::Fire { life_left: 0.0 } }; FIRES_AT_ONCE]
}

#[test]
#[ignore = "needs a GPU"]
fn heat_never_pulls_a_nearer_object_into_the_background() {
    check_edges(Bars::Opaque);
}

#[test]
#[ignore = "needs a GPU"]
fn heat_respects_a_dxt3_surface_that_writes_depth_after_the_prepass() {
    check_edges(Bars::AlphaTexture);
}

fn check_edges(bars: Bars) {
    let mut app = started_engine(P2RenderPlugins.build());
    let world = app.world_mut();
    world.insert_resource(Settings::read(|query| {
        let value = match query {
            MODERN_GRAPHICS => "True",
            MODERN_FIRE_LIGHT => "1",
            MODERN_ANTI_ALIASING | MODERN_SHARPEN | MODERN_BLOOM | MODERN_VIGNETTE | MODERN_REFLECTIONS | MODERN_AO | MODERN_CONTACT_SHADOWS | MODERN_INDIRECT => "0",
            _ => "",
        };
        value.to_owned()
    }));
    world.resource_mut::<MainView>().viewport = Some((UVec2::ZERO, UVec2::splat(SIDE)));
    world.resource_mut::<FrameFacts>().fov = FOV;
    let target = common::CapturedFrame::target(world, SIDE);
    let eye = world.query_filtered::<Entity, With<SceneView>>().single(world).expect("one scene camera");
    world.entity_mut(eye).insert(target);
    fill_scene(world, bars);

    let mut reference = Vec::new();
    run_until_compiled(&mut app, |app| {
        reference = pixels(app).ok_or("no frame without heat")?;
        let still = reference.as_chunks::<4>().0;
        let bars = still.iter().filter(|&&pixel| is_bar(pixel)).count();
        let background = still.iter().filter(|&&pixel| is_background(pixel)).count();
        if bars > 0 && background > 0 && bars + background == still.len() { Ok(()) } else { Err(format!("{bars} bar and {background} background pixels without heat")) }
    });

    let still = reference.as_chunks::<4>().0;
    let side = SIDE as usize;
    let beside_bars: Vec<bool> = still
        .chunks(side)
        .flat_map(|row| (0..side).map(move |x| is_background(row[x]) && row[x.saturating_sub(BESIDE)..(x + BESIDE + 1).min(side)].iter().any(|&pixel| is_bar(pixel))))
        .collect();

    let mut changes = |sources: &[Fire]| {
        app.world_mut().resource_mut::<FrameFacts>().glows = sources.iter().copied().flat_map(fires).collect();
        let mut frame = Vec::new();
        run_until_compiled(&mut app, |app| {
            frame = pixels(app).ok_or("no frame with heat")?;
            let heated = frame.as_chunks::<4>().0;
            let mut beside = 0;
            let mut right = 0;
            for (index, (&before, &after)) in still.iter().zip(heated).enumerate() {
                if after[0] < FAINT_BYTE && moved(before, after) {
                    beside += usize::from(beside_bars[index]);
                    right += usize::from(index % side >= NEAR_FIRE_FROM);
                }
            }
            let active = |count: usize, wanted: bool| if wanted { count > MOVED } else { count == 0 };
            if active(beside, sources.iter().any(|&s| s != Fire::Aside)) && active(right, sources.contains(&Fire::Aside)) {
                Ok(())
            } else {
                Err(format!("{sources:?}: {beside} pixels moved beside the bars, {right} on the right"))
            }
        });
        let pairs = || still.iter().copied().zip(frame.as_chunks::<4>().0.iter().copied());
        let bars = pairs().filter(|&(before, after)| is_bar(before) && moved(before, after)).count();
        let leaks = pairs().filter(|&(before, after)| is_background(before) && after[0] > FAINT_BYTE).count();
        (bars, leaks)
    };
    let protected = [changes(&[Fire::Behind]), changes(&[Fire::Aside]), changes(&[Fire::Behind, Fire::Aside])];
    assert_eq!(protected, [(0, 0); 3], "(moved bar pixels, red outside) for heat behind, aside and both");
    let (bars, outside) = changes(&[Fire::InFront]);
    assert!(bars > MOVED && outside > MOVED, "heat in front must bend the edges, got {bars} inside and {outside} outside");
}
