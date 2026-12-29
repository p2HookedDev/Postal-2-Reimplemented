#[path = "menu_background.rs"]
mod background;
#[path = "carried_depth.rs"]
mod depth;

use bevy::app::{App, PluginGroup, PreUpdate};
use bevy::asset::Assets;
use bevy::diagnostic::FrameCount;
use bevy::ecs::prelude::{Entity, IntoScheduleConfigs, Local, Or, Query, Res, ResMut, With};
use bevy::image::Image;
use bevy::math::UVec2;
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
use p2_render::world::view::{HudCamera, MainView, SceneView};

use super::{COMPILE_TIMEOUT, SIZE, common, run_until_compiled, started_engine};

const CLASSIC: TextureFormat = TextureFormat::Rgba8UnormSrgb;
const MODERN: TextureFormat = TextureFormat::Rgba16Float;
const ACROSS: u32 = 8;
const CELL: u32 = SIZE / ACROSS;
const CELLS: u32 = ACROSS * ACROSS;
const MARKER: [u8; 4] = [255, 64, 32, 255];
const HUD_FRAGMENT: &str = "hud_fragment";

fn display(format: TextureFormat, classic_samples: u32) -> Settings {
    Settings::read(|query| match query {
        MODERN_GRAPHICS if format == MODERN => "True".to_owned(),
        GAMMA => "2".to_owned(),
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

fn paint_marker(
    mut contexts: EguiContexts,
    mut painter: Local<CanvasPainter>,
    mut images: ResMut<Assets<Image>>,
    mut animated: ResMut<AnimatedImages>,
    mut view: ResMut<MainView>,
) -> bevy::ecs::error::Result {
    let ctx = contexts.ctx_mut()?.clone();
    let Some(at) = ctx.input(|i| i.pointer.latest_pos()) else { return Ok(()) };
    let tile = CanvasItem::Tile {
        material: "marker".into(),
        position: [at.x, at.y],
        size: [CELL as f32; 2],
        uv: [0.0, 0.0, 1.0, 1.0],
        color: MARKER,
        style: ERenderStyle::Normal as u8,
    };
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut animated };
    painter.paint_canvas(&ctx, ctx.viewport_rect(), &[tile], &mut view, &mut MarkerSource, &mut stores);
    Ok(())
}

fn hud_app(format: TextureFormat) -> App {
    let mut app = started_engine(P2EnginePlugins.build());
    app.add_systems(PreUpdate, move_pointer.after(EguiPreUpdateSet::ProcessInput).before(EguiPreUpdateSet::BeginPass));
    app.add_systems(EguiPrimaryContextPass, paint_marker);
    let world = app.world_mut();
    world.insert_resource(display(format, 1));
    world.spawn((Window { resolution: (SIZE, SIZE).into(), ..Default::default() }, PrimaryWindow));
    world.resource_mut::<MainView>().viewport = Some((UVec2::ZERO, UVec2::splat(SIZE)));
    let target = common::CapturedFrame::target(world, SIZE);
    let cameras: Vec<Entity> = world.query_filtered::<Entity, Or<(With<HudCamera>, With<SceneView>)>>().iter(world).collect();
    assert_eq!(cameras.len(), 2, "the engine spawns one scene camera and one HUD camera");
    for camera in cameras {
        world.entity_mut(camera).insert(target.clone());
    }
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
