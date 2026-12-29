use super::*;
use crate::FunctionProfiling::{Off, On};
use crate::classes::Actor;
use PropertyType as Ty;
use Value::Array;

const PACKAGE: &str = "Fixture";
const ACTOR: &str = "Actor";
const THING: &str = "Thing";
const ITEM: &str = "Item";
const TARGET: &str = "Target";
const CANDIDATE: &str = "Candidate";
const DERIVED: &str = "Derived";
const VISIT: &str = "Visit";
const SEEN: &str = "Seen";
const OUT: u32 = CPF_PARM | CPF_OUT_PARM;
const ALL: u16 = 304;

fn walk_fixture() -> (PackageBuilder, i32, i32, i32) {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let class = p.class(THING, Some(actor));
    let seen = p.array_property(class, SEEN, Ty::Object, 0);
    (p, actor, class, seen)
}

fn declare_walk(p: &mut PackageBuilder, actor: i32, name: &str, index: u16) {
    let native = p.native_function(actor, name, index);
    p.property(native, "BaseClass", Ty::Object, CPF_PARM);
    p.property(native, ITEM, Ty::Object, OUT);
    if index == ALL {
        p.property(native, "MatchTag", Ty::Name, CPF_PARM | CPF_OPTIONAL_PARM);
    }
}

fn walk_head(class: i32, index: u16) -> Script {
    Script::new().token(Token::Iterator).byte(0x61).byte((index - 256) as u8).token(Token::ObjectConst).object(class)
}

fn record_each(head: Script, seen: i32, read: impl Fn(Script) -> Script, finish: Token) -> Script {
    let body = |s: Script| read(s.token(Token::Let).token(Token::DynArrayElement)
        .token(Token::DynArrayLength).token(Token::InstanceVariable).object(seen)
        .token(Token::InstanceVariable).object(seen));
    let pop = head.offset() + 2 + body(Script::new()).offset() + u32::from(finish == Token::IteratorNext);
    let code = body(head.word(pop as u16));
    let code = if finish == Token::IteratorNext { code.token(finish) } else { code };
    assert_eq!(code.offset(), pop);
    code.token(Token::IteratorPop).token(Token::Return).token(Token::Nothing)
}

#[test]
fn zone_actors_rechecks_regions_and_includes_level_zone_actors() {
    const ZONE: u16 = 308;
    const FIRST: &str = "FirstInZone";
    let mut p = PackageBuilder::new(PACKAGE);
    let point = p.struct_type("PointRegion");
    p.property(point, "Zone", Ty::Object, 0);
    p.int_property(point, "iLeaf", 0);
    p.property(point, "ZoneNumber", Ty::Byte, 0);
    let actor = p.class(ACTOR, None);
    let region = p.property(actor, "Region", Ty::Struct(point), 0);
    p.property(actor, "Level", Ty::Object, 0);
    p.property(actor, "bDeleteMe", Ty::Bool, 0);
    let zone = p.class("ZoneInfo", Some(actor));
    declare_walk(&mut p, zone, "ZoneActors", ZONE);
    let class = p.class(THING, Some(zone));
    let base = p.class(CANDIDATE, Some(actor));
    p.class(DERIVED, Some(base));
    let seen = p.array_property(class, SEEN, Ty::Object, 0);
    let item = p.property(class, ITEM, Ty::Object, 0);
    let walk = p.function(class, VISIT, 0);
    let target = p.property(walk, TARGET, Ty::Object, CPF_PARM);
    let head = walk_head(base, ZONE).token(Token::InstanceVariable).object(item).token(Token::EndFunctionParms);
    p.script(walk, record_each(head, seen, |s| s.token(Token::InstanceVariable).object(item)
        .token(Token::Let).token(Token::Context).token(Token::LocalVariable).object(target).word(5).byte(12)
        .token(Token::InstanceVariable).object(region).token(Token::InstanceVariable).object(region), Token::IteratorNext));
    let stop = p.function(class, FIRST, 0);
    let head = Script::new().token(Token::Iterator).byte(0x61).byte((ZONE - 256) as u8).token(Token::NoObject)
        .token(Token::InstanceVariable).object(item).token(Token::EndFunctionParms);
    p.script(stop, record_each(head, seen, |s| s.token(Token::InstanceVariable).object(item), Token::IteratorPop));
    let (mut vm, class, this) = fixture(p, "iterator-zones");
    let [level, other] = [(); 2].map(|()| vm.new_object(class, None));
    let base = vm.find_class(PACKAGE, CANDIDATE).unwrap();
    let derived = vm.find_class(PACKAGE, DERIVED).unwrap();
    let [first, moved, outside, deleted, global] = [base, derived, base, base, base].map(|id| vm.new_object(id, None));
    let at = |zone| Value::Struct(vec![Object(Some(zone)), Int(-1), Byte(1)]);
    for (id, zone) in [(this, this), (first, this), (outside, other), (deleted, this), (global, level)] {
        assert!(vm.store.set(id, Actor::Region, at(zone)));
    }
    for id in [first, moved, outside, deleted, global] {
        assert!(vm.store.set(id, Actor::Level, Object(Some(level))));
    }
    assert!(vm.store.set(deleted, Actor::bDeleteMe, Bool(true)));
    let f = vm.find_function(class, VISIT).unwrap().unwrap();
    let stop = vm.find_function(class, FIRST).unwrap().unwrap();
    for mode in [Off, On] {
        vm.profile_functions(mode);
        assert!(vm.store.set(this, SEEN, Array(vec![])));
        assert!(vm.store.set(moved, Actor::Region, at(other)));
        vm.call(&f, Some(this), class, [Object(Some(moved))]).unwrap();
        assert_eq!(vm.store.get(this, SEEN), Some(Array([first, moved, global].map(|id| Object(Some(id))).to_vec())));
        assert_eq!(vm.store.get(this, ITEM), Some(Object(None)));
        assert!(vm.store.set(this, SEEN, Array(vec![])));
        vm.call(&stop, Some(this), class, []).unwrap();
        assert_eq!(vm.store.get(this, SEEN), Some(Array(vec![Object(Some(this))])));
        assert_eq!(vm.store.get(this, ITEM), Some(Object(Some(this))));
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn iterator_clears_the_actor_before_testing_initial_and_remaining_candidates() {
    let (mut p, actor, class, seen) = walk_fixture();
    let owner = p.property(actor, "Owner", Ty::Object, 0);
    let base = p.property(actor, "Base", Ty::Object, 0);
    let touching = p.array_property(actor, "Touching", Ty::Object, 0);
    let walks = [
        ("Children", "ChildActors", 305, owner),
        ("Based", "BasedActors", 306, base),
        ("Contacts", "TouchingActors", 307, touching),
    ];
    for (entry, native, index, field) in walks {
        declare_walk(&mut p, actor, native, index);
        let walk = p.function(class, entry, 0);
        let target = p.property(walk, TARGET, Ty::Object, CPF_PARM);
        let slot = |s: Script| {
            let s = if field == touching {
                s.token(Token::DynArrayElement).token(Token::IntOne)
            } else {
                s.token(Token::Context).token(Token::LocalVariable).object(target).word(5).byte(4)
            };
            s.token(Token::InstanceVariable).object(field)
        };
        p.script(walk, record_each(slot(walk_head(class, index)).token(Token::EndFunctionParms), seen, slot, Token::IteratorNext));
    }
    let (mut vm, class, this) = fixture(p, "iterator-relations");
    let [a, b] = [(); 2].map(|()| vm.new_object(class, None));
    let [caller, first, second] = [this, a, b].map(|id| Object(Some(id)));
    for mode in [Off, On] {
        vm.profile_functions(mode);
        let expected = [vec![caller.clone(), second.clone()], vec![second.clone()], vec![first.clone()]];
        for ((entry, _, _, field), hits) in walks.into_iter().zip(expected) {
            let f = vm.find_function(class, entry).unwrap().unwrap();
            assert!(vm.store.set(this, SEEN, Array(Vec::new())));
            for other in [a, b] {
                assert!(vm.store.set(other, Actor::Owner, caller.clone()));
                assert!(vm.store.set(other, Actor::Base, caller.clone()));
            }
            assert!(vm.store.set(this, Actor::Touching, Array(vec![first.clone(), second.clone()])));
            vm.call(&f, Some(this), class, [first.clone()]).unwrap();
            assert_eq!(vm.store.get(this, SEEN), Some(Array(hits)), "{entry}");
            if field == touching {
                assert_eq!(vm.store.get(this, Actor::Touching), Some(Array(vec![first.clone(), Object(None)])));
            } else {
                let relation = if field == owner { Actor::Owner } else { Actor::Base };
                assert_eq!(vm.store.get(a, relation), Some(Object(None)));
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}

#[test]
fn a_later_tag_argument_cannot_redirect_an_indexed_iterator_output() {
    let (mut p, actor, class, seen) = walk_fixture();
    declare_walk(&mut p, actor, "AllActors", ALL);
    p.post_increment(actor);
    let (receiver, original, slots) = ("Receiver", "Original", "Slots");
    let (cursor, at_tag, wanted) = ("Cursor", "AtTag", "Wanted");
    let dest = p.property(class, receiver, Ty::Object, 0);
    let saved = p.property(class, original, Ty::Object, 0);
    let items = p.array_property(class, slots, Ty::Object, 0);
    let index = p.int_property(class, cursor, 0);
    let snapshot = p.int_property(class, at_tag, 0);
    let tag = p.property(class, wanted, Ty::Name, 0);
    let redirect = p.function(class, "Redirect", 0);
    p.property(redirect, "ReturnValue", Ty::Name, CPF_PARM | CPF_RETURN_PARM);
    p.script(redirect, Script::new().token(Token::Let).token(Token::InstanceVariable).object(snapshot)
        .token(Token::InstanceVariable).object(index).token(Token::Let).token(Token::InstanceVariable).object(dest)
        .token(Token::SelfObject).token(Token::Return).token(Token::InstanceVariable).object(tag));
    let head = || walk_head(class, ALL).token(Token::Context).token(Token::InstanceVariable).object(dest).word(13).byte(4)
        .token(Token::DynArrayElement).byte(165).token(Token::InstanceVariable).object(index).token(Token::EndFunctionParms)
        .token(Token::InstanceVariable).object(items).token(Token::FinalFunction).object(redirect)
        .token(Token::EndFunctionParms).token(Token::EndFunctionParms);
    let read = |s: Script| s.token(Token::Context).token(Token::InstanceVariable).object(saved).word(7).byte(4)
        .token(Token::DynArrayElement).token(Token::IntZero).token(Token::InstanceVariable).object(items);
    let walks = [("Exhaust", Token::IteratorNext), ("Break", Token::IteratorPop)];
    for (entry, finish) in walks {
        let f = p.function(class, entry, 0);
        p.script(f, record_each(head(), seen, read, finish));
    }
    let (mut vm, class, this) = fixture(p, "iterator-redirect");
    let other = vm.new_object(class, None);
    let [caller, guard] = [this, other].map(|id| Object(Some(id)));
    let untouched = Array(vec![guard.clone(); 2]);
    let missing = vm.intern("Absent");
    for mode in [Off, On] {
        vm.profile_functions(mode);
        for (entry, finish) in walks {
            let f = vm.find_function(class, entry).unwrap().unwrap();
            for filter in [NameId::NONE, missing] {
                for field in [receiver, original] {
                    assert!(vm.store.set(this, field, guard.clone()));
                }
                for object in [this, other] {
                    assert!(vm.store.set(object, slots, untouched.clone()));
                }
                assert!(vm.store.set(this, cursor, Int(0)));
                assert!(vm.store.set(this, at_tag, Int(-1)));
                assert!(vm.store.set(this, wanted, Name(filter)));
                assert!(vm.store.set(this, SEEN, Array(Vec::new())));
                vm.call(&f, Some(this), class, []).unwrap();
                let (hits, last) = if filter == missing {
                    (vec![], Object(None))
                } else if finish == Token::IteratorPop {
                    (vec![caller.clone()], caller.clone())
                } else {
                    (vec![caller.clone(), guard.clone()], Object(None))
                };
                assert_eq!(vm.store.get(this, SEEN), Some(Array(hits)), "{entry}");
                assert_eq!(vm.store.get(this, cursor), Some(Int(1)));
                assert_eq!(vm.store.get(this, at_tag), Some(Int(1)));
                assert_eq!(vm.store.get(this, receiver), Some(caller.clone()));
                assert_eq!(vm.store.get(this, slots), Some(untouched.clone()));
                assert_eq!(vm.store.get(other, slots), Some(Array(vec![last, guard.clone()])));
            }
        }
    }
    assert!(vm.diagnostics.missing_natives.is_empty());
}
