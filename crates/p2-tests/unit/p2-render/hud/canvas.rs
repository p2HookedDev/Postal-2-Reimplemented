use super::*;
use bevy::ecs::system::RunSystemOnce;
use p2_assets::OscillationType;

#[test]
fn each_painted_segment_precedes_the_next_actor_and_the_last_stays_on_top() {
    let tile = |x| CanvasItem::Tile {
        material: "Background".into(), position: [x, 0.0], size: [10.0; 2], uv: [0.0; 4],
        color: [255; 4], style: 1,
    };
    let draw = |fov| CanvasItem::Actor {
        actor: p2_handoff::ObjectId::from_index(1), wireframe: false, clear_z: false, fov, view: None,
        location: Default::default(), rotation: Default::default(), scale: [1.0; 3].into(),
    };
    let items = [tile(0.0), draw(80.0), draw(80.0), draw(70.0), tile(1.0), tile(2.0), draw(70.0), tile(3.0)];
    let actual = canvas_segments(&items).collect::<Vec<_>>();
    assert_eq!(actual, [(Some(0), &items[..1]), (Some(2), &items[4..6]), (None, &items[7..])]);
    assert_eq!(canvas_segments(&items[1..4]).count(), 0);
    assert_eq!(canvas_segments(&items[..1]).next(), Some((None, &items[..1])));
    assert_eq!(canvas_segments(&[]).count(), 0);
}

#[test]
fn a_map_change_keeps_the_shared_paintings_only() {
    let mut painter = CanvasPainter::default();
    let painted = Some(PaintedTile { id: egui::TextureId::User(1), original: egui::TextureId::User(1), texels: egui::Vec2::ONE, pass: None, masked: None, translucent: None });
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
        self.ready.then(|| Some(CanvasImage { image: images.add(Image::default()), texels: egui::vec2(32.0, 32.0), pass: None, uv: Vec::new(), animation: None }))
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
        let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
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

#[test]
fn a_moving_tile_keeps_its_exact_rect_and_the_filter_of_its_scale() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<bevy_egui::EguiUserTextures>();
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).expect("the egui stores");
    let mut images = Assets::<Image>::default();
    let mut painter = CanvasPainter::default();
    let mut source = Reads { asked: 0, ready: true };
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
    let mut painted = |per_point: f32, sharp_hud, items: &[CanvasItem]| {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
        input.viewports.get_mut(&input.viewport_id).unwrap().native_pixels_per_point = Some(per_point);
        ctx.begin_pass(input);
        assert_eq!(ctx.pixels_per_point(), per_point);
        let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
        painter.paint(&ctx, rect, items, &ModernView { sharp_hud, ..Default::default() }, &mut source, &mut stores);
        let tiles: Vec<_> = ctx.end_pass().shapes.iter().filter_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) => Some((mesh.calc_bounds(), [mesh.vertices[0].uv, mesh.vertices[3].uv], mesh.texture_id)),
            _ => None,
        }).collect();
        assert_eq!(tiles.len(), items.len());
        tiles
    };
    let tile = |at: f32, width, height, u: [f32; 2]| CanvasItem::Tile {
        material: "t".into(), position: [at, 8.0], size: [width, height], uv: [u[0], 0.0, u[1], 32.0], color: [255; 4], style: 1,
    };
    let mut nearest = None;
    for per_point in [1.0, 2.0] {
        let (whole, fractional) = (64.0 / per_point, 64.4 / per_point);
        for step in 0_u8..=10 {
            let left = (10.0 + f32::from(step) * 0.1) / per_point;
            let places = [(left, whole), (left + whole, fractional), (left, whole)];
            let items = [tile(left, whole, whole, [0.0, 32.0]), tile(left + whole, fractional, whole, [0.0, 32.0]), tile(left, whole, whole, [32.0, -32.0])];
            let (sharp, classic) = (painted(per_point, true, &items), painted(per_point, false, &items));
            for (at, (left, size)) in places.into_iter().enumerate() {
                let exact = egui::Rect::from_min_size(egui::pos2(left, 8.0), egui::vec2(size, whole));
                assert_eq!((sharp[at].0, classic[at].0), (exact, exact), "tile {at}, step {step}, {per_point} pixels per point");
            }
            assert_eq!(sharp[0].0.right_top(), sharp[1].0.left_top());
            assert_eq!(sharp[0].0.right_bottom(), sharp[1].0.left_bottom());
            assert_eq!(sharp[1], classic[1], "a fractional scale samples as Classic does");
            assert_eq!(sharp[0].1, [egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)]);
            assert_eq!(sharp[2].1, [egui::pos2(1.0, 0.0), egui::pos2(0.0, 1.0)]);
            let nearest = *nearest.get_or_insert(sharp[0].2);
            assert_ne!(nearest, classic[0].2);
            assert_eq!([sharp[0].2, sharp[2].2], [nearest; 2]);
        }
    }
    assert_eq!(images.len(), 2);
    let (_, copy) = images.iter().find(|(id, _)| contexts.image_id(*id) == nearest).unwrap();
    let bevy::image::ImageSampler::Descriptor(sampler) = &copy.sampler else { panic!("missing sampler") };
    let point = bevy::image::ImageFilterMode::Nearest;
    assert_eq!((sampler.min_filter, sampler.mag_filter), (point, point));
}

#[test]
fn masked_tiles_reuse_the_original_image_when_alpha_is_binary_before_filtering() {
    let mut image = Image::default();
    image.texture_descriptor.size.width = 2;
    image.texture_descriptor.size.height = 2;
    image.texture_descriptor.mip_level_count = 2;
    let mut data = vec![255; 20];
    data[19] = 128;
    image.data = Some(data);
    assert!(can_reuse(TileStyle::Translucent, &image));
    image.data.as_mut().unwrap()[..4].fill(0);
    assert!(can_reuse(TileStyle::Masked, &image));
    assert!(!can_reuse(TileStyle::Translucent, &image));
    image.data.as_mut().unwrap()[3] = 128;
    assert!(!can_reuse(TileStyle::Masked, &image));
}

#[derive(Default)]
struct TileReads {
    base_reads: usize,
    styles: Vec<TileStyle>,
    defer: bool,
}

impl CanvasSource for TileReads {
    fn texture(&mut self, material: &str, images: &mut Assets<Image>) -> Option<Option<CanvasImage>> {
        self.base_reads += 1;
        let pass = match material {
            "Map.Glass" => Some(FrameBufferBlending::AlphaBlend),
            "Map.Halo" => Some(FrameBufferBlending::AlphaModulate),
            "Map.Flare" => Some(FrameBufferBlending::Translucent),
            _ => None,
        };
        let image = Image { data: Some(vec![40, 50, 60, 128]), ..Default::default() };
        Some(Some(CanvasImage { image: images.add(image), texels: egui::vec2(64.0, 32.0), pass, uv: Vec::new(), animation: None }))
    }

    fn styled_texture(&mut self, _: &str, style: TileStyle) -> Option<Option<Picture>> {
        self.styles.push(style);
        (!self.defer).then(|| Some(Picture::still(Image::default())))
    }

    fn font(&mut self, _: &str, _: &mut Assets<Image>) -> Option<Option<CanvasFont>> {
        Some(None)
    }
}

#[test]
fn texture_styles_are_independent_and_a_material_keeps_its_pass_in_any_draw_order() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<bevy_egui::EguiUserTextures>();
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).unwrap();
    let mut images = Assets::<Image>::default();
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
    let mut painter = CanvasPainter::default();
    let mut source = TileReads { defer: true, ..Default::default() };
    let normal = ERenderStyle::Normal as u8;
    let mask = ERenderStyle::Masked as u8;
    let add = ERenderStyle::Translucent as u8;
    assert!(painter.tile("Map.Icon", mask, &mut source, &mut stores).is_none());
    source.defer = false;
    let [masked, additive, plain, again] = [mask, add, normal, mask].map(|style| painter.tile("Map.Icon", style, &mut source, &mut stores).unwrap());
    assert_eq!(again.id, masked.id);
    assert_ne!(masked.id, additive.id);
    assert_ne!(additive.id, plain.id);
    assert_ne!(masked.id, plain.id);
    assert_eq!(source.base_reads, 1);
    assert_eq!(painter.texture("Map.Icon", &mut source, &mut stores), Some((plain.id, egui::vec2(64.0, 32.0))));

    let color = [120, 110, 50, 80];
    let over = egui::Color32::from_rgba_unmultiplied(120, 110, 50, 80);
    let straight = egui::Color32::from_rgba_premultiplied(120, 110, 50, 80);
    let glow = egui::Color32::from_rgba_premultiplied(120, 110, 50, 0);
    assert_eq!(plain.tint(normal, color), over);
    assert_eq!(additive.tint(add, color), glow);
    for (name, expected) in [("Map.Glass", over), ("Map.Halo", straight), ("Map.Flare", glow)] {
        let first = painter.tile(name, add, &mut source, &mut stores).unwrap();
        for style in [mask, normal, add] {
            let tile = painter.tile(name, style, &mut source, &mut stores).unwrap();
            assert_eq!(tile.id, first.id);
            assert_eq!(tile.tint(style, color), expected);
        }
    }
    assert_eq!(source.styles, [TileStyle::Masked, TileStyle::Masked, TileStyle::Translucent]);
    assert_eq!(painter.images.len(), 6);
    painter.forget_map("Map");
    assert!(painter.images.is_empty());
    assert!(painter.painted().is_empty());
}

#[test]
fn a_movie_does_not_replace_the_shared_poster_after_travel() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<bevy_egui::EguiUserTextures>();
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).unwrap();
    let mut images = Assets::<Image>::default();
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
    let mut painter = CanvasPainter::default();
    let mut source = TileReads::default();
    let name = "Clips.Reels.Intro";
    let poster = painter.texture(name, &mut source, &mut stores).unwrap();
    let masked = painter.tile(name, ERenderStyle::Masked as u8, &mut source, &mut stores).unwrap().id;
    let clip = stores.images.add(Image::default());
    painter.set_image(name.into(), &clip, [256.0, 128.0], stores.contexts);
    let playing = painter.texture(name, &mut source, &mut stores).unwrap();
    assert_ne!(playing.0, poster.0);
    assert_eq!(playing.1, egui::vec2(256.0, 128.0));
    assert_eq!(painter.tile(name, ERenderStyle::Masked as u8, &mut source, &mut stores).unwrap().id, playing.0);
    painter.set_image("Transient.Second".into(), &clip, [256.0, 128.0], stores.contexts);
    drop(clip);
    painter.forget_map("OldMap");
    assert_eq!(painter.texture(name, &mut source, &mut stores), Some(poster));
    assert_eq!(painter.tile(name, ERenderStyle::Masked as u8, &mut source, &mut stores).unwrap().id, masked);
    assert_ne!(painter.texture("Transient.Second", &mut source, &mut stores).unwrap().0, playing.0);
    assert_eq!(source.base_reads, 2);
}

struct Moving {
    uv: Vec<UvModifier>,
    reads: usize,
}

impl CanvasSource for Moving {
    fn texture(&mut self, material: &str, images: &mut Assets<Image>) -> Option<Option<CanvasImage>> {
        self.reads += 1;
        let image = images.add(Image { data: Some(vec![40, 50, 60, 128]), ..Default::default() });
        let uv = if material.ends_with("Still") { Vec::new() } else { self.uv.clone() };
        Some(Some(CanvasImage { image, texels: egui::vec2(64.0, 32.0), pass: None, uv, animation: None }))
    }

    fn styled_texture(&mut self, _: &str, _: TileStyle) -> Option<Option<Picture>> {
        Some(Some(Picture::still(Image::default())))
    }

    fn font(&mut self, _: &str, _: &mut Assets<Image>) -> Option<Option<CanvasFont>> {
        Some(None)
    }
}

fn clock(seconds: f32) -> AnimatedImages {
    let mut time = bevy::time::Time::<()>::default();
    time.advance_by(std::time::Duration::from_secs_f32(seconds));
    let mut world = bevy::ecs::world::World::new();
    world.insert_resource(time);
    world.init_resource::<AnimatedImages>();
    world.init_resource::<crate::world::frame_facts::FrameFacts>();
    world.init_resource::<Assets<Image>>();
    world.run_system_once(crate::effects::animated_images::animate_images).unwrap();
    world.remove_resource::<AnimatedImages>().unwrap()
}

fn tile_mesh(painter: &mut CanvasPainter, item: CanvasItem, modern: ModernView, source: &mut impl CanvasSource, stores: &mut CanvasStores) -> egui::Mesh {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput { screen_rect: Some(rect), ..Default::default() });
    painter.paint(&ctx, rect, &[item], &modern, source, stores);
    let shapes = ctx.end_pass().shapes;
    let [egui::epaint::ClippedShape { shape: egui::Shape::Mesh(mesh), .. }] = &shapes[..] else { panic!("expected one mesh") };
    egui::Mesh::clone(mesh)
}

fn moving_tile(material: &str, size: [f32; 2], uv: [f32; 4], style: ERenderStyle) -> CanvasItem {
    CanvasItem::Tile { material: material.into(), position: [10.0, 20.0], size, uv, color: [120, 110, 50, 80], style: style as u8 }
}

#[test]
fn a_panned_tile_moves_before_its_oscillator_or_scale_stretches_it() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<bevy_egui::EguiUserTextures>();
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).unwrap();
    let mut images = Assets::<Image>::default();
    let pan = UvModifier::Panner { direction: [1.0, 0.0], rate: 0.25 };
    let scale = UvModifier::Scaler { scale: [0.5, 1.0], offset: [0.0; 2] };
    let stretch = UvModifier::Oscillator {
        rate: [0.25, 0.0], phase: [0.0; 2], amplitude: [1.0, 0.0], kind: [OscillationType::Stretch, OscillationType::Other], offset: [0.0; 2],
    };
    for (inner, expected) in [(scale, [[0.5, 1.5], [1.0, 2.0]]), (stretch, [[0.25, 0.75], [1.0, 2.0]])] {
        let mut painter = CanvasPainter::default();
        let mut source = Moving { uv: vec![pan, inner], reads: 0 };
        for (seconds, [left, right]) in [0.0, 1.0].into_iter().zip(expected) {
            let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut clock(seconds) };
            let item = moving_tile("Map.Moving", [32.0, 16.0], [16.0, 8.0, 32.0, 16.0], ERenderStyle::Normal);
            let mesh = tile_mesh(&mut painter, item, ModernView::default(), &mut source, &mut stores);
            let corners = [[left, 0.25], [right, 0.25], [left, 0.75], [right, 0.75]];
            for (vertex, [u, v]) in mesh.vertices.iter().zip(corners) {
                assert!((vertex.uv - egui::pos2(u, v)).length() < 1e-5, "{inner:?} at {seconds}: {:?} is not {u}, {v}", vertex.uv);
            }
        }
        assert_eq!(source.reads, 1);
    }
}

#[test]
fn a_skewed_tile_turns_every_corner_and_changes_nothing_else() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<bevy_egui::EguiUserTextures>();
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).unwrap();
    let mut images = Assets::<Image>::default();
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
    let swap = UvModifier::Matrix { planes: [[0.0, 1.0, 0.0, 0.0], [1.0, 0.5, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]] };
    let mut source = Moving { uv: vec![swap], reads: 0 };
    let mut painter = CanvasPainter::default();
    let [still_id, moving_id] = ["Map.Still", "Map.Moving"].map(|name| painter.texture(name, &mut source, &mut stores).unwrap().0);
    let rects = [
        ([32.0, 8.0], [16.0, 8.0, 32.0, 8.0]),
        ([32.0, 8.0], [48.0, 8.0, -32.0, 8.0]),
        ([128.0, 64.0], [0.0, 0.0, 64.0, 32.0]),
        ([100.0, 50.0], [64.0, 32.0, -64.0, -32.0]),
    ];
    for sharp_hud in [false, true] {
        let modern = ModernView { sharp_hud, ..Default::default() };
        for style in [ERenderStyle::Normal, ERenderStyle::Masked, ERenderStyle::Translucent] {
            let mut sampled = Vec::new();
            for (size, uv) in rects {
                let [still, moving] = ["Map.Still", "Map.Moving"]
                    .map(|name| tile_mesh(&mut painter, moving_tile(name, size, uv, style), modern, &mut source, &mut stores));
                assert_eq!(moving.indices, still.indices);
                assert_eq!(moving.vertices.len(), 4);
                for (moved, plain) in moving.vertices.iter().zip(&still.vertices) {
                    assert_eq!((moved.pos, moved.color), (plain.pos, plain.color));
                    assert_eq!(moved.uv, egui::pos2(plain.uv.y, plain.uv.x + 0.5 * plain.uv.y));
                }
                assert_eq!(moving.texture_id == moving_id, still.texture_id == still_id);
                sampled.push(moving.texture_id);
            }
            assert_eq!(sampled[0] == moving_id, !sharp_hud && style == ERenderStyle::Normal);
            assert_eq!(sampled[2] == sampled[3], !sharp_hud, "only a whole scale uses the sharp copy");
        }
    }
    assert_eq!(painter.uvs.keys().collect::<Vec<_>>(), [&moving_id]);
}

#[test]
fn texture_movement_leaves_with_its_map_and_never_moves_a_movie() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<bevy_egui::EguiUserTextures>();
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).unwrap();
    let mut images = Assets::<Image>::default();
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut clock(1.0) };
    let mut painter = CanvasPainter::default();
    let mut source = Moving { uv: vec![UvModifier::Panner { direction: [1.0, 0.0], rate: 0.25 }], reads: 0 };
    let left = |painter: &mut CanvasPainter, source: &mut Moving, stores: &mut CanvasStores, name| {
        let item = moving_tile(name, [64.0, 32.0], [0.0, 0.0, 64.0, 32.0], ERenderStyle::Masked);
        tile_mesh(painter, item, ModernView::default(), source, stores).vertices[0].uv.x
    };
    for name in ["Map.Moving", "Shared.Moving", "Map.Moving"] {
        assert_eq!(left(&mut painter, &mut source, &mut stores, name), 0.25);
    }
    assert_eq!(left(&mut painter, &mut source, &mut stores, "Shared.Still"), 0.0);
    assert_eq!((source.reads, painter.uvs.len()), (3, 2));

    let clip = stores.images.add(Image::default());
    painter.set_image("Shared.Moving".into(), &clip, [64.0, 32.0], stores.contexts);
    assert_eq!(left(&mut painter, &mut source, &mut stores, "Shared.Moving"), 0.0);

    painter.forget_map("Map");
    let shared = painter.texture("Shared.Moving", &mut source, &mut stores).unwrap().0;
    assert_eq!(painter.uvs.keys().collect::<Vec<_>>(), [&shared]);
    source.uv.clear();
    assert_eq!(left(&mut painter, &mut source, &mut stores, "Map.Moving"), 0.0);
    assert_eq!(left(&mut painter, &mut source, &mut stores, "Shared.Moving"), 0.25);
    assert_eq!((source.reads, painter.uvs.len()), (4, 1));
}

struct Film {
    base: Option<Picture>,
    masked: Option<Picture>,
    additive: Option<Picture>,
}

impl CanvasSource for Film {
    fn texture(&mut self, _: &str, images: &mut Assets<Image>) -> Option<Option<CanvasImage>> {
        let (image, animation) = self.base.take().expect("only one read").into_parts();
        Some(Some(CanvasImage { image: images.add(image), animation, texels: egui::vec2(2.0, 2.0), pass: None, uv: vec![] }))
    }

    fn styled_texture(&mut self, _: &str, style: TileStyle) -> Option<Option<Picture>> {
        let source = match style {
            TileStyle::Masked => &mut self.masked,
            TileStyle::Translucent => &mut self.additive,
        };
        Some(Some(source.take().expect("only one read per style")))
    }

    fn font(&mut self, _: &str, _: &mut Assets<Image>) -> Option<Option<CanvasFont>> {
        Some(None)
    }
}

fn flashing_tile() -> Film {
    use p2_bevy_assets::library::Library;
    use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

    let mut p = PackageBuilder::new("Flash");
    let texture = p.class("Texture", None);
    p.property(texture, "Format", PropertyType::Byte, 0);
    p.property(texture, "AnimNext", PropertyType::Object, 0);
    p.property(texture, "MaxFrameRate", PropertyType::Float, 0);
    let [first, second] = [("First", 255), ("Second", 64)].map(|(name, alpha)| {
        let image = p.texture(texture, name, vec![([2, 2], [120, 60, 32, alpha].repeat(4))]);
        p.default_value(image, "Format", DefaultValue::Byte(5));
        image
    });
    p.default_value(first, "AnimNext", DefaultValue::Object(second));
    p.default_value(second, "AnimNext", DefaultValue::Object(first));
    p.default_value(first, "MaxFrameRate", DefaultValue::Float(10.0));
    let system = p.write_to_temp("render-tile-flipbook/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, id) = library.open(system.parent().unwrap(), "System/Flash.u").unwrap();
    let mut read = |style| Some(game.ui_picture(id, first, style).unwrap().0);
    Film { base: read(None), masked: read(Some(TileStyle::Masked)), additive: read(Some(TileStyle::Translucent)) }
}

fn tick_canvas(stores: &mut CanvasStores, millis: Option<u64>) {
    use bevy::time::Time;
    let mut world = bevy::ecs::world::World::new();
    world.insert_resource(std::mem::take(stores.images));
    world.insert_resource(std::mem::take(stores.animated));
    world.init_resource::<crate::world::frame_facts::FrameFacts>();
    let mut time = Time::<()>::default();
    world.resource_mut::<crate::world::frame_facts::FrameFacts>().paused = millis.is_none();
    time.advance_by(std::time::Duration::from_millis(millis.unwrap_or(100)));
    world.insert_resource(time);
    world.run_system_once(crate::effects::animated_images::animate_images).unwrap();
    *stores.images = world.remove_resource().unwrap();
    *stores.animated = world.remove_resource().unwrap();
}

#[test]
fn sharp_and_late_styled_tiles_keep_the_same_frame_and_fraction_of_a_tick() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<bevy_egui::EguiUserTextures>();
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).unwrap();
    let mut images = Assets::<Image>::default();
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
    let mut painter = CanvasPainter::default();
    let mut source = flashing_tile();
    let [smooth, crisp] = [false, true].map(|sharp_hud| ModernView { sharp_hud, ..Default::default() });
    let draw = |painter: &mut CanvasPainter, source: &mut Film, stores: &mut CanvasStores, style, mode| {
        let item = moving_tile("Map.Flash", [4.0; 2], [0.0, 0.0, 2.0, 2.0], style);
        tile_mesh(painter, item, mode, source, stores).texture_id
    };
    let sharp = draw(&mut painter, &mut source, &mut stores, ERenderStyle::Normal, crisp);
    let ordinary = draw(&mut painter, &mut source, &mut stores, ERenderStyle::Normal, smooth);
    assert_ne!(ordinary, sharp);
    let masked = draw(&mut painter, &mut source, &mut stores, ERenderStyle::Masked, smooth);
    assert_ne!(ordinary, masked);
    tick_canvas(&mut stores, Some(101));
    tick_canvas(&mut stores, Some(60));
    let added = draw(&mut painter, &mut source, &mut stores, ERenderStyle::Translucent, smooth);
    let check = |stores: &CanvasStores, expected: [[u8; 4]; 4]| {
        for (id, pixel) in [ordinary, sharp, masked, added].into_iter().zip(expected) {
            let (_, image) = stores.images.iter().find(|(image, _)| stores.contexts.image_id(*image) == Some(id)).unwrap();
            assert_eq!(image.data.as_ref().unwrap(), &pixel.repeat(5), "all mips for {id:?}");
        }
    };
    check(&stores, [[8, 15, 30, 64], [8, 15, 30, 64], [0; 4], [32, 60, 120, 0]]);
    tick_canvas(&mut stores, Some(41));
    check(&stores, [[32, 60, 120, 255], [32, 60, 120, 255], [32, 60, 120, 255], [32, 60, 120, 0]]);
    tick_canvas(&mut stores, Some(10_250));
    tick_canvas(&mut stores, None);
    check(&stores, [[8, 15, 30, 64], [8, 15, 30, 64], [0; 4], [32, 60, 120, 0]]);
    painter.forget_map("Map");
    assert!(painter.images.is_empty());
}

#[test]
fn a_singular_projection_still_gives_finite_coordinates() {
    let rows = |divisor| [[1.0, 0.0, 0.0, divisor], [0.0, 1.0, 0.0, 0.0]];
    assert_eq!(moved_uv(rows(-1.0), egui::pos2(0.5, 0.5)), egui::pos2(1.0, 1.0));
    assert_eq!(moved_uv(rows(-1.0), egui::pos2(1.0, 0.5)), egui::pos2(1.0, 0.5));
    assert_eq!(moved_uv(rows(f32::NAN), egui::pos2(0.25, 0.5)), egui::pos2(0.25, 0.5));
    assert_eq!(moved_uv([[f32::INFINITY; 4]; 2], egui::pos2(0.25, 0.5)), egui::pos2(0.25, 0.5));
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
        Some(Some(CanvasFont { font, pages: vec![Some(CanvasImage { image: images.add(Image::default()), texels: egui::vec2(64.0, 64.0), pass: None, uv: Vec::new(), animation: None })] }))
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
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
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
    let title = Title { material: "t".to_owned(), colour: [255; 4], size: 0.5, at: [0.5; 2], cinematics_ratio: None, style: Some(ERenderStyle::Alpha), alpha: 1.0 };
    let overlay = ScreenEffects { effects: vec![CameraEffect::Title(title)], flash: Some(Flash { colour: [1.0; 3], alpha: 0.75 }) };
    let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(640.0, 480.0));
    let ctx = egui::Context::default();
    let mut view = MainView::default();
    let mut painted = |source: &mut Reads| {
        view.canvas_below.clear();
        ctx.begin_pass(egui::RawInput::default());
        let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
        painter.paint_screen_effects(&ctx, rect, &overlay, &mut view, source, &mut stores);
        assert!(ctx.end_pass().shapes.is_empty());
        view.canvas_layers[0].end_pass().shapes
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
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).expect("the egui stores");
    let (hud, rect) = (egui::Context::default(), egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(640.0, 480.0)));
    let mut view = MainView::default();
    let mut images = Assets::<Image>::default();
    hud.begin_pass(egui::RawInput::default());
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
    let overlay = ScreenEffects { effects: Vec::new(), flash: Some(Flash { colour: [0.0; 3], alpha: 0.5 }) };
    CanvasPainter::default().paint_screen_effects(&hud, rect, &overlay, &mut view, &mut Reads { asked: 0, ready: true }, &mut stores);
    assert_eq!(view.canvas_below, [0]);
    assert!(hud.end_pass().shapes.is_empty());
    assert_eq!(view.canvas_layers[0].end_pass().shapes.len(), 1);
}

fn effect_mesh(painter: &mut CanvasPainter, effect: CameraEffect, source: &mut impl CanvasSource, stores: &mut CanvasStores) -> egui::Mesh {
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
    let (ctx, mut view) = (egui::Context::default(), MainView::default());
    ctx.begin_pass(egui::RawInput { screen_rect: Some(rect), ..Default::default() });
    painter.paint_screen_effects(&ctx, rect, &ScreenEffects { effects: vec![effect], flash: None }, &mut view, source, stores);
    assert!(ctx.end_pass().shapes.is_empty());
    let shapes = view.canvas_layers[0].end_pass().shapes;
    let [egui::epaint::ClippedShape { shape: egui::Shape::Mesh(mesh), .. }] = &shapes[..] else { panic!("expected one mesh") };
    egui::Mesh::clone(mesh)
}

fn faded_overlay(material: &str) -> CameraEffect {
    CameraEffect::Overlay(Overlay { material: material.into(), colour: [120, 110, 50, 160], alpha: 0.5 })
}

fn faded_title(material: &str, style: Option<ERenderStyle>) -> CameraEffect {
    CameraEffect::Title(Title { material: material.into(), colour: [120, 110, 50, 160], size: 0.5, at: [0.5; 2], cinematics_ratio: None, style, alpha: 0.5 })
}

#[test]
fn title_placement_uses_whole_viewport_pixels_before_and_after_cinematic_scaling() {
    let CameraEffect::Title(mut title) = faded_title("Map.Logo", None) else { unreachable!() };
    let origin = egui::pos2(11.0, 23.0);
    for (pixels, factor, at, ratio, [left, top, width, height]) in [
        ([3440.0, 1440.0], 0.95, [0.5; 2], None, [903.0, 516.0, 1634.0, 408.0]),
        ([1920.0, 1080.0], 0.001, [0.5; 2], None, [960.0, 540.0, 1.0, 0.0]),
        ([2003.0, 800.0], 0.5, [0.35, 0.3], None, [451.0, 178.0, 500.0, 125.0]),
        ([3440.0, 1440.0], 0.4, [0.7, 0.21], Some(2.35), [1922.0, 181.0, 973.0, 243.0]),
        ([1920.0, 1080.0], 0.8, [0.5; 2], Some(1.66), [193.0, 349.0, 1535.0, 383.0]),
    ] {
        title.size = factor;
        title.at = at;
        title.cinematics_ratio = ratio;
        for per_point in [1.0, 2.0] {
            let rect = egui::Rect::from_min_size(origin, egui::Vec2::from(pixels) / per_point);
            let area = title_rect(rect, per_point, &title, egui::vec2(1024.0, 256.0));
            assert_eq!(area.min, origin + egui::vec2(left, top) / per_point);
            assert_eq!(area.size(), egui::vec2(width, height) / per_point);
        }
    }
}

#[test]
fn a_moving_overlay_or_title_moves_its_texture_and_keeps_its_place() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<bevy_egui::EguiUserTextures>();
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).unwrap();
    let mut images = Assets::<Image>::default();
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut clock(1.0) };
    let pan = UvModifier::Panner { direction: [1.0, 0.0], rate: 0.25 };
    let scale = UvModifier::Scaler { scale: [0.5, 1.0], offset: [0.0; 2] };
    let mut source = Moving { uv: vec![pan, scale], reads: 0 };
    let mut painter = CanvasPainter::default();
    let moving_id = painter.texture("Map.Moving", &mut source, &mut stores).unwrap().0;
    let effects = |name| [faded_overlay(name), faded_title(name, Some(ERenderStyle::Alpha)), faded_title(name, Some(ERenderStyle::Masked))];
    let screen = [egui::pos2(0.0, 0.0), egui::pos2(640.0, 480.0)];
    let centred = [egui::pos2(160.0, 160.0), egui::pos2(480.0, 320.0)];
    for ((still, moving), (corners, original)) in effects("Map.Still").into_iter().zip(effects("Map.Moving")).zip([(screen, true), (centred, true), (centred, false)]) {
        let [still, moving] = [still, moving].map(|effect| effect_mesh(&mut painter, effect, &mut source, &mut stores));
        assert_eq!([moving.vertices[0].pos, moving.vertices[3].pos], corners);
        assert_eq!(moving.texture_id == moving_id, original);
        assert_eq!(moving.indices, still.indices);
        assert_eq!(moving.vertices.len(), 4);
        for (moved, plain) in moving.vertices.iter().zip(&still.vertices) {
            assert_eq!((moved.pos, moved.color), (plain.pos, plain.color));
            assert!((moved.uv - egui::pos2(2.0 * plain.uv.x + 0.5, plain.uv.y)).length() < 1e-5, "{:?} from {:?}", moved.uv, plain.uv);
        }
    }
}

#[test]
fn a_title_style_wraps_a_texture_and_a_material_keeps_its_own_pass() {
    let mut world = bevy::ecs::world::World::new();
    world.init_resource::<bevy_egui::EguiUserTextures>();
    let mut state = bevy::ecs::system::SystemState::<EguiContexts>::new(&mut world);
    let mut contexts = state.get_mut(&mut world).unwrap();
    let mut images = Assets::<Image>::default();
    let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
    let mut painter = CanvasPainter::default();
    let mut source = TileReads::default();
    let over = egui::Color32::from_rgba_unmultiplied(120, 110, 50, 80);
    let straight = egui::Color32::from_rgba_premultiplied(120, 110, 50, 80);
    let glow = egui::Color32::from_rgba_premultiplied(120, 110, 50, 0);
    let styles = [None, Some(ERenderStyle::Alpha), Some(ERenderStyle::Masked), Some(ERenderStyle::Translucent)];
    for (name, expected) in [("Map.Glass", over), ("Map.Halo", straight), ("Map.Flare", glow)] {
        let id = painter.texture(name, &mut source, &mut stores).unwrap().0;
        for effect in styles.map(|style| faded_title(name, style)).into_iter().chain([faded_overlay(name)]) {
            let mesh = effect_mesh(&mut painter, effect, &mut source, &mut stores);
            assert_eq!(mesh.texture_id, id);
            assert!(mesh.vertices.iter().all(|vertex| vertex.color == expected), "{name}");
        }
    }
    assert!(source.styles.is_empty());

    let [plain, alpha, masked, additive] = styles.map(|style| effect_mesh(&mut painter, faded_title("Map.Icon", style), &mut source, &mut stores));
    assert_eq!(source.styles, [TileStyle::Masked, TileStyle::Translucent]);
    assert_eq!(plain.texture_id, painter.texture("Map.Icon", &mut source, &mut stores).unwrap().0);
    assert_eq!(alpha.texture_id, plain.texture_id);
    assert_ne!(masked.texture_id, plain.texture_id);
    assert_ne!(additive.texture_id, plain.texture_id);
    assert_ne!(additive.texture_id, masked.texture_id);
    assert_eq!([plain, alpha, masked, additive].map(|mesh| mesh.vertices[0].color), [over, over, over, glow]);
}

#[test]
fn interleaved_images_reach_their_cameras_on_growth_and_reuse() {
    use bevy::app::PostUpdate;
    use bevy::camera::{Camera, Camera3d, Camera3dDepthLoadOp, RenderTargetInfo};
    use bevy::ecs::prelude::{Entity, IntoScheduleConfigs, Res, ResMut};
    use bevy::math::UVec2;
    use bevy_egui::{EguiOutput, EguiPostUpdateSet, EguiRenderOutput, EguiUserTextures};
    use crate::hud::overlay_route::HudSlotPlan;
    use crate::world::frame_facts::HudView;
    use crate::world::view::{CanvasLayer, OverlayCamera, hud_camera, tests::view_app};

    #[derive(Resource)]
    struct Frame(Vec<CanvasItem>);

    fn paint(
        frame: Res<Frame>, mut painter: ResMut<CanvasPainter>, mut view: ResMut<MainView>, mut hud: ResMut<HudView>,
        mut contexts: EguiContexts, mut images: ResMut<Assets<Image>>,
    ) {
        hud.overlays = p2_handoff::slot_plans(&frame.0);
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(640.0, 480.0));
        let mut input = egui::RawInput { screen_rect: Some(rect), ..Default::default() };
        input.viewports.get_mut(&input.viewport_id).unwrap().native_pixels_per_point = Some(2.0);
        ctx.begin_pass(input);
        let mut stores = CanvasStores { contexts: &mut contexts, images: &mut images, animated: &mut AnimatedImages::default() };
        painter.paint_canvas(&ctx, rect, &frame.0, &mut view, &mut Reads { asked: 0, ready: true }, &mut stores);
        assert_eq!(ctx.end_pass().shapes.len(), 1, "only the final image belongs on the HUD");
    }

    let mut app = view_app();
    app.init_resource::<EguiUserTextures>().add_systems(PostUpdate, paint.in_set(EguiPostUpdateSet::EndPass));
    let size = UVec2::new(1280, 960);
    app.world_mut().resource_mut::<MainView>().viewport = Some((UVec2::ZERO, size));
    let hud = app.world_mut().spawn(hud_camera()).id();
    app.world_mut().get_mut::<Camera>(hud).unwrap().computed.target_info = Some(RenderTargetInfo { physical_size: size, scale_factor: 2.0 });
    let tile = CanvasItem::Tile {
        material: "Map".into(), position: [1.0; 2], size: [32.0; 2], uv: [0.0, 0.0, 32.0, 32.0], color: [255; 4], style: 1,
    };
    let actor = CanvasItem::Actor {
        actor: p2_handoff::ObjectId::from_index(1), wireframe: false, clear_z: false, fov: 80.0, view: None,
        location: Default::default(), rotation: Default::default(), scale: [1.0; 3].into(),
    };
    let mut pool = Vec::new();
    for count in [1_usize, 8, 2, 0, 8] {
        let mut items: Vec<_> = (0..count).flat_map(|_| [tile.clone(), actor.clone()]).collect();
        items.push(tile.clone());
        app.insert_resource(Frame(items));
        app.update();
        let world = app.world_mut();
        let mut ordered = Vec::new();
        let mut allocated = Vec::new();
        for (entity, camera, layer, output, render) in world.query::<(Entity, &Camera, &CanvasLayer, &EguiOutput, &EguiRenderOutput)>().iter(world) {
            allocated.push(entity);
            if camera.is_active {
                assert!(matches!(world.get::<Camera3d>(entity).unwrap().depth_load_op, Camera3dDepthLoadOp::Load));
                assert_eq!(output.pixels_per_point, 2.0);
                assert_eq!(render.paint_jobs.len(), 1);
                ordered.push((camera.order, 2 * layer.0));
            }
        }
        for (entity, camera, role) in world.query::<(Entity, &Camera, &OverlayCamera)>().iter(world) {
            if camera.is_active && count != 0 {
                assert!(matches!(world.get::<Camera3d>(entity).unwrap().depth_load_op, Camera3dDepthLoadOp::Load));
            }
            if let OverlayCamera::Slot(slot) = *role {
                allocated.push(entity);
                if camera.is_active {
                    ordered.push((camera.order, 2 * slot + 1));
                }
            }
        }
        ordered.sort_unstable();
        assert_eq!(ordered.iter().map(|&(_, i)| i).collect::<Vec<_>>(), (0..(2 * count).saturating_sub(1)).collect::<Vec<_>>());
        assert!(ordered.windows(2).all(|pair| pair[0].0 < pair[1].0));
        assert!(ordered.last().is_none_or(|&(order, _)| order < world.get::<Camera>(hud).unwrap().order - 1));
        let carried = &world.resource::<HudSlotPlan>().carried;
        assert_eq!(carried.iter().map(|slot| slot.slot).collect::<Vec<_>>(), count.checked_sub(1).into_iter().collect::<Vec<_>>());
        allocated.sort_unstable();
        if pool.len() < allocated.len() {
            pool = allocated.clone();
        }
        assert_eq!(allocated, pool);
    }
}
