use bevy::ecs::world::{CommandQueue, World};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::asset::RenderAssetUsages;
use p2_assets::RenderState;
use p2_bevy_assets::library::Library;

use super::*;

#[test]
fn a_switch_rewrites_its_image_and_queues_the_restyle() {
    let mut package = PackageBuilder::new("Switches");
    package.class("Switch", None);
    package.class("Wall", None);
    let system = package.write_to_temp("render-switch/System").unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, _) = library.open(system.parent().unwrap(), "System/Switches.u").unwrap();
    let wall = game.export_by_path("Switches.Wall").unwrap();
    let mut images = Assets::<Image>::default();
    let drawn = images.add(Image::default());
    let mut switches = MaterialSwitches::default();
    switches.extend([(game.export_by_path("Switches.Switch").unwrap(), SwitchImage { image: drawn.id(), whole: true, shown: RenderState::default() })]);
    let size = Extent3d { width: 2, height: 2, depth_or_array_layers: 1 };
    let picture = Image::new_fill(size, TextureDimension::D2, &[255, 0, 0, 255], TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::default());
    let now = MaterialImages::default();
    switches.targets.insert(Choice::Material(wall), (SwitchReads::default(), Some(SwitchTarget { base: None, image: picture, now, animation: None, layer_animations: Vec::new() })));
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    switch_materials(game, &mut switches, &mut images, &mut commands, vec![("Switches.Switch".into(), Some("Switches.Wall".into()))]);
    assert_eq!(images.get(&drawn).map(Image::size), Some(bevy::math::UVec2::splat(2)));
    assert!(!queue.is_empty());
}

use bevy::ecs::system::RunSystemOnce;
use bevy::time::Time;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};
use bevy::pbr::StandardMaterial;
use crate::effects::animated_images::{MovieFrame, animate_images};
use crate::world::blended::{BlendedMaterial, OpaqueDecals};
use crate::world::frame_facts::FrameFacts;
use super::super::{MaterialCache, PendingAssets, switched_images};

const SWITCHES: [&str; 13] = ["Wall", "Door", "Gate", "Ring", "Outer", "Empty", "Spare", "Loop", "BareParent", "Relay", "Full", "Proxy", "Veiled"];
const VEILED: usize = SWITCHES.len() - 1;

#[derive(Clone, Copy)]
enum Setup {
    Plain,
    PannersFirst,
    PannersLast,
    Wet,
    Puddles,
    Screen,
    Movie,
    Monitor,
    Framed,
}

struct Wall {
    game: Game,
    world: World,
    switches: MaterialSwitches,
    images: [Handle<Image>; SWITCHES.len()],
    materials: [Handle<BlendedMaterial>; SWITCHES.len()],
    still: Handle<Image>,
    panned: Vec<Handle<Image>>,
}

impl Wall {
    fn new(tag: &str) -> Self {
        Self::with_setup(tag, Setup::Plain)
    }

    fn with_setup(tag: &str, setup: Setup) -> Self {
        let mut package = PackageBuilder::new("Engine");
        let material = package.class("Material", None);
        for property in ["DefaultMaterial", "FallbackMaterial"] {
            package.property(material, property, PropertyType::Object, 0);
        }
        let texture = package.class("Texture", Some(material));
        package.property(texture, "Format", PropertyType::Byte, 0);
        package.property(texture, "AnimNext", PropertyType::Object, 0);
        let switch = package.class("MaterialSwitch", Some(material));
        package.property(switch, "Material", PropertyType::Object, 0);
        let [a, b, still, fallback] = [("Head", 10), ("Tail", 20), ("Still", 30), ("Fallback", 40)].map(|(name, byte)| {
            let frame = package.texture(texture, name, vec![([2, 2], vec![byte; 16]), ([1, 1], vec![byte; 4])]);
            package.default_value(frame, "Format", DefaultValue::Byte(5));
            frame
        });
        package.default_value(material, "DefaultMaterial", DefaultValue::Object(fallback));
        package.default_value(a, "AnimNext", DefaultValue::Object(b));
        package.default_value(b, "AnimNext", DefaultValue::Object(a));
        let shader = package.class("Shader", Some(material));
        for property in ["Diffuse", "Detail", "Specular", "Opacity"] {
            package.property(shader, property, PropertyType::Object, 0);
        }
        for (name, diffuse) in [("Layered", still), ("MovingLayered", a)] {
            let layered = package.object(shader, name);
            for (property, texture) in [("Diffuse", diffuse), ("Detail", a), ("Specular", b)] {
                package.default_value(layered, property, DefaultValue::Object(texture));
            }
        }
        if matches!(setup, Setup::Puddles) {
            puddles(&mut package, texture, shader, still, fallback);
        }
        if matches!(setup, Setup::Movie) {
            projector(&mut package, texture, shader);
        }
        if matches!(setup, Setup::Monitor) {
            monitor(&mut package, texture, shader);
        }
        let masked = package.object(shader, "Masked");
        for (property, texture) in [("Diffuse", still), ("Opacity", fallback)] {
            package.default_value(masked, property, DefaultValue::Object(texture));
        }
        let drawn = SWITCHES.map(|name| package.object(switch, name));
        let [wall, door, gate, ring, outer, empty, spare, closed, bare_parent, relay, full, proxy, veiled] = drawn;
        let panner = package.class("TexPanner", Some(material));
        package.property(panner, "Material", PropertyType::Object, 0);
        package.property(panner, "PanRate", PropertyType::Float, 0);
        let wrappers = [("PannedWall", wall), ("PannedVeiled", veiled)].map(|(name, switch)| {
            let panned = package.object(panner, name);
            package.default_value(panned, "Material", DefaultValue::Object(switch));
            package.default_value(panned, "PanRate", DefaultValue::Float(0.5));
            panned
        });
        if matches!(setup, Setup::Screen) {
            screen(&mut package, [panner, switch], [a, still]);
        }
        if matches!(setup, Setup::Framed) {
            framed(&mut package, [texture, shader, panner], [wall, still, fallback, a]);
            let film = package.object(shader, "Film");
            package.default_value(film, "Diffuse", DefaultValue::Object(a));
            package.default_value(film, "Detail", DefaultValue::Object(wall));
        }
        let [bare_door, bare_ring, middle, inner, knot] = ["BareDoor", "BareRing", "Middle", "Inner", "Knot"].map(|name| package.object(switch, name));
        let saved = if matches!(setup, Setup::Wet) { ripples(&mut package, texture).0 } else { a };
        for (switch, material) in [(wall, saved), (door, a), (gate, a), (ring, a), (outer, middle), (middle, inner), (inner, still), (bare_parent, bare_door), (closed, knot), (knot, closed), (full, still), (veiled, masked)] {
            package.default_value(switch, "Material", DefaultValue::Object(material));
        }
        for (switch, fallback) in [(door, still), (bare_door, still), (gate, b), (ring, bare_ring), (bare_ring, ring), (bare_parent, b), (inner, a), (empty, still), (spare, still), (relay, full), (full, relay), (proxy, door)] {
            package.default_value(switch, "FallbackMaterial", DefaultValue::Object(fallback));
        }

        let system = package.write_to_temp(tag).unwrap();
        std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
        let mut library = Library::new(None);
        let (game, id) = library.open(system.parent().unwrap(), "System/Engine.u").unwrap();
        assert_eq!(game.export_by_path("Engine.Still"), Some((id, still as usize - 1)));
        let cache = MaterialCache::default();
        let (mut meshes, mut images, mut poses, mut animated) = (Assets::default(), Assets::default(), Assets::default(), AnimatedImages::default());
        let mut pending = PendingAssets::new(&meshes, &images, &poses);
        let mut load = |material| cache.images(game, &mut pending, id, material).unwrap().image;
        let (shown, panned) = match setup {
            Setup::Plain | Setup::Wet | Setup::Puddles | Setup::Screen | Setup::Movie | Setup::Monitor | Setup::Framed => (drawn.map(&mut load), Vec::new()),
            Setup::PannersFirst => {
                let panned = wrappers.map(&mut load).to_vec();
                (drawn.map(&mut load), panned)
            }
            Setup::PannersLast => (drawn.map(&mut load), wrappers.map(&mut load).to_vec()),
        };
        let still = load(still);
        pending.insert(&mut meshes, &mut images, &mut poses, &mut animated);
        let mut switches = MaterialSwitches::default();
        switches.extend(switched_images(game, &cache));
        let mut world = World::new();
        world.insert_resource(images);
        world.insert_resource(animated);
        world.init_resource::<FrameFacts>();
        world.init_resource::<Time>();
        let mut blended = Assets::<BlendedMaterial>::default();
        let materials = shown.each_ref().map(|image| {
            let base = StandardMaterial { base_color_texture: Some(image.clone()), ..Default::default() };
            blended.add(BlendedMaterial { base, extension: OpaqueDecals::new(&Default::default()) })
        });
        world.insert_resource(blended);
        Self { game: game.clone(), world, switches, images: shown, materials, still, panned }
    }

    fn layers(&self, switch: usize) -> [Handle<Image>; 2] {
        let material = self.world.resource::<Assets<BlendedMaterial>>().get(&self.materials[switch]).unwrap();
        [&material.extension.detail, &material.extension.flat_specular].map(|layer| layer.clone().unwrap())
    }

    fn show_layers(&self, switch: usize, bytes: [u8; 2]) {
        let images = self.world.resource::<Assets<Image>>();
        assert_eq!(self.layers(switch).map(|layer| images.get(&layer).unwrap().data.as_ref().unwrap()[0]), bytes, "{}", SWITCHES[switch]);
    }

    fn set(&mut self, choices: &[Option<&str>]) -> bool {
        self.set_each(&choices.iter().map(|&choice| ("Wall", choice)).collect::<Vec<_>>())
    }

    fn set_each(&mut self, choices: &[(&str, Option<&str>)]) -> bool {
        let mut queue = CommandQueue::default();
        let changes = choices.iter().map(|(switch, name)| (format!("Engine.{switch}"), name.map(|name| format!("Engine.{name}")))).collect();
        let mut images = self.world.remove_resource::<Assets<Image>>().unwrap();
        switch_materials(&mut self.game, &mut self.switches, &mut images, &mut Commands::new(&mut queue, &self.world), changes);
        self.world.insert_resource(images);
        let changed = !queue.is_empty();
        queue.apply(&mut self.world);
        changed
    }

    fn present(&mut self, path: &str, texel: [u8; 4], changed: bool) {
        let mut queue = CommandQueue::default();
        let mut images = self.world.remove_resource::<Assets<Image>>().unwrap();
        let mut animated = self.world.remove_resource::<AnimatedImages>().unwrap();
        let frame = MovieFrame { path, rgba: &texel.repeat(4), size: [2, 2], changed };
        animated.present_movie(&mut images, &mut Commands::new(&mut queue, &self.world), frame);
        self.world.insert_resource(images);
        self.world.insert_resource(animated);
        queue.apply(&mut self.world);
    }

    fn step(&mut self) {
        self.world.resource_mut::<Time>().advance_by(std::time::Duration::from_secs_f32(0.04));
        self.world.run_system_once(animate_images).unwrap();
    }

    fn shows(&self, byte: u8) {
        self.show(&[byte]);
    }

    fn show(&self, bytes: &[u8]) {
        for ((switch, image), &byte) in SWITCHES.iter().zip(&self.images).zip(bytes) {
            let image = self.world.resource::<Assets<Image>>().get(image).unwrap();
            assert_eq!(image.texture_descriptor.mip_level_count, 2);
            let data = image.data.as_ref().unwrap();
            assert_eq!((data.len(), data[0], data[16]), (20, byte, byte), "{switch}");
        }
    }

    fn drawn<const N: usize>(&self, switches: [&str; N]) -> [u8; N] {
        let images = self.world.resource::<Assets<Image>>();
        switches.map(|name| {
            let at = SWITCHES.iter().position(|&switch| switch == name).unwrap();
            images.get(&self.images[at]).unwrap().data.as_ref().unwrap()[0]
        })
    }
}

#[test]
fn a_first_model_loaded_after_a_switch_update_receives_the_latest_picture() {
    let mut wall = Wall::new("switch-before-first-image/System");
    let registered = std::mem::take(&mut wall.switches);
    assert!(!wall.set(&[Some("Still"), Some("Fallback")]));
    wall.step();
    wall.shows(20);
    assert!(!wall.switches.needs_refresh());
    wall.switches.extend(registered.images.into_iter().flat_map(|(id, surfaces)| surfaces.into_iter().map(move |surface| (id, surface))));
    assert!(wall.switches.needs_refresh());
    assert!(wall.set(&[]));
    wall.shows(40);
    wall.step();
    wall.shows(40);
    assert!(!wall.set(&[]));
}

#[test]
fn catching_up_a_late_switch_image_leaves_the_first_images_clock_alone() {
    let mut wall = Wall::new("switch-after-first-image/System");
    let switch = wall.game.export_by_path("Engine.Wall").unwrap();
    let mut built = wall.game.clone();
    let cache = MaterialCache::default();
    let (mut meshes, mut poses) = (Assets::default(), Assets::default());
    let mut pending = PendingAssets::new(&meshes, wall.world.resource::<Assets<Image>>(), &poses);
    let late = cache.images(&mut built, &mut pending, switch.0, export_reference(switch.1)).unwrap().image;
    let finished = switched_images(&mut built, &cache);
    assert!(wall.set(&[Some("Tail")]));
    wall.step();
    wall.shows(10);

    let mut images = wall.world.remove_resource::<Assets<Image>>().unwrap();
    pending.insert(&mut meshes, &mut images, &mut poses, &mut wall.world.resource_mut::<AnimatedImages>());
    wall.world.insert_resource(images);
    let late_pixel = |wall: &Wall| wall.world.resource::<Assets<Image>>().get(&late).unwrap().data.as_ref().unwrap()[0];
    assert_eq!(late_pixel(&wall), 10);
    wall.switches.adopt(&wall.game, &built, finished);
    assert!(wall.switches.needs_refresh());
    assert!(wall.set(&[]));
    assert!(!wall.switches.needs_refresh());
    assert_eq!(late_pixel(&wall), 20);
    wall.shows(10);
    assert!(!wall.set(&[]));
    wall.step();
    wall.shows(20);
    assert_eq!(late_pixel(&wall), 10);
    assert!(wall.set(&[Some("Fallback")]));
    assert_eq!(late_pixel(&wall), 40);
    wall.shows(40);
}

#[test]
fn unchanged_first_choice_keeps_the_playing_image_and_does_not_queue_a_restyle() {
    let mut wall = Wall::new("switch-initial/System");
    wall.shows(10);
    wall.step();
    wall.shows(20);
    assert!(!wall.set(&[Some("head")]));
    wall.shows(20);
    assert!(!wall.set(&[Some("Still"), Some("Head")]));
    wall.shows(20);
    assert!(wall.set(&[Some("Tail"), Some("Still"), Some("Missing")]));
    wall.shows(30);
}

#[test]
fn switching_stops_the_old_animation_and_starts_the_new_one_on_the_same_image() {
    let mut wall = Wall::new("switch-frames/System");
    assert!(wall.set(&[Some("Still")]));
    for _ in 0..3 {
        wall.step();
        wall.shows(30);
    }
    assert!(wall.set(&[Some("Head")]));
    wall.shows(10);
    wall.step();
    wall.shows(20);
    assert!(!wall.set(&[Some("Head")]));
    wall.shows(20);
    assert!(wall.set(&[Some("Tail")]));
    wall.step();
    wall.shows(10);
}

fn ripples(package: &mut PackageBuilder, texture: i32) -> (i32, i32) {
    package.property(texture, "Palette", PropertyType::Object, 0);
    let wet = package.class("WetTexture", Some(texture));
    package.property(wet, "SourceTexture", PropertyType::Object, 0);
    package.int_property(wet, "NumDrops", 0);
    let palette = package.class("Palette", None);
    let ramp = package.palette(palette, "Ramp", (0..8).map(|i| [100 + i, 0, 0, 255]).collect());
    let source = package.texture(texture, "Source", vec![([8, 8], (0..64).map(|i| i % 8).collect())]);
    package.default_value(source, "Palette", DefaultValue::Object(ramp));
    let calm = package.texture(texture, "Calm", vec![([8, 8], vec![50; 256])]);
    package.default_value(calm, "Format", DefaultValue::Byte(5));
    let ripples = package.object(wet, "Ripples");
    package.default_value(ripples, "SourceTexture", DefaultValue::Object(source));
    package.default_int(ripples, "NumDrops", 1);
    (ripples, source)
}

fn puddles(p: &mut PackageBuilder, texture: i32, shader: i32, base: i32, mask: i32) {
    use p2_assets::ColorOperation;
    let (wet, source) = ripples(p, texture);
    for (name, image) in [("Liquid", wet), ("Flat", source)] {
        let surface = p.object(shader, name);
        p.default_value(surface, "Diffuse", DefaultValue::Object(base));
        p.default_value(surface, "Specular", DefaultValue::Object(image));
    }
    let [cube, combiner, env] = ["Cubemap", "Combiner", "TexEnvMap"].map(|class| p.class(class, None));
    let faces = p.property(cube, "Faces", PropertyType::Object, 0);
    p.array_dim(faces, 6);
    p.property(shader, "SpecularityMask", PropertyType::Object, 0);
    p.property(env, "Material", PropertyType::Object, 0);
    for field in ["Material1", "Material2", "Mask"] {
        p.property(combiner, field, PropertyType::Object, 0);
    }
    p.property(combiner, "CombineOperation", PropertyType::Byte, 0);
    let sky = p.object(cube, "Sky");
    for face in 0..6 {
        p.default_object_at(sky, "Faces", face, mask);
    }
    let empty = p.object(cube, "EmptySky");
    for (name, face) in [("Shine", sky), ("Broken", empty)] {
        let map = p.object(env, &format!("Reflection{name}"));
        p.default_value(map, "Material", DefaultValue::Object(face));
        let mix = p.object(combiner, name);
        for (field, input) in [("Material1", wet), ("Material2", map), ("Mask", mask)] {
            p.default_value(mix, field, DefaultValue::Object(input));
        }
        p.default_value(mix, "CombineOperation", DefaultValue::Byte(ColorOperation::AlphaBlendWithMask as u8));
        for (surface, gloss) in [("Pool", mask), ("Tiles", base)] {
            let pane = p.object(shader, &format!("{surface}{name}"));
            for (field, input) in [("Diffuse", base), ("Opacity", base), ("Specular", mix), ("SpecularityMask", gloss), ("Detail", mask)] {
                p.default_value(pane, field, DefaultValue::Object(input));
            }
        }
    }
}

#[test]
fn staged_reflections_share_their_images_but_keep_their_own_masks_and_surface_tint() {
    use super::super::materials::{SkinMaterial, TintedSkin};
    use crate::world::scene::linear_tint;
    use crate::world::shader_layers::StageRole;
    use bevy::color::Color;
    use bevy::material::AlphaMode;
    use p2_bevy_assets::library::SpecularMode;

    let mut wall = Wall::with_setup("reflection-cache/System", Setup::Puddles);
    let mut pending = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let mut load = |name| cache.skin_images(&mut wall.game, &mut pending, &SkinMaterial::Path(format!("Engine.{name}"))).unwrap();
    let mut pool = load("PoolShine");
    let tiles = load("TilesShine");
    let flat = load("PoolBroken");
    let water = pool.stages.as_ref().unwrap();
    let tiled = tiles.stages.as_ref().unwrap();
    assert_eq!(water.role, StageRole::Specular);
    assert_eq!(water.textures.len(), 2);
    assert_eq!(water.textures, tiled.textures);
    assert!(water.cube.is_some() && water.cube == tiled.cube);
    assert!(pool.detail.is_some() && pool.detail == tiles.detail);
    assert!(pool.glow.is_some() && tiles.glow.is_none());
    assert_eq!(pool.layers().params.specular.x, f32::from(SpecularMode::GlowAlpha as u8));
    assert_eq!(tiles.layers().params.specular.x, f32::from(SpecularMode::BaseAlpha as u8));
    assert_ne!(pool.layers().key(), tiles.layers().key());
    assert!(flat.stages.is_none() && flat.layers().flat_specular.is_some());
    assert_eq!(flat.layers().params.specular.x, pool.layers().params.specular.x);
    assert_eq!(flat.detail, pool.detail);

    let color = [188, 50, 127, 99];
    TintedSkin { material: String::new(), color, two_sided: false, alpha_blend: false }.apply(&mut pool);
    assert!(pool.state.combiner_color.is_none());
    let base = pool.image.clone();
    let view = SectionView::textured(Handle::default(), Some(pool));
    assert_eq!(view.layers.own.color, Some(color));
    assert_eq!(view.tint, linear_tint(Some(color)));
    let [r, g, b, a] = view.tint;
    let tint = Color::linear_rgba(r, g, b, a);
    let lit = view.layers.lit(StandardMaterial { base_color: tint, base_color_texture: view.texture, alpha_mode: view.alpha_mode, ..Default::default() });
    assert_eq!(lit.base_color_texture.as_ref(), Some(&base));
    assert_eq!(lit.base_color, tint);
    assert_eq!(lit.alpha_mode, AlphaMode::Premultiplied);
}

#[test]
fn a_switch_can_draw_an_environment_as_its_base_and_skip_an_incomplete_cube() {
    use crate::world::shader_layers::StageRole;
    let mut wall = Wall::with_setup("switch-environment/System", Setup::Puddles);
    wall.world.init_resource::<crate::world::view::AnimatedMaterials>();
    let surface = |wall: &Wall| wall.world.resource::<Assets<BlendedMaterial>>().get(&wall.materials[0]).unwrap().clone();
    assert!(wall.set(&[Some("ReflectionShine")]));
    let mirror = surface(&wall);
    assert_eq!(mirror.extension.layers.stage_role(), Some(StageRole::Diffuse));
    assert!(mirror.base.base_color_texture.is_none());
    let cube = mirror.extension.stage_cube.unwrap();
    assert_eq!(wall.world.resource::<Assets<Image>>().get(&cube).unwrap().texture_descriptor.size.depth_or_array_layers, 6);
    assert!(!wall.set(&[Some("ReflectionBroken")]));
    assert_eq!(surface(&wall).extension.stage_cube, Some(cube));
    assert!(wall.set(&[Some("Still")]));
    let still = surface(&wall);
    assert!(still.extension.stage_cube.is_none() && still.extension.layers.stage_role().is_none());
    assert_eq!(still.base.base_color_texture.as_ref(), Some(&wall.images[0]));
    wall.shows(30);
}

#[test]
fn a_flat_wet_reflection_keeps_its_own_clock_and_does_not_change_the_source_image() {
    use super::super::materials::SkinMaterial;
    let mut wall = Wall::with_setup("wet-surface-reflection/System", Setup::Puddles);
    let mut pending = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let [still, wet] = ["Flat", "Liquid"].map(|name| {
        let skin = SkinMaterial::Path(format!("Engine.{name}"));
        cache.skin_images(&mut wall.game, &mut pending, &skin).unwrap().layers().flat_specular.unwrap()
    });
    assert_ne!(still, wet);

    assert!(wall.set_each(&[("Wall", Some("Liquid")), ("Door", Some("Flat"))]));
    let pixels = |wall: &Wall, slot: usize| {
        let surface = wall.world.resource::<Assets<BlendedMaterial>>().get(&wall.materials[slot]).unwrap();
        let image = surface.extension.flat_specular.as_ref().unwrap();
        wall.world.resource::<Assets<Image>>().get(image).unwrap().data.clone().unwrap()
    };
    let start = pixels(&wall, 0);
    assert_eq!(pixels(&wall, 1), start);
    wall.step();
    wall.show(&[30, 30]);
    assert_ne!(pixels(&wall, 0), start);
    assert_eq!(pixels(&wall, 1), start);
}

#[test]
fn a_switched_reflection_shares_the_layer_clock_and_leaves_the_base_in_place() {
    use crate::world::shader_layers::StageRole;
    let mut wall = Wall::with_setup("switch-specular/System", Setup::Puddles);
    let material = |wall: &Wall| wall.world.resource::<Assets<BlendedMaterial>>().get(&wall.materials[0]).unwrap().clone();
    assert!(wall.set(&[Some("PoolShine")]));
    let surface = material(&wall);
    assert_eq!(surface.base.base_color_texture.as_ref(), Some(&wall.images[0]));
    assert_eq!(surface.extension.layers.stage_role(), Some(StageRole::Specular));
    assert!(surface.extension.stage_cube.is_some() && surface.extension.detail.is_some());
    assert!(surface.extension.flat_specular.is_none() && surface.extension.specular.is_none());
    let wet = surface.extension.stage_0.unwrap();
    let pixels = |wall: &Wall| wall.world.resource::<Assets<Image>>().get(&wet).unwrap().data.clone().unwrap();
    let start = pixels(&wall);
    wall.step();
    assert_ne!(pixels(&wall), start);
    wall.shows(30);
    assert!(wall.set_each(&[("Door", Some("PoolShine"))]));
    let door = wall.world.resource::<Assets<BlendedMaterial>>().get(&wall.materials[1]).unwrap();
    assert_eq!(door.extension.stage_0.as_ref(), Some(&wet));
    assert!(wall.set(&[Some("Still")]));
    let still = material(&wall);
    assert_eq!(still.base.base_color_texture.as_ref(), Some(&wall.images[0]));
    assert!(still.extension.layers.stage_role().is_none());
    assert!(still.extension.stage_0.is_none() && still.extension.stage_cube.is_none());
    let while_shared = pixels(&wall);
    wall.step();
    assert_ne!(pixels(&wall), while_shared);
    let continuing = pixels(&wall);
    assert!(wall.set(&[Some("PoolShine")]));
    assert_eq!(material(&wall).extension.stage_0.as_ref(), Some(&wet));
    assert_eq!(pixels(&wall), continuing);
    assert!(wall.set(&[Some("PoolBroken")]));
    let broken = material(&wall);
    assert!(broken.extension.layers.stage_role().is_none());
    assert!(broken.extension.flat_specular.is_some() && broken.extension.stage_cube.is_none());
    assert!(broken.extension.stage_0.is_none());
}

fn screen(p: &mut PackageBuilder, [panner, switch]: [i32; 2], [film, overlay]: [i32; 2]) {
    use p2_assets::{AlphaOperation, ColorOperation};
    let combiner = p.class("Combiner", None);
    for field in ["Material1", "Material2"] {
        p.property(combiner, field, PropertyType::Object, 0);
    }
    for field in ["CombineOperation", "AlphaOperation"] {
        p.property(combiner, field, PropertyType::Byte, 0);
    }
    let sliding = p.object(panner, "Sliding");
    p.default_value(sliding, "Material", DefaultValue::Object(overlay));
    p.default_value(sliding, "PanRate", DefaultValue::Float(0.5));
    let screen = p.object(combiner, "Screen");
    p.default_value(screen, "Material1", DefaultValue::Object(sliding));
    p.default_value(screen, "Material2", DefaultValue::Object(film));
    p.default_value(screen, "CombineOperation", DefaultValue::Byte(ColorOperation::AlphaBlendWithMask as u8));
    p.default_value(screen, "AlphaOperation", DefaultValue::Byte(AlphaOperation::Material1 as u8));
    let saved = p.object(switch, "SavedScreen");
    p.default_value(saved, "Material", DefaultValue::Object(screen));
}

#[test]
fn a_switch_saved_on_a_moving_combiner_loads_its_stages_beside_its_own_base() {
    use crate::world::shader_layers::StageRole;
    let mut wall = Wall::with_setup("switch-saved-stages/System", Setup::Screen);
    let mut pending = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let cache = MaterialCache::default();
    let switch = wall.game.export_by_path("Engine.SavedScreen").unwrap();
    let found = cache.images(&mut wall.game, &mut pending, switch.0, export_reference(switch.1)).unwrap();
    let stages = found.stages.as_ref().unwrap();
    assert_eq!((stages.role, stages.textures.len()), (StageRole::Diffuse, 2));
    assert!(!stages.textures.contains(&found.image));
    let switched = switched_images(&mut wall.game, &cache);
    assert!(switched.iter().any(|(at, drawn)| *at == switch && drawn.whole && drawn.image == found.image.id()));
}

#[test]
fn a_switched_combiner_moves_its_stages_and_gives_the_base_back_to_a_plain_choice() {
    use crate::world::shader_layers::StageRole;
    use crate::world::view::AnimatedMaterials;
    let mut wall = Wall::with_setup("switch-diffuse-stages/System", Setup::Screen);
    wall.world.init_resource::<AnimatedMaterials>();
    let material = |wall: &Wall| wall.world.resource::<Assets<BlendedMaterial>>().get(&wall.materials[0]).unwrap().clone();
    let staged = |wall: &Wall| wall.world.resource::<AnimatedMaterials>().switched[&wall.images[0].id()].now.layers.stages.clone();
    let byte = |wall: &Wall, image: &Handle<Image>| wall.world.resource::<Assets<Image>>().get(image).unwrap().data.as_ref().unwrap()[0];
    for _ in 0..2 {
        assert!(wall.set(&[Some("Screen")]));
        let layered = material(&wall);
        assert_eq!(layered.extension.layers.stage_role(), Some(StageRole::Diffuse));
        assert!(layered.base.base_color_texture.is_none());
        let [overlay, film] = [layered.extension.stage_0, layered.extension.stage_1].map(Option::unwrap);
        let frame = byte(&wall, &film);
        assert!(matches!(frame, 10 | 20));
        assert_eq!(byte(&wall, &overlay), 30);
        wall.step();
        assert_eq!([byte(&wall, &film), byte(&wall, &overlay)], [30 - frame, 30]);
        let stages = staged(&wall).unwrap();
        let slots = stages.images.program.stages.iter().filter_map(|stage| stage.texture.as_ref());
        let slides: Vec<_> = slots.map(|slot| stages.rows(slot, 0.0) != stages.rows(slot, 0.5)).collect();
        assert_eq!(slides, [true, false]);

        assert!(wall.set(&[Some("Fallback")]));
        let plain = material(&wall);
        assert_eq!(plain.base.base_color_texture.as_ref(), Some(&wall.images[0]));
        assert!(plain.extension.layers.stage_role().is_none() && staged(&wall).is_none());
        assert!(plain.extension.stage_0.is_none() && plain.extension.stage_1.is_none());
        for _ in 0..3 {
            wall.shows(40);
            wall.step();
        }
        wall.shows(40);
    }
}

fn projector(p: &mut PackageBuilder, texture: i32, shader: i32) {
    p.property(shader, "SelfIllumination", PropertyType::Object, 0);
    let movie = p.class("MovieTexture", Some(texture));
    p.property(movie, "MovieFilename", PropertyType::Str, 0);
    let group = p.class("Package", None);
    let group = p.object(group, "Reels");
    let clip = p.texture(movie, "Clip", vec![([2, 2], [10, 20, 200, 255].repeat(4))]);
    p.set_outer(clip, group);
    p.default_value(clip, "Format", DefaultValue::Byte(5));
    p.default_value(clip, "MovieFilename", DefaultValue::Str("Clip.roq".to_owned()));
    let screen = p.object(shader, "Projector");
    for layer in ["Diffuse", "SelfIllumination"] {
        p.default_value(screen, layer, DefaultValue::Object(clip));
    }
}

#[test]
fn a_movie_plays_on_each_switch_that_selects_it_and_on_no_other_image() {
    const CLIP: &str = "eNGINE.rEELS.cLIP";
    const POSTER: [u8; 4] = [200, 20, 10, 255];
    const SHOWN: [usize; 2] = [0, 2];
    let [first, second, third] = [[1, 2, 3, 255], [4, 5, 6, 255], [7, 8, 9, 255]];
    let mut wall = Wall::with_setup("switch-movie/System", Setup::Movie);
    let pixels = |wall: &Wall, image: &Handle<Image>| wall.world.resource::<Assets<Image>>().get(image).unwrap().data.clone().unwrap();
    let drawn = |wall: &Wall| SHOWN.map(|switch| pixels(wall, &wall.images[switch]));
    let others = |wall: &Wall| -> Vec<_> {
        let unselected = wall.images.iter().enumerate().filter(|(switch, _)| !SHOWN.contains(switch)).map(|(_, image)| image);
        unselected.chain([&wall.still]).map(|image| pixels(wall, image)).collect()
    };
    let playing = |wall: &Wall| wall.world.resource::<AnimatedImages>().movies().map(|movie| movie.path.clone()).collect::<Vec<_>>();
    let filled = |texel: [u8; 4]| texel.repeat(4);
    let (still, head) = (vec![30; 20], vec![10; 20]);
    let untouched = others(&wall);

    assert!(wall.set(&[Some("Still")]));
    wall.present(CLIP, first, true);
    assert_eq!(drawn(&wall), [still.clone(), head.clone()]);
    assert!(playing(&wall).is_empty());

    assert!(wall.set(&[Some("Projector")]));
    assert_eq!(drawn(&wall), [filled(POSTER), head.clone()]);
    assert_eq!(playing(&wall), ["Engine.Reels.Clip"]);
    wall.present("Engine.Reels.Trailer", second, true);
    assert_eq!(drawn(&wall), [filled(POSTER), head.clone()]);
    wall.present(CLIP, first, true);
    assert_eq!(drawn(&wall), [filled(first), head]);

    assert!(wall.set_each(&[("Gate", Some("Projector"))]));
    assert_eq!(drawn(&wall), [filled(first), filled(POSTER)]);
    assert_eq!(playing(&wall).len(), 2);
    wall.present(CLIP, first, false);
    assert_eq!(drawn(&wall), [filled(first), filled(first)]);

    assert!(wall.set(&[Some("Still")]));
    assert_eq!(playing(&wall).len(), 1);
    wall.present(CLIP, second, true);
    assert_eq!(drawn(&wall), [still, filled(second)]);

    assert!(wall.set(&[Some("Projector")]));
    wall.present(CLIP, second, false);
    assert_eq!(drawn(&wall), [filled(second), filled(second)]);
    assert_eq!(others(&wall), untouched);
    wall.step();
    wall.present(CLIP, third, true);
    assert_eq!(drawn(&wall), [filled(third), filled(third)]);
}

const SCAN: [[u8; 4]; 2] = [[0, 80, 160, 240], [240, 160, 80, 0]];
const GLOSS: [u8; 4] = [15, 75, 135, 195];

fn monitor(p: &mut PackageBuilder, texture: i32, shader: i32) {
    p.property(texture, "MaxFrameRate", PropertyType::Float, 0);
    for field in ["SelfIllumination", "SelfIlluminationMask", "SpecularityMask"] {
        p.property(shader, field, PropertyType::Object, 0);
    }
    let env = p.class("TexEnvMap", None);
    p.property(env, "Material", PropertyType::Object, 0);
    let bitmaps = [("Desktop", [40, 100, 200], [255; 4]), ("Scan0", [9; 3], SCAN[0]), ("Scan1", [9; 3], SCAN[1]), ("Gloss", [7; 3], GLOSS), ("Room", [50, 60, 70], [255; 4])];
    let [desktop, first, second, gloss, room] = bitmaps.map(|(name, [b, g, r], alphas)| {
        let bitmap = p.texture(texture, name, vec![([2, 2], alphas.iter().flat_map(|&a| [b, g, r, a]).collect())]);
        p.default_value(bitmap, "Format", DefaultValue::Byte(5));
        bitmap
    });
    for (frame, next) in [(first, second), (second, first)] {
        p.default_value(frame, "AnimNext", DefaultValue::Object(next));
        p.default_value(frame, "MaxFrameRate", DefaultValue::Float(10.0));
    }
    let reflection = p.object(env, "Reflection");
    p.default_value(reflection, "Material", DefaultValue::Object(room));
    let monitor = p.object(shader, "Monitor");
    for (field, input) in [("Diffuse", desktop), ("SelfIllumination", desktop), ("SelfIlluminationMask", first), ("Specular", reflection), ("SpecularityMask", gloss)] {
        p.default_value(monitor, field, DefaultValue::Object(input));
    }
}

fn check_monitor(wall: &mut Wall, [base, mask, shine]: [&Handle<Image>; 3]) {
    let texels = |wall: &Wall, image: &Handle<Image>| -> Vec<[u8; 4]> {
        let image = wall.world.resource::<Assets<Image>>().get(image).unwrap();
        image.data.as_ref().unwrap().as_chunks::<4>().0.iter().take(4).map(|&[a, g, b, alpha]| match image.texture_descriptor.format {
            TextureFormat::Bgra8UnormSrgb => [b, g, a, alpha],
            TextureFormat::Rgba8UnormSrgb => [a, g, b, alpha],
            other => panic!("unexpected format {other:?}"),
        }).collect()
    };
    let frame = |wall: &Wall| {
        let alphas: Vec<u8> = texels(wall, mask).iter().map(|texel| texel[3]).collect();
        SCAN.iter().position(|scan| alphas == scan).unwrap_or_else(|| panic!("no frame of the mask has the alphas {alphas:?}"))
    };
    let mut shown = frame(wall);
    for paused in [false, true, false] {
        wall.world.resource_mut::<FrameFacts>().paused = paused;
        for step in 1..=3 {
            wall.step();
            if step == 3 && !paused {
                shown = 1 - shown;
            }
            assert_eq!(frame(wall), shown, "step {step}, paused {paused}");
            assert_eq!(texels(wall, base), GLOSS.map(|alpha| [200, 100, 40, alpha]));
            assert_eq!(texels(wall, shine), [[70, 60, 50, 255]; 4]);
        }
    }
}

#[test]
fn a_monitor_moves_its_glow_mask_and_keeps_its_masked_reflection() {
    use p2_bevy_assets::library::SpecularMode;
    let mut wall = Wall::with_setup("monitor-direct/System", Setup::Monitor);
    let (mut meshes, mut poses) = (Assets::default(), Assets::default());
    let mut images = wall.world.remove_resource::<Assets<Image>>().unwrap();
    let mut pending = PendingAssets::new(&meshes, &images, &poses);
    let (package, export) = wall.game.export_by_path("Engine.Monitor").unwrap();
    let found = MaterialCache::default().images(&mut wall.game, &mut pending, package, export_reference(export)).unwrap();
    pending.insert(&mut meshes, &mut images, &mut poses, &mut wall.world.resource_mut::<AnimatedImages>());
    wall.world.insert_resource(images);

    let section = SectionView::textured(Handle::default(), Some(found));
    assert_eq!(section.alpha_mode, bevy::material::AlphaMode::Opaque);
    assert_eq!(section.layers.params.specular.x, f32::from(SpecularMode::BaseAlpha as u8));
    assert_eq!(section.layers.params.detail.z, 4.0);
    let drawn = [&section.texture, &section.glow, &section.layers.flat_specular].map(|image| image.as_ref().unwrap());
    check_monitor(&mut wall, drawn);
}

#[test]
fn a_switch_to_a_monitor_moves_its_glow_mask_and_a_still_choice_drops_the_glow() {
    use p2_bevy_assets::library::SpecularMode;
    let mut wall = Wall::with_setup("monitor-switch/System", Setup::Monitor);
    let material = |wall: &Wall| wall.world.resource::<Assets<BlendedMaterial>>().get(&wall.materials[0]).unwrap().clone();
    assert!(wall.set(&[Some("Still")]));
    let still = material(&wall);
    for _ in 0..2 {
        assert!(wall.set(&[Some("Monitor")]));
        let monitor = material(&wall);
        assert_eq!(monitor.base.base_color_texture.as_ref(), Some(&wall.images[0]));
        assert_eq!(monitor.extension.layers.specular.x, f32::from(SpecularMode::BaseAlpha as u8));
        assert_eq!(monitor.extension.layers.detail.z, 4.0);
        let drawn = [&monitor.base.base_color_texture, &monitor.base.emissive_texture, &monitor.extension.flat_specular].map(|image| image.as_ref().unwrap());
        check_monitor(&mut wall, drawn);

        assert!(wall.set(&[Some("Still")]));
        let plain = material(&wall);
        assert!(plain.base.emissive_texture.is_none() && plain.extension.flat_specular.is_none());
        assert_eq!(plain.base.emissive, still.base.emissive);
        assert_eq!(plain.extension.layers, still.extension.layers);
        for _ in 0..3 {
            wall.step();
            wall.shows(30);
        }
    }
}

fn framed(p: &mut PackageBuilder, [texture, shader, panner]: [i32; 3], [switch, still, fallback, film]: [i32; 4]) {
    const TRANSLUCENT: u8 = 3;
    let color = p.struct_type("Color");
    for channel in ["B", "G", "R", "A"] {
        p.property(color, channel, PropertyType::Byte, 0);
    }
    let [tint, constant, env] = ["ColorModifier", "ConstantColor", "TexEnvMap"].map(|class| p.class(class, None));
    for (class, field, kind) in [
        (tint, "Material", PropertyType::Object), (tint, "Color", PropertyType::Struct(color)), (constant, "Color", PropertyType::Struct(color)),
        (env, "Material", PropertyType::Object), (shader, "SpecularityMask", PropertyType::Object), (shader, "OutputBlending", PropertyType::Byte),
    ] {
        p.property(class, field, kind, 0);
    }
    let paint = p.object(constant, "Paint");
    p.default_value(paint, "Color", DefaultValue::Color([40, 200, 100, 255]));
    let slide = p.object(panner, "Slide");
    p.default_value(slide, "Material", DefaultValue::Object(fallback));
    p.default_value(slide, "PanRate", DefaultValue::Float(0.25));
    let haze = p.object(shader, "Haze");
    p.default_value(haze, "Diffuse", DefaultValue::Object(fallback));
    p.default_value(haze, "OutputBlending", DefaultValue::Byte(TRANSLUCENT));
    for (name, child) in [("Switch", switch), ("Paint", paint), ("Slide", slide), ("Haze", haze), ("Still", still)] {
        let tinted = p.object(tint, &format!("Tinted{name}"));
        p.default_value(tinted, "Material", DefaultValue::Object(child));
        p.default_value(tinted, "Color", DefaultValue::Color([128, 64, 255, 255]));
        let frame = p.object(panner, &format!("Framed{name}"));
        p.default_value(frame, "Material", DefaultValue::Object(tinted));
        p.default_value(frame, "PanRate", DefaultValue::Float(0.5));
    }
    let gloss = p.texture(texture, "Gloss", vec![([2, 2], GLOSS.iter().flat_map(|&alpha| [7, 7, 7, alpha]).collect())]);
    p.default_value(gloss, "Format", DefaultValue::Byte(5));
    let shine = p.object(env, "Shine");
    p.default_value(shine, "Material", DefaultValue::Object(still));
    for (name, base, mask) in [("Glossy", switch, gloss), ("ShiningFilm", film, switch)] {
        let glossy = p.object(shader, name);
        for (field, input) in [("Diffuse", base), ("Specular", shine), ("SpecularityMask", mask)] {
            p.default_value(glossy, field, DefaultValue::Object(input));
        }
    }
    for (name, field) in [("Fine", "Detail"), ("Cut", "Opacity"), ("Reflect", "SpecularityMask"), ("Stencil", "SpecularityMask")] {
        let surface = p.object(shader, name);
        p.default_value(surface, "Diffuse", DefaultValue::Object(still));
        p.default_value(surface, field, DefaultValue::Object(switch));
        if field == "SpecularityMask" {
            p.default_value(surface, "Specular", DefaultValue::Object(shine));
        }
        if name == "Stencil" {
            p.default_value(surface, "OutputBlending", DefaultValue::Byte(1));
        }
    }
    for field in ["SelfIllumination", "SelfIlluminationMask"] {
        p.property(shader, field, PropertyType::Object, 0);
    }
    let lit = p.object(shader, "Backlit");
    for (field, input) in [("Diffuse", still), ("SelfIllumination", still), ("SelfIlluminationMask", switch)] {
        p.default_value(lit, field, DefaultValue::Object(input));
    }
    let combiner = p.class("Combiner", None);
    for field in ["Material1", "Material2"] {
        p.property(combiner, field, PropertyType::Object, 0);
    }
    for field in ["CombineOperation", "AlphaOperation"] {
        p.property(combiner, field, PropertyType::Byte, 0);
    }
    for (name, first, second) in [("Mix", still, switch), ("MixFront", switch, still)] {
        let mix = p.object(combiner, name);
        p.default_value(mix, "Material1", DefaultValue::Object(first));
        p.default_value(mix, "Material2", DefaultValue::Object(second));
        p.default_value(mix, "CombineOperation", DefaultValue::Byte(p2_assets::ColorOperation::AlphaBlendWithMask as u8));
        p.default_value(mix, "AlphaOperation", DefaultValue::Byte(p2_assets::AlphaOperation::Material1 as u8));
        if name == "Mix" {
            let surface = p.object(shader, "VeiledMix");
            p.default_value(surface, "Diffuse", DefaultValue::Object(mix));
            p.default_value(surface, "Opacity", DefaultValue::Object(gloss));
        }
    }
}

struct Surface {
    material: Handle<BlendedMaterial>,
    section: SectionView,
}

impl Surface {
    fn new(wall: &mut Wall, name: &str) -> Self {
        use crate::world::view::{AnimatedMaterials, SceneLights, section_standard};
        let (mut meshes, mut poses) = (Assets::default(), Assets::default());
        let mut images = wall.world.remove_resource::<Assets<Image>>().unwrap();
        let mut pending = PendingAssets::new(&meshes, &images, &poses);
        let cache = MaterialCache::default();
        let (package, export) = wall.game.export_by_path(&format!("Engine.{name}")).unwrap();
        let found = cache.images(&mut wall.game, &mut pending, package, export_reference(export)).unwrap();
        pending.insert(&mut meshes, &mut images, &mut poses, &mut wall.world.resource_mut::<AnimatedImages>());
        wall.world.insert_resource(images);
        wall.world.init_resource::<AnimatedMaterials>();
        wall.switches.extend(switched_images(&mut wall.game, &cache));
        let section = SectionView::textured(Handle::default(), Some(found));
        let base = section.layers.lit(section_standard(&section, SceneLights::Used));
        let drawn = BlendedMaterial { base, extension: OpaqueDecals::new(&section.layers) };
        let material = wall.world.resource_mut::<Assets<BlendedMaterial>>().add(drawn);
        wall.world.resource_mut::<AnimatedMaterials>().watch(crate::world::view::MaterialId::Blended(material.id()), &section, section.texture.as_ref());
        Self { material, section }
    }

    fn drawn<'a>(&self, wall: &'a Wall) -> &'a BlendedMaterial {
        wall.world.resource::<Assets<BlendedMaterial>>().get(&self.material).unwrap()
    }

    fn check_separate_mask(&self, wall: &Wall, color: u8, mask: [u8; 4]) {
        assert_eq!(&self.look(wall).0[..16], &[color; 16]);
        self.check_reflection(wall, mask);
    }

    fn check_reflection(&self, wall: &Wall, mask: [u8; 4]) {
        use p2_bevy_assets::library::SpecularMode;
        let drawn = self.drawn(wall);
        assert_eq!(drawn.extension.layers.specular.x, f32::from(SpecularMode::GlowAlpha as u8));
        let image = wall.world.resource::<Assets<Image>>().get(drawn.base.emissive_texture.as_ref().unwrap()).unwrap();
        assert_eq!(&image.data.as_ref().unwrap()[..16], mask.map(|a| [0, 0, 0, a]).as_flattened());
    }

    fn look(&self, wall: &Wall) -> (Vec<u8>, bevy::color::Color, bevy::material::AlphaMode, Vec<p2_assets::UvModifier>) {
        let base = &self.drawn(wall).base;
        let image = wall.world.resource::<Assets<Image>>().get(base.base_color_texture.as_ref().unwrap()).unwrap();
        let now = wall.world.resource::<crate::world::view::AnimatedMaterials>().switched_section(&self.section);
        let uv = now.map_or_else(|| self.section.uv.clone(), |now| now.uv);
        (image.data.clone().unwrap(), base.base_color, base.alpha_mode, uv)
    }
}

#[test]
fn a_newly_selected_parent_follows_an_earlier_change_and_survives_a_loop() {
    let mut wall = Wall::with_setup("switch-through-a-parent/System", Setup::Framed);
    let door = Surface::new(&mut wall, "Door");
    assert!(wall.set(&[Some("Paint")]));
    assert!(wall.set_each(&[("Door", Some("FramedSwitch"))]));
    assert_eq!(door.look(&wall), Surface::new(&mut wall, "FramedPaint").look(&wall));
    for name in ["Slide", "Haze", "Still"] {
        assert!(wall.set(&[Some(name)]));
        assert_eq!(door.look(&wall), Surface::new(&mut wall, &format!("Framed{name}")).look(&wall));
    }
    let held = door.look(&wall);
    assert!(!wall.set(&[Some("FramedSwitch")]));
    assert_eq!(door.look(&wall), held);
    assert!(wall.set(&[Some("Slide")]));
    assert_eq!(door.look(&wall), Surface::new(&mut wall, "FramedSlide").look(&wall));
    assert!(wall.set(&[None]));
    assert_eq!(door.look(&wall), Surface::new(&mut wall, "Fallback").look(&wall));
}

#[test]
fn switches_in_side_inputs_change_the_layer_and_leave_the_diffuse_alone() {
    let mut wall = Wall::with_setup("switch-side-layers/System", Setup::Framed);
    let [fine, cut, reflect, mix] = ["Fine", "Cut", "Reflect", "Mix"].map(|name| Surface::new(&mut wall, name));
    for (choice, byte, alpha) in [("Gloss", 7, GLOSS), ("Fallback", 40, [40; 4]), ("Gloss", 7, GLOSS)] {
        assert!(wall.set(&[Some(choice)]));
        let images = wall.world.resource::<Assets<Image>>();
        let first = |image: &Option<Handle<Image>>| images.get(image.as_ref().unwrap()).unwrap().data.as_ref().unwrap()[0];
        assert_eq!(first(&fine.drawn(&wall).extension.detail), byte, "detail");
        assert_eq!(fine.look(&wall).0[0], 30);
        assert_eq!(first(&reflect.drawn(&wall).extension.flat_specular), 30);
        let expected = alpha.map(|a| [30, 30, 30, a]);
        if choice == "Gloss" {
            reflect.check_separate_mask(&wall, 30, alpha);
            let drawn = cut.drawn(&wall);
            assert!(drawn.base.base_color_texture.is_none());
            let now = wall.world.resource::<crate::world::view::AnimatedMaterials>().switched_section(&cut.section).unwrap();
            let stages = now.layers.diffuse_stages().unwrap();
            let bound = [&drawn.extension.stage_0, &drawn.extension.stage_1].map(|handle| images.get(handle.as_ref().unwrap()).unwrap());
            assert_eq!(bound.map(|image| image.texture_descriptor.mip_level_count), [1, 2]);
            for (i, texel) in expected.into_iter().enumerate() {
                let sampled = stages.images.program.rgba(|input| bound[input.slot as usize - 1].data.as_ref().unwrap()[i * 4..][..4].try_into().unwrap());
                assert_eq!(sampled, texel, "opacity");
            }
        } else {
            assert!(reflect.drawn(&wall).base.emissive_texture.is_none());
            assert_eq!(&reflect.look(&wall).0[..16], expected.as_flattened(), "reflection");
            assert_eq!(&cut.look(&wall).0[..16], expected.as_flattened(), "opacity");
        }
        let mixed = &mix.drawn(&wall).extension;
        assert_eq!([first(&mixed.stage_0), first(&mixed.stage_1)], [30, byte], "combiner");
    }
}

#[test]
fn a_switched_reflection_mask_covers_a_cutout_and_leaves_an_opaque_surface_whole() {
    use bevy::math::Vec4;
    use crate::world::view::MovingParts;
    use p2_bevy_assets::library::SpecularMode;
    let mut wall = Wall::with_setup("switch-reflection-coverage/System", Setup::Framed);
    let [stencil, reflect] = ["Stencil", "Reflect"].map(|name| Surface::new(&mut wall, name));
    let covers = |wall: &Wall, alphas: [u8; 4]| {
        stencil.check_reflection(wall, alphas);
        let images = wall.world.resource::<Assets<Image>>();
        let drawn = stencil.drawn(wall);
        let mask = drawn.extension.stage_1.as_ref().unwrap();
        assert_eq!(drawn.staged_opacity(), Some((mask.id(), [Vec4::X, Vec4::Y])));
        let bound = [&drawn.extension.stage_0, &drawn.extension.stage_1].map(|input| &images.get(input.as_ref().unwrap()).unwrap().data.as_ref().unwrap()[..16]);
        assert_eq!(bound[0], [30; 16]);
        assert_eq!([3, 7, 11, 15].map(|at| bound[1][at]), alphas);
        reflect.check_separate_mask(wall, 30, alphas);
        assert!(reflect.drawn(wall).extension.stage_0.is_none());
    };
    covers(&wall, [10; 4]);
    wall.step();
    covers(&wall, [20; 4]);
    assert!(wall.set(&[Some("Gloss")]));
    covers(&wall, GLOSS);
    let shadow = {
        let animated = wall.world.resource::<crate::world::view::AnimatedMaterials>();
        animated.stage_base(crate::world::view::MaterialId::Blended(stencil.material.id())).unwrap().clone()
    };
    let cutout = |wall: &Wall| wall.world.resource::<Assets<Image>>().get(&shadow).unwrap().data.as_ref().unwrap()[..16].to_vec();
    assert_eq!(cutout(&wall), GLOSS.map(|a| [30, 30, 30, a]).as_flattened());

    assert!(wall.set(&[Some("Fallback")]));
    let drawn = stencil.drawn(&wall);
    assert_eq!(drawn.staged_opacity(), None);
    assert!(drawn.extension.stage_0.is_none() && drawn.base.emissive_texture.is_none());
    assert_eq!(drawn.extension.layers.specular.x, f32::from(SpecularMode::BaseAlpha as u8));
    assert_eq!(&stencil.look(&wall).0[..4], [30, 30, 30, 40]);

    assert!(wall.set(&[Some("Head")]));
    covers(&wall, [10; 4]);
    wall.step();
    covers(&wall, [20; 4]);
}

#[test]
fn a_loop_keeps_the_last_flat_colour_under_a_separate_mask_until_it_reopens() {
    let mut wall = Wall::with_setup("switch-loop-flat/System", Setup::Framed);
    let mix = Surface::new(&mut wall, "VeiledMix");
    let picture = mix.look(&wall);
    assert!(!picture.0.is_empty());
    assert!(mix.drawn(&wall).extension.stage_0.is_none());
    wall.set(&[Some("Mix")]);
    wall.step();
    assert_eq!(mix.look(&wall), picture);
    assert!(wall.set(&[Some("Fallback")]));
    assert_ne!(mix.look(&wall).0, picture.0);
    assert!(wall.set(&[Some("Head")]));
    assert_eq!(mix.look(&wall), picture);
}

#[test]
fn a_loop_in_the_second_operand_keeps_the_film_running_until_the_switch_reopens() {
    let mut wall = Wall::with_setup("switch-loop-stages/System", Setup::Framed);
    let mix = Surface::new(&mut wall, "Mix");
    let second = |wall: &Wall| {
        let stage = mix.drawn(wall).extension.stage_1.as_ref().expect("the second layer must remain bound");
        let image = wall.world.resource::<Assets<Image>>().get(stage).unwrap();
        (stage.id(), image.data.as_ref().unwrap()[0])
    };
    let (film, byte) = second(&wall);
    assert_eq!(byte, 10);
    wall.set(&[Some("Mix")]);
    assert_eq!(second(&wall), (film, 10));
    wall.step();
    assert_eq!(second(&wall), (film, 20));
    assert!(wall.set(&[Some("Fallback")]));
    assert_eq!(second(&wall).1, 40);
}

#[test]
fn the_first_combiner_operand_can_also_switch_between_a_film_and_a_picture() {
    let mut wall = Wall::with_setup("switch-first-stage/System", Setup::Framed);
    let mix = Surface::new(&mut wall, "MixFront");
    let operands = |wall: &Wall| {
        let mixed = &mix.drawn(wall).extension;
        let images = wall.world.resource::<Assets<Image>>();
        [&mixed.stage_0, &mixed.stage_1].map(|input| images.get(input.as_ref().unwrap()).unwrap().data.as_ref().unwrap()[0])
    };
    assert_eq!(operands(&wall), [10, 30]);
    wall.step();
    assert_eq!(operands(&wall), [20, 30]);
    assert!(wall.set(&[Some("Fallback")]));
    assert_eq!(operands(&wall), [40, 30]);
}

#[test]
fn a_switch_can_pan_just_the_opacity_of_a_shader() {
    let mut wall = Wall::with_setup("switch-panned-opacity/System", Setup::Framed);
    let cut = Surface::new(&mut wall, "Cut");
    for expected in [10, 20] {
        let opacity = cut.drawn(&wall).extension.stage_0.as_ref().unwrap();
        let image = wall.world.resource::<Assets<Image>>().get(opacity).unwrap();
        assert_eq!(image.data.as_ref().unwrap()[3], expected);
        wall.step();
    }
    assert!(wall.set(&[Some("Slide")]));
    let now = wall.world.resource::<crate::world::view::AnimatedMaterials>().switched_section(&cut.section).unwrap();
    let stages = now.layers.stages.as_ref().unwrap();
    let images = wall.world.resource::<Assets<Image>>();
    let pixel = stages.images.program.rgba(|input| {
        let handle = &stages.images.textures[input.slot as usize - 1];
        let byte = images.get(handle).unwrap().data.as_ref().unwrap()[0];
        assert_eq!(stages.rows(input, 0.0) != stages.rows(input, 0.5), byte == 40);
        [byte; 4]
    });
    assert_eq!(pixel, [30, 30, 30, 40]);
    assert!(wall.set(&[Some("Fallback")]));
    assert!(cut.drawn(&wall).extension.stage_0.is_none());
    assert_eq!(&cut.look(&wall).0[..4], [30, 30, 30, 40]);
}

#[test]
fn a_switch_in_the_glow_mask_preserves_the_animation() {
    let mut wall = Wall::with_setup("switch-glow-mask/System", Setup::Framed);
    let lit = Surface::new(&mut wall, "Backlit");
    let alpha = |wall: &Wall| {
        let drawn = lit.drawn(wall);
        assert_eq!(drawn.extension.layers.detail.z, 4.0);
        let mask = drawn.base.emissive_texture.as_ref().unwrap();
        wall.world.resource::<Assets<Image>>().get(mask).unwrap().data.as_ref().unwrap()[3]
    };
    assert_eq!(alpha(&wall), 10);
    wall.step();
    assert_eq!(alpha(&wall), 20);
    assert!(wall.set(&[Some("Gloss")]));
    assert_eq!(alpha(&wall), GLOSS[0]);
    assert!(wall.set(&[Some("Head")]));
    let saved = alpha(&wall);
    wall.step();
    assert_eq!(alpha(&wall), 30 - saved);
}

#[test]
fn replacing_a_detail_keeps_the_unaffected_base_clock() {
    let mut wall = Wall::with_setup("switch-film-detail/System", Setup::Framed);
    let film = Surface::new(&mut wall, "Film");
    assert_eq!(film.look(&wall).0[0], 10);
    wall.step();
    assert_eq!(film.look(&wall).0[0], 20);
    assert!(wall.set(&[Some("Fallback")]));
    let detail = film.drawn(&wall).extension.detail.as_ref().unwrap();
    assert_eq!(wall.world.resource::<Assets<Image>>().get(detail).unwrap().data.as_ref().unwrap()[0], 40);
    assert_eq!(film.look(&wall).0[0], 20);
    wall.step();
    assert_eq!(film.look(&wall).0[0], 10);
}

#[test]
fn a_modifier_around_a_switch_draws_like_the_same_modifier_around_each_choice() {
    let mut wall = Wall::with_setup("switch-framed/System", Setup::Framed);
    let [direct, framed] = ["Wall", "FramedSwitch"].map(|name| Surface::new(&mut wall, name));
    let mut last = None;
    for choice in ["Paint", "Slide", "Haze", "Still"] {
        assert!(wall.set(&[Some(choice)]));
        let [alone, modified] = [choice.to_owned(), format!("Framed{choice}")].map(|name| Surface::new(&mut wall, &name).look(&wall));
        assert_eq!(direct.look(&wall), alone, "{choice}");
        assert_eq!(framed.look(&wall), modified, "{choice} inside the modifier");
        assert_ne!(alone, modified);
        assert_ne!(last.replace(modified.clone()), Some(modified));
    }
}

#[test]
fn changing_only_the_reflection_mask_does_not_restart_the_film() {
    let mut wall = Wall::with_setup("switch-film-reflections/System", Setup::Framed);
    let film = Surface::new(&mut wall, "ShiningFilm");
    film.check_separate_mask(&wall, 10, [10; 4]);
    wall.step();
    film.check_separate_mask(&wall, 20, [20; 4]);
    assert!(wall.set(&[Some("Gloss")]));
    film.check_separate_mask(&wall, 20, GLOSS);
    let mask = film.drawn(&wall).base.emissive_texture.as_ref().unwrap();
    assert_eq!(wall.world.resource::<Assets<Image>>().get(mask).unwrap().texture_descriptor.mip_level_count, 1);
    wall.step();
    film.check_separate_mask(&wall, 10, GLOSS);
    assert!(wall.set(&[Some("Tail")]));
    film.check_separate_mask(&wall, 10, [20; 4]);
    wall.step();
    film.check_separate_mask(&wall, 20, [10; 4]);
}

#[test]
fn a_shader_over_a_switch_keeps_its_own_reflection_mask_for_each_choice() {
    let mut wall = Wall::with_setup("switch-glossy/System", Setup::Framed);
    let glossy = Surface::new(&mut wall, "Glossy");
    for expected in [10, 20, 10] {
        glossy.check_separate_mask(&wall, expected, GLOSS);
        wall.step();
    }
    let mode = glossy.drawn(&wall).extension.layers.specular;
    for (choice, byte) in [("Still", 30), ("Fallback", 40), ("Still", 30)] {
        assert!(wall.set(&[Some(choice)]));
        wall.shows(byte);
        glossy.check_separate_mask(&wall, byte, GLOSS);
        let extension = &glossy.drawn(&wall).extension;
        assert_eq!(extension.layers.specular, mode);
        let shine = wall.world.resource::<Assets<Image>>().get(extension.flat_specular.as_ref().unwrap()).unwrap();
        assert_eq!(shine.data.as_ref().unwrap()[0], 30);
    }
}

#[test]
fn a_switch_saved_on_a_wet_texture_stops_its_ripples_and_starts_them_again() {
    let mut wall = Wall::with_setup("switch-saved-wet/System", Setup::Wet);
    let pixels = |wall: &Wall| wall.world.resource::<Assets<Image>>().get(&wall.images[0]).unwrap().data.clone().unwrap();
    let flat = pixels(&wall);
    wall.step();
    let rippled = pixels(&wall);
    assert_ne!(rippled, flat);

    assert!(wall.set(&[Some("Calm")]));
    for _ in 0..3 {
        assert!(pixels(&wall).iter().all(|&byte| byte == 50));
        wall.step();
    }
    assert!(pixels(&wall).iter().all(|&byte| byte == 50));

    assert!(wall.set(&[Some("Ripples")]));
    assert_eq!(pixels(&wall), flat);
    wall.step();
    assert_eq!(pixels(&wall), rippled);
}

#[test]
fn a_cleared_switch_uses_the_default_and_an_unresolved_target_is_not_a_clear() {
    let mut wall = Wall::new("switch-null/System");
    assert!(wall.set(&[Some("Still")]));
    assert!(!wall.set(&[Some("Absent")]));
    wall.shows(30);
    assert!(wall.set(&[None]));
    wall.shows(40);
    assert!(!wall.set(&[None]));
    wall.step();
    wall.shows(40);
}

#[test]
fn switches_cleared_in_one_frame_each_draw_their_own_fallback() {
    let mut wall = Wall::new("switch-fallbacks/System");
    let cleared = [("Wall", None), ("Door", None), ("Gate", None)];
    assert!(wall.set_each(&cleared));
    wall.show(&[40, 30, 20, 10]);
    assert!(!wall.set_each(&cleared));
    wall.step();
    wall.show(&[40, 30, 10, 20]);

    assert!(wall.set_each(&[("Door", Some("Fallback")), ("Gate", Some("Still"))]));
    wall.show(&[40, 40, 30]);
    assert!(wall.set_each(&cleared));
    wall.show(&[40, 30, 20]);
}

#[test]
fn a_cleared_switch_draws_what_a_switch_saved_without_a_material_draws() {
    let mut wall = Wall::new("switch-saved-null/System");
    let [(id, door), (bare_id, bare)] = ["Engine.Door", "Engine.BareDoor"].map(|path| wall.game.export_by_path(path).unwrap());
    let saved = wall.game.material_source(bare_id, export_reference(bare));
    assert!(saved.is_some());
    assert_eq!(wall.game.cleared_switch_source(id, door), saved);
}

#[test]
fn a_fallback_circle_through_a_cleared_switch_ends_at_the_default() {
    let mut wall = Wall::new("switch-circle/System");
    assert!(wall.set_each(&[("Ring", None)]));
    wall.show(&[10, 10, 10, 40]);
    assert!(wall.set_each(&[("Ring", Some("Still"))]));
    wall.show(&[10, 10, 10, 30]);
}

#[test]
fn a_switched_material_keeps_its_detail_and_flat_specular_moving() {
    let mut wall = Wall::new("switch-layers/System");
    assert!(wall.set(&[Some("Layered")]));
    wall.shows(30);
    wall.show_layers(0, [10, 20]);
    wall.step();
    wall.shows(30);
    wall.show_layers(0, [20, 10]);
    assert!(!wall.set(&[Some("Layered")]));
    wall.show_layers(0, [20, 10]);

    assert!(wall.set_each(&[("Door", Some("Layered"))]));
    assert_eq!(wall.layers(1), wall.layers(0));
    wall.show_layers(1, [20, 10]);
    for bytes in [[10, 20], [20, 10]] {
        wall.step();
        wall.show(&[30, 30]);
        wall.show_layers(1, bytes);
    }

    let layers = wall.layers(0);
    assert!(wall.set(&[Some("Still")]));
    assert!(wall.set(&[Some("Layered")]));
    assert_eq!(wall.layers(0), layers);
    wall.show_layers(0, [20, 10]);
    wall.step();
    wall.show_layers(0, [10, 20]);
}

#[test]
fn a_switch_drawn_directly_gains_layers_while_a_panner_also_draws_it() {
    for (tag, setup) in [("switch-panned-first/System", Setup::PannersFirst), ("switch-panned-last/System", Setup::PannersLast)] {
        let mut wall = Wall::with_setup(tag, setup);
        assert!(wall.set(&[Some("Layered")]));
        wall.shows(30);
        let panned = wall.world.resource::<Assets<Image>>().get(&wall.panned[0]).unwrap();
        assert_eq!(panned.data.as_ref().unwrap()[0], 30, "{tag}");
        wall.show_layers(0, [10, 20]);
        wall.step();
        wall.show_layers(0, [20, 10]);
    }
}

#[test]
fn a_switch_saved_on_a_masked_shader_changes_while_a_panner_also_draws_it() {
    for (tag, setup) in [("switch-panned-mask-first/System", Setup::PannersFirst), ("switch-panned-mask-last/System", Setup::PannersLast)] {
        let mut wall = Wall::with_setup(tag, setup);
        assert_eq!(wall.drawn(["Veiled"]), [30]);
        assert!(wall.set_each(&[("Veiled", Some("MovingLayered"))]), "{tag}");
        assert_eq!(wall.drawn(["Veiled"]), [10]);
        wall.show_layers(VEILED, [10, 20]);
    }
}

#[test]
fn a_moving_switch_target_gives_each_surface_its_own_layers_and_frees_them_when_it_leaves() {
    let mut wall = Wall::new("switch-moving-layers/System");
    assert!(wall.set(&[Some("MovingLayered")]));
    wall.step();
    assert!(wall.set_each(&[("Door", Some("MovingLayered"))]));
    assert_ne!(wall.layers(0), wall.layers(1));
    wall.show(&[20, 10]);
    wall.show_layers(0, [20, 10]);
    wall.show_layers(1, [10, 20]);
    wall.step();
    wall.show(&[10, 20]);
    wall.show_layers(0, [10, 20]);
    wall.show_layers(1, [20, 10]);

    let held = wall.layers(0).map(|layer| match layer {
        Handle::Strong(layer) => std::sync::Arc::downgrade(&layer),
        Handle::Uuid(..) => panic!("the layer has no owner"),
    });
    assert!(wall.set(&[Some("Still")]));
    assert!(held.iter().all(|layer| layer.upgrade().is_none()));
    wall.step();
    wall.show(&[30, 10]);
    wall.show_layers(1, [10, 20]);
}

#[test]
fn a_drawn_switch_follows_a_selected_switch_that_draws_nothing_itself() {
    let mut wall = Wall::new("switch-parent-only/System");
    let inner = wall.game.export_by_path("Engine.Inner").unwrap();
    assert!(!wall.switches.images.contains_key(&inner));
    assert!(wall.set(&[Some("Inner")]));
    wall.show(&[30, 10, 10, 10, 30]);
    assert!(wall.set_each(&[("Inner", Some("Fallback"))]));
    wall.show(&[40, 10, 10, 10, 40]);
    assert!(!wall.set_each(&[("Inner", Some("Fallback"))]));

    assert!(wall.set(&[Some("Still")]));
    assert!(wall.set_each(&[("Inner", Some("Head"))]));
    wall.show(&[30, 10, 10, 10, 10]);
    assert!(wall.set_each(&[("Outer", Some("Still"))]));
    assert!(!wall.set_each(&[("Inner", Some("Fallback"))]));
    wall.show(&[30, 10, 10, 10, 30]);
}

#[test]
fn a_saved_chain_of_switches_follows_its_last_one_and_redraws_only_for_a_new_picture() {
    let mut wall = Wall::new("switch-saved-chain/System");
    wall.show(&[10, 10, 10, 10, 30]);
    assert!(!wall.set_each(&[("Outer", Some("Middle")), ("Middle", Some("Inner")), ("Inner", Some("Still"))]));
    assert!(wall.set_each(&[("Inner", Some("Head"))]));
    wall.show(&[10, 10, 10, 10, 10]);
    wall.step();
    wall.show(&[20, 20, 20, 20, 20]);
    for same in ["Inner", "Head", "Middle"] {
        assert!(!wall.set_each(&[("Outer", Some(same))]));
        wall.show(&[20, 20, 20, 20, 20]);
    }
    assert!(wall.set_each(&[("Middle", Some("Still"))]));
    wall.show(&[20, 20, 20, 20, 30]);
}

#[test]
fn choices_of_a_parent_and_its_child_in_one_frame_draw_the_same_in_either_order() {
    let [parent, child] = [("Wall", Some("Inner")), ("Inner", Some("Fallback"))];
    for (tag, choices) in [("switch-parent-first/System", [parent, child]), ("switch-child-first/System", [child, parent])] {
        let mut wall = Wall::new(tag);
        assert!(wall.set_each(&choices));
        wall.show(&[40, 10, 10, 10, 40]);
        assert!(!wall.set_each(&[("Inner", Some("Head")), ("Inner", Some("Fallback"))]));
        wall.show(&[40, 10, 10, 10, 40]);
    }
}

#[test]
fn a_child_changed_before_it_is_selected_draws_its_latest_known_choice() {
    let mut wall = Wall::new("switch-late-parent/System");
    assert!(!wall.set_each(&[("Outer", Some("Still")), ("Middle", Some("Head")), ("Inner", Some("Fallback"))]));
    assert!(!wall.set_each(&[("Inner", Some("Missing"))]));
    assert!(wall.set(&[Some("Inner")]));
    wall.shows(40);
    assert!(wall.set_each(&[("Inner", Some("Still")), ("Inner", Some("Missing"))]));
    wall.shows(30);
}

#[test]
fn a_cleared_child_leaves_each_parent_its_own_fallback() {
    let mut wall = Wall::new("switch-cleared-child/System");
    assert!(wall.set_each(&["Wall", "Door", "Gate"].map(|switch| (switch, Some("Inner")))));
    wall.show(&[30, 30, 30, 10, 30]);
    assert!(wall.set_each(&[("Inner", None)]));
    wall.show(&[40, 30, 20, 10, 40]);
    assert!(!wall.set_each(&[("Inner", None), ("Wall", None)]));
    assert!(wall.set_each(&[("Inner", Some("Head"))]));
    wall.show(&[40, 10, 10, 10, 10]);

    let [(id, gate), (bare_id, bare)] = ["Engine.Gate", "Engine.BareParent"].map(|path| wall.game.export_by_path(path).unwrap());
    let saved = wall.game.material_source(bare_id, export_reference(bare));
    assert!(saved.is_some());
    assert_eq!(wall.game.cleared_switch_source(id, gate), saved);
}

#[test]
fn switches_that_select_each_other_keep_the_last_picture_until_the_circle_opens() {
    let mut wall = Wall::new("switch-selected-circle/System");
    assert!(!wall.set_each(&[("Wall", Some("Inner")), ("Inner", Some("Wall"))]));
    wall.show(&[10, 10, 10, 10, 30]);
    wall.step();
    wall.show(&[20, 20, 20, 20, 30]);
    assert!(wall.set_each(&[("Inner", Some("Fallback"))]));
    wall.show(&[40, 20, 20, 20, 40]);
    assert!(!wall.set(&[Some("Wall")]));
    wall.shows(40);
    assert!(!wall.set(&[Some("Inner")]));
    wall.shows(40);
    assert!(wall.set(&[Some("Still")]));
    wall.shows(30);
}

#[test]
fn a_switch_saved_empty_changes_without_the_others_that_share_its_fallback() {
    let mut wall = Wall::new("switch-saved-empty/System");
    let direct = |wall: &Wall| wall.world.resource::<Assets<Image>>().get(&wall.still).unwrap().data.as_ref().unwrap()[0];
    wall.show(&[10, 10, 10, 10, 30, 30, 30, 40, 20]);
    assert!(!wall.set_each(&[("Empty", None), ("Spare", None), ("BareDoor", None)]));
    assert!(wall.set_each(&[("Empty", Some("Head"))]));
    wall.show(&[10, 10, 10, 10, 30, 10, 30, 40, 20]);
    wall.step();
    wall.show(&[20, 20, 20, 20, 30, 20, 30, 40, 10]);
    assert_eq!(direct(&wall), 30);

    assert!(wall.set_each(&[("Empty", Some("Layered"))]));
    wall.show_layers(5, [10, 20]);
    let spare = wall.world.resource::<Assets<BlendedMaterial>>().get(&wall.materials[6]).unwrap();
    assert!(spare.extension.detail.is_none());
    assert!(wall.set_each(&[("Empty", Some("Fallback"))]));
    wall.show(&[20, 20, 20, 20, 30, 40, 30, 40, 10]);
    assert!(wall.set_each(&[("Empty", None)]));
    wall.show(&[20, 20, 20, 20, 30, 30, 30, 40, 10]);
    assert_eq!(direct(&wall), 30);
}

#[test]
fn switches_saved_in_a_circle_or_above_an_empty_one_draw_the_first_live_choice() {
    let mut wall = Wall::new("switch-saved-circle/System");
    assert!(!wall.set_each(&[("Loop", Some("Knot")), ("Knot", Some("Loop"))]));
    assert!(wall.set_each(&[("Knot", Some("Still"))]));
    wall.show(&[10, 10, 10, 10, 30, 30, 30, 30, 20]);
    assert!(!wall.set_each(&[("Knot", Some("Loop"))]));
    wall.show(&[10, 10, 10, 10, 30, 30, 30, 30, 20]);
    assert!(wall.set_each(&[("Loop", None)]));
    wall.show(&[10, 10, 10, 10, 30, 30, 30, 40, 20]);

    assert!(wall.set_each(&[("BareDoor", Some("Still"))]));
    wall.show(&[10, 10, 10, 10, 30, 30, 30, 40, 30]);
    assert!(wall.set_each(&[("BareDoor", None)]));
    wall.show(&[10, 10, 10, 10, 30, 30, 30, 40, 20]);
}

#[test]
fn an_empty_switch_follows_a_fallback_switch_that_is_also_drawn_itself() {
    let mut wall = Wall::new("switch-live-fallback/System");
    let pair = ["Relay", "Full"];
    assert_eq!(wall.drawn(pair), [30, 30]);
    assert!(!wall.set_each(&[("Relay", None), ("Full", Some("Still"))]));
    assert!(wall.set_each(&[("Full", Some("Head"))]));
    assert_eq!(wall.drawn(pair), [10, 10]);
    wall.step();
    assert_eq!(wall.drawn(pair), [20, 20]);

    assert!(wall.set_each(&[("Relay", Some("Fallback"))]));
    assert!(wall.set_each(&[("Full", Some("Tail"))]));
    assert_eq!(wall.drawn(pair), [40, 20]);
    assert!(wall.set_each(&[("Full", Some("Still"))]));
    assert_eq!(wall.drawn(pair), [40, 30]);
    assert!(wall.set_each(&[("Relay", None)]));
    assert_eq!(wall.drawn(pair), [30, 30]);
    assert!(!wall.set_each(&[("Relay", None)]));

    assert!(wall.set_each(&[("Full", Some("Inner")), ("Inner", Some("Head"))]));
    assert_eq!(wall.drawn(pair), [10, 10]);
    assert!(wall.set_each(&[("Inner", Some("Still"))]));
    assert_eq!(wall.drawn(pair), [30, 30]);
}

#[test]
fn a_cleared_fallback_switch_draws_its_own_fallback_and_a_circle_of_them_the_default() {
    let mut wall = Wall::new("switch-cleared-fallback/System");
    assert_eq!(wall.drawn(["Proxy", "Door"]), [10, 10]);
    assert!(wall.set_each(&[("Door", None)]));
    assert_eq!(wall.drawn(["Proxy", "Door"]), [30, 30]);

    assert!(wall.set_each(&[("Full", None)]));
    assert_eq!(wall.drawn(["Relay", "Full"]), [40, 40]);
    assert!(wall.set_each(&[("Relay", Some("Head"))]));
    assert_eq!(wall.drawn(["Relay", "Full"]), [10, 10]);

    assert!(wall.set_each(&[("Ring", None), ("BareRing", Some("Still"))]));
    assert_eq!(wall.drawn(["Ring"]), [30]);
    assert!(wall.set_each(&[("BareRing", None)]));
    assert_eq!(wall.drawn(["Ring"]), [40]);
}

#[test]
fn a_parent_of_an_empty_child_keeps_its_own_fallback_over_the_childs_fallback_switch() {
    let mut wall = Wall::new("switch-child-fallback/System");
    assert!(wall.set_each(&[("Wall", Some("Relay")), ("Gate", Some("Relay"))]));
    assert_eq!(wall.drawn(["Wall", "Gate", "Relay"]), [40, 20, 30]);
    assert!(wall.set_each(&[("Full", Some("Head"))]));
    assert_eq!(wall.drawn(["Wall", "Gate", "Relay"]), [40, 20, 10]);
}
