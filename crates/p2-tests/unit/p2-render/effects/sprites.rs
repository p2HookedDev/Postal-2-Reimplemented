use super::*;
use bevy::math::Quat;

#[test]
fn a_sprite_gets_its_quad_and_turns_to_the_view_scaled_by_texels() {
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>().init_resource::<Assets<ParticleMaterial>>().add_plugins(SpritePlugin);
    let rotation = Quat::from_rotation_y(0.7);
    app.world_mut().spawn(SceneView { position: Vec3::ZERO, rotation });
    let follow = FollowActor { actor: p2_handoff::ObjectId::from_index(1), scale: [2.0, 3.0, 1.0].into(), pre_pivot: [0.0; 3].into(), skeletal: None };
    let look = SpriteLook { image: Handle::default(), blending: None, style: Some(ERenderStyle::Translucent), texels: 64.0 };
    let sprite = app.world_mut().spawn((look, follow, Transform::from_xyz(1.0, 2.0, 3.0))).id();
    assert!(app.world().entity(sprite).contains::<Mesh3d>());
    app.update();
    let transform = *app.world().entity(sprite).get::<Transform>().expect("a transform");
    assert_eq!(transform, Transform { translation: Vec3::new(1.0, 2.0, 3.0), rotation, scale: Vec3::new(128.0, 192.0, 1.0) });
    assert!(app.world().entity(sprite).contains::<MeshMaterial3d<ParticleMaterial>>());
}

#[test]
fn sprites_of_one_look_share_a_material() {
    let mut app = App::new();
    app.init_resource::<Assets<Mesh>>().init_resource::<Assets<ParticleMaterial>>().add_plugins(SpritePlugin);
    let look = SpriteLook { image: Handle::default(), blending: None, style: Some(ERenderStyle::Translucent), texels: 64.0 };
    let [one, other] = [(); 2].map(|_| app.world_mut().spawn(look.clone()).id());
    let material = |sprite| app.world().get::<MeshMaterial3d<ParticleMaterial>>(sprite).map(|material| material.0.id());
    assert!(material(one).is_some());
    assert_eq!(material(one), material(other));
}
