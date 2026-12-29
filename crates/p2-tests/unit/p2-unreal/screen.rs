use std::sync::Arc;

use p2_test_package::{PackageBuilder, PropertyType};

use super::*;
use crate::Value;

#[test]
fn effects_below_the_last_final_one_are_not_drawn() {
    let mut package = PackageBuilder::new("Fixture");
    let effect = package.class("CameraEffect", None);
    package.property(effect, "Alpha", PropertyType::Float, 0);
    package.property(effect, "FinalEffect", PropertyType::Bool, 0);
    let blur = package.class("MotionBlur", Some(effect));
    package.property(blur, "BlurAlpha", PropertyType::Byte, 0);
    let controller = package.class("PlayerController", None);
    package.array_property(controller, "CameraEffects", PropertyType::Object, 0);
    let dir = package.write_to_temp("screen-effects").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [blur, controller] = ["MotionBlur", "PlayerController"].map(|name| vm.find_class("Fixture", name).unwrap());
    let player = vm.new_object(controller, None);
    let stack = [10, 20, 30].map(|blur_alpha| {
        let effect = vm.new_object(blur, None);
        vm.store.set(effect, classes::MotionBlur::BlurAlpha, Value::Byte(blur_alpha));
        vm.store.set(effect, classes::CameraEffect::Alpha, Value::Float(1.0));
        effect
    });
    vm.store.set(player, classes::PlayerController::CameraEffects, Value::Array(stack.iter().map(|&effect| Value::Object(Some(effect))).collect()));
    let drawn = |vm: &Vm<Arc<p2_package::Loader>>| {
        vm.screen_effects(player).effects.iter().map(|effect| if let CameraEffect::MotionBlur(blur) = effect { blur.blur_alpha } else { 0 }).collect::<Vec<_>>()
    };
    assert_eq!(drawn(&vm), [10, 20, 30]);
    vm.store.set(stack[1], classes::CameraEffect::FinalEffect, Value::Bool(true));
    assert_eq!(drawn(&vm), [20, 30]);
}
