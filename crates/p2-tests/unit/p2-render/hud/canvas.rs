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
