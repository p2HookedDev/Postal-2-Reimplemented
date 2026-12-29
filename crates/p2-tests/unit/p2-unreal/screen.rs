use std::sync::Arc;

use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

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

#[test]
fn a_title_carries_the_viewport_ratio_only_while_cinematics_are_on() {
    let mut package = PackageBuilder::new("Fixture");
    let color = package.struct_type("Color");
    for channel in ["B", "G", "R", "A"] {
        package.property(color, channel, PropertyType::Byte, 0);
    }
    let texture = package.class("Texture", None);
    let card = package.object(texture, "Card");
    let effect = package.class("CameraEffect", None);
    package.property(effect, "Alpha", PropertyType::Float, 0);
    let title = package.class("CameraTitle", Some(effect));
    for (name, ty, value) in [
        ("OverlayMaterial", PropertyType::Object, DefaultValue::Object(card)),
        ("OverlayColor", PropertyType::Struct(color), DefaultValue::Color([120, 110, 50, 160])),
        ("OverlaySizeFactor", PropertyType::Float, DefaultValue::Float(0.5)),
        ("OverlayXPos", PropertyType::Float, DefaultValue::Float(0.25)),
        ("OverlayYPos", PropertyType::Float, DefaultValue::Float(0.75)),
        ("OverlayStyle", PropertyType::Byte, DefaultValue::Byte(ERenderStyle::Alpha as u8)),
    ] {
        package.property(title, name, ty, 0);
        package.default_value(title, name, value);
    }
    package.default_value(title, "Alpha", DefaultValue::Float(0.5));
    let controller = package.class("PlayerController", None);
    package.array_property(controller, "CameraEffects", PropertyType::Object, 0);
    let dir = package.write_to_temp("screen-title-ratio").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    let [title, controller] = ["CameraTitle", "PlayerController"].map(|name| vm.find_class("Fixture", name).unwrap());
    let [title, player] = [title, controller].map(|class| vm.new_object(class, None));
    vm.store.set(player, classes::PlayerController::CameraEffects, Value::Array(vec![Value::Object(Some(title))]));
    for (command, cinematics_ratio) in [("CINEMATICS 0", None), ("CINEMATICS 1", Some(1.66)), ("CINEMATICSRATIO 2.35", Some(2.35)), ("CINEMATICS 0", None)] {
        vm.call_native("ConsoleCommand", None, &mut [Value::Str(command.into())]).unwrap();
        let expected = Title {
            material: "Fixture.Card".into(),
            colour: [120, 110, 50, 160],
            size: 0.5,
            cinematics_ratio,
            at: [0.25, 0.75],
            style: Some(ERenderStyle::Alpha),
            alpha: 0.5,
        };
        assert_eq!(vm.screen_effects(player).effects, [CameraEffect::Title(expected)], "{command}");
    }
}
