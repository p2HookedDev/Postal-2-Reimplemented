use super::*;
use p2_assets::Blending;
use crate::effects::particle_material::SpriteBlend;
use crate::world::components::{FIRST_OVERLAY_LAYER, OverlaySlot};
use bevy::app::PostUpdate;
use bevy::asset::{AssetId, uuid_handle};
use bevy::camera::visibility::{RenderLayers, Visibility};
use bevy::ecs::prelude::Entity;

const FIRST_IMAGE: Handle<Image> = uuid_handle!("5a1d7c30-2f8e-4b96-8d41-6e0c93b7f201");
const SECOND_IMAGE: Handle<Image> = uuid_handle!("5a1d7c30-2f8e-4b96-8d41-6e0c93b7f202");

fn sprite_app() -> App {
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>().init_resource::<Assets<ParticleMaterial>>().add_plugins(SpritePlugin);
    app
}

fn translucent(image: Handle<Image>) -> SpriteLook {
    SpriteLook { image, source: SpriteSource::Texture(None), style: Some(ERenderStyle::Translucent), texels: 64.0 }
}

fn masked(image: Handle<Image>) -> SpriteLook {
    SpriteLook { image, source: SpriteSource::Texture(Some(Blending::Masked)), style: None, texels: 32.0 }
}

fn drawn(app: &App, sprite: Entity) -> (AssetId<Mesh>, AssetId<ParticleMaterial>) {
    let sprite = app.world().entity(sprite);
    (sprite.get::<Mesh3d>().expect("a quad").0.id(), sprite.get::<MeshMaterial3d<ParticleMaterial>>().expect("a material").0.id())
}

fn draws_as(app: &App, sprite: Entity, image: Handle<Image>, blend: SpriteBlend) -> bool {
    let material = app.world().resource::<Assets<ParticleMaterial>>().get(drawn(app, sprite).1).expect("a stored material");
    material.shared_key() == ParticleMaterial::sprite(image, blend).shared_key()
}

#[test]
fn a_sprite_gets_its_quad_and_turns_to_the_view_scaled_by_texels() {
    let mut app = sprite_app();
    let rotation = Quat::from_rotation_y(0.7);
    app.world_mut().spawn(SceneView { position: Vec3::ZERO, rotation });
    let follow = FollowActor { actor: p2_handoff::ObjectId::from_index(1), scale: [2.0, 3.0, 1.0].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let sprite = app.world_mut().spawn((translucent(Handle::default()), follow, Transform::from_xyz(1.0, 2.0, 3.0))).id();
    assert!(app.world().entity(sprite).contains::<Mesh3d>());
    for _ in 0..2 {
        app.update();
        let transform = *app.world().entity(sprite).get::<Transform>().expect("a transform");
        assert_eq!(transform, Transform { translation: Vec3::new(1.0, 2.0, 3.0), rotation, scale: Vec3::new(128.0, 192.0, 1.0) });
    }
    assert!(app.world().entity(sprite).contains::<MeshMaterial3d<ParticleMaterial>>());
}

#[test]
fn a_faced_sprite_is_texels_times_x_and_y_whatever_its_z_scale() {
    let (translation, rotation) = (Vec3::new(1.0, 2.0, 3.0), Quat::from_rotation_x(0.4));
    for z in [0.0, 1.0, 9.0] {
        let faced = translucent(FIRST_IMAGE).faced(translation, rotation, Vector::new(2.0, 3.0, z));
        assert_eq!(faced, Transform { translation, rotation, scale: Vec3::new(128.0, 192.0, 1.0) });
    }
}

#[test]
fn sprites_of_one_look_share_a_material() {
    let mut app = sprite_app();
    let [one, other] = [(); 2].map(|_| app.world_mut().spawn(translucent(Handle::default())).id());
    assert_eq!(drawn(&app, one), drawn(&app, other));
}

#[test]
fn a_replaced_look_changes_the_material_at_once_and_its_return_shares_the_first() {
    let mut app = sprite_app();
    let sprite = app.world_mut().spawn(translucent(FIRST_IMAGE)).id();
    let first = drawn(&app, sprite);
    assert!(draws_as(&app, sprite, FIRST_IMAGE, SpriteBlend::Translucent));
    for (look, blend) in [
        (translucent(SECOND_IMAGE), SpriteBlend::Translucent),
        (masked(SECOND_IMAGE), SpriteBlend::Masked),
        (SpriteLook { style: Some(ERenderStyle::Modulated), ..translucent(SECOND_IMAGE) }, SpriteBlend::Modulated),
    ] {
        app.world_mut().entity_mut(sprite).insert(look);
        assert!(draws_as(&app, sprite, SECOND_IMAGE, blend));
        assert_eq!(drawn(&app, sprite).0, first.0);
    }
    app.world_mut().entity_mut(sprite).insert(translucent(FIRST_IMAGE));
    assert_eq!(drawn(&app, sprite), first);
    assert_eq!(app.world().resource::<Assets<Mesh>>().len(), 1);
    assert_eq!(app.world().resource::<Assets<ParticleMaterial>>().len(), 4);
}

#[test]
fn a_replaced_look_keeps_visibility_and_placement_and_only_the_latest_overlay_layer() {
    let mut app = sprite_app();
    app.world_mut().spawn(SceneView { position: Vec3::ZERO, rotation: Quat::from_rotation_y(0.7) });
    let placed = translucent(FIRST_IMAGE).faced(Vec3::new(1.0, 2.0, 3.0), Quat::from_rotation_z(0.3), Vector::new(2.0, 3.0, 1.0));
    let sprite = app.world_mut().spawn((translucent(FIRST_IMAGE), OverlaySlot(Some(0)), placed, Visibility::Hidden)).id();
    let state = |app: &App| {
        let sprite = app.world().entity(sprite);
        (*sprite.get::<Transform>().expect("a transform"), *sprite.get::<Visibility>().expect("a visibility"), sprite.get::<RenderLayers>().expect("layers").clone())
    };
    let layer = |slot| RenderLayers::layer(FIRST_OVERLAY_LAYER + slot);
    app.world_mut().entity_mut(sprite).insert(masked(SECOND_IMAGE));
    app.update();
    assert_eq!(state(&app), (placed, Visibility::Hidden, layer(0)));
    app.world_mut().entity_mut(sprite).insert((translucent(SECOND_IMAGE), OverlaySlot(Some(1))));
    app.update();
    assert_eq!(state(&app), (placed, Visibility::Hidden, layer(1)));
}

#[test]
fn a_sprite_spawned_or_replaced_in_post_update_is_complete_that_same_frame() {
    let mut app = sprite_app();
    let replaced = app.world_mut().spawn(translucent(FIRST_IMAGE)).id();
    let placed = masked(SECOND_IMAGE).faced(Vec3::X, Quat::from_rotation_z(0.3), Vector::new(1.0, 1.0, 1.0));
    app.add_systems(PostUpdate, move |mut commands: Commands| {
        commands.entity(replaced).insert((masked(SECOND_IMAGE), placed));
        commands.spawn((masked(SECOND_IMAGE), OverlaySlot(Some(0)), placed));
    });
    app.update();
    let spawned = app.world_mut().query::<(Entity, &OverlaySlot)>().iter(app.world()).map(|(entity, _)| entity).next().expect("the spawned sprite");
    assert!(draws_as(&app, replaced, SECOND_IMAGE, SpriteBlend::Masked));
    assert_eq!(drawn(&app, spawned), drawn(&app, replaced));
    for sprite in [replaced, spawned] {
        assert_eq!(app.world().get::<Transform>(sprite), Some(&placed));
    }
}
