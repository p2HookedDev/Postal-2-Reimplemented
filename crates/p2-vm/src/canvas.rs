use std::sync::Arc;

use p2_assets::{Font, read_font};

use p2_math::{Rotator, Vector};
use rustc_hash::FxHashMap;
use crate::native_id::Native;
use crate::enums::ERenderStyle;
use crate::natives::{bool_arg, float_arg, given, int_arg, object_arg, optional_bool, rot3, str_arg, vec3};
use crate::{Error, InteractionOrder, Kind, LoaderRef, NEAR_CLIPPING_PLANE, ObjectId, ObjectStore, Value, Vm};
use crate::classes;
use crate::stats::{LINE_COLOR, StatFlow, StatRow, StatTime, TITLE_COLOR, stat_rows};

const CHAR_WIDTH: f32 = 8.0;
const CHAR_HEIGHT: f32 = 16.0;
const PORTAL_FOV: f32 = 90.0;
const PIXEL_CENTRE: f32 = 0.5;
const FRAME_RATE_MARGIN: i32 = 16;
const FRAME_RATE_TOP: f32 = 96.0;

#[derive(Debug, Clone, PartialEq)]
pub enum CanvasItem {
    Tile { material: Arc<str>, position: [f32; 2], size: [f32; 2], uv: [f32; 4], color: [u8; 4], style: u8 },
    /// `clip` is the box (min x, min y, max x, max y) glyphs are cut at; `underlined` indexes the hot-key characters
    /// of `text`, each also drawn with the font's underscore under it.
    Text { text: String, position: [f32; 2], scale: [f32; 2], color: [u8; 4], font: Option<Arc<str>>, clip: Option<[f32; 4]>, underlined: Vec<usize> },
    Actor { actor: ObjectId, wireframe: bool, clear_z: bool, fov: f32, location: Vector, rotation: Rotator, scale: Vector, view: Option<(Vector, Rotator)> },
    /// In window pixels, drawn over the scene without a depth test.
    Line { from: [f32; 2], to: [f32; 2], color: [u8; 4] },
    /// The world seen from `location` into the canvas rectangle (left, top, width, height); `fov` is degrees across.
    Portal { rect: [f32; 4], location: Vector, rotation: Rotator, fov: f32 },
}

#[derive(Default)]
pub(crate) struct Canvas {
    pub(crate) object: Option<ObjectId>,
    items: Vec<CanvasItem>,
    clear_next: bool,
    paths: FxHashMap<ObjectId, Arc<str>>,
    fonts: FxHashMap<ObjectId, Option<Arc<Font>>>,
    hud_inset: f32,
    frame_seconds: f32,
    stat_ms: [f32; StatTime::COUNT],
    size: [f32; 2],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Center,
}

impl<L: LoaderRef> Vm<L> {
    pub fn set_hud_inset(&mut self, inset: f32) {
        self.media.canvas.hud_inset = inset;
    }

    /// The last drawn frame's length, which the `STAT FPS` readout shows as a rate.
    pub fn set_frame_seconds(&mut self, seconds: f32) {
        self.media.canvas.frame_seconds = seconds;
        self.media.canvas.stat_ms[StatTime::Frame as usize] = seconds * 1000.0;
    }

    pub fn set_stat_time(&mut self, stat: StatTime, time: std::time::Duration) {
        self.media.canvas.stat_ms[stat as usize] = time.as_secs_f32() * 1000.0;
    }

    fn size_canvas(&mut self, canvas: ObjectId, width: f32, height: f32) {
        for (property, value) in [(classes::Canvas::SizeX, Value::Int(width as i32)), (classes::Canvas::SizeY, Value::Int(height as i32))] {
            self.store.set(canvas, property, value);
        }
        for (property, value) in [(classes::Canvas::ClipX, width), (classes::Canvas::ClipY, height)] {
            self.store.set(canvas, property, Value::Float(value));
        }
    }

    pub fn render_hud(&mut self, controller: ObjectId, width: f32, height: f32) -> Result<Vec<CanvasItem>, Error> {
        let hud = self.store.object_of(controller, classes::PlayerController::myHUD);
        let canvas = match self.media.canvas.object {
            Some(canvas) => canvas,
            None => {
                let class = self.find_class("Engine", "Canvas")?;
                let canvas = self.new_object(class, None);
                self.media.canvas.object = Some(canvas);
                canvas
            }
        };
        self.event(canvas, crate::states::Event::Reset, Vec::new())?;
        self.size_canvas(canvas, width, height);
        self.media.canvas.size = [width, height];
        if let Some(viewport) = self.viewport() {
            self.store.set(canvas, classes::Canvas::Viewport, Value::Object(Some(viewport)));
        }
        self.media.canvas.items.clear();
        self.media.canvas.clear_next = false;
        self.process_interactions("Process_PreRender", Value::Object(Some(canvas)), InteractionOrder::LocalFirst)?;
        if let Some(hud) = hud {
            self.event(hud, crate::states::Event::WorldSpaceOverlays, Vec::new())?;
        }
        if let Some(hud) = hud.filter(|_| self.shows(controller, crate::show::SHOW_ACTORS)) {
            let inset = self.media.canvas.hud_inset.clamp(0.0, width / 2.0).floor();
            if inset > 0.0 {
                self.size_canvas(canvas, width - 2.0 * inset, height);
            }
            let first = self.media.canvas.items.len();
            self.event(hud, crate::states::Event::PostRender, [Value::Object(Some(canvas))])?;
            if inset > 0.0 {
                inset_hud_items(&mut self.media.canvas.items[first..], inset, width - 2.0 * inset);
                self.size_canvas(canvas, width, height);
            }
        }
        self.process_interactions("Process_PostRender", Value::Object(Some(canvas)), InteractionOrder::LocalFirst)?;
        self.draw_frame_rate(canvas);
        self.draw_stats(canvas);
        let next = Vec::with_capacity(self.media.canvas.items.len());
        Ok(std::mem::replace(&mut self.media.canvas.items, next))
    }

    /// Retail's stats readout: the rate in the canvas's medium font, its right end 16 pixels from the right edge.
    fn draw_frame_rate(&mut self, canvas: ObjectId) {
        let Some((text, color)) = self.frame_rate_readout(self.media.canvas.frame_seconds) else { return };
        let font = self.store.object_of(canvas, classes::Canvas::MedFont);
        if let Some(font) = font {
            self.load_font(font);
        }
        let store = &self.store;
        let clip = [store.float_of(canvas, classes::Canvas::ClipX), store.float_of(canvas, classes::Canvas::ClipY)];
        let org = [store.float_of(canvas, classes::Canvas::OrgX), store.float_of(canvas, classes::Canvas::OrgY)];
        let size_x = store.int_of(canvas, classes::Canvas::SizeX);
        let font = self.media.canvas.canvas_font(store, canvas, font);
        let Some(measured) = font.wrapped_print(&text, [0.0; 2], clip, Align::Left) else { return };
        let at = [(size_x - measured.size[0] - FRAME_RATE_MARGIN) as f32, FRAME_RATE_TOP];
        let Some(wrapped) = font.wrapped_print(&text, at, clip, Align::Left) else { return };
        for line in wrapped.lines {
            self.media.canvas.items.push(CanvasItem::Text { text: line.text, position: [(org[0] + line.x as f32).round(), (org[1] + line.y.trunc()).round()], scale: font.scale, color, font: font.path(), clip: None, underlined: Vec::new() });
        }
    }

    fn draw_stats(&mut self, canvas: ObjectId) {
        let Some(engine) = self.host.client.engine else { return };
        let stat_ms = self.media.canvas.stat_ms;
        let rows = stat_rows(|flag| self.store.int_of(engine, flag) != 0, |stat| stat_ms[stat as usize]);
        if rows.is_empty() {
            return;
        }
        let font = self.store.object_of(canvas, classes::Canvas::SmallFont);
        if let Some(font) = font {
            self.load_font(font);
        }
        let store = &self.store;
        let clip = [store.float_of(canvas, classes::Canvas::ClipX), store.float_of(canvas, classes::Canvas::ClipY)];
        let org = [store.float_of(canvas, classes::Canvas::OrgX), store.float_of(canvas, classes::Canvas::OrgY)];
        let mut flow = StatFlow::new(store.int_of(canvas, classes::Canvas::SizeY) as f32);
        let font = self.media.canvas.canvas_font(store, canvas, font);
        for row in rows {
            let at = flow.next(&row);
            let (text, color) = match row {
                StatRow::Title(title) => (title.to_owned(), TITLE_COLOR),
                StatRow::Line(line) => (line, LINE_COLOR),
            };
            let Some(wrapped) = font.wrapped_print(&text, at, clip, Align::Left) else { continue };
            for line in wrapped.lines {
                self.media.canvas.items.push(CanvasItem::Text { text: line.text, position: [(org[0] + line.x as f32).round(), (org[1] + line.y.trunc()).round()], scale: font.scale, color, font: font.path(), clip: None, underlined: Vec::new() });
            }
            flow.y = wrapped.cur[1];
        }
    }

    fn load_font(&mut self, font: ObjectId) {
        if self.media.canvas.fonts.contains_key(&font) {
            return;
        }
        let path = self.store.object(font).path.clone();
        let found = match self.export_of(font) {
            Some((package, export)) => {
                let loaded = self.loader.package(package);
                read_font(&loaded.package, &loaded.data, &loaded.package.exports[export]).ok().map(Arc::new)
            }
            None => self.side_export(&path).and_then(|(side, export)| read_font(&side.package, &side.data, &side.package.exports[export]).ok().map(Arc::new)),
        };
        self.media.canvas.fonts.insert(font, found);
    }

    pub(crate) fn canvas_native(&mut self, native: Native, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        if matches!(native, Native::StrLen | Native::TextSize | Native::DrawTextClipped | Native::DrawText)
            && let Some(font) = this.and_then(|canvas| self.store.object_of(canvas, classes::Canvas::Font))
        {
            self.load_font(font);
        }
        if matches!(native, Native::DrawActor) && this.is_some() {
            return self.draw_actor(args);
        }
        if matches!(native, Native::Draw3DLine)
            && let Some(canvas) = this
        {
            return self.draw_3d_line(canvas, args);
        }
        if matches!(native, Native::WorldToScreen)
            && let Some(this) = this
        {
            return self.world_to_screen(this, args);
        }
        if matches!(native, Native::DrawPortal) {
            if this.is_some() && object_arg(args, 4).is_some() {
                let rect = [0, 1, 2, 3].map(|n| int_arg(args, n) as f32);
                let fov = if given(args, 7) { int_arg(args, 7) as f32 } else { PORTAL_FOV };
                self.media.canvas.items.push(CanvasItem::Portal { rect, location: vec3(args.get(5)), rotation: rot3(args.get(6)), fov });
            }
            return Ok(None);
        }
        self.media.canvas.native(&mut self.store, native, this, args)
    }

    fn draw_3d_line(&mut self, canvas: ObjectId, args: &[Value]) -> Result<Option<Value>, Error> {
        let Some(player) = self.player() else { return Ok(None) };
        let Some((_, eye, rotation)) = self.calc_view(player, (None, Vector::ZERO, [0; 3].into()))? else { return Ok(None) };
        let Some(fov) = self.player_fov() else { return Ok(None) };
        let ends = [vec3(args.first()), vec3(args.get(1))];
        if let Some((from, to)) = project_line(ends, eye, rotation, fov, self.media.canvas.size) {
            let line_color = match args.get(2) {
                Some(Value::Struct(members)) => color_members(members),
                _ => self.store.color_of(canvas, classes::Canvas::DrawColor),
            };
            self.media.canvas.items.push(CanvasItem::Line { from, to, color: line_color.unwrap_or([255; 4]) });
        }
        Ok(None)
    }

    fn draw_actor(&mut self, args: &[Value]) -> Result<Option<Value>, Error> {
        let clears = bool_arg(args, 2);
        if let Some(actor) = object_arg(args, 0) {
            let view = self.call_view()?;
            let store = &self.store;
            let draw_scale = store.float_of(actor, classes::Actor::DrawScale);
            let scale = store.vector(actor, classes::Actor::DrawScale3D).map(|s| s * draw_scale);
            let (location, rotation) = (store.vector(actor, classes::Actor::Location), store.rotator_of(actor, classes::Actor::Rotation));
            let canvas = &mut self.media.canvas;
            let clear_z = clears || std::mem::take(&mut canvas.clear_next);
            canvas.items.push(CanvasItem::Actor { actor, wireframe: bool_arg(args, 1), clear_z, fov: float_arg(args, 3), location, rotation, scale, view });
        } else if clears {
            self.media.canvas.clear_next = true;
        }
        Ok(None)
    }

    /// Canvas and Interaction share this body; only a canvas checks for its viewport.
    fn world_to_screen(&mut self, this: ObjectId, args: &[Value]) -> Result<Option<Value>, Error> {
        let viewport_less = !self.store.is_a(this, Kind::Interaction) && self.store.object_of(this, classes::Canvas::Viewport).is_none();
        let Some(player) = self.player().filter(|_| !viewport_less) else { return Ok(None) };
        let location = if given(args, 1) { vec3(args.get(1)) } else { self.store.vector(player, classes::Actor::Location) };
        let rotation = if given(args, 2) { rot3(args.get(2)) } else { self.store.rotator_of(player, classes::Actor::Rotation) };
        let Some((_, eye, rotation)) = self.calc_view(player, (None, location, rotation))? else { return Ok(None) };
        let fov = self.store.float_of(player, classes::Controller::FovAngle);
        Ok(Some(Value::Vector(project_point(vec3(args.first()), eye, rotation, fov, self.media.canvas.size))))
    }

    fn call_view(&mut self) -> Result<Option<(Vector, Rotator)>, Error> {
        let Some(player) = self.player() else { return Ok(None) };
        let start = (Some(player), self.store.vector(player, classes::Actor::Location), self.store.rotator_of(player, classes::Actor::Rotation));
        Ok(self.calc_view(player, start)?.map(|(_, location, rotation)| (location, rotation)))
    }
}

impl Canvas {
    fn canvas_path(&mut self, store: &ObjectStore, object: ObjectId) -> Arc<str> {
        let path = store.object(object).path.as_str();
        if let Some(kept) = self.paths.get(&object)
            && &**kept == path
        {
            return kept.clone();
        }
        let kept: Arc<str> = Arc::from(path);
        self.paths.insert(object, kept.clone());
        kept
    }

    fn canvas_font(&mut self, store: &ObjectStore, canvas: ObjectId, font: Option<ObjectId>) -> CanvasFont {
        let scale = [store.float_of(canvas, classes::Canvas::FontScaleX), store.float_of(canvas, classes::Canvas::FontScaleY)].map(|s| if s == 0.0 { 1.0 } else { s });
        let font = font.and_then(|font| self.fonts.get(&font).cloned().flatten().map(|found| (self.canvas_path(store, font), found)));
        CanvasFont { font, scale, space: [store.float_of(canvas, classes::Canvas::SpaceX), store.float_of(canvas, classes::Canvas::SpaceY)] }
    }

    fn native(&mut self, store: &mut ObjectStore, native: Native, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        let Some(canvas) = this else { return Ok(None) };
        let float_of = |store: &ObjectStore, property: crate::native::Field<f32>| store.float_of(canvas, property);
        let color = |store: &mut ObjectStore| store.color_of(canvas, classes::Canvas::DrawColor).unwrap_or([255; 4]);
        let style = |store: &ObjectStore| match store.get(canvas, classes::Canvas::Style) {
            Some(Value::Byte(style)) => style,
            _ => 1,
        };
        match native {
            Native::StrLen => {
                let clip = [float_of(store, classes::Canvas::ClipX), float_of(store, classes::Canvas::ClipY)];
                let size = self.canvas_font(store, canvas, store.object_of(canvas, classes::Canvas::Font)).wrapped_print(str_arg(args, 0), [0.0; 2], clip, Align::Left).map_or([0; 2], |wrapped| wrapped.size);
                for property in [classes::Canvas::CurX, classes::Canvas::CurY] {
                    store.set(canvas, property, Value::Float(float_of(store, property).trunc()));
                }
                for (slot, value) in args.iter_mut().skip(1).zip(size) {
                    *slot = Value::Float(value as f32);
                }
            }
            Native::TextSize => {
                if store.object_of(canvas, classes::Canvas::Font).is_none() {
                    return Ok(None);
                }
                let size = self.canvas_font(store, canvas, store.object_of(canvas, classes::Canvas::Font)).clipped_len(str_arg(args, 0));
                for (slot, value) in args.iter_mut().skip(1).zip(size) {
                    *slot = Value::Float(value as f32);
                }
            }
            Native::DrawTextClipped => {
                if store.object_of(canvas, classes::Canvas::Font).is_none() {
                    return Ok(None);
                }
                let font = self.canvas_font(store, canvas, store.object_of(canvas, classes::Canvas::Font));
                let (org, clip) = ([float_of(store, classes::Canvas::OrgX), float_of(store, classes::Canvas::OrgY)], [float_of(store, classes::Canvas::ClipX), float_of(store, classes::Canvas::ClipY)]);
                let at = [float_of(store, classes::Canvas::CurX) as i32, float_of(store, classes::Canvas::CurY) as i32];
                let (kept, start, underlined) = font.clip_text(str_arg(args, 0), at, clip, optional_bool(args, 1).unwrap_or(false));
                if let Some(start) = start {
                    let color = color(store);
                    let crop = Some([org[0], org[1], org[0] + clip[0], org[1] + clip[1]]);
                    self.items.push(CanvasItem::Text { text: kept, position: [(org[0] + start as f32).round(), (org[1] + at[1] as f32).round()], scale: font.scale, color, font: font.path(), clip: crop, underlined });
                }
            }
            Native::DrawText => {
                if ERenderStyle::from_byte(style(store)) == Some(ERenderStyle::None) || store.object_of(canvas, classes::Canvas::Font).is_none() {
                    return Ok(None);
                }
                let font = self.canvas_font(store, canvas, store.object_of(canvas, classes::Canvas::Font));
                let (org, clip) = ([float_of(store, classes::Canvas::OrgX), float_of(store, classes::Canvas::OrgY)], [float_of(store, classes::Canvas::ClipX), float_of(store, classes::Canvas::ClipY)]);
                let cur = [float_of(store, classes::Canvas::CurX), float_of(store, classes::Canvas::CurY)];
                let (size, cur) = match font.wrapped_print(str_arg(args, 0), cur, clip, if store.flag_of(canvas, classes::Canvas::bCenter) { Align::Center } else { Align::Left }) {
                    Some(wrapped) => {
                        let (color, bottom) = (color(store), store.int_of(canvas, classes::Canvas::SizeY) as f32);
                        for line in wrapped.lines.into_iter().filter(|line| org[1] + line.y < bottom && org[1] + line.y + line.height as f32 > 0.0) {
                            self.items.push(CanvasItem::Text { text: line.text, position: [(org[0] + line.x as f32).round(), (org[1] + line.y.trunc()).round()], scale: font.scale, color, font: font.path(), clip: None, underlined: Vec::new() });
                        }
                        (wrapped.size, wrapped.cur)
                    }
                    None => ([0; 2], cur),
                };
                let line_height = float_of(store, classes::Canvas::CurYL).max(size[1] as f32);
                let (cur, line_height) = if optional_bool(args, 1).unwrap_or(true) { ([0.0, cur[1] + line_height], 0.0) } else { ([cur[0] + size[0] as f32, cur[1]], line_height) };
                for (property, value) in [(classes::Canvas::CurX, cur[0]), (classes::Canvas::CurY, cur[1]), (classes::Canvas::CurYL, line_height)] {
                    store.set(canvas, property, Value::Float(value));
                }
            }
            Native::DrawTileClipped => {
                let Some(material) = object_arg(args, 0) else { return Ok(None) };
                let material = self.canvas_path(store, material);
                let (org, clip) = ([float_of(store, classes::Canvas::OrgX), float_of(store, classes::Canvas::OrgY)], [float_of(store, classes::Canvas::ClipX), float_of(store, classes::Canvas::ClipY)]);
                let cur = [float_of(store, classes::Canvas::CurX), float_of(store, classes::Canvas::CurY)];
                let Some((cur, size, uv)) = clip_tile(cur, [float_arg(args, 1), float_arg(args, 2)], [float_arg(args, 3), float_arg(args, 4), float_arg(args, 5), float_arg(args, 6)], clip) else { return Ok(None) };
                let style = style(store);
                if size[0] > 0.0 && size[1] > 0.0 && ERenderStyle::from_byte(style) != Some(ERenderStyle::None) {
                    let position = [org[0] + cur[0], org[1] + cur[1]];
                    let color = color(store);
                    self.items.push(CanvasItem::Tile { material, position, size, uv, color, style });
                }
                store.set(canvas, classes::Canvas::CurX, Value::Float(cur[0] + size[0] + float_of(store, classes::Canvas::SpaceX)));
                store.set(canvas, classes::Canvas::CurY, Value::Float(cur[1]));
                store.set(canvas, classes::Canvas::CurYL, Value::Float(float_of(store, classes::Canvas::CurYL).max(size[1])));
            }
            Native::DrawTile => {
                let Some(material) = object_arg(args, 0) else { return Ok(None) };
                let material = self.canvas_path(store, material);
                let size = [float_arg(args, 1), float_arg(args, 2)];
                let style = style(store);
                if ERenderStyle::from_byte(style) != Some(ERenderStyle::None) {
                    let position = [float_of(store, classes::Canvas::OrgX) + float_of(store, classes::Canvas::CurX), float_of(store, classes::Canvas::OrgY) + float_of(store, classes::Canvas::CurY)];
                    let color = color(store);
                    self.items.push(CanvasItem::Tile { material, position, size, uv: [float_arg(args, 3), float_arg(args, 4), float_arg(args, 5), float_arg(args, 6)], color, style });
                }
                store.set(canvas, classes::Canvas::CurX, Value::Float(float_of(store, classes::Canvas::CurX) + size[0] + float_of(store, classes::Canvas::SpaceX)));
                store.set(canvas, classes::Canvas::CurYL, Value::Float(float_of(store, classes::Canvas::CurYL).max(size[1])));
            }
            _ => return Err(Error::unknown_native(native)),
        }
        Ok(None)
    }
}

struct CanvasFont {
    font: Option<(Arc<str>, Arc<Font>)>,
    scale: [f32; 2],
    space: [f32; 2],
}

struct WrappedLine {
    text: String,
    x: i32,
    y: f32,
    height: i32,
}

struct Wrapped {
    lines: Vec<WrappedLine>,
    size: [i32; 2],
    cur: [f32; 2],
}

impl CanvasFont {
    fn path(&self) -> Option<Arc<str>> {
        self.font.as_ref().map(|(path, _)| path.clone())
    }

    fn glyph_size(&self, c: char) -> Option<[i32; 2]> {
        match &self.font {
            Some((_, font)) => font.glyph(c).map(|g| [g.u_size, g.v_size]),
            None => Some([CHAR_WIDTH as i32, CHAR_HEIGHT as i32]),
        }
    }

    fn advance(&self, width: i32) -> i32 {
        let kerning = self.font.as_ref().map_or(0, |(_, font)| font.kerning);
        ((width as f32 + self.space[0] + kerning as f32) * self.scale[0]) as i32
    }

    fn clipped_len(&self, text: &str) -> [i32; 2] {
        let (mut size, mut skip) = ([0, 0], 0);
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\u{1b}' {
                skip = 3;
            } else if skip > 0 {
                skip -= 1;
            } else {
                let [width, height] = self.glyph_size(c).unwrap_or_default();
                size[0] += if chars.peek().is_some() { self.advance(width) } else { (width as f32 * self.scale[0]) as i32 };
                size[1] = size[1].max((height as f32 * self.scale[1]) as i32);
            }
        }
        size
    }

    /// With `hot_key`, an `&` is not drawn and underlines the character after it, unless that is another `&`; a
    /// trailing `&` ends the text.
    fn clip_text(&self, text: &str, at: [i32; 2], clip: [f32; 2], hot_key: bool) -> (String, Option<i32>, Vec<usize>) {
        let (mut kept, mut start, mut x, mut underlined, mut count) = (String::new(), None, at[0], Vec::new(), 0);
        let mut chars = text.chars().peekable();
        while let Some(mut c) = chars.next() {
            let marked = hot_key && c == '&' && chars.peek() != Some(&'&');
            if marked {
                let Some(next) = chars.next() else { break };
                c = next;
            }
            let Some([width, height]) = self.glyph_size(c) else { continue };
            if x + width > 0 && x as f32 <= clip[0] && at[1] + height > 0 && at[1] as f32 <= clip[1] {
                start.get_or_insert(x);
                if marked {
                    underlined.push(count);
                }
                kept.push(c);
                count += 1;
            }
            x += self.advance(width);
        }
        (kept, start, underlined)
    }

    // Text stops at its first newline, as in retail.
    fn wrapped_print(&self, text: &str, mut cur: [f32; 2], clip: [f32; 2], align: Align) -> Option<Wrapped> {
        if clip[0] < 0.0 || clip[1] < 0.0 {
            return None;
        }
        let chars: Vec<char> = text.chars().collect();
        let (mut rest, mut lines, mut size) = (&chars[..], Vec::new(), [0, 0]);
        while !rest.is_empty() {
            let (mut test, mut clean, mut clean_end, mut got_word, mut i) = ([cur[0] as i32, 0], [0, 0], 0, false, 0);
            while let Some(&c) = rest.get(i).filter(|&&c| c != '\n') {
                let [width, height] = self.glyph_size(c).unwrap_or_default();
                test[0] += self.advance(width);
                test[1] = ((self.space[1] as i32 + height).max(test[1]) as f32 * self.scale[1]) as i32;
                if test[0] as f32 > clip[0] {
                    break;
                }
                i += 1;
                let word_break = matches!(rest.get(i), None | Some(' ' | '\n'));
                if word_break || !got_word {
                    (clean, clean_end) = (test, i);
                    got_word |= word_break;
                }
            }
            if clean_end == 0 {
                break;
            }
            let x = if align == Align::Center { ((clip[0] - clean[0] as f32) * 0.5 + cur[0]) as i32 } else { cur[0] as i32 };
            lines.push(WrappedLine { text: rest[..clean_end].iter().collect(), x, y: cur[1], height: clean[1] });
            cur = [0.0, cur[1] + clean[1] as f32];
            size = [size[0].max(clean[0]), size[1] + clean[1]];
            rest = &rest[clean_end..];
            while rest.first() == Some(&' ') {
                rest = &rest[1..];
            }
        }
        Some(Wrapped { lines, size, cur })
    }
}

fn inset_hud_items(items: &mut [CanvasItem], inset: f32, narrowed: f32) {
    for item in items {
        match item {
            CanvasItem::Tile { position, size, uv, .. } if size[0] > 0.0 && position[0] <= 0.0 && position[0] + size[0] >= narrowed => {
                let per_pixel = uv[2] / size[0];
                uv[0] -= inset * per_pixel;
                uv[2] += 2.0 * inset * per_pixel;
                size[0] += 2.0 * inset;
            }
            CanvasItem::Text { position, clip, .. } => {
                position[0] += inset;
                if let Some(clip) = clip {
                    clip[0] += inset;
                    clip[2] += inset;
                }
            }
            CanvasItem::Tile { position, .. } => position[0] += inset,
            CanvasItem::Portal { rect, .. } => rect[0] += inset,
            CanvasItem::Actor { .. } | CanvasItem::Line { .. } => {}
        }
    }
}

/// A script color struct's members are blue, green, red, alpha.
fn color_members(members: &[Value]) -> Option<[u8; 4]> {
    let byte = |i: usize| match members.get(i) {
        Some(&Value::Byte(b)) => Some(b),
        _ => None,
    };
    Some([byte(2)?, byte(1)?, byte(0)?, byte(3)?])
}

/// Projects a world segment through a camera onto a window of `size` pixels, cut at the near clipping plane.
fn project_line(ends: [Vector; 2], eye: Vector, rotation: Rotator, fov: f32, size: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    let [forward, right, up] = rotation.axes();
    let [a, b] = ends.map(|end| {
        let seen = |axis: Vector| (0..3).map(|i| (end[i] - eye[i]) * axis[i]).sum::<f32>();
        [seen(right), seen(up), seen(forward)]
    });
    if a[2] < NEAR_CLIPPING_PLANE && b[2] < NEAR_CLIPPING_PLANE {
        return None;
    }
    let cut = |near: [f32; 3], far: [f32; 3]| {
        if near[2] >= NEAR_CLIPPING_PLANE {
            return near;
        }
        let t = (NEAR_CLIPPING_PLANE - near[2]) / (far[2] - near[2]);
        [0, 1, 2].map(|i| near[i] + (far[i] - near[i]) * t)
    };
    let scale = size[0] / 2.0 / (fov.to_radians() / 2.0).tan();
    let screen = |p: [f32; 3]| [size[0] / 2.0 + p[0] / p[2] * scale, size[1] / 2.0 - p[1] / p[2] * scale];
    Some((screen(cut(a, b)), screen(cut(b, a))))
}

/// A world point in canvas pixels, Z its depth, with no near-plane cut: a point behind the eye comes out mirrored.
/// The pixel centre sits half a pixel in, and Z assumes an infinite far plane (unverified).
fn project_point(point: Vector, eye: Vector, rotation: Rotator, fov: f32, size: [f32; 2]) -> Vector {
    let [forward, right, up] = rotation.axes().map(|axis| (point - eye).dot(axis));
    let scale = size[0] / 2.0 / (fov.to_radians() / 2.0).tan();
    Vector::new(size[0] / 2.0 + PIXEL_CENTRE + right / forward * scale, size[1] / 2.0 + PIXEL_CENTRE - up / forward * scale, 1.0 - NEAR_CLIPPING_PLANE / forward)
}

fn clip_tile(mut cur: [f32; 2], mut size: [f32; 2], mut uv: [f32; 4], clip: [f32; 2]) -> Option<([f32; 2], [f32; 2], [f32; 4])> {
    if size[0] <= 0.0 || size[1] <= 0.0 {
        return None;
    }
    for axis in 0..2 {
        if cur[axis] < 0.0 {
            let texels = cur[axis] * uv[axis + 2] / size[axis];
            uv[axis] -= texels;
            uv[axis + 2] += texels;
            size[axis] += cur[axis];
            cur[axis] = 0.0;
        }
        let room = clip[axis] - cur[axis];
        if size[axis] > room {
            uv[axis + 2] += (room - size[axis]) * uv[axis + 2] / size[axis];
            size[axis] = room;
        }
    }
    Some((cur, size, uv))
}

pub fn call_slots(items: &[CanvasItem]) -> Vec<usize> {
    let mut slots: Vec<usize> = Vec::new();
    let mut previous = None;
    for item in items {
        if let CanvasItem::Actor { clear_z, fov, .. } = *item {
            let slot = match slots.last() {
                Some(&last) if previous == Some(fov) && !clear_z => last,
                Some(&last) => last + 1,
                None => 0,
            };
            slots.push(slot);
            previous = Some(fov);
        } else {
            previous = None;
        }
    }
    slots
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlotPlan {
    pub fov: f32,
    pub clear_z: bool,
}

pub fn slot_plans(items: &[CanvasItem]) -> Vec<SlotPlan> {
    let calls = items.iter().filter_map(|item| match *item {
        CanvasItem::Actor { clear_z, fov, .. } => Some(SlotPlan { fov, clear_z }),
        _ => None,
    });
    let mut plans = Vec::new();
    for (plan, slot) in calls.zip(call_slots(items)) {
        if slot == plans.len() {
            plans.push(plan);
        }
    }
    plans
}

#[cfg(test)]
mod slot_tests {
    use super::{CanvasItem, SlotPlan, call_slots, slot_plans};
    use crate::ObjectId;

    #[test]
    fn back_to_back_calls_share_a_slot() {
        let call = |clear_z: bool, fov: f32| CanvasItem::Actor { actor: ObjectId::from_index(1), wireframe: false, clear_z, fov, location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into(), view: None };
        let text = CanvasItem::Text { text: String::new(), position: [0.0; 2], scale: [1.0; 2], color: [0; 4], font: None, clip: None, underlined: Vec::new() };
        let items = [call(false, 0.0), call(false, 0.0), call(false, 0.0), text, call(false, 0.0), call(true, 0.0), call(false, 60.0)];
        assert_eq!(call_slots(&items), [0, 0, 0, 1, 2, 3]);
    }

    #[test]
    fn each_slot_takes_the_fov_and_clear_z_of_its_first_call() {
        let call = |clear_z: bool, fov: f32| CanvasItem::Actor { actor: ObjectId::from_index(1), wireframe: false, clear_z, fov, location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into(), view: None };
        let text = || CanvasItem::Text { text: String::new(), position: [0.0; 2], scale: [1.0; 2], color: [0; 4], font: None, clip: None, underlined: Vec::new() };
        let plan = |fov: f32, clear_z: bool| SlotPlan { fov, clear_z };
        let cases = [
            (vec![call(true, 85.0)], vec![plan(85.0, true)]),
            (vec![call(true, 80.0), call(true, 85.0)], vec![plan(80.0, true), plan(85.0, true)]),
            (vec![call(true, 85.0), call(false, 85.0)], vec![plan(85.0, true)]),
            (vec![call(true, 85.0), call(false, 60.0)], vec![plan(85.0, true), plan(60.0, false)]),
            (vec![call(true, 85.0), text(), call(false, 85.0)], vec![plan(85.0, true), plan(85.0, false)]),
        ];
        for (items, plans) in cases {
            assert_eq!(slot_plans(&items), plans, "{items:?}");
        }
    }
}

#[cfg(test)]
mod clip_tests {
    use super::{Align, CanvasFont, CanvasItem, Wrapped, clip_tile, inset_hud_items};

    #[test]
    fn only_a_tile_across_the_narrowed_canvas_fills_the_window() {
        let tile = |position: [f32; 2], size: [f32; 2], uv: [f32; 4]| CanvasItem::Tile { material: "t".into(), position, size, uv, color: [255; 4], style: 1 };
        let text = |position: [f32; 2]| CanvasItem::Text { text: "a".to_owned(), position, scale: [1.0; 2], color: [255; 4], font: None, clip: Some([position[0] - 5.0, 0.0, position[0] + 95.0, 50.0]), underlined: Vec::new() };
        let mut items = vec![tile([0.0, 0.0], [100.0, 50.0], [0.0, 0.0, 200.0, 100.0]), tile([0.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), tile([80.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), text([5.0, 5.0])];
        inset_hud_items(&mut items, 10.0, 100.0);
        assert_eq!(items, vec![tile([0.0, 0.0], [120.0, 50.0], [-20.0, 0.0, 240.0, 100.0]), tile([10.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), tile([90.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), text([15.0, 5.0])]);
    }

    #[test]
    fn clipped_tiles_are_cut_to_the_clip_box() {
        assert_eq!(clip_tile([90.0, 0.0], [20.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 5.0]), Some(([90.0, 0.0], [10.0, 5.0], [0.0, 0.0, 32.0, 16.0])));
        assert_eq!(clip_tile([-5.0, 0.0], [20.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 100.0]), Some(([0.0, 0.0], [15.0, 10.0], [16.0, 0.0, 48.0, 32.0])));
        assert_eq!(clip_tile([120.0, 0.0], [20.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 100.0]), Some(([120.0, 0.0], [-20.0, 10.0], [0.0, 0.0, -64.0, 32.0])));
        assert_eq!(clip_tile([0.0, 0.0], [0.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 100.0]), None);
    }

    fn font(space: [f32; 2]) -> CanvasFont {
        CanvasFont { font: None, scale: [1.0; 2], space }
    }

    #[test]
    fn clipped_text_keeps_the_glyphs_overlapping_the_box() {
        let font = font([0.0; 2]);
        assert_eq!(font.clip_text("abc", [-5, 0], [20.0, 100.0], false), ("abc".to_owned(), Some(-5), Vec::new()));
        assert_eq!(font.clip_text("abc", [-10, 0], [20.0, 100.0], false), ("bc".to_owned(), Some(-2), Vec::new()));
        assert_eq!(font.clip_text("abc", [0, 0], [4.0, 100.0], false), ("a".to_owned(), Some(0), Vec::new()));
        assert_eq!(font.clip_text("abc", [0, 101], [20.0, 100.0], false), (String::new(), None, Vec::new()));
    }

    #[test]
    fn a_hot_key_ampersand_underlines_the_next_character() {
        let font = font([0.0; 2]);
        let clip = [100.0; 2];
        assert_eq!(font.clip_text("&Exit", [0, 0], clip, true), ("Exit".to_owned(), Some(0), vec![0]));
        assert_eq!(font.clip_text("&Exit", [0, 0], clip, false), ("&Exit".to_owned(), Some(0), Vec::new()));
        assert_eq!(font.clip_text("a&&b", [0, 0], clip, true), ("a&b".to_owned(), Some(0), vec![2]));
        assert_eq!(font.clip_text("ab&", [0, 0], clip, true), ("ab".to_owned(), Some(0), Vec::new()));
    }

    #[test]
    fn a_world_line_is_projected_and_cut_at_the_near_plane() {
        let size = [200.0, 100.0];
        let line = |a: [f32; 3], b: [f32; 3]| super::project_line([a.into(), b.into()], [0.0; 3].into(), [0; 3].into(), 90.0, size);
        let Some((from, to)) = line([100.0, 0.0, 0.0], [100.0, 100.0, 50.0]) else { panic!() };
        assert!(from.iter().zip([100.0, 50.0]).all(|(a, b): (&f32, f32)| (a - b).abs() < 1e-3), "{from:?}");
        assert!(to.iter().zip([200.0, 0.0]).all(|(a, b): (&f32, f32)| (a - b).abs() < 1e-3), "{to:?}");
        assert_eq!(line([-10.0, 0.0, 0.0], [1.0, 0.0, 0.0]), None);
        let Some((behind, _)) = line([-100.0, 0.0, 0.0], [100.0, 10.0, 0.0]) else { panic!() };
        assert!(behind[0] > to[0], "a point behind the eye is cut to the near plane, far right of the screen");
    }

    #[test]
    fn text_size_spaces_every_glyph_but_the_last_and_skips_colour_codes() {
        let font = font([2.0, 0.0]);
        assert_eq!(font.clipped_len("abc"), [28, 16]);
        assert_eq!(font.clipped_len("\u{1b}xyzab"), [18, 16]);
    }

    #[test]
    fn wrapped_text_breaks_at_words_and_stops_at_a_newline() {
        let font = font([0.0; 2]);
        let lines = |wrapped: &Wrapped| wrapped.lines.iter().map(|line| (line.text.clone(), line.x, line.y)).collect::<Vec<_>>();
        let Some(one) = font.wrapped_print("aa bb", [0.0; 2], [40.0, 100.0], Align::Left) else { panic!() };
        assert_eq!((lines(&one), one.size, one.cur), (vec![("aa bb".to_owned(), 0, 0.0)], [40, 16], [0.0, 16.0]));
        let Some(two) = font.wrapped_print("aa bb", [0.0; 2], [30.0, 100.0], Align::Left) else { panic!() };
        assert_eq!((lines(&two), two.size, two.cur), (vec![("aa".to_owned(), 0, 0.0), ("bb".to_owned(), 0, 16.0)], [16, 32], [0.0, 32.0]));
        let Some(newline) = font.wrapped_print("a\nb", [0.0; 2], [40.0, 100.0], Align::Left) else { panic!() };
        assert_eq!(lines(&newline), vec![("a".to_owned(), 0, 0.0)]);
        let Some(centered) = font.wrapped_print("aa", [0.0; 2], [40.0, 100.0], Align::Center) else { panic!() };
        assert_eq!(lines(&centered), vec![("aa".to_owned(), 12, 0.0)]);
        assert!(font.wrapped_print("aa", [0.0; 2], [-1.0, 100.0], Align::Left).is_none());
    }
}
