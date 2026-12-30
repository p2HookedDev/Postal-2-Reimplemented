use super::*;
use bevy::image::{ImageAddressMode, ImageSampler};
use p2_assets::combiner::Source;
use p2_assets::{AlphaOperation, ColorOperation, FrameBufferBlending};
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

#[test]
fn fluid_combiners_keep_both_cube_orders_and_the_independent_mask() {
    let mut p = Paint::new("Water");
    p.package.property(p.combiner, "Mask", PropertyType::Object, 0);
    p.package.property(p.texture, "bMasked", PropertyType::Bool, 0);
    let [base, mask] = [BASE, OWN].map(|a| p.texture("Ripple", a));
    p.package.default_value(base, "bMasked", DefaultValue::Bool(true));
    let panner = p.mover("TexPanner");
    let moving = p.moved(panner, base, PAN);
    let (cube, env) = p.reflection();
    let tint = p.solid([61, 110, 75, 0]);
    let rainbow = p.multiply([moving, env]);
    let pond = p.multiply([tint, env]);
    let napalm = p.sum([env, base], AlphaOperation::Mask);
    p.package.default_value(napalm, "Mask", DefaultValue::Object(mask));
    let covered = p.blended(FrameBufferBlending::AlphaBlend, rainbow);
    let (mut game, id) = open("fluid-stage-orders", &[&p]);
    for (surface, inputs) in [(rainbow, vec![base, cube]), (pond, vec![cube]), (napalm, vec![cube, mask, base]), (covered, vec![base, cube])] {
        let (source, state) = game.material_source(id, surface).unwrap();
        assert_eq!(state.blending, Some(if surface == covered { Blending::Alpha } else { Blending::Opaque }));
        assert_eq!((state.alpha_ref, source.specular), (None, None));
        let program = game.combiner_program(source.stages.unwrap()).unwrap();
        let textures: Vec<_> = program.stages.iter().filter_map(|s| s.texture.as_ref()).collect();
        assert_eq!(textures.len(), inputs.len());
        for (input, expected) in textures.into_iter().zip(inputs) {
            assert_eq!(input.picture.texture, (id, export_index(expected).unwrap()));
            assert_eq!(input.picture.cube, expected == cube);
            assert_eq!(input.uv.len(), usize::from(expected == base && surface != napalm));
        }
        assert_eq!(program.factor, (surface == pond).then_some([61, 110, 75, 0]));
    }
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
    let texels = [[255, 255, 255, 200], [100, 200, 0, 7]];
    for (tint, expected) in [
        ([47, 47, 0], [[47, 47, 0, 200], [18, 37, 0, 7]]),
        ([255; 3], texels),
        ([1020; 3], [[255, 255, 255, 200], [255, 255, 0, 7]]),
    ] {
        let mut tinted = texels;
        tint_texels(&mut tinted, tint);
        assert_eq!(tinted, expected);
    }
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

    fn multiply(&mut self, [first, second]: [i32; 2]) -> i32 {
        let combiner = self.object(self.combiner, "Product", [("Material1", first), ("Material2", second)]);
        self.package.default_value(combiner, "CombineOperation", DefaultValue::Byte(ColorOperation::Multiply as u8));
        self.package.default_value(combiner, "AlphaOperation", DefaultValue::Byte(AlphaOperation::Multiply as u8));
        combiner
    }

    fn solid(&mut self, color: [u8; 4]) -> i32 {
        let solid = self.package.object(self.constant, "Solid");
        self.package.default_value(solid, "Color", DefaultValue::Color(color));
        solid
    }

    fn reflection(&mut self) -> (i32, i32) {
        self.reflecting(std::array::from_fn(|index| [255, 255, 255, 100 + index as u8]))
    }

    fn reflecting(&mut self, faces: [[u8; 4]; 6]) -> (i32, i32) {
        let faces = faces.map(|bgra| self.picture("Face", [1, 1], &[bgra]));
        let sky = self.cube(faces);
        let env = self.mover("TexEnvMap");
        (sky, self.moved(env, sky, []))
    }

    fn cube(&mut self, faces: [i32; 6]) -> i32 {
        let cube = self.package.class("Cubemap", None);
        let property = self.package.property(cube, "Faces", PropertyType::Object, 0);
        self.package.array_dim(property, 6);
        let sky = self.package.object(cube, "Sky");
        for (index, face) in (0..).zip(faces) {
            self.package.default_object_at(sky, "Faces", index, face);
        }
        sky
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

    fn declare_glow(&mut self) {
        for layer in ["SelfIllumination", "SelfIlluminationMask"] {
            self.package.property(self.shader, layer, PropertyType::Object, 0);
        }
        self.package.property(self.combiner, "InvertMask", PropertyType::Bool, 0);
    }

    fn faded(&mut self, [first, second]: [i32; 2], mask: i32) -> i32 {
        let combiner = self.object(self.combiner, "Drawn", [("Material1", first), ("Material2", second), ("Mask", mask)]);
        self.package.default_value(combiner, "CombineOperation", DefaultValue::Byte(ColorOperation::AlphaBlendWithMask as u8));
        self.package.default_value(combiner, "AlphaOperation", DefaultValue::Byte(AlphaOperation::Mask as u8));
        self.package.default_value(combiner, "InvertMask", DefaultValue::Bool(true));
        combiner
    }

    fn mixed(&mut self, [first, second]: [i32; 2], mask: i32) -> i32 {
        let combiner = self.object(self.combiner, "Mix", [("Material1", first), ("Material2", second), ("Mask", mask)]);
        self.package.default_value(combiner, "CombineOperation", DefaultValue::Byte(ColorOperation::AlphaBlendWithMask as u8));
        combiner
    }

    fn ripples(&mut self) -> (i32, i32) {
        let palette = self.package.class("Palette", None);
        let wet = self.package.class("WetTexture", Some(self.texture));
        self.package.property(self.texture, "Palette", PropertyType::Object, 0);
        self.package.property(wet, "SourceTexture", PropertyType::Object, 0);
        self.package.int_property(wet, "NumDrops", 0);
        let palette = self.package.palette(palette, "Ramp", (0..8).map(|i| [100 + i, 20, 10, 50 + i]).collect());
        let texels = self.package.texture(self.texture, "Indexed", vec![([8, 8], (0..64).map(|i| i % 8).collect())]);
        self.package.default_value(texels, "Palette", DefaultValue::Object(palette));
        let water = self.object(wet, "Ripples", [("SourceTexture", texels)]);
        self.package.default_int(water, "NumDrops", 1);
        (water, texels)
    }

    fn glowing(&mut self, [diffuse, glow]: [i32; 2], mask: i32, opacity: i32) -> i32 {
        self.object(self.shader, "Drawn", [("Diffuse", diffuse), ("Opacity", opacity), ("SelfIllumination", glow), ("SelfIlluminationMask", mask)])
    }
}

const NO_SOURCE: u8 = 13;
const PAN: [(&str, f32); 1] = [("PanRate", 0.25)];
const VEIL: [u8; 4] = [10, 200, 30, 128];

fn declare_alpha_test(p: &mut Paint) {
    for (field, kind) in [("AlphaTest", PropertyType::Bool), ("AlphaRef", PropertyType::Byte)] {
        p.package.property(p.blend, field, kind, 0);
    }
}

fn alpha_tested(p: &mut Paint, blending: FrameBufferBlending, reference: u8, material: i32) -> i32 {
    let pass = p.blended(blending, material);
    p.package.default_value(pass, "AlphaTest", DefaultValue::Bool(true));
    p.package.default_value(pass, "AlphaRef", DefaultValue::Byte(reference));
    pass
}

fn colour_modifier(p: &mut Paint) -> i32 {
    let class = p.mover("ColorModifier");
    p.package.property(class, "Color", PropertyType::Struct(p.color), 0);
    class
}

fn veiled(p: &mut Paint, class: i32, material: i32) -> i32 {
    let veil = p.object(class, "Veil", [("Material", material)]);
    p.package.default_value(veil, "Color", DefaultValue::Color(VEIL));
    veil
}

fn flat_alphas(p: &mut Paint) -> [(&'static str, i32, u8); 3] {
    let [vertex, fade] = ["VertexColor", "FadeColor"].map(|class| p.package.class(class, None));
    for field in ["Color1", "Color2"] {
        p.package.property(fade, field, PropertyType::Struct(p.color), 0);
    }
    for field in ["FadePeriod", "FadePhase"] {
        p.package.property(fade, field, PropertyType::Float, 0);
    }
    let fading = p.package.object(fade, "Fading");
    for (field, value) in [
        ("Color1", DefaultValue::Color([9, 8, 7, 90])), ("Color2", DefaultValue::Color([9, 8, 7, 200])),
        ("FadePeriod", DefaultValue::Float(1.0)), ("FadePhase", DefaultValue::Float(0.5)),
    ] {
        p.package.default_value(fading, field, value);
    }
    [("constant", p.solid([9, 8, 7, 80]), 80), ("fade", fading, 145), ("vertex", p.package.object(vertex, "Vertices"), 255)]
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
fn tex_matrix_reads_the_planes_and_preserves_the_base_bitmap() {
    let mut p = Paint::new("Paint");
    let base = p.texture("Tile", BASE);
    let class = p.mover("TexMatrix");
    p.package.property(class, "TexCoordCount", PropertyType::Byte, 0);
    let [vector, matrix] = ["Vector", "Matrix"].map(|name| p.package.struct_type(name));
    let plane = p.package.derived_struct("Plane", vector);
    let axes = ["X", "Y", "Z", "W"];
    let rows = ["XPlane", "YPlane", "ZPlane", "WPlane"];
    for (axis, owner) in axes.into_iter().zip([vector, vector, vector, plane]) {
        p.package.property(owner, axis, PropertyType::Float, 0);
    }
    for row in rows {
        p.package.property(matrix, row, PropertyType::Struct(plane), 0);
    }
    p.package.property(class, "Matrix", PropertyType::Struct(matrix), 0);
    let [absent, empty, bad] = std::array::from_fn(|_| p.moved(class, base, []));
    let mapped = p.object(class, "Glass", [("Material", base)]);
    p.package.default_value(mapped, "TexCoordSource", DefaultValue::Byte(1));
    p.package.default_value(mapped, "TexCoordCount", DefaultValue::Byte(2));
    p.package.default_value(mapped, "TexCoordProjected", DefaultValue::Bool(true));
    let transform = |planes: [[f32; 4]; 4]| {
        let fields = rows.into_iter().zip(planes).map(|(row, values)| {
            let fields = axes.into_iter().zip(values.map(DefaultValue::Float)).collect();
            (row, DefaultValue::Struct { name: "Plane", fields })
        }).collect();
        DefaultValue::Struct { name: "Matrix", fields }
    };
    p.package.default_value(empty, "Matrix", DefaultValue::Struct { name: "Matrix", fields: vec![] });
    p.package.default_value(bad, "Matrix", transform([[f32::NAN; 4]; 4]));
    p.package.default_value(mapped, "Matrix", transform([
        [2.0, -0.5, 0.0, 0.25],
        [0.0, 3.0, 0.0, -1.0],
        [-0.5, 0.25, 1.0, 2.0],
        [4.0, 5.0, 0.0, 1.0],
    ]));
    let (mut game, id) = open("tagged-texture-matrix", &[&p]);
    let (alphas, source, state) = drawn(&mut game, id, mapped);
    assert_eq!((alphas, source.texture, state.uv_stream), (BASE, Some((id, export_index(base).unwrap())), Some(1)));
    assert_eq!(UvModifier::projected_rows(&state.uv, 1.0, [2.0, 1.0]), [[1.0, 0.0, -0.25, 0.125], [-0.25, 1.5, 0.125, -0.5]]);
    for material in [absent, bad] {
        assert!(game.material_source(id, material).unwrap().1.uv.is_empty());
    }
    let (_, zero) = game.material_source(id, empty).unwrap();
    assert_eq!(p2_assets::uv_matrix(&zero.uv, 0.0, [2.0, 1.0]), [[0.0; 3]; 3]);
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
fn an_input_color_modifier_cannot_tint_the_shader_or_erase_its_opacity() {
    let mut p = Paint::new("Coats");
    let tint = p.mover("ColorModifier");
    p.package.property(tint, "Color", PropertyType::Struct(p.color), 0);
    let base = p.picture("Base", [2, 1], &[[10, 40, 80, 255]; 2]);
    let other = p.picture("Other", [2, 1], &[[70, 60, 20, 255]; 2]);
    let mask = p.texture("Mask", [255, 128]);
    let red = p.object(tint, "Red", [("Material", base)]);
    p.package.default_value(red, "Color", DefaultValue::Color([255, 0, 0, 0]));
    let sum = p.sum([red, other], AlphaOperation::Multiply);
    let panel = p.shader("Panel", red, mask);
    let combined = p.shader("Combined", sum, mask);
    let outer = p.object(tint, "Outer", [("Material", combined)]);
    let paint = [128, 255, 255, 255];
    p.package.default_value(outer, "Color", DefaultValue::Color(paint));
    let (mut game, id) = open("colour-branches", &[&p]);
    for (shader, color, expected) in [
        (panel, None, [80, 40, 10, 255]),
        (combined, None, [100, 100, 80, 255]),
        (outer, Some(paint), [50, 100, 80, 255]),
    ] {
        let (alpha, _, state) = drawn(&mut game, id, shader);
        assert_eq!((alpha, state.color), ([255, 128], color));
        let (image, _) = game.ui_texture(id, shader).unwrap();
        assert_eq!(image.data.unwrap()[..4], expected);
    }
    let (_, own) = game.material_source(id, red).unwrap();
    assert_eq!(own.color, Some([255, 0, 0, 0]));
}

#[test]
fn a_material_input_cannot_replace_the_draw_pass() {
    let mut p = Paint::new("Coats");
    let tint = p.mover("ColorModifier");
    for (class, flag) in [
        (p.texture, "bMasked"), (p.texture, "bTwoSided"), (p.blend, "TwoSided"), (p.blend, "AlphaTest"), (p.blend, "ZTest"),
        (p.shader, "TwoSided"), (p.shader, "Wireframe"), (tint, "RenderTwoSided"), (tint, "AlphaBlend"),
    ] {
        p.package.property(class, flag, PropertyType::Bool, 0);
    }
    p.package.property(p.blend, "AlphaRef", PropertyType::Byte, 0);
    let base = p.texture("Base", BASE);
    let leaf = p.texture("Leaf", OWN);
    for flag in ["bMasked", "bTwoSided"] {
        p.package.default_value(leaf, flag, DefaultValue::Bool(true));
    }
    let cut = p.blended(FrameBufferBlending::AlphaBlend, leaf);
    p.package.default_value(cut, "AlphaTest", DefaultValue::Bool(true));
    p.package.default_value(cut, "AlphaRef", DefaultValue::Byte(61));
    let painted = p.object(tint, "Painted", [("Material", cut)]);
    for flag in ["RenderTwoSided", "AlphaBlend"] {
        p.package.default_value(painted, flag, DefaultValue::Bool(true));
    }
    let combined = p.sum([painted, base], AlphaOperation::Multiply);
    let inside = p.shader("Inside", painted, 0);
    let outer = p.blended(FrameBufferBlending::Translucent, combined);
    p.package.default_value(outer, "ZTest", DefaultValue::Bool(true));
    let double = p.shader("Double", leaf, 0);
    for flag in ["TwoSided", "Wireframe"] {
        p.package.default_value(double, flag, DefaultValue::Bool(true));
    }
    let single = p.blended(FrameBufferBlending::Overwrite, double);
    let (mut game, id) = open("material-pass-owner", &[&p]);
    for material in [combined, inside, outer] {
        let (source, state) = game.material_source(id, material).unwrap();
        let outside = material == outer;
        assert_eq!(state.blending, Some(if outside { Blending::Additive } else { Blending::Opaque }));
        assert_eq!(state.alpha_ref, None);
        assert!(!state.two_sided && !state.color_blend);
        assert_eq!(state.final_blend.map(|pass| pass.blending), outside.then_some(FrameBufferBlending::Translucent));
        assert_eq!(state.depth, outside.then_some(p2_assets::Depth { write: false, test: true }));
        assert_eq!(source.stages.is_some(), material != inside);
    }
    let (_, state) = game.material_source(id, painted).unwrap();
    assert_eq!((state.blending, state.alpha_ref), (Some(Blending::Alpha), Some(61)));
    let (_, state) = game.material_source(id, double).unwrap();
    assert!(state.two_sided && state.wireframe);
    let (_, state) = game.material_source(id, single).unwrap();
    assert!(!state.two_sided && state.wireframe);
}

#[test]
fn masked_bitmaps_win_over_alpha_and_a_colour_modifier_supplies_its_own_sides() {
    let mut p = Paint::new("Edges");
    let tint = p.mover("ColorModifier");
    for flag in ["bMasked", "bAlphaTexture", "bTwoSided"] {
        p.package.property(p.texture, flag, PropertyType::Bool, 0);
    }
    for flag in ["AlphaBlend", "RenderTwoSided"] {
        p.package.property(tint, flag, PropertyType::Bool, 0);
    }
    let [base, alpha, masked, both] = ["Plain", "Alpha", "Masked", "Both"].map(|name| p.texture(name, OWN));
    for (image, field) in [(masked, "bMasked"), (alpha, "bAlphaTexture"), (both, "bMasked"), (both, "bAlphaTexture"), (both, "bTwoSided")] {
        p.package.default_value(image, field, DefaultValue::Bool(true));
    }
    let painted = p.object(tint, "Painted", [("Material", both)]);
    p.package.default_value(painted, "AlphaBlend", DefaultValue::Bool(true));
    let double = p.object(tint, "Double", [("Material", base)]);
    p.package.default_value(double, "RenderTwoSided", DefaultValue::Bool(true));
    let (mut game, id) = open("bitmap-flags", &[&p]);
    for (material, blend, reference, sides) in [
        (both, Blending::Masked, Some(127), true), (masked, Blending::Masked, Some(127), false),
        (alpha, Blending::Alpha, Some(0), false), (base, Blending::Opaque, None, false),
        (painted, Blending::Masked, Some(127), false), (double, Blending::Opaque, None, true),
    ] {
        let (_, state) = game.material_source(id, material).unwrap();
        assert_eq!((state.blending, state.alpha_ref, state.two_sided), (Some(blend), reference, sides), "{material}");
        assert_eq!(state.color_blend, material == painted);
        assert_eq!(state.depth, reference.map(|_| p2_assets::Depth { write: true, test: true }));
        assert!(state.final_blend.is_none());
    }
}

#[test]
fn a_bitmap_in_a_shader_supplies_detail_but_not_its_pass_flags() {
    let mut p = Paint::new("Skin");
    for flag in ["bMasked", "bTwoSided"] {
        p.package.property(p.texture, flag, PropertyType::Bool, 0);
    }
    p.package.property(p.texture, "Detail", PropertyType::Object, 0);
    let [base, detail] = [BASE, OWN].map(|a| p.texture("Sheet", a));
    for flag in ["bMasked", "bTwoSided"] {
        p.package.default_value(base, flag, DefaultValue::Bool(true));
    }
    p.package.default_value(base, "Detail", DefaultValue::Object(detail));
    let shader = p.shader("Solid", base, 0);
    let mixed = p.sum([base, detail], AlphaOperation::Multiply);
    let blended = p.blended(FrameBufferBlending::AlphaBlend, base);
    let (mut game, id) = open("bitmap-pass", &[&p]);
    for (material, blend, detailed) in [(base, Blending::Masked, true), (shader, Blending::Opaque, true), (mixed, Blending::Opaque, false), (blended, Blending::Alpha, false)] {
        let (source, state) = game.material_source(id, material).unwrap();
        assert_eq!((state.blending, state.alpha_ref, state.two_sided), (Some(blend), (material == base).then_some(127), material == base));
        assert_eq!(source.detail, detailed.then_some((id, export_index(detail).unwrap())));
    }
    let at = |r| (id, export_index(r).unwrap());
    let ops = game.combiner_at(id, at(mixed).1).unwrap().ops;
    for first in [base, blended] {
        let (live, state) = game.combined_source([at(first), at(detail)], None, ops).unwrap();
        assert_eq!(state, RenderState { blending: Some(Blending::Opaque), ..Default::default() });
        assert_eq!(live.combine, game.material_source(id, mixed).unwrap().0.combine);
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
fn a_larger_opacity_keeps_every_alpha_level_beside_a_small_colour() {
    const TINT: [u8; 4] = [140, 50, 60, 127];
    let mut p = Paint::new("Fog");
    let modifier = p.mover("ColorModifier");
    p.package.property(modifier, "Color", PropertyType::Struct(p.color), 0);
    let paint = [[30, 20, 10, 255]; 4];
    let levels: Vec<_> = (0..=255).map(|alpha| [9, 9, 9, alpha]).collect();
    let (base, mask) = (p.picture("Base", [2, 2], &paint), p.picture("Mask", [16, 16], &levels));
    let fog = p.shader("Fog", base, mask);
    let tinted = p.object(modifier, "Tinted", [("Material", fog)]);
    p.package.default_value(tinted, "Color", DefaultValue::Color(TINT));
    let (mut game, id) = open("opacity-larger", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (material, color) in [(fog, None), (tinted, Some(TINT))] {
        let (source, state) = game.material_source(id, material).unwrap();
        assert_eq!((source.texture, source.opacity, source.stages), (Some(at(base)), Some(Opacity::Texture(at(mask))), Some(at(fog))));
        assert_eq!((state.blending, state.combiner_color, state.uv.len()), (Some(Blending::Alpha), color, 0));
        assert_eq!(game.material_size(id, material), Some([2, 2]));
    }
    let program = game.combiner_program(at(fog)).unwrap();
    assert_eq!(program.rgba(|input| if input.picture.texture == at(mask) { [1, 2, 3, 77] } else { [10, 20, 30, 250] }), [10, 20, 30, 77]);
    let inputs: Vec<_> = program.stages.into_iter().filter_map(|stage| stage.texture).collect();
    assert_eq!(inputs.len(), 2);
    for (input, (texture, side, texels)) in inputs.into_iter().zip([(mask, 16, levels.concat()), (base, 2, paint.concat())]) {
        assert_eq!((input.picture.texture, input.uv.len(), input.uv_stream), (at(texture), 0, None));
        let image = game.stage_image(input.picture).unwrap().into_first_frame();
        assert_eq!((image.width(), image.height()), (side, side));
        assert_eq!(image.data.unwrap(), texels);
    }
}

#[test]
fn an_opacity_with_different_filtering_keeps_its_sampler_on_matching_uvs() {
    let mut p = Paint::new("Glass");
    let base = p.texture("Base", BASE);
    let controls = ["UClampMode", "VClampMode", "LODSet", "MinLOD"].map(|field| {
        let mask = p.texture(field, OWN);
        if field == "MinLOD" {
            p.package.int_property(p.texture, field, 0);
            p.package.default_int(mask, field, 1);
        } else {
            p.package.property(p.texture, field, PropertyType::Byte, 0);
            p.package.default_value(mask, field, DefaultValue::Byte(1));
        }
        p.shader("Glass", base, mask)
    });
    let mipped = p.package.texture(p.texture, "Mips", vec![([2, 1], vec![200; 8]), ([1, 1], vec![100; 4])]);
    p.package.default_value(mipped, "Format", DefaultValue::Byte(5));
    let extra_level = p.shader("Extra", base, mipped);
    let (mut game, id) = open("opacity-filtering", &[&p]);
    for material in controls.into_iter().chain([extra_level]) {
        let (source, _) = game.material_source(id, material).unwrap();
        assert_eq!(source.stages, Some((id, export_index(material).unwrap())));
    }
}

#[test]
fn opacity_uses_each_saved_row_and_splits_off_a_mask_with_a_missing_level() {
    let mut p = Paint::new("Rows");
    let [base, full, gap] = [(10, 20, 30), (40, 50, 60), (70, 0, 80)].map(|(top, middle, last)| {
        let row = if middle == 0 { Vec::new() } else { vec![middle; 8] };
        let levels = vec![([4, 2], vec![top; 32]), ([2, 1], row), ([1, 1], vec![last; 4])];
        let texture = p.package.texture(p.texture, "Strip", levels);
        p.package.default_value(texture, "Format", DefaultValue::Byte(5));
        texture
    });
    let packed = p.shader("Packed", base, full);
    let separate = p.shader("Separate", base, gap);
    let (mut game, id) = open("opacity-rows", &[&p]);
    let (source, _) = game.material_source(id, packed).unwrap();
    assert_eq!(source.stages, None);
    let image = game.source_layers(source, TextureDecode::Keep).unwrap().picture.into_first_frame();
    assert_eq!(image.texture_descriptor.mip_level_count, 3);
    assert_eq!(rgba_of(&image), [[10, 10, 10, 40].repeat(8), [20, 20, 20, 50].repeat(2), vec![30, 30, 30, 60]].concat());

    let (source, _) = game.material_source(id, separate).unwrap();
    let program = game.combiner_program(source.stages.unwrap()).unwrap();
    let levels: Vec<_> = program.stages.into_iter().filter_map(|stage| {
        let image = game.stage_image(stage.texture?.picture)?.into_first_frame();
        Some((image.data?[0], image.texture_descriptor.mip_level_count))
    }).collect();
    assert_eq!(levels, [(70, 1), (10, 3)]);
}

#[test]
fn an_animated_colour_or_opacity_keeps_its_clock_beside_a_still_bitmap() {
    let mut p = Paint::new("Film");
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    p.package.property(p.texture, "MaxFrameRate", PropertyType::Float, 0);
    let [film, next, still, other] = [OWN, FIRST, BASE, SECOND].map(|alphas| p.texture("Drawn", alphas));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(next));
    p.package.default_value(film, "MaxFrameRate", DefaultValue::Float(10.0));
    let moving = [(still, film), (film, still)].map(|(color, mask)| (p.shader("Moving", color, mask), color, mask));
    let fixed = p.shader("Fixed", still, other);
    let (mut game, id) = open("opacity-animated", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (shader, color, mask) in moving {
        let (source, state) = game.material_source(id, shader).unwrap();
        assert_eq!((source.stages, state.blending), (Some(at(shader)), Some(Blending::Alpha)));
        let program = game.combiner_program(at(shader)).unwrap();
        let pictures: Vec<_> = program.stages.into_iter().filter_map(|stage| Some(stage.texture?.picture)).collect();
        assert_eq!(pictures.iter().map(|picture| picture.texture).collect::<Vec<_>>(), [at(mask), at(color)]);
        for picture in pictures {
            let (image, clock) = game.stage_image(picture).unwrap().into_parts();
            let mut pixels = image.data.unwrap();
            assert_eq!(clock.is_some(), picture.texture == at(film));
            if let Some(mut clock) = clock {
                assert_eq!([pixels[3], pixels[7]], OWN);
                assert!(!clock.tick(0.06, 0.0));
                assert!(clock.tick(0.06, 0.0));
                clock.write(&mut pixels);
                assert_eq!([pixels[3], pixels[7]], FIRST);
            }
        }
    }
    let (alphas, source, _) = drawn(&mut game, id, fixed);
    assert_eq!((alphas, source.opacity, source.stages), (SECOND, Some(Opacity::Texture(at(other))), None));
}

#[test]
fn material_dimensions_follow_imports_and_only_the_inputs_that_supply_size() {
    let mut inner = Paint::new("Inner");
    let wide = inner.picture("Wide", [4, 2], &[[0; 4]; 8]);
    let glow = inner.picture("Glow", [8, 8], &[[0; 4]; 64]);
    inner.package.property(inner.shader, "SelfIllumination", PropertyType::Object, 0);
    for (name, diffuse) in [("Lit", wide), ("OnlyGlow", 0)] {
        inner.object(inner.shader, name, [("Diffuse", diffuse), ("SelfIllumination", glow)]);
    }
    let mut outer = Paint::new("Outer");
    let [lit, only_glow] = ["Lit", "OnlyGlow"].map(|name| outer.package.import("Inner", ("Inner", "Shader"), name));
    let panner = outer.mover("TexPanner");
    let moved = outer.moved(panner, lit, PAN);
    let tall = outer.picture("Tall", [2, 4], &[[0; 4]; 8]);
    let cube = outer.package.class("Cubemap", Some(outer.texture));
    let cube = outer.package.texture(cube, "Sky", vec![([16, 16], Vec::new())]);
    let next = outer.sum([cube, moved], AlphaOperation::Add);
    let both = outer.sum([tall, next], AlphaOperation::Add);
    let looped = outer.package.object(outer.combiner, "Loop");
    for (side, child) in [("Material1", looped), ("Material2", both), ("Mask", only_glow)] {
        outer.package.default_value(looped, side, DefaultValue::Object(child));
    }
    let mut diamond = both;
    for _ in 0..32 {
        diamond = outer.sum([diamond, diamond], AlphaOperation::Add);
    }
    let (mut game, id) = open("material-dimensions", &[&outer, &inner]);
    for (reference, size) in [(0, None), (cube, None), (next, Some([4, 2])), (only_glow, Some([8, 8])), (looped, Some([4, 4])), (diamond, Some([4, 4]))] {
        assert_eq!(game.material_size(id, reference), size, "reference {reference}");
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
fn a_colour_modifier_inside_the_opacity_keeps_the_constant_alpha_below_it() {
    let mut p = Paint::new("Veils");
    let (tint, panner) = (colour_modifier(&mut p), p.mover("TexPanner"));
    let base = p.picture("Base", [2, 1], &[[30, 20, 200, 255]; 2]);
    let red = p.solid([200, 20, 30, 0]);
    let combined = p.multiply([base, base]);
    let mut cases = Vec::new();
    for (case, literal, alpha) in flat_alphas(&mut p) {
        let wrapped = veiled(&mut p, tint, literal);
        let moving = p.moved(panner, wrapped, PAN);
        let twice = veiled(&mut p, tint, moving);
        for opacity in [literal, wrapped, twice] {
            let [panel, fog, product] = [base, red, combined].map(|diffuse| p.shader("Panel", diffuse, opacity));
            let outer = veiled(&mut p, tint, panel);
            let staged = (case == "vertex" && opacity == literal).then_some(panel);
            cases.push((case, panel, fog, product, outer, alpha, staged));
        }
    }
    let (mut game, id) = open("veiled-opacity", &[&p]);
    for (case, panel, fog, product, outer, alpha, staged) in cases {
        for (material, color) in [(panel, None), (outer, Some(VEIL))] {
            let (alphas, source, state) = drawn(&mut game, id, material);
            assert_eq!((alphas, source.opacity), ([alpha; 2], Some(Opacity::Constant(alpha))), "{case}");
            assert_eq!((state.blending, state.color), (Some(Blending::Alpha), color), "{case}");
            assert_eq!(source.stages, staged.map(|shader| (id, export_index(shader).unwrap())), "{case}");

            let faded = if material == outer { p2_math::mul_byte_round(alpha, VEIL[3]) } else { alpha };
            let texels = game.ui_texture(id, material).expect(case).0.data.unwrap();
            assert_eq!([texels[3], texels[7]], [faded; 2], "{case}");
            let sprite = rgba_of(game.unlit_picture(id, material).expect(case).picture.image());
            assert_eq!([sprite[3], sprite[7]], [faded; 2], "{case}");
        }
        let (source, state) = game.material_source(id, fog).unwrap();
        assert_eq!((source.opacity, state.color), (Some(Opacity::Constant(alpha)), Some([200, 20, 30, 255])), "{case}");
        assert_eq!(game.ui_texture(id, fog).unwrap().0.data.unwrap()[3], alpha, "{case}");
        assert_eq!(drawn(&mut game, id, product).0, [alpha; 2], "{case}");
        assert_eq!(game.ui_texture(id, product).unwrap().0.data.unwrap()[3], alpha, "{case}");
    }
}

#[test]
fn a_colour_modifier_inside_the_specularity_mask_keeps_the_constant_alpha_below_it() {
    let mut p = Paint::new("Veils");
    for layer in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, layer, PropertyType::Object, 0);
    }
    let tint = colour_modifier(&mut p);
    let base = p.texture("Base", BASE);
    let (_, env) = p.reflection();
    let mut cases = Vec::new();
    for (case, literal, alpha) in flat_alphas(&mut p) {
        let wrapped = veiled(&mut p, tint, literal);
        for mask in [literal, wrapped] {
            let panel = p.object(p.shader, "Panel", [("Diffuse", base), ("Specular", env), ("SpecularityMask", mask)]);
            let outer = veiled(&mut p, tint, panel);
            cases.extend([(case, panel, alpha), (case, outer, alpha)]);
        }
    }
    let (mut game, id) = open("veiled-specularity", &[&p]);
    for (case, material, alpha) in cases {
        let (source, _) = game.material_source(id, material).unwrap();
        assert_eq!(source.specular.map(|layer| layer.mask), Some(SpecularMask::Constant(alpha)), "{case}");
        let (_, params) = game.specular_layer(source).expect(case);
        assert_eq!((params.mode, params.constant), (SpecularMode::Constant, f32::from(alpha) / 255.0), "{case}");
    }
}

#[test]
fn an_alpha_input_keeps_its_bitmap_and_coordinates_and_still_looks_through_shaders_and_combiners() {
    let mut p = Paint::new("Veils");
    let [panner, channel] = ["TexPanner", "TexCoordSource"].map(|class| p.mover(class));
    let tint = colour_modifier(&mut p);
    let mask = p.texture("Mask", OWN);
    let dye = p.solid([9, 8, 7, 80]);
    let (moving, second) = (p.moved(panner, mask, PAN), p.on_stream(channel, 1, mask));
    let bitmaps = [mask, moving, second].map(|input| veiled(&mut p, tint, input));
    let [inner, flat] = [mask, dye].map(|diffuse| p.shader("Inner", diffuse, 0));
    let [bitmap_first, constant_first] = [[mask, dye], [dye, mask]].map(|sides| p.multiply(sides));
    let (mut game, id) = open("alpha-inputs", &[&p]);
    let bitmap = Opacity::Texture((id, export_index(mask).unwrap()));
    for (input, expected) in bitmaps.into_iter().chain([mask, moving, second, inner, bitmap_first]).map(|input| (input, bitmap))
        .chain([flat, constant_first].map(|input| (input, Opacity::Constant(80))))
    {
        let (alpha, state) = game.alpha_source(id, input).unwrap();
        assert_eq!((alpha, state), (expected, game.resolve(id, input).1), "{input}");
    }
    let coords = bitmaps.map(|input| {
        let (_, state) = game.alpha_source(id, input).unwrap();
        (state.uv.len(), state.uv_stream)
    });
    assert_eq!(coords, [(0, None), (1, None), (0, Some(1))]);
}

#[test]
fn a_switched_opacity_reads_the_constant_of_the_chosen_package_below_its_modifiers() {
    let mut inner = Paint::new("Inner");
    let far_tint = colour_modifier(&mut inner);
    let far = inner.solid([9, 8, 7, 80]);
    veiled(&mut inner, far_tint, far);
    let mut p = Paint::new("Outer");
    let (tint, switch) = (colour_modifier(&mut p), p.mover("MaterialSwitch"));
    let base = p.texture("Base", BASE);
    let near = p.solid([9, 8, 7, 33]);
    let far = p.package.import("Inner", ("Inner", "ColorModifier"), "Veil");
    let door = p.object(switch, "Door", [("Material", far)]);
    let opacity = veiled(&mut p, tint, door);
    let panel = p.shader("Panel", base, opacity);
    let (mut game, id) = open("switched-veils", &[&p, &inner]);
    let at = |object| (id, export_index(object).unwrap());
    let saved = game.export_by_path("Inner.Veil").unwrap();
    for (mut choices, input, alpha) in [
        (MaterialChoices::default(), saved, 80),
        (MaterialChoices::from_iter([(at(door), Some(at(near)))]), at(near), 33),
    ] {
        let (found, reads) = game.with_material_choices(&mut choices, |game| game.material_source(id, panel));
        assert_eq!(found.unwrap().0.opacity, Some(Opacity::Constant(alpha)));
        assert_eq!((reads.inputs.as_slice(), reads.cycle), ([(at(door), Some(input))].as_slice(), false));
    }
    assert_eq!(game.material_source(id, panel).unwrap().0.opacity, Some(Opacity::Constant(80)));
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
fn an_unmasked_glow_replaces_diffuse_before_opacity_is_selected() {
    let mut p = Paint::new("Haze");
    p.package.property(p.shader, "SelfIllumination", PropertyType::Object, 0);
    let panner = p.mover("TexPanner");
    let [base, own, cloud] = [BASE, OWN, SECOND].map(|alphas| p.texture("Drawn", alphas));
    let moving = p.moved(panner, cloud, PAN);
    let cases = [0, moving, base, own].map(|diffuse| {
        let shader = p.shader("Haze", diffuse, own);
        p.package.default_value(shader, "SelfIllumination", DefaultValue::Object(moving));
        shader
    });
    let shared = p.shader("Shared", base, moving);
    p.package.default_value(shared, "SelfIllumination", DefaultValue::Object(moving));
    let (mut game, id) = open("unlit-opacity", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for shader in cases {
        let (alpha, source, state) = drawn(&mut game, id, shader);
        assert!(state.unlit);
        assert_eq!((alpha, source.texture, source.stages), (OWN, Some(at(cloud)), Some(at(shader))));
        let inputs: Vec<_> = game.combiner_program(at(shader)).unwrap().stages.into_iter().filter_map(|s| s.texture).collect();
        assert_eq!(inputs.len(), 2);
        assert_eq!((inputs[0].picture.texture, inputs[0].uv.len()), (at(own), 0));
        assert_eq!((inputs[1].picture.texture, inputs[1].uv.len()), (at(cloud), 1));
    }
    let (alpha, source, state) = drawn(&mut game, id, shared);
    assert_eq!((alpha, source.stages, source.opacity, state.blending), (SECOND, None, None, Some(Blending::Alpha)));
}

#[test]
fn wet_opacity_inputs_keep_their_own_ripples_and_coordinates() {
    let mut p = Paint::new("Water");
    let palette = p.package.class("Palette", None);
    let wet = p.package.class("WetTexture", Some(p.texture));
    p.package.property(p.texture, "Palette", PropertyType::Object, 0);
    p.package.property(wet, "SourceTexture", PropertyType::Object, 0);
    p.package.int_property(wet, "NumDrops", 0);
    let palette = p.package.palette(palette, "Ramp", (0..8).map(|i| [100 + i, 20, 10, 50 + i]).collect());
    let texels = p.package.texture(p.texture, "Indexed", vec![([8, 8], (0..64).map(|i| i % 8).collect())]);
    p.package.default_value(texels, "Palette", DefaultValue::Object(palette));
    let water = p.object(wet, "Ripples", [("SourceTexture", texels)]);
    p.package.default_int(water, "NumDrops", 1);
    let dry = p.texture("Still", OWN);
    let pan = p.mover("TexPanner");
    let sliding = p.moved(pan, dry, PAN);
    let cases = [(water, dry), (water, sliding), (dry, water)].map(|(color, mask)| (p.shader("Surface", color, mask), mask));
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let (_, sky) = p.reflection();
    let covered = [water, texels].map(|mask| {
        p.object(p.shader, "Pool", [("Diffuse", water), ("Opacity", mask), ("Specular", sky), ("SpecularityMask", dry)])
    });
    let (mut game, id) = open("wet-opacity", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (shader, mask) in cases {
        let (source, state) = game.material_source(id, shader).unwrap();
        assert_eq!((source.stages, state.blending), (Some(at(shader)), Some(Blending::Alpha)));
        let program = game.combiner_program(at(shader)).unwrap();
        let inputs: Vec<_> = program.stages.into_iter().filter_map(|stage| stage.texture).collect();
        assert_eq!(inputs.len(), 2);
        let wet_index = usize::from(mask != water);
        let (wet_stage, dry_stage) = (&inputs[wet_index], &inputs[1 - wet_index]);
        assert_eq!((wet_stage.picture.wet, wet_stage.picture.texture), (Some(at(water)), at(texels)));
        assert_eq!((dry_stage.picture.wet, dry_stage.picture.texture), (None, at(dry)));
        assert_eq!((wet_stage.uv.len(), dry_stage.uv.len()), (0, usize::from(mask == sliding)));
        let (image, clock) = game.stage_image(wet_stage.picture).unwrap().into_parts();
        let mut clock = clock.unwrap();
        let first = image.data.unwrap();
        let mut next = first.clone();
        assert!(clock.tick(0.04, 0.04));
        clock.write(&mut next);
        assert_ne!(first, next);
        assert!(game.stage_image(dry_stage.picture).unwrap().into_parts().1.is_none());
    }
    for (surface, own) in covered.into_iter().zip([true, false]) {
        let (source, _) = game.material_source(id, surface).unwrap();
        assert_eq!(source.opacity, (!own).then_some(Opacity::Texture(at(texels))));
        let layers = game.source_layers(source, TextureDecode::Keep).unwrap();
        let (image, clock) = layers.picture.into_parts();
        let first = image.data.unwrap();
        let mut next = first.clone();
        if let Some(mut clock) = clock {
            assert!(clock.tick(0.04, 0.04));
            clock.write(&mut next);
        }
        let alpha = |v: &[u8]| v.as_chunks::<4>().0.iter().map(|p| p[3]).collect::<Vec<_>>();
        assert_eq!(alpha(&first) != alpha(&next), own);
        assert_eq!(source.stages, (!own).then_some(at(surface)));
        assert_eq!(game.specular_layer(source).unwrap().1.mode, SpecularMode::GlowAlpha);
        let shine = layers.glow.unwrap().into_first_frame().data.unwrap();
        assert_eq!([shine[3], shine[7]], OWN);
        if !own {
            let program = game.combiner_program(at(surface)).unwrap();
            let feeds: Vec<_> = program.stages.into_iter().filter_map(|s| Some(s.texture?.picture)).collect();
            assert_eq!(feeds.len(), 2);
            let [opacity, diffuse] = [feeds[0], feeds[1]];
            assert_eq!([opacity.texture, diffuse.texture], [at(texels); 2]);
            assert_eq!([opacity.wet, diffuse.wet], [None, Some(at(water))]);
            assert!(game.stage_image(opacity).unwrap().into_parts().1.is_none());
            let (image, clock) = game.stage_image(diffuse).unwrap().into_parts();
            let mut clock = clock.unwrap();
            let pixels = image.data.unwrap();
            let mut changed = pixels.clone();
            assert!(clock.tick(0.04, 0.04));
            clock.write(&mut changed);
            assert_ne!(pixels, changed);
        }
    }
}

#[test]
fn a_baked_wet_combiner_never_receives_uncombined_texels_from_its_input() {
    let mut p = Paint::new("Lagoon");
    let (water, _) = p.ripples();
    let other = p.texture("Sand", OWN);
    let mix = p.sum([water, other], AlphaOperation::Material1);
    let (mut game, id) = open("wet-combined-picture", &[&p]);
    let (source, _) = game.material_source(id, mix).unwrap();
    assert!(source.combine.is_some());
    let baked = game.source_layers(source, TextureDecode::Keep).unwrap().picture;
    assert!(baked.into_parts().1.is_none());
    let program = game.combiner_program(source.stages.unwrap()).unwrap();
    let input = program.stages.into_iter().filter_map(|s| s.texture).find(|s| s.picture.wet.is_some()).unwrap();
    assert!(game.stage_image(input.picture).unwrap().into_parts().1.is_some());
}

fn rippling(folder: &str, [slowest, fastest]: [f32; 2], prime: u8) -> [(Vec<u8>, ImageAnimation); 2] {
    let mut p = Paint::new("Water");
    let (water, _) = p.ripples();
    for (field, kind, value) in [
        ("MinFrameRate", PropertyType::Float, DefaultValue::Float(slowest)),
        ("MaxFrameRate", PropertyType::Float, DefaultValue::Float(fastest)),
        ("PrimeCount", PropertyType::Byte, DefaultValue::Byte(prime)),
    ] {
        p.package.property(p.texture, field, kind, 0);
        p.package.default_value(water, field, value);
    }
    let (mut game, id) = open(folder, &[&p]);
    let (source, _) = game.material_source(id, water).unwrap();
    assert_eq!(source.wet, Some((id, export_index(water).unwrap())));
    animated_paths(&mut game, source)
}

fn animated_paths(game: &mut Game, source: TextureSource) -> [(Vec<u8>, ImageAnimation); 2] {
    let stage = StagePicture { texture: source.texture.unwrap(), cube: false, wet: source.wet };
    let layers = game.source_layers(source, TextureDecode::Keep).unwrap();
    [layers.picture, game.stage_image(stage).unwrap()].map(|picture| {
        let (image, clock) = picture.into_parts();
        (image.data.unwrap(), clock.unwrap())
    })
}

#[test]
fn a_primed_wet_texture_first_shows_the_steps_it_has_already_run() {
    const PRIME: u8 = 64;
    let rates = [0.0, 30.0];
    let still = rippling("wet-unprimed", rates, 0);
    let primed = rippling("wet-primed", rates, PRIME);
    for ((mut expected, mut slow), (mut shown, mut ahead)) in still.into_iter().zip(primed) {
        let source = expected.clone();
        for _ in 0..PRIME {
            assert!(slow.tick(0.04, 0.04));
        }
        slow.write(&mut expected);
        assert_ne!(expected, source);
        assert_eq!(shown, expected);
        assert!(slow.tick(0.04, 0.04) && ahead.tick(0.04, 0.04));
        slow.write(&mut expected);
        let first = shown.clone();
        ahead.write(&mut shown);
        assert_ne!(shown, first);
        assert_eq!(shown, expected);
    }
}

#[test]
fn a_wet_texture_steps_at_its_own_frame_rates() {
    let cases: [(&str, [f32; 2], &[(f32, bool)]); 3] = [
        ("wet-slow", [0.0, 10.0], &[(0.06, false), (0.06, true), (0.09, false), (0.02, true)]),
        ("wet-fast", [0.0, 60.0], &[(0.01, false), (0.01, true), (0.02, true)]),
        ("wet-late", [5.0, 10.0], &[(0.35, true), (0.0, true), (0.0, false)]),
    ];
    for (folder, rates, ticks) in cases {
        for (mut shown, mut clock) in rippling(folder, rates, 0) {
            for &(delta, due) in ticks {
                let before = shown.clone();
                assert_eq!(clock.tick(delta, f64::from(delta)), due, "{folder} after {delta}");
                clock.write(&mut shown);
                assert_eq!(shown != before, due, "{folder} after {delta}");
            }
        }
    }
}

fn pool(class: &str, drops: i32, prime: u8) -> [(Vec<u8>, ImageAnimation); 2] {
    let mut p = Paint::new("Water");
    let palettes = p.package.class("Palette", None);
    let water = p.package.class(class, Some(p.texture));
    p.package.property(p.texture, "Palette", PropertyType::Object, 0);
    p.package.property(p.texture, "PrimeCount", PropertyType::Byte, 0);
    p.package.int_property(water, "NumDrops", 0);
    let palette = p.package.palette(palettes, "Ramp", (0..=255).map(|i| [i, 255 - i, 37, 255]).collect());
    let surface = p.package.texture(water, "Surface", vec![([8, 8], (0..64).collect())]);
    p.package.default_value(surface, "Palette", DefaultValue::Object(palette));
    p.package.default_value(surface, "PrimeCount", DefaultValue::Byte(prime));
    p.package.default_int(surface, "NumDrops", drops);
    let (mut game, id) = open(&format!("{class}-{drops}-{prime}"), &[&p]);
    let (source, _) = game.material_source(id, surface).unwrap();
    assert_eq!((source.texture, source.wet), (Some((id, export_index(surface).unwrap())), None));
    animated_paths(&mut game, source)
}

fn levels(pixels: &[u8]) -> Vec<u8> {
    pixels.as_chunks::<4>().0.iter().map(|&[r, g, b, a]| {
        assert_eq!([g, b, a], [255 - r, 37, 255]);
        r
    }).collect()
}

#[test]
fn flat_fluid_draws_the_middle_level_and_a_wave_draws_the_first_colour() {
    for (class, flat) in [("FluidTexture", 128u8), ("WaveTexture", 0)] {
        for (mut shown, mut clock) in pool(class, 0, 0) {
            assert_eq!(levels(&shown), (0..64).collect::<Vec<u8>>(), "{class}");
            assert!(clock.tick(0.04, 0.04));
            clock.write(&mut shown);
            assert_eq!(levels(&shown), [flat; 64], "{class}");
        }
    }
}

#[test]
fn a_drop_moves_the_fluid_levels_but_leaves_a_wave_on_the_first_colour() {
    for (class, visible) in [("FluidTexture", true), ("WaveTexture", false)] {
        for ((mut expected, mut slow), (mut shown, mut ahead)) in pool(class, 1, 0).into_iter().zip(pool(class, 1, 1)) {
            assert!(slow.tick(0.04, 0.04));
            slow.write(&mut expected);
            assert_eq!(shown, expected, "{class}");
            let first = levels(&shown);
            assert_eq!(first.iter().any(|&level| level != first[0]), visible, "{class}");
            assert!(ahead.tick(0.04, 0.04));
            ahead.write(&mut shown);
            let next = levels(&shown);
            assert_eq!(next != first, visible, "{class}");
            assert!(visible || next == [0u8; 64]);
        }
    }
}

#[test]
fn an_independent_mask_that_reaches_the_same_bitmap_does_not_name_the_input() {
    let mut p = Paint::new("Coats");
    p.package.property(p.combiner, "Mask", PropertyType::Object, 0);
    let (a, b) = (p.texture("A", [200; 2]), p.texture("B", [51; 2]));
    let wrapper = p.mover("ColorModifier");
    let other = p.moved(wrapper, a, []);
    let [same, separate] = [a, other].map(|mask| {
        let product = p.multiply([a, b]);
        p.package.default_value(product, "Mask", DefaultValue::Object(mask));
        product
    });
    let (mut game, id) = open("named-mask", &[&p]);
    let at = |r| (id, export_index(r).unwrap());
    assert!(game.combiner_program(at(same)).is_some());
    assert!(game.combiner_program(at(separate)).is_none());
    let saved = [same, separate].map(|material| game.material_source(id, material).unwrap().0);
    let ops = CombineOps::of_script(2, 1, false, [false; 2]);
    let live = [a, other].map(|mask| game.combined_source([at(a), at(b)], Some(at(mask)), ops).unwrap().0);
    for [named, other] in [saved, live] {
        assert_ne!(named.combine, other.combine);
        let alphas = [named, other].map(|source| game.source_layers(source, TextureDecode::Keep).unwrap().picture.into_first_frame().data.unwrap()[3]);
        assert_eq!(alphas, [40, 200]);
    }
}

#[test]
fn an_opaque_combiner_keeps_the_reflection_mask_off_the_colour_stages() {
    let mut p = Paint::new("Chrome");
    for name in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, name, PropertyType::Object, 0);
    }
    let base = p.picture("Base", [2, 1], &[[200, 150, 100, 255], [200, 150, 100, 255]]);
    let film = p.picture("Film", [1, 1], &[[255, 170, 51, 255]]);
    let mask = p.texture("Shine", OWN);
    let (cube, env) = p.reflection();
    let red = p.solid([255, 0, 0, 0]);
    let [metal, signal] = [film, red].map(|overlay| {
        let product = p.object(p.combiner, "Product", [("Material1", base), ("Material2", overlay)]);
        p.package.default_value(product, "CombineOperation", DefaultValue::Byte(ColorOperation::Multiply as u8));
        product
    });
    let scale = p.mover("TexScaler");
    let asphalt = p.moved(scale, film, [("UScale", 0.1), ("VScale", 0.1)]);
    p.package.property(p.combiner, "Modulate4X", PropertyType::Bool, 0);
    let road = p.object(p.combiner, "Road", [("Material1", base), ("Material2", asphalt)]);
    p.package.default_value(road, "CombineOperation", DefaultValue::Byte(ColorOperation::Multiply as u8));
    p.package.default_value(road, "AlphaOperation", DefaultValue::Byte(AlphaOperation::Material2 as u8));
    p.package.default_value(road, "Modulate4X", DefaultValue::Bool(true));
    let sand = p.moved(scale, film, [("UScale", 0.5), ("VScale", 0.5)]);
    let blend = p.texture("SandMask", SECOND);
    let patch = p.mixed([road, sand], blend);
    let colors = [metal, signal, road, patch];
    let surfaces = colors.map(|color| {
        p.object(p.shader, "Polished", [("Diffuse", color), ("Specular", env), ("SpecularityMask", mask)])
    });
    let (mut game, id) = open("opaque-masked-shine", &[&p]);
    let at = |object| (id, export_index(object).unwrap());
    for (surface, color) in surfaces.into_iter().zip(colors) {
        let (source, state) = game.material_source(id, surface).unwrap();
        assert_eq!(source.stages, Some(at(color)));
        assert_eq!(state.blending, Some(Blending::Opaque));
        assert_eq!((source.opacity, source.base_picture), (None, BasePicture::LastMask));
        let shine = source.specular.expect("independent reflection above a colour Combiner");
        assert_eq!((shine.picture.texture, shine.picture.cube, shine.mask), (at(cube), true, SpecularMask::Texture(at(mask))));
        assert_eq!(specular_params(source).unwrap().mode, SpecularMode::GlowAlpha);
        let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep).unwrap();
        let image = glow.unwrap().into_first_frame();
        assert_eq!(&image.data.unwrap()[..8], [0, 0, 0, OWN[0], 0, 0, 0, OWN[1]]);
        let pixels = picture.into_first_frame().data.unwrap();
        assert_eq!([pixels[3], pixels[7]], [255; 2]);
        if color == metal {
            assert_eq!(&pixels[..4], [20, 100, 200, 255]);
        }
    }
}

#[test]
fn the_staged_reflection_mask_must_have_pixels_at_the_mesh_coordinates() {
    let mut p = Paint::new("Coating");
    for name in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, name, PropertyType::Object, 0);
    }
    let (_, env) = p.reflection();
    let [base, film, mask] = [BASE, FIRST, OWN].map(|a| p.texture("Input", a));
    let empty = p.package.object(p.texture, "Empty");
    let [pan, channel] = ["TexPanner", "TexCoordSource"].map(|class| p.mover(class));
    let moving = p.moved(pan, mask, PAN);
    let shifted = p.on_stream(channel, 1, film);
    let metal = p.multiply([base, film]);
    let other = p.multiply([base, shifted]);
    let [plain, scrolling, absent, remapped] = [(metal, mask), (metal, moving), (metal, empty), (other, mask)].map(|(color, alpha)| {
        p.object(p.shader, "Polished", [("Diffuse", color), ("Specular", env), ("SpecularityMask", alpha)])
    });
    let wrapped = p.moved(pan, plain, PAN);
    let (mut game, id) = open("staged-shine-coords", &[&p]);
    for surface in [scrolling, absent, remapped, wrapped] {
        let (source, _) = game.material_source(id, surface).unwrap();
        assert!(source.stages.is_some());
        assert!(source.specular.is_none(), "surface {surface}");
        assert!(game.source_layers(source, TextureDecode::Keep).unwrap().glow.is_none());
    }
}

#[test]
fn a_cube_can_supply_the_whole_colour_only_on_a_draw_with_a_reflection_direction() {
    let mut p = Paint::new("Chrome");
    let (cube, env) = p.reflection();
    let (mut game, id) = open("cube-colour", &[&p]);
    assert!(game.material_source(id, cube).is_none());
    let (source, state) = game.material_source(id, env).unwrap();
    let at = (id, export_index(cube).unwrap());
    assert_eq!(source.stages, Some(at));
    assert!(source.cube_base);
    assert_eq!(state.combiner_env_map, Some(0));
    let program = game.combiner_program(at).unwrap();
    assert_eq!(program.stages.len(), 1);
    let sample = program.stages[0].texture.as_ref().unwrap();
    assert!(sample.picture.cube && sample.env_map.is_none());
    assert_eq!(program.rgba(|_| [32, 63, 180, 95]), [32, 63, 180, 95]);
    assert!(game.material_texture(id, env, TextureDecode::Keep).is_none());
    assert!(game.ui_texture(id, env).is_none());
    assert!(game.ui_picture(id, env, None).is_none());
}

#[test]
fn a_cube_can_supply_a_shader_but_not_its_cutout_depth_mask() {
    let mut p = Paint::new("Chrome");
    p.package.property(p.blend, "AlphaTest", PropertyType::Bool, 0);
    p.package.property(p.blend, "AlphaRef", PropertyType::Byte, 0);
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    p.package.property(p.shader, "Specular", PropertyType::Object, 0);
    let (cube, env) = p.reflection();
    let shine = p.texture("Shine", OWN);
    let coat = p.shader("Polished", env, 0);
    p.package.default_value(coat, "Specular", DefaultValue::Object(shine));
    let cut = p.shader("Cut", env, 0);
    p.package.default_value(cut, "OutputBlending", DefaultValue::Byte(1));
    let [masked, blended] = [FrameBufferBlending::Overwrite, FrameBufferBlending::AlphaBlend].map(|mode| {
        let pass = p.blended(mode, env);
        p.package.default_value(pass, "AlphaTest", DefaultValue::Bool(true));
        p.package.default_value(pass, "AlphaRef", DefaultValue::Byte(102));
        pass
    });
    let (mut game, id) = open("cube-cutout", &[&p]);
    let at = |object| (id, export_index(object).unwrap());
    let (polished, state) = game.material_source(id, coat).unwrap();
    assert_eq!(polished.stages, Some(at(cube)));
    assert_eq!(polished.specular.unwrap().picture.texture, at(shine));
    assert_eq!(state.blending, Some(Blending::Opaque));
    let (glass, state) = game.material_source(id, blended).unwrap();
    assert_eq!(glass.stages, Some(at(cube)));
    assert_eq!(state.blending, Some(Blending::Alpha));
    assert_eq!(state.alpha_ref, Some(102));
    for draw in [masked, cut] {
        assert!(game.material_source(id, draw).is_none());
    }
}

#[test]
fn a_masked_shader_cuts_its_combined_picture_unless_a_final_blend_replaces_the_test() {
    let mut p = Paint::new("Fences");
    let tint = p.mover("ColorModifier");
    for (class, field, kind) in [
        (p.shader, "OutputBlending", PropertyType::Byte), (p.blend, "AlphaTest", PropertyType::Bool),
        (p.blend, "AlphaRef", PropertyType::Byte), (tint, "AlphaBlend", PropertyType::Bool),
    ] {
        p.package.property(class, field, kind, 0);
    }
    let (solid, holes) = (p.texture("Solid", [255; 2]), p.texture("Holes", OWN));
    let (_, env) = p.reflection();
    let paint = p.solid([200, 100, 50, 0]);
    let [wire, chrome, dye] = [solid, env, paint].map(|first| p.multiply([first, holes]));
    let [cut, polished, dyed] = [wire, chrome, dye].map(|diffuse| {
        let shader = p.shader("Cut", diffuse, 0);
        p.package.default_value(shader, "OutputBlending", DefaultValue::Byte(1));
        shader
    });
    let plain = p.shader("Plain", wire, 0);
    let faded = p.object(tint, "Faded", [("Material", cut)]);
    p.package.default_value(faded, "AlphaBlend", DefaultValue::Bool(true));
    let [untested, blended, tested] = [(FrameBufferBlending::Overwrite, false), (FrameBufferBlending::AlphaBlend, false), (FrameBufferBlending::Overwrite, true)].map(|(mode, test)| {
        let pass = p.blended(mode, cut);
        p.package.default_value(pass, "AlphaTest", DefaultValue::Bool(test));
        p.package.default_value(pass, "AlphaRef", DefaultValue::Byte(61));
        pass
    });
    let (mut game, id) = open("masked-shader-combiner", &[&p]);
    for (case, material, blending, reference, stages) in [
        ("cut", cut, Blending::Masked, Some(127), Some(wire)),
        ("faded", faded, Blending::Masked, Some(127), Some(wire)),
        ("polished", polished, Blending::Masked, Some(127), Some(chrome)),
        ("dyed", dyed, Blending::Masked, Some(127), Some(dye)),
        ("plain", plain, Blending::Opaque, None, Some(wire)),
        ("untested", untested, Blending::Opaque, None, Some(wire)),
        ("blended", blended, Blending::Alpha, None, Some(wire)),
        ("tested", tested, Blending::Masked, Some(61), Some(wire)),
    ] {
        let (source, state) = game.material_source(id, material).expect(case);
        assert_eq!((state.blending, state.alpha_ref, state.color_blend), (Some(blending), reference, material == faded), "{case}");
        assert_eq!(source.stages, stages.map(|root| (id, export_index(root).unwrap())), "{case}");
        if ![polished, dyed].contains(&material) {
            assert_eq!(drawn(&mut game, id, material).0, OWN, "{case}");
        }
    }
}

#[test]
fn an_alpha_test_reads_the_combined_alpha_in_either_order() {
    const REFERENCE: u8 = 100;
    const DYE: [u8; 4] = [128, 255, 255, 200];
    const TEXELS: [[u8; 4]; 2] = [[200, 20, 30, 128], [200, 20, 30, 255]];
    const PRODUCT: [[u8; 4]; 2] = [[100, 20, 30, 100], [100, 20, 30, 200]];
    let mut p = Paint::new("Grates");
    declare_alpha_test(&mut p);
    let base = p.picture("Base", [2, 1], &TEXELS.map(|[r, g, b, a]| [b, g, r, a]));
    let dye = p.solid(DYE);
    let (_, env) = p.reflection();
    let mut cases = Vec::new();
    for (case, other) in [("constant", dye), ("cube", env)] {
        for sides in [[other, base], [base, other]] {
            let product = p.multiply(sides);
            for (mode, blending) in [(FrameBufferBlending::Overwrite, Blending::Masked), (FrameBufferBlending::AlphaBlend, Blending::Alpha)] {
                cases.push((case, alpha_tested(&mut p, mode, REFERENCE, product), product, blending));
            }
        }
    }
    let (mut game, id) = open("tested-combiners", &[&p]);
    let at = |object| (id, export_index(object).unwrap());
    for (case, material, product, blending) in cases {
        let (source, state) = game.material_source(id, material).expect(case);
        assert_eq!((source.stages, state.blending, state.alpha_ref), (Some(at(product)), Some(blending), Some(REFERENCE)), "{case}");
        assert_eq!(state.combiner_color, None, "{case}");
        let program = game.combiner_program(at(product)).unwrap();
        let drawn = TEXELS.map(|texel| program.rgba(|input| if input.picture.cube { DYE } else { texel }));
        assert_eq!(drawn, PRODUCT, "{case}");
        assert_eq!(drawn.map(|[.., alpha]| alpha > REFERENCE), [false, true], "{case}");
    }
}

#[test]
fn only_a_colour_that_starts_at_a_cube_has_no_flat_picture_without_its_stages() {
    let mut p = Paint::new("Mirrors");
    declare_alpha_test(&mut p);
    let base = p.picture("Base", [2, 1], &[[30, 20, 200, 128], [30, 20, 200, 90]]);
    let mask = p.texture("Mask", OWN);
    let dye = p.solid([128, 255, 255, 200]);
    let (_, env) = p.reflection();
    let (_, other) = p.reflection();
    let oblong = p.picture("Oblong", [2, 1], &[[9; 4]; 2]);
    let broken = p.cube([oblong; 6]);
    let mirror = p.mover("TexEnvMap");
    let broken = p.moved(mirror, broken, []);
    let [first, second, no_face_first, no_face_second, dyed, two_cubes] =
        [[env, base], [base, env], [broken, base], [base, broken], [dye, base], [env, other]].map(|sides| p.multiply(sides));
    let glass = p.shader("Glass", first, mask);
    let mut cases = vec![("a cube below an opacity", glass, first, true)];
    for (case, product, cube_base) in [
        ("cube first", first, true), ("cube second", second, false), ("broken cube first", no_face_first, true),
        ("broken cube second", no_face_second, false), ("constant first", dyed, false), ("two cubes", two_cubes, true),
    ] {
        let tested = alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, product);
        cases.extend([product, tested].map(|material| (case, material, product, cube_base)));
    }
    let (mut game, id) = open("cube-bases", &[&p]);
    let at = |object| (id, export_index(object).unwrap());
    for (case, material, product, cube_base) in cases {
        let (source, _) = game.material_source(id, material).expect(case);
        let root = if material == glass { glass } else { product };
        assert_eq!((source.stages, source.cube_base), (Some(at(root)), cube_base), "{case}");
        assert_eq!(game.material_texture(id, material, TextureDecode::Keep).is_none(), cube_base, "{case}");
        if [second, no_face_second].contains(&product) {
            assert_eq!(source.texture, Some(at(base)), "{case}");
            assert_eq!(drawn(&mut game, id, material).0, [128, 90], "{case}");
        }
        if material == glass || [dyed, two_cubes].contains(&product) {
            continue;
        }
        let UnlitPicture { picture, state, .. } = game.unlit_picture(id, material).expect(case);
        assert_eq!(rgba_of(picture.image()), [[200, 20, 30, 128], [200, 20, 30, 90]].concat(), "{case}");
        assert_eq!(state.alpha_ref, (material != product).then_some(100), "{case}");
        let (icon, _) = game.ui_texture(id, material).expect(case);
        let cut = if material == product { [200, 20, 30, 255] } else { [0; 4] };
        assert_eq!(&icon.data.unwrap()[..8], [[200, 20, 30, 255], cut].concat(), "{case}");
    }
    for material in [two_cubes, env] {
        assert!(game.ui_texture(id, material).is_none() && game.unlit_picture(id, material).is_none());
    }
}

#[test]
fn an_alpha_tested_combiner_keeps_its_flat_picture_where_the_stages_would_lose_something() {
    let mut p = Paint::new("Grates");
    declare_alpha_test(&mut p);
    p.declare_glow();
    for layer in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, layer, PropertyType::Object, 0);
    }
    let [base, glow, mask] = [BASE, FIRST, OWN].map(|alphas| p.texture("Drawn", alphas));
    let dye = p.solid([128, 255, 255, 200]);
    let (_, env) = p.reflection();
    let [product, reversed, constants] = [[base, dye], [dye, base], [dye, dye]].map(|sides| p.multiply(sides));
    let polished = |p: &mut Paint, color, mask| p.object(p.shader, "Polished", [("Diffuse", color), ("Specular", env), ("SpecularityMask", mask)]);
    let shiny = polished(&mut p, product, mask);
    let [unmasked, dimmed] = [0, dye].map(|mask| polished(&mut p, product, mask));
    let shiny_reversed = polished(&mut p, reversed, mask);
    let unlit = p.object(p.shader, "Polished", [("Diffuse", product), ("Specular", dye), ("SpecularityMask", mask)]);
    let lamp = p.glowing([product, glow], mask, 0);
    let masked = p.shader("Masked", product, mask);
    let switch = p.mover("MaterialSwitch");
    let switched = p.object(switch, "Drawn", [("Material", product)]);
    let [shiny, unmasked, dimmed, shiny_reversed, unlit, lamp, masked, switched, constants] = [shiny, unmasked, dimmed, shiny_reversed, unlit, lamp, masked, switched, constants]
        .map(|material| alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, material));
    let (mut game, id) = open("tested-combiner-fallbacks", &[&p]);
    let at = |object| (id, export_index(object).unwrap());
    let shine = Some(SpecularMask::Texture(at(mask)));
    for (case, material, stages, reflection) in [
        ("a separate reflection mask", shiny, None, shine),
        ("a reflection without a mask", unmasked, Some(product), Some(SpecularMask::None)),
        ("a constant reflection mask", dimmed, Some(product), Some(SpecularMask::Constant(200))),
        ("a reflection the flat picture never had", shiny_reversed, Some(reversed), None),
        ("a mask without a reflection picture", unlit, Some(product), None),
        ("a masked glow", lamp, None, None),
        ("a separate opacity", masked, None, None),
        ("an untracked switch", switched, None, None),
        ("two constants", constants, None, None),
    ] {
        let (source, state) = game.material_source(id, material).expect(case);
        assert_eq!((source.stages, source.specular.map(|layer| layer.mask)), (stages.map(at), reflection), "{case}");
        assert_eq!((state.blending, state.alpha_ref), (Some(Blending::Masked), Some(100)), "{case}");
        let kept = (material == lamp).then_some(GlowSource::Baked([at(glow), at(mask)]));
        assert_eq!(source.glow, kept, "{case}");
        assert_eq!(source.opacity, (material == masked).then_some(Opacity::Texture(at(mask))), "{case}");
    }
    let (tracked, _) = game.with_material_choices(&mut MaterialChoices::default(), |game| game.material_source(id, switched));
    assert_eq!(tracked.unwrap().0.stages, Some(at(product)));
}

#[test]
fn a_window_keeps_an_imported_reflection_with_the_constant_first() {
    let mut sky = Paint::new("Clouds");
    let (cube, env) = sky.reflection();
    let dim = sky.solid([47, 56, 73, 0]);
    sky.multiply([dim, env]);

    let mut p = Paint::new("Windows");
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let shine = p.package.import("Clouds", ("Clouds", "Combiner"), "Product");
    let (base, mask) = (p.texture("Frame", BASE), p.texture("Glass", OWN));
    let panel = p.object(p.shader, "Window", [("Diffuse", base), ("Specular", shine), ("SpecularityMask", mask)]);
    let (mut game, id) = open("window-reflection", &[&p, &sky]);
    let (alpha, source, state) = drawn(&mut game, id, panel);
    let (clouds, _) = game.export_by_path("Clouds.Sky").unwrap();
    let specular = source.specular.unwrap();
    assert_eq!(specular.picture.texture, (clouds, export_index(cube).unwrap()));
    assert_eq!(specular.mask, SpecularMask::Texture((id, export_index(mask).unwrap())));
    assert_eq!((alpha, state.color, source.opacity), (OWN, None, None));
    let (image, params) = game.specular_layer(source).unwrap();
    assert_eq!((params.mode, params.coords, params.world), (SpecularMode::BaseAlpha, SpecularCoords::Cube, true));
    assert_eq!(image.into_first_frame().data.unwrap(), (100..106).flat_map(|a| [47, 56, 73, a]).collect::<Vec<_>>());
}

#[test]
fn an_imported_reflection_scales_its_tint_before_it_rounds_and_saturates() {
    const ALPHAS: [u8; 6] = [0, 17, 100, 128, 254, 255];
    const FACES: [[u8; 3]; 6] = [[1, 1, 1], [2, 2, 2], [100, 60, 3], [100, 100, 100], [200, 200, 200], [255, 255, 255]];
    const PLAIN: [[u8; 3]; 6] = [[0, 1, 0], [0, 2, 1], [1, 47, 39], [24, 78, 39], [47, 157, 78], [60, 200, 100]];
    const DOUBLE: [[u8; 3]; 6] = [[0, 2, 1], [1, 3, 2], [1, 94, 78], [47, 157, 78], [94, 255, 157], [120, 255, 200]];
    const FOURFOLD: [[u8; 3]; 6] = [[1, 3, 2], [2, 6, 3], [3, 188, 157], [94, 255, 157], [188, 255, 255], [240, 255, 255]];
    let with_alpha = |colors: [[u8; 3]; 6]| -> [[u8; 4]; 6] { std::array::from_fn(|face| [colors[face][0], colors[face][1], colors[face][2], ALPHAS[face]]) };
    let mut sky = Paint::new("Clouds");
    for flag in ["Modulate2X", "Modulate4X"] {
        sky.package.property(sky.combiner, flag, PropertyType::Bool, 0);
    }
    let (cube, env) = sky.reflecting(with_alpha(FACES));
    let dim = sky.solid([60, 200, 100, 9]);
    let mut p = Paint::new("Windows");
    p.package.property(p.shader, "Specular", PropertyType::Object, 0);
    let base = p.texture("Frame", BASE);
    let cases = [([false, false], 1, PLAIN), ([true, false], 2, DOUBLE), ([false, true], 4, FOURFOLD), ([true, true], 4, FOURFOLD)].map(|(flags, scale, expected)| {
        let panels = [("Cube", [env, dim]), ("Constant", [dim, env])].map(|(first, [material1, material2])| {
            let name = format!("{first}{}{}", u8::from(flags[0]), u8::from(flags[1]));
            let product = sky.object(sky.combiner, &name, [("Material1", material1), ("Material2", material2)]);
            sky.package.default_value(product, "CombineOperation", DefaultValue::Byte(ColorOperation::Multiply as u8));
            for (flag, on) in ["Modulate2X", "Modulate4X"].into_iter().zip(flags) {
                sky.package.default_value(product, flag, DefaultValue::Bool(on));
            }
            let shine = p.package.import("Clouds", ("Clouds", "Combiner"), &name);
            p.object(p.shader, "Window", [("Diffuse", base), ("Specular", shine)])
        });
        (panels, scale, expected)
    });
    let (mut game, id) = open("scaled-reflection", &[&p, &sky]);
    let (clouds, _) = game.export_by_path("Clouds.Sky").unwrap();
    for (panels, scale, expected) in cases {
        let sources = panels.map(|panel| game.material_source(id, panel).unwrap().0.specular.unwrap());
        assert_eq!(sources[0], sources[1]);
        for source in sources {
            assert_eq!((source.picture.texture, source.tint), ((clouds, export_index(cube).unwrap()), Some([60 * scale, 200 * scale, 100 * scale])));
            assert_eq!(game.specular_image(source).unwrap().into_first_frame().data.unwrap(), with_alpha(expected).concat());
        }
    }
}

fn top_level(face: u8) -> ([u32; 2], Vec<[u8; 4]>) {
    ([2, 2], (4 * face..).take(4).map(|n| [10 + n, 5 * (10 + n), 100 + n, 200 + n]).collect())
}

fn small_level(face: u8) -> ([u32; 2], Vec<[u8; 4]>) {
    ([1, 1], vec![[60 + face, 5 * (40 + face), 30 + face, 90 + face]])
}

fn direct_and_tinted_cubes(folder: &str, levels: impl Fn(u8) -> Vec<([u32; 2], Vec<[u8; 4]>)>) -> [Option<Image>; 2] {
    let mut p = Paint::new("Chrome");
    p.package.property(p.texture, "LODSet", PropertyType::Byte, 0);
    p.package.int_property(p.texture, "MinLOD", 0);
    let faces = [0, 1, 2, 3, 4, 5].map(|face| {
        let mips = levels(face).into_iter().map(|(size, rgba)| (size, rgba.into_iter().flat_map(|[r, g, b, a]| [b, g, r, a]).collect()));
        let texture = p.package.texture(p.texture, "Face", mips.collect());
        p.package.default_value(texture, "Format", DefaultValue::Byte(5));
        texture
    });
    p.package.default_value(faces[0], "LODSet", DefaultValue::Byte(2));
    p.package.default_int(faces[0], "MinLOD", 1);
    let cube = p.cube(faces);
    let (mut game, id) = open(folder, &[&p]);
    let texture = (id, export_index(cube).unwrap());
    let picture = StagePicture { texture, cube: true, wet: None };
    let direct = game.stage_image(picture);
    let tint = Some([510, 51, 255]);
    let tinted = game.specular_image(SpecularSource { picture, combine: None, env_map: None, mask: SpecularMask::None, tint, stages: None });
    [direct, tinted].map(|picture| picture.map(Picture::into_first_frame))
}

fn assert_cube_levels([direct, tinted]: [Option<Image>; 2], count: u32, levels: impl Fn(u8) -> Vec<([u32; 2], Vec<[u8; 4]>)>) {
    let texels: Vec<_> = (0..6).flat_map(levels).flat_map(|(_, rgba)| rgba).collect();
    let dimmed: Vec<_> = texels.iter().map(|&[r, g, b, a]| [2 * r, g / 5, b, a]).collect();
    for (image, expected) in [(direct, texels), (tinted, dimmed)] {
        let image = image.unwrap();
        let descriptor = &image.texture_descriptor;
        assert_eq!((descriptor.size.width, descriptor.size.height, descriptor.size.depth_or_array_layers), (2, 2, 6));
        assert_eq!((descriptor.mip_level_count, descriptor.format), (count, wgpu_types::TextureFormat::Rgba8UnormSrgb));
        assert_eq!(image.data_order, wgpu_types::TextureDataOrder::LayerMajor);
        assert_eq!(image.texture_view_descriptor.as_ref().unwrap().dimension, Some(wgpu_types::TextureViewDimension::Cube));
        let ImageSampler::Descriptor(sampler) = &image.sampler else { panic!("no cube sampler") };
        assert_eq!(sampler.label.as_deref(), Some("lod set 2 1"));
        assert_eq!(sampler.lod_min_clamp, if count > 1 { 1.0 } else { 0.0 });
        assert_eq!(image.data.unwrap(), expected.concat());
    }
}

#[test]
fn a_cube_keeps_the_saved_levels_of_each_face_and_tints_them_once() {
    let levels = |face| vec![top_level(face), small_level(face)];
    assert_cube_levels(direct_and_tinted_cubes("cube-levels", levels), 2, levels);
}

#[test]
fn a_cube_keeps_only_the_levels_that_every_face_has() {
    let uneven = |face| if face == 4 { vec![top_level(face)] } else { vec![top_level(face), small_level(face)] };
    assert_cube_levels(direct_and_tinted_cubes("cube-uneven-levels", uneven), 1, |face| vec![top_level(face)]);
    let wrong = |face| vec![top_level(face), if face == 3 { top_level(face) } else { small_level(face) }];
    assert_cube_levels(direct_and_tinted_cubes("cube-bad-level", wrong), 1, |face| vec![top_level(face)]);
}

#[test]
fn repeated_dxt_cube_faces_keep_saved_blocks_below_four_texels() {
    let mut p = Paint::new("Chrome");
    let mips = [(4, 0xf800_u16), (2, 0x07e0), (1, 0x001f)].map(|(side, endpoint)| {
        let [lo, hi] = endpoint.to_le_bytes();
        ([side; 2], vec![lo, hi, 0, 0, 0, 0, 0, 0])
    });
    let face = p.package.texture(p.texture, "Face", Vec::from(mips));
    p.package.default_value(face, "Format", DefaultValue::Byte(3));
    let cube = p.cube([face; 6]);
    let (mut game, id) = open("cube-blocks", &[&p]);
    let texture = (id, export_index(cube).unwrap());
    let image = game.cube_picture(texture, None, TextureDecode::Rgba).unwrap();
    assert_eq!(image.texture_descriptor.format, wgpu_types::TextureFormat::Rgba8UnormSrgb);
    let face = [[255, 0, 0, 255].repeat(16), [0, 255, 0, 255].repeat(4), vec![0, 0, 255, 255]].concat();
    assert_eq!(image.texture_descriptor.mip_level_count, 3);
    assert_eq!(image.data.unwrap(), face.repeat(6));

    let tinted = game.cube_picture(texture, Some([128, 64, 32]), TextureDecode::Keep).unwrap();
    let face = [[128, 0, 0, 255].repeat(16), [0, 64, 0, 255].repeat(4), vec![0, 0, 32, 255]].concat();
    assert_eq!(tinted.texture_descriptor.format, wgpu_types::TextureFormat::Rgba8UnormSrgb);
    assert_eq!(tinted.data.unwrap(), face.repeat(6));
}

#[test]
fn compressed_cubes_with_tiny_or_mixed_faces_decode_all_six() {
    for (side, mixed) in [(2, false), (4, true)] {
        let mut p = Paint::new("Chrome");
        let faces = std::array::from_fn(|i| {
            let alpha = mixed && i == 5;
            let block = [0, 0xf8, 0, 0, 0, 0, 0, 0];
            let data = if alpha { [[0x77; 8], block].concat() } else { block.to_vec() };
            let face = p.package.texture(p.texture, "Face", vec![([side; 2], data)]);
            p.package.default_value(face, "Format", DefaultValue::Byte(if alpha { 7 } else { 3 }));
            face
        });
        let cube = p.cube(faces);
        let (mut game, id) = open(&format!("cube-decode-{side}"), &[&p]);
        let texture = (id, export_index(cube).unwrap());
        let image = game.stage_image(StagePicture { texture, cube: true, wet: None }).unwrap().into_first_frame();
        let area = (side * side) as usize;
        let mut expected = [255, 0, 0, 255].repeat(5 * area);
        expected.extend([255, 0, 0, if mixed { 119 } else { 255 }].repeat(area));
        assert_eq!(image.texture_descriptor.format, wgpu_types::TextureFormat::Rgba8UnormSrgb);
        assert_eq!(image.data.unwrap(), expected);
    }
}

#[test]
fn a_cube_keeps_the_saved_dxt_blocks_of_each_face() {
    use wgpu_types::TextureFormat::{Bc1RgbaUnormSrgb, Bc2RgbaUnormSrgb, Bc3RgbaUnormSrgb};
    for (byte, block, format) in [(3, 8, Bc1RgbaUnormSrgb), (7, 16, Bc2RgbaUnormSrgb), (8, 16, Bc3RgbaUnormSrgb)] {
        let mut p = Paint::new("Chrome");
        let (mut words, mut blocks) = (0_u16.., Vec::new());
        let faces = [0; 6].map(|_| {
            let mips = [(8, 4), (4, 1), (2, 1), (1, 1)].map(|(side, count)| {
                let level: Vec<u8> = words.by_ref().take(count * block / 2).flat_map(u16::to_le_bytes).collect();
                blocks.extend_from_slice(&level);
                ([side; 2], [level.as_slice(), &[0xee; 5]].concat())
            });
            let face = p.package.texture(p.texture, "Face", Vec::from(mips));
            p.package.default_value(face, "Format", DefaultValue::Byte(byte));
            face
        });
        let cube = p.cube(faces);
        let (mut game, id) = open(&format!("cube-dxt-{byte}"), &[&p]);
        let texture = (id, export_index(cube).unwrap());
        let image = game.stage_image(StagePicture { texture, cube: true, wet: None }).unwrap().into_first_frame();
        let descriptor = &image.texture_descriptor;
        assert_eq!((descriptor.format, descriptor.mip_level_count), (format, 4));
        assert_eq!((descriptor.size.width, descriptor.size.height, descriptor.size.depth_or_array_layers), (8, 8, 6));
        assert_eq!(image.data_order, wgpu_types::TextureDataOrder::LayerMajor);
        assert_eq!(image.data.unwrap(), blocks, "{format:?}");
    }
}

#[test]
fn a_cube_needs_square_faces_of_one_size() {
    let oblong = |_| vec![([2, 1], vec![[9; 4]; 2])];
    let mixed = |face| vec![if face == 4 { small_level(face) } else { top_level(face) }];
    assert!(direct_and_tinted_cubes("cube-oblong", oblong).iter().all(Option::is_none));
    assert!(direct_and_tinted_cubes("cube-mixed-sizes", mixed).iter().all(Option::is_none));
}

#[test]
fn a_reflection_that_mixes_water_and_a_cube_keeps_both_and_its_masks() {
    const WATER: [u8; 3] = [100, 20, 10];
    const SKY: [u8; 3] = [200, 150, 40];
    let mut p = Paint::new("Pool");
    for field in ["Specular", "SpecularityMask", "Detail"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.combiner, "InvertMask", PropertyType::Bool, 0);
    let (water, texels) = p.ripples();
    let (sky, shine) = p.reflecting([[SKY[2], SKY[1], SKY[0], 255]; 6]);
    let [base, gloss, grain, cover] = [BASE, OWN, FIRST, [0, 255]].map(|alphas| p.texture("Glass", alphas));
    let mut cases = Vec::new();
    for (inputs, invert, colors) in [
        ([water, shine], false, [WATER, SKY]),
        ([water, shine], true, [SKY, WATER]),
        ([shine, water], false, [SKY, WATER]),
        ([shine, water], true, [WATER, SKY]),
    ] {
        let mix = p.mixed(inputs, cover);
        p.package.default_value(mix, "InvertMask", DefaultValue::Bool(invert));
        for (mask, detail) in [(gloss, 0), (gloss, grain), (base, 0), (base, grain)] {
            let pane = p.object(p.shader, "Pane", [("Diffuse", base), ("Opacity", base), ("Specular", mix), ("SpecularityMask", mask), ("Detail", detail)]);
            cases.push((pane, mix, mask, detail, colors));
        }
    }

    let (mut game, id) = open("mixed-reflection", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (pane, mix, mask, detail, colors) in cases {
        let (alpha, source, state) = drawn(&mut game, id, pane);
        assert_eq!((alpha, state.blending, state.specular_uv.len()), (BASE, Some(Blending::Alpha), 0));
        assert_eq!((source.texture, source.stages, source.opacity), (Some(at(base)), None, None));
        assert_eq!(source.detail, (detail != 0).then(|| at(detail)));
        let (mask, mode) = if mask == base { (SpecularMask::BaseAlpha, SpecularMode::BaseAlpha) } else { (SpecularMask::Texture(at(mask)), SpecularMode::GlowAlpha) };
        let picture = StagePicture { texture: at(texels), cube: false, wet: None };
        let fallback = SpecularSource { picture, combine: None, env_map: None, mask, tint: None, stages: Some(at(mix)) };
        assert_eq!(source.specular, Some(fallback));
        let (picture, params) = game.specular_layer(source).unwrap();
        assert_eq!((params.mode, params.coords), (mode, SpecularCoords::BaseUv));
        let (image, clock) = picture.into_parts();
        assert!(clock.is_none());
        assert_eq!(image.data.unwrap()[..3], WATER);
        let glow = game.source_layers(source, TextureDecode::Keep).unwrap().glow.map(|glow| glow.into_first_frame().data.unwrap());
        assert_eq!(glow.map(|glow| [glow[3], glow[7]]), (mode == SpecularMode::GlowAlpha).then_some(OWN));

        let program = game.combiner_program(at(mix)).unwrap();
        let shown = [0, 4].map(|texel| {
            let [r, g, b, _] = program.rgba(|input| {
                let pixels = game.stage_image(input.picture).unwrap().into_first_frame().data.unwrap();
                let start = if input.picture.texture == at(cover) { texel } else { 0 };
                std::array::from_fn(|channel| pixels[start + channel])
            });
            [r, g, b]
        });
        assert_eq!(shown, colors);
        let inputs: Vec<_> = program.stages.into_iter().filter_map(|stage| stage.texture).collect();
        assert_eq!(inputs.len(), 3);
        let cube = inputs.iter().find(|input| input.picture.cube).unwrap();
        assert_eq!((cube.picture.texture, cube.env_map), (at(sky), Some(0)));
        let wet = inputs.iter().find(|input| input.picture.wet.is_some()).unwrap();
        assert_eq!((wet.picture.texture, wet.picture.wet), (at(texels), Some(at(water))));
        let (image, clock) = game.stage_image(wet.picture).unwrap().into_parts();
        let (first, mut clock) = (image.data.unwrap(), clock.unwrap());
        let mut next = first.clone();
        assert!(clock.tick(0.04, 0.04));
        clock.write(&mut next);
        assert_ne!(first, next);
    }
}

#[test]
fn the_shader_shares_only_the_outer_mapping_between_diffuse_and_reflection() {
    let mut p = Paint::new("Coating");
    p.package.property(p.shader, "Specular", PropertyType::Object, 0);
    let [base, film] = [BASE, OWN].map(|a| p.texture("Layer", a));
    let [pan, scale] = ["TexPanner", "TexScaler"].map(|class| p.mover(class));
    let diffuse = p.moved(scale, base, [("UScale", 0.5), ("VScale", 1.0)]);
    let shine = p.moved(scale, film, [("UScale", 0.25), ("VScale", 1.0)]);
    let panels = [film, shine].map(|image| {
        let surface = p.object(p.shader, "Panel", [("Diffuse", diffuse), ("Specular", image)]);
        p.moved(pan, surface, PAN)
    });
    let (mut game, id) = open("separate-reflection-mapping", &[&p]);
    for (surface, scale) in panels.into_iter().zip([1.0, 4.0]) {
        let (source, state) = game.material_source(id, surface).unwrap();
        assert_eq!(specular_params(source).unwrap().coords, SpecularCoords::BaseUv);
        for (seconds, shift) in [(0.0, 0.0), (1.0, 0.25)] {
            let row = |uv: &[UvModifier]| p2_assets::uv_matrix(uv, seconds, [2.0, 1.0])[0];
            assert_eq!(row(&state.uv), [2.0, 0.0, 2.0 * shift]);
            assert_eq!(row(&state.specular_uv), [scale, 0.0, scale * shift]);
        }
    }
}

#[test]
fn a_flat_reflection_plays_its_own_wet_texture_beside_a_still_base() {
    let mut p = Paint::new("Lava");
    p.package.property(p.shader, "Specular", PropertyType::Object, 0);
    let (water, texels) = p.ripples();
    let rock = p.texture("Rock", BASE);
    let scaler = p.mover("TexScaler");
    let [diffuse, shine] = [rock, water].map(|input| p.moved(scaler, input, [("UScale", 0.5), ("VScale", 0.5)]));
    let [lava, bare] = [shine, texels].map(|specular| p.object(p.shader, "Lava", [("Diffuse", diffuse), ("Specular", specular)]));
    let (mut game, id) = open("wet-reflection", &[&p]);
    let half = [UvModifier::Scaler { scale: [0.5; 2], offset: [0.0; 2] }];
    let [wet, still] = [(lava, &half[..]), (bare, &half[..0])].map(|(surface, specular_uv)| {
        let (source, state) = game.material_source(id, surface).unwrap();
        assert_eq!((state.blending, state.uv.as_slice(), state.specular_uv.as_slice()), (Some(Blending::Opaque), &half[..], specular_uv));
        assert!(game.source_layers(source, TextureDecode::Keep).unwrap().picture.into_parts().1.is_none());
        let (picture, params) = game.specular_layer(source).unwrap();
        assert_eq!((params.mode, params.coords), (SpecularMode::Add, SpecularCoords::BaseUv));
        picture.into_parts()
    });
    assert!(still.1.is_none());
    let (source, _) = game.material_source(id, water).unwrap();
    let base = game.source_layers(source, TextureDecode::Keep).unwrap().picture.into_parts();
    let [(mut shown, mut clock), (mut expected, mut base_clock)] = [wet, base].map(|(image, clock)| (image.data.unwrap(), clock.expect("a moving picture")));
    assert!(matches!(clock, ImageAnimation::Procedural(_)));
    assert_eq!(shown, expected);
    for _ in 0..2 {
        let before = shown.clone();
        assert!(clock.tick(0.04, 0.04) && base_clock.tick(0.04, 0.04));
        clock.write(&mut shown);
        base_clock.write(&mut expected);
        assert_ne!(shown, before);
        assert_eq!(shown, expected);
    }
}

#[test]
fn a_reflection_runs_in_stages_only_with_one_cube_over_a_plain_base() {
    let mut p = Paint::new("Pool");
    p.package.property(p.shader, "Specular", PropertyType::Object, 0);
    let [panner, channel, switch] = ["TexPanner", "TexCoordSource", "MaterialSwitch"].map(|class| p.mover(class));
    let vertex = p.package.class("VertexColor", None);
    let vertex = p.package.object(vertex, "Vertices");
    let (water, _) = p.ripples();
    let [shine, other_shine] = [(); 2].map(|()| p.reflection().1);
    let [base, grain, cover] = [BASE, FIRST, [0, 255]].map(|alphas| p.texture("Glass", alphas));
    let dim = p.solid([47, 56, 73, 0]);
    let [moving_water, moving_grain, moving_base] = [water, grain, base].map(|input| p.moved(panner, input, PAN));
    let [first_stream, second_stream] = [0, 1].map(|stream| p.on_stream(channel, stream, water));
    let [switched_water, switched_shine, switched_cover] = [water, shine, cover].map(|input| p.object(switch, "Drawn", [("Material", input)]));

    let (mix, reversed) = (p.mixed([water, shine], cover), p.mixed([shine, water], cover));
    let inner_switch = p.mixed([water, switched_shine], cover);
    let nested = p.mixed([mix, moving_grain], cover);
    let mut deep = nested;
    for _ in 0..2 {
        deep = p.mixed([deep, moving_grain], cover);
    }
    let multiplied_alpha = p.mixed([water, shine], cover);
    p.package.default_value(multiplied_alpha, "AlphaOperation", DefaultValue::Byte(AlphaOperation::Multiply as u8));
    let product = p.multiply([base, grain]);
    let pane = |p: &mut Paint, diffuse, specular| p.object(p.shader, "Pane", [("Diffuse", diffuse), ("Opacity", diffuse), ("Specular", specular)]);

    let plain = pane(&mut p, base, mix);
    let blended = p.blended(FrameBufferBlending::AlphaBlend, plain);
    let mut staged = vec![("the plain mix", plain, mix), ("a final blend", blended, mix)];
    for (case, mixture) in [
        ("the cube first", reversed),
        ("a moving input", p.mixed([moving_water, shine], cover)),
        ("the first stream by name", p.mixed([first_stream, shine], cover)),
        ("an inner Combiner", nested),
        ("a cube in a nested colour", p.mixed([mix, grain], cover)),
        ("only the alpha mask is a cube", p.mixed([moving_grain, water], shine)),
    ] {
        staged.push((case, pane(&mut p, base, mixture), mixture));
    }

    let mut flat = Vec::new();
    for (case, specular, cube) in [
        ("a tinted cube", p.multiply([shine, dim]), true),
        ("a cube alone", shine, true),
        ("two still bitmaps", p.mixed([base, grain], cover), false),
        ("water without a cube", p.mixed([moving_water, grain], cover), false),
        ("two cubes", p.mixed([shine, other_shine], cover), true),
        ("a second stream", p.mixed([second_stream, shine], cover), false),
        ("vertex alpha", p.mixed([water, shine], vertex), false),
        ("a switched first input", p.mixed([switched_water, shine], cover), false),
        ("a switched cube", inner_switch, false),
        ("a switched mask", p.mixed([water, shine], switched_cover), false),
        ("a switch in an inner Combiner", p.mixed([inner_switch, moving_grain], cover), false),
        ("another alpha operation", multiplied_alpha, false),
        ("too many stages", deep, false),
        ("a panner above", p.moved(panner, mix, PAN), false),
        ("a stream above", p.on_stream(channel, 1, mix), false),
        ("a switch above", p.object(switch, "Drawn", [("Material", mix)]), false),
    ] {
        flat.push((case, pane(&mut p, base, specular), cube));
    }
    for (specular, cube) in [(mix, false), (reversed, true)] {
        let plain = pane(&mut p, base, specular);
        flat.extend([
            ("a combined base", pane(&mut p, product, specular), cube),
            ("a wet base", pane(&mut p, water, specular), cube),
            ("a moving base", pane(&mut p, moving_base, specular), cube),
            ("an outer panner", p.moved(panner, plain, PAN), cube),
            ("an outer stream", p.on_stream(channel, 1, plain), cube),
        ]);
    }

    let (mut game, id) = open("mixed-reflection-controls", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (case, material, mixture) in staged {
        let specular = game.material_source(id, material).unwrap().0.specular.unwrap();
        assert_eq!((specular.stages, specular.picture.cube), (Some(at(mixture)), false), "{case}");
    }
    for (case, material, cube) in flat {
        let specular = game.material_source(id, material).unwrap().0.specular.unwrap();
        assert_eq!((specular.stages, specular.picture.cube), (None, cube), "{case}");
    }
}

#[test]
fn the_reflection_mask_cannot_replace_the_diffuse_opacity() {
    let mut p = Paint::new("Windows");
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let base = p.texture("Glass", [0, 192]);
    let mask = p.picture("Shine", [1, 1], &[[51, 52, 53, 81]]);
    let (_, sky) = p.reflection();
    let [pane, mirror, solid] = [(base, mask), (base, base), (0, mask)].map(|(alpha, gloss)| {
        p.object(p.shader, "Pane", [("Diffuse", base), ("Opacity", alpha), ("Specular", sky), ("SpecularityMask", gloss)])
    });
    let (mut game, id) = open("glass-reflection-mask", &[&p]);
    let (alpha, source, state) = drawn(&mut game, id, pane);
    assert_eq!(alpha, [0, 192]);
    assert!(state.shader_opacity && state.opacity.is_none());
    assert_eq!(state.blending, Some(Blending::Alpha));
    assert_eq!(game.specular_layer(source).unwrap().1.mode, SpecularMode::GlowAlpha);
    let shine = game.source_layers(source, TextureDecode::Keep).unwrap().glow.unwrap().into_first_frame();
    assert_eq!((shine.width(), shine.height()), (1, 1));
    assert_eq!(shine.data.unwrap(), [0, 0, 0, 81]);

    for (surface, expected) in [(mirror, [0, 192]), (solid, [81; 2])] {
        let (alpha, source, _) = drawn(&mut game, id, surface);
        assert_eq!(alpha, expected);
        assert_eq!(game.specular_layer(source).unwrap().1.mode, SpecularMode::BaseAlpha);
        assert!(game.source_layers(source, TextureDecode::Keep).unwrap().glow.is_none());
    }
}

#[test]
fn shared_opacity_preserves_animated_glass_and_an_unscaled_base_below_glow() {
    let mut p = Paint::new("Signs");
    p.declare_glow();
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    p.package.property(p.texture, "MaxFrameRate", PropertyType::Float, 0);
    let [base, film, next, mask] = [BASE, OWN, SECOND, [0, 255]].map(|alpha| p.texture("Glass", alpha));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(next));
    p.package.default_value(film, "MaxFrameRate", DefaultValue::Float(10.0));
    let shine = p.picture("Shine", [2, 1], &[[12, 72, 81, 255]; 2]);
    let lamp = p.glowing([base, shine], mask, base);
    let window = p.object(p.shader, "Screen", [("Diffuse", film), ("Opacity", film), ("Specular", shine), ("SpecularityMask", mask)]);
    let both = p.glowing([base, shine], mask, next);
    p.package.default_value(both, "Specular", DefaultValue::Object(shine));
    p.package.default_value(both, "SpecularityMask", DefaultValue::Object(base));
    let (mut game, id) = open("shared-alpha-moving", &[&p]);
    let screen = game.material_texture(id, window, TextureDecode::Keep).unwrap();
    let (image, clock) = screen.picture.into_parts();
    let mut pixels = image.data.unwrap();
    assert_eq!([pixels[3], pixels[7]], OWN);
    let mut clock = clock.unwrap();
    assert!(clock.tick(0.11, 0.11));
    clock.write(&mut pixels);
    assert_eq!([pixels[3], pixels[7]], SECOND);
    assert_eq!(screen.specular.unwrap().1.mode, SpecularMode::GlowAlpha);
    assert_eq!(&screen.glow.unwrap().into_first_frame().data.unwrap()[..8], [0, 0, 0, 0, 0, 0, 0, 255]);

    let lamp = game.material_texture(id, lamp, TextureDecode::Keep).unwrap();
    assert_eq!(&lamp.picture.into_first_frame().data.unwrap()[..8], [9, 9, 9, BASE[0], 9, 9, 9, BASE[1]]);
    assert_eq!(&lamp.glow.unwrap().into_first_frame().data.unwrap()[..8], [0, 0, 0, 0, 81, 72, 12, 255]);

    let both = game.material_texture(id, both, TextureDecode::Keep).unwrap();
    let pixels = both.picture.into_first_frame().data.unwrap();
    assert_eq!([pixels[3], pixels[7]], SECOND);
    assert_eq!(&both.glow.unwrap().into_first_frame().data.unwrap()[..8], [0, 0, 0, 0, 81, 72, 12, 255]);
    assert!(both.specular.is_none());
}

fn blending_modifier(p: &mut Paint) -> i32 {
    let class = colour_modifier(p);
    p.package.property(class, "AlphaBlend", PropertyType::Bool, 0);
    class
}

fn blending_veil(p: &mut Paint, class: i32, material: i32) -> i32 {
    let veil = veiled(p, class, material);
    p.package.default_value(veil, "AlphaBlend", DefaultValue::Bool(true));
    veil
}

#[test]
fn a_reflection_mask_leaves_the_diffuse_opacity_to_the_pass_that_reads_it() {
    const DOOR: [u8; 8] = [200, 100, 40, 255, 200, 100, 40, 0];
    let mut p = Paint::new("Doors");
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    p.package.property(p.texture, "MaxFrameRate", PropertyType::Float, 0);
    declare_alpha_test(&mut p);
    let (tint, panner) = (blending_modifier(&mut p), p.mover("TexPanner"));
    let (_, sky) = p.reflection();
    let base = p.picture("Door", [2, 1], &[255, 0].map(|a| [40, 100, 200, a]));
    let same_grid = p.texture("Gloss", [0, 255]);
    let larger = p.picture("Gloss", [4, 1], &[0, 0, 255, 255].map(|a| [9, 9, 9, a]));
    let panel = |p: &mut Paint, diffuse, opacity, mask| {
        p.object(p.shader, "Panel", [("Diffuse", diffuse), ("Opacity", opacity), ("Specular", sky), ("SpecularityMask", mask)])
    };

    let mut covered = Vec::new();
    for (mask, alphas) in [(same_grid, vec![0, 255]), (larger, vec![0, 0, 255, 255])] {
        let door = panel(&mut p, base, base, mask);
        let masked = panel(&mut p, base, base, mask);
        p.package.default_value(masked, "OutputBlending", DefaultValue::Byte(1));
        covered.extend([
            ("a tested overwrite", alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, door), alphas.clone()),
            ("a tested addition", alpha_tested(&mut p, FrameBufferBlending::Translucent, 100, door), alphas.clone()),
            ("a masked shader", masked, alphas.clone()),
            ("a blended tint", blending_veil(&mut p, tint, masked), alphas.clone()),
            ("an alpha blend", door, alphas),
        ]);
    }

    let [bare, separate, own] = [0, same_grid, base].map(|opacity| panel(&mut p, base, opacity, same_grid));
    let bare = alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, bare);
    let separate = alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, separate);
    let untested = p.blended(FrameBufferBlending::Overwrite, own);
    let moving = p.moved(panner, base, PAN);
    let moving = panel(&mut p, moving, moving, same_grid);
    let moving = alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, moving);
    let [film, next] = [OWN, SECOND].map(|alphas| p.texture("Film", alphas));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(next));
    p.package.default_value(film, "MaxFrameRate", DefaultValue::Float(10.0));
    let playing = panel(&mut p, film, film, same_grid);
    let playing = alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, playing);

    let (mut game, id) = open("tested-opacity-reflection", &[&p]);
    for (case, material, alphas) in covered {
        let (source, _) = game.material_source(id, material).unwrap();
        assert_eq!(source.base_picture, BasePicture::Original, "{case}");
        assert_eq!(specular_params(source).unwrap().mode, SpecularMode::GlowAlpha, "{case}");
        let layers = game.source_layers(source, TextureDecode::Keep).unwrap();
        assert_eq!(rgba_of(&layers.picture.into_first_frame())[..8], DOOR, "{case}");
        let gloss = layers.glow.unwrap().into_first_frame();
        assert_eq!(gloss.width() as usize, alphas.len(), "{case}");
        let texels: Vec<_> = alphas.iter().map(|&a| [0, 0, 0, a]).collect();
        assert_eq!(rgba_of(&gloss)[..texels.len() * 4], texels.concat(), "{case}");
    }
    for (case, material) in [("no opacity", bare), ("no test", untested)] {
        let (alphas, source, _) = drawn(&mut game, id, material);
        assert_eq!((alphas, source.base_picture), ([0, 255], BasePicture::LastMask), "{case}");
        assert_eq!(specular_params(source).unwrap().mode, SpecularMode::BaseAlpha, "{case}");
    }
    let (alphas, source, _) = drawn(&mut game, id, separate);
    assert_eq!((alphas, source.base_picture), ([0, 255], BasePicture::LastMask));
    assert!(source.opacity.is_some());
    let (alphas, source, state) = drawn(&mut game, id, moving);
    assert_eq!((alphas, source.specular, state.uv.len()), ([255, 0], None, 1));

    let screen = game.material_texture(id, playing, TextureDecode::Keep).unwrap();
    assert_eq!(screen.specular.unwrap().1.mode, SpecularMode::GlowAlpha);
    let (image, clock) = screen.picture.into_parts();
    let (mut pixels, mut clock) = (image.data.unwrap(), clock.unwrap());
    assert_eq!([pixels[3], pixels[7]], OWN);
    assert!(clock.tick(0.11, 0.11));
    clock.write(&mut pixels);
    assert_eq!([pixels[3], pixels[7]], SECOND);
}

#[test]
fn a_reflection_mask_covers_a_tested_or_blended_shader_at_its_own_size_and_clock() {
    let mut gloss = Paint::new("Gloss");
    gloss.picture("Wide", [4, 1], &[0, 0, 255, 255].map(|a| [9, 9, 9, a]));
    let mut p = Paint::new("Signs");
    p.declare_glow();
    declare_alpha_test(&mut p);
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    p.package.property(p.texture, "MaxFrameRate", PropertyType::Float, 0);
    let (tint, panner) = (blending_modifier(&mut p), p.mover("TexPanner"));
    let (_, shine) = p.reflection();
    let base = p.picture("Sign", [2, 1], &[255, 0].map(|a| [40, 100, 200, a]));
    let wide = p.package.import("Gloss", ("Gloss", "Texture"), "Wide");
    let [film, next, same_grid] = [OWN, SECOND, FIRST].map(|alphas| p.texture("Film", alphas));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(next));
    p.package.default_value(film, "MaxFrameRate", DefaultValue::Float(10.0));
    let mixed = p.mixed([same_grid, shine], next);
    let sign = |p: &mut Paint, opacity, reflection, mask| {
        p.object(p.shader, "Sign", [("Diffuse", base), ("Opacity", opacity), ("Specular", reflection), ("SpecularityMask", mask)])
    };
    let masked = |p: &mut Paint, opacity, reflection, mask| {
        let sign = sign(p, opacity, reflection, mask);
        p.package.default_value(sign, "OutputBlending", DefaultValue::Byte(1));
        sign
    };

    let (mut covered, mut controls) = (Vec::new(), Vec::new());
    for (mask, flat) in [(wide, [0, 255]), (film, OWN)] {
        let plain = sign(&mut p, 0, shine, mask);
        let cut = masked(&mut p, 0, shine, mask);
        let tested = alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, plain);
        covered.extend([
            ("a masked shader", cut, mask, flat, None),
            ("a tested overwrite", tested, mask, flat, None),
            ("an alpha blend", p.blended(FrameBufferBlending::AlphaBlend, plain), mask, flat, None),
            ("a modulated blend", p.blended(FrameBufferBlending::AlphaModulate, plain), mask, flat, None),
            ("a blended tint", blending_veil(&mut p, tint, plain), mask, flat, Some(VEIL)),
            ("a tint over a mask", veiled(&mut p, tint, cut), mask, flat, Some(VEIL)),
        ]);
        let glowing = p.glowing([base, same_grid], same_grid, 0);
        for (field, input) in [("Specular", shine), ("SpecularityMask", mask)] {
            p.package.default_value(glowing, field, DefaultValue::Object(input));
        }
        controls.extend([
            ("no test or blend", plain),
            ("an opaque tint", veiled(&mut p, tint, plain)),
            ("an addition", p.blended(FrameBufferBlending::Translucent, plain)),
            ("its own opacity", masked(&mut p, base, shine, mask)),
            ("another opacity", masked(&mut p, same_grid, shine, mask)),
            ("a staged reflection", masked(&mut p, 0, mixed, mask)),
            ("a moving surface", p.moved(panner, cut, PAN)),
            ("a glow", alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, glowing)),
        ]);
    }
    controls.extend([
        ("a mask on the same grid", masked(&mut p, 0, shine, same_grid)),
        ("the diffuse as the mask", masked(&mut p, 0, shine, base)),
        ("no mask", masked(&mut p, 0, shine, 0)),
    ]);

    let (mut game, id) = open("reflection-coverage", &[&p, &gloss]);
    for (case, material, mask, flat, color) in covered {
        let (alphas, source, state) = drawn(&mut game, id, material);
        assert_eq!((alphas, source.base_picture, source.opacity), (flat, BasePicture::Coverage, None), "{case}");
        assert_eq!((state.combiner_color, state.combiner_uv), (color, 0), "{case}");
        assert_eq!(specular_params(source).unwrap().mode, SpecularMode::GlowAlpha, "{case}");
        let program = source.coverage_program().expect(case);
        let inputs: Vec<_> = program.stages.iter().map(|stage| stage.texture.as_ref().unwrap().picture.texture).collect();
        let native = game.export_of(id, mask).unwrap();
        assert_eq!(inputs, [(id, export_index(base).unwrap()), native], "{case}");
        assert_eq!(native.0 == id, mask == film, "{case}");
        assert_eq!(program.rgba(|input| if input.picture.texture == native { [1, 2, 3, 4] } else { [5, 6, 7, 8] }), [5, 6, 7, 4], "{case}");
        let reflected = game.source_layers(source, TextureDecode::Keep).unwrap().glow.unwrap();
        let sampled = game.stage_image(StagePicture { texture: native, cube: false, wet: None }).unwrap();
        for picture in [reflected, sampled] {
            let (image, clock) = picture.into_parts();
            assert_eq!((image.width(), clock.is_some()), if mask == film { (2, true) } else { (4, false) }, "{case}");
        }
    }
    for (case, material) in controls {
        let (source, _) = game.material_source(id, material).expect(case);
        assert!(source.base_picture != BasePicture::Coverage && source.coverage_program().is_none(), "{case}");
    }
}

#[test]
fn a_baked_glow_dims_the_base_once_and_leaves_its_opacity() {
    const COVER: [u8; 4] = [0, 255, 255, 128];
    const RAW: [[u8; 4]; 4] = [[200, 100, 40, 255], [200, 100, 40, 0], [200, 100, 40, 128], [200, 100, 40, 255]];
    const DIMMED: [[u8; 4]; 4] = [[200, 100, 40, 255], [200, 100, 40, 0], [100, 50, 20, 128], [100, 50, 20, 255]];
    const LIT: [[u8; 4]; 4] = [[0; 4], [0; 4], [45, 30, 15, 0], [45, 30, 15, 0]];
    const BY_MASK: [[u8; 4]; 4] = [[200, 100, 40, 0], [0, 0, 0, 255], [0, 0, 0, 255], [100, 50, 20, 128]];
    const MASK_LIT: [[u8; 4]; 4] = [[0; 4], [90, 60, 30, 255], [90, 60, 30, 255], [45, 30, 15, 128]];
    let mut p = Paint::new("Signs");
    p.declare_glow();
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    declare_alpha_test(&mut p);
    let tint = blending_modifier(&mut p);
    let (_, sky) = p.reflection();
    let base = p.picture("Sign", [4, 1], &RAW.map(|[r, g, b, a]| [b, g, r, a]));
    let light = p.picture("Light", [4, 1], &[[30, 60, 90, 9]; 4]);
    let same_grid = p.picture("Cover", [4, 1], &COVER.map(|a| [9, 9, 9, a]));
    let larger = p.picture("Cover", [8, 1], &COVER.map(|a| [[9, 9, 9, a]; 2]).concat());

    let mut cases = Vec::new();
    for (mask, copies) in [(same_grid, 1), (larger, 2)] {
        let sign = p.glowing([base, light], mask, base);
        let masked = p.glowing([base, light], mask, base);
        p.package.default_value(masked, "OutputBlending", DefaultValue::Byte(1));
        let bare = p.glowing([base, light], mask, 0);
        let tested = alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, sign);
        cases.extend([
            ("a tested overwrite", tested, copies, (DIMMED, copies), LIT),
            ("a masked shader", masked, copies, (DIMMED, copies), LIT),
            ("a tested addition", alpha_tested(&mut p, FrameBufferBlending::Translucent, 100, sign), copies, (DIMMED, copies), LIT),
            ("a modulated blend", p.blended(FrameBufferBlending::AlphaModulate, sign), copies, (DIMMED, copies), LIT),
            ("an alpha blend", sign, copies, (RAW, 1), MASK_LIT),
            ("a tested alpha blend", alpha_tested(&mut p, FrameBufferBlending::AlphaBlend, 100, sign), copies, (RAW, 1), MASK_LIT),
            ("a blended tint", blending_veil(&mut p, tint, tested), copies, (RAW, 1), MASK_LIT),
            ("no test", p.blended(FrameBufferBlending::Overwrite, sign), copies, (BY_MASK, copies), MASK_LIT),
            ("no opacity", alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, bare), copies, (BY_MASK, copies), MASK_LIT),
        ]);
    }
    let [own_gloss, other_gloss] = [base, light].map(|gloss| {
        let sign = p.glowing([base, light], same_grid, base);
        p.package.default_value(sign, "Specular", DefaultValue::Object(sky));
        p.package.default_value(sign, "SpecularityMask", DefaultValue::Object(gloss));
        alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, sign)
    });
    let repeated = p.glowing([base; 2], base, base);
    let repeated_tested = alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, repeated);
    let repeated_modulated = p.blended(FrameBufferBlending::AlphaModulate, repeated);
    let repeated_tint = blending_veil(&mut p, tint, repeated_tested);

    let (mut game, id) = open("tested-opacity-glow", &[&p]);
    let wide = |texels: [[u8; 4]; 4], copies: usize| texels.map(|texel| texel.repeat(copies)).concat();
    for (case, material, copies, (base, base_copies), lit) in cases {
        let (source, _) = game.material_source(id, material).unwrap();
        let layers = game.source_layers(source, TextureDecode::Keep).unwrap();
        let (picture, glow) = (layers.picture.into_first_frame(), layers.glow.unwrap().into_first_frame());
        assert_eq!([picture.width(), glow.width()], [base_copies, copies].map(|copies| 4 * copies as u32), "{case}");
        assert_eq!(rgba_of(&picture)[..16 * base_copies], wide(base, base_copies), "{case}");
        assert_eq!(rgba_of(&glow)[..16 * copies], wide(lit, copies), "{case}");
    }
    for (material, mode) in [(own_gloss, Some(SpecularMode::BaseAlpha)), (other_gloss, None)] {
        let (alphas, source, _) = drawn(&mut game, id, material);
        assert_eq!((alphas, specular_params(source).map(|params| params.mode)), ([255, 0], mode));
    }
    for (material, from_base) in [(repeated_tested, None), (repeated_modulated, None), (repeated_tint, Some(GlowMask::BaseAlpha))] {
        let (alphas, source, state) = drawn(&mut game, id, material);
        assert_eq!((alphas, state.glow_from_base, source.glow.is_none()), ([255, 0], from_base, from_base.is_some()));
    }
}

#[test]
fn a_repeated_glass_bitmap_leaves_the_emissive_alpha_for_reflections() {
    let mut p = Paint::new("Vials");
    p.declare_glow();
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let base = p.picture("Glass", [2, 1], &[[19, 105, 167, 127], [21, 0, 94, 0]]);
    let mask = p.texture("Gloss", SECOND);
    let (_, sky) = p.reflection();
    let tube = p.glowing([base; 2], base, base);
    p.package.default_value(tube, "Specular", DefaultValue::Object(sky));
    p.package.default_value(tube, "SpecularityMask", DefaultValue::Object(mask));
    let plain = p.glowing([base; 2], base, base);
    let opaque = p.glowing([base; 2], base, 0);
    let (mut game, id) = open("glass-shared-glow", &[&p]);
    let texture = game.material_texture(id, tube, TextureDecode::Keep).unwrap();
    assert_eq!(texture.specular.unwrap().1.mode, SpecularMode::GlowAlpha);
    assert_eq!(&texture.picture.into_first_frame().data.unwrap()[..8], [19, 105, 167, 127, 21, 0, 94, 0]);
    assert_eq!(&texture.glow.unwrap().into_first_frame().data.unwrap()[..8], [0, 0, 0, SECOND[0], 0, 0, 0, SECOND[1]]);
    assert!(game.material_texture(id, plain, TextureDecode::Keep).unwrap().glow.is_none());
    assert!(game.material_texture(id, opaque, TextureDecode::Keep).unwrap().glow.is_some());
}

#[test]
fn a_combined_shader_keeps_the_tint_opacity_and_separate_reflection_mask() {
    const COLOR: [u8; 4] = [65, 123, 212, 0];
    let mut p = Paint::new("Pond");
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let (base, mask, reflection_mask) = (p.texture("Base", BASE), p.texture("Mask", OWN), p.texture("Shine", SECOND));
    let (sky, reflected) = p.reflection();
    let (tint, dim) = (p.solid(COLOR), p.solid([67, 151, 0, 0]));
    let shine = p.multiply([reflected, dim]);
    let shaders = [[base, tint], [tint, base]].map(|inputs| {
        let diffuse = p.multiply(inputs);
        p.object(p.shader, "Still", [("Diffuse", diffuse), ("Opacity", mask), ("Specular", shine), ("SpecularityMask", reflection_mask)])
    });
    let (mut game, id) = open("combined-shader-masks", &[&p]);
    let at = |r| (id, export_index(r).unwrap());
    for shader in shaders {
        let (alpha, source, state) = drawn(&mut game, id, shader);
        assert_eq!((alpha, source.stages, state.combiner_color), (OWN, Some(at(shader)), None));
        let program = game.combiner_program(at(shader)).unwrap();
        assert_eq!(program.factor, Some(COLOR));
        let images: Vec<_> = program.stages.iter().filter_map(|s| Some(s.texture.as_ref()?.picture.texture)).collect();
        assert_eq!(images, [at(base), at(mask)]);
        let specular = source.specular.unwrap();
        assert_eq!((specular.picture.texture, specular.mask), (at(sky), SpecularMask::Texture(at(reflection_mask))));
        let (image, params) = game.specular_layer(source).unwrap();
        assert_eq!((params.mode, params.coords, params.world), (SpecularMode::GlowAlpha, SpecularCoords::Cube, true));
        let faces = image.into_first_frame().data.unwrap();
        assert_eq!(faces, (100..106).flat_map(|a| [67, 151, 0, a]).collect::<Vec<_>>());
        let glow = game.source_layers(source, TextureDecode::Keep).unwrap().glow.unwrap().into_first_frame().data.unwrap();
        assert_eq!([glow[3], glow[7]], SECOND);
    }
}

#[test]
fn a_combined_shader_can_reflect_a_cube_through_constant_opacity_in_either_order() {
    const ALPHA: [u8; 4] = [33, 54, 75, 96];
    let mut p = Paint::new("Glass");
    let (sky, reflected) = p.reflection();
    let base = p.texture("Base", BASE);
    let alpha = p.solid(ALPHA);
    let shaders = [[reflected, base], [base, reflected]].map(|inputs| {
        let diffuse = p.multiply(inputs);
        p.shader("Glass", diffuse, alpha)
    });
    let (mut game, id) = open("combined-shader-reflection", &[&p]);
    let at = |r| (id, export_index(r).unwrap());
    for shader in shaders {
        let (source, state) = game.material_source(id, shader).unwrap();
        assert_eq!((source.stages, state.blending, source.opacity), (Some(at(shader)), Some(Blending::Alpha), Some(Opacity::Constant(ALPHA[3]))));
        let program = game.combiner_program(at(shader)).unwrap();
        assert_eq!(program.factor, Some(ALPHA));
        let inputs: Vec<_> = program.stages.into_iter().filter_map(|s| s.texture).collect();
        assert_eq!(inputs.len(), 2);
        let cube = inputs.iter().find(|i| i.picture.cube).unwrap();
        assert_eq!((cube.picture.texture, cube.env_map), (at(sky), Some(0)));
        assert_eq!(game.stage_image(cube.picture).unwrap().into_first_frame().texture_descriptor.size.depth_or_array_layers, 6);
        assert_eq!(inputs.iter().find(|i| !i.picture.cube).unwrap().picture.texture, at(base));
    }
}

#[test]
fn a_combined_shader_separates_outer_tint_and_motion_from_the_colour_branch_across_imports() {
    const OUTER: [u8; 4] = [140, 50, 60, 127];
    let mut p = Paint::new("Inner");
    let panner = p.mover("TexPanner");
    let (base, mask) = (p.texture("Base", BASE), p.texture("Mask", OWN));
    let tint = p.solid([57, 78, 99, 0]);
    let diffuse = p.multiply([tint, base]);
    let moving = p.moved(panner, diffuse, PAN);
    let panel = p.shader("Panel", moving, mask);
    let mut outer = Paint::new("Outer");
    let imported = outer.package.import("Inner", ("Inner", "Shader"), "Panel");
    let scaler = outer.mover("TexScaler");
    let scaled = outer.moved(scaler, imported, [("UScale", 2.0)]);
    let color = outer.mover("ColorModifier");
    outer.package.property(color, "Color", PropertyType::Struct(outer.color), 0);
    let tinted = outer.object(color, "Tinted", [("Material", scaled)]);
    outer.package.default_value(tinted, "Color", DefaultValue::Color(OUTER));
    let (mut game, id) = open("combined-shader-import", &[&outer, &p]);
    let (source, state) = game.material_source(id, tinted).unwrap();
    let (inner, _) = game.export_by_path("Inner.Panel").unwrap();
    let at = |r| (inner, export_index(r).unwrap());
    assert_eq!((source.stages, state.combiner_uv, state.combiner_color), (Some(at(panel)), 1, Some(OUTER)));
    let program = game.combiner_program(at(panel)).unwrap();
    let branches: Vec<_> = program.stages.into_iter().filter_map(|s| s.texture).map(|i| (i.picture.texture, i.uv.len())).collect();
    assert_eq!(branches, [(at(base), 1), (at(mask), 0)]);
}

#[test]
fn a_glow_with_the_staged_colour_keeps_its_mask_apart_from_the_opacity() {
    const MASKS: [[u8; 2]; 2] = [[0, 255], [128, 64]];
    let mut p = Paint::new("Lamp");
    p.declare_glow();
    let panner = p.mover("TexPanner");
    let [front, back, cover, opacity] = [BASE, FIRST, SECOND, OWN].map(|alphas| p.texture("Drawn", alphas));
    let masks = MASKS.map(|alphas| p.texture("Glow", alphas));
    let (moving_front, moving_back) = (p.moved(panner, front, PAN), p.moved(panner, back, PAN));
    let still = p.faded([front, back], cover);
    let lamp = p.glowing([still; 2], masks[0], opacity);
    let cases = [([moving_front, back], front), ([front, moving_back], back)].map(|(sides, moves)| {
        let color = p.faded(sides, cover);
        (masks.map(|mask| p.glowing([color; 2], mask, opacity)), moves)
    });
    let (mut game, id) = open("stage-glow", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    let (_, source, _) = drawn(&mut game, id, lamp);
    assert!(source.combine.is_some());
    assert_eq!((source.stages, source.glow), (Some(at(lamp)), Some(GlowSource::StageMask(at(masks[0])))));
    for (shaders, moves) in cases {
        let mut sources = Vec::new();
        for ((shader, mask), glow_alphas) in shaders.into_iter().zip(masks).zip(MASKS) {
            let (alpha, source, state) = drawn(&mut game, id, shader);
            assert_eq!((alpha, state.blending), (OWN, Some(Blending::Alpha)));
            assert_eq!((source.stages, source.opacity, source.combine), (Some(at(shader)), Some(Opacity::Texture(at(opacity))), None));
            assert_eq!(source.glow, Some(GlowSource::StageMask(at(mask))));
            let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep).unwrap();
            assert_eq!(picture.into_first_frame().data.unwrap()[..8], OWN.map(|a| [9, 9, 9, a]).concat());
            assert_eq!(glow.unwrap().into_first_frame().data.unwrap()[..8], glow_alphas.map(|a| [0, 0, 0, a]).concat());

            let program = game.combiner_program(at(shader)).unwrap();
            let inputs: Vec<_> = program.stages.into_iter().filter_map(|stage| stage.texture).map(|input| (input.picture.texture, input.uv.len())).collect();
            assert_eq!(inputs, [front, cover, back, opacity].map(|texture| (at(texture), usize::from(texture == moves))));
            sources.push(source);
        }
        assert_ne!(sources[0], sources[1]);
    }
}

#[test]
fn a_glow_outside_the_repeated_colour_does_not_join_the_stages() {
    let mut p = Paint::new("Lamp");
    p.declare_glow();
    for layer in ["Specular", "Detail"] {
        p.package.property(p.shader, layer, PropertyType::Object, 0);
    }
    p.package.property(p.blend, "AlphaTest", PropertyType::Bool, 0);
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    let [panner, channel, switch, tint] = ["TexPanner", "TexCoordSource", "MaterialSwitch", "ColorModifier"].map(|class| p.mover(class));
    p.package.property(tint, "Color", PropertyType::Struct(p.color), 0);
    let [front, back, cover, opacity, mask, film] = [BASE, FIRST, SECOND, OWN, [0, 255], [128, 64]].map(|alphas| p.texture("Drawn", alphas));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(mask));
    let moving = p.moved(panner, front, PAN);
    let color = p.faded([moving, back], cover);
    let lamp = p.glowing([color; 2], mask, opacity);

    let other = p.faded([moving, back], cover);
    let (moving_mask, moving_opacity) = (p.moved(panner, mask, PAN), p.moved(panner, opacity, PAN));
    let solid = p.solid([1, 2, 3, 77]);
    let on_second = p.on_stream(channel, 1, back);
    let two_streams = p.faded([moving, on_second], cover);
    let tested = p.blended(FrameBufferBlending::AlphaBlend, lamp);
    p.package.default_value(tested, "AlphaTest", DefaultValue::Bool(true));
    let tinted = p.object(tint, "Drawn", [("Material", lamp)]);
    p.package.default_value(tinted, "Color", DefaultValue::Color([10, 20, 30, 255]));
    let [shiny, detailed] = ["Specular", "Detail"].map(|layer| {
        let layered = p.glowing([color; 2], mask, opacity);
        p.package.default_value(layered, layer, DefaultValue::Object(back));
        layered
    });
    let cases = [
        ("another colour", p.glowing([color, other], mask, opacity)),
        ("a moving mask", p.glowing([color; 2], moving_mask, opacity)),
        ("a combined mask", p.glowing([color; 2], color, opacity)),
        ("a flipbook mask", p.glowing([color; 2], film, opacity)),
        ("the opacity as mask", p.glowing([color; 2], opacity, opacity)),
        ("a moving opacity", p.glowing([color; 2], mask, moving_opacity)),
        ("a constant opacity", p.glowing([color; 2], mask, solid)),
        ("a second stream", p.glowing([two_streams; 2], mask, opacity)),
        ("specular", shiny),
        ("detail", detailed),
        ("an outer panner", p.moved(panner, lamp, PAN)),
        ("an outer stream", p.on_stream(channel, 1, lamp)),
        ("an outer tint", tinted),
        ("a final blend", p.blended(FrameBufferBlending::AlphaBlend, lamp)),
        ("an alpha test", tested),
        ("a switch", p.object(switch, "Drawn", [("Material", lamp)])),
        ("a replaced opacity", p.modifier("Drawn", opacity, lamp)),
    ];
    let bitmaps = [opacity, 0].map(|opacity| p.glowing([front, back], mask, opacity));

    let (mut game, id) = open("stage-glow-controls", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    assert_eq!(game.material_source(id, lamp).unwrap().0.glow, Some(GlowSource::StageMask(at(mask))));
    for (case, material) in cases {
        let (source, _) = game.material_source(id, material).unwrap();
        assert_eq!(source.stages, None, "{case}");
        assert!(!matches!(source.glow, Some(GlowSource::StageMask(_))), "{case}");
    }
    for material in bitmaps {
        let (source, _) = game.material_source(id, material).unwrap();
        assert_eq!((source.stages, source.glow), (None, Some(GlowSource::Baked([at(back), at(mask)]))));
    }
}

#[test]
fn a_moving_glow_keeps_its_bitmap_and_rate_apart_from_the_base() {
    const LIT: [[u8; 4]; 2] = [[30, 20, 200, 10], [31, 21, 201, 200]];
    const COVER: [[u8; 4]; 2] = [[1, 2, 3, 40], [4, 5, 6, 90]];
    const GLOW: [[u8; 4]; 4] = [[90, 0, 5, 7], [80, 1, 5, 8], [70, 2, 5, 9], [60, 3, 5, 0]];
    let mut p = Paint::new("Sign");
    p.declare_glow();
    p.package.property(p.texture, "UClampMode", PropertyType::Byte, 0);
    let (panner, channel) = (p.mover("TexPanner"), p.mover("TexCoordSource"));
    let [base, mask] = [LIT, COVER].map(|texels| p.picture("Panel", [2, 1], &texels));
    let color = p.picture("Stripes", [4, 1], &GLOW);
    for texture in [base, mask, color] {
        p.package.default_value(texture, "UClampMode", DefaultValue::Byte(1));
    }
    let [slow, fast] = [0.25, 0.5].map(|rate| p.moved(panner, color, [("PanRate", rate)]));
    let first_stream = p.on_stream(channel, 0, slow);
    let cases = [(slow, base, 0.25), (fast, base, 0.5), (first_stream, base, 0.25), (slow, mask, 0.25)].map(|(glow, mask, rate)| (p.glowing([base, glow], mask, 0), mask, rate));

    let (mut game, id) = open("moving-glow", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    let [plain, stripes] = [base, color].map(|texture| game.bitmap_picture(at(texture), TextureDecode::Keep).unwrap().into_first_frame());
    let modes = |image: &Image| {
        let ImageSampler::Descriptor(sampler) = &image.sampler else { panic!("missing sampler") };
        (sampler.address_mode_u, sampler.address_mode_v)
    };
    let mut sources = Vec::new();
    for (shader, mask, expected) in cases {
        let (source, state) = game.material_source(id, shader).unwrap();
        assert_eq!(source.glow, Some(GlowSource::Moving { color: at(color), mask: at(mask) }));
        assert_eq!((source.texture, source.opacity, source.stages, source.specular), (Some(at(base)), None, None, None));
        assert_eq!((state.blending, state.uv.len(), state.specular_uv.len()), (Some(Blending::Opaque), 0, 0));
        let [UvModifier::Panner { rate, .. }] = state.glow_uv[..] else { panic!("{:?}", state.glow_uv) };
        assert_eq!(rate, expected);

        let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep).unwrap();
        let (picture, glow) = (picture.into_first_frame(), glow.unwrap().into_first_frame());
        for bitmap in [&picture, &glow, &stripes, &plain] {
            assert_eq!(modes(bitmap), (ImageAddressMode::ClampToEdge, ImageAddressMode::Repeat));
        }
        assert_eq!(glow.data, stripes.data);
        assert_eq!(glow.data.unwrap()[..16], GLOW.concat());
        if mask == base {
            assert_eq!(picture.data, plain.data);
        } else {
            assert_eq!(picture.data.unwrap()[..8], [[200, 20, 30, 40], [201, 21, 31, 90]].concat());
        }
        sources.push(source);
    }
    assert_eq!([sources[0], sources[0]], [sources[1], sources[2]]);
    assert_ne!(sources[0], sources[3]);
}

#[test]
fn a_moving_glow_without_pixels_leaves_the_plain_base() {
    let mut p = Paint::new("Sign");
    p.declare_glow();
    let panner = p.mover("TexPanner");
    let [base, color] = [BASE, OWN].map(|alphas| p.texture("Panel", alphas));
    let empty = p.picture("Empty", [2, 1], &[]);
    let (moving, missing) = (p.moved(panner, color, PAN), p.moved(panner, empty, PAN));
    let shaders = [(missing, base), (missing, color), (moving, empty)].map(|(glow, mask)| p.glowing([base, glow], mask, 0));
    let (mut game, id) = open("moving-glow-empty", &[&p]);
    for shader in shaders {
        let (alphas, source, _) = drawn(&mut game, id, shader);
        assert_eq!(alphas, BASE);
        assert!(game.source_layers(source, TextureDecode::Keep).unwrap().glow.is_none());
    }
}

#[test]
fn a_mapped_glow_rejects_another_pass_or_an_unsupported_input() {
    let mut p = Paint::new("Sign");
    p.declare_glow();
    p.package.property(p.shader, "Specular", PropertyType::Object, 0);
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    p.package.property(p.blend, "AlphaTest", PropertyType::Bool, 0);
    for link in ["AnimNext", "Palette"] {
        p.package.property(p.texture, link, PropertyType::Object, 0);
    }
    let [panner, channel, env_map, switch, tint] = ["TexPanner", "TexCoordSource", "TexEnvMap", "MaterialSwitch", "ColorModifier"].map(|class| p.mover(class));
    p.package.property(tint, "Color", PropertyType::Struct(p.color), 0);
    let [wet, ice] = ["WetTexture", "IceTexture"].map(|class| p.package.class(class, Some(p.texture)));
    for class in [wet, ice] {
        p.package.property(class, "SourceTexture", PropertyType::Object, 0);
    }
    let [base, mask, color, film] = [BASE, OWN, FIRST, SECOND].map(|alphas| p.texture("Panel", alphas));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(color));
    let palettes = p.package.class("Palette", None);
    let palette = p.package.palette(palettes, "Ramp", (0..8).map(|i| [100 + i, 20, 10, 50 + i]).collect());
    let [frost, snow] = [ice, p.texture].map(|class| {
        let texture = p.package.texture(class, "Indexed", vec![([8, 8], (0..64).map(|i| i % 8).collect())]);
        p.package.default_value(texture, "Palette", DefaultValue::Object(palette));
        texture
    });
    p.package.default_value(frost, "SourceTexture", DefaultValue::Object(snow));
    let cubes = p.package.class("Cubemap", None);
    let cube = p.package.object(cubes, "Sky");
    let ripples = p.object(wet, "Ripples", [("SourceTexture", color)]);
    let moving = p.moved(panner, color, PAN);
    let sign = p.glowing([base, moving], mask, 0);
    let still = p.glowing([base, color], mask, 0);

    let projected = p.object(panner, "Drawn", [("Material", color)]);
    p.package.default_value(projected, "TexCoordProjected", DefaultValue::Bool(true));
    let [tinted_glow, tinted] = [moving, sign].map(|material| {
        let tinted = p.object(tint, "Drawn", [("Material", material)]);
        p.package.default_value(tinted, "Color", DefaultValue::Color([10, 20, 30, 255]));
        tinted
    });
    let tested = p.blended(FrameBufferBlending::Overwrite, sign);
    p.package.default_value(tested, "AlphaTest", DefaultValue::Bool(true));
    let [cut, dark] = [1, 6].map(|output| {
        let shader = p.glowing([base, moving], mask, 0);
        p.package.default_value(shader, "OutputBlending", DefaultValue::Byte(output));
        shader
    });
    let shiny = p.glowing([base, moving], mask, 0);
    p.package.default_value(shiny, "Specular", DefaultValue::Object(color));
    let (sum, panel) = (p.sum([base, color], AlphaOperation::Multiply), p.shader("Drawn", color, 0));

    let mut cases = vec![
        ("an opacity", p.glowing([base, moving], mask, color)),
        ("the base as opacity", p.glowing([base, moving], mask, base)),
        ("a replaced opacity", p.modifier("Drawn", mask, sign)),
        ("a final blend", p.blended(FrameBufferBlending::Overwrite, sign)),
        ("an alpha test", tested),
        ("a masked pass", cut),
        ("a darkening pass", dark),
        ("an outer tint", tinted),
        ("an outer switch", p.object(switch, "Drawn", [("Material", sign)])),
        ("an outer panner", p.moved(panner, sign, PAN)),
        ("specular", shiny),
    ];
    let moved_inputs = [("a combined glow", sum), ("a shader glow", panel), ("a wet glow", ripples), ("a flipbook glow", film), ("a cube glow", cube), ("a procedural glow", frost)];
    let glows = moved_inputs.map(|(case, input)| (case, p.moved(panner, input, PAN))).into_iter().chain([
        ("a tinted glow", tinted_glow),
        ("a switched glow", p.object(switch, "Drawn", [("Material", moving)])),
        ("a blended glow", p.blended(FrameBufferBlending::Overwrite, moving)),
        ("a glow with an opacity", p.modifier("Drawn", mask, moving)),
        ("a glow on a second stream", p.on_stream(channel, 1, moving)),
        ("a reflected glow", p.moved(env_map, moving, [])),
        ("a projected glow", projected),
    ]);
    for (case, glow) in glows {
        cases.push((case, p.glowing([base, glow], mask, 0)));
    }
    let switched = p.object(switch, "Drawn", [("Material", base)]);
    for (case, input) in [("moving", moving), ("combined", sum), ("shader", panel), ("wet", ripples), ("flipbook", film), ("switched", switched), ("procedural", frost)] {
        cases.push((case, p.glowing([input, moving], mask, 0)));
        cases.push((case, p.glowing([base, moving], input, 0)));
    }

    let (mut game, id) = open("moving-glow-controls", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    assert!(game.procedural_picture(at(frost)).is_some());
    assert_eq!(game.material_source(id, sign).unwrap().0.glow, Some(GlowSource::Moving { color: at(color), mask: at(mask) }));
    let (source, state) = game.material_source(id, still).unwrap();
    assert_eq!((source.glow, state.glow_uv.len()), (Some(GlowSource::Baked([at(color), at(mask)])), 0));
    for (case, material) in cases {
        let (source, state) = game.material_source(id, material).unwrap();
        assert!(!matches!(source.glow, Some(GlowSource::Moving { .. })), "{case}");
        assert_eq!(state.glow_uv.len(), 0, "{case}");
    }
}

#[test]
fn a_still_glow_and_a_reflection_keep_separate_masks() {
    const COVER: [u8; 2] = [0, 255];
    let mut p = Paint::new("Window");
    p.declare_glow();
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let (sky, shine) = p.reflection();
    let [base, color, cover, other] = [BASE, FIRST, COVER, OWN].map(|alphas| p.texture("Panel", alphas));
    let shaders = [other, base, cover, color].map(|mask| {
        let shader = p.glowing([base, color], cover, 0);
        p.package.default_value(shader, "Specular", DefaultValue::Object(shine));
        p.package.default_value(shader, "SpecularityMask", DefaultValue::Object(mask));
        shader
    });
    let unmasked = p.glowing([base, color], cover, 0);
    p.package.default_value(unmasked, "Specular", DefaultValue::Object(shine));
    let ordinary = p.glowing([base, color], cover, 0);

    let (mut game, id) = open("glow-reflection", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    let baked = Some(GlowSource::Baked([at(color), at(cover)]));
    let glow_alphas = |game: &mut Game, source| {
        let glow = game.source_layers(source, TextureDecode::Keep).unwrap().glow.unwrap().into_first_frame().data.unwrap();
        [glow[3], glow[7]]
    };
    for (shader, (mask, alphas)) in shaders.into_iter().zip([(other, OWN), (base, BASE), (cover, COVER), (color, FIRST)]) {
        let (alpha, source, state) = drawn(&mut game, id, shader);
        assert_eq!((alpha, source.glow, state.blending), (alphas, baked, Some(Blending::Opaque)));
        let specular = source.specular.unwrap();
        assert_eq!((specular.picture.texture, specular.mask), (at(sky), SpecularMask::Texture(at(mask))));
        assert_eq!(specular_params(source).unwrap().mode, SpecularMode::BaseAlpha);
        assert_eq!(glow_alphas(&mut game, source), COVER);
    }
    for (shader, mask) in [(ordinary, None), (unmasked, Some(SpecularMask::None))] {
        let (alpha, source, _) = drawn(&mut game, id, shader);
        assert_eq!((alpha, source.glow, source.specular.map(|specular| specular.mask)), (COVER, baked, mask));
        assert_eq!(glow_alphas(&mut game, source), COVER);
    }
}

#[test]
fn the_colour_of_an_opaque_self_lit_sign_keeps_playing_under_its_mask() {
    let mut p = Paint::new("Kiosk");
    p.declare_glow();
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    p.package.property(p.texture, "MaxFrameRate", PropertyType::Float, 0);
    let [red, blue] = [[0, 0, 255, 255], [255, 0, 0, 255]].map(|pixel| p.picture("Slide", [2, 1], &[pixel; 2]));
    p.package.default_value(red, "AnimNext", DefaultValue::Object(blue));
    p.package.default_value(blue, "AnimNext", DefaultValue::Object(red));
    p.package.default_value(red, "MaxFrameRate", DefaultValue::Float(10.0));
    let mask = p.texture("Light", [64, 191]);
    let sign = p.glowing([red; 2], mask, 0);
    let (mut game, id) = open("looping-sign", &[&p]);
    let section = game.material_texture(id, sign, TextureDecode::Keep).unwrap();
    let (image, clock) = section.picture.into_parts();
    assert_eq!(image.texture_descriptor.format, wgpu_types::TextureFormat::Bgra8UnormSrgb);
    let mut clock = clock.expect("a masked sign must keep its own clock");
    let mut pixels = image.data.unwrap();
    for (delta, bgr) in [(0.0, [0, 0, 255]), (0.11, [255, 0, 0]), (0.11, [0, 0, 255])] {
        if clock.tick(delta, 0.0) {
            clock.write(&mut pixels);
        }
        assert_eq!(pixels[..3], bgr);
        assert_eq!(pixels[4..7], bgr);
    }
}

#[test]
fn the_glow_mask_and_colour_can_advance_at_different_rates() {
    let mut p = Paint::new("Clock");
    p.declare_glow();
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    for field in ["MinFrameRate", "MaxFrameRate"] {
        p.package.property(p.texture, field, PropertyType::Float, 0);
    }
    let slides = [BASE, OWN].map(|alpha| p.texture("Slides", alpha));
    let covers = [[50, 150], [60, 160], [40, 140]];
    let masks = covers.map(|alpha| p.texture("Scan", alpha));
    for (cycle, rate) in [(slides.as_slice(), 10.0), (masks.as_slice(), 30.0)] {
        for (index, &frame) in cycle.iter().enumerate() {
            p.package.default_value(frame, "AnimNext", DefaultValue::Object(cycle[(index + 1) % cycle.len()]));
            for field in ["MinFrameRate", "MaxFrameRate"] {
                p.package.default_value(frame, field, DefaultValue::Float(rate));
            }
        }
    }
    let sign = p.glowing([slides[0]; 2], masks[0], 0);
    let (mut game, id) = open("independent-sign-clocks", &[&p]);
    let section = game.material_texture(id, sign, TextureDecode::Keep).unwrap();
    assert_eq!(section.state.glow_from_base, Some(GlowMask::TextureAlpha));
    let mut layers = [section.picture, section.glow.unwrap()].map(|picture| {
        let (image, clock) = picture.into_parts();
        (image.data.unwrap(), clock.unwrap())
    });
    for i in 0..=6 {
        let [base, mask] = layers.each_mut().map(|(frame, clock)| {
            if i != 0 && clock.tick(0.034, 0.0) {
                clock.write(frame);
            }
            [frame[3], frame[7]]
        });
        assert_eq!(base, [BASE, OWN][i / 3 % 2]);
        assert_eq!(mask, covers[i % 3]);
    }
}

#[test]
fn live_material_choices_cross_packages_and_never_enter_the_saved_stage_cache() {
    let mut p = Paint::new("Displays");
    let switch = p.mover("MaterialSwitch");
    let panner = p.mover("TexPanner");
    let stored = p.texture("Stored", BASE);
    let select = p.object(switch, "Select", [("Material", stored)]);
    let wrapper = p.moved(panner, select, PAN);
    let doubled = p.sum([select, select], AlphaOperation::Material1);
    let mut far = Paint::new("Content");
    far.texture("Live", OWN);
    let (mut game, id) = open("cross-package-switch-inputs", &[&p, &far]);
    let at = |reference| (id, export_index(reference).unwrap());
    let saved = at(stored);
    let live = game.export_by_path("Content.Live").unwrap();
    assert_ne!(id, live.0);
    let stage_texture = |game: &mut Game| {
        let program = game.combiner_program(at(doubled)).unwrap();
        let textures: Vec<_> = program.stages.iter().filter_map(|s| Some(s.texture.as_ref()?.picture.texture)).collect();
        assert!(!textures.is_empty() && textures.iter().all(|&input| input == textures[0]));
        textures[0]
    };
    assert_eq!(stage_texture(&mut game), saved);
    let mut choices = MaterialChoices::default();
    let key = at(select);
    choices.insert(key, Some(live));
    let ((), reads) = game.with_material_choices(&mut choices, |game| {
        let (source, state) = game.material_source(id, wrapper).unwrap();
        assert_eq!(source.texture, Some(live));
        assert!(matches!(state.uv[..], [UvModifier::Panner { .. }]));
        assert_eq!(stage_texture(game), live);
    });
    assert_eq!(reads.inputs, [(key, Some(live))]);
    assert!(!reads.cycle);
    assert_eq!(choices[&key], Some(live));
    assert_eq!(game.material_source(id, wrapper).unwrap().0.texture, Some(saved));
    assert_eq!(stage_texture(&mut game), saved);

    choices.insert(key, Some(at(wrapper)));
    let (_, reads) = game.with_material_choices(&mut choices, |game| game.material_source(id, wrapper));
    assert!(reads.cycle);
    choices.insert(key, None);
    let (empty, reads) = game.with_material_choices(&mut choices, |game| game.resolve(id, wrapper).0);
    assert!(empty.is_none() && !reads.cycle);
    assert_eq!(reads.inputs, [(key, None)]);
}

#[test]
fn a_switch_that_returns_to_its_combiner_is_a_cycle_through_every_input() {
    let mut p = Paint::new("Loops");
    let switch = p.mover("MaterialSwitch");
    let [base, other] = [BASE, OWN].map(|alphas| p.texture("Still", alphas));
    let select = p.object(switch, "Select", [("Material", other)]);
    let plain = p.sum([base, other], AlphaOperation::Material1);
    let shared = p.sum([select, select], AlphaOperation::Material1);
    let knot = p.package.object(p.combiner, "Knot");
    for (side, child) in [("Material1", base), ("Material2", knot)] {
        p.package.default_value(knot, side, DefaultValue::Object(child));
    }
    let surfaces = [("Material1", [select, base, 0]), ("Material2", [base, select, 0]), ("Mask", [base, other, select])]
        .map(|(side, [first, second, mask])| (side, p.object(p.combiner, side, [("Material1", first), ("Material2", second), ("Mask", mask)])));
    let (mut game, id) = open("combiner-switch-loops", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (side, surface) in surfaces {
        for (choice, cycle) in [(other, false), (plain, false), (knot, false), (surface, true), (other, false)] {
            let mut choices = MaterialChoices::from_iter([(at(select), Some(at(choice)))]);
            let (_, reads) = game.with_material_choices(&mut choices, |game| game.material_source(id, surface));
            assert_eq!((reads.inputs.as_slice(), reads.cycle), ([(at(select), Some(at(choice)))].as_slice(), cycle), "{side} selects {choice}");
        }
    }
    let mut choices = MaterialChoices::from_iter([(at(select), Some(at(plain)))]);
    let (_, reads) = game.with_material_choices(&mut choices, |game| game.material_source(id, shared));
    assert!(!reads.cycle);
}

#[test]
fn a_long_combiner_chain_is_a_cycle_when_its_last_switch_returns_to_any_link() {
    const LINKS: usize = 6;
    let mut p = Paint::new("Chains");
    let switch = p.mover("MaterialSwitch");
    let [base, other] = [BASE, OWN].map(|alphas| p.texture("Still", alphas));
    let select = p.object(switch, "Select", [("Material", other)]);
    let mut links = vec![select];
    for _ in 0..LINKS {
        links.push(p.sum([base, links[links.len() - 1]], AlphaOperation::Material1));
    }
    let root = links[LINKS];
    let (mut game, id) = open("combiner-chain-loops", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (choice, cycle) in links[1..].iter().map(|&link| (link, true)).chain([(other, false)]) {
        let mut choices = MaterialChoices::from_iter([(at(select), Some(at(choice)))]);
        let (_, reads) = game.with_material_choices(&mut choices, |game| game.material_source(id, root));
        assert_eq!((reads.inputs.as_slice(), reads.cycle), ([(at(select), Some(at(choice)))].as_slice(), cycle), "selects {choice}");
    }
}

fn assert_a_flat_loop_can_reopen(folder: &str, surfaces: impl FnOnce(&mut Paint, [i32; 2]) -> [i32; 2]) {
    let mut p = Paint::new("FlatLoops");
    let switch = p.mover("MaterialSwitch");
    let [base, other] = [BASE, OWN].map(|alphas| p.texture("Still", alphas));
    let select = p.object(switch, "Select", [("Material", other)]);
    let [mix, both, plain] = [[base, select], [select, select], [base, other]].map(|sides| p.sum(sides, AlphaOperation::Material1));
    let knot = p.package.object(p.combiner, "Knot");
    for (side, child) in [("Material1", base), ("Material2", knot)] {
        p.package.default_value(knot, side, DefaultValue::Object(child));
    }
    let [mixed, shared] = surfaces(&mut p, [mix, both]);
    let (mut game, id) = open(folder, &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    let mut pick = |surface, choice| {
        let mut choices = MaterialChoices::from_iter([(at(select), Some(at(choice)))]);
        let (found, reads) = game.with_material_choices(&mut choices, |game| game.material_source(id, surface));
        assert_eq!(reads.inputs, [(at(select), Some(at(choice)))]);
        (found.unwrap(), reads.cycle)
    };
    let opened = pick(mixed, other);
    assert_ne!(pick(mixed, plain), opened);
    for (surface, choice) in [(mixed, other), (mixed, plain), (mixed, knot), (shared, other), (shared, plain)] {
        assert!(!pick(surface, choice).1, "{surface} selects {choice}");
    }
    assert!(pick(mixed, mix).1, "the switch returns to its own Combiner");
    assert_eq!(pick(mixed, other), opened);
}

#[test]
fn a_loop_in_a_flat_colour_under_separate_opacity_is_a_cycle() {
    assert_a_flat_loop_can_reopen("flat-loop-veiled", |p, colours| {
        let veil = p.texture("Veil", OWN);
        colours.map(|colour| p.shader("Veiled", colour, veil))
    });
}

#[test]
fn a_loop_in_a_flat_reflection_over_a_moving_colour_is_a_cycle() {
    assert_a_flat_loop_can_reopen("flat-loop-panned", |p, shines| {
        p.package.property(p.shader, "Specular", PropertyType::Object, 0);
        let (panner, base) = (p.mover("TexPanner"), p.texture("Base", BASE));
        let moving = p.moved(panner, base, PAN);
        shines.map(|shine| p.object(p.shader, "Panned", [("Diffuse", moving), ("Specular", shine)]))
    });
}

#[test]
fn a_switch_on_an_unread_opacity_input_cannot_close_a_loop() {
    let mut p = Paint::new("Unread");
    let switch = p.mover("MaterialSwitch");
    let [base, mask] = [BASE, OWN].map(|alphas| p.texture("Still", alphas));
    let select = p.object(switch, "Select", [("Material", base)]);
    let mix = p.sum([mask, select], AlphaOperation::Material1);
    let surface = p.shader("Veiled", base, mix);
    let (mut game, id) = open("unread-switch-loop", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    let mut choices = MaterialChoices::from_iter([(at(select), Some(at(mix)))]);
    let (found, reads) = game.with_material_choices(&mut choices, |game| game.material_source(id, surface));
    assert_eq!(found.unwrap().0.opacity, Some(Opacity::Texture(at(mask))));
    assert_eq!(reads, SwitchReads::default());
}

#[test]
fn a_flat_pair_ignores_an_unread_loop_and_a_switch_below_a_fixed_return() {
    let mut p = Paint::new("Quiet");
    let switch = p.mover("MaterialSwitch");
    let [base, other, veil] = [BASE, OWN, OWN].map(|alphas| p.texture("Still", alphas));
    let select = p.object(switch, "Select", [("Material", other)]);
    let link = p.sum([other, select], AlphaOperation::Material1);
    let unread = p.sum([base, link], AlphaOperation::Material1);
    let knot = p.package.object(p.combiner, "Knot");
    for (side, child) in [("Material1", select), ("Material2", knot)] {
        p.package.default_value(knot, side, DefaultValue::Object(child));
    }
    let [skipped, fixed] = [unread, knot].map(|colour| p.shader("Veiled", colour, veil));
    let (mut game, id) = open("flat-loop-quiet", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (surface, choice, inputs) in [(skipped, unread, Vec::new()), (fixed, other, vec![(at(select), Some(at(other)))])] {
        let mut choices = MaterialChoices::from_iter([(at(select), Some(at(choice)))]);
        let (found, reads) = game.with_material_choices(&mut choices, |game| game.material_source(id, surface));
        assert!(found.unwrap().0.combine.is_some());
        assert_eq!(reads, SwitchReads { inputs, cycle: false });
    }
}

#[test]
fn a_flat_loop_returns_through_a_nested_combiner_or_a_modifier_of_another_package() {
    let mut p = Paint::new("Outer");
    let switch = p.mover("MaterialSwitch");
    let [base, veil] = [BASE, OWN].map(|alphas| p.texture("Still", alphas));
    let select = p.object(switch, "Select", [("Material", base)]);
    let link = p.sum([select, base], AlphaOperation::Material1);
    let [nested, direct] = [("Nested", link), ("Direct", select)]
        .map(|(name, second)| p.object(p.combiner, name, [("Material1", base), ("Material2", second)]));
    let [chained, wrapped] = [nested, direct].map(|colour| p.shader("Veiled", colour, veil));
    let mut inner = Paint::new("Inner");
    let far = inner.package.import("Outer", ("Outer", "Combiner"), "Direct");
    inner.blended(FrameBufferBlending::AlphaBlend, far);
    let (mut game, id) = open("flat-loop-returns", &[&p, &inner]);
    let at = |reference| (id, export_index(reference).unwrap());
    let modifier = game.export_by_path("Inner.Drawn").unwrap();
    let cycles = [(chained, at(nested)), (wrapped, modifier)].map(|(surface, choice)| {
        let mut choices = MaterialChoices::from_iter([(at(select), Some(choice))]);
        let (found, reads) = game.with_material_choices(&mut choices, |game| game.material_source(id, surface));
        assert!(found.is_some());
        assert_eq!(reads.inputs, [(at(select), Some(choice))]);
        reads.cycle
    });
    assert_eq!(cycles, [true; 2], "nested, then imported");
}

#[test]
fn a_monitor_that_glows_with_its_own_picture_reflects_a_flat_texture() {
    let mut p = Paint::new("Monitor");
    p.declare_glow();
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let env = p.mover("TexEnvMap");
    let [screen, cover, other, flat] = [BASE, [0, 255], OWN, SECOND].map(|alphas| p.texture("Panel", alphas));
    let shine = p.moved(env, flat, []);
    let shaders = [other, screen].map(|mask| {
        let shader = p.glowing([screen; 2], cover, 0);
        p.package.default_value(shader, "Specular", DefaultValue::Object(shine));
        p.package.default_value(shader, "SpecularityMask", DefaultValue::Object(mask));
        shader
    });
    let (mut game, id) = open("glow-monitor", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (shader, (mask, [first, second])) in shaders.into_iter().zip([(other, OWN), (screen, BASE)]) {
        let (source, _) = game.material_source(id, shader).unwrap();
        assert_eq!((source.texture, source.glow), (Some(at(screen)), Some(GlowSource::DiffuseMask(at(cover)))));
        let specular = source.specular.unwrap();
        let alpha = if mask == screen { SpecularMask::BaseAlpha } else { SpecularMask::Texture(at(mask)) };
        assert_eq!((specular.picture.texture, specular.picture.cube, specular.mask), (at(flat), false, alpha));
        let (_, params) = game.specular_layer(source).unwrap();
        assert_eq!((params.mode, params.coords, params.world), (SpecularMode::BaseAlpha, SpecularCoords::EnvMap, true));
        let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep).unwrap();
        assert_eq!(picture.into_first_frame().data.unwrap()[..8], [9, 9, 9, first, 9, 9, 9, second]);
        assert_eq!(glow.unwrap().into_first_frame().data.unwrap()[..8], [9, 9, 9, 0, 9, 9, 9, 255]);
    }
}

#[test]
fn a_reflection_mask_without_pixels_leaves_the_glow_and_its_surface() {
    let mut p = Paint::new("Monitor");
    p.declare_glow();
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let (_, shine) = p.reflection();
    let [screen, cover] = [BASE, [0, 255]].map(|alphas| p.texture("Panel", alphas));
    let [empty, short, unsupported, blocks, colourless] = [(5, 0), (5, 4), (1, 8), (3, 4), (0, 2)].map(|(format, bytes)| {
        let texture = p.package.texture(p.texture, "Broken", vec![([2, 1], vec![200; bytes])]);
        p.package.default_value(texture, "Format", DefaultValue::Byte(format));
        texture
    });
    let bare = p.package.texture(p.texture, "Broken", Vec::new());
    let missing = p.package.import("Gone", ("Engine", "Texture"), "Gone");
    declare_alpha_test(&mut p);
    let ordinary = p.glowing([screen; 2], cover, 0);
    let cases = [
        ("no texels", empty), ("too few texels", short), ("an unsupported format", unsupported), ("half a block", blocks),
        ("no mips", bare), ("no palette", colourless), ("a missing import", missing),
    ]
    .map(|(case, mask)| {
        let shader = p.glowing([screen; 2], cover, 0);
        p.package.default_value(shader, "Specular", DefaultValue::Object(shine));
        p.package.default_value(shader, "SpecularityMask", DefaultValue::Object(mask));
        (case, shader)
    });
    let cutout = alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, ordinary);
    let cutouts = cases.map(|(case, shader)| (case, alpha_tested(&mut p, FrameBufferBlending::Overwrite, 100, shader)));
    let (mut game, id) = open("glow-broken-mask", &[&p]);
    let layers = |game: &mut Game, source| {
        let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep).unwrap();
        (picture.into_first_frame().data.unwrap(), glow.unwrap().into_first_frame().data.unwrap())
    };
    for (ordinary, glow, cases) in [(ordinary, [9, 9, 9, 0, 9, 9, 9, 255], cases), (cutout, [0, 0, 0, 0, 9, 9, 9, 255], cutouts)] {
        let (plain, _) = game.material_source(id, ordinary).unwrap();
        let expected = layers(&mut game, plain);
        assert_eq!(expected.1[..8], glow);
        for (case, shader) in cases {
            let (source, _) = game.material_source(id, shader).unwrap();
            assert_eq!(source, plain, "{case}");
            assert_eq!(layers(&mut game, source), expected, "{case}");
        }
    }
}

#[test]
fn the_last_reflection_mask_follows_a_baked_glow_into_every_visible_pass() {
    use FrameBufferBlending::{AlphaBlend, AlphaModulate, Brighten, Darken, Modulate, Overwrite, Translucent};
    const COVER: [u8; 4] = [0, 255, 255, 128];
    const OWN_ALPHA: [u8; 4] = [255, 0, 128, 100];
    const GLOSS: [u8; 4] = [0, 255, 90, 101];
    const FINE_GLOSS: [u8; 8] = [0, 255, 255, 0, 90, 200, 101, 7];
    const DIMMED: [[u8; 3]; 4] = [[200, 100, 40], [0; 3], [0; 3], [100, 50, 20]];
    const LIT: [[u8; 4]; 4] = [[0; 4], [90, 60, 30, 255], [90, 60, 30, 255], [45, 30, 15, 128]];
    let mut p = Paint::new("Signs");
    p.declare_glow();
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    declare_alpha_test(&mut p);
    let (sky, shine) = p.reflection();
    let base = p.picture("Sign", [4, 1], &OWN_ALPHA.map(|a| [40, 100, 200, a]));
    let light = p.picture("Light", [4, 1], &[[30, 60, 90, 9]; 4]);
    let cover = p.picture("Cover", [4, 1], &COVER.map(|a| [9, 9, 9, a]));
    let gloss = p.picture("Gloss", [4, 1], &GLOSS.map(|a| [9, 9, 9, a]));
    let fine = p.picture("Gloss", [8, 1], &FINE_GLOSS.map(|a| [9, 9, 9, a]));

    let mut cases = Vec::new();
    for (case, mask, alphas) in [
        ("the diffuse read again", base, OWN_ALPHA.to_vec()),
        ("a separate mask", gloss, GLOSS.to_vec()),
        ("a larger mask", fine, FINE_GLOSS.to_vec()),
    ] {
        let mut passes = Vec::new();
        for (output, blend, cutoff) in [
            (0, Overwrite, None), (1, Overwrite, Some(127)), (2, Modulate, None),
            (3, Translucent, None), (5, Brighten, None), (6, Darken, None),
        ] {
            let sign = p.glowing([base, light], cover, 0);
            p.package.default_value(sign, "Specular", DefaultValue::Object(shine));
            p.package.default_value(sign, "SpecularityMask", DefaultValue::Object(mask));
            p.package.default_value(sign, "OutputBlending", DefaultValue::Byte(output));
            passes.push((sign, blend, cutoff, None));
        }
        let masked = passes[1].0;
        for blend in [Overwrite, Modulate, AlphaBlend, AlphaModulate, Translucent, Darken, Brighten] {
            passes.push((p.blended(blend, masked), blend, None, Some((blend, None))));
            passes.push((alpha_tested(&mut p, blend, 100, masked), blend, Some(100), Some((blend, Some(100)))));
        }
        for (material, blend, cutoff, last) in passes {
            cases.push((format!("{case}, {blend:?} {cutoff:?} {last:?}"), material, mask, alphas.clone(), (blend, cutoff, last)));
        }
    }

    let (mut game, id) = open("glow-reflection-passes", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (case, material, mask, alphas, pass) in cases {
        let (source, state) = game.material_source(id, material).unwrap();
        let last = state.final_blend.map(|last| (last.blending, last.alpha_ref));
        assert_eq!((state.frame_blend(), state.alpha_ref, last), pass, "{case}");
        assert_eq!((source.glow, source.base_picture), (Some(GlowSource::Baked([at(light), at(cover)])), BasePicture::LastMask), "{case}");
        let specular = source.specular.unwrap();
        assert_eq!((specular.picture.texture, specular.mask), (at(sky), SpecularMask::Texture(at(mask))), "{case}");
        assert_eq!(specular_params(source).unwrap().mode, SpecularMode::BaseAlpha, "{case}");

        let layers = game.source_layers(source, TextureDecode::Keep).unwrap();
        let (picture, glow) = (layers.picture.into_first_frame(), layers.glow.unwrap().into_first_frame());
        assert_eq!([picture.width(), glow.width()].map(|width| width as usize), [alphas.len(); 2], "{case}");
        let copies = alphas.len() / 4;
        let base: Vec<_> = alphas.iter().enumerate().map(|(x, &a)| {
            let [r, g, b] = DIMMED[x / copies];
            [r, g, b, a]
        }).collect();
        assert_eq!(rgba_of(&picture)[..4 * alphas.len()], base.concat(), "{case}");
        assert_eq!(rgba_of(&glow)[..4 * alphas.len()], LIT.map(|texel| texel.repeat(copies)).concat(), "{case}");
    }
}

#[test]
fn a_reflection_mask_stays_out_of_a_baked_glow_with_an_opacity_or_an_altered_input() {
    let mut p = Paint::new("Window");
    p.declare_glow();
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    declare_alpha_test(&mut p);
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    let [panner, channel, switch, tint] = ["TexPanner", "TexCoordSource", "MaterialSwitch", "ColorModifier"].map(|class| p.mover(class));
    p.package.property(tint, "Color", PropertyType::Struct(p.color), 0);
    p.package.property(tint, "AlphaBlend", PropertyType::Bool, 0);
    let wet = p.package.class("WetTexture", Some(p.texture));
    p.package.property(wet, "SourceTexture", PropertyType::Object, 0);
    let (sky, shine) = p.reflection();
    let [base, color, cover, other, film] = [BASE, FIRST, [0, 255], OWN, SECOND].map(|alphas| p.texture("Panel", alphas));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(other));
    let ripples = p.object(wet, "Ripples", [("SourceTexture", base)]);
    let (moving, combined) = (p.moved(panner, other, PAN), p.sum([base, other], AlphaOperation::Multiply));
    let dim = p.solid([47, 56, 73, 0]);
    let (tinted_shine, moving_shine) = (p.multiply([shine, dim]), p.moved(panner, shine, PAN));
    let in_passes = |p: &mut Paint, shader| [
        shader,
        alpha_tested(p, FrameBufferBlending::Overwrite, 100, shader),
        p.blended(FrameBufferBlending::AlphaBlend, shader),
        alpha_tested(p, FrameBufferBlending::AlphaModulate, 100, shader),
    ];

    let mut cases = Vec::new();
    for mask in [other, base] {
        let mut window = |diffuse, opacity, specular| {
            let shader = p.glowing([diffuse, color], cover, opacity);
            p.package.default_value(shader, "Specular", DefaultValue::Object(specular));
            p.package.default_value(shader, "SpecularityMask", DefaultValue::Object(mask));
            shader
        };
        let plain = window(base, 0, shine);
        let shaders = [
            ("the diffuse as opacity", window(base, base, shine)),
            ("an opacity", window(base, other, shine)),
            ("a wet base", window(ripples, 0, shine)),
            ("a flipbook base", window(film, 0, shine)),
            ("a tinted reflection", window(base, 0, tinted_shine)),
            ("a moving reflection", window(base, 0, moving_shine)),
            ("a reflection without an environment map", window(base, 0, sky)),
        ];
        let outputs = [
            ("an invisible shader", 4, window(base, 0, shine)),
            ("a masked shader with the diffuse as opacity", 1, window(base, base, shine)),
            ("a masked shader with an opacity", 1, window(base, other, shine)),
            ("a translucent shader with the diffuse as opacity", 3, window(base, base, shine)),
        ];
        for (case, output, shader) in outputs {
            p.package.default_value(shader, "OutputBlending", DefaultValue::Byte(output));
            cases.push((case, shader));
        }
        for (case, shader) in shaders {
            cases.extend(in_passes(&mut p, shader).map(|material| (case, material)));
        }
        cases.extend([
            ("an invisible final blend", p.blended(FrameBufferBlending::Invisible, plain)),
            ("a tested invisible final blend", alpha_tested(&mut p, FrameBufferBlending::Invisible, 100, plain)),
        ]);
        for inner in in_passes(&mut p, plain) {
            let [tinted, faded] = [false, true].map(|blend| {
                let modifier = p.object(tint, "Drawn", [("Material", inner)]);
                p.package.default_value(modifier, "Color", DefaultValue::Color([10, 20, 30, 128]));
                p.package.default_value(modifier, "AlphaBlend", DefaultValue::Bool(blend));
                modifier
            });
            cases.extend([
                ("an outer tint", tinted),
                ("an outer alpha blend", faded),
                ("a switch", p.object(switch, "Drawn", [("Material", inner)])),
                ("a replaced opacity", p.modifier("Drawn", other, inner)),
                ("a cleared opacity", p.modifier("Drawn", 0, inner)),
                ("an outer panner", p.moved(panner, inner, PAN)),
                ("an outer stream", p.on_stream(channel, 1, inner)),
            ]);
        }
    }
    for (case, glow, cover, mask) in [
        ("a moving mask", color, cover, moving), ("a combined mask", color, cover, combined), ("a flipbook mask", color, cover, film),
        ("a constant mask", color, cover, dim), ("a flipbook glow", film, cover, other), ("a flipbook glow mask", color, film, other),
    ] {
        let shader = p.glowing([base, glow], cover, 0);
        p.package.default_value(shader, "Specular", DefaultValue::Object(shine));
        p.package.default_value(shader, "SpecularityMask", DefaultValue::Object(mask));
        cases.extend(in_passes(&mut p, shader).map(|material| (case, material)));
    }

    let (mut game, id) = open("glow-reflection-controls", &[&p]);
    for (case, material) in cases {
        let (source, _) = game.material_source(id, material).unwrap();
        let mask = source.specular.map(|specular| specular.mask);
        assert!(!matches!(mask, Some(SpecularMask::Texture(_))), "{case}");
    }
}

#[test]
fn the_reflection_mask_stays_on_the_mesh_when_only_the_diffuse_moves() {
    let mut p = Paint::new("Wheel");
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    let panner = p.mover("TexPanner");
    let (cube, env) = p.reflection();
    let [base, mask, film] = [BASE, OWN, SECOND].map(|a| p.texture("Metal", a));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(mask));
    let diffuse = p.moved(panner, base, PAN);
    let moving_mask = p.moved(panner, mask, PAN);
    let [wheel, moved, animated] = [mask, moving_mask, film].map(|gloss| {
        p.object(p.shader, "Wheel", [("Diffuse", diffuse), ("Opacity", base), ("Specular", env), ("SpecularityMask", gloss)])
    });
    let above = p.moved(panner, wheel, PAN);
    let (mut game, id) = open("still-gloss-on-moving-colour", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    let (source, state) = game.material_source(id, wheel).unwrap();
    assert_eq!((source.stages, source.opacity), (Some(at(wheel)), Some(Opacity::Texture(at(base)))));
    assert_eq!(state.combiner_uv, 0);
    let reflected = source.specular.unwrap();
    assert_eq!((reflected.picture.texture, reflected.mask), (at(cube), SpecularMask::Texture(at(mask))));
    let params = game.specular_layer(source).unwrap().1;
    assert_eq!((params.mode, params.coords), (SpecularMode::GlowAlpha, SpecularCoords::Cube));
    let layers = game.source_layers(source, TextureDecode::Keep).unwrap();
    let shine = layers.glow.unwrap().into_first_frame().data.unwrap();
    assert_eq!([shine[3], shine[7]], OWN);
    let program = game.combiner_program(at(wheel)).unwrap();
    assert_eq!(program.rgba(|input| {
        assert_eq!(input.picture.texture, at(base));
        if input.uv.is_empty() { [1, 2, 3, 4] } else { [5, 6, 7, 8] }
    }), [5, 6, 7, 4]);
    for unsupported in [moved, animated, above] {
        assert!(game.material_source(id, unsupported).unwrap().0.stages.is_none());
    }
}

#[test]
fn a_window_keeps_its_larger_opacity_under_an_unmasked_reflection() {
    let mut p = Paint::new("Windows");
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let env = p.mover("TexEnvMap");
    let paint = [[30, 20, 10, 255]; 4];
    let levels: Vec<_> = (0..16).map(|i| [9, 9, 9, 17 * i]).collect();
    let (base, mask) = (p.picture("Glass", [2, 2], &paint), p.picture("Panes", [4, 4], &levels));
    let flat = p.picture("Street", [1, 1], &[[200, 150, 100, 255]]);
    let sky = p.cube([flat; 6]);
    let windows = [(flat, SpecularCoords::EnvMap), (sky, SpecularCoords::Cube)].map(|(shine, coords)| {
        let reflected = p.moved(env, shine, []);
        (p.object(p.shader, "Window", [("Diffuse", base), ("Opacity", mask), ("Specular", reflected)]), shine, coords)
    });
    let (mut game, id) = open("window-reflections", &[&p]);
    let at = |reference| (id, export_index(reference).unwrap());
    for (window, shine, coords) in windows {
        let (source, state) = game.material_source(id, window).unwrap();
        assert_eq!((source.stages, source.opacity, state.blending), (Some(at(window)), Some(Opacity::Texture(at(mask))), Some(Blending::Alpha)));
        let specular = source.specular.unwrap();
        assert_eq!((specular.picture.texture, specular.mask, specular.stages), (at(shine), SpecularMask::None, None));
        let (_, params) = game.specular_layer(source).unwrap();
        assert_eq!(params, SpecularParams { mode: SpecularMode::Add, world: true, constant: 1.0, coords });
        assert!(game.source_layers(source, TextureDecode::Keep).unwrap().glow.is_none());

        let program = game.combiner_program(at(window)).unwrap();
        let pictures: Vec<_> = program.stages.into_iter().filter_map(|stage| Some(stage.texture?.picture)).collect();
        assert_eq!(pictures.iter().map(|picture| picture.texture).collect::<Vec<_>>(), [at(mask), at(base)]);
        for (picture, (side, texels)) in pictures.into_iter().zip([(4, levels.concat()), (2, paint.concat())]) {
            let image = game.stage_image(picture).unwrap().into_first_frame();
            assert_eq!((image.width(), image.height()), (side, side));
            assert_eq!(image.data.unwrap(), texels);
        }
    }
}

#[test]
fn a_small_dxt_reflection_mask_reads_the_saved_alpha_inside_each_block() {
    let mut p = Paint::new("Polish");
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    let base = p.picture("Metal", [4, 4], &[[36, 24, 12, 210]; 16]);
    let (env, street) = (p.mover("TexEnvMap"), p.texture("Street", SECOND));
    let shine = p.moved(env, street, []);
    let mut block = vec![255; 16];
    block[0] = 0x21;
    block[2] = 0x43;
    let mask = p.package.texture(p.texture, "Gloss", vec![([2, 2], block), ([1, 1], vec![0x99; 16])]);
    p.package.default_value(mask, "Format", DefaultValue::Byte(7));
    let metal = p.object(p.shader, "Polish", [("Diffuse", base), ("Specular", shine), ("SpecularityMask", mask)]);
    let (mut game, id) = open("reflection-small-mask", &[&p]);
    let (source, _) = game.material_source(id, metal).unwrap();
    assert_eq!(game.specular_layer(source).unwrap().1.mode, SpecularMode::GlowAlpha);
    let layers = game.source_layers(source, TextureDecode::Keep).unwrap();
    let image = layers.glow.unwrap().into_first_frame();
    assert_eq!((image.width(), image.height(), image.texture_descriptor.mip_level_count), (2, 2, 2));
    assert_eq!(rgba_of(&image), [17, 34, 51, 68, 153].map(|a| [0, 0, 0, a]).concat());
}

#[test]
fn an_opaque_colour_and_its_reflection_mask_play_at_their_own_rates() {
    const COLORS: [[u8; 4]; 2] = [[200, 20, 30, 10], [40, 180, 60, 90]];
    const SHINE: [u8; 2] = [50, 220];
    let mut p = Paint::new("Screens");
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    p.package.property(p.texture, "MaxFrameRate", PropertyType::Float, 0);
    let color_frames = COLORS.map(|[r, g, b, a]| [[b, g, r, a]; 2]);
    let mask_frames = SHINE.map(|alpha| [[70, 50, 90, alpha]; 2]);
    let [film, gloss] = [(color_frames, 10.0), (mask_frames, 20.0)].map(|(frames, rate)| {
        let [first, second] = frames.map(|bgra| p.picture("Film", [2, 1], &bgra));
        p.package.default_value(first, "AnimNext", DefaultValue::Object(second));
        p.package.default_value(second, "AnimNext", DefaultValue::Object(first));
        p.package.default_value(first, "MaxFrameRate", DefaultValue::Float(rate));
        first
    });
    let [still, fixed] = [color_frames[0], mask_frames[0]].map(|bgra| p.picture("Still", [2, 1], &bgra));
    let large = p.picture("Large", [4, 2], &[mask_frames[0][0]; 8]);
    let (env, street) = (p.mover("TexEnvMap"), p.texture("Street", SECOND));
    let shine = p.moved(env, street, []);
    let screens = [
        (film, gloss, &COLORS[..], &SHINE[..]),
        (film, fixed, &COLORS[..], &SHINE[..1]),
        (still, gloss, &COLORS[..1], &SHINE[..]),
        (still, large, &COLORS[..1], &SHINE[..1]),
        (still, fixed, &COLORS[..1], &SHINE[..1]),
    ].map(|(color, mask, colors, alphas)| {
        let screen = p.object(p.shader, "Screen", [("Diffuse", color), ("Specular", shine), ("SpecularityMask", mask)]);
        (screen, mask == fixed && color == still, colors, alphas)
    });
    let (mut game, id) = open("reflection-mask-clocks", &[&p]);
    for (case, (screen, shared, colors, alphas)) in screens.into_iter().enumerate() {
        let (source, state) = game.material_source(id, screen).unwrap();
        assert_eq!((state.blending, source.opacity), (Some(Blending::Opaque), None), "case {case}");
        let params = game.specular_layer(source).unwrap().1;
        let mode = if shared { SpecularMode::BaseAlpha } else { SpecularMode::GlowAlpha };
        assert_eq!((params.mode, params.coords), (mode, SpecularCoords::EnvMap), "case {case}");
        let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep).unwrap();
        if shared {
            assert!(glow.is_none());
            assert_eq!(rgba_of(&picture.into_first_frame())[..4], [200, 20, 30, 50]);
            continue;
        }
        let mut layers = [picture, glow.unwrap()].map(Picture::into_parts);
        assert_eq!(layers.each_ref().map(|(_, clock)| clock.is_some()), [colors.len() > 1, alphas.len() > 1], "case {case}");
        for tick in 0..=4 {
            let [color, mask] = layers.each_mut().map(|(image, clock)| {
                if let Some(clock) = clock && tick > 0 && clock.tick(0.06, 0.0) {
                    clock.write(image.data.as_mut().unwrap());
                }
                rgba_of(image)
            });
            assert_eq!(color[..4], colors[tick / 2 % colors.len()], "case {case} tick {tick}");
            assert_eq!(mask[..4], [0, 0, 0, alphas[tick % alphas.len()]], "case {case} tick {tick}");
        }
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

#[test]
fn a_ui_picture_premultiplies_after_tint_and_separate_opacity() {
    const PAINT: [u8; 4] = [30, 20, 200, 255];
    const FADED: [[u8; 4]; 2] = [[0; 4], [100, 10, 15, 128]];
    const DIMMED: [[u8; 4]; 2] = [[0; 4], [50, 10, 15, 128]];
    const TINTED: [[u8; 4]; 2] = [[0; 4], [25, 5, 2, 64]];
    let mut p = Paint::new("Canvas");
    let (base, mask) = (p.picture("Base", [2, 1], &[PAINT; 2]), p.texture("Mask", [0, 128]));
    let (red, dim) = (p.solid([200, 20, 30, 0]), p.solid([128, 255, 255, 0]));
    let products = [[dim, base], [base, dim]].map(|inputs| p.multiply(inputs));
    let [bitmap, solid, dim_first, dim_second] = [base, red, products[0], products[1]].map(|diffuse| p.shader("Panel", diffuse, mask));
    let color = p.mover("ColorModifier");
    p.package.property(color, "Color", PropertyType::Struct(p.color), 0);
    let tinted = p.object(color, "Tinted", [("Material", bitmap)]);
    p.package.default_value(tinted, "Color", DefaultValue::Color([128, 255, 64, 128]));
    let (mut game, id) = open("ui-opacity", &[&p]);
    for (case, material, expected) in [
        ("bitmap", bitmap, FADED), ("solid", solid, FADED), ("constant first", dim_first, DIMMED),
        ("constant second", dim_second, DIMMED), ("outer tint", tinted, TINTED),
    ] {
        let (image, _) = game.ui_texture(id, material).expect(case);
        assert_eq!((image.width(), image.height()), (2, 1), "{case}");
        assert_eq!(&image.data.unwrap()[..8], expected.concat(), "{case}");
    }
}

#[test]
fn a_ui_combiner_keeps_the_colour_grid_and_clamp_with_a_larger_mask() {
    let mut p = Paint::new("Label");
    p.package.property(p.texture, "VClampMode", PropertyType::Byte, 0);
    let base = p.picture("Base", [2, 1], &[[10, 40, 100, 64]; 2]);
    p.package.default_value(base, "VClampMode", DefaultValue::Byte(1));
    let solid = p.solid([255, 128, 0, 0]);
    let colour = p.multiply([solid, base]);
    let mask = p.picture("Large", [4, 1], &[0, 255, 128, 255].map(|a| [0, 0, 0, a]));
    let panel = p.shader("Panel", colour, mask);
    let modifier = p.mover("ColorModifier");
    p.package.property(modifier, "Color", PropertyType::Struct(p.color), 0);
    p.package.property(modifier, "AlphaBlend", PropertyType::Bool, 0);
    let [tinted, raw] = [panel, base].map(|parent| {
        let o = p.object(modifier, "Tint", [("Material", parent)]);
        p.package.default_value(o, "Color", DefaultValue::Color([128, 255, 255, 128]));
        o
    });
    p.package.default_value(raw, "AlphaBlend", DefaultValue::Bool(true));
    let (mut game, id) = open("ui-combined-grid", &[&p]);
    for (material, expected) in [(tinted, [[0; 4], [13, 5, 0, 64]]), (raw, [[6, 5, 1, 32]; 2])] {
        let (image, _) = game.ui_texture(id, material).unwrap();
        assert_eq!((image.width(), image.height()), (2, 1));
        assert_eq!(image.data.unwrap(), expected.concat());
        let ImageSampler::Descriptor(sampler) = image.sampler else { panic!("no sampler descriptor") };
        assert_eq!((sampler.address_mode_u, sampler.address_mode_v), (ImageAddressMode::Repeat, ImageAddressMode::ClampToEdge));
    }
}

#[test]
fn a_ui_colour_modifier_covers_its_tile_when_the_pass_overwrites() {
    let mut p = Paint::new("Tiles");
    p.package.property(p.texture, "bMasked", PropertyType::Bool, 0);
    p.package.property(p.texture, "bAlphaTexture", PropertyType::Bool, 0);
    let [base, masked, alpha] = [[255, 128], [255, 254], [255, 128]].map(|alphas| p.picture("Tile", [2, 1], &alphas.map(|a| [30, 20, 200, a])));
    p.package.default_value(masked, "bMasked", DefaultValue::Bool(true));
    p.package.default_value(alpha, "bAlphaTexture", DefaultValue::Bool(true));
    let colour = p.solid([200, 20, 30, 0]);
    let (tint, panner) = (colour_modifier(&mut p), p.mover("TexPanner"));
    p.package.property(tint, "AlphaBlend", PropertyType::Bool, 0);
    let moving = p.moved(panner, base, PAN);
    let [solid, faded, cut, cut_faded, glass, flat] = [(base, false), (base, true), (masked, false), (masked, true), (alpha, false), (colour, false)].map(|(input, blend)| {
        let object = p.object(tint, "Tinted", [("Material", input)]);
        p.package.default_value(object, "Color", DefaultValue::Color([128, 255, 64, 128]));
        p.package.default_value(object, "AlphaBlend", DefaultValue::Bool(blend));
        object
    });
    let (mut game, id) = open("ui-colour-modifier", &[&p]);
    assert_eq!(game.ui_texture(id, flat).unwrap().0.data.unwrap(), [100, 20, 8, 255]);
    for (case, material, expected) in [
        ("solid", solid, [[100, 20, 8, 255]; 2]),
        ("blended", faded, [[50, 10, 4, 128], [25, 5, 2, 64]]),
        ("alpha texture", glass, [[50, 10, 4, 128], [25, 5, 2, 64]]),
        ("masked", cut, [[100, 20, 8, 255], [0; 4]]),
        ("masked and blended", cut_faded, [[50, 10, 4, 128], [0; 4]]),
        ("bare bitmap", base, [[200, 20, 30, 255], [100, 10, 15, 128]]),
        ("panner", moving, [[200, 20, 30, 255], [100, 10, 15, 128]]),
    ] {
        let (image, _) = game.ui_texture(id, material).expect(case);
        assert_eq!(&image.data.unwrap()[..8], expected.concat(), "{case}");
    }
}

#[test]
fn canvas_uses_the_last_reflection_bitmap_for_coverage_only_without_opacity() {
    let mut p = Paint::new("Badges");
    p.declare_glow();
    declare_alpha_test(&mut p);
    for field in ["Specular", "SpecularityMask"] {
        p.package.property(p.shader, field, PropertyType::Object, 0);
    }
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    let (_, sky) = p.reflection();
    let base = p.picture("Base", [2, 1], &[[40, 100, 200, 255], [40, 100, 200, 0]]);
    let lamp = p.picture("Lamp", [2, 1], &[[20, 60, 80, 255]; 2]);
    let glow_mask = p.texture("Light", [0, 128]);
    let gloss = p.texture("Gloss", [0, 255]);
    let edge = p.picture("Edge", [4, 1], &[0, 0, 128, 128].map(|a| [9, 9, 9, a]));
    let incomplete = p.cube([base, base, base, base, base, 0]);
    let blank = p.picture("Blank", [2, 1], &[]);
    let [plain, glowing, again, own, separate, soft, missing, broken, empty] = [
        (0, 0, gloss, sky), (lamp, 0, gloss, sky), (lamp, 0, base, sky),
        (0, base, gloss, sky), (0, gloss, base, sky), (0, 0, edge, sky), (0, 0, gloss, 0),
        (0, 0, gloss, incomplete), (0, 0, blank, sky),
    ].map(|(light, opacity, mask, reflection)| {
        let layer = p.glowing([base, light], if light == 0 { 0 } else { glow_mask }, opacity);
        p.package.default_value(layer, "Specular", DefaultValue::Object(reflection));
        p.package.default_value(layer, "SpecularityMask", DefaultValue::Object(mask));
        layer
    });
    p.package.default_value(plain, "OutputBlending", DefaultValue::Byte(1));
    let [glowing, again, own, separate, missing, broken, empty] = [glowing, again, own, separate, missing, broken, empty]
        .map(|layer| alpha_tested(&mut p, FrameBufferBlending::Overwrite, 140, layer));
    let tint = blending_modifier(&mut p);
    let faded = blending_veil(&mut p, tint, soft);
    let soft = p.blended(FrameBufferBlending::AlphaBlend, soft);

    let (mut game, id) = open("ui-reflection-coverage", &[&p]);
    let colour = [200, 100, 40, 255];
    for (case, input, pair) in [
        ("output masked", plain, [[0; 4], colour]),
        ("after glow", glowing, [[0; 4], [140, 80, 30, 255]]),
        ("diffuse read again", again, [colour, [0; 4]]),
        ("diffuse is opacity", own, [colour, [0; 4]]),
        ("different opacity", separate, [[0; 4], colour]),
        ("larger map", soft, [[0; 4], [100, 50, 20, 128]]),
        ("outer tint", faded, [[0; 4], [2, 20, 1, 64]]),
        ("no reflection", missing, [colour, [0; 4]]),
        ("incomplete cube", broken, [colour, [0; 4]]),
        ("empty mask", empty, [colour, [0; 4]]),
    ] {
        let tile = game.ui_texture(id, input).expect(case).0;
        let picture = game.ui_picture(id, input, None).expect(case).0.into_first_frame();
        for image in [tile, picture] {
            assert_eq!(image.width(), 2, "{case}");
            assert_eq!(image.data.unwrap()[..8], pair.concat(), "{case}");
        }
    }
}

#[test]
fn a_ui_cutout_tests_the_final_alpha_and_darken_uses_black_coverage() {
    let mut p = Paint::new("Stencils");
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    let base = p.picture("Base", [2, 1], &[[0, 0, 0, 128], [120, 120, 120, 127]]);
    let mask = p.texture("Mask", [127, 128]);
    let cut = p.shader("Cut", base, mask);
    p.package.default_value(cut, "OutputBlending", DefaultValue::Byte(1));
    let dark = p.shader("Shade", base, 0);
    p.package.default_value(dark, "OutputBlending", DefaultValue::Byte(6));
    let final_dark = p.blended(FrameBufferBlending::Darken, base);
    let (mut game, id) = open("ui-cut", &[&p]);
    for (material, expected) in [(cut, [120, 120, 120, 255]), (dark, [0, 0, 0, 120]), (final_dark, [0, 0, 0, 120])] {
        let (image, _) = game.ui_texture(id, material).unwrap();
        assert_eq!(image.data.unwrap(), [[0; 4], expected].concat());
    }
}

#[test]
fn a_ui_final_blend_keeps_its_own_equation_after_a_strict_alpha_test() {
    use FrameBufferBlending::{AlphaBlend, AlphaModulate, Brighten, Darken, Translucent};
    const REFERENCE: u8 = 128;
    const ALPHAS: [u8; 4] = [0, 128, 129, 255];
    let mut p = Paint::new("Passes");
    for (field, kind) in [("AlphaTest", PropertyType::Bool), ("AlphaRef", PropertyType::Byte)] {
        p.package.property(p.blend, field, kind, 0);
    }
    let base = p.picture("Base", [4, 1], &ALPHAS.map(|a| [120, 60, 30, a]));
    let cases = [
        (AlphaBlend, [[0; 4], [15, 30, 60, 128], [15, 30, 61, 129], [30, 60, 120, 255]]),
        (AlphaModulate, ALPHAS.map(|a| [30, 60, 120, a])),
        (Translucent, [[30, 60, 120, 0]; 4]),
        (Brighten, [[30, 60, 120, 0]; 4]),
        (Darken, [[0, 0, 0, 70]; 4]),
    ]
    .map(|(blending, whole)| {
        let [untested, tested] = [(); 2].map(|()| p.blended(blending, base));
        p.package.default_value(tested, "AlphaTest", DefaultValue::Bool(true));
        p.package.default_value(tested, "AlphaRef", DefaultValue::Byte(REFERENCE));
        (blending, untested, tested, whole)
    });
    let (mut game, id) = open("ui-final-blends", &[&p]);
    for (blending, untested, tested, whole) in cases {
        let [_, _, third, fourth] = whole;
        for (material, expected) in [(untested, whole), (tested, [[0; 4], [0; 4], third, fourth])] {
            let (image, _) = game.ui_texture(id, material).unwrap();
            assert_eq!(image.data.unwrap(), expected.concat(), "{blending:?}");
        }
    }
}

#[test]
fn a_ui_combiner_can_use_the_flat_side_of_a_reflection_but_never_a_white_placeholder() {
    let mut p = Paint::new("Mirrors");
    let base = p.picture("Base", [2, 1], &[[40, 100, 160, 0]; 2]);
    let mask = p.solid([255, 255, 255, 128]);
    let (_, reflection) = p.reflection();
    let panels = [[reflection, base], [base, reflection]].map(|inputs| {
        let product = p.multiply(inputs);
        p.shader("Screen", product, mask)
    });
    let dim = p.multiply([reflection, mask]);
    let (mut game, id) = open("ui-reflection", &[&p]);
    for panel in panels {
        let (image, _) = game.ui_texture(id, panel).unwrap();
        assert_eq!(image.data.unwrap(), [[80, 50, 20, 128]; 2].concat());
    }
    assert!(game.ui_texture(id, dim).is_none());
}

#[test]
fn a_plain_ui_bitmap_keeps_its_clamp_and_an_additive_one_drops_only_its_alpha() {
    let mut p = Paint::new("Canvas");
    p.package.property(p.texture, "UClampMode", PropertyType::Byte, 0);
    let base = p.picture("Base", [2, 1], &[[30, 20, 200, 255], [30, 20, 200, 128]]);
    p.package.default_value(base, "UClampMode", DefaultValue::Byte(1));
    let glow = p.blended(FrameBufferBlending::Translucent, base);
    let (mut game, id) = open("ui-plain", &[&p]);
    for (material, expected) in [(base, [[200, 20, 30, 255], [100, 10, 15, 128]]), (glow, [[200, 20, 30, 0]; 2])] {
        let (image, _) = game.ui_texture(id, material).unwrap();
        assert_eq!(&image.data.unwrap()[..8], expected.concat());
        let ImageSampler::Descriptor(sampler) = image.sampler else { panic!("no sampler descriptor") };
        assert_eq!((sampler.address_mode_u, sampler.address_mode_v), (ImageAddressMode::ClampToEdge, ImageAddressMode::Repeat));
    }
}

#[test]
fn a_ui_flipbook_gives_every_frame_and_mip_the_same_alpha_rule() {
    const FILM: [[u8; 4]; 4] = [[30, 20, 200, 255], [30, 20, 200, 128], [30, 20, 200, 0], [0, 0, 0, 64]];
    let mut p = Paint::new("Films");
    for (field, kind) in [("AnimNext", PropertyType::Object), ("MaxFrameRate", PropertyType::Float), ("UClampMode", PropertyType::Byte)] {
        p.package.property(p.texture, field, kind, 0);
    }
    let mut reversed = FILM;
    reversed.reverse();
    let [first, second] = [FILM, reversed].map(|bgra| p.picture("Film", [2, 2], &bgra));
    p.package.default_value(first, "AnimNext", DefaultValue::Object(second));
    p.package.default_value(second, "AnimNext", DefaultValue::Object(first));
    p.package.default_value(first, "MaxFrameRate", DefaultValue::Float(10.0));
    p.package.default_value(first, "UClampMode", DefaultValue::Byte(1));
    let [panner, oscillator] = ["TexPanner", "TexOscillator"].map(|class| p.mover(class));
    let swinging = p.moved(oscillator, first, []);
    let moving = p.moved(panner, swinging, PAN);
    let (mut game, id) = open("ui-flipbook", &[&p]);

    let over = ([[200_u8, 20, 30, 255], [100, 10, 15, 128], [0; 4], [0, 0, 0, 64]], [75, 8, 11, 112]);
    let masked = ([[200, 20, 30, 255], [200, 20, 30, 255], [0; 4], [0; 4]], [100, 10, 15, 128]);
    let glow = ([[200, 20, 30, 0], [200, 20, 30, 0], [200, 20, 30, 0], [0; 4]], [150, 15, 23, 0]);
    for (material, style, movers, (pixels, mip)) in [
        (first, None, 0, over),
        (moving, None, 2, over),
        (first, Some(TileStyle::Masked), 0, masked),
        (first, Some(TileStyle::Translucent), 0, glow),
    ] {
        let mut turned = pixels;
        turned.reverse();
        let [shown, next] = [pixels, turned].map(|pixels| [pixels.as_flattened(), &mip].concat());
        let (picture, state) = game.ui_picture(id, material, style).unwrap();
        assert_eq!((state.uv.len(), state.frame_blend()), (movers, FrameBufferBlending::Overwrite), "{style:?}");
        let (image, clock) = picture.into_parts();
        assert_eq!((image.width(), image.height(), image.texture_descriptor.mip_level_count), (2, 2, 2));
        assert_eq!(wrap_of(&image), [ImageAddressMode::ClampToEdge, ImageAddressMode::Repeat]);
        if style.is_none() {
            let (still, plain) = game.ui_texture(id, material).unwrap();
            assert_eq!((&still.data, &still.texture_descriptor, still.asset_usage), (&image.data, &image.texture_descriptor, image.asset_usage));
            assert_eq!(plain.uv, state.uv);
        }
        let (mut data, mut clock) = (image.data.unwrap(), clock.unwrap());
        assert_eq!(data, shown, "{style:?}");
        for expected in [&next, &shown] {
            assert!(!clock.tick(0.06, 0.0));
            assert!(clock.tick(0.06, 0.0));
            clock.write(&mut data);
            assert_eq!(&data, expected, "{style:?}");
        }
    }
}

#[test]
fn a_primed_flipbook_leaves_its_first_frame_at_once_and_loops_where_its_chain_ends() {
    const OPENING: u8 = 10;
    const MIDDLE: u8 = 20;
    const END: u8 = 30;
    for (folder, tail, [wrapped, later, last]) in [
        ("flipbook-loop", Some(0), [OPENING, MIDDLE, END]),
        ("flipbook-intro", Some(1), [MIDDLE, END, MIDDLE]),
        ("flipbook-null-tail", None, [OPENING, MIDDLE, END]),
    ] {
        let mut p = Paint::new("Monitor");
        for (field, kind) in [("AnimNext", PropertyType::Object), ("MaxFrameRate", PropertyType::Float), ("PrimeCount", PropertyType::Byte)] {
            p.package.property(p.texture, field, kind, 0);
        }
        let film = [("Intro", OPENING), ("Loop", MIDDLE), ("End", END)].map(|(name, green)| p.picture(name, [2, 1], &[[0, green, 0, 255]; 2]));
        for (frame, next) in film.into_iter().zip([Some(1), Some(2), tail]) {
            if let Some(next) = next {
                p.package.default_value(frame, "AnimNext", DefaultValue::Object(film[next]));
            }
        }
        p.package.default_value(film[0], "MaxFrameRate", DefaultValue::Float(0.7));
        p.package.default_value(film[0], "PrimeCount", DefaultValue::Byte(1));

        for field in ["SelfIllumination", "Specular", "SpecularityMask"] {
            p.package.property(p.shader, field, PropertyType::Object, 0);
        }
        let env = p.mover("TexEnvMap");
        let flat = p.texture("Glass", SECOND);
        let shine = p.moved(env, flat, []);
        let screen = p.object(p.shader, "Screen", [("Diffuse", film[0]), ("SelfIllumination", film[0]), ("Specular", shine), ("SpecularityMask", film[0])]);
        let (mut game, id) = open(folder, &[&p]);
        let (source, state) = game.material_source(id, screen).unwrap();
        assert!(state.unlit);
        assert_eq!(source.specular.unwrap().mask, SpecularMask::BaseAlpha);
        let mut variants = Vec::from(animated_paths(&mut game, source));
        for style in [None, Some(TileStyle::Masked), Some(TileStyle::Translucent)] {
            let (image, clock) = game.ui_picture(id, film[0], style).unwrap().0.into_parts();
            variants.push((image.data.unwrap(), clock.unwrap()));
        }
        for (variant, (pixels, clock)) in variants.iter_mut().enumerate() {
            for (delta, changed, green) in [(0.0, false, OPENING), (0.5, true, MIDDLE), (0.5, false, MIDDLE), (0.5, true, END), (1.5, true, wrapped), (1.5, true, later)] {
                assert_eq!(clock.tick(delta, 0.0), changed, "{folder} {variant} {green}");
                if changed {
                    clock.write(pixels);
                }
                assert_eq!(pixels[1], green, "{folder} {variant}");
            }
        }

        let (mut styled, _) = game.ui_picture(id, film[0], Some(TileStyle::Masked)).unwrap();
        styled.sync_flipbook(&variants[0].1);
        let (image, clock) = styled.into_parts();
        let (mut pixels, mut clock) = (image.data.unwrap(), clock.unwrap());
        assert_eq!(pixels[1], later, "{folder}");
        assert!(!clock.tick(0.5, 0.0), "{folder}");
        assert!(clock.tick(1.0, 0.0), "{folder}");
        clock.write(&mut pixels);
        assert_eq!(pixels[1], last, "{folder}");
    }
}

#[test]
fn a_flipbook_with_a_frame_that_cannot_replace_the_first_stays_still() {
    let mut p = Paint::new("Stuck");
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    let bgra = [[30, 20, 200, 255]; 8];
    let [turned, looped, empty, gone, late] = [(); 5].map(|()| p.picture("Head", [4, 2], &bgra));
    let tall = p.picture("Tall", [2, 4], &bgra);
    let blank = p.package.texture(p.texture, "Blank", Vec::new());
    p.package.default_value(blank, "Format", DefaultValue::Byte(5));
    let missing = p.package.import("Gone", ("Engine", "Texture"), "Gone");
    let fits = p.picture("Fits", [4, 2], &bgra);
    for (frame, next) in [(turned, tall), (looped, looped), (empty, blank), (gone, missing), (late, fits), (fits, tall)] {
        p.package.default_value(frame, "AnimNext", DefaultValue::Object(next));
    }
    let (mut game, id) = open("stuck-flipbooks", &[&p]);
    for (case, head) in [("other sides", turned), ("itself", looped), ("no pixels", empty), ("no export", gone), ("a later frame", late)] {
        for style in [None, Some(TileStyle::Masked), Some(TileStyle::Translucent)] {
            let (image, animation) = game.ui_picture(id, head, style).expect(case).0.into_parts();
            assert!(animation.is_none(), "{case} {style:?}");
            let alpha = if style == Some(TileStyle::Translucent) { 0_u8 } else { 255 };
            assert_eq!((image.width(), image.height()), (4, 2), "{case}");
            assert_eq!(image.data.unwrap()[..32], [[200, 20, 30, alpha]; 8].concat(), "{case} {style:?}");
        }
        let (source, _) = game.material_source(id, head).unwrap();
        let (image, animation) = game.source_layers(source, TextureDecode::Keep).unwrap().picture.into_parts();
        assert!(animation.is_none(), "{case}");
        assert_eq!(image.data.unwrap(), bgra.concat(), "{case}");
    }
}

#[test]
fn a_ui_texture_with_its_own_clock_never_borrows_the_flipbook_of_its_bitmap() {
    let mut p = Paint::new("Clocks");
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    let bgra = [[30, 20, 200, 255]; 64];
    let next = p.picture("Next", [8, 8], &bgra);
    let film = p.picture("Film", [8, 8], &bgra);
    let (water, texels) = p.ripples();
    let [movie, fire] = ["MovieTexture", "FireTexture"].map(|class| {
        let class = p.package.class(class, Some(p.texture));
        let texture = p.package.texture(class, "Own", vec![([8, 8], bgra.concat())]);
        p.package.default_value(texture, "Format", DefaultValue::Byte(5));
        texture
    });
    for frame in [film, texels, movie, fire] {
        p.package.default_value(frame, "AnimNext", DefaultValue::Object(next));
    }
    let (mut game, id) = open("ui-own-clocks", &[&p]);
    for style in [None, Some(TileStyle::Masked), Some(TileStyle::Translucent)] {
        for (case, material, plays) in [("film", film, true), ("source", texels, true), ("wet", water, false), ("movie", movie, false), ("fire", fire, false)] {
            let (picture, _) = game.ui_picture(id, material, style).expect(case);
            assert_eq!(picture.into_parts().1.is_some(), plays, "{case} {style:?}");
        }
    }
}

#[test]
fn an_opaque_ui_combiner_ignores_its_tint_alpha() {
    let mut p = Paint::new("Sign");
    for (field, kind) in [("AlphaTest", PropertyType::Bool), ("AlphaRef", PropertyType::Byte)] {
        p.package.property(p.blend, field, kind, 0);
    }
    let base = p.picture("Base", [2, 1], &[[30, 20, 200, 255]; 2]);
    let panner = p.mover("TexPanner");
    let moving = p.moved(panner, base, PAN);
    let (clear, dim) = (p.solid([128, 255, 255, 0]), p.solid([128, 255, 255, 200]));
    let [first, second, panned, solid] = [[clear, base], [base, clear], [clear, moving], [dim, base]].map(|[first, second]| {
        let product = p.object(p.combiner, "Product", [("Material1", first), ("Material2", second)]);
        p.package.default_value(product, "CombineOperation", DefaultValue::Byte(ColorOperation::Multiply as u8));
        product
    });
    let tested = p.blended(FrameBufferBlending::Overwrite, solid);
    p.package.default_value(tested, "AlphaTest", DefaultValue::Bool(true));
    p.package.default_value(tested, "AlphaRef", DefaultValue::Byte(127));
    let (mut game, id) = open("ui-opaque-combiner", &[&p]);
    for (case, material) in [("constant first", first), ("constant second", second), ("panner", panned), ("alpha test", tested)] {
        let (image, _) = game.ui_texture(id, material).expect(case);
        assert_eq!((image.width(), image.height()), (2, 1), "{case}");
        assert_eq!(&image.data.unwrap()[..8], [[100, 20, 30, 255]; 2].concat(), "{case}");
    }
}

#[test]
fn an_invisible_ui_material_has_no_picture() {
    let mut p = Paint::new("Hidden");
    let base = p.texture("Base", BASE);
    let hidden = [0, base].map(|material| p.blended(FrameBufferBlending::Invisible, material));
    let (mut game, id) = open("ui-invisible", &[&p]);
    for material in hidden {
        assert!(game.ui_texture(id, material).is_none(), "{material}");
    }
}

#[test]
fn a_ui_combiner_takes_its_grid_and_clamp_from_the_selected_colour() {
    let mut p = Paint::new("Badge");
    p.package.property(p.texture, "VClampMode", PropertyType::Byte, 0);
    let colour = p.picture("Colour", [2, 1], &[[30, 20, 200, 9], [240, 100, 40, 9]]);
    p.package.default_value(colour, "VClampMode", DefaultValue::Byte(1));
    let alpha = p.picture("Alpha", [4, 1], &[64, 255, 128, 255].map(|a| [1, 2, 3, a]));
    let badges = [
        ([colour, alpha], ColorOperation::Material1, AlphaOperation::Material2),
        ([alpha, colour], ColorOperation::Material2, AlphaOperation::Material1),
    ].map(|([first, second], color_from, alpha_from)| {
        let picked = p.object(p.combiner, "Picked", [("Material1", first), ("Material2", second)]);
        p.package.default_value(picked, "CombineOperation", DefaultValue::Byte(color_from as u8));
        p.package.default_value(picked, "AlphaOperation", DefaultValue::Byte(alpha_from as u8));
        p.blended(FrameBufferBlending::AlphaBlend, picked)
    });
    let (mut game, id) = open("ui-selected-colour", &[&p]);
    for material in badges {
        let (image, _) = game.ui_texture(id, material).unwrap();
        assert_eq!((image.width(), image.height()), (2, 1));
        assert_eq!(&image.data.unwrap()[..8], [[50, 5, 8, 64], [20, 50, 120, 128]].concat());
        let ImageSampler::Descriptor(sampler) = image.sampler else { panic!("no sampler descriptor") };
        assert_eq!((sampler.address_mode_u, sampler.address_mode_v), (ImageAddressMode::Repeat, ImageAddressMode::ClampToEdge));
    }
}

#[test]
fn a_ui_glow_blends_by_its_mask_before_the_tint_and_the_opacity() {
    const PLAIN: [[u8; 4]; 4] = [[200, 20, 30, 255]; 4];
    const MIXED: [[u8; 4]; 4] = [[200, 20, 30, 255], [120, 60, 135, 255], [0, 255, 37, 255], [150, 79, 32, 255]];
    const TINTED: [[u8; 4]; 4] = [[100, 20, 8, 255], [60, 60, 34, 255], [0, 255, 9, 255], [75, 79, 8, 255]];
    const FADED: [[u8; 4]; 4] = [[0; 4], [85, 33, 72, 160], [0, 255, 37, 255], [150, 79, 32, 255]];
    const OWN_MASK: [[u8; 4]; 4] = [[120, 60, 135, 255], [120, 60, 135, 255], [0, 255, 37, 255], [0, 255, 37, 255]];
    let mut p = Paint::new("Neon");
    p.declare_glow();
    let base = p.picture("Base", [4, 1], &[0, 128, 255, 64].map(|a| [30, 20, 200, a]));
    let glow = p.picture("Glow", [2, 1], &[[240, 100, 40, 128], [37, 255, 0, 255]]);
    let mask = p.picture("Mask", [8, 1], &[0, 7, 128, 7, 255, 7, 64, 7].map(|a| [9, 9, 9, a]));
    let opacity = p.picture("Opacity", [4, 1], &[0, 128, 255, 255].map(|a| [9, 9, 9, a]));
    let panner = p.mover("TexPanner");
    let panned = p.moved(panner, glow, PAN);
    let lamp = p.glowing([base, glow], mask, 0);
    let color = p.mover("ColorModifier");
    p.package.property(color, "Color", PropertyType::Struct(p.color), 0);
    let tinted = p.object(color, "Tinted", [("Material", lamp)]);
    p.package.default_value(tinted, "Color", DefaultValue::Color([128, 255, 64, 255]));
    let cases = [
        ("separate mask", lamp, MIXED),
        ("diffuse as mask", p.glowing([base, glow], base, 0), MIXED),
        ("glow as mask", p.glowing([base, glow], glow, 0), OWN_MASK),
        ("diffuse as glow", p.glowing([base; 2], mask, 0), PLAIN),
        ("panner", p.glowing([base, panned], mask, 0), MIXED),
        ("outer tint", tinted, TINTED),
        ("opacity", p.glowing([base, glow], mask, opacity), FADED),
    ];
    let (mut game, id) = open("ui-glow", &[&p]);
    for (case, material, expected) in cases {
        let (image, _) = game.ui_texture(id, material).expect(case);
        assert_eq!((image.width(), image.height()), (4, 1), "{case}");
        assert_eq!(&image.data.unwrap()[..16], expected.concat(), "{case}");
    }
}

#[test]
fn a_ui_glow_that_cannot_be_read_leaves_the_diffuse_as_it_is() {
    let mut p = Paint::new("Neon");
    p.declare_glow();
    let [base, glow, mask] = [[30, 20, 200, 255], [240, 100, 40, 255], [9, 9, 9, 128]].map(|pixel| p.picture("Panel", [2, 1], &[pixel; 2]));
    let (empty, short) = (p.picture("Empty", [2, 1], &[]), p.picture("Short", [2, 1], &[[0, 0, 0, 255]]));
    let (scaler, channel, env) = (p.mover("TexScaler"), p.mover("TexCoordSource"), p.mover("TexEnvMap"));
    let scaled = p.moved(scaler, glow, [("UScale", 2.0)]);
    let (second_stream, reflected) = (p.on_stream(channel, 1, glow), p.moved(env, glow, []));
    let (solid, product) = (p.solid([255; 4]), p.multiply([glow, mask]));
    let nested = p.shader("Nested", glow, 0);
    let mut cases: Vec<_> = [empty, short, scaled, second_stream, reflected, solid, product, nested].map(|glow| p.glowing([base, glow], mask, 0)).into();
    cases.extend([empty, short, solid, product].map(|mask| p.glowing([base, glow], mask, 0)));
    let blank = p.glowing([empty, glow], mask, 0);
    let (mut game, id) = open("ui-glow-missing", &[&p]);
    for (case, material) in cases.into_iter().enumerate() {
        let (image, _) = game.ui_texture(id, material).unwrap();
        assert_eq!(&image.data.unwrap()[..8], [[200, 20, 30, 255]; 2].concat(), "case {case}");
    }
    assert!(game.ui_texture(id, blank).is_none());
}

#[test]
fn a_ui_glow_covers_in_a_second_pass_with_opacity_and_by_its_mask_without() {
    let mut p = Paint::new("Neon");
    p.declare_glow();
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    let base = p.picture("Base", [4, 1], &[0, 128, 64, 200].map(|a| [30, 20, 200, a]));
    let glow = p.picture("Glow", [2, 1], &[[240, 100, 40, 9], [37, 255, 0, 9]]);
    let [mask, opacity] = [[255, 128, 255, 64], [0, 128, 64, 255]].map(|alphas| p.picture("Mask", [4, 1], &alphas.map(|a| [9, 9, 9, a])));
    let half = p.solid([9, 9, 9, 128]);
    let covered = p.glowing([base, glow], mask, opacity);
    let color = p.mover("ColorModifier");
    p.package.property(color, "Color", PropertyType::Struct(p.color), 0);
    let tinted = p.object(color, "Tinted", [("Material", covered)]);
    p.package.default_value(tinted, "Color", DefaultValue::Color([128, 255, 64, 128]));
    let [bare, own] = [glow, base].map(|glow| p.glowing([base, glow], mask, 0));
    let [blended, blended_own] = [bare, own].map(|lamp| p.blended(FrameBufferBlending::AlphaBlend, lamp));
    let [cut, cut_opacity] = [0, base].map(|opacity| {
        let lamp = p.glowing([base, glow], mask, opacity);
        p.package.default_value(lamp, "OutputBlending", DefaultValue::Byte(1));
        lamp
    });
    let cases = [
        ("opacity", covered, [[0; 4], [85, 33, 72, 160], [38, 68, 15, 112], [150, 79, 32, 255]]),
        ("diffuse as opacity", p.glowing([base, glow], mask, base), [[0; 4], [85, 33, 72, 160], [38, 68, 15, 112], [126, 63, 26, 211]]),
        ("diffuse as glow", p.glowing([base; 2], mask, opacity), [[0; 4], [125, 13, 19, 160], [88, 9, 13, 112], [200, 20, 30, 255]]),
        ("constant opacity", p.glowing([base, glow], mask, half), [[70, 55, 128, 192], [85, 33, 72, 160], [50, 133, 26, 192], [88, 41, 18, 144]]),
        ("outer tint", tinted, [[0; 4], [25, 17, 9, 88], [11, 34, 2, 60], [44, 41, 5, 144]]),
        ("final blend", blended, [[40, 100, 240, 255], [60, 30, 68, 128], [0, 255, 37, 255], [38, 20, 8, 64]]),
        ("final blend, diffuse as glow", blended_own, [[200, 20, 30, 255], [100, 10, 15, 128], [200, 20, 30, 255], [50, 5, 8, 64]]),
        ("alpha test", cut, [[40, 100, 240, 255], [120, 60, 135, 255], [0, 255, 37, 255], [0; 4]]),
        ("alpha test with opacity", cut_opacity, [[0; 4], [120, 60, 135, 255], [0; 4], [150, 79, 32, 255]]),
    ];
    let (mut game, id) = open("ui-glow-cover", &[&p]);
    for (case, material, expected) in cases {
        let (image, _) = game.ui_texture(id, material).expect(case);
        assert_eq!(&image.data.unwrap()[..16], expected.concat(), "{case}");
    }
}

fn rgba_of(image: &Image) -> Vec<u8> {
    let mut data = image.data.clone().unwrap();
    if image.texture_descriptor.format == wgpu_types::TextureFormat::Bgra8UnormSrgb {
        data.as_chunks_mut::<4>().0.iter_mut().for_each(|texel| texel.swap(0, 2));
    }
    data
}

fn wrap_of(image: &Image) -> [ImageAddressMode; 2] {
    let ImageSampler::Descriptor(sampler) = &image.sampler else { panic!("no sampler descriptor") };
    [sampler.address_mode_u, sampler.address_mode_v]
}

#[test]
fn an_unlit_picture_has_its_colour_and_alpha_once() {
    const FLAT: [[u8; 4]; 2] = [[200, 20, 30, 255], [200, 20, 30, 100]];
    const FADED: [[u8; 4]; 2] = [[200, 20, 30, 0], [200, 20, 30, 128]];
    let mut p = Paint::new("Sprites");
    p.declare_glow();
    for (field, kind) in [("AlphaTest", PropertyType::Bool), ("AlphaRef", PropertyType::Byte)] {
        p.package.property(p.blend, field, kind, 0);
    }
    let base = p.picture("Base", [2, 1], &[255, 100].map(|a| [30, 20, 200, a]));
    let glow = p.picture("Glow", [2, 1], &[[240, 100, 40, 9]; 2]);
    let mask = p.texture("Mask", [0, 128]);
    let (red, dim) = (p.solid([200, 20, 30, 0]), p.solid([128, 255, 255, 255]));
    let (_, sky) = p.reflection();
    let [lamp, panel, fog] = [p.glowing([base, glow], mask, 0), p.shader("Panel", base, mask), p.shader("Fog", red, mask)];
    let [cube_first, cube_second, solid_first, solid_second] = [[sky, base], [base, sky], [dim, base], [base, dim]].map(|sides| p.multiply(sides));
    let tested = p.blended(FrameBufferBlending::Overwrite, cube_first);
    p.package.default_value(tested, "AlphaTest", DefaultValue::Bool(true));
    let panner = p.mover("TexPanner");
    let moving = p.moved(panner, lamp, PAN);
    let color = p.mover("ColorModifier");
    p.package.property(color, "Color", PropertyType::Struct(p.color), 0);
    let [tinted, tinted_panel] = [base, panel].map(|material| {
        let object = p.object(color, "Tinted", [("Material", material)]);
        p.package.default_value(object, "Color", DefaultValue::Color([128, 255, 64, 128]));
        object
    });
    let cases = [
        ("bitmap", base, FLAT),
        ("masked glow", lamp, [[200, 20, 30, 0], [120, 60, 135, 128]]),
        ("moving masked glow", moving, [[200, 20, 30, 0], [120, 60, 135, 128]]),
        ("opacity", panel, FADED),
        ("solid with opacity", fog, FADED),
        ("cube first", cube_first, FLAT),
        ("cube second", cube_second, FLAT),
        ("cube with an alpha test", tested, FLAT),
        ("solid first", solid_first, [[100, 20, 30, 255], [100, 20, 30, 100]]),
        ("solid second", solid_second, [[100, 20, 30, 255], [100, 20, 30, 100]]),
        ("tint", tinted, [[100, 20, 8, 128], [100, 20, 8, 50]]),
        ("tint over opacity", tinted_panel, [[100, 20, 8, 0], [100, 20, 8, 64]]),
    ];
    let (mut game, id) = open("unlit-colour", &[&p]);
    for (case, material, expected) in cases {
        let UnlitPicture { picture, state, .. } = game.unlit_picture(id, material).expect(case);
        assert_eq!(picture.image().size().to_array(), [2, 1], "{case}");
        assert_eq!(rgba_of(picture.image()), expected.concat(), "{case}");
        assert_eq!((state.color, state.combiner_color), (None, None), "{case}");
        assert_eq!(state.uv.len(), usize::from(material == moving), "{case}");
    }
}

#[test]
fn an_unlit_picture_is_white_only_for_vertex_colour() {
    let mut p = Paint::new("Sprites");
    let vertex = p.package.class("VertexColor", None);
    let vertices = p.package.object(vertex, "Vertices");
    let red = p.solid([200, 20, 30, 128]);
    let (cube, sky) = p.reflection();
    let base = p.texture("Base", BASE);
    let blank = [cube, p.multiply([sky, red]), p.blended(FrameBufferBlending::Invisible, base)];
    let (mut game, id) = open("unlit-constant", &[&p]);
    for (material, expected) in [(vertices, [255; 4]), (red, [200, 20, 30, 128])] {
        assert_eq!(rgba_of(game.unlit_picture(id, material).unwrap().picture.image()), expected);
    }
    for material in blank {
        assert!(game.unlit_picture(id, material).is_none(), "{material}");
    }
}

#[test]
fn an_unlit_picture_clamps_each_axis_like_its_bitmap() {
    let mut p = Paint::new("Decals");
    p.package.property(p.texture, "VClampMode", PropertyType::Byte, 0);
    p.package.property(p.texture, "LODSet", PropertyType::Byte, 0);
    p.package.int_property(p.texture, "MinLOD", 0);
    let base = p.picture("Base", [2, 2], &[[30, 20, 200, 255]; 4]);
    p.package.default_value(base, "VClampMode", DefaultValue::Byte(1));
    p.package.default_value(base, "LODSet", DefaultValue::Byte(2));
    p.package.default_int(base, "MinLOD", 1);
    let dim = p.solid([128, 255, 255, 255]);
    let product = p.multiply([dim, base]);
    let mask = p.picture("Mask", [2, 2], &[[0, 0, 0, 128]; 4]);
    let panel = p.shader("Panel", base, mask);
    let (mut game, id) = open("unlit-clamp", &[&p]);
    for (material, levels) in [(base, 1), (product, 2), (panel, 2)] {
        let UnlitPicture { picture, clamp, .. } = game.unlit_picture(id, material).unwrap();
        assert_eq!(clamp, [false, true]);
        assert_eq!(wrap_of(picture.image()), [ImageAddressMode::Repeat, ImageAddressMode::ClampToEdge]);
        assert_eq!(picture.image().texture_descriptor.mip_level_count, levels);
        let ImageSampler::Descriptor(sampler) = &picture.image().sampler else { panic!("no sampler descriptor") };
        assert_eq!(sampler.label.as_deref(), Some("lod set 2 1"));
    }
}

#[test]
fn an_unlit_bitmap_stays_compressed_until_a_tint_needs_its_texels() {
    use wgpu_types::TextureFormat::{Bc1RgbaUnormSrgb, Rgba8UnormSrgb};
    const RED: [u8; 8] = [0, 0xf8, 0, 0, 0, 0, 0, 0];
    let mut p = Paint::new("Decals");
    let base = p.package.texture(p.texture, "Base", vec![([4, 4], RED.to_vec())]);
    p.package.default_value(base, "Format", DefaultValue::Byte(3));
    let panner = p.mover("TexPanner");
    let (moving, panel) = (p.moved(panner, base, PAN), p.shader("Panel", base, 0));
    let color = p.mover("ColorModifier");
    p.package.property(color, "Color", PropertyType::Struct(p.color), 0);
    let [white, tinted] = [[255; 4], [128, 255, 64, 128]].map(|tint| {
        let object = p.object(color, "Tinted", [("Material", base)]);
        p.package.default_value(object, "Color", DefaultValue::Color(tint));
        object
    });
    let (mut game, id) = open("unlit-compressed", &[&p]);
    for material in [base, moving, panel, white] {
        let picture = game.unlit_picture(id, material).unwrap().picture;
        assert_eq!(picture.image().texture_descriptor.format, Bc1RgbaUnormSrgb);
        assert_eq!(picture.into_first_frame().data.unwrap(), RED);
    }
    let picture = game.unlit_picture(id, tinted).unwrap().picture;
    assert_eq!(picture.image().texture_descriptor.format, Rgba8UnormSrgb);
    assert_eq!(picture.into_first_frame().data.unwrap(), [[128, 0, 0, 128]; 16].concat());
}

#[test]
fn an_unlit_tint_reaches_every_frame_of_a_moving_bitmap() {
    let mut p = Paint::new("Fires");
    p.declare_glow();
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    p.package.property(p.texture, "MaxFrameRate", PropertyType::Float, 0);
    let [film, next] = [[30, 20, 200, 255], [40, 100, 240, 128]].map(|texel| p.picture("Film", [2, 1], &[texel; 2]));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(next));
    p.package.default_value(film, "MaxFrameRate", DefaultValue::Float(10.0));
    let (water, _) = p.ripples();
    let lit_water = p.glowing([water, film], next, 0);
    let color = p.mover("ColorModifier");
    p.package.property(color, "Color", PropertyType::Struct(p.color), 0);
    let [tinted, tinted_water, tinted_lamp] = [film, water, lit_water].map(|material| {
        let object = p.object(color, "Tinted", [("Material", material)]);
        p.package.default_value(object, "Color", DefaultValue::Color([128, 255, 64, 128]));
        object
    });
    let (mut game, id) = open("unlit-moving", &[&p]);

    let (mut image, clock) = game.unlit_picture(id, tinted).unwrap().picture.into_parts();
    let mut clock = clock.unwrap();
    assert_eq!(rgba_of(&image), [[100, 20, 8, 128]; 2].concat());
    assert!(clock.tick(0.11, 0.11));
    clock.write(image.data.as_mut().unwrap());
    assert_eq!(rgba_of(&image), [[120, 100, 10, 64]; 2].concat());

    for material in [tinted_water, tinted_lamp] {
        let (image, clock) = game.unlit_picture(id, material).unwrap().picture.into_parts();
        let (mut data, mut clock) = (image.data.unwrap(), clock.unwrap());
        assert_eq!(data[..4], [50, 20, 3, 25]);
        assert!(clock.tick(0.04, 0.04));
        clock.write(&mut data);
        assert!(data.as_chunks::<4>().0.iter().all(|[r, g, b, _]| (50..=54).contains(r) && (*g, *b) == (20, 3)));
    }
}

#[test]
fn lighting_and_unlit_draws_both_receive_the_original_darken_picture() {
    let mut p = Paint::new("Stains");
    p.package.property(p.shader, "OutputBlending", PropertyType::Byte, 0);
    let base = p.picture("Base", [2, 1], &[[30, 20, 200, 255]; 2]);
    let dark = p.shader("Shade", base, 0);
    p.package.default_value(dark, "OutputBlending", DefaultValue::Byte(6));
    let color = p.mover("ColorModifier");
    p.package.property(color, "Color", PropertyType::Struct(p.color), 0);
    let tinted = p.object(color, "Tinted", [("Material", dark)]);
    p.package.default_value(tinted, "Color", DefaultValue::Color([128, 255, 64, 128]));
    let final_blend = p.blended(FrameBufferBlending::Darken, base);
    let (mut game, id) = open("unlit-darken", &[&p]);
    for (material, expected) in [(dark, [200, 20, 30, 255]), (tinted, [100, 20, 8, 128])] {
        let UnlitPicture { picture, state, .. } = game.unlit_picture(id, material).unwrap();
        assert_eq!(rgba_of(picture.image()), [expected; 2].concat());
        assert!(state.darken);
    }
    for material in [dark, tinted, final_blend] {
        let lit = game.material_texture(id, material, TextureDecode::Keep).unwrap();
        assert_eq!(lit.state.frame_blend(), FrameBufferBlending::Darken);
        assert_eq!(rgba_of(lit.picture.image()), [[200, 20, 30, 255]; 2].concat());
    }
}

#[test]
fn an_unlit_combiner_moves_with_its_flat_colour_on_either_side() {
    let mut p = Paint::new("Screens");
    for (field, kind) in [("AnimNext", PropertyType::Object), ("MaxFrameRate", PropertyType::Float), ("VClampMode", PropertyType::Byte)] {
        p.package.property(p.texture, field, kind, 0);
    }
    let [film, next] = [[30, 20, 200, 255], [40, 100, 240, 128]].map(|texel| p.picture("Film", [2, 1], &[texel; 2]));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(next));
    p.package.default_value(film, "MaxFrameRate", DefaultValue::Float(10.0));
    p.package.default_value(film, "VClampMode", DefaultValue::Byte(1));
    let (_, sky) = p.reflection();
    let dim = p.solid([128, 255, 64, 255]);
    let panner = p.mover("TexPanner");
    let panned = p.moved(panner, film, PAN);
    let color = p.mover("ColorModifier");
    p.package.property(color, "Color", PropertyType::Struct(p.color), 0);
    let mut outer = |sides| {
        let product = p.multiply(sides);
        let moving = p.moved(panner, product, [("PanRate", 0.5)]);
        let tinted = p.object(color, "Tinted", [("Material", moving)]);
        p.package.default_value(tinted, "Color", DefaultValue::Color([255, 128, 255, 128]));
        tinted
    };
    let cases = [
        ("cube first", outer([sky, panned]), [[200, 10, 30, 128], [240, 50, 40, 64]]),
        ("cube second", outer([panned, sky]), [[200, 10, 30, 128], [240, 50, 40, 64]]),
        ("solid first", outer([dim, panned]), [[100, 10, 8, 128], [120, 50, 10, 64]]),
        ("solid second", outer([panned, dim]), [[100, 10, 8, 128], [120, 50, 10, 64]]),
    ];
    let (mut game, id) = open("unlit-moving-combiner", &[&p]);
    for (case, material, [first, second]) in cases {
        let UnlitPicture { picture, state, clamp } = game.unlit_picture(id, material).expect(case);
        let rates: Vec<_> = state.uv.iter().map(|modifier| if let UvModifier::Panner { rate, .. } = modifier { *rate } else { 0.0 }).collect();
        assert_eq!(rates, [0.5, 0.25], "{case}");
        assert_eq!(clamp, [false, true], "{case}");
        assert_eq!(wrap_of(picture.image()), [ImageAddressMode::Repeat, ImageAddressMode::ClampToEdge], "{case}");
        let (mut image, clock) = picture.into_parts();
        let mut clock = clock.expect(case);
        assert_eq!(rgba_of(&image), [first; 2].concat(), "{case}");
        assert!(clock.tick(0.11, 0.11), "{case}");
        clock.write(image.data.as_mut().unwrap());
        assert_eq!(rgba_of(&image), [second; 2].concat(), "{case}");
    }
}

#[test]
fn an_unlit_pair_of_bitmaps_keeps_both_colours_when_only_one_has_frames() {
    let mut p = Paint::new("Displays");
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    let [base, next, grain] = [[90, 60, 30, 255], [10, 70, 40, 255], [0, 255, 255, 255]].map(|pixel| p.picture("Tile", [2, 1], &[pixel; 2]));
    p.package.default_value(base, "AnimNext", DefaultValue::Object(next));
    let panels = [[base, grain], [grain, base]].map(|sides| p.multiply(sides));
    let (mut game, id) = open("unlit-mixed-frames", &[&p]);
    for material in panels {
        let picture = game.unlit_picture(id, material).unwrap().picture;
        assert_eq!(&rgba_of(picture.image())[..3], &[30, 60, 0]);
    }
}

#[test]
fn a_flat_reflection_keeps_the_colour_coordinates_beside_separate_opacity() {
    let mut p = Paint::new("Displays");
    let [base, mask] = [BASE, OWN].map(|alphas| p.texture("Pixels", alphas));
    let (_, sky) = p.reflection();
    let panner = p.mover("TexPanner");
    let screen = p.moved(panner, base, PAN);
    let panels = [[sky, screen], [screen, sky]].map(|inputs| {
        let mix = p.multiply(inputs);
        let pane = p.shader("Panel", mix, mask);
        p.moved(panner, pane, [("PanRate", 0.5)])
    });
    let (mut game, id) = open("unlit-mapped-opacity", &[&p]);
    for panel in panels {
        let UnlitPicture { picture, state, .. } = game.unlit_picture(id, panel).unwrap();
        let pixels = rgba_of(picture.image());
        assert_eq!([pixels[3], pixels[7]], OWN);
        assert!(matches!(state.uv.as_slice(), [UvModifier::Panner { rate: 0.5, .. }, UvModifier::Panner { rate: 0.25, .. }]));
        assert!(state.env_map.is_none());
    }
}

#[test]
fn an_unlit_combiner_never_shows_a_bitmap_that_only_supplies_alpha() {
    let mut p = Paint::new("Mirrors");
    p.package.property(p.texture, "AnimNext", PropertyType::Object, 0);
    let [film, next] = [BASE, OWN].map(|alphas| p.texture("Film", alphas));
    p.package.default_value(film, "AnimNext", DefaultValue::Object(next));
    let (_, sky) = p.reflection();
    let mirrors = [
        ([sky, film], ColorOperation::Material1, AlphaOperation::Material2),
        ([film, sky], ColorOperation::Material2, AlphaOperation::Material1),
    ].map(|([first, second], color_from, alpha_from)| {
        let mirror = p.object(p.combiner, "Mirror", [("Material1", first), ("Material2", second)]);
        p.package.default_value(mirror, "CombineOperation", DefaultValue::Byte(color_from as u8));
        p.package.default_value(mirror, "AlphaOperation", DefaultValue::Byte(alpha_from as u8));
        mirror
    });
    let (mut game, id) = open("unlit-alpha-only", &[&p]);
    for material in mirrors {
        assert!(game.unlit_picture(id, material).is_none(), "{material}");
    }
}

fn movie_class(p: &mut Paint) -> i32 {
    let class = p.package.class("MovieTexture", Some(p.texture));
    p.package.property(class, "MovieFilename", PropertyType::Str, 0);
    p.package.int_property(class, "FrameRate", 0);
    class
}

fn poster(p: &mut Paint, class: i32, name: &str) -> i32 {
    let texture = p.package.texture(class, name, vec![([2, 1], vec![10, 20, 200, 255, 40, 100, 240, 128]), ([1, 1], vec![25, 60, 220, 192])]);
    p.package.default_value(texture, "Format", DefaultValue::Byte(5));
    texture
}

fn movie(p: &mut Paint, class: i32, name: &str, file: &str) -> i32 {
    let clip = poster(p, class, name);
    p.package.default_value(clip, "MovieFilename", DefaultValue::Str(file.to_owned()));
    clip
}

fn assert_starts_on_its_poster(picture: Picture, path: &str, file: &str, frame_rate: i32) {
    let (image, animation) = picture.into_parts();
    let descriptor = &image.texture_descriptor;
    assert_eq!((descriptor.format, descriptor.mip_level_count), (wgpu_types::TextureFormat::Rgba8UnormSrgb, 1));
    assert_eq!(image.size().to_array(), [2, 1]);
    assert_eq!(image.data.unwrap(), [200, 20, 10, 255, 240, 100, 40, 128]);
    let Some(ImageAnimation::Movie(movie)) = animation else { panic!("{path} is not a movie") };
    assert_eq!((movie.path.as_str(), movie.file.as_str(), movie.frame_rate), (path, file, frame_rate));
}

#[test]
fn a_self_lit_movie_starts_on_its_poster_and_keeps_its_own_path_across_an_import() {
    let mut inner = Paint::new("MeshSkins");
    inner.declare_glow();
    let class = movie_class(&mut inner);
    let clip = movie(&mut inner, class, "Clip", "Reels\\Projector.RoQ");
    inner.package.default_int(clip, "FrameRate", 25);
    let group = inner.package.class("Package", None);
    let group = inner.package.object(group, "Movies");
    inner.package.set_outer(clip, group);
    let screen = inner.glowing([clip; 2], 0, 0);
    let mut outer = Paint::new("Rooms");
    let far = outer.package.import("MESHSKINS", ("MESHSKINS", "Shader"), "DRAWN");

    let (mut game, id) = open("movie-import", &[&outer, &inner]);
    let (inner_id, _) = game.export_by_path("MeshSkins.Drawn").unwrap();
    for (package, material) in [(id, far), (inner_id, screen)] {
        let (source, state) = game.material_source(package, material).unwrap();
        assert!(state.unlit);
        assert_eq!((source.texture, source.glow), (Some((inner_id, export_index(clip).unwrap())), None));
        let SourceLayers { picture, glow } = game.source_layers(source, TextureDecode::Keep).unwrap();
        assert!(glow.is_none());
        assert_starts_on_its_poster(picture, "MeshSkins.Movies.Clip", "Reels\\Projector.RoQ", 25);
    }
}

#[test]
fn a_movie_without_a_rate_plays_at_thirty_and_one_without_a_file_stays_a_bitmap() {
    let mut p = Paint::new("Screens");
    let class = movie_class(&mut p);
    let plain = p.texture;
    let unrated = movie(&mut p, class, "Clip", "Reel.roq");
    let zero = movie(&mut p, class, "Zero", "Slow.roq");
    p.package.default_int(zero, "FrameRate", 0);
    let stills = [movie(&mut p, class, "Empty", ""), poster(&mut p, class, "Missing"), poster(&mut p, plain, "Plain")];
    let (mut game, id) = open("movie-still", &[&p]);
    let mut picture = |material| {
        let (source, _) = game.material_source(id, material).unwrap();
        game.source_layers(source, TextureDecode::Keep).unwrap().picture
    };
    assert_starts_on_its_poster(picture(unrated), "Screens.Clip", "Reel.roq", 30);
    assert_starts_on_its_poster(picture(zero), "Screens.Zero", "Slow.roq", 0);
    for still in stills {
        let (image, animation) = picture(still).into_parts();
        assert!(animation.is_none(), "{still}");
        let descriptor = &image.texture_descriptor;
        assert_eq!((descriptor.format, descriptor.mip_level_count), (wgpu_types::TextureFormat::Bgra8UnormSrgb, 2), "{still}");
        assert_eq!(image.data.unwrap(), [10, 20, 200, 255, 40, 100, 240, 128, 25, 60, 220, 192], "{still}");
    }
}
