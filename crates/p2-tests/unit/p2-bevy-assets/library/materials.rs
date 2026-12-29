use super::*;
use p2_assets::combiner::Source;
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
    color: i32,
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
        Self { name, package, texture, shader, modifier, blend, combiner, constant, color }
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

    fn object<const N: usize>(&mut self, class: i32, name: &str, links: [(&str, i32); N]) -> i32 {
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

    fn mover(&mut self, class: &str) -> i32 {
        let class = self.package.class(class, None);
        self.package.property(class, "Material", PropertyType::Object, 0);
        self.package.property(class, "TexCoordSource", PropertyType::Byte, 0);
        for field in ["PanRate", "UScale", "VScale"] {
            self.package.property(class, field, PropertyType::Float, 0);
        }
        self.package.property(class, "TexCoordProjected", PropertyType::Bool, 0);
        self.package.int_property(class, "SourceChannel", 0);
        class
    }

    fn moved<const N: usize>(&mut self, class: i32, material: i32, values: [(&str, f32); N]) -> i32 {
        let object = self.object(class, "Drawn", [("Material", material)]);
        self.package.default_value(object, "TexCoordSource", DefaultValue::Byte(NO_SOURCE));
        for (property, value) in values {
            self.package.default_value(object, property, DefaultValue::Float(value));
        }
        object
    }

    fn on_stream(&mut self, class: i32, stream: i32, material: i32) -> i32 {
        let object = self.moved(class, material, []);
        self.package.default_int(object, "SourceChannel", stream);
        object
    }
}

const NO_SOURCE: u8 = 13;
const PAN: [(&str, f32); 1] = [("PanRate", 0.25)];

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
        assert_eq!((state.opacity.map(|layer| layer.material), state.blending, state.static_light_1x), (opacity, blending, static_light_1x), "case {case}");
    }
}

#[test]
fn an_opacity_texture_supplies_the_pixels_of_a_solid_or_fading_shader() {
    let mut p = Paint::new("Flat");
    let base = p.package.object(p.constant, "Black");
    let mask = p.picture("Half", [2, 2], &[0, 40, 100, 220].map(|a| [90, 42, 13, a]));
    let panel = p.shader("Fog", base, mask);
    let bare = p.shader("Bare", base, 0);
    let replaced = p.modifier("Replaced", mask, bare);
    let cleared = p.modifier("Cleared", 0, panel);
    let same = p.shader("Same", base, base);
    let vertex = p.package.class("VertexColor", None);
    let vertices = p.package.object(vertex, "Vertices");
    let per_vertex = p.shader("PerVertex", vertices, mask);
    let alpha = p.package.object(p.constant, "Alpha");
    p.package.default_value(alpha, "Color", DefaultValue::Color([9, 8, 7, 80]));
    let flat = p.shader("FlatMask", vertices, alpha);
    let fade = p.package.class("FadeColor", None);
    for field in ["Color1", "Color2"] {
        p.package.property(fade, field, PropertyType::Struct(p.color), 0);
    }
    p.package.property(fade, "FadePeriod", PropertyType::Float, 0);
    let changing = p.package.object(fade, "Changing");
    p.package.default_value(changing, "Color1", DefaultValue::Color([40, 0, 0, 0]));
    p.package.default_value(changing, "Color2", DefaultValue::Color([0, 90, 0, 99]));
    p.package.default_value(changing, "FadePeriod", DefaultValue::Float(1.0));
    let fading = p.shader("Fading", changing, mask);
    let modifier = p.package.class("ColorModifier", None);
    p.package.property(modifier, "Material", PropertyType::Object, 0);
    p.package.property(modifier, "Color", PropertyType::Struct(p.color), 0);
    let tinted = p.object(modifier, "Tinted", [("Material", fading)]);
    p.package.default_value(tinted, "Color", DefaultValue::Color([255, 255, 255, 120]));
    let (mut game, id) = open("solid-opacity", &[&p]);

    for material in [panel, replaced, per_vertex, fading, tinted] {
        let (source, state) = game.material_source(id, material).unwrap();
        assert_eq!(source.opacity, Some(Opacity::Texture((id, export_index(mask).unwrap()))));
        let image = game.source_layers(source, TextureDecode::Keep).unwrap().picture.into_first_frame();
        assert_eq!((image.width(), image.height(), image.texture_descriptor.mip_level_count), (2, 2, 2));
        let bytes = image.data.unwrap();
        assert_eq!(bytes, [0, 40, 100, 220, 90].map(|a| [255, 255, 255, a]).concat());
        if material == fading || material == tinted {
            let fade = state.fade.unwrap();
            let alpha = if material == tinted { 120 } else { 255 };
            assert_eq!(state.color, Some([40, 0, 0, alpha]));
            assert_eq!(fade.color(0.0), [40, 0, 0, alpha]);
            assert_eq!(fade.color(1.0), [0, 90, 0, alpha]);
        } else if material != per_vertex {
            assert_eq!(state.color, Some([0, 0, 0, 255]));
        }
    }
    let (source, _) = game.material_source(id, flat).unwrap();
    let pixel = game.source_layers(source, TextureDecode::Keep).unwrap().picture.into_first_frame();
    assert_eq!(pixel.data.unwrap(), [255, 255, 255, 80]);
    for material in [base, bare, cleared, same] {
        let (source, state) = game.material_source(id, material).unwrap();
        assert_eq!(source.opacity, None);
        assert_eq!(state.color, Some([0; 4]));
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
    assert_eq!((alphas, state.opacity.map(|layer| layer.material), state.blending), (BASE, None, Some(Blending::Opaque)));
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
        assert_eq!((drawn_alphas, state.opacity.map(|layer| layer.material), state.blending), (alphas, opacity, Some(blending)), "case {case}");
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
fn a_moving_shader_input_leaves_the_other_one_still() {
    let mut p = Paint::new("Paint");
    let (panner, scaler) = (p.mover("TexPanner"), p.mover("TexScaler"));
    p.package.property(p.texture, "bMasked", PropertyType::Bool, 0);
    let [base, own] = [BASE, OWN].map(|alphas| p.texture("Drawn", alphas));
    p.package.default_value(base, "bMasked", DefaultValue::Bool(true));
    let (moving_base, moving_own) = (p.moved(panner, base, PAN), p.moved(panner, own, PAN));
    let (clouds, hole) = (p.shader("Drawn", moving_base, own), p.shader("Drawn", base, moving_own));
    let cases = [
        (clouds, clouds, base, 0),
        (hole, hole, own, 0),
        (p.moved(scaler, clouds, [("UScale", 2.0), ("VScale", 2.0)]), clouds, base, 1),
        (p.blended(FrameBufferBlending::AlphaBlend, clouds), clouds, base, 0),
    ];
    let (mut game, id) = open("opacity-moving", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (case, (material, shader, moves, above)) in cases.into_iter().enumerate() {
        let (alphas, source, state) = drawn(&mut game, id, material);
        assert_eq!((alphas, source.texture, source.opacity), (OWN, Some(at(base)), Some(Opacity::Texture(at(own)))), "case {case}");
        assert_eq!((source.stages, state.blending), (Some(at(shader)), Some(Blending::Alpha)), "case {case}");
        assert_eq!((state.combiner_uv, state.uv.len()), (above, above + usize::from(moves == base)), "case {case}");

        let program = game.combiner_program(at(shader)).unwrap();
        let inputs: Vec<_> = program.stages.into_iter().filter_map(|stage| stage.texture).collect();
        assert_eq!(inputs.iter().map(|input| input.picture.texture).collect::<Vec<_>>(), [at(own), at(base)], "case {case}");
        for (input, texture) in inputs.iter().zip([own, base]) {
            for (seconds, pan) in [(0.0, 0.0), (1.0, 0.25)] {
                let pan = if texture == moves { pan } else { 0.0 };
                assert_eq!(p2_assets::uv_matrix(&input.uv, seconds, [2.0, 1.0])[0], [1.0, 0.0, pan], "case {case} at {seconds}");
            }
        }
    }
}

#[test]
fn an_imported_shader_keeps_its_own_stages() {
    let mut inner = Paint::new("Inner");
    let panner = inner.mover("TexPanner");
    let (base, own) = (inner.texture("Base", BASE), inner.texture("Own", OWN));
    let moving = inner.moved(panner, base, PAN);
    let panel = inner.shader("Panel", moving, own);

    let mut outer = Paint::new("Outer");
    let scaler = outer.mover("TexScaler");
    let far = outer.package.import("Inner", ("Inner", "Shader"), "Panel");
    let above = outer.moved(scaler, far, [("UScale", 2.0), ("VScale", 2.0)]);

    let (mut game, id) = open("opacity-moving-import", &[&outer, &inner]);
    let (inner_id, _) = game.export_by_path("Inner.Panel").unwrap();
    let at = |reference| (inner_id, export_index(reference).unwrap());
    for (material, outer_uv) in [(far, 0), (above, 1)] {
        let (alphas, source, state) = drawn(&mut game, id, material);
        assert_eq!((alphas, source.stages, state.combiner_uv), (OWN, Some(at(panel)), outer_uv));
    }
    let program = game.combiner_program(at(panel)).unwrap();
    let textures: Vec<_> = program.stages.into_iter().filter_map(|stage| stage.texture).map(|input| input.picture.texture).collect();
    assert_eq!(textures, [at(own), at(base)]);
}

#[test]
fn a_vertex_color_opacity_draws_the_diffuse_with_vertex_alpha() {
    let mut inner = Paint::new("Inner");
    let far_class = inner.package.class("VertexColor", None);
    inner.package.object(far_class, "Fade");

    let mut p = Paint::new("Paint");
    let (panner, scaler) = (p.mover("TexPanner"), p.mover("TexScaler"));
    let near_class = p.package.class("VertexColor", None);
    let near = p.package.object(near_class, "Fade");
    let far = p.package.import("Inner", ("Inner", "VertexColor"), "Fade");
    let base = p.texture("Drawn", BASE);
    let moving = p.moved(panner, base, PAN);
    let [still, imported, clouds] = [(base, near), (base, far), (moving, near)].map(|(diffuse, opacity)| p.shader("Drawn", diffuse, opacity));
    let scaled = p.moved(scaler, clouds, [("UScale", 2.0), ("VScale", 2.0)]);

    let (mut game, id) = open("opacity-vertex", &[&p, &inner]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (case, (material, shader, above, moves)) in [(still, still, 0, 0), (imported, imported, 0, 0), (clouds, clouds, 0, 1), (scaled, clouds, 1, 1)].into_iter().enumerate() {
        let (source, state) = game.material_source(id, material).unwrap();
        assert_eq!((source.stages, source.opacity), (Some(at(shader)), Some(Opacity::Constant(255))), "case {case}");
        assert_eq!((state.blending, state.combiner_uv), (Some(Blending::Alpha), above), "case {case}");
        let program = game.combiner_program(at(shader)).unwrap();
        let [stage] = program.stages.as_slice() else { panic!("one stage in case {case}") };
        assert_eq!((stage.color.arg1.source, stage.alpha.arg1.source), (Source::Texture, Source::Diffuse), "case {case}");
        let input = stage.texture.as_ref().unwrap();
        assert_eq!((input.picture.texture, input.uv.len()), (at(base), moves), "case {case}");
    }
}

#[test]
fn a_shader_beyond_plain_inputs_keeps_its_baked_opacity() {
    let mut p = Paint::new("Paint");
    let [panner, channel, env_map, switch] = ["TexPanner", "TexCoordSource", "TexEnvMap", "MaterialSwitch"].map(|class| p.mover(class));
    let [wet, cube, vertex] = ["WetTexture", "Cubemap", "VertexColor"].map(|class| p.package.class(class, None));
    p.package.property(wet, "SourceTexture", PropertyType::Object, 0);
    p.package.property(p.blend, "AlphaTest", PropertyType::Bool, 0);
    for layer in ["SelfIllumination", "SelfIlluminationMask", "Specular", "Detail"] {
        p.package.property(p.shader, layer, PropertyType::Object, 0);
    }
    let [base, own] = [BASE, OWN].map(|alphas| p.texture("Drawn", alphas));
    let (moving_base, moving_own) = (p.moved(panner, base, PAN), p.moved(panner, own, PAN));
    let clouds = p.shader("Drawn", moving_base, own);
    let (first_mask, second_mask) = (p.on_stream(channel, 1, own), p.on_stream(channel, 2, own));
    let (on_first, on_second) = (p.shader("Drawn", base, first_mask), p.shader("Drawn", base, second_mask));
    let staged = [clouds, on_first, on_second];

    let mut baked = vec![p.shader("Drawn", base, own), p.shader("Drawn", moving_base, moving_own)];
    baked.push(p.modifier("Drawn", own, clouds));
    baked.push(p.on_stream(channel, 3, on_second));
    baked.push(p.moved(env_map, clouds, []));
    baked.push(p.blended(FrameBufferBlending::Translucent, clouds));
    let tested = p.blended(FrameBufferBlending::AlphaBlend, clouds);
    p.package.default_value(tested, "AlphaTest", DefaultValue::Bool(true));
    baked.push(tested);

    let (switched_base, switched_own) = (p.object(switch, "Drawn", [("Material", moving_base)]), p.object(switch, "Drawn", [("Material", own)]));
    baked.extend([p.shader("Drawn", switched_base, own), p.shader("Drawn", moving_base, switched_own)]);
    let (sum, bare) = (p.sum([base, base], AlphaOperation::Multiply), p.shader("Drawn", moving_base, 0));
    let wet = p.object(wet, "Drawn", [("SourceTexture", base)]);
    let moving_wet = p.moved(panner, wet, PAN);
    for diffuse in [sum, bare, moving_wet] {
        baked.push(p.shader("Drawn", diffuse, own));
        baked.push(p.shader("Drawn", diffuse, moving_own));
    }

    let own_replaced = p.modifier("Drawn", base, own);
    let reflected = p.moved(env_map, own, []);
    let projected = p.object(panner, "Drawn", [("Material", own)]);
    p.package.default_value(projected, "TexCoordProjected", DefaultValue::Bool(true));
    let [cube, vertex, constant] = [cube, vertex, p.constant].map(|class| p.package.object(class, "Drawn"));
    let moved_vertex = p.moved(panner, vertex, PAN);
    for mask in [sum, bare, wet, own_replaced, reflected, projected, cube, moved_vertex, constant] {
        baked.push(p.shader("Drawn", moving_base, mask));
    }
    for diffuse in [sum, bare, moving_wet, switched_base] {
        baked.push(p.shader("Drawn", diffuse, vertex));
    }
    for layers in [&["SelfIllumination", "SelfIlluminationMask"][..], &["SelfIllumination"], &["Specular"], &["Detail"]] {
        let layered = p.shader("Drawn", moving_base, own);
        for layer in layers {
            p.package.default_value(layered, layer, DefaultValue::Object(base));
        }
        baked.push(layered);
    }

    let (mut game, id) = open("opacity-baked", &[&p]);
    for material in staged {
        let (source, _) = game.material_source(id, material).unwrap();
        assert_eq!(source.stages, Some((id, export_index(material).unwrap())));
    }
    for (case, material) in baked.into_iter().enumerate() {
        let (source, state) = game.material_source(id, material).unwrap();
        assert!(source.opacity.is_some(), "case {case}");
        assert_eq!((source.stages, state.combiner_color), (None, None), "case {case}");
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
