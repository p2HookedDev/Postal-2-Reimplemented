use super::*;
use crate::FunctionProfiling::{Off, On};
use crate::classes::Actor;
use PropertyType as Ty;
use Value::Array;

const SEEN: &str = "Seen";
const OUT: u32 = CPF_PARM | CPF_OUT_PARM;
const ALL: u16 = 304;

fn walk_fixture() -> (PackageBuilder, i32, i32, i32) {
    let mut p = PackageBuilder::new("Fixture");
    let actor = p.class("Actor", None);
    let class = p.class("Thing", Some(actor));
    let seen = p.array_property(class, SEEN, Ty::Object, 0);
    (p, actor, class, seen)
}

fn declare_walk(p: &mut PackageBuilder, actor: i32, name: &str, index: u16) {
    let native = p.native_function(actor, name, index);
    p.property(native, "BaseClass", Ty::Object, CPF_PARM);
    p.property(native, "Item", Ty::Object, OUT);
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
        let target = p.property(walk, "Target", Ty::Object, CPF_PARM);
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
    let step = p.native_function(actor, "AddAdd_Int", 165);
    p.int_property(step, "A", OUT);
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
