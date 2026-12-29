mod common;

use common::game_dir;

use p2_bevy_assets::library::export_reference;
use p2_package::Loader;
use p2_unreal::{NameId, Value, Vm};
use p2_unreal::classes;

fn loader() -> Option<(Loader, Vec<String>)> {
    let dir = game_dir()?;
    let mut loader = Loader::open(&dir.join("System")).unwrap();
    loader.load_scripts().unwrap();
    let mut maps: Vec<String> = std::fs::read_dir(dir.join("Maps"))
        .unwrap()
        .filter_map(|entry| entry.ok()?.path().file_stem()?.to_str().map(str::to_owned))
        .collect();
    maps.sort();
    Some((loader, maps))
}

#[test]
fn a_light_map_saved_without_texels_is_built_lit_from_the_level_lights() {
    let Some((mut loader, maps)) = loader() else { return };
    for map in maps {
        let Ok(id) = loader.load(&map) else { continue };
        let (pkg, data) = (&loader.package(id).package, &loader.package(id).data);
        let Some(level) = pkg.exports.iter().find(|e| pkg.object_name(e.class_index) == Some("Level")) else { continue };
        let Ok(level) = p2_assets::read_level(pkg, data, level) else { continue };
        let Some(model) = usize::try_from(level.model - 1).ok().and_then(|i| pkg.exports.get(i)) else { continue };
        let Ok(model) = p2_assets::read_model(pkg, data, model) else { continue };
        let Some(atlas) = model.light_map_textures.iter().find(|atlas| !atlas.has_texels()) else { continue };
        let mut vm = Vm::new(&loader);
        let objects: Vec<_> = (0..pkg.exports.len()).map(|index| (export_reference(index), vm.load_object(id, index).ok())).collect();
        let lights: Vec<_> = objects.into_iter().filter_map(|(at, object)| Some((at, p2_bevy_host::actors::mesh_light(&vm, object?)?))).collect();
        let texture = p2_render_cpu::runtime_atlas(&model, atlas, |light| lights.iter().find(|(at, _)| *at == light).map(|(_, light)| *light), |_| [0.0; 3], 1.0);
        let texels = &texture.mips[0].data;
        let lit = texels.chunks(4).filter(|texel| texel[..3].iter().any(|&c| c > 0)).count();
        let full = texels.chunks(4).filter(|texel| texel[..3].iter().all(|&c| c == 255)).count();
        eprintln!("{map}: {} lights, {lit} lit and {full} full white of {} texels", lights.len(), texels.len() / 4);
        assert!(lit > 0, "{map}: a built light map with no lit texel");
        assert!(full < texels.len() / 4, "{map}: a built light map lit full white everywhere");
        return;
    }
    eprintln!("no map with a light map saved without texels, skipping");
}

#[test]
fn an_actor_with_an_attach_tag_rides_the_actor_with_that_tag_after_level_start() {
    let Some((mut loader, maps)) = loader() else { return };
    for map in maps {
        let Ok(id) = loader.load(&map) else { continue };
        let mut vm = Vm::new(&loader);
        let Ok(game) = vm.find_class("Engine", "GameInfo") else { return };
        if vm.begin_play(id, game, "").is_err() {
            continue;
        }
        let live: Vec<_> = vm.actors().filter(|&actor| !vm.store.is_deleted(actor)).collect();
        let tagged = |tag: NameId, rider| live.iter().any(|&other| other != rider && vm.store.read_or(other, classes::Actor::Tag, NameId::NONE) == tag);
        let rider = live.iter().copied().find(|&actor| {
            let tag = vm.store.read_or(actor, classes::Actor::AttachTag, NameId::NONE);
            tag != NameId::NONE && tagged(tag, actor)
        });
        let Some(rider) = rider else { continue };
        let wanted = vm.store.read_or(rider, classes::Actor::AttachTag, NameId::NONE);
        let Some(Value::Object(Some(base))) = vm.store.get(rider, classes::Actor::Base) else { panic!("{map}: {} has AttachTag but no base", vm.store.object(rider).path) };
        assert_eq!(vm.store.read_or(base, classes::Actor::Tag, NameId::NONE), wanted, "{map}: {} rides an actor of another tag", vm.store.object(rider).path);
        eprintln!("{map}: {} rides {}", vm.store.object(rider).path, vm.store.object(base).path);
        return;
    }
    eprintln!("no map with an AttachTag actor, skipping");
}
