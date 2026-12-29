use super::*;
use p2_assets::{Blending, ColorOperation};
use p2_particles::FluidSettings;
use p2_render::effects::animated_images::AnimatedImages;
use p2_render::world::level::switched_images;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

const PANEL: &str = "Pools.Panel";
const CHOICE: &str = "Pools.Choice";

fn pools(tag: &str) -> Game {
    let mut p = PackageBuilder::new("Pools");
    let [texture, shader, combiner, constant, switch] = ["Texture", "Shader", "Combiner", "ConstantColor", "MaterialSwitch"].map(|class| p.class(class, None));
    for (class, field) in [(shader, "Diffuse"), (shader, "Opacity"), (combiner, "Material1"), (combiner, "Material2"), (switch, "Material")] {
        p.property(class, field, PropertyType::Object, 0);
    }
    let color = p.struct_type("Color");
    for (owner, field) in [(color, "B"), (color, "G"), (color, "R"), (color, "A"), (texture, "Format"), (combiner, "CombineOperation")] {
        p.property(owner, field, PropertyType::Byte, 0);
    }
    p.property(constant, "Color", PropertyType::Struct(color), 0);
    let [water, mask] = [("Water", 90), ("Mask", 128)].map(|(name, value)| {
        let picture = p.texture(texture, name, vec![([2, 1], vec![value; 8])]);
        p.default_value(picture, "Format", DefaultValue::Byte(5));
        picture
    });
    let tint = p.object(constant, "Tint");
    p.default_value(tint, "Color", DefaultValue::Color([128, 255, 64, 255]));
    let product = p.object(combiner, "Product");
    p.default_value(product, "CombineOperation", DefaultValue::Byte(ColorOperation::Multiply as u8));
    let [panel, dry, choice] = [(shader, "Panel"), (shader, "Dry"), (switch, "Choice")].map(|(class, name)| p.object(class, name));
    for (object, field, input) in [
        (product, "Material1", tint), (product, "Material2", water), (panel, "Diffuse", product), (panel, "Opacity", mask),
        (dry, "Opacity", mask), (choice, "Material", water),
    ] {
        p.default_value(object, field, DefaultValue::Object(input));
    }
    let system = p.write_to_temp(&format!("{tag}/System")).unwrap();
    std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    Library::new(None).open(system.parent().unwrap(), "System/Pools.u").unwrap().0.clone()
}

fn fluid(object: u32, skin: Option<&str>) -> FluidActor {
    let surface = FluidSurface::new(FluidSettings::default(), Vector::ZERO, Vec::new(), 1);
    FluidActor { object: ObjectId(object), surface, skin: skin.map(str::to_owned), bounds: (Vector::ZERO, Vector::ZERO), show_box: false, hidden: false }
}

#[test]
fn fluids_share_the_pictures_and_stages_of_the_scene() {
    let mut game = pools("fluid-shared");
    let (mut meshes, mut images, mut bindposes) = (Assets::default(), Assets::default(), Assets::default());
    let mut pending = PendingAssets::new(&meshes, &images, &bindposes);
    let materials = MaterialCache::default();
    let (package, export) = game.export_by_path(PANEL).unwrap();
    let scene = materials.images(&mut game, &mut pending, package, export_reference(export)).unwrap();
    let stages = scene.stages.as_ref().unwrap();
    let drawn = with_images(vec![fluid(1, Some(PANEL)), fluid(2, Some(PANEL))], &mut game, &mut pending, &materials);
    assert_eq!(drawn.iter().map(|(fluid, _)| fluid.object).collect::<Vec<_>>(), [ObjectId(1), ObjectId(2)]);
    for (_, found) in &drawn {
        assert_eq!((&found.image, found.state.blending), (&scene.image, Some(Blending::Alpha)));
        assert!(Arc::ptr_eq(found.stages.as_ref().unwrap(), stages));
    }
    pending.insert(&mut meshes, &mut images, &mut bindposes, &mut AnimatedImages::default());
    assert!(images.get(&scene.image).is_some());
}

#[test]
fn a_switch_drawn_only_by_a_fluid_is_registered() {
    let mut game = pools("fluid-switch");
    let mut pending = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let materials = MaterialCache::default();
    assert_eq!(with_images(vec![fluid(1, Some(CHOICE))], &mut game, &mut pending, &materials).len(), 1);
    let switch = game.export_by_path(CHOICE).unwrap();
    let registered: Vec<_> = switched_images(&mut game, &materials).into_iter().map(|(switch, _)| switch).collect();
    assert_eq!(registered, [switch]);
}

#[test]
fn a_fluid_without_a_drawable_skin_is_left_out() {
    let mut game = pools("fluid-missing");
    let mut pending = PendingAssets::new(&Assets::default(), &Assets::default(), &Assets::default());
    let skins = [None, Some("Pools.Gone"), Some("Gone.Panel"), Some("Pools.Dry"), Some(PANEL)];
    let fluids = (0..).zip(skins).map(|(object, skin)| fluid(object, skin)).collect();
    let drawn = with_images(fluids, &mut game, &mut pending, &MaterialCache::default());
    assert_eq!(drawn.iter().map(|(fluid, _)| fluid.object).collect::<Vec<_>>(), [ObjectId(4)]);
}
