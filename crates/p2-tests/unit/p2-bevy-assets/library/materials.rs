use super::*;
use p2_assets::{AlphaOperation, ColorOperation, FrameBufferBlending};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

#[test]
fn a_cube_on_either_side_leaves_the_other_side_as_the_base() {
    let is_cube = |side: &&str| *side == "cube";
    assert_eq!(split_by_cube(["cube", "base"], is_cube), Ok(["cube", "base"]));
    assert_eq!(split_by_cube(["base", "cube"], is_cube), Ok(["cube", "base"]));
    assert_eq!(split_by_cube(["base", "color"], is_cube), Err(["base", "color"]));
}

fn walking(walks: &[usize]) -> impl FnMut(usize) -> Result<usize, Option<usize>> + '_ {
    const FALLBACKS: [Option<usize>; 4] = [None, Some(2), Some(3), None];
    move |at| if walks.contains(&at) { Ok(at) } else { Err(FALLBACKS[at]) }
}

#[test]
fn a_failed_material_draws_its_first_fallback_that_walks() {
    assert_eq!(first_drawn(Some(1), walking(&[1, 3])), Some(1));
    assert_eq!(first_drawn(Some(1), walking(&[3])), Some(3));
    assert_eq!(first_drawn(Some(1), walking(&[])), None);
    assert_eq!(first_drawn(None, walking(&[1])), None);
}

#[test]
fn a_fallback_cycle_ends() {
    assert_eq!(first_drawn(Some(0), |at: usize| Err::<(), _>(Some(1 - at))), None);
}

#[test]
fn a_specular_tint_dims_the_cube_and_keeps_alpha() {
    let mut texels = [[255, 255, 255, 200], [100, 200, 0, 7]];
    tint_texels(&mut texels, [47, 47, 0, 255]);
    assert_eq!(texels, [[47, 47, 0, 200], [18, 37, 0, 7]]);
}

const BASE: [u8; 2] = [250, 251];
const OWN: [u8; 2] = [10, 200];
const FIRST: [u8; 2] = [40, 90];
const SECOND: [u8; 2] = [70, 120];

struct Paint {
    name: &'static str,
    package: PackageBuilder,
    texture: i32,
    shader: i32,
    modifier: i32,
    blend: i32,
    combiner: i32,
    constant: i32,
}

impl Paint {
    fn new(name: &'static str) -> Self {
        let mut package = PackageBuilder::new(name);
        let [texture, shader, modifier, blend, combiner, constant] = ["Texture", "Shader", "OpacityModifier", "FinalBlend", "Combiner", "ConstantColor"].map(|class| package.class(class, None));
        for (class, property) in [
            (shader, "Diffuse"), (shader, "Opacity"), (modifier, "Material"), (modifier, "Opacity"),
            (blend, "Material"), (combiner, "Material1"), (combiner, "Material2"), (combiner, "Mask"),
        ] {
            package.property(class, property, PropertyType::Object, 0);
        }
        let color = package.struct_type("Color");
        for (owner, property) in [
            (color, "B"), (color, "G"), (color, "R"), (color, "A"),
            (texture, "Format"), (blend, "FrameBufferBlending"), (combiner, "CombineOperation"), (combiner, "AlphaOperation"),
        ] {
            package.property(owner, property, PropertyType::Byte, 0);
        }
        package.property(constant, "Color", PropertyType::Struct(color), 0);
        package.property(modifier, "bOverrideTexModifier", PropertyType::Bool, 0);
        Self { name, package, texture, shader, modifier, blend, combiner, constant }
    }

    fn texture(&mut self, name: &str, alphas: [u8; 2]) -> i32 {
        self.picture(name, [2, 1], &alphas.map(|alpha| [9, 9, 9, alpha]))
    }

    fn picture(&mut self, name: &str, size: [u32; 2], bgra: &[[u8; 4]]) -> i32 {
        let texture = self.package.texture(self.texture, name, vec![(size, bgra.concat())]);
        self.package.default_value(texture, "Format", DefaultValue::Byte(5));
        texture
    }

    fn sum(&mut self, sides: [i32; 2], alpha: AlphaOperation) -> i32 {
        let [first, second] = sides;
        let combiner = self.object(self.combiner, "Drawn", [("Material1", first), ("Material2", second)]);
        self.package.default_value(combiner, "CombineOperation", DefaultValue::Byte(ColorOperation::Add as u8));
        self.package.default_value(combiner, "AlphaOperation", DefaultValue::Byte(alpha as u8));
        combiner
    }

    fn object(&mut self, class: i32, name: &str, links: [(&str, i32); 2]) -> i32 {
        let object = self.package.object(class, name);
        for (property, target) in links {
            self.package.default_value(object, property, DefaultValue::Object(target));
        }
        object
    }

    fn shader(&mut self, name: &str, diffuse: i32, opacity: i32) -> i32 {
        self.object(self.shader, name, [("Diffuse", diffuse), ("Opacity", opacity)])
    }

    fn modifier(&mut self, name: &str, opacity: i32, material: i32) -> i32 {
        self.object(self.modifier, name, [("Opacity", opacity), ("Material", material)])
    }

    fn blended(&mut self, blending: FrameBufferBlending, material: i32) -> i32 {
        let object = self.package.object(self.blend, "Drawn");
        self.package.default_value(object, "Material", DefaultValue::Object(material));
        self.package.default_value(object, "FrameBufferBlending", DefaultValue::Byte(blending.byte()));
        object
    }
}

fn open(folder: &str, packages: &[&Paint]) -> (Game, PackageId) {
    let folder = format!("{folder}/System");
    let systems: Vec<_> = packages.iter().map(|paint| paint.package.write_to_temp(&folder).unwrap()).collect();
    std::fs::write(systems[0].join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
    let mut library = Library::new(None);
    let (game, id) = library.open(systems[0].parent().unwrap(), &format!("System/{}.u", packages[0].name)).unwrap();
    (game.clone(), id)
}

fn drawn(game: &mut Game, id: PackageId, material: i32) -> ([u8; 2], TextureSource, RenderState) {
    let (source, state) = game.material_source(id, material).unwrap();
    let texels = game.source_layers(source, TextureDecode::Keep).unwrap().picture.into_first_frame().data.unwrap();
    ([texels[3], texels[7]], source, state)
}

#[test]
fn the_innermost_opacity_modifier_replaces_the_opacity_of_a_shader_only() {
    let mut p = Paint::new("Paint");
    let [base, own, first, second] = [BASE, OWN, FIRST, SECOND].map(|alphas| p.texture("Drawn", alphas));
    let (panel, bare) = (p.shader("Drawn", base, own), p.shader("Drawn", base, 0));
    let (over_second, over_none) = (p.modifier("Drawn", second, panel), p.modifier("Drawn", 0, panel));
    let translucent = (Some(Blending::Alpha), Some(false));
    let opaque = (Some(Blending::Opaque), Some(true));
    let cases = [
        (panel, OWN, Some(own), translucent),
        (p.modifier("Drawn", first, panel), FIRST, Some(first), translucent),
        (p.modifier("Drawn", first, bare), FIRST, Some(first), translucent),
        (over_none, BASE, None, opaque),
        (p.modifier("Drawn", base, panel), BASE, None, translucent),
        (p.modifier("Drawn", first, over_second), SECOND, Some(second), translucent),
        (p.modifier("Drawn", first, over_none), BASE, None, opaque),
        (p.modifier("Drawn", 0, over_second), SECOND, Some(second), translucent),
        (p.modifier("Drawn", first, base), BASE, None, (Some(Blending::Opaque), None)),
    ];
    let (mut game, id) = open("opacity-modifier", &[&p]);
    for (case, (material, alphas, opacity, (blending, static_light_1x))) in cases.into_iter().enumerate() {
        let (drawn_alphas, source, state) = drawn(&mut game, id, material);
        assert_eq!(drawn_alphas, alphas, "case {case}");
        assert_eq!(source.opacity, opacity.and_then(export_index).map(|export| Opacity::Texture((id, export))), "case {case}");
        assert_eq!((state.opacity, state.blending, state.static_light_1x), (opacity, blending, static_light_1x), "case {case}");
    }
}

#[test]
fn a_final_blend_keeps_its_pass_around_a_replaced_opacity() {
    let mut p = Paint::new("Paint");
    let [base, own, first] = [BASE, OWN, FIRST].map(|alphas| p.texture("Drawn", alphas));
    let panel = p.shader("Drawn", base, own);
    let (replaced, cleared) = (p.modifier("Drawn", first, panel), p.modifier("Drawn", 0, panel));
    let inner_blend = p.blended(FrameBufferBlending::Translucent, panel);
    let cases = [
        (p.blended(FrameBufferBlending::Translucent, replaced), FIRST, Blending::Additive),
        (p.modifier("Drawn", first, inner_blend), FIRST, Blending::Additive),
        (p.blended(FrameBufferBlending::Overwrite, replaced), FIRST, Blending::Opaque),
        (p.blended(FrameBufferBlending::AlphaBlend, cleared), BASE, Blending::Alpha),
    ];
    let (mut game, id) = open("opacity-final-blend", &[&p]);
    for (case, (material, alphas, blending)) in cases.into_iter().enumerate() {
        let (drawn_alphas, _, state) = drawn(&mut game, id, material);
        assert_eq!((drawn_alphas, state.blending), (alphas, Some(blending)), "case {case}");
    }
}

#[test]
fn an_opacity_modifier_stays_in_its_own_branch() {
    let mut p = Paint::new("Paint");
    let [base, own, first] = [BASE, OWN, FIRST].map(|alphas| p.texture("Drawn", alphas));
    let (panel, bare) = (p.shader("Drawn", base, own), p.shader("Drawn", base, 0));
    let mixed = p.object(p.combiner, "Drawn", [("Material1", panel), ("Material2", base)]);
    let above_mixed = p.modifier("Drawn", first, mixed);
    let below = p.modifier("Drawn", first, base);
    let around = p.shader("Drawn", below, 0);
    let nested = p.shader("Drawn", panel, own);
    let cleared = p.modifier("Drawn", 0, nested);
    let (mut game, id) = open("opacity-branches", &[&p]);
    for (modified, plain) in [(above_mixed, mixed), (around, bare)] {
        let plain = game.material_source(id, plain);
        assert!(plain.is_some());
        assert_eq!(game.material_source(id, modified), plain);
    }
    let (alphas, _, state) = drawn(&mut game, id, cleared);
    assert_eq!((alphas, state.opacity, state.blending), (BASE, None, Some(Blending::Opaque)));
}

#[test]
fn an_opacity_replaces_the_alpha_of_a_combined_picture_before_its_mips() {
    let mut p = Paint::new("Paint");
    let left = p.picture("Drawn", [2, 2], &[[30, 20, 10, 255]; 4]);
    let right = p.picture("Drawn", [1, 1], &[[3, 2, 1, 128]]);
    let wide = p.picture("Drawn", [4, 1], &[10, 99, 200, 99].map(|alpha| [7, 7, 7, alpha]));
    let dim = p.picture("Drawn", [1, 1], &[[7, 7, 7, 50]]);
    let unreadable = p.package.texture(p.texture, "Drawn", vec![([1, 1], vec![0])]);
    let constant = p.package.object(p.constant, "Drawn");
    p.package.default_value(constant, "Color", DefaultValue::Color([1, 2, 3, 77]));

    let mixed = p.sum([left, right], AlphaOperation::Multiply);
    let masked = p.sum([left, right], AlphaOperation::Mask);
    p.package.default_value(masked, "Mask", DefaultValue::Object(dim));
    let own = p.shader("Drawn", mixed, wide);
    let bare = p.shader("Drawn", mixed, 0);
    let translucent = p.shader("Drawn", left, wide);
    let around_translucent = p.sum([translucent, right], AlphaOperation::Multiply);
    let (same_opacity, no_opacity) = (p.shader("Drawn", around_translucent, wide), p.shader("Drawn", around_translucent, 0));

    let (plain, replaced, flat) = ([128u8; 5], [10, 200, 10, 200, 105], [77; 5]);
    let cases = [
        (mixed, plain),
        (bare, plain),
        (p.shader("Drawn", mixed, mixed), plain),
        (p.modifier("Drawn", 0, own), plain),
        (p.shader("Drawn", mixed, unreadable), plain),
        (own, replaced),
        (p.modifier("Drawn", wide, bare), replaced),
        (p.shader("Drawn", mixed, constant), flat),
        (p.modifier("Drawn", constant, own), flat),
        (masked, [50; 5]),
        (p.shader("Drawn", masked, constant), flat),
        (around_translucent, plain),
        (p.shader("Drawn", around_translucent, constant), flat),
        (same_opacity, replaced),
        (p.modifier("Drawn", wide, no_opacity), replaced),
        (p.modifier("Drawn", 0, same_opacity), plain),
        (no_opacity, plain),
    ];
    let (mut game, id) = open("opacity-combined", &[&p]);
    for (case, (material, alphas)) in cases.into_iter().enumerate() {
        let (source, _) = game.material_source(id, material).unwrap();
        let image = game.source_layers(source, TextureDecode::Keep).unwrap().picture.into_first_frame();
        assert_eq!((image.width(), image.height(), image.texture_descriptor.mip_level_count), (2, 2, 2), "case {case}");
        assert_eq!(image.data.unwrap(), alphas.map(|alpha| [11, 22, 33, alpha]).concat(), "case {case}");
    }
}

#[test]
fn only_the_outermost_shader_gives_a_material_its_opacity() {
    let mut p = Paint::new("Paint");
    let [base, own, first] = [BASE, OWN, FIRST].map(|alphas| p.texture("Drawn", alphas));
    let panel = p.shader("Drawn", base, own);
    let mixed = p.sum([panel, base], AlphaOperation::Material1);
    let opaque = p.sum([base, base], AlphaOperation::Material1);
    let around_mixed = p.shader("Drawn", mixed, 0);
    let cases = [
        (mixed, BASE, None, Blending::Opaque),
        (around_mixed, BASE, None, Blending::Opaque),
        (p.shader("Drawn", around_mixed, own), OWN, Some(own), Blending::Alpha),
        (p.shader("Drawn", mixed, own), OWN, Some(own), Blending::Alpha),
        (p.modifier("Drawn", own, around_mixed), OWN, Some(own), Blending::Alpha),
        (p.shader("Drawn", panel, 0), BASE, None, Blending::Opaque),
        (p.shader("Drawn", panel, first), FIRST, Some(first), Blending::Alpha),
        (p.shader("Drawn", panel, own), OWN, Some(own), Blending::Alpha),
    ];
    let (mut game, id) = open("opacity-outermost", &[&p]);
    for (case, (material, alphas, opacity, blending)) in cases.into_iter().enumerate() {
        let (drawn_alphas, source, state) = drawn(&mut game, id, material);
        assert_eq!((drawn_alphas, state.opacity, state.blending), (alphas, opacity, Some(blending)), "case {case}");
        assert_eq!(source.opacity, opacity.and_then(export_index).map(|export| Opacity::Texture((id, export))), "case {case}");
    }
    let mut sources = [mixed, opaque].map(|material| game.material_source(id, material).unwrap().0);
    assert_eq!(sources.map(|source| (source.combine.is_some(), source.stages.is_some())), [(true, false), (true, true)]);
    for source in &mut sources {
        source.stages = None;
    }
    assert_eq!(sources[0], sources[1]);
}

#[test]
fn the_innermost_opacity_modifier_also_sets_the_coordinate_flag() {
    let mut p = Paint::new("Paint");
    let [base, first] = [BASE, FIRST].map(|alphas| p.texture("Drawn", alphas));
    let panel = p.shader("Drawn", base, 0);
    let roots = [[false, true], [true, false]].map(|[outer, inner]| {
        [inner, outer].into_iter().fold(panel, |below, own_coords| {
            let modifier = p.modifier("Drawn", first, below);
            p.package.default_value(modifier, "bOverrideTexModifier", DefaultValue::Bool(own_coords));
            modifier
        })
    });
    let (mut game, id) = open("opacity-coordinates", &[&p]);
    for (root, own_coords) in roots.into_iter().zip([true, false]) {
        let (alphas, _, state) = drawn(&mut game, id, root);
        assert_eq!((alphas, state.opacity_override.map(|held| held.own_coords)), (FIRST, Some(own_coords)));
    }
}

#[test]
fn a_replaced_opacity_keeps_its_package_across_an_import() {
    let mut inner = Paint::new("Inner");
    let (base, own) = (inner.texture("Base", BASE), inner.texture("Own", OWN));
    inner.shader("Panel", base, own);
    let bare = inner.shader("Bare", base, 0);
    inner.modifier("Fade", own, bare);

    let mut outer = Paint::new("Outer");
    let (first, second) = (outer.texture("First", FIRST), outer.texture("Second", SECOND));
    assert_eq!((first, second), (base, own));
    let [far_base, panel, fade] = [("Texture", "Base"), ("Shader", "Panel"), ("OpacityModifier", "Fade")].map(|(class, name)| outer.package.import("Inner", ("Inner", class), name));
    let materials = [(first, panel), (second, panel), (far_base, panel), (0, panel), (second, fade)].map(|(opacity, material)| outer.modifier("Drawn", opacity, material));

    let (mut game, id) = open("opacity-packages", &[&outer, &inner]);
    let (inner_id, _) = game.export_by_path("Inner.Panel").unwrap();
    let cases = [
        (FIRST, Some((id, first)), Blending::Alpha),
        (SECOND, Some((id, second)), Blending::Alpha),
        (BASE, None, Blending::Alpha),
        (BASE, None, Blending::Opaque),
        (OWN, Some((inner_id, own)), Blending::Alpha),
    ];
    for (case, (material, (alphas, opacity, blending))) in materials.into_iter().zip(cases).enumerate() {
        let (drawn_alphas, source, state) = drawn(&mut game, id, material);
        assert_eq!((drawn_alphas, state.blending), (alphas, Some(blending)), "case {case}");
        assert_eq!(source.opacity, opacity.map(|(package, reference)| Opacity::Texture((package, export_index(reference).unwrap()))), "case {case}");
        assert_eq!(state.opacity.is_some(), opacity.is_some(), "case {case}");
    }
}
