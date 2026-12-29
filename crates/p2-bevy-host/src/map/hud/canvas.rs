use crate::map::*;
use p2_render::hud::loading::LoadingBackdrop;

const HUD_PAINT: &str = "hud paint";

pub(in crate::map) fn spawn_hud_camera(mut commands: Commands, mut egui_settings: ResMut<EguiGlobalSettings>) {
    egui_settings.auto_create_primary_context = false;
    commands.spawn((PrimaryEguiContext, p2_render::world::view::hud_camera()));
}

#[derive(Resource, Default)]
pub struct CanvasArea(pub Option<egui::Rect>);

#[derive(SystemParam)]
pub(in crate::map) struct CanvasTargets<'w, 's> {
    assets: AssetStores<'w>,
    view: ResMut<'w, MainView>,
    times: ResMut<'w, FrameTimes>,
    play: ResMut<'w, Play>,
    commands: Commands<'w, 's>,
    hud: ResMut<'w, Hud>,
    painter: ResMut<'w, p2_render::hud::canvas::CanvasPainter>,
    backdrop: Option<ResMut<'w, LoadingBackdrop>>,
    time: Res<'w, bevy::time::Time<bevy::time::Real>>,
}

pub(in crate::map) fn paint_map_canvas(area: Res<CanvasArea>, mut session: ResMut<Session>, mut contexts: EguiContexts, mut t: CanvasTargets) -> bevy::ecs::error::Result {
    let progress = session.loading();
    if let Some(mode) = t.backdrop.as_deref_mut() {
        *mode = backdrop(*mode, progress.is_some(), session.map(), t.play.world().is_some_and(|world| !world.presented()));
    }
    let Some(rect) = area.0 else { return Ok(()) };
    let ctx = contexts.ctx_mut()?.clone();
    match progress {
        Some(progress) => loading_frame(&mut session, &ctx, rect, progress, &mut contexts, &mut t),
        None => frame(&mut session, &ctx, rect, &mut contexts, &mut t),
    }
    Ok(())
}

fn backdrop(previous: LoadingBackdrop, loading: bool, map: Option<&str>, preparing: bool) -> LoadingBackdrop {
    if loading {
        return if map.is_some() { LoadingBackdrop::Travel } else { LoadingBackdrop::Black };
    }
    if preparing {
        return if previous == LoadingBackdrop::Travel { previous } else { LoadingBackdrop::Black };
    }
    LoadingBackdrop::Live
}

fn frame(session: &mut Session, ctx: &egui::Context, rect: egui::Rect, contexts: &mut EguiContexts, t: &mut CanvasTargets) {
    let started = std::time::Instant::now();
    t.hud.start_frame(started);
    t.play.set_canvas_size([rect.width(), rect.height()]);
    t.play.set_window_pixels(t.view.viewport.map_or([0, 0], |(_, size)| size.to_array()));
    t.play.set_hud_inset(if t.view.modern.safe_area { p2_render::world::modern_view::hud_area(rect).min.x - rect.min.x } else { 0.0 });
    t.view.hide_canvas_layers();
    let progress = t.play.world().filter(|world| !world.presented()).map(PlayWorld::load_progress);
    let items = t.play.world().map(PlayWorld::hud_items).unwrap_or_default();
    let canvas = if progress.is_some() {
        egui::Rect::from_min_size(rect.min, egui::vec2(0.0, rect.height().max(1.0)))
    } else {
        t.hud.movies.update(&session.root, contexts, &mut t.play, &mut t.commands, &mut t.assets, &mut t.painter);
        rect
    };
    let mut stores = CanvasStores { contexts, images: &mut t.assets.images };
    let mut source = LibraryReads { session, hud: &mut t.hud };
    if let Some(screen) = t.play.world().and_then(PlayWorld::screen_effects) {
        t.painter.paint_screen_effects(ctx, canvas, screen, &mut t.view, &mut source, &mut stores);
    }
    if !items.is_empty() {
        t.painter.paint_canvas(ctx, canvas, &items, &mut t.view, &mut source, &mut stores);
    }
    if let Some(progress) = progress {
        t.painter.paint_progress(ctx, rect, progress);
        t.times.add(HUD_PAINT, started);
        return;
    }
    let scene_started = t.play.world().is_some_and(PlayWorld::cutscene);
    if let Some(cover) = &mut t.hud.boot_cover {
        let opacity = cover.opacity(t.time.delta_secs(), scene_started);
        if opacity > 0.0 {
            paint_cover(ctx, rect, egui::Order::Tooltip, opacity);
        } else {
            t.hud.boot_cover = None;
        }
    }
    t.times.add(HUD_PAINT, started);
}

fn paint_cover(ctx: &egui::Context, rect: egui::Rect, order: egui::Order, opacity: f32) {
    let shapes = ctx.layer_painter(egui::LayerId::new(order, "cover".into())).with_clip_rect(rect);
    shapes.rect_filled(rect, 0.0, egui::Color32::from_black_alpha((opacity * 255.0) as u8));
}

fn loading_frame(session: &mut Session, ctx: &egui::Context, rect: egui::Rect, progress: f32, contexts: &mut EguiContexts, t: &mut CanvasTargets) {
    t.play.set_canvas_size([rect.width(), rect.height()]);
    t.view.hide_canvas_layers();
    if session.map().is_none() {
        t.hud.boot_cover.get_or_insert_default();
    }
    if !std::mem::replace(&mut t.hud.progress_bar_read, true) {
        let entry = map_package("Entry");
        if let Some((bar, image)) = session.library.open(&session.root, &entry).ok().and_then(|(game, id)| read_progress_bar(game, id)) {
            let image = t.assets.images.add(image);
            t.painter.set_progress_bar(bar, image, contexts);
        }
    }
    t.painter.paint_progress(ctx, rect, progress * crate::play::PREPARED_PROGRESS);
}

#[cfg(test)]
mod tests {
    use super::{backdrop, LoadingBackdrop::*};

    #[test]
    fn keep_the_same_backdrop_until_reveal() {
        for (map, expected) in [(None, Black), (Some("old"), Travel)] {
            let mode = backdrop(Live, true, map, false);
            assert!(mode == expected);
            let mode = backdrop(mode, false, Some("new"), true);
            assert!(mode == expected);
            assert!(backdrop(mode, false, Some("new"), false) == Live);
        }
        assert!(backdrop(Travel, false, None, false) == Live);
    }
}
