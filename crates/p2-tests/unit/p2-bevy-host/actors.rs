use p2_assets::CombineOps;
use super::{CombinedSkin, EDrawType, Kind, LiquidRole, ObjectId, SkinMaterial, TintedSkin, Value, Vm, actor_look, classes, corona_actor, emitter_actor, liquid_role, look_key, skin_material, sprite_actor, vertex_draw_gate_open};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType, Script, token::Token};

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

const STORED: [u8; 4] = [200, 100, 50, 128];
const PAINTED: [u8; 4] = [10, 20, 30, 40];
const FADE: &str = "Paint.Fade";
const FLAT: &str = "Paint.Flat";
const PANEL: &str = "Paint.Panel";

struct Paint {
    vm: Vm<std::sync::Arc<p2_package::Loader>>,
    actor: ObjectId,
    exports: [i32; 5],
}

impl Paint {
    fn new(tag: &str) -> Self {
        let mut package = PackageBuilder::new("Paint");
        let color = package.struct_type("Color");
        for member in ["B", "G", "R", "A"] {
            package.property(color, member, PropertyType::Byte, 0);
        }
        let texture = package.class("Texture", None);
        let modifier = package.class("Modifier", None);
        package.property(modifier, "Material", PropertyType::Object, 0);
        let tint = package.class("ColorModifier", Some(modifier));
        let constant = package.class("ConstantColor", None);
        for class in [tint, constant] {
            package.property(class, "Color", PropertyType::Struct(color), 0);
        }
        for flag in ["RenderTwoSided", "AlphaBlend"] {
            package.property(tint, flag, PropertyType::Bool, 0);
        }
        let actor = package.class("Actor", None);
        package.property(actor, "DrawType", PropertyType::Byte, 0);
        package.array_property(actor, "Skins", PropertyType::Object, 0);
        let panel = package.object(texture, "Panel");
        let absent = package.import("Absent", ("Paint", "Texture"), "Gone");
        let exports = [(tint, "Fade"), (constant, "Flat"), (tint, "Over"), (tint, "Lost"), (tint, "Bare")].map(|(class, name)| package.object(class, name));
        let [fade, flat, over, lost, _] = exports;
        for object in exports {
            package.default_value(object, "Color", DefaultValue::Color(STORED));
        }
        for (object, material) in [(fade, panel), (over, flat), (lost, absent)] {
            package.default_value(object, "Material", DefaultValue::Object(material));
        }
        package.default_value(fade, "AlphaBlend", DefaultValue::Bool(true));
        let dir = package.write_to_temp(tag).unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load("Paint").unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Paint", "Actor").unwrap();
        let actor = vm.new_object(class, None);
        Self { vm, actor, exports }
    }

    fn load(&mut self) -> [ObjectId; 5] {
        let package = self.vm.loader().loaded_id("Paint").unwrap();
        self.exports.map(|export| self.vm.load_object(package, export as usize - 1).unwrap())
    }

    fn make(&mut self, class: &str) -> ObjectId {
        let class = self.vm.find_class("Paint", class).unwrap();
        self.vm.new_object(class, None)
    }

    fn color(&mut self, object: ObjectId, color: [u8; 4]) {
        assert!(self.vm.store.set(object, "Color", color_value(color)));
    }

    fn cover(&mut self, modifier: ObjectId, material: ObjectId) {
        assert!(self.vm.store.set(modifier, classes::Modifier::Material, Value::Object(Some(material))));
    }

    fn drawn(&mut self, skin: ObjectId) -> (SkinMaterial, u64) {
        assert!(self.vm.store.set(self.actor, classes::Actor::Skins, Value::Array(vec![Value::Object(Some(skin))])));
        let (vm, actor) = (&self.vm, self.actor);
        vm.store.reading_drawn(|| (skin_material(vm, vm.draw_skin(skin)), actor_look(vm, actor)))
    }
}

fn color_value([r, g, b, a]: [u8; 4]) -> Value {
    Value::Struct([b, g, r, a].map(Value::Byte).to_vec())
}

fn path(path: &str) -> SkinMaterial {
    SkinMaterial::Path(path.to_owned())
}

fn over(outer: [u8; 4], inner: [u8; 4]) -> [u8; 4] {
    std::array::from_fn(|i| p2_math::mul_byte_round(outer[i], inner[i]))
}

#[test]
fn a_packaged_color_modifier_draws_by_its_path_until_a_script_changes_it() {
    let mut paint = Paint::new("packaged-color-modifier");
    let stub = paint.vm.stub(FADE, "ColorModifier");
    assert_eq!(paint.drawn(stub).0, path(FADE));
    let [fade, ..] = paint.load();
    assert_eq!(fade, stub);
    let loaded = paint.drawn(fade);
    assert_eq!(loaded.0, path(FADE));

    let other = paint.vm.stub("Skins.Other", "Texture");
    let stored = TintedSkin { material: PANEL.into(), color: STORED, two_sided: false, alpha_blend: true };
    for (field, value, expected) in [
        (classes::ColorModifier::Color.erase(), color_value(PAINTED), TintedSkin { color: PAINTED, ..stored.clone() }),
        (classes::ColorModifier::RenderTwoSided.erase(), Value::Bool(true), TintedSkin { two_sided: true, ..stored.clone() }),
        (classes::ColorModifier::AlphaBlend.erase(), Value::Bool(false), TintedSkin { alpha_blend: false, ..stored.clone() }),
        (classes::Modifier::Material.erase(), Value::Object(Some(other)), TintedSkin { material: "Skins.Other".into(), ..stored }),
    ] {
        let before = paint.vm.store.get(fade, field).unwrap();
        assert!(paint.vm.store.set(fade, field, value));
        let (skin, look) = paint.drawn(fade);
        assert_eq!(skin, SkinMaterial::Tinted(expected), "{field:?}");
        assert_ne!(look, loaded.1, "{field:?}");
        assert!(paint.vm.store.set(fade, field, before));
        assert_eq!(paint.drawn(fade), loaded, "{field:?}");
    }
}

#[test]
fn a_material_a_script_made_never_passes_for_a_missing_stored_one() {
    let mut paint = Paint::new("made-inner-material");
    let [.., lost, bare] = paint.load();
    let made = paint.make("ConstantColor");
    paint.color(made, PAINTED);
    for (modifier, own) in [(lost, "Paint.Lost"), (bare, "Paint.Bare")] {
        assert_eq!(paint.vm.store.get(modifier, classes::Modifier::Material), Some(Value::Object(None)));
        let stored = paint.drawn(modifier);
        assert_eq!(stored.0, path(own));
        paint.cover(modifier, made);
        let covered = paint.drawn(modifier);
        assert_eq!(covered.0, SkinMaterial::Constant { color: over(STORED, PAINTED), two_sided: false, alpha_blend: false });
        assert_ne!(covered.1, stored.1);
    }
}

#[test]
fn a_constant_color_draws_its_live_color_with_or_without_a_path() {
    let constant = |color| SkinMaterial::Constant { color, two_sided: false, alpha_blend: false };
    let mut paint = Paint::new("live-constant-color");
    let [_, flat, ..] = paint.load();
    let made = paint.make("ConstantColor");
    let stored = paint.drawn(flat);
    assert_eq!(stored.0, path(FLAT));
    for skin in [flat, made] {
        paint.color(skin, PAINTED);
        let painted = paint.drawn(skin);
        assert_eq!(painted.0, constant(PAINTED));
        paint.color(skin, [1, 2, 3, 4]);
        let next = paint.drawn(skin);
        assert_eq!(next.0, constant([1, 2, 3, 4]));
        assert_ne!(next.1, painted.1);
    }
    paint.color(flat, STORED);
    assert_eq!(paint.drawn(flat), stored);
}

#[test]
fn the_last_color_modifier_tints_the_source_and_an_undrawable_material_keeps_the_path() {
    let mut paint = Paint::new("stacked-color-materials");
    let [fade, flat, cover, ..] = paint.load();
    let packaged = paint.drawn(cover);
    assert_eq!(packaged.0, path("Paint.Over"));
    paint.color(flat, PAINTED);
    let painted = paint.drawn(cover);
    assert_eq!(painted.0, SkinMaterial::Constant { color: over(STORED, PAINTED), two_sided: false, alpha_blend: false });
    assert_ne!(painted.1, packaged.1);

    let made = paint.make("ColorModifier");
    paint.color(made, PAINTED);
    paint.cover(made, fade);
    let tinted = TintedSkin { material: PANEL.into(), color: STORED, two_sided: false, alpha_blend: true };
    assert_eq!(paint.drawn(made).0, SkinMaterial::Tinted(tinted));

    let unknown = paint.make("Texture");
    paint.cover(fade, unknown);
    assert_eq!(paint.drawn(fade).0, path(FADE));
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
    let set = Some(ObjectId::from_index(3));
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

#[test]
fn a_pours_reference_width_comes_from_the_inherited_class_template_before_the_changed_child() {
    let mut package = PackageBuilder::new("Fixture");
    let range = package.struct_type("Range");
    for name in ["Min", "Max"] {
        package.property(range, name, PropertyType::Float, 0);
    }
    let size = package.struct_type("RangeVector");
    for name in ["X", "Y", "Z"] {
        package.property(size, name, PropertyType::Struct(range), 0);
    }
    let base = package.class("Actor", None);
    let emitter = package.class("Emitter", Some(base));
    let children = package.array_property(emitter, "Emitters", PropertyType::Object, 0);
    let template = package.property(emitter, "Template", PropertyType::Object, 0);
    let set_default = package.function(emitter, "SetDefault", p2_script::flags::FUNC_EVENT);
    package.script(set_default, Script::new()
        .token(Token::Let).token(Token::DynArrayElement).token(Token::IntZero).token(Token::DefaultVariable).object(children)
        .token(Token::InstanceVariable).object(template).return_void());
    for (name, inherited) in [("FluidFeeder", "ModStream"), ("FluidDripFeeder", "ModDrip")] {
        let class = package.class(name, Some(emitter));
        package.class(inherited, Some(class));
    }
    let particles = package.class("ParticleEmitter", None);
    package.property(particles, "StartSizeRange", PropertyType::Struct(size), 0);
    let dir = package.write_to_temp("pour-reference-width").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load("Fixture").unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let make = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, name| {
        let class = vm.find_class("Fixture", name).unwrap();
        vm.new_object(class, None)
    };
    let resize = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, child, width| {
        let size = Value::Struct(vec![Value::Struct(vec![Value::Float(width); 2]); 3]);
        assert!(vm.store.set(child, classes::ParticleEmitter::StartSizeRange, size));
    };
    let born = |vm: &mut Vm<std::sync::Arc<p2_package::Loader>>, actor, children: &[Option<ObjectId>]| {
        assert!(vm.store.set(actor, classes::Emitter::Emitters, Value::Array(children.iter().copied().map(Value::Object).collect())));
        emitter_actor(vm, actor).unwrap().reference_width
    };
    let [template, changed, spray] = [2.0, 8.0, 5.0].map(|width| {
        let child = make(&mut vm, "ParticleEmitter");
        resize(&mut vm, child, width);
        child
    });
    for (class, inherited) in [("FluidFeeder", "ModStream"), ("FluidDripFeeder", "ModDrip")] {
        let actor = make(&mut vm, class);
        assert_eq!(born(&mut vm, actor, &[Some(changed), Some(spray)]), Some(8.0), "{class}: no template");
        assert_eq!(born(&mut vm, actor, &[None, Some(spray)]), None, "{class}: a later child is not the pour");
        assert!(vm.store.set(actor, "Template", Value::Object(Some(template))));
        vm.event(actor, "SetDefault", []).unwrap();
        let actor = make(&mut vm, inherited);
        assert_eq!(vm.store.objects_of(actor, classes::Emitter::Emitters).collect::<Vec<_>>(), [Some(template)]);
        assert_eq!(born(&mut vm, actor, &[Some(changed), Some(spray)]), Some(2.0), "{inherited}");
        assert_eq!(born(&mut vm, actor, &[None, Some(spray)]), Some(2.0), "{inherited}: first child missing");
        for unusable in [0.0, f32::NAN, f32::INFINITY] {
            resize(&mut vm, template, unusable);
            assert_eq!(born(&mut vm, actor, &[Some(changed)]), Some(8.0), "{inherited}: template width {unusable}");
        }
        resize(&mut vm, template, 2.0);
    }
    let smoke = make(&mut vm, "Emitter");
    assert_eq!(born(&mut vm, smoke, &[Some(changed)]), None);
}
