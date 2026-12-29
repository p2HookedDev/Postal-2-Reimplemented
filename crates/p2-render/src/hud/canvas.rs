use bevy::asset::{Assets, Handle};
use bevy::ecs::prelude::Resource;
use bevy::image::Image;
use bevy_egui::{EguiContexts, EguiTextureHandle, egui};
use p2_assets::{Font, FrameBufferBlending, UvModifier};
use p2_bevy_assets::library::{ImageAnimation, Picture};
use p2_handoff::{CameraEffect, CanvasItem, ERenderStyle, Flash, Overlay, ScreenEffects, Title, actor_calls};
use rustc_hash::FxHashMap;
use crate::effects::animated_images::AnimatedImages;
use crate::world::modern_view::ModernView;
use crate::world::view::MainView;

mod distance;
mod progress;
mod sharp;

pub use p2_bevy_assets::library::TileStyle;
pub use progress::ProgressBar;

pub struct CanvasImage {
    pub image: Handle<Image>,
    pub texels: egui::Vec2,
    /// Only a Texture (None) can be wrapped by the Canvas style.
    pub pass: Option<FrameBufferBlending>,
    pub uv: Vec<UvModifier>,
    pub animation: Option<ImageAnimation>,
}

fn can_reuse(style: TileStyle, image: &Image) -> bool {
    use bevy::render::render_resource::TextureFormat;
    if !matches!(image.texture_descriptor.format, TextureFormat::Rgba8UnormSrgb | TextureFormat::Rgba8Unorm) {
        return false;
    }
    // Only the original level matters. A filtered mip of a binary mask can have fractional alpha.
    let pixels = image.width() as usize * image.height() as usize;
    let Some(level) = image.data.as_deref().and_then(|bytes| bytes.get(..pixels.saturating_mul(4))) else { return false };
    level.as_chunks::<4>().0.iter().all(|p| p[3] == 255 || (style == TileStyle::Masked && p[3] == 0))
}

#[derive(Clone, Copy)]
struct PaintedTile {
    id: egui::TextureId,
    /// The unstyled image, whose id keys the texture movement.
    original: egui::TextureId,
    texels: egui::Vec2,
    pass: Option<FrameBufferBlending>,
    masked: Option<egui::TextureId>,
    translucent: Option<egui::TextureId>,
}

impl PaintedTile {
    fn variant(&mut self, style: TileStyle) -> &mut Option<egui::TextureId> {
        match style {
            TileStyle::Masked => &mut self.masked,
            TileStyle::Translucent => &mut self.translucent,
        }
    }

    fn tint(self, style: u8, [r, g, b, a]: [u8; 4]) -> egui::Color32 {
        match self.pass {
            Some(FrameBufferBlending::AlphaModulate) => egui::Color32::from_rgba_premultiplied(r, g, b, a),
            Some(FrameBufferBlending::Translucent | FrameBufferBlending::Brighten) => egui::Color32::from_rgba_premultiplied(r, g, b, 0),
            None if ERenderStyle::from_byte(style) == Some(ERenderStyle::Translucent) => egui::Color32::from_rgba_premultiplied(r, g, b, 0),
            _ => egui::Color32::from_rgba_unmultiplied(r, g, b, a),
        }
    }
}

pub struct CanvasFont {
    pub font: Font,
    pub pages: Vec<Option<CanvasImage>>,
}

pub trait CanvasSource {
    fn texture(&mut self, material: &str, images: &mut Assets<Image>) -> Option<Option<CanvasImage>>;
    /// None defers until the next frame. Some(None) uses the ordinary image.
    fn styled_texture(&mut self, _material: &str, _style: TileStyle) -> Option<Option<Picture>> {
        Some(None)
    }
    fn font(&mut self, path: &str, images: &mut Assets<Image>) -> Option<Option<CanvasFont>>;
}

pub struct CanvasStores<'a, 'w, 's> {
    pub contexts: &'a mut EguiContexts<'w, 's>,
    pub images: &'a mut Assets<Image>,
    pub animated: &'a mut AnimatedImages,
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
    textures: FxHashMap<String, Option<PaintedTile>>,
    movies: FxHashMap<String, PaintedTile>,
    fonts: FxHashMap<String, Option<PaintedFont>>,
    /// egui holds these images weakly and forgets each once its handle goes.
    images: FxHashMap<egui::TextureId, Handle<Image>>,
    uvs: FxHashMap<egui::TextureId, Vec<UvModifier>>,
    nearest: sharp::NearestImages,
    progress: Option<(ProgressBar, egui::TextureId)>,
}

fn registered(kept: &mut FxHashMap<egui::TextureId, Handle<Image>>, image: Handle<Image>, contexts: &mut EguiContexts) -> egui::TextureId {
    let id = contexts.add_image(EguiTextureHandle::Weak(image.id()));
    kept.insert(id, image);
    id
}

fn canvas_segments(items: &[CanvasItem]) -> impl Iterator<Item = (Option<usize>, &[CanvasItem])> {
    let mut calls = actor_calls(items);
    items.split(|item| matches!(item, CanvasItem::Actor { .. })).filter_map(move |segment| {
        let slot = calls.next().map(|call| call.slot);
        (!segment.is_empty()).then_some((slot, segment))
    })
}

impl MainView {
    fn canvas_layer(&mut self, slot: usize, hud: &egui::Context) -> egui::Context {
        let index = match self.canvas_below.binary_search(&slot) {
            Ok(index) => return self.canvas_layers[index].clone(),
            Err(index) => index,
        };
        debug_assert_eq!(index, self.canvas_below.len());
        self.canvas_below.push(slot);
        if index == self.canvas_layers.len() {
            self.canvas_layers.push(egui::Context::default());
        }
        let layer = &self.canvas_layers[index];
        // A newly needed layer has already missed egui's input pass. It only paints.
        let mut input = egui::RawInput { screen_rect: Some(hud.viewport_rect()), ..Default::default() };
        input.viewports.entry(input.viewport_id).or_default().native_pixels_per_point = Some(hud.pixels_per_point());
        layer.begin_pass(input);
        layer.clone()
    }
}

impl CanvasPainter {
    pub fn forget_map(&mut self, map: &str) {
        let mut gone: Vec<_> = self.movies.drain().map(|(_, movie)| movie.id).collect();
        self.textures.retain(|path, painted| {
            let keep = painted.is_some() && !in_package(path, map);
            if let (false, Some(tile)) = (keep, *painted) {
                gone.push(tile.id);
                gone.extend(tile.masked);
                gone.extend(tile.translucent);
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
            self.uvs.remove(id);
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
        let shapes = view.canvas_layer(0, ctx).layer_painter(egui::LayerId::new(egui::Order::Middle, "matinee".into())).with_clip_rect(rect);
        let faded = |[r, g, b, a]: [u8; 4], alpha: f32| [r, g, b, (f32::from(a) * alpha.clamp(0.0, 1.0)) as u8];
        let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        for effect in &screen.effects {
            match effect {
                CameraEffect::MotionBlur(_) => {}
                CameraEffect::Overlay(Overlay { material, colour, alpha }) => {
                    let Some(tile) = self.picture(material, source, stores) else { continue };
                    let tint = tile.tint(ERenderStyle::Normal as u8, faded(*colour, *alpha));
                    self.paint_quad(&shapes, tile, rect, whole, tint, stores.animated.seconds());
                }
                CameraEffect::Title(title) => {
                    let style = title.style.unwrap_or(ERenderStyle::Normal) as u8;
                    let Some(tile) = self.tile(&title.material, style, source, stores) else { continue };
                    let area = title_rect(rect, ctx.pixels_per_point(), title, tile.texels);
                    self.paint_quad(&shapes, tile, area, whole, tile.tint(style, faded(title.colour, title.alpha)), stores.animated.seconds());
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
        let tile = PaintedTile { id, original: id, texels: egui::Vec2::from(texels), pass: None, masked: Some(id), translucent: Some(id) };
        if let Some(previous) = self.movies.insert(material, tile) {
            self.nearest.forget(&[previous.id]);
        }
    }

    fn picture(&mut self, material: &str, source: &mut impl CanvasSource, stores: &mut CanvasStores) -> Option<PaintedTile> {
        if let Some(&movie) = self.movies.get(material) {
            return Some(movie);
        }
        if let Some(found) = self.textures.get(material) {
            return *found;
        }
        let found = source.texture(material, stores.images)?.map(|CanvasImage { image, texels, pass, uv, animation }| {
            if let Some(animation) = animation {
                stores.animated.add(image.id(), animation);
            }
            let id = registered(&mut self.images, image, stores.contexts);
            if !uv.is_empty() {
                self.uvs.insert(id, uv);
            }
            PaintedTile { id, original: id, texels, pass, masked: None, translucent: None }
        });
        self.textures.insert(material.to_owned(), found);
        found
    }

    pub fn texture(&mut self, material: &str, source: &mut impl CanvasSource, stores: &mut CanvasStores) -> Option<(egui::TextureId, egui::Vec2)> {
        self.picture(material, source, stores).map(|tile| (tile.id, tile.texels))
    }

    fn tile(&mut self, material: &str, style: u8, source: &mut impl CanvasSource, stores: &mut CanvasStores) -> Option<PaintedTile> {
        let mut tile = self.picture(material, source, stores)?;
        let variant = match (tile.pass, ERenderStyle::from_byte(style)) {
            (None, Some(ERenderStyle::Masked)) => TileStyle::Masked,
            (None, Some(ERenderStyle::Translucent)) => TileStyle::Translucent,
            _ => return Some(tile),
        };
        if let Some(id) = *tile.variant(variant) {
            tile.id = id;
        } else {
            // A zero-alpha texel can still contribute its full colour to a translucent draw.
            let source_image = self.images.get(&tile.id)?.id();
            let animation = stores.animated.animation(source_image);
            // An opaque first frame says nothing about the alpha in later frames.
            let reuse = animation.is_none() && stores.images.get(source_image).is_some_and(|image| can_reuse(variant, image));
            if !reuse && let Some(mut picture) = source.styled_texture(material, variant)? {
                if let Some(animation) = animation {
                    picture.sync_flipbook(animation);
                }
                let image = stores.animated.add_picture(stores.images, picture);
                tile.id = registered(&mut self.images, image, stores.contexts);
            }
            *self.textures.get_mut(material)?.as_mut()?.variant(variant) = Some(tile.id);
        }
        Some(tile)
    }

    fn paint_quad(&self, painter: &egui::Painter, tile: PaintedTile, area: egui::Rect, uv: egui::Rect, tint: egui::Color32, seconds: f64) {
        let Some(modifiers) = self.uvs.get(&tile.original) else {
            painter.image(tile.id, area, uv, tint);
            return;
        };
        let rows = UvModifier::projected_rows(modifiers, seconds, tile.texels.into());
        let mut mesh = egui::Mesh::with_texture(tile.id);
        mesh.add_rect_with_uv(area, uv, tint);
        for vertex in &mut mesh.vertices {
            vertex.uv = moved_uv(rows, vertex.uv);
        }
        painter.add(mesh);
    }

    pub fn paint_canvas(&mut self, ctx: &egui::Context, rect: egui::Rect, items: &[CanvasItem], view: &mut MainView, source: &mut impl CanvasSource, stores: &mut CanvasStores) {
        for (slot, segment) in canvas_segments(items) {
            let layer = slot.map(|slot| view.canvas_layer(slot, ctx));
            self.paint(layer.as_ref().unwrap_or(ctx), rect, segment, &view.modern, source, stores);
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
                            pages: pages.into_iter().map(|page| page.map(|CanvasImage { image, texels, .. }| (registered(kept, image, stores.contexts), texels))).collect(),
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
                                        nearest.texture(*id, kept, stores)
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
                    let Some(mut tile) = self.tile(material, *style, source, stores) else { continue };
                    let texels = tile.texels;
                    let area = egui::Rect::from_min_size(rect.min + egui::vec2(position[0], position[1]), egui::vec2(size[0], size[1]));
                    let mut whole = false;
                    if sharp_hud && sharp::whole_per_texel(size[0] * per_point, uv[2].abs()) && sharp::whole_per_texel(size[1] * per_point, uv[3].abs()) {
                        let copy = self.nearest.texture(tile.id, &self.images, stores);
                        whole = copy != tile.id;
                        tile.id = copy;
                    }
                    let (u, v) = if whole { ([uv[0], uv[2]], [uv[1], uv[3]]) } else { (inside_borders(uv[0], uv[2], texels.x, size[0]), inside_borders(uv[1], uv[3], texels.y, size[1])) };
                    let uv = egui::Rect::from_min_size(egui::pos2(u[0] / texels.x, v[0] / texels.y), egui::vec2(u[1] / texels.x, v[1] / texels.y));
                    self.paint_quad(&painter, tile, area, uv, tile.tint(*style, *c), stores.animated.seconds());
                }
            }
        }
    }
}

fn title_rect(rect: egui::Rect, per_point: f32, title: &Title, texels: egui::Vec2) -> egui::Rect {
    let w = (rect.width() * per_point).trunc();
    let h = (rect.height() * per_point).trunc();
    let aspect = (w / h.max(1.0)).trunc().max(1.0);
    let width = ((w * title.size).trunc() / aspect).trunc();
    let height = (width / texels.x.max(1.0) * texels.y).trunc();
    let mut size = [width, height];
    if let Some(ratio) = title.cinematics_ratio.filter(|r| r.is_finite()) {
        // Retail divides the viewport float by a double, after rounding both dimensions.
        let scale = f64::from(ratio) / 1.66;
        size = size.map(|n| (f64::from(n) * scale).trunc() as f32);
    }
    let left = (w * title.at[0] - (size[0] * 0.5).trunc()).trunc();
    let top = (h * title.at[1] - (size[1] * 0.5).trunc()).trunc();
    egui::Rect::from_min_size(rect.min + egui::vec2(left, top) / per_point, egui::Vec2::from(size) / per_point)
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

fn moved_uv([u, v]: [[f32; 4]; 2], at: egui::Pos2) -> egui::Pos2 {
    let moved = egui::pos2(u[0] * at.x + u[1] * at.y + u[2], v[0] * at.x + v[1] * at.y + v[2]);
    let divided = moved / (1.0 + u[3] * at.x + v[3] * at.y);
    [divided, moved].into_iter().find(|uv| uv.is_finite()).unwrap_or(at)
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
#[path = "../../../p2-tests/unit/p2-render/hud/canvas.rs"]
mod tests;
