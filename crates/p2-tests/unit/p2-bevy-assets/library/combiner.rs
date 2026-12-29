use super::*;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

const UNCHANGED: u8 = 13;
const CAMERA_COORDS: u8 = 11;
const WORLD_MAP: u8 = 0;
const CAMERA_MAP: u8 = 1;
const PROJECTION: f32 = -1.0;

struct Materials {
    package: PackageBuilder,
    texture: i32,
    scaler: i32,
    channel: i32,
    env_map: i32,
    combiner: i32,
}

impl Materials {
    fn new() -> Self {
        let mut package = PackageBuilder::new("Nested");
        let [texture, scaler, channel, env_map, combiner] = ["Texture", "TexScaler", "TexCoordSource", "TexEnvMap", "Combiner"].map(|class| package.class(class, None));
        for modifier in [scaler, channel, env_map] {
            package.property(modifier, "Material", PropertyType::Object, 0);
            package.property(modifier, "TexCoordSource", PropertyType::Byte, 0);
            package.property(modifier, "TexCoordProjected", PropertyType::Bool, 0);
        }
        package.property(scaler, "UScale", PropertyType::Float, 0);
        package.int_property(channel, "SourceChannel", 0);
        package.property(env_map, "EnvMapType", PropertyType::Byte, 0);
        for input in ["Material1", "Material2", "Mask"] {
            package.property(combiner, input, PropertyType::Object, 0);
        }
        Self { package, texture, scaler, channel, env_map, combiner }
    }

    fn object(&mut self, class: i32, values: impl IntoIterator<Item = (&'static str, DefaultValue)>) -> i32 {
        let object = self.package.object(class, "Drawn");
        for (property, value) in values {
            self.package.default_value(object, property, value);
        }
        object
    }

    fn texture(&mut self) -> i32 {
        self.object(self.texture, [])
    }

    fn scaled(&mut self, scale: f32, material: i32) -> i32 {
        self.object(self.scaler, [("UScale", DefaultValue::Float(scale)), ("TexCoordSource", DefaultValue::Byte(UNCHANGED)), ("Material", DefaultValue::Object(material))])
    }

    fn projected(&mut self, scale: f32, stream: u8, material: i32) -> i32 {
        let values = [
            ("UScale", DefaultValue::Float(scale)),
            ("TexCoordSource", DefaultValue::Byte(stream)),
            ("TexCoordProjected", DefaultValue::Bool(true)),
            ("Material", DefaultValue::Object(material)),
        ];
        self.object(self.scaler, values)
    }

    fn on_stream(&mut self, stream: i32, material: i32) -> i32 {
        self.object(self.channel, [("SourceChannel", DefaultValue::Int(stream)), ("TexCoordSource", DefaultValue::Byte(UNCHANGED)), ("Material", DefaultValue::Object(material))])
    }

    fn reflected(&mut self, map: u8, material: i32) -> i32 {
        self.object(self.env_map, [("EnvMapType", DefaultValue::Byte(map)), ("TexCoordSource", DefaultValue::Byte(CAMERA_COORDS)), ("Material", DefaultValue::Object(material))])
    }

    fn combined(&mut self, material1: i32, material2: i32, mask: i32) -> i32 {
        let combiner = self.object(self.combiner, []);
        self.link(combiner, [material1, material2, mask]);
        combiner
    }

    fn link(&mut self, combiner: i32, inputs: [i32; 3]) {
        for (property, input) in ["Material1", "Material2", "Mask"].into_iter().zip(inputs) {
            self.package.default_value(combiner, property, DefaultValue::Object(input));
        }
    }

    fn open(&self, folder: &str) -> (Game, PackageId) {
        let system = self.package.write_to_temp(&format!("{folder}/System")).unwrap();
        std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
        let mut library = Library::new(None);
        let (game, id) = library.open(system.parent().unwrap(), "System/Nested.u").unwrap();
        (game.clone(), id)
    }
}

fn drawn(game: &mut Game, id: PackageId, combiner: i32) -> Option<Vec<(i32, Vec<f32>, Option<u8>, Option<u8>)>> {
    let program = game.combiner_program((id, export_index(combiner)?))?;
    let scale = |modifier: UvModifier| match modifier {
        UvModifier::Scaler { scale: [scale, _], .. } => scale,
        UvModifier::Projected { .. } => PROJECTION,
        other => panic!("{other:?}"),
    };
    let input = |input: StageInput| (export_reference(input.picture.texture.1), input.uv.into_iter().map(scale).collect(), input.uv_stream, input.env_map);
    Some(program.stages.into_iter().filter_map(|stage| stage.texture).map(input).collect())
}

#[test]
fn each_nested_input_and_mask_takes_the_modifiers_above_it_outermost_first() {
    let mut m = Materials::new();
    let [moss, sand, holes, brick, dirt] = std::array::from_fn(|_| m.texture());
    let (moss_input, sand_input) = (m.scaled(4.0, moss), m.on_stream(5, sand));
    let inner = m.combined(moss_input, sand_input, 0);
    let above_inner = m.scaled(3.0, inner);
    let (holes_input, brick_scaled) = (m.scaled(5.0, holes), m.scaled(6.0, brick));
    let brick_input = m.on_stream(0, brick_scaled);
    let middle = m.combined(above_inner, brick_input, holes_input);
    let streamed = m.on_stream(3, middle);
    let above_middle = m.scaled(2.0, streamed);
    let root = m.combined(above_middle, dirt, 0);
    let (mut game, id) = m.open("nested-combiner-order");

    let expected = vec![
        (moss, vec![2.0, 3.0, 4.0], Some(3), None),
        (sand, vec![2.0, 3.0], Some(5), None),
        (holes, vec![2.0, 5.0], Some(3), None),
        (brick, vec![2.0, 6.0], Some(0), None),
        (dirt, vec![], None, None),
    ];
    assert_eq!(drawn(&mut game, id, root), Some(expected));
}

#[test]
fn coordinates_named_in_a_nested_input_replace_the_inherited_ones() {
    let mut m = Materials::new();
    let [unnamed, first, world, dirt] = std::array::from_fn(|_| m.texture());
    let (first_input, world_input) = (m.on_stream(0, first), m.reflected(WORLD_MAP, world));
    let nested = m.combined(unnamed, first_input, world_input);
    let (reflected, streamed, projected) = (m.reflected(CAMERA_MAP, nested), m.on_stream(6, nested), m.projected(2.0, 6, nested));
    let roots = [reflected, streamed, projected].map(|above| m.combined(above, dirt, 0));
    let (mut game, id) = m.open("nested-combiner-coordinates");

    let cases = [
        (vec![], vec![], (None, Some(CAMERA_MAP))),
        (vec![], vec![], (Some(6), None)),
        (vec![PROJECTION, 2.0], vec![2.0], (Some(6), None)),
    ];
    for (root, (inherited_uv, named_uv, (stream, env_map))) in roots.into_iter().zip(cases) {
        let expected = vec![
            (unnamed, inherited_uv, stream, env_map),
            (world, named_uv.clone(), None, Some(WORLD_MAP)),
            (first, named_uv, Some(0), None),
            (dirt, vec![], None, None),
        ];
        assert_eq!(drawn(&mut game, id, root), Some(expected));
    }
}

#[test]
fn one_nested_combiner_draws_differently_under_each_root() {
    let mut m = Materials::new();
    let [moss, sand, dirt] = std::array::from_fn(|_| m.texture());
    let shared = m.combined(moss, sand, 0);
    let streamed = m.on_stream(2, shared);
    let (scaled, reflected) = (m.scaled(2.0, streamed), m.reflected(CAMERA_MAP, shared));
    let [scaled_root, reflected_root] = [scaled, reflected].map(|above| m.combined(above, dirt, 0));
    let outer = m.on_stream(7, scaled_root);
    let above_root = m.scaled(9.0, outer);
    let (mut game, id) = m.open("nested-combiner-roots");

    let both = |uv: Vec<f32>, stream, env_map| vec![(moss, uv.clone(), stream, env_map), (sand, uv, stream, env_map)];
    let under_root = |mut inputs: Vec<_>| {
        inputs.push((dirt, vec![], None, None));
        inputs
    };
    let cases = [
        (scaled_root, under_root(both(vec![2.0], Some(2), None))),
        (reflected_root, under_root(both(vec![], None, Some(CAMERA_MAP)))),
        (shared, both(vec![], None, None)),
    ];
    let (images, _) = game.material_source(id, above_root).unwrap();
    assert_eq!(images.stages, Some((id, export_index(scaled_root).unwrap())));
    for (combiner, expected) in cases.iter().chain(cases.iter().rev()) {
        assert_eq!(drawn(&mut game, id, *combiner).as_ref(), Some(expected));
    }
}

#[test]
fn a_combiner_inside_itself_has_no_program() {
    let mut m = Materials::new();
    let dirt = m.texture();
    let looped = m.object(m.combiner, []);
    let again = m.scaled(2.0, looped);
    m.link(looped, [again, dirt, 0]);
    let (mut game, id) = m.open("nested-combiner-loop");
    assert_eq!(drawn(&mut game, id, looped), None);
}
