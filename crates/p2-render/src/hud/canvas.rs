use bevy::asset::{Assets, Handle};
use bevy::ecs::prelude::Resource;
use bevy::image::Image;
use bevy_egui::{EguiContexts, EguiTextureHandle, egui};
use p2_assets::Font;
use p2_handoff::{CameraEffect, CanvasItem, ERenderStyle, Flash, Overlay, ScreenEffects, Title, call_slots};
use rustc_hash::FxHashMap;
use crate::world::modern_view::ModernView;
use crate::world::view::MainView;

mod distance;
mod progress;
mod sharp;

pub use progress::ProgressBar;

pub struct CanvasImage {
    pub image: Handle<Image>,
    pub texels: egui::Vec2,
}

pub struct CanvasFont {
    pub font: Font,
    pub pages: Vec<Option<CanvasImage>>,
}

pub trait CanvasSource {
    fn texture(&mut self, material: &str, images: &mut Assets<Image>) -> Option<Option<CanvasImage>>;
    fn font(&mut self, path: &str, images: &mut Assets<Image>) -> Option<Option<CanvasFont>>;
}

pub struct CanvasStores<'a, 'w, 's> {
    pub contexts: &'a mut EguiContexts<'w, 's>,
    pub images: &'a mut Assets<Image>,
}

struct PaintedFont {
    font: Font,
    pages: Vec<Option<(egui::TextureId, egui::Vec2)>>,
}

pub fn in_package(path: &str, package: &str) -> bool {
    path.split_once('.').is_some_and(|(first, _)| first.eq_ignore_ascii_case(package))
}

#[derive(Resource, Default)]
pub struct CanvasPainter {
    textures: FxHashMap<String, Option<(egui::TextureId, egui::Vec2)>>,
    fonts: FxHashMap<String, Option<PaintedFont>>,
    /// egui holds these images weakly and forgets each once its handle goes.
    images: FxHashMap<egui::TextureId, Handle<Image>>,
    nearest: sharp::NearestImages,
    progress: Option<(ProgressBar, egui::TextureId)>,
}

fn registered(kept: &mut FxHashMap<egui::TextureId, Handle<Image>>, image: Handle<Image>, contexts: &mut EguiContexts) -> egui::TextureId {
    let id = contexts.add_image(EguiTextureHandle::Weak(image.id()));
    kept.insert(id, image);
    id
}

impl CanvasPainter {
    pub fn forget_map(&mut self, map: &str) {
        let mut gone = Vec::new();
        self.textures.retain(|path, painted| {
            let keep = painted.is_some() && !in_package(path, map);
            if let (false, Some((id, _))) = (keep, *painted) {
                gone.push(id);
            }
            keep
        });
        self.fonts.retain(|path, painted| {
            let keep = painted.is_some() && !in_package(path, map);
            if !keep {
                gone.extend(painted.iter().flat_map(|font| font.pages.iter().flatten().map(|&(id, _)| id)));
            }
            keep
        });
        for id in &gone {
            self.images.remove(id);
        }
        self.nearest.forget(&gone);
    }

    pub fn painted(&self) -> std::collections::HashSet<String> {
        self.textures.keys().chain(self.fonts.keys()).cloned().collect()
    }

    pub fn set_progress_bar(&mut self, bar: ProgressBar, image: Handle<Image>, contexts: &mut EguiContexts) {
        self.progress = Some((bar, contexts.add_image(EguiTextureHandle::Strong(image))));
    }

    pub fn paint_progress(&self, ctx: &egui::Context, rect: egui::Rect, progress: f32) {
        if let Some((bar, texture)) = &self.progress {
            let shapes = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, "progress".into())).with_clip_rect(rect);
            shapes.add(bar.mesh(rect, progress, *texture));
        }
    }

    pub fn paint_screen_effects(&mut self, ctx: &egui::Context, rect: egui::Rect, screen: &ScreenEffects, view: &mut MainView, source: &mut impl CanvasSource, stores: &mut CanvasStores) {
        if screen.flash.is_none() && screen.effects.is_empty() {
            return;
        }
        let under_hud = view.canvas_layers.first().and_then(|&layer| stores.contexts.ctx_for_entity_mut(layer).ok()).cloned();
        if under_hud.is_some()
            && let Some(below) = view.canvas_below.first_mut()
        {
            *below = true;
        }
        let shapes = under_hud.as_ref().unwrap_or(ctx).layer_painter(egui::LayerId::new(egui::Order::Middle, "matinee".into())).with_clip_rect(rect);
        let tint = |[r, g, b, a]: [u8; 4], alpha: f32| egui::Color32::from_rgba_unmultiplied(r, g, b, (f32::from(a) * alpha.clamp(0.0, 1.0)) as u8);
        let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        for effect in &screen.effects {
            match effect {
                CameraEffect::MotionBlur(_) => {}
                CameraEffect::Overlay(Overlay { material, colour, alpha }) => {
                    let Some((id, _)) = self.texture(material, source, stores) else { continue };
                    shapes.image(id, rect, whole, tint(*colour, *alpha));
                }
                CameraEffect::Title(Title { material, colour, size, at: [x, y], alpha, .. }) => {
                    let Some((id, texels)) = self.texture(material, source, stores) else { continue };
                    // Retail divides by the screen's shape as a whole number: 2:1 and wider screens halve the title.
                    let width = (size * rect.width()).trunc() / (rect.width() / rect.height()).trunc().max(1.0);
                    let height = width * texels.y / texels.x.max(1.0);
                    let centre = rect.min + egui::vec2(x * rect.width(), y * rect.height());
                    shapes.image(id, egui::Rect::from_center_size(centre, egui::vec2(width, height)), whole, tint(*colour, *alpha));
                }
            }
        }
        if let Some(Flash { colour, alpha }) = screen.flash {
            let [r, g, b] = colour.map(p2_math::color_byte);
            shapes.rect_filled(rect, 0.0, egui::Color32::from_rgba_unmultiplied(r, g, b, p2_math::color_byte(alpha)));
        }
    }

    pub fn set_image(&mut self, material: String, image: &Handle<Image>, texels: [f32; 2], contexts: &mut EguiContexts) {
        let id = contexts.add_image(EguiTextureHandle::Weak(image.id()));
        self.textures.insert(material, Some((id, egui::vec2(texels[0], texels[1]))));
    }

    pub fn texture(&mut self, material: &str, source: &mut impl CanvasSource, stores: &mut CanvasStores) -> Option<(egui::TextureId, egui::Vec2)> {
        if let Some(found) = self.textures.get(material) {
            return *found;
        }
        let found = source.texture(material, stores.images)?.map(|CanvasImage { image, texels }| (registered(&mut self.images, image, stores.contexts), texels));
        self.textures.insert(material.to_owned(), found);
        found
    }

    pub fn paint_canvas(&mut self, ctx: &egui::Context, rect: egui::Rect, items: &[CanvasItem], view: &mut MainView, source: &mut impl CanvasSource, stores: &mut CanvasStores) {
        let is_call = |item: &CanvasItem| matches!(item, CanvasItem::Actor { .. });
        let slots = call_slots(items);
        for (n, segment) in items.split(is_call).enumerate().filter(|(_, segment)| !segment.is_empty()) {
            let slot = slots.get(n).copied();
            let layer = slot.and_then(|slot| view.canvas_layers.get(slot).copied());
            let layer = layer.and_then(|layer| stores.contexts.ctx_for_entity_mut(layer).ok()).cloned();
            match (layer, slot) {
                (Some(layer), Some(slot)) => {
                    if let Some(shown) = view.canvas_below.get_mut(slot) {
                        *shown = true;
                    }
                    self.paint(&layer, rect, segment, &view.modern, source, stores);
                }
                _ => self.paint(ctx, rect, segment, &view.modern, source, stores),
            }
        }
    }

    pub fn paint(&mut self, ctx: &egui::Context, rect: egui::Rect, items: &[CanvasItem], modern: &ModernView, source: &mut impl CanvasSource, stores: &mut CanvasStores) {
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, "hud".into())).with_clip_rect(rect);
        let color = |c: [u8; 4]| egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
        let (sharp_hud, sharp_text, per_point) = (modern.sharp_hud, modern.sharp_text, ctx.pixels_per_point());
        for item in items {
            match item {
                CanvasItem::Text { text, position, scale, space, color: c, font, clip, underlined } => {
                    let path = font.as_deref().unwrap_or_default();
                    if !self.fonts.contains_key(path) {
                        let read = match font.as_deref() {
                            Some(path) => source.font(path, stores.images),
                            None => Some(None),
                        };
                        let Some(read) = read else { continue };
                        let kept = &mut self.images;
                        let found = read.map(|CanvasFont { font, pages }| PaintedFont {
                            font,
                            pages: pages.into_iter().map(|page| page.map(|CanvasImage { image, texels }| (registered(kept, image, stores.contexts), texels))).collect(),
                        });
                        self.fonts.insert(path.to_owned(), found);
                    }
                    let Self { fonts, images: kept, nearest, .. } = self;
                    let mut origin = rect.min + egui::vec2(position[0], position[1]);
                    let snapped = sharp_hud && !sharp_text && scale.iter().all(|&scale| sharp::whole_per_texel(scale * per_point, 1.0));
                    if snapped {
                        origin = sharp::on_pixel(origin, per_point);
                    }
                    let magnified = scale[0].max(scale[1]) * per_point;
                    let smooth = sharp_text && magnified > 1.0;
                    let crop = clip.map(|[left, top, right, bottom]| egui::Rect::from_min_max(rect.min + egui::vec2(left, top), rect.min + egui::vec2(right, bottom)));
                    match fonts.get(path).and_then(Option::as_ref) {
                        Some(painted) => {
                            let (mut x, underline) = (0.0, painted.font.glyph('_'));
                            for (at, entry) in text.chars().enumerate().map(|(at, ch)| (at, painted.font.character(ch))) {
                                let advance = entry.map_or(0, |entry| entry.u_size);
                                let glyph = entry.filter(|entry| entry.u_size > 0 && entry.v_size > 0).map(|glyph| (glyph, glyph.u_size));
                                let under = glyph.and(underline).filter(|_| underlined.contains(&at)).map(|line| (line, line.u_size.min(advance)));
                                for (drawn, width) in glyph.into_iter().chain(under) {
                                    let Some(Some((id, texels))) = painted.pages.get(usize::from(drawn.texture)) else { continue };
                                    let area = egui::Rect::from_min_size(origin + egui::vec2(x, 0.0), egui::vec2(width as f32 * scale[0], drawn.v_size as f32 * scale[1]));
                                    let uv = egui::Rect::from_min_size(
                                        egui::pos2(drawn.start_u as f32 / texels.x, drawn.start_v as f32 / texels.y),
                                        egui::vec2(width as f32 / texels.x, drawn.v_size as f32 / texels.y),
                                    );
                                    let Some((area, uv)) = cropped(area, uv, crop) else { continue };
                                    let id = if smooth {
                                        nearest.text_page(*id, magnified, kept, stores.contexts, stores.images)
                                    } else if snapped {
                                        nearest.texture(*id, kept, stores.contexts, stores.images)
                                    } else {
                                        *id
                                    };
                                    painter.image(id, area, uv, color(*c));
                                }
                                x += ((advance as f32 + *space + painted.font.kerning as f32) * scale[0]).trunc();
                            }
                        }
                        None => {
                            let font = egui::FontId::proportional(13.0 * scale[1]);
                            painter.text(origin, egui::Align2::LEFT_TOP, text, font, color(*c));
                        }
                    }
                }
                CanvasItem::Actor { .. } | CanvasItem::Portal { .. } | CanvasItem::WorldLine { .. } => {}
                CanvasItem::Line { from, to, color: c } => {
                    painter.line_segment([rect.min + egui::vec2(from[0], from[1]), rect.min + egui::vec2(to[0], to[1])], egui::Stroke::new(1.0, color(*c)));
                }
                CanvasItem::Tile { material, position, size, uv, color: c, style } => {
                    let Some((mut id, texels)) = self.texture(material, source, stores) else { continue };
                    let mut area = egui::Rect::from_min_size(rect.min + egui::vec2(position[0], position[1]), egui::vec2(size[0], size[1]));
                    let mut size = *size;
                    let mut whole = false;
                    if sharp_hud {
                        area = egui::Rect::from_min_max(sharp::on_pixel(area.min, per_point), sharp::on_pixel(area.max, per_point));
                        size = [area.width(), area.height()];
                        if sharp::whole_per_texel(size[0] * per_point, uv[2].abs()) && sharp::whole_per_texel(size[1] * per_point, uv[3].abs()) {
                            let copy = self.nearest.texture(id, &self.images, stores.contexts, stores.images);
                            whole = copy != id;
                            id = copy;
                        }
                    }
                    let (u, v) = if whole { ([uv[0], uv[2]], [uv[1], uv[3]]) } else { (inside_borders(uv[0], uv[2], texels.x, size[0]), inside_borders(uv[1], uv[3], texels.y, size[1])) };
                    let uv = egui::Rect::from_min_size(egui::pos2(u[0] / texels.x, v[0] / texels.y), egui::vec2(u[1] / texels.x, v[1] / texels.y));
                    let tint = if ERenderStyle::from_byte(*style) == Some(ERenderStyle::Translucent) { egui::Color32::from_rgba_premultiplied(c[0], c[1], c[2], 0) } else { color(*c) };
                    painter.image(id, area, uv, tint);
                }
            }
        }
    }
}

fn cropped(area: egui::Rect, uv: egui::Rect, crop: Option<egui::Rect>) -> Option<(egui::Rect, egui::Rect)> {
    let Some(crop) = crop else { return Some((area, uv)) };
    let kept = area.intersect(crop);
    if !kept.is_positive() {
        return None;
    }
    let at = |point: egui::Pos2| uv.min + (point - area.min) / area.size() * uv.size();
    Some((kept, egui::Rect::from_min_max(at(kept.min), at(kept.max))))
}

fn inside_borders(start: f32, length: f32, texels: f32, drawn: f32) -> [f32; 2] {
    if length <= 0.0 || drawn <= length || drawn <= 1.0 {
        return [start, length];
    }
    let inset = 0.5 * (drawn - length) / (drawn - 1.0);
    let (end, at_border) = (start + length, |edge: f32| edge == 0.0 || edge == texels);
    let (from, to) = (if at_border(start) { start + inset } else { start }, if at_border(end) { end - inset } else { end });
    [from, to - from]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_map_change_keeps_the_shared_paintings_only() {
        let mut painter = CanvasPainter::default();
        let painted = Some((egui::TextureId::User(1), egui::Vec2::ONE));
        for (path, found) in [("P2Misc.Hud.Ammo", painted), ("Suburbs-3.Signs.Door", painted), ("Missing.Tex", None)] {
            painter.textures.insert(path.to_owned(), found);
        }
        painter.forget_map("suburbs-3");
        assert_eq!(painter.painted(), ["P2Misc.Hud.Ammo".to_owned()].into_iter().collect());
    }

    #[test]
    fn an_enlarged_tile_reads_no_texel_across_the_border() {
        assert_eq!(inside_borders(0.0, 32.0, 32.0, 32.0), [0.0, 32.0]);
        assert_eq!(inside_borders(8.0, 16.0, 32.0, 64.0), [8.0, 16.0]);
        let [start, length] = inside_borders(0.0, 32.0, 32.0, 64.0);
        let first_pixel = start + 0.5 * length / 64.0;
        assert!((first_pixel - 0.5).abs() < 1e-4 && (start + length - (32.0 - start)).abs() < 1e-4);
    }

    #[test]
    fn a_glyph_across_the_clip_edge_is_cut_with_its_texels() {
        let rect = |min: [f32; 2], max: [f32; 2]| egui::Rect::from_min_max(egui::pos2(min[0], min[1]), egui::pos2(max[0], max[1]));
        let (area, uv) = (rect([90.0, 0.0], [110.0, 10.0]), rect([0.0, 0.0], [0.5, 1.0]));
        assert_eq!(cropped(area, uv, Some(rect([0.0, 0.0], [100.0, 100.0]))), Some((rect([90.0, 0.0], [100.0, 10.0]), rect([0.0, 0.0], [0.25, 1.0]))));
        assert_eq!(cropped(area, uv, Some(rect([120.0, 0.0], [200.0, 100.0]))), None);
        assert_eq!(cropped(area, uv, None), Some((area, uv)));
    }

    struct Reads {
        asked: usize,
        ready: bool,
    }

    impl CanvasSource for Reads {
        fn texture(&mut self, _: &str, images: &mut Assets<Image>) -> Option<Option<CanvasImage>> {
            self.asked += 1;
            self.ready.then(|| Some(CanvasImage { image: images.add(Image::default()), texels: egui::vec2(32.0, 32.0) }))
        }

        fn font(&mut self, _: &str, _: &mut Assets<Image>) -> Option<Option<CanvasFont>> {
            Some(None)
        }
    }

    #[test]
    fn a_tile_is_painted_from_the_frame_its_texture_is_read_and_the_read_is_asked_once() {
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<bevy_egui::EguiUserTextures>();
        let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
        let mut contexts = state.get_mut(&mut world).expect("the egui stores");
        let mut images = Assets::<Image>::default();
        let mut painter = CanvasPainter::default();
        let tile = [CanvasItem::Tile { material: "t".into(), position: [0.0; 2], size: [32.0; 2], uv: [0.0, 0.0, 32.0, 32.0], color: [255; 4], style: 1 }];
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(640.0, 480.0));
        let ctx = egui::Context::default();
        let mut painted = |source: &mut Reads| {
            ctx.begin_pass(egui::RawInput::default());
            let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images };
            painter.paint(&ctx, rect, &tile, &ModernView::default(), source, &mut stores);
            ctx.end_pass().shapes.len()
        };
        let mut source = Reads { asked: 0, ready: false };
        assert_eq!(painted(&mut source), 0);
        source.ready = true;
        assert_eq!(painted(&mut source), 1);
        assert_eq!(painted(&mut source), 1);
        assert_eq!(source.asked, 2);
    }

    struct Glyphs;

    impl CanvasSource for Glyphs {
        fn texture(&mut self, _: &str, _: &mut Assets<Image>) -> Option<Option<CanvasImage>> {
            Some(None)
        }

        fn font(&mut self, _: &str, images: &mut Assets<Image>) -> Option<Option<CanvasFont>> {
            let glyph = |u_size| p2_assets::FontCharacter { start_u: 0, start_v: 0, u_size, v_size: 10, texture: 0 };
            let mut characters = vec![glyph(5); 128];
            characters[usize::from(b'b')] = glyph(0);
            let font = Font { characters, textures: Vec::new(), kerning: 1, remap: Vec::new(), is_remapped: false };
            Some(Some(CanvasFont { font, pages: vec![Some(CanvasImage { image: images.add(Image::default()), texels: egui::vec2(64.0, 64.0) })] }))
        }
    }

    #[test]
    fn each_glyph_advances_by_width_spacing_and_kerning_in_whole_pixels_and_an_empty_glyph_still_advances() {
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<bevy_egui::EguiUserTextures>();
        let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
        let mut contexts = state.get_mut(&mut world).expect("the egui stores");
        let mut images = Assets::<Image>::default();
        let text = [CanvasItem::Text { text: "abc".to_owned(), position: [0.0; 2], scale: [1.5, 1.0], space: 2.0, color: [255; 4], font: Some("F".into()), clip: None, underlined: Vec::new() }];
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(640.0, 480.0));
        let ctx = egui::Context::default();
        ctx.begin_pass(egui::RawInput::default());
        let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images };
        CanvasPainter::default().paint(&ctx, rect, &text, &ModernView::default(), &mut Glyphs, &mut stores);
        let lefts: Vec<f32> = ctx.end_pass().shapes.iter().map(|clipped| clipped.shape.visual_bounding_rect().min.x).collect();
        assert_eq!(lefts, [0.0, 16.0]);
    }

    #[test]
    fn a_flash_covers_the_scene_and_its_titles_and_a_title_waits_for_its_texture() {
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<bevy_egui::EguiUserTextures>();
        let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
        let mut contexts = state.get_mut(&mut world).expect("the egui stores");
        let mut images = Assets::<Image>::default();
        let mut painter = CanvasPainter::default();
        let title = Title { material: "t".to_owned(), colour: [255; 4], size: 0.5, at: [0.5; 2], style: Some(ERenderStyle::Alpha), alpha: 1.0 };
        let overlay = ScreenEffects { effects: vec![CameraEffect::Title(title)], flash: Some(Flash { colour: [1.0; 3], alpha: 0.75 }) };
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(640.0, 480.0));
        let ctx = egui::Context::default();
        let mut view = MainView::default();
        let mut painted = |source: &mut Reads| {
            ctx.begin_pass(egui::RawInput::default());
            let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images };
            painter.paint_screen_effects(&ctx, rect, &overlay, &mut view, source, &mut stores);
            ctx.end_pass().shapes
        };
        let mut source = Reads { asked: 0, ready: false };
        assert_eq!(painted(&mut source).len(), 1);
        source.ready = true;
        let shapes = painted(&mut source);
        assert_eq!(shapes.len(), 2);
        assert!(matches!(shapes.last().map(|clipped| &clipped.shape), Some(egui::Shape::Rect(_))));
    }

    #[test]
    fn a_flash_lands_in_the_lowest_canvas_layer_under_the_hud() {
        let mut world = bevy::ecs::world::World::new();
        world.init_resource::<bevy_egui::EguiUserTextures>();
        let layer = world.spawn(bevy_egui::EguiContext::default()).id();
        let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
        let mut contexts = state.get_mut(&mut world).expect("the egui stores");
        let below = contexts.ctx_for_entity_mut(layer).expect("the layer's context").clone();
        let (hud, rect) = (egui::Context::default(), egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(640.0, 480.0)));
        let mut view = MainView { canvas_layers: vec![layer], ..MainView::default() };
        let mut images = Assets::<Image>::default();
        below.begin_pass(egui::RawInput::default());
        hud.begin_pass(egui::RawInput::default());
        let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images };
        let overlay = ScreenEffects { effects: Vec::new(), flash: Some(Flash { colour: [0.0; 3], alpha: 0.5 }) };
        CanvasPainter::default().paint_screen_effects(&hud, rect, &overlay, &mut view, &mut Reads { asked: 0, ready: true }, &mut stores);
        assert!(view.canvas_below[0], "the lowest layer is not turned on");
        assert!(hud.end_pass().shapes.is_empty());
        assert_eq!(below.end_pass().shapes.len(), 1);
    }
}
