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
    switches.targets.insert(Choice::Material(wall), Some(SwitchTarget { image: picture, now, animation: None, layer_animations: Vec::new() }));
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
use crate::effects::animated_images::animate_images;
use crate::world::blended::{BlendedMaterial, OpaqueDecals};
use crate::world::frame_facts::FrameFacts;
use super::super::{MaterialCache, PendingAssets, switched_images};

const SWITCHES: [&str; 12] = ["Wall", "Door", "Gate", "Ring", "Outer", "Empty", "Spare", "Loop", "BareParent", "Relay", "Full", "Proxy"];

struct Wall {
    game: Game,
    world: World,
    switches: MaterialSwitches,
    images: [Handle<Image>; SWITCHES.len()],
    materials: [Handle<BlendedMaterial>; SWITCHES.len()],
    still: Handle<Image>,
}

impl Wall {
    fn new(tag: &str) -> Self {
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
        for property in ["Diffuse", "Detail", "Specular"] {
            package.property(shader, property, PropertyType::Object, 0);
        }
        for (name, diffuse) in [("Layered", still), ("MovingLayered", a)] {
            let layered = package.object(shader, name);
            for (property, texture) in [("Diffuse", diffuse), ("Detail", a), ("Specular", b)] {
                package.default_value(layered, property, DefaultValue::Object(texture));
            }
        }
        let drawn = SWITCHES.map(|name| package.object(switch, name));
        let [wall, door, gate, ring, outer, empty, spare, closed, bare_parent, relay, full, proxy] = drawn;
        let [bare_door, bare_ring, middle, inner, knot] = ["BareDoor", "BareRing", "Middle", "Inner", "Knot"].map(|name| package.object(switch, name));
        for (switch, material) in [(wall, a), (door, a), (gate, a), (ring, a), (outer, middle), (middle, inner), (inner, still), (bare_parent, bare_door), (closed, knot), (knot, closed), (full, still)] {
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
        let shown = drawn.map(|switch| cache.images(game, &mut pending, id, switch).unwrap().image);
        let still = cache.images(game, &mut pending, id, still).unwrap().image;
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
        Self { game: game.clone(), world, switches, images: shown, materials, still }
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
