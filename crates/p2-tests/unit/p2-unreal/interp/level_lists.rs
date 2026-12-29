use super::*;
use crate::classes::{Actor, Controller, FPSGameInfo, LevelInfo, PathNode};
use PropertyType as Ty;
use Value::{Array, Struct};

const PATH: &str = "PathNode";
const HOME: &str = "HomeNode";
const CUSTOM: &str = "CustomHome";
const CONTROLLER: &str = "FPSController";
const PACKAGE: &str = "Fixture";

#[test]
fn node_lists_close_in_actor_order_and_rebuild_from_live_nodes() {
    let (mut p, actor, game, _) = engine::trace_package();
    p.property(actor, "Tag", Ty::Name, 0);
    let path = p.class(PATH, Some(actor));
    p.property(path, "NextNode", Ty::Object, 0);
    let home = p.class(HOME, Some(path));
    p.class(CUSTOM, Some(home));
    let row = p.struct_type("NodeList");
    p.property(row, "Node", Ty::Object, 0);
    p.int_property(row, "Length", 0);
    p.array_property(game, "HomeNodeLists", Ty::Struct(row), 0);
    p.property(game, "PathNodeList", Ty::Struct(row), 0);
    let (mut vm, _, game) = fixture(p, "level-nodes");
    let [first, a, b, last, c] = [PATH, HOME, HOME, PATH, CUSTOM].map(|name| {
        let class = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(class, None)
    });
    let [east, west] = ["East", "West"].map(|tag| vm.intern(tag));
    for (node, tag) in [(first, east), (a, west), (b, east), (last, west), (c, west)] {
        assert!(vm.store.set(node, Actor::Tag, Name(tag)));
    }
    let rebuild = |vm: &mut Vm<Arc<Loader>>| {
        for name in ["BuildHomeNodeLists", "BuildPathNodeLists"] {
            vm.call_native(name, Some(game), &mut []).unwrap();
        }
    };
    let entry = |head, len| Struct(vec![Object(head), Int(len)]);
    rebuild(&mut vm);
    assert_eq!(vm.store.get(game, FPSGameInfo::HomeNodeLists), Some(Array(vec![entry(Some(a), 2), entry(Some(b), 1)])));
    assert_eq!(vm.store.get(game, FPSGameInfo::PathNodeList), Some(entry(Some(first), 2)));
    for (node, next) in [(first, last), (last, first), (a, c), (c, a), (b, b)] {
        assert_eq!(vm.store.get(node, PathNode::NextNode), Some(Object(Some(next))));
    }
    assert!(vm.store.set(c, Actor::Tag, Name(east)));
    assert!(vm.store.set(first, Actor::bDeleteMe, Bool(true)));
    rebuild(&mut vm);
    assert_eq!(vm.store.get(game, FPSGameInfo::HomeNodeLists), Some(Array(vec![entry(Some(a), 1), entry(Some(b), 2)])));
    assert_eq!(vm.store.get(game, FPSGameInfo::PathNodeList), Some(entry(Some(last), 1)));
    for (node, next) in [(last, last), (a, a), (b, c), (c, b)] {
        assert_eq!(vm.store.get(node, PathNode::NextNode), Some(Object(Some(next))));
    }
    for node in [last, a, b, c] {
        assert!(vm.store.set(node, Actor::bDeleteMe, Bool(true)));
    }
    rebuild(&mut vm);
    assert_eq!(vm.store.get(game, FPSGameInfo::HomeNodeLists), Some(Array(vec![])));
    assert_eq!(vm.store.get(game, FPSGameInfo::PathNodeList), Some(entry(None, 0)));
}

#[test]
fn stasis_checks_possessed_players_on_the_controller_chain_at_inclusive_distance() {
    let (mut p, actor, level, _) = engine::trace_package();
    p.property(level, "ControllerList", Ty::Object, 0);
    let ctrl = p.class(CONTROLLER, Some(actor));
    p.property(ctrl, "Pawn", Ty::Object, 0);
    p.property(ctrl, "bIsPlayer", Ty::Bool, 0);
    p.property(ctrl, "nextController", Ty::Object, 0);
    let (mut vm, _, level) = fixture(p, "level-stasis");
    vm.level = Some(level);
    let ctrl = vm.find_class(PACKAGE, CONTROLLER).unwrap();
    let actor = vm.find_class(PACKAGE, "Actor").unwrap();
    let [npc, player] = [(); 2].map(|()| vm.new_object(ctrl, None));
    let [mine, theirs] = [(); 2].map(|()| vm.new_object(actor, None));
    let safe = |vm: &mut Vm<Arc<Loader>>, distance| {
        vm.call_native("SafeToGoIntoStasis", Some(npc), &mut [Float(distance)]).unwrap().unwrap()
    };
    assert!(vm.store.set(mine, Actor::Location, vector(1.0, 2.0, 3.0)));
    assert!(vm.store.set(theirs, Actor::Location, vector(4.0, 6.0, 15.0)));
    assert!(vm.store.set(level, LevelInfo::ControllerList, Object(Some(npc))));
    assert!(vm.store.set(npc, Controller::nextController, Object(Some(player))));
    assert!(vm.store.set(player, Controller::Pawn, Object(Some(theirs))));
    assert!(vm.store.set(player, Controller::bIsPlayer, Bool(true)));
    assert_eq!(safe(&mut vm, 100.0), Bool(true));
    assert!(vm.store.set(npc, Controller::Pawn, Object(Some(mine))));
    assert_eq!(safe(&mut vm, 12.99), Bool(true));
    assert_eq!(safe(&mut vm, 13.0), Bool(false));
    assert!(vm.store.set(player, Controller::bIsPlayer, Bool(false)));
    assert_eq!(safe(&mut vm, 13.0), Bool(true));
    assert!(vm.store.set(player, Controller::Pawn, Object(None)));
    assert!(vm.store.set(player, Controller::bIsPlayer, Bool(true)));
    assert_eq!(safe(&mut vm, 13.0), Bool(true));
    assert!(vm.store.set(player, Controller::Pawn, Object(Some(theirs))));
    assert!(vm.store.set(npc, Controller::nextController, Object(None)));
    assert_eq!(safe(&mut vm, 13.0), Bool(true));
    assert!(vm.store.set(npc, Controller::bIsPlayer, Bool(true)));
    assert_eq!(safe(&mut vm, 0.0), Bool(false));
}
