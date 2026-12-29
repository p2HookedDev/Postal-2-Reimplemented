use bevy::asset::Asset;
use bevy::ecs::change_detection::DetectChanges;
use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;

use super::*;
use crate::gpu::shaders::SkyKey;

fn bound_after<E>(world: &mut World, key: ModernKey) -> (bool, Vec<SkyKey>)
where
    E: MaterialExtension + ModernBound,
    ExtendedMaterial<StandardMaterial, E>: Asset,
    for<'a> SkyKey: From<&'a E>,
{
    world.insert_resource(ModernFlags { bits: 1, key });
    world.clear_trackers();
    world.run_system_once(bind_modern::<E>).expect("the binding runs");
    let materials = world.resource_ref::<Assets<ExtendedMaterial<StandardMaterial, E>>>();
    let written = materials.is_changed();
    assert!(materials.iter().all(|(_, material)| material.extension.modern_binding() == (&MODERN_FLAGS, key)));
    (written, materials.iter().map(|(_, material)| SkyKey::from(&material.extension)).collect())
}

#[test]
fn a_material_binds_the_flags_once_and_is_rewritten_only_for_a_compiled_setting() {
    let mut world = World::new();
    let mut materials = Assets::<ExtendedMaterial<StandardMaterial, BakedLight>>::default();
    for _ in 0..3 {
        materials.add(ExtendedMaterial { base: StandardMaterial::default(), extension: BakedLight::default() });
    }
    world.insert_resource(materials);
    let plain = ModernKey::default();
    let mirrored = ModernKey { mirror: true, ..plain };
    assert!(bound_after::<BakedLight>(&mut world, plain).0, "new materials take the buffer");
    world.insert_resource(ModernFlags { bits: 0, key: plain });
    assert!(!bound_after::<BakedLight>(&mut world, plain).0, "a run-time setting writes no material");
    let (written, keys) = bound_after::<BakedLight>(&mut world, mirrored);
    assert!(written && keys.iter().all(|key| key.mirror));
}

#[test]
fn every_lit_material_kind_carries_the_mirror_into_its_key() {
    let key = ModernKey { mirror: true, debug_views: true };
    let mut actor = HardwareLighting::default();
    actor.bind_modern(key);
    let mut ground = TerrainLayers::default();
    ground.bind_modern(key);
    let mut layer = TerrainLayer::default();
    layer.bind_modern(key);
    let mut mesh = DynamicLit::default();
    mesh.bind_modern(key);
    let keys = [SkyKey::from(&actor), SkyKey::from(&ground), SkyKey::from(&layer), SkyKey::from(&mesh)];
    assert!(keys.iter().all(|key| key.mirror && key.debug == crate::gpu::shaders::DebugShading::Compiled));
}
