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

fn antiportal_fixture(tag: &str) -> Vm<Arc<Loader>> {
    let mut package = PackageBuilder::new(PACKAGE);
    let vector = package.struct_type("Vector");
    for member in ["X", "Y", "Z"] {
        package.property(vector, member, PropertyType::Float, 0);
    }
    let actor = package.class("Actor", None);
    package.property(actor, "Location", PropertyType::Struct(vector), 0);
    package.property(actor, "CullDistance", PropertyType::Float, 0);
    package.property(actor, "DrawType", PropertyType::Byte, 0);
    package.property(actor, "Owner", PropertyType::Object, 0);
    for flag in ["bHidden", "bDeleteMe", "bOwnerNoSee", "bOnlyOwnerSee"] {
        package.property(actor, flag, PropertyType::Bool, 0);
    }
    let dir = package.write_to_temp(tag).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load(PACKAGE).unwrap();
    Vm::new(Arc::new(loader))
}

fn place(vm: &mut Vm<Arc<Loader>>, draw_type: EDrawType, x: f32, limit: f32) -> ObjectId {
    let class = vm.find_class(PACKAGE, "Actor").unwrap();
    let id = vm.new_object(class, None);
    assert!(vm.store.set(id, classes::Actor::Location, Value::Vector([x, 0.0, 0.0].into())));
    assert!(vm.store.set(id, classes::Actor::CullDistance, Value::Float(limit)));
    assert!(vm.store.set(id, classes::Actor::DrawType, Value::Byte(draw_type as u8)));
    id
}

fn view_from(target: Option<ObjectId>, camera_x: f32) -> p2_unreal::PlayerView {
    p2_unreal::PlayerView { actor: target, location: [camera_x, 0.0, 0.0].into(), rotation: [0; 3].into(), behind: true, interpolating: false, cutscene: false, bob_time: 0.0 }
}

fn filtered_by_view(vm: &Vm<Arc<Loader>>, reads: &mut SceneReads, view: Option<p2_unreal::PlayerView>) -> [Vec<ObjectId>; 2] {
    let mut frame = VmFrame::default();
    reads.read_scene_links(vm, view, &mut frame);
    let p2_render::world::frame_facts::FilteredAntiportals { main, child } = frame.scene.filtered_antiportals;
    [main, child]
}

fn filtered(vm: &Vm<Arc<Loader>>, reads: &mut SceneReads, view: Option<p2_unreal::PlayerView>) -> Vec<ObjectId> {
    let [main, child] = filtered_by_view(vm, reads, view);
    assert_eq!(main, child, "without an owner rule both views agree");
    main
}

#[test]
fn antiportals_are_filtered_by_their_signed_distance_to_the_view_target() {
    use EDrawType::{AntiPortal, Sprite, StaticMesh};
    let mut vm = antiportal_fixture("antiportal-limits");
    let target = place(&mut vm, Sprite, 0.0, 0.0);
    let cases = [
        (1251.0, -8000.0, true), (-4495.0, -8000.0, true), (8000.0, -8000.0, false), (9000.0, -8000.0, false),
        (100.0, 8000.0, false), (8000.0, 8000.0, false), (-8001.0, 8000.0, true),
        (0.0, 0.0, false), (90000.0, 0.0, false),
    ];
    let placed: Vec<_> = cases.iter().map(|&(x, limit, cut)| (place(&mut vm, AntiPortal, x, limit), cut)).collect();
    place(&mut vm, StaticMesh, 100.0, -8000.0);
    let mut reads = SceneReads::new(&vm);
    let expected: Vec<_> = placed.iter().filter(|(_, cut)| *cut).map(|&(id, _)| id).collect();
    for camera_x in [0.0, 60000.0] {
        assert_eq!(filtered(&vm, &mut reads, Some(view_from(Some(target), camera_x))), expected, "camera at {camera_x}");
    }
    for &(id, cut) in &placed {
        assert_eq!(vm.beyond_cull_distance(id, Some(target)), cut);
    }
    for view in [None, Some(view_from(None, 0.0))] {
        assert!(filtered(&vm, &mut reads, view).is_empty(), "no view target cuts nothing");
    }
}

#[test]
fn filtered_antiportals_follow_live_changes_under_a_still_camera() {
    use classes::Actor;
    let mut vm = antiportal_fixture("antiportal-live");
    let target = place(&mut vm, EDrawType::Sprite, 0.0, 0.0);
    let near = place(&mut vm, EDrawType::AntiPortal, 1000.0, -8000.0);
    let plain = place(&mut vm, EDrawType::AntiPortal, 1000.0, 0.0);
    let mut reads = SceneReads::new(&vm);
    let view = Some(view_from(Some(target), 0.0));
    assert_eq!(filtered(&vm, &mut reads, view), [near]);
    assert!(vm.store.set(target, Actor::Location, Value::Vector([-9000.0, 0.0, 0.0].into())));
    assert!(filtered(&vm, &mut reads, view).is_empty());
    assert!(vm.store.set(near, Actor::CullDistance, Value::Float(5000.0)));
    assert_eq!(filtered(&vm, &mut reads, view), [near]);
    assert!(vm.store.set(near, Actor::CullDistance, Value::Float(0.0)));
    assert!(filtered(&vm, &mut reads, view).is_empty());
    assert!(vm.store.set(plain, Actor::bHidden, Value::Bool(true)));
    assert_eq!(filtered(&vm, &mut reads, view), [plain]);
    assert!(vm.store.set(plain, Actor::bHidden, Value::Bool(false)));
    assert!(filtered(&vm, &mut reads, view).is_empty());
    for other in [0, EDrawType::StaticMesh as u8] {
        assert!(vm.store.set(plain, Actor::DrawType, Value::Byte(other)));
        assert_eq!(filtered(&vm, &mut reads, view), [plain], "draw type {other}");
        assert!(vm.store.set(plain, Actor::DrawType, Value::Byte(EDrawType::AntiPortal as u8)));
        assert!(filtered(&vm, &mut reads, view).is_empty());
    }
    assert!(vm.destroy(plain).unwrap());
    for view in [view, None] {
        assert_eq!(filtered(&vm, &mut reads, view), [plain]);
    }
}

#[test]
fn owner_rules_filter_antiportals_in_the_main_view_only_and_distance_in_both() {
    use classes::Actor;
    let mut vm = antiportal_fixture("antiportal-owners");
    let viewer = place(&mut vm, EDrawType::Sprite, 0.0, 0.0);
    let [unseen_by_owner, owners_own, strangers_own, near] = [
        (Actor::bOwnerNoSee, Some(viewer), 0.0),
        (Actor::bOnlyOwnerSee, Some(viewer), 0.0),
        (Actor::bOnlyOwnerSee, None, 0.0),
        (Actor::bOwnerNoSee, Some(viewer), -8000.0),
    ]
    .map(|(flag, owner, limit)| {
        let id = place(&mut vm, EDrawType::AntiPortal, 1000.0, limit);
        assert!(vm.store.set(id, flag, Value::Bool(true)));
        assert!(vm.store.set(id, Actor::Owner, Value::Object(owner)));
        id
    });
    let mut reads = SceneReads::new(&vm);
    let behind = view_from(Some(viewer), 0.0);
    let own_eyes = p2_unreal::PlayerView { behind: false, ..behind };
    let child = vec![owners_own, strangers_own, near];
    assert_eq!(filtered_by_view(&vm, &mut reads, Some(own_eyes)), [vec![unseen_by_owner, strangers_own, near], child.clone()]);
    assert_eq!(filtered_by_view(&vm, &mut reads, Some(behind)), [vec![strangers_own, near], child]);
    assert_eq!(filtered(&vm, &mut reads, None), [owners_own, strangers_own]);
}
