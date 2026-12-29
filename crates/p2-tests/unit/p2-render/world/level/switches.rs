use bevy::ecs::world::{CommandQueue, World};
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::asset::RenderAssetUsages;
use p2_assets::RenderState;
use p2_bevy_assets::library::Library;

use super::*;

#[test]
fn a_switch_rewrites_its_image_and_queues_the_restyle() {
    let mut package = p2_test_package::PackageBuilder::new("Switches");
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
    switches.targets.insert(wall, Some(SwitchTarget { image: picture, now }));
    let world = World::new();
    let mut queue = CommandQueue::default();
    let mut commands = Commands::new(&mut queue, &world);
    switch_materials(game, &mut switches, &mut images, &mut commands, vec![("Switches.Switch".into(), Some("Switches.Wall".into()))]);
    assert_eq!(images.get(&drawn).map(Image::size), Some(bevy::math::UVec2::splat(2)));
    assert!(!queue.is_empty());
}
