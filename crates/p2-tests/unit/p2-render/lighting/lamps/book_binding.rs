use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::Arc;

use bevy::app::{Last, TaskPoolPlugin, Update};
use bevy::asset::uuid::Uuid;
use bevy::asset::{AssetApp, AssetPlugin};
use bevy::ecs::prelude::MessageReader;
use bevy::ecs::schedule::SingleThreadedExecutor;
use bevy::ecs::system::RunSystemOnce;
use bevy::ecs::world::World;

use super::*;
use crate::effects::particle_material::{ParticleMaterial, SpriteBlend};
use crate::gpu::shaders::add_material;
use crate::lighting::lamps::{MaterialAtlas, ScreenTexture};
use crate::lighting::lamps::atlas::lamp_bake;
use crate::modern::{MODERN_FLAGS, ModernBound, ModernFlags, ModernKey, add_modern_flags};
use crate::world::blended::BlendedMaterial;

#[test]
fn a_map_without_lamps_binds_its_lists_and_states_but_no_lamp_book_or_decal_bins() {
    let buffer = |id: u128| Handle::Uuid(Uuid::from_u128(id), PhantomData);
    let book = LampBuffers { book: buffer(1), lists: buffer(2), states: buffer(3), bins: buffer(6) };
    let atlas = LampAtlas { bake: Some(Arc::new(lamp_bake(&[], 0, &[], &[]))), book: Some(book), image: Some(Handle::Uuid(Uuid::from_u128(7), PhantomData)), ..LampAtlas::default() };
    let LampBuffers { lists, states, .. } = atlas.book.clone().unwrap_or_default();
    let reads = LampReads { lists: lists.clone(), states: states.clone(), atlas: atlas.image.clone() };
    assert_eq!(atlas.lamp_reads(), reads);
    assert_eq!(atlas.bound_buffers(), Some(LampBuffers { lists, states, ..LampBuffers::default() }));
    let lit = LampAtlas { lamps: 2, ..atlas.clone() };
    assert_eq!(lit.bound_buffers(), atlas.book);
    let mut world = World::new();
    world.insert_resource(atlas);
    world.init_resource::<Assets<ParticleMaterial>>();
    let handle = world.resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::sprite(Handle::default(), SpriteBlend::Alpha));
    world.run_system_once(rebind_lamp_reads::<ParticleMaterial>).expect("the lamp reads follow runs");
    assert_eq!(world.resource::<Assets<ParticleMaterial>>().get(&handle).map(LampReadsBound::lamp_reads), Some(reads));
}

#[derive(Resource, Default)]
struct Swap {
    wanted: bool,
    held: Option<Handle<BlendedMaterial>>,
    scanned: usize,
}

fn add_wanted(mut swap: ResMut<Swap>, mut materials: ResMut<Assets<BlendedMaterial>>) {
    if std::mem::take(&mut swap.wanted) {
        swap.held = Some(materials.add(BlendedMaterial { base: StandardMaterial::default(), extension: OpaqueDecals::default() }));
    }
}

fn bind_added(mut swap: ResMut<Swap>, mut materials: ResMut<Assets<BlendedMaterial>>, mut added: AddedMaterials<BlendedMaterial>) {
    let scanned = Cell::new(0);
    let stale = |material: &BlendedMaterial| {
        scanned.set(scanned.get() + 1);
        !material.base.unlit
    };
    added.refresh(false, &mut materials, stale, |material| material.base.unlit = true);
    swap.scanned = scanned.get();
}

#[test]
fn a_material_that_replaces_a_dropped_one_is_bound_on_its_first_frame() {
    let mut app = App::new();
    app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default()));
    add_material::<BlendedMaterial>(&mut app, None);
    app.insert_resource(Swap { wanted: true, ..Swap::default() })
        .add_systems(Startup, add_wanted)
        .add_systems(Update, add_wanted)
        .add_systems(PostUpdate, bind_added.before(AssetEventSystems));
    let check_bound = |app: &App| {
        let materials = app.world().resource::<Assets<BlendedMaterial>>();
        assert_eq!(materials.len(), 1);
        let held = app.world().resource::<Swap>().held.as_ref().expect("a material was added");
        assert!(materials.get(held).expect("the added material").base.unlit);
    };
    let check_idle = |app: &mut App| {
        app.update();
        app.update();
        assert_eq!(app.world().resource::<Swap>().scanned, 0);
    };
    app.update();
    check_bound(&app);
    check_idle(&mut app);

    *app.world_mut().resource_mut::<Swap>() = Swap { wanted: true, ..Swap::default() };
    app.update();
    check_bound(&app);
    check_idle(&mut app);
}

#[test]
fn materials_that_read_the_lamps_are_counted() {
    let mut app = App::new();
    app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default())).init_asset::<ParticleMaterial>();
    follow_lamp_reads::<ParticleMaterial>(&mut app);
    let handle = app.world_mut().resource_mut::<Assets<ParticleMaterial>>().add(ParticleMaterial::sprite(Handle::default(), SpriteBlend::Alpha));
    app.update();
    assert_eq!(app.world().resource::<TrackedCount<ParticleMaterial>>().0, 1);
    drop(handle);
    app.update();
    assert_eq!(app.world().resource::<TrackedCount<ParticleMaterial>>().0, 0);
}

#[derive(Resource, Default)]
struct Late {
    wanted: bool,
    decal: Handle<BlendedMaterial>,
    sprite: Handle<ParticleMaterial>,
    rewrites: usize,
}

fn add_late(mut late: ResMut<Late>, mut decals: ResMut<Assets<BlendedMaterial>>, mut sprites: ResMut<Assets<ParticleMaterial>>) {
    if std::mem::take(&mut late.wanted) {
        late.decal = decals.add(BlendedMaterial { base: StandardMaterial::default(), extension: OpaqueDecals::default() });
        late.sprite = sprites.add(ParticleMaterial::sprite(Handle::default(), SpriteBlend::Alpha));
    }
}

fn count_rewrites(mut late: ResMut<Late>, mut decals: MessageReader<AssetEvent<BlendedMaterial>>, mut sprites: MessageReader<AssetEvent<ParticleMaterial>>) {
    let decals = decals.read().filter(|event| matches!(event, AssetEvent::Modified { .. })).count();
    late.rewrites = decals + sprites.read().filter(|event| matches!(event, AssetEvent::Modified { .. })).count();
}

#[test]
fn a_material_added_in_post_update_is_bound_that_frame_and_left_alone_on_the_next() {
    let buffer = |id: u128| Handle::Uuid(Uuid::from_u128(id), PhantomData);
    let image = |id: u128| Some(Handle::Uuid(Uuid::from_u128(id), PhantomData));
    let book = LampBuffers { book: buffer(1), lists: buffer(2), states: buffer(3), bins: buffer(4) };
    let atlas = LampAtlas { bake: Some(Arc::new(lamp_bake(&[], 0, &[], &[]))), book: Some(book), image: image(5), ..LampAtlas::default() };
    let reads = atlas.lamp_reads();
    let flags = ModernFlags { bits: 1, key: ModernKey { mirror: true, debug_views: false } };

    let mut app = App::new();
    app.add_plugins((TaskPoolPlugin::default(), AssetPlugin::default())).init_asset::<ParticleMaterial>();
    add_material::<BlendedMaterial>(&mut app, None);
    app.init_resource::<Late>().add_systems(PostUpdate, add_late.before(MaterialBindingSystems)).add_systems(Last, count_rewrites);
    follow_lamp_reads::<ParticleMaterial>(&mut app);
    follow_atlas::<ScreenTexture>(&mut app);
    add_modern_flags(&mut app);
    app.insert_resource(atlas).insert_resource(ScreenTexture { image: image(6), ..ScreenTexture::default() }).insert_resource(flags);
    app.edit_schedule(PostUpdate, |schedule| {
        schedule.set_executor(SingleThreadedExecutor::new());
    });
    app.update();
    app.update();

    app.world_mut().resource_mut::<Late>().wanted = true;
    app.update();
    let world = app.world();
    let late = world.resource::<Late>();
    let decal = world.resource::<Assets<BlendedMaterial>>().get(&late.decal).expect("the late decal");
    assert_eq!(decal.base.normal_map_texture, image(6));
    assert_eq!(decal.extension.modern_binding(), (&MODERN_FLAGS, flags.key));
    let sprite = world.resource::<Assets<ParticleMaterial>>().get(&late.sprite).expect("the late sprite");
    assert_eq!(sprite.lamp_reads(), reads);

    app.update();
    assert_eq!(app.world().resource::<Late>().rewrites, 0);
}
