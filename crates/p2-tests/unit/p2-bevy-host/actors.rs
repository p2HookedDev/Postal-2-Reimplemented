use p2_assets::CombineOps;
use super::{CombinedSkin, EDrawType, Kind, LiquidRole, SkinMaterial, TintedSkin, Value, Vm, actor_look, classes, corona_actor, liquid_role, look_key, skin_material, sprite_actor, vertex_draw_gate_open};
use p2_test_package::{PackageBuilder, PropertyType};

#[test]
fn a_combiner_a_script_made_crosses_by_its_parts_and_a_package_skin_by_its_path() {
    let mut package = PackageBuilder::new("Fists");
    let combiner = package.class("Combiner", None);
    for (name, kind) in [("Material1", PropertyType::Object), ("Material2", PropertyType::Object), ("CombineOperation", PropertyType::Byte)] {
        package.property(combiner, name, kind, 0);
    }
    let dir = package.write_to_temp("run-time-combiner").expect("the package is written");
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
    loader.load("Fists").expect("the package loads");
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Fists", "Combiner").expect("the class is found");
    let made = vm.new_object(class, None);
    let (hands, blood) = (vm.stub("Skins.Hands", "Texture"), vm.stub("Skins.Blood", "Texture"));
    vm.store.set(made, classes::Combiner::Material1, Value::Object(Some(hands)));
    vm.store.set(made, classes::Combiner::Material2, Value::Object(Some(blood)));
    vm.store.set(made, classes::Combiner::CombineOperation, Value::Byte(2));

    let ops = CombineOps::of_script(2, 0, false, [false; 2]);
    let parts = CombinedSkin { material1: "Skins.Hands".into(), material2: "Skins.Blood".into(), mask: None, ops };
    let captured = vm.draw_skin(made);
    vm.store.set(made, classes::Combiner::Material2, Value::Object(Some(hands)));
    assert_eq!(skin_material(&vm, captured), SkinMaterial::Combined(parts.clone()));
    assert_ne!(skin_material(&vm, vm.draw_skin(made)), SkinMaterial::Combined(parts));
    assert_eq!(skin_material(&vm, vm.draw_skin(hands)), SkinMaterial::Path("Skins.Hands".into()));
}

#[test]
fn a_color_modifier_a_script_made_crosses_with_its_color_and_material() {
    let mut package = PackageBuilder::new("Ghost");
    let color = package.struct_type("Color");
    for member in ["B", "G", "R", "A"] {
        package.property(color, member, PropertyType::Byte, 0);
    }
    let modifier = package.class("Modifier", None);
    package.property(modifier, "Material", PropertyType::Object, 0);
    let tint = package.class("ColorModifier", Some(modifier));
    package.property(tint, "Color", PropertyType::Struct(color), 0);
    package.property(tint, "AlphaBlend", PropertyType::Bool, 0);
    let dir = package.write_to_temp("run-time-color-modifier").expect("the package is written");
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
    loader.load("Ghost").expect("the package loads");
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Ghost", "ColorModifier").expect("the class is found");
    let made = vm.new_object(class, None);
    let skin = vm.stub("Skins.Gary", "Texture");
    vm.store.set(made, classes::Modifier::Material, Value::Object(Some(skin)));
    vm.store.set(made, classes::ColorModifier::AlphaBlend, Value::Bool(true));

    let tinted = TintedSkin { material: "Skins.Gary".into(), color: [0; 4], two_sided: false, alpha_blend: true };
    let captured = vm.draw_skin(made);
    vm.store.set(made, classes::ColorModifier::AlphaBlend, Value::Bool(false));
    assert_eq!(skin_material(&vm, captured), SkinMaterial::Tinted(tinted.clone()));
    assert_ne!(skin_material(&vm, vm.draw_skin(made)), SkinMaterial::Tinted(tinted));
}

#[test]
fn a_corona_actor_draws_its_corona_without_a_light_type_and_never_its_sprite() {
    let mut package = PackageBuilder::new("Bulbs");
    let actor = package.class("Actor", None);
    for (name, kind) in [("DrawType", PropertyType::Byte), ("bCorona", PropertyType::Bool), ("Texture", PropertyType::Object)] {
        package.property(actor, name, kind, 0);
    }
    package.array_property(actor, "Skins", PropertyType::Object, 0);
    let dir = package.write_to_temp("corona-actor-sprite").expect("the package is written");
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).expect("the folder is read");
    loader.load("Bulbs").expect("the package loads");
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let class = vm.find_class("Bulbs", "Actor").expect("the class is found");
    let bulb = vm.new_object(class, None);
    let (icon, flare) = (vm.stub("Engine.S_Light", "Texture"), vm.stub("LensFlar.flare7", "Texture"));
    vm.store.set(bulb, classes::Actor::DrawType, Value::Byte(EDrawType::Sprite as u8));
    vm.store.set(bulb, classes::Actor::Texture, Value::Object(Some(icon)));
    vm.store.set(bulb, classes::Actor::Skins, Value::Array(vec![Value::Object(Some(flare))]));
    assert!(sprite_actor(&vm, bulb).is_some() && corona_actor(&vm, bulb).is_none());
    let plain_look = actor_look(&vm, bulb);

    vm.store.set(bulb, classes::Actor::bCorona, Value::Bool(true));
    assert!(sprite_actor(&vm, bulb).is_none());
    assert_eq!(corona_actor(&vm, bulb).map(|corona| corona.texture), Some("LensFlar.flare7".to_owned()));
    assert_ne!(actor_look(&vm, bulb), plain_look);
}

#[test]
fn each_fluid_class_draws_as_its_role() {
    let role = |ancestors: &[Kind]| liquid_role(|kind| ancestors.contains(&kind));
    assert_eq!(role(&[Kind::FluidPuddle]), Some(LiquidRole::Puddle));
    assert_eq!(role(&[Kind::FluidTrail]), Some(LiquidRole::Trail));
    assert_eq!(role(&[Kind::FluidFlowTrail, Kind::FluidTrail]), Some(LiquidRole::Flow));
    assert_eq!(role(&[Kind::FluidDripTrail]), Some(LiquidRole::Trail));
    assert_eq!(role(&[Kind::FluidDripFeeder, Kind::FluidFeeder]), Some(LiquidRole::Drip));
    assert_eq!(role(&[Kind::FluidFeeder]), Some(LiquidRole::Stream));
    assert_eq!(role(&[Kind::FluidSplashEmitter]), Some(LiquidRole::Splash));
    assert_eq!(role(&[Kind::Emitter]), None);
}

#[test]
fn a_vertex_mesh_draws_with_a_texture_or_either_environment_map_and_not_without() {
    let set = Some(p2_unreal::ObjectId::from_index(3));
    assert!(!vertex_draw_gate_open(None, [None, None]));
    assert!(vertex_draw_gate_open(set, [None, None]));
    assert!(vertex_draw_gate_open(None, [set, None]));
    assert!(vertex_draw_gate_open(None, [None, set]));
}

#[test]
fn look_key_changes_with_what_the_model_is_built_from() {
    let body = [Some(1u32), None, Some(10), Some(11)];
    let key = look_key(body, 2, false);
    assert_eq!(key, look_key(body, 2, false));
    assert_ne!(key, look_key([Some(1u32), None, Some(12), Some(11)], 2, false));
    assert_ne!(key, look_key([Some(2u32), None, Some(10), Some(11)], 2, false));
    assert_ne!(key, look_key([Some(1u32), None, Some(10)], 2, false));
    assert_ne!(key, look_key(body, 2, true));
}
