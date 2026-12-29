use super::*;
use bevy::camera::{PerspectiveProjection, Projection};
use bevy::math::Vec3;
use bevy::transform::components::Transform;

const UNIT: Aabb = Aabb { center: Vec3A::ZERO, half_extents: Vec3A::ONE };

fn eye_looking_down_negative_z() -> Eye {
    let projection = Projection::Perspective(PerspectiveProjection { near: 1.0, far: 1000.0, ..Default::default() });
    Eye { frustum: projection.compute_frustum(&GlobalTransform::IDENTITY), layers: RenderLayers::default(), at: Vec3A::ZERO, no_cpu_culling: false }
}

fn at(z: f32) -> GlobalTransform {
    GlobalTransform::from(Transform::from_translation(Vec3::new(0.0, 0.0, z)))
}

fn mover<'a>(transform: &'a GlobalTransform, layers: &'a RenderLayers) -> MoverBounds<'a> {
    MoverBounds { inherited: InheritedVisibility::VISIBLE, layers, aabb: Some(&UNIT), transform, no_frustum_culling: false, range: None }
}

#[test]
fn a_mover_in_front_of_the_camera_is_drawn_and_one_behind_it_is_not() {
    let (layers, eyes) = (RenderLayers::default(), [eye_looking_down_negative_z()]);
    assert!(drawn(&mover(&at(-50.0), &layers), &eyes));
    assert!(!drawn(&mover(&at(50.0), &layers), &eyes));
}

#[test]
fn a_mover_past_the_end_of_its_range_is_not_drawn() {
    let (layers, eyes, transform) = (RenderLayers::default(), [eye_looking_down_negative_z()], at(-50.0));
    let near = VisibilityRange::abrupt(0.0, 100.0);
    let far = VisibilityRange::abrupt(0.0, 20.0);
    assert!(drawn(&MoverBounds { range: Some(&near), ..mover(&transform, &layers) }, &eyes));
    assert!(!drawn(&MoverBounds { range: Some(&far), ..mover(&transform, &layers) }, &eyes));
}

#[test]
fn a_mover_whose_layers_meet_no_camera_is_not_drawn() {
    let (layers, eyes) = (RenderLayers::layer(3), [eye_looking_down_negative_z()]);
    assert!(!drawn(&mover(&at(-50.0), &layers), &eyes));
}

#[test]
fn a_hidden_mover_is_not_drawn_wherever_it_stands() {
    let (layers, eyes, transform) = (RenderLayers::default(), [eye_looking_down_negative_z()], at(-50.0));
    assert!(!drawn(&MoverBounds { inherited: InheritedVisibility::HIDDEN, ..mover(&transform, &layers) }, &eyes));
}
