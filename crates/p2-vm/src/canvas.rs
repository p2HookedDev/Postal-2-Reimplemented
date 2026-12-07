use std::sync::Arc;

use p2_assets::{Font, read_font};

use p2_math::{Rotator, Vector};
use rustc_hash::FxHashMap;
use crate::native_id::Native;
use crate::enums::ERenderStyle;
use crate::interp::{float, truthy};
use crate::natives::float_arg;
use crate::{Error, InteractionOrder, LoaderRef, ObjectId, ObjectStore, Value, Vm};
use crate::classes;

const CHAR_WIDTH: f32 = 8.0;
const CHAR_HEIGHT: f32 = 16.0;

#[derive(Debug, Clone, PartialEq)]
pub enum CanvasItem {
    Tile { material: Arc<str>, position: [f32; 2], size: [f32; 2], uv: [f32; 4], color: [u8; 4], style: u8 },
    Text { text: String, position: [f32; 2], scale: [f32; 2], color: [u8; 4], font: Option<Arc<str>> },
    Actor { actor: ObjectId, clear_z: bool, fov: f32, location: Vector, rotation: Rotator, scale: Vector },
}

#[derive(Default)]
pub(crate) struct Canvas {
    pub(crate) object: Option<ObjectId>,
    items: Vec<CanvasItem>,
    clear_next: bool,
    paths: FxHashMap<ObjectId, Arc<str>>,
    fonts: FxHashMap<ObjectId, Option<Arc<Font>>>,
    hud_inset: f32,
}

impl<L: LoaderRef> Vm<L> {
    pub fn set_hud_inset(&mut self, inset: f32) {
        self.media.canvas.hud_inset = inset;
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
        if let Some(viewport) = self.viewport() {
            self.store.set(canvas, classes::Canvas::Viewport, Value::Object(Some(viewport)));
        }
        self.media.canvas.items.clear();
        self.media.canvas.clear_next = false;
        self.process_interactions("Process_PreRender", Value::Object(Some(canvas)), InteractionOrder::LocalFirst)?;
        if let Some(hud) = hud {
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
        let next = Vec::with_capacity(self.media.canvas.items.len());
        Ok(std::mem::replace(&mut self.media.canvas.items, next))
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
        self.media.canvas.native(&mut self.store, native, this, args)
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

    fn canvas_font(&mut self, store: &ObjectStore, canvas: ObjectId) -> CanvasFont {
        let scale = [store.float_of(canvas, classes::Canvas::FontScaleX), store.float_of(canvas, classes::Canvas::FontScaleY)].map(|s| if s == 0.0 { 1.0 } else { s });
        let font = store.object_of(canvas, classes::Canvas::Font).and_then(|font| self.fonts.get(&font).cloned().flatten().map(|found| (self.canvas_path(store, font), found)));
        CanvasFont { font, scale, space_x: store.float_of(canvas, classes::Canvas::SpaceX) }
    }

    #[expect(clippy::unnecessary_wraps, reason = "every native dispatcher has this shape: `natives::call` returns its result")]
    fn native(&mut self, store: &mut ObjectStore, native: Native, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
        let Some(canvas) = this else { return Ok(None) };
        let float_of = |store: &ObjectStore, property: crate::native::Field<f32>| store.float_of(canvas, property);
        let string = |args: &[Value]| match args.first() {
            Some(Value::Str(text)) => text.to_string(),
            _ => String::new(),
        };
        let color = |store: &mut ObjectStore| store.color_of(canvas, classes::Canvas::DrawColor).unwrap_or([255; 4]);
        let style = |store: &ObjectStore| match store.get(canvas, classes::Canvas::Style) {
            Some(Value::Byte(style)) => style,
            _ => 1,
        };
        match native {
            Native::StrLen | Native::TextSize => {
                let [width, height] = self.canvas_font(store, canvas).size(&string(args));
                for (slot, value) in args.iter_mut().skip(1).zip([width, height]) {
                    *slot = Value::Float(value);
                }
            }
            // Retail cuts a glyph at the clip edge; we draw it whole, as dropping it hid text in tight menus.
            Native::DrawTextClipped => {
                let text = string(args);
                let font = self.canvas_font(store, canvas);
                let (org, clip) = ([float_of(store, classes::Canvas::OrgX), float_of(store, classes::Canvas::OrgY)], [float_of(store, classes::Canvas::ClipX), float_of(store, classes::Canvas::ClipY)]);
                let (x, y) = (float_of(store, classes::Canvas::CurX).round(), float_of(store, classes::Canvas::CurY).round());
                let (kept, start) = clip_text(x, &font.glyphs(&text).collect::<Vec<_>>(), clip[0]);
                let height = font.size(&text)[1];
                if let Some(start) = start.filter(|_| ERenderStyle::from_byte(style(store)) != Some(ERenderStyle::None) && y < clip[1] && y + height > 0.0) {
                    let color = color(store);
                    self.items.push(CanvasItem::Text { text: kept, position: [org[0] + start, org[1] + y], scale: font.scale, color, font: font.path() });
                }
            }
            Native::DrawText => {
                let text = string(args);
                let font = self.canvas_font(store, canvas);
                let [width, height] = font.size(&text);
                let position = [float_of(store, classes::Canvas::OrgX) + float_of(store, classes::Canvas::CurX), float_of(store, classes::Canvas::OrgY) + float_of(store, classes::Canvas::CurY)];
                let x = if store.flag_of(canvas, classes::Canvas::bCenter) {
                    float_of(store, classes::Canvas::OrgX) + (float_of(store, classes::Canvas::ClipX) - width) / 2.0
                } else {
                    position[0]
                };
                if ERenderStyle::from_byte(style(store)) != Some(ERenderStyle::None) {
                    let color = color(store);
                    self.items.push(CanvasItem::Text { text, position: [x, position[1]], scale: font.scale, color, font: font.path() });
                }
                if args.get(1).is_some_and(truthy) {
                    store.set(canvas, classes::Canvas::CurX, Value::Float(0.0));
                    store.set(canvas, classes::Canvas::CurY, Value::Float(float_of(store, classes::Canvas::CurY) + height));
                } else {
                    store.set(canvas, classes::Canvas::CurX, Value::Float(float_of(store, classes::Canvas::CurX) + width));
                }
                store.set(canvas, classes::Canvas::CurYL, Value::Float(height));
            }
            Native::DrawTileClipped => {
                let material = match args.first() {
                    Some(&Value::Object(Some(material))) => self.canvas_path(store, material),
                    _ => return Ok(None),
                };
                let (org, clip) = ([float_of(store, classes::Canvas::OrgX), float_of(store, classes::Canvas::OrgY)], [float_of(store, classes::Canvas::ClipX), float_of(store, classes::Canvas::ClipY)]);
                let at = [float_of(store, classes::Canvas::CurX), float_of(store, classes::Canvas::CurY)];
                if let Some((at, size, uv)) = clip_tile(at, [float_arg(args, 1), float_arg(args, 2)], [float_arg(args, 3), float_arg(args, 4), float_arg(args, 5), float_arg(args, 6)], clip) {
                    let style = style(store);
                    if ERenderStyle::from_byte(style) != Some(ERenderStyle::None) {
                        let position = [org[0] + at[0], org[1] + at[1]];
                        let color = color(store);
                        self.items.push(CanvasItem::Tile { material, position, size, uv, color, style });
                    }
                    store.set(canvas, classes::Canvas::CurX, Value::Float(at[0] + size[0] + float_of(store, classes::Canvas::SpaceX)));
                    store.set(canvas, classes::Canvas::CurYL, Value::Float(float_of(store, classes::Canvas::CurYL).max(size[1])));
                }
            }
            Native::DrawTile => {
                let material = match args.first() {
                    Some(&Value::Object(Some(material))) => self.canvas_path(store, material),
                    _ => return Ok(None),
                };
                let size = [float_arg(args, 1), float_arg(args, 2)];
                let style = style(store);
                if ERenderStyle::from_byte(style) != Some(ERenderStyle::None) {
                    let position = [float_of(store, classes::Canvas::OrgX) + float_of(store, classes::Canvas::CurX), float_of(store, classes::Canvas::OrgY) + float_of(store, classes::Canvas::CurY)];
                    let color = color(store);
                    self.items.push(CanvasItem::Tile { material, position, size, uv: [float_arg(args, 3), float_arg(args, 4), float_arg(args, 5), float_arg(args, 6)], color, style });
                }
                store.set(canvas, classes::Canvas::CurX, Value::Float(float_of(store, classes::Canvas::CurX) + size[0]));
                store.set(canvas, classes::Canvas::CurYL, Value::Float(size[1]));
            }
            Native::DrawActor => {
                let clears = args.get(2).is_some_and(truthy);
                if let Some(&Value::Object(Some(actor))) = args.first() {
                    let clear_z = clears || std::mem::take(&mut self.clear_next);
                    let fov = args.get(3).map_or(0.0, float);
                    let draw_scale = store.float_of(actor, classes::Actor::DrawScale);
                    let scale = store.vector(actor, classes::Actor::DrawScale3D).map(|s| s * draw_scale);
                    let (location, rotation) = (store.vector(actor, classes::Actor::Location), store.rotator_of(actor, classes::Actor::Rotation));
                    self.items.push(CanvasItem::Actor { actor, clear_z, fov, location, rotation, scale });
                } else if clears {
                    self.clear_next = true;
                }
            }
            _ => {}
        }
        Ok(None)
    }
}

struct CanvasFont {
    font: Option<(Arc<str>, Arc<Font>)>,
    scale: [f32; 2],
    space_x: f32,
}

impl CanvasFont {
    fn path(&self) -> Option<Arc<str>> {
        self.font.as_ref().map(|(path, _)| path.clone())
    }

    fn glyphs<'a>(&'a self, text: &'a str) -> impl Iterator<Item = (char, f32)> + 'a {
        glyph_advances(self.font.as_ref().map(|(_, font)| &**font), text, self.scale[0], self.space_x)
    }

    fn size(&self, text: &str) -> [f32; 2] {
        match &self.font {
            Some((_, font)) => {
                let height = text.chars().filter_map(|c| font.glyph(c)).fold(0.0_f32, |h, g| h.max(g.v_size as f32));
                [self.glyphs(text).map(|(_, w)| w).sum::<f32>(), (height * self.scale[1]).trunc()]
            }
            None => [text.chars().count() as f32 * CHAR_WIDTH * self.scale[0], CHAR_HEIGHT * self.scale[1]],
        }
    }
}

fn glyph_advances<'a>(font: Option<&'a Font>, text: &'a str, scale: f32, space_x: f32) -> impl Iterator<Item = (char, f32)> + 'a {
    let spacing = font.map_or(0.0, |font| space_x + font.kerning as f32);
    let mut chars = text.chars();
    let mut glyphs = std::iter::from_fn(move || {
        loop {
            let c = chars.next()?;
            let Some(font) = font else { return Some((c, (CHAR_WIDTH * scale).trunc())) };
            if c == '\u{1b}' {
                chars.nth(2);
            } else if let Some(g) = font.glyph(c) {
                return Some((c, (g.u_size as f32 * scale).trunc() + space_x + font.kerning as f32));
            }
        }
    })
    .peekable();
    std::iter::from_fn(move || {
        let (c, advance) = glyphs.next()?;
        Some((c, if glyphs.peek().is_some() { advance } else { advance - spacing }))
    })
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
            CanvasItem::Tile { position, .. } | CanvasItem::Text { position, .. } => position[0] += inset,
            CanvasItem::Actor { .. } => {}
        }
    }
}

fn clip_tile(mut at: [f32; 2], mut size: [f32; 2], mut uv: [f32; 4], clip: [f32; 2]) -> Option<([f32; 2], [f32; 2], [f32; 4])> {
    for axis in 0..2 {
        if size[axis] <= 0.0 {
            return None;
        }
        if at[axis] < 0.0 {
            let cut = (-at[axis]).min(size[axis]);
            let texels = uv[axis + 2] * cut / size[axis];
            uv[axis] += texels;
            uv[axis + 2] -= texels;
            size[axis] -= cut;
            at[axis] = 0.0;
        }
        if at[axis] + size[axis] > clip[axis] {
            let keep = (clip[axis] - at[axis]).max(0.0);
            uv[axis + 2] *= keep / size.get(axis).copied().filter(|&s| s > 0.0)?;
            size[axis] = keep;
        }
    }
    (size[0] > 0.0 && size[1] > 0.0).then_some((at, size, uv))
}

fn clip_text(mut x: f32, glyphs: &[(char, f32)], clip: f32) -> (String, Option<f32>) {
    let (mut kept, mut start) = (String::new(), None);
    for &(c, width) in glyphs {
        if x + width > 0.0 && x < clip {
            start.get_or_insert(x);
            kept.push(c);
        }
        x += width;
    }
    (kept, start)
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
        let call = |clear_z: bool, fov: f32| CanvasItem::Actor { actor: ObjectId::from_index(1), clear_z, fov, location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into() };
        let text = CanvasItem::Text { text: String::new(), position: [0.0; 2], scale: [1.0; 2], color: [0; 4], font: None };
        let items = [call(false, 0.0), call(false, 0.0), call(false, 0.0), text, call(false, 0.0), call(true, 0.0), call(false, 60.0)];
        assert_eq!(call_slots(&items), [0, 0, 0, 1, 2, 3]);
    }

    #[test]
    fn each_slot_takes_the_fov_and_clear_z_of_its_first_call() {
        let call = |clear_z: bool, fov: f32| CanvasItem::Actor { actor: ObjectId::from_index(1), clear_z, fov, location: [0.0; 3].into(), rotation: [0; 3].into(), scale: [1.0; 3].into() };
        let text = || CanvasItem::Text { text: String::new(), position: [0.0; 2], scale: [1.0; 2], color: [0; 4], font: None };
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
    use super::{CanvasItem, clip_text, clip_tile, inset_hud_items};

    #[test]
    fn only_a_tile_across_the_narrowed_canvas_fills_the_window() {
        let tile = |position: [f32; 2], size: [f32; 2], uv: [f32; 4]| CanvasItem::Tile { material: "t".into(), position, size, uv, color: [255; 4], style: 1 };
        let text = |position: [f32; 2]| CanvasItem::Text { text: "a".to_owned(), position, scale: [1.0; 2], color: [255; 4], font: None };
        let mut items = vec![tile([0.0, 0.0], [100.0, 50.0], [0.0, 0.0, 200.0, 100.0]), tile([0.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), tile([80.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), text([5.0, 5.0])];
        inset_hud_items(&mut items, 10.0, 100.0);
        assert_eq!(items, vec![tile([0.0, 0.0], [120.0, 50.0], [-20.0, 0.0, 240.0, 100.0]), tile([10.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), tile([90.0, 0.0], [20.0, 20.0], [0.0, 0.0, 20.0, 20.0]), text([15.0, 5.0])]);
    }

    #[test]
    fn clipped_tiles_are_cut_to_the_clip_box() {
        assert_eq!(clip_tile([90.0, 0.0], [20.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 5.0]), Some(([90.0, 0.0], [10.0, 5.0], [0.0, 0.0, 32.0, 16.0])));
        assert_eq!(clip_tile([-5.0, 0.0], [20.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 100.0]), Some(([0.0, 0.0], [15.0, 10.0], [16.0, 0.0, 48.0, 32.0])));
        assert_eq!(clip_tile([120.0, 0.0], [20.0, 10.0], [0.0, 0.0, 64.0, 32.0], [100.0, 100.0]), None);
    }

    #[test]
    fn clipped_text_keeps_the_glyphs_overlapping_the_box() {
        let glyphs = [('a', 10.0), ('b', 10.0), ('c', 10.0)];
        assert_eq!(clip_text(-5.0, &glyphs, 25.0), ("abc".to_owned(), Some(-5.0)));
        assert_eq!(clip_text(-15.0, &glyphs, 4.0), ("b".to_owned(), Some(-5.0)));
        assert_eq!(clip_text(30.0, &glyphs, 25.0), (String::new(), None));
    }
}
