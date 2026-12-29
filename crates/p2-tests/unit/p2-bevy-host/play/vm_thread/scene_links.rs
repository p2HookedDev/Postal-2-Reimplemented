use super::*;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};
use p2_unreal::Value;

const PACKAGE: &str = "Switches";
const MATERIAL: &str = "Material";
const MODIFIER: &str = "Modifier";
const SWITCH: &str = "MaterialSwitch";
const MOD_SWITCH: &str = "SeasonSwitch";
const HOLDER: &str = "Holder";
const TARGET: &str = "Target";
const WALL: &str = "Switches.Wall";
const DAY: &str = "Switches.Day";
const NIGHT: &str = "Skins.Night";

struct Fixture {
    vm: Vm<Arc<Loader>>,
    wall: i32,
    holder: i32,
}

fn fixture(tag: &str, wall_class: &str) -> Fixture {
    let mut package = PackageBuilder::new(PACKAGE);
    let actor = package.class("Actor", None);
    let info = package.class("LevelInfo", Some(actor));
    package.property(info, "TimeSeconds", PropertyType::Float, 0);
    package.object(info, "MapLevel");
    package.class("GameInfo", Some(actor));
    let material = package.class(MATERIAL, None);
    let modifier = package.class(MODIFIER, Some(material));
    package.property(modifier, MATERIAL, PropertyType::Object, 0);
    let switch = package.class(SWITCH, Some(modifier));
    let mod_switch = package.class(MOD_SWITCH, Some(switch));
    let holder_class = package.class(HOLDER, None);
    package.property(holder_class, TARGET, PropertyType::Object, 0);
    let day = package.object(material, "Day");
    let wall = package.object(if wall_class == MOD_SWITCH { mod_switch } else { switch }, "Wall");
    package.default_value(wall, MATERIAL, DefaultValue::Object(day));
    let holder = package.object(holder_class, "Holder0");
    package.default_value(holder, TARGET, DefaultValue::Object(wall));
    let dir = package.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load(PACKAGE).unwrap();
    Fixture { vm: Vm::new(Arc::new(loader)), wall, holder }
}

impl Fixture {
    fn load(&mut self, export: i32) -> ObjectId {
        let package = self.vm.loader().loaded_id(PACKAGE).unwrap();
        self.vm.load_object(package, export as usize - 1).unwrap()
    }

    fn referenced_wall(&mut self) -> ObjectId {
        let holder = self.load(self.holder);
        let wall = self.vm.store.read_or(holder, TARGET, None::<ObjectId>).unwrap();
        assert!(self.vm.store.object(wall).class.is_none());
        wall
    }

    fn make(&mut self, class: &str) -> ObjectId {
        let class = self.vm.find_class(PACKAGE, class).unwrap();
        self.vm.new_object(class, None)
    }

    fn choose(&mut self, switch: ObjectId, material: Option<&str>) {
        let material = material.map(|path| self.vm.stub(path, "Texture"));
        assert!(self.vm.store.set(switch, classes::Modifier::Material, Value::Object(material)));
    }

    fn start(&mut self) {
        let package = self.vm.loader().loaded_id(PACKAGE).unwrap();
        let game = self.vm.find_class(PACKAGE, "GameInfo").unwrap();
        let errors = self.vm.begin_play(package, game, "").unwrap();
        assert!(errors.is_empty(), "{errors:?}");
    }

    fn sent(&self, reads: &mut SceneReads) -> Vec<(String, Option<String>)> {
        let mut frame = VmFrame::default();
        reads.pass_switches(&self.vm, &mut frame);
        frame.scene.material_switches
    }
}

fn change(switch: &str, material: Option<&str>) -> (String, Option<String>) {
    (switch.to_owned(), material.map(str::to_owned))
}

#[test]
fn a_switch_changed_before_the_first_pass_goes_out_once_and_then_once_per_change() {
    let mut f = fixture("switch-first-pass", SWITCH);
    let wall = f.load(f.wall);
    f.choose(wall, Some(NIGHT));
    let mut reads = SceneReads::new(&f.vm);
    assert_eq!(f.sent(&mut reads), [change(WALL, Some(NIGHT))]);
    assert!(f.sent(&mut reads).is_empty());
    for material in [Some("Skins.Dawn"), None, Some(NIGHT)] {
        f.choose(wall, material);
        assert_eq!(f.sent(&mut reads), [change(WALL, material)]);
        assert!(f.sent(&mut reads).is_empty());
        f.choose(wall, material);
        assert!(f.sent(&mut reads).is_empty());
    }
}

#[test]
fn a_switch_only_referenced_at_the_start_goes_out_once_it_loads() {
    for (tag, class) in [("switch-promoted", SWITCH), ("switch-promoted-mod", MOD_SWITCH)] {
        let mut f = fixture(tag, class);
        let wall = f.referenced_wall();
        let mut reads = SceneReads::new(&f.vm);
        assert!(f.sent(&mut reads).is_empty());
        assert_eq!(f.load(f.wall), wall);
        assert_eq!(f.sent(&mut reads), [change(WALL, Some(DAY))], "{class}");
        assert!(f.sent(&mut reads).is_empty());
        f.choose(wall, Some(NIGHT));
        assert_eq!(f.sent(&mut reads), [change(WALL, Some(NIGHT))], "{class}");
        assert!(f.sent(&mut reads).is_empty());
    }
}

#[test]
fn a_generic_material_stub_can_load_as_a_switch_under_its_original_id() {
    let mut f = fixture("switch-generic-ref", MOD_SWITCH);
    let stub = f.vm.stub(WALL, MATERIAL);
    let mut reads = SceneReads::new(&f.vm);
    assert!(f.sent(&mut reads).is_empty());
    assert_eq!(f.load(f.wall), stub);
    assert_eq!(f.sent(&mut reads), [change(WALL, Some(DAY))]);
    assert!(f.sent(&mut reads).is_empty());
}

#[test]
fn switches_added_after_the_start_go_out_once_and_other_modifiers_never() {
    let mut f = fixture("switch-added", MOD_SWITCH);
    let mut reads = SceneReads::new(&f.vm);
    let made = f.make(MOD_SWITCH);
    let tint = f.make(MODIFIER);
    for object in [made, tint] {
        f.choose(object, Some(NIGHT));
    }
    let path = f.vm.store.object(made).path.clone();
    let wall = f.referenced_wall();
    assert_eq!(f.sent(&mut reads), [change(&path, Some(NIGHT))]);
    assert!(f.sent(&mut reads).is_empty());
    assert_eq!(f.load(f.wall), wall);
    f.choose(tint, None);
    assert_eq!(f.sent(&mut reads), [change(WALL, Some(DAY))]);
    assert!(f.sent(&mut reads).is_empty());
}

#[test]
fn a_map_loaded_again_sends_its_new_switch_and_not_the_departed_one() {
    let mut f = fixture("switch-map-again", SWITCH);
    f.start();
    let departed = f.load(f.wall);
    f.choose(departed, Some(NIGHT));
    f.vm.leave_level("Elsewhere").unwrap();
    let mut reads = SceneReads::new(&f.vm);
    assert!(f.sent(&mut reads).is_empty());
    f.start();
    assert_ne!(f.load(f.wall), departed);
    assert_eq!(f.sent(&mut reads), [change(WALL, Some(DAY))]);
    assert!(f.sent(&mut reads).is_empty());
}

#[test]
fn a_value_goes_out_again_only_once_it_changes() {
    let mut sent = None;
    assert_eq!(changed(&mut sent, Some(3)), Some(Some(3)));
    assert_eq!(changed(&mut sent, Some(3)), None);
    assert_eq!(changed(&mut sent, Some(5)), Some(Some(5)));
    let mut links = Vec::new();
    assert_eq!(changed(&mut links, vec![1u8]), Some(vec![1]));
    assert_eq!(changed(&mut links, vec![1u8]), None);
    assert_eq!(changed(&mut links, Vec::new()), Some(Vec::new()));
}
