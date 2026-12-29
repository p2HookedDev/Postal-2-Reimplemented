use super::*;
use crate::FunctionProfiling::{Off, On};
use crate::classes::{Actor, Controller, InventorySpot, LevelInfo, NavigationPoint, Pawn, Pickup, ReachSpec};
use crate::enums::EProbe;
use PropertyType as Ty;

mod paths;

const LEVEL: &str = "LevelInfo";
const PAWN: &str = "Pawn";
const NAV: &str = "NavigationPoint";
const SPOT: &str = "InventorySpot";
const PICKUP: &str = "Pickup";
const SLEEPING: &str = "Sleeping";
const TOUCHABLE: &str = "Touchable";
const SPEC: &str = "ReachSpec";
const CONTROLLER: &str = "Controller";
const PACKAGE: &str = "Fixture";
const ENTRY: &str = "Search";
const WEIGHT: &str = "Weight";
const BEFORE: &str = "BeforeSearch";
const DURING: &str = "DuringSpecial";
const COST: &str = "NewCost";
const ITEM: &str = "RatedItem";
const OTHER: &str = "Walker";
const MARKER: &str = "MyMarker";
const BOT: &str = "Bot";
const RATED_PAWN: &str = "AfterRating";
const HANDLED_PAWN: &str = "AfterHandling";
const REDIRECT: &str = "Redirect";
const NEST: &str = "Nest";
const INNER: &str = "InnerWeight";
const SWAP: &str = "SwapPawns";
const PARTNER: &str = "Partner";
const DETACH: &str = "Detach";
const RETURN: u32 = CPF_PARM | CPF_RETURN_PARM;

fn inventory_package() -> PackageBuilder {
    let (mut p, actor, _, _) = engine::trace_package();
    p.property(actor, "Physics", Ty::Byte, 0);
    let controller = p.class(CONTROLLER, Some(actor));
    let level = p.class(LEVEL, None);
    p.property(level, "NavigationPointList", Ty::Object, 0);
    let nav = p.class(NAV, Some(actor));
    for name in ["nextNavigationPoint", "nextOrdered", "prevOrdered", "previousPath"] {
        p.property(nav, name, Ty::Object, 0);
    }
    let visited = p.int_property(nav, "visitedWeight", 0);
    for field in ["cost", "ExtraCost"] {
        p.int_property(nav, field, 0);
    }
    p.property(nav, "bEndPoint", Ty::Bool, 0);
    p.array_property(nav, "PathList", Ty::Object, 0);
    let spot = p.class(SPOT, Some(nav));
    p.property(spot, "markedItem", Ty::Object, 0);
    let spec = p.class(SPEC, None);
    p.property(spec, "End", Ty::Object, 0);
    p.int_property(spec, "Distance", 0);
    p.int_property(spec, "CollisionRadius", 0);
    let pickup = p.class(PICKUP, Some(actor));
    let marker = p.property(pickup, MARKER, Ty::Object, 0);
    p.property(pickup, "MaxDesireability", Ty::Float, 0);
    p.property(pickup, Actor::LatentFloat.declared().name, Ty::Float, 0);
    let sleep = p.native_function(pickup, "Sleep", 256);
    p.property(sleep, "Seconds", Ty::Float, CPF_PARM);
    let sleeping = p.state(pickup, SLEEPING);
    let touchable = p.state(pickup, TOUCHABLE);
    p.ignore(sleeping, EProbe::Touch as u32);
    p.probe(touchable, EProbe::Touch as u32);
    let begin = p.name("Begin");
    for state in [sleeping, touchable] {
        p.script(state, Script::new().sleep(5.125).token(Token::Stop).label_table(&[(begin, 0)]));
    }
    let pawn = p.class(PAWN, Some(actor));
    p.property(pawn, "Anchor", Ty::Object, 0);
    p.property(pawn, "NextPathRadius", Ty::Float, 0);
    let owner = p.property(pawn, CONTROLLER, Ty::Object, 0);
    let body = p.property(controller, PAWN, Ty::Object, 0);
    let rated = p.property(controller, RATED_PAWN, Ty::Object, 0);
    let partner = p.property(controller, PARTNER, Ty::Object, 0);
    let swap = p.property(controller, SWAP, Ty::Bool, 0);
    let detach = p.property(controller, DETACH, Ty::Bool, 0);
    let nest = p.property(controller, NEST, Ty::Bool, 0);
    let inner = p.property(controller, INNER, Ty::Float, 0);
    p.property(controller, "RouteGoal", Ty::Object, 0);
    p.property(controller, "RouteDist", Ty::Float, 0);
    p.property(controller, "bCanDoSpecial", Ty::Bool, 0);
    p.property(controller, "bPreparingMove", Ty::Bool, 0);
    p.property(controller, "PendingMover", Ty::Object, 0);
    p.array_property(controller, "RouteCache", Ty::Object, 0);
    let weight = p.property(controller, WEIGHT, Ty::Float, 0);
    let before = p.property(controller, BEFORE, Ty::Float, 0);
    let cost = p.int_property(controller, COST, 0);
    let item = p.property(controller, ITEM, Ty::Object, 0);
    let result = "ReturnValue";
    let random = p.native_function(controller, paths::RANDOM, 525);
    p.property(random, "bClearPaths", Ty::Bool, CPF_PARM | CPF_OPTIONAL_PARM);
    p.property(random, result, Ty::Object, RETURN);
    let choose = p.function(controller, paths::CHOOSE, 0);
    p.script(choose, Script::new().token(Token::Let).token(Token::InstanceVariable).object(item)
        .byte(0x62).byte(13).token(Token::EndFunctionParms).return_void());
    let search = p.native_function(controller, "FindBestInventoryPath", 540);
    p.property(search, "MinWeight", Ty::Float, CPF_PARM | CPF_OUT_PARM);
    p.property(search, "bPredictRespawns", Ty::Bool, CPF_PARM);
    p.property(search, result, Ty::Object, RETURN);
    let entry = p.function(controller, ENTRY, 0);
    p.script(entry, Script::new().token(Token::Return).byte(0x62).byte(28)
        .token(Token::InstanceVariable).object(weight).token(Token::False).token(Token::EndFunctionParms));

    let rate = p.function(controller, "Desireability", p2_script::flags::FUNC_EVENT);
    let input = p.property(rate, "P", Ty::Object, CPF_PARM);
    p.property(rate, result, Ty::Float, RETURN);
    let code = run_once(Script::new(), nest, |s| s.token(Token::FinalFunction).object(entry).token(Token::EndFunctionParms)
        .token(Token::Let).token(Token::InstanceVariable).object(inner).token(Token::InstanceVariable).object(weight));
    let assign = |s: Script, receiver, property| s.token(Token::Let).token(Token::Context).token(Token::InstanceVariable).object(receiver)
        .word(5).byte(4).token(Token::InstanceVariable).object(property);
    let code = run_once(code, swap, |s| {
        let s = assign(s, body, owner).token(Token::InstanceVariable).object(partner);
        let s = assign(s, partner, body).token(Token::InstanceVariable).object(body);
        assign(s, rated, owner).token(Token::SelfObject)
    });
    let code = run_once(code, detach, |s| assign(s, body, owner).token(Token::NoObject));
    p.script(rate, code.token(Token::Let).token(Token::InstanceVariable).object(item).token(Token::LocalVariable).object(input)
        .token(Token::Let).token(Token::InstanceVariable).object(body).token(Token::InstanceVariable).object(rated)
        .token(Token::Let).token(Token::InstanceVariable).object(before).token(Token::InstanceVariable).object(weight)
        .token(Token::Let).token(Token::InstanceVariable).object(weight).token(Token::FloatConst).int(7.0_f32.to_bits() as i32)
        .token(Token::Let).token(Token::Context).token(Token::Context).token(Token::LocalVariable).object(input)
        .word(5).byte(4).token(Token::InstanceVariable).object(marker)
        .word(5).byte(4).token(Token::InstanceVariable).object(visited).token(Token::InstanceVariable).object(cost)
        .token(Token::Return).token(Token::FloatConst).int(50.0_f32.to_bits() as i32));

    let event = "SpecialHandling";
    p.probe(spot, crate::states::probe_bit(event).unwrap());
    let bot = p.property(spot, BOT, Ty::Object, 0);
    let during = p.property(spot, DURING, Ty::Float, 0);
    let walker = p.property(spot, OTHER, Ty::Object, 0);
    let handled = p.property(spot, HANDLED_PAWN, Ty::Object, 0);
    let redirect = p.property(spot, REDIRECT, Ty::Object, 0);
    let special = p.function(spot, event, p2_script::flags::FUNC_EVENT);
    let other = p.property(special, "Other", Ty::Object, CPF_PARM);
    p.property(special, result, Ty::Object, RETURN);
    let field = |s: Script| s.token(Token::Context).token(Token::InstanceVariable).object(bot).word(5).byte(4).token(Token::InstanceVariable).object(weight);
    let code = Script::new().token(Token::Let).token(Token::InstanceVariable).object(walker).token(Token::LocalVariable).object(other);
    let code = field(code.token(Token::Let).token(Token::InstanceVariable).object(during));
    p.script(special, field(code.token(Token::Let)).token(Token::FloatConst).int(9.0_f32.to_bits() as i32)
        .token(Token::Let).token(Token::Context).token(Token::InstanceVariable).object(bot)
        .word(5).byte(4).token(Token::InstanceVariable).object(body).token(Token::InstanceVariable).object(handled)
        .token(Token::Return).token(Token::InstanceVariable).object(redirect));
    p
}

struct Search {
    vm: Vm<Arc<Loader>>,
    class: ClassId,
    bot: ObjectId,
    pawn: ObjectId,
    start: ObjectId,
    spot: ObjectId,
    item: ObjectId,
}

fn objects<const N: usize>(vm: &mut Vm<Arc<Loader>>, names: [&str; N]) -> [ObjectId; N] {
    names.map(|name| {
        let ty = vm.find_class(PACKAGE, name).unwrap();
        vm.new_object(ty, None)
    })
}

fn setup(tag: &str) -> Search {
    let (mut vm, _, _) = fixture(inventory_package(), tag);
    let class = vm.find_class(PACKAGE, CONTROLLER).unwrap();
    let this = vm.new_object(class, None);
    let [level, pawn, start, spot, item, spec] = objects(&mut vm, [LEVEL, PAWN, NAV, SPOT, PICKUP, SPEC]);
    vm.level = Some(level);
    assert!(vm.store.set(level, LevelInfo::NavigationPointList, Object(Some(start))));
    assert!(vm.store.set(start, NavigationPoint::nextNavigationPoint, Object(Some(spot))));
    assert!(vm.store.set(start, NavigationPoint::PathList, Value::Array(vec![Object(Some(spec))])));
    assert!(vm.store.set(spec, ReachSpec::End, Object(Some(spot))));
    assert!(vm.store.set(spec, ReachSpec::Distance, Int(100)));
    assert!(vm.store.set(spot, InventorySpot::markedItem, Object(Some(item))));
    assert!(vm.store.set(item, MARKER, Object(Some(spot))));
    assert!(vm.store.set(item, Pickup::MaxDesireability, Float(60.0)));
    assert!(vm.store.set(spot, BOT, Object(Some(this))));
    assert!(vm.store.set(this, Controller::Pawn, Object(Some(pawn))));
    assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(this))));
    assert!(vm.store.set(pawn, Pawn::Anchor, Object(Some(start))));
    assert!(vm.store.set(this, RATED_PAWN, Object(Some(pawn))));
    assert!(vm.store.set(spot, HANDLED_PAWN, Object(Some(pawn))));
    assert!(vm.store.set(spot, REDIRECT, Object(Some(spot))));
    Search { vm, class, bot: this, pawn, start, spot, item }
}

#[test]
fn inventory_search_rates_a_sleeping_pickup_only_below_five_seconds_unless_it_probes_touch() {
    let Search { mut vm, class, bot, spot, item, .. } = setup("inventory-respawn");
    let search = vm.find_function(class, ENTRY).unwrap().unwrap();
    assert!(vm.store.set(bot, COST, Int(100)));
    for name in [SLEEPING, TOUCHABLE] {
        let state = vm.intern(name);
        vm.goto_state(item, state, NameId::NONE).unwrap();
        for remaining in [5.125, 5.0, 4.875] {
            vm.tick(item, 0.125).unwrap();
            assert_eq!(vm.store.get(item, Actor::LatentFloat), Some(Float(remaining)));
            assert!(vm.store.set(bot, WEIGHT, Float(0.0)));
            assert!(vm.store.set(bot, ITEM, Object(None)));
            let ready = name == TOUCHABLE || remaining < 5.0;
            assert_eq!(vm.call(&search, Some(bot), class, []).unwrap(), Some(Object(ready.then_some(spot))));
            assert_eq!(vm.store.get(bot, ITEM), Some(Object(ready.then_some(item))));
            assert_eq!(vm.store.get(bot, WEIGHT), Some(Float(if ready { 0.5 } else { 0.0 })));
        }
    }
}

#[test]
fn inventory_search_reads_cost_after_desireability_and_publishes_weight_before_special_handling() {
    let Search { mut vm, class, bot: this, pawn, spot, item, .. } = setup("inventory-callbacks");
    let f = vm.find_function(class, ENTRY).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (cost, special) in [(100, true), (200, true), (200, false)] {
            assert!(vm.store.set(this, Controller::bCanDoSpecial, Bool(special)));
            assert!(vm.store.set(this, COST, Int(cost)));
            assert!(vm.store.set(this, WEIGHT, Float(0.125)));
            assert!(vm.store.set(spot, DURING, Float(-1.0)));
            assert!(vm.store.set(spot, OTHER, Object(None)));
            assert_eq!(vm.call(&f, Some(this), class, []).unwrap(), Some(Object(Some(spot))));
            assert_eq!(vm.store.get(this, ITEM), Some(Object(Some(item))));
            assert_eq!(vm.store.get(this, BEFORE), Some(Float(0.125)));
            assert_eq!(vm.store.get(spot, NavigationPoint::visitedWeight), Some(Int(cost)));
            assert_eq!(vm.store.get(spot, OTHER), Some(Object(special.then_some(pawn))));
            let score = 50.0 / cost as f32;
            assert_eq!(vm.store.get(spot, DURING), Some(Float(if special { score } else { -1.0 })));
            assert_eq!(vm.store.get(this, WEIGHT), Some(Float(if special { 9.0 } else { score })));
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn changing_the_controlled_pawn_changes_the_next_path_callback_and_reach_test() {
    let Search { mut vm, class, bot, pawn: original, start, spot, .. } = setup("inventory-pawn");
    let f = vm.find_function(class, ENTRY).unwrap().unwrap();
    let pawn = vm.find_class(PACKAGE, PAWN).unwrap();
    let nav = vm.find_class(PACKAGE, NAV).unwrap();
    let [rated, handled] = [(); 2].map(|()| vm.new_object(pawn, None));
    let redirect = vm.new_object(nav, None);
    for object in [handled, redirect] {
        assert!(vm.store.set(object, Actor::Location, vector(20000.0, 0.0, 0.0)));
    }
    assert!(vm.store.set(rated, Pawn::Anchor, Object(Some(start))));
    assert!(vm.store.set(handled, Pawn::Anchor, Object(Some(redirect))));
    assert!(vm.store.set(bot, Controller::bCanDoSpecial, Bool(true)));
    assert!(vm.store.set(bot, COST, Int(100)));
    assert!(vm.store.set(spot, HANDLED_PAWN, Object(Some(handled))));
    assert!(vm.store.set(spot, REDIRECT, Object(Some(redirect))));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for replacement in [original, rated] {
            assert!(vm.store.set(bot, Controller::Pawn, Object(Some(original))));
            assert!(vm.store.set(bot, RATED_PAWN, Object(Some(replacement))));
            assert!(vm.store.set(bot, WEIGHT, Float(0.125)));
            let result = vm.call(&f, Some(bot), class, []).unwrap();
            assert_eq!(vm.store.get(spot, OTHER), Some(Object(Some(replacement))));
            assert_eq!(vm.store.get(bot, Controller::Pawn), Some(Object(Some(handled))));
            assert_eq!(result, Some(Object(Some(redirect))));
            assert_eq!(vm.store.get(bot, WEIGHT), Some(Float(9.0)));
        }
    }
}

#[test]
fn exchanging_pawns_installs_the_route_on_the_new_controller_but_resumes_the_callers_path() {
    let Search { mut vm, class, bot, pawn, start, spot, .. } = setup("inventory-possession");
    let f = vm.find_function(class, ENTRY).unwrap().unwrap();
    let partner = vm.new_object(class, None);
    let [replacement, prior] = objects(&mut vm, [PAWN, SPOT]);
    assert!(vm.store.set(replacement, Pawn::Anchor, Object(Some(start))));
    assert!(vm.store.set(bot, PARTNER, Object(Some(partner))));
    assert!(vm.store.set(bot, RATED_PAWN, Object(Some(replacement))));
    assert!(vm.store.set(bot, Controller::bCanDoSpecial, Bool(true)));
    assert!(vm.store.set(bot, COST, Int(200)));
    assert!(vm.store.set(prior, BOT, Object(Some(bot))));
    assert!(vm.store.set(prior, HANDLED_PAWN, Object(Some(replacement))));
    assert!(vm.store.set(prior, REDIRECT, Object(Some(prior))));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (controller, walker) in [(bot, pawn), (partner, replacement)] {
            assert!(vm.store.set(controller, Controller::Pawn, Object(Some(walker))));
            assert!(vm.store.set(walker, Pawn::Controller, Object(Some(controller))));
            assert!(vm.store.set(controller, Controller::RouteCache, Value::Array(vec![Object(Some(prior))])));
            assert!(vm.store.set(controller, Controller::RouteGoal, Object(Some(prior))));
            assert!(vm.store.set(controller, Controller::RouteDist, Float(12.0)));
        }
        assert!(vm.store.set(bot, SWAP, Bool(true)));
        assert!(vm.store.set(bot, WEIGHT, Float(0.125)));
        assert!(vm.store.set(prior, OTHER, Object(None)));
        assert!(vm.store.set(prior, DURING, Float(-1.0)));
        assert_eq!(vm.call(&f, Some(bot), class, []).unwrap(), Some(Object(Some(prior))));
        for (controller, walker, goal, distance) in [(bot, replacement, prior, 12.0), (partner, pawn, spot, 200.0)] {
            assert_eq!(vm.store.get(controller, Controller::Pawn), Some(Object(Some(walker))));
            assert_eq!(vm.store.get(walker, Pawn::Controller), Some(Object(Some(controller))));
            assert_eq!(vm.store.get(walker, Pawn::Anchor), Some(Object(Some(start))));
            assert_eq!(vm.store.element_of(controller, Controller::RouteCache, 0), Some(Object(Some(goal))));
            assert_eq!(vm.store.get(controller, Controller::RouteGoal), Some(Object(Some(goal))));
            assert_eq!(vm.store.get(controller, Controller::RouteDist), Some(Float(distance)));
        }
        assert_eq!(vm.store.get(spot, OTHER), Some(Object(None)));
        assert_eq!(vm.store.get(prior, OTHER), Some(Object(Some(replacement))));
        assert_eq!(vm.store.get(prior, DURING), Some(Float(0.25)));
        assert_eq!(vm.store.get(bot, WEIGHT), Some(Float(9.0)));
    }
}

#[test]
fn a_two_hop_route_sets_the_radius_on_the_cache_owners_current_pawn() {
    let Search { mut vm, class, bot, pawn, start, spot, .. } = setup("inventory-radius");
    let f = vm.find_function(class, ENTRY).unwrap().unwrap();
    let [replacement, middle, link] = objects(&mut vm, [PAWN, NAV, SPEC]);
    let Some(Object(Some(first))) = vm.store.element_of(start, NavigationPoint::PathList, 0) else { panic!("no first link") };
    assert!(vm.store.set(start, NavigationPoint::nextNavigationPoint, Object(Some(middle))));
    assert!(vm.store.set(first, ReachSpec::End, Object(Some(middle))));
    assert!(vm.store.set(middle, NavigationPoint::nextNavigationPoint, Object(Some(spot))));
    assert!(vm.store.set(middle, NavigationPoint::PathList, Value::Array(vec![Object(Some(link))])));
    assert!(vm.store.set(link, ReachSpec::End, Object(Some(spot))));
    assert!(vm.store.set(link, ReachSpec::Distance, Int(100)));
    assert!(vm.store.set(link, ReachSpec::CollisionRadius, Int(42)));
    assert!(vm.store.set(bot, RATED_PAWN, Object(Some(replacement))));
    assert!(vm.store.set(bot, COST, Int(200)));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(bot, Controller::Pawn, Object(Some(pawn))));
        assert!(vm.store.set(bot, WEIGHT, Float(0.125)));
        assert!(vm.store.set(pawn, Pawn::NextPathRadius, Float(10.0)));
        assert!(vm.store.set(replacement, Pawn::NextPathRadius, Float(11.0)));
        assert_eq!(vm.call(&f, Some(bot), class, []).unwrap(), Some(Object(Some(middle))));
        assert_eq!(vm.store.element_of(bot, Controller::RouteCache, 1), Some(Object(Some(spot))));
        assert_eq!(vm.store.get(pawn, Pawn::NextPathRadius), Some(Float(0.0)));
        assert_eq!(vm.store.get(replacement, Pawn::NextPathRadius), Some(Float(42.0)));
    }
}

#[test]
fn an_already_detached_pawn_resets_its_radius_and_skips_the_search() {
    let Search { mut vm, class, bot, pawn, spot, .. } = setup("inventory-no-controller");
    let f = vm.find_function(class, ENTRY).unwrap().unwrap();
    assert!(vm.store.set(pawn, Pawn::Controller, Object(None)));
    assert!(vm.store.set(spot, NavigationPoint::visitedWeight, Int(71)));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(bot, WEIGHT, Float(0.125)));
        assert!(vm.store.set(pawn, Pawn::NextPathRadius, Float(11.0)));
        assert_eq!(vm.call(&f, Some(bot), class, []).unwrap(), Some(Object(None)));
        assert_eq!(vm.store.get(bot, WEIGHT), Some(Float(0.0)));
        assert_eq!(vm.store.get(pawn, Pawn::NextPathRadius), Some(Float(0.0)));
        assert_eq!(vm.store.get(spot, NavigationPoint::visitedWeight), Some(Int(71)));
        assert_eq!(vm.store.get(bot, Controller::RouteGoal), Some(Object(None)));
    }
}

#[test]
fn detaching_during_rating_preserves_the_previous_cache_and_returns_the_score() {
    let Search { mut vm, class, bot, pawn, start, spot, .. } = setup("inventory-detach");
    let f = vm.find_function(class, ENTRY).unwrap().unwrap();
    assert!(vm.store.set(bot, RATED_PAWN, Object(None)));
    assert!(vm.store.set(bot, COST, Int(200)));
    assert!(vm.store.set(bot, Controller::RouteCache, Value::Array(vec![Object(Some(start))])));
    assert!(vm.store.set(bot, Controller::RouteGoal, Object(Some(start))));
    assert!(vm.store.set(bot, Controller::bCanDoSpecial, Bool(true)));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(bot, Controller::Pawn, Object(Some(pawn))));
        assert!(vm.store.set(pawn, Pawn::Controller, Object(Some(bot))));
        assert!(vm.store.set(bot, DETACH, Bool(true)));
        assert!(vm.store.set(bot, WEIGHT, Float(0.125)));
        assert_eq!(vm.call(&f, Some(bot), class, []).unwrap(), Some(Object(Some(start))));
        assert_eq!(vm.store.get(bot, Controller::Pawn), Some(Object(None)));
        assert_eq!(vm.store.get(pawn, Pawn::Controller), Some(Object(None)));
        assert_eq!(vm.store.get(pawn, Pawn::Anchor), Some(Object(Some(start))));
        assert_eq!(vm.store.get(bot, Controller::RouteGoal), Some(Object(Some(start))));
        assert_eq!(vm.store.element_of(bot, Controller::RouteCache, 0), Some(Object(Some(start))));
        assert_eq!(vm.store.get(spot, OTHER), Some(Object(None)));
        assert_eq!(vm.store.get(bot, WEIGHT), Some(Float(0.25)));
    }
}

#[test]
fn nested_inventory_search_finishes_its_output_before_the_outer_rating_resumes() {
    let Search { mut vm, class, bot, spot, .. } = setup("inventory-nested");
    let f = vm.find_function(class, ENTRY).unwrap().unwrap();
    assert!(vm.store.set(bot, Controller::bCanDoSpecial, Bool(true)));
    assert!(vm.store.set(bot, COST, Int(200)));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(bot, WEIGHT, Float(0.125)));
        assert!(vm.store.set(bot, NEST, Bool(true)));
        assert!(vm.store.set(bot, INNER, Float(-1.0)));
        assert_eq!(vm.call(&f, Some(bot), class, []).unwrap(), Some(Object(Some(spot))));
        assert_eq!(vm.store.get(bot, INNER), Some(Float(9.0)));
        assert_eq!(vm.store.get(bot, BEFORE), Some(Float(9.0)));
        assert_eq!(vm.store.get(spot, DURING), Some(Float(0.25)));
        assert_eq!(vm.store.get(bot, WEIGHT), Some(Float(9.0)));
    }
}
