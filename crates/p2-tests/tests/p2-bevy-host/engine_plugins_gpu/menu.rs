#[path = "menu_background.rs"]
mod background;
#[path = "carried_depth.rs"]
mod depth;

use bevy::app::{App, PluginGroup, PreUpdate};
use bevy::asset::Assets;
use bevy::camera::ClearColor;
use bevy::camera::visibility::RenderLayers;
use bevy::color::Color;
use bevy::diagnostic::FrameCount;
use bevy::ecs::prelude::{Entity, IntoScheduleConfigs, Local, Query, Res, ResMut, With, World};
use bevy::ecs::system::SystemParam;
use bevy::image::Image;
use bevy::math::UVec2;
use bevy::mesh::{Mesh, Mesh3d};
use bevy::pbr::{MeshMaterial3d, StandardMaterial};
use bevy::prelude::Transform;
use bevy::render::RenderApp;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor, PollType, RenderPipelineDescriptor, TextureFormat};
use bevy::render::renderer::RenderDevice;
use bevy::render::sync_world::MainEntity;
use bevy::window::{PrimaryWindow, Window};
use bevy_egui::render::EGUI_SHADER_HANDLE;
use bevy_egui::render::systems::EguiPipelines;
use bevy_egui::{EguiContexts, EguiInput, EguiPreUpdateSet, EguiPrimaryContextPass, egui};
use p2_bevy_host::P2EnginePlugins;
use p2_handoff::{CanvasItem, ERenderStyle};
use p2_host::settings::{GAMMA, MODERN_GRAPHICS, MSAA, Settings};
use p2_render::effects::animated_images::AnimatedImages;
use p2_render::hud::canvas::{CanvasFont, CanvasImage, CanvasPainter, CanvasSource, CanvasStores};
use p2_render::world::mesh_light::{DynamicLit, MeshLitMaterial};
use p2_render::world::view::{HudCamera, MainView, SKY_LAYER};

use super::{COMPILE_TIMEOUT, SIZE, common, run_until_compiled, started_engine};

const CLASSIC: TextureFormat = TextureFormat::Rgba8UnormSrgb;
const MODERN: TextureFormat = TextureFormat::Rgba16Float;
const ACROSS: u32 = 8;
const CELL: u32 = SIZE / ACROSS;
const CELLS: u32 = ACROSS * ACROSS;
const MARKER: [u8; 4] = [255, 64, 32, 255];
const HUD_FRAGMENT: &str = "hud_fragment";

fn display(format: TextureFormat, classic_samples: u32) -> Settings {
    with_gamma(format, classic_samples, "2")
}

fn with_gamma(format: TextureFormat, classic_samples: u32, gamma: &str) -> Settings {
    Settings::read(|query| match query {
        MODERN_GRAPHICS if format == MODERN => "True".to_owned(),
        GAMMA => gamma.to_owned(),
        MSAA => classic_samples.to_string(),
        _ => String::new(),
    })
}

fn other(format: TextureFormat) -> TextureFormat {
    if format == CLASSIC { MODERN } else { CLASSIC }
}

fn corner(cell: u32) -> UVec2 {
    UVec2::new(cell % ACROSS, cell / ACROSS) * CELL
}

struct MarkerSource;

impl CanvasSource for MarkerSource {
    fn texture(&mut self, _: &str, images: &mut Assets<Image>) -> Option<Option<CanvasImage>> {
        Some(Some(CanvasImage { image: images.add(Image::default()), texels: egui::Vec2::splat(1.0), pass: None, uv: Vec::new(), animation: None }))
    }

    fn font(&mut self, _: &str, _: &mut Assets<Image>) -> Option<Option<CanvasFont>> {
        None
    }
}

fn move_pointer(mut inputs: Query<&mut EguiInput>, frame: Res<FrameCount>) {
    let at = corner(frame.0 % CELLS).as_vec2();
    for mut input in &mut inputs {
        input.0.events.push(egui::Event::PointerMoved(egui::pos2(at.x, at.y)));
    }
}

#[derive(SystemParam)]
struct Canvas<'w, 's> {
    contexts: EguiContexts<'w, 's>,
    painter: Local<'s, CanvasPainter>,
    images: ResMut<'w, Assets<Image>>,
    animated: ResMut<'w, AnimatedImages>,
    view: ResMut<'w, MainView>,
}

impl Canvas<'_, '_> {
    fn paint(&mut self, ctx: &egui::Context, position: [f32; 2], size: [f32; 2], color: [u8; 4]) {
        let tile = CanvasItem::Tile { material: "marker".into(), position, size, uv: [0.0, 0.0, 1.0, 1.0], color, style: ERenderStyle::Normal as u8 };
        let mut stores = CanvasStores { contexts: &mut self.contexts, images: &mut self.images, animated: &mut self.animated };
        self.painter.paint_canvas(ctx, ctx.viewport_rect(), &[tile], &mut self.view, &mut MarkerSource, &mut stores);
    }
}

fn paint_marker(mut canvas: Canvas) -> bevy::ecs::error::Result {
    let ctx = canvas.contexts.ctx_mut()?.clone();
    let Some(at) = ctx.input(|i| i.pointer.latest_pos()) else { return Ok(()) };
    canvas.paint(&ctx, [at.x, at.y], [CELL as f32; 2], MARKER);
    Ok(())
}

fn captured_app(settings: Settings) -> App {
    let mut app = started_engine(P2EnginePlugins.build());
    let world = app.world_mut();
    world.insert_resource(settings);
    world.spawn((Window { resolution: (SIZE, SIZE).into(), ..Default::default() }, PrimaryWindow));
    super::capture_game_view(world);
    app
}

fn hud_app(format: TextureFormat) -> App {
    let mut app = captured_app(display(format, 1));
    app.add_systems(PreUpdate, move_pointer.after(EguiPreUpdateSet::ProcessInput).before(EguiPreUpdateSet::BeginPass));
    app.add_systems(EguiPrimaryContextPass, paint_marker);
    app
}

fn readback(app: &mut App) -> Option<Vec<u8>> {
    let device = app.sub_app(RenderApp).world().resource::<RenderDevice>();
    device.poll(PollType::Wait { submission_index: None, timeout: Some(COMPILE_TIMEOUT) }).expect("the GPU finishes the frame");
    common::CapturedFrame::take(app.world_mut())
}

fn objects(picture: &[u8]) -> [bool; 4] {
    let mut count = [0; 4];
    for (i, &[red, green, blue, _]) in picture.as_chunks::<4>().0.iter().enumerate() {
        let bright = |c: u8, other: u8| c > 170 && c.saturating_sub(red.max(other)) > 65;
        if bright(green, blue) {
            count[usize::from(i % SIZE as usize >= SIZE as usize / 2)] += 1;
        } else if bright(blue, green) {
            count[2 + usize::from(i / SIZE as usize >= SIZE as usize / 2)] += 1;
        }
    }
    count.map(|n| n >= CELL * CELL)
}

fn marker(app: &App, picture: &[u8]) -> Result<u32, String> {
    assert_eq!(picture.len(), (SIZE * SIZE * 4) as usize);
    let sample = |cell| {
        let at = corner(cell) + CELL / 2;
        let offset = ((at.y * SIZE + at.x) * 4) as usize;
        &picture[offset..offset + 3]
    };
    let lit: Vec<_> = (0..CELLS).filter(|&cell| sample(cell)[0] > 230).collect();
    let [cell] = lit[..] else { return Err(format!("the menu marker lit cells {lit:?}")) };
    let rgb = sample(cell);
    if rgb.iter().zip([255, 128, 90]).any(|(channel, expected)| channel.abs_diff(expected) > 4) {
        return Err(format!("marker in cell {cell} has colour {rgb:?} after gamma"));
    }
    let latest = app.world().resource::<FrameCount>().0 - 1;
    let age = (latest % CELLS + CELLS - cell) % CELLS;
    latest.checked_sub(age).ok_or_else(|| format!("cell {cell} before frame {latest}"))
}

fn shown_frame(app: &mut App) -> Option<Result<u32, String>> {
    readback(app).map(|picture| marker(app, &picture))
}

fn settle(app: &mut App) -> u32 {
    let mut shown = None;
    run_until_compiled(app, |app| {
        shown = Some(shown_frame(app).ok_or_else(|| "no menu readback".to_owned())??);
        Ok(())
    });
    shown.expect("the settled frame shows the marker")
}

fn target_format(render: &RenderPipelineDescriptor) -> Option<TextureFormat> {
    Some(render.fragment.as_ref()?.targets.first()?.as_ref()?.format)
}

fn ready_pipelines(app: &App) -> (Vec<(usize, TextureFormat)>, Vec<TextureFormat>) {
    let cache = app.sub_app(RenderApp).world().resource::<PipelineCache>();
    let (mut menu, mut gamma) = (Vec::new(), Vec::new());
    for (id, pipeline) in cache.pipelines().enumerate() {
        let PipelineDescriptor::RenderPipelineDescriptor(render) = &pipeline.descriptor else { continue };
        let (Some(fragment), Some(format)) = (render.fragment.as_ref(), target_format(render)) else { continue };
        if !matches!(pipeline.state, CachedPipelineState::Ok(_)) {
            continue;
        }
        if fragment.shader == EGUI_SHADER_HANDLE {
            menu.push((id, format));
        }
        if fragment.entry_point.as_deref() == Some(HUD_FRAGMENT) {
            gamma.push(format);
        }
    }
    (menu, gamma)
}

fn hud_pipeline(app: &mut App) -> (usize, TextureFormat) {
    let world = app.world_mut();
    let hud = world.query_filtered::<Entity, With<HudCamera>>().single(world).expect("one HUD camera");
    let render = app.sub_app(RenderApp).world();
    let id = render.resource::<EguiPipelines>().0[&MainEntity::from(hud)];
    let descriptor = render.resource::<PipelineCache>().get_render_pipeline_descriptor(id);
    (id.id(), target_format(descriptor).expect("the HUD draws colour"))
}

#[test]
#[ignore = "needs a GPU"]
fn the_load_screen_prepares_the_menu_for_both_graphics_modes() {
    for start in [CLASSIC, MODERN] {
        let mut app = hud_app(start);
        settle(&mut app);
        let (ready, gamma) = ready_pipelines(&app);
        for format in [CLASSIC, MODERN] {
            assert!(ready.iter().any(|&(_, made)| made == format), "loading in {start:?} left no egui pipeline for {format:?}, only {ready:?}");
            assert!(gamma.contains(&format), "loading in {start:?} left no HUD gamma pipeline for {format:?}, only {gamma:?}");
        }
        app.world_mut().insert_resource(display(other(start), 1));
        app.update();
        let used = hud_pipeline(&mut app);
        assert_eq!(used.1, other(start), "the HUD did not follow the first switch");
        assert!(ready.contains(&used), "the first switch from {start:?} asked for {used:?}, loading prepared {ready:?}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn the_menu_stays_on_the_screen_across_graphics_switches() {
    for start in [CLASSIC, MODERN] {
        let mut app = hud_app(start);
        let mut last = settle(&mut app);
        for (turn, format) in [other(start), start, other(start), start].into_iter().enumerate() {
            let switched = app.world().resource::<FrameCount>().0;
            app.world_mut().insert_resource(display(format, 1));
            run_until_compiled(&mut app, |app| {
                let Some(frame) = shown_frame(app) else { return Err("no readback".to_owned()) };
                let shown = frame.unwrap_or_else(|error| panic!("started in {start:?}, turn {turn} to {format:?} at frame {switched}: after frame {last} {error}"));
                assert_eq!(shown, last + 1, "started in {start:?}, turn {turn} to {format:?} at frame {switched}: a frame was repeated or never read back");
                last = shown;
                if last >= switched { Ok(()) } else { Err(format!("frame {last} is older than the switch at {switched}")) }
            });
            assert_eq!(hud_pipeline(&mut app).1, format, "the HUD did not follow turn {turn}");
        }
    }
}

const WARM: [u8; 3] = [200, 160, 90];
const SHADE: [u8; 4] = [0, 0, 0, 128];
const HALF: f32 = SIZE as f32 / 2.0;

fn paint_shade(mut canvas: Canvas) -> bevy::ecs::error::Result {
    let ctx = canvas.contexts.ctx_mut()?.clone();
    canvas.paint(&ctx, [0.0, HALF], [SIZE as f32, HALF], SHADE);
    Ok(())
}

fn add_skyline(world: &mut World) {
    let mesh = common::quad(1000.0, -400.0, [1.0; 4]).with_removed_attribute(Mesh::ATTRIBUTE_UV_1);
    let mesh = world.resource_mut::<Assets<Mesh>>().add(mesh);
    let [red, green, blue] = WARM;
    let base = StandardMaterial { base_color: Color::srgb_u8(red, green, blue), unlit: true, ..Default::default() };
    for (x, sky, layer) in [(-1000.0, true, SKY_LAYER), (1000.0, false, 0)] {
        let extension = DynamicLit { sky, ..Default::default() };
        let material = world.resource_mut::<Assets<MeshLitMaterial>>().add(MeshLitMaterial { base: base.clone(), extension });
        world.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material), Transform::from_xyz(x, 0.0, 0.0), RenderLayers::layer(layer)));
    }
}

fn apart(a: [u8; 4], b: [u8; 4]) -> u8 {
    a.into_iter().zip(b).map(|(a, b)| a.abs_diff(b)).max().unwrap_or(0)
}

#[test]
#[ignore = "needs a GPU"]
fn the_sky_and_the_world_look_the_same_bare_and_under_a_dark_tile() {
    for (format, samples, gamma) in [(MODERN, 1, "1"), (CLASSIC, 1, "1"), (CLASSIC, 4, "1"), (CLASSIC, 1, "2"), (MODERN, 1, "2")] {
        let mut app = captured_app(with_gamma(format, samples, gamma));
        app.add_systems(EguiPrimaryContextPass, paint_shade);
        app.insert_resource(ClearColor(Color::BLACK));
        add_skyline(app.world_mut());

        let mut seen = [[0; 4]; 4];
        run_until_compiled(&mut app, |app| {
            let picture = readback(app).ok_or_else(|| "no picture".to_owned())?;
            let texels = picture.as_chunks::<4>().0;
            let (near, far) = (SIZE as usize / 4, SIZE as usize * 3 / 4);
            seen = [(near, near), (far, near), (near, far), (far, far)].map(|(x, y)| texels[y * SIZE as usize + x]);
            let [_, world, covered_sky, covered_world] = seen;
            let warm = |[red, _, blue, _]: [u8; 4]| red > blue.saturating_add(20);
            let drawn = [world, covered_sky, covered_world].into_iter().all(warm) && world[0] > covered_world[0].saturating_add(20);
            if drawn { Ok(()) } else { Err(format!("{format:?} is missing the sky, the world or the tile: {seen:?}")) }
        });
        let [sky, world, covered_sky, covered_world] = seen;
        assert_eq!(hud_pipeline(&mut app).1, format);
        if format == CLASSIC && gamma == "1" {
            let [red, green, blue] = WARM;
            assert!(apart(world, [red, green, blue, 255]) <= 2, "neutral gamma changed the world's colour to {world:?}");
        }
        assert!(apart(sky, world) <= 2 && apart(covered_sky, covered_world) <= 2, "{format:?}, {samples} samples, gamma {gamma}: bare sky {sky:?}, world {world:?}, covered sky {covered_sky:?}, world {covered_world:?}");
        assert!(seen.iter().all(|texel| texel[3] == 255), "{format:?} shows a see-through window: {seen:?}");
    }
}
