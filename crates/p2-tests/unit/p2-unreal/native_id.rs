use super::*;

#[test]
fn names_resolve_to_their_native() {
    for &native in Native::ALL {
        let name = format!("{native:?}");
        assert_eq!(Native::from_name(&name.to_ascii_lowercase()), Some(native));
        assert_eq!(Native::from_name(&name.to_ascii_uppercase()), Some(native));
    }
    assert_eq!(Native::from_name("Add_IntInt"), Some(Native::Add_IntInt));
    assert_eq!(Native::from_name("actorReachable"), Some(Native::actorReachable));
    assert_eq!(Native::from_name("AddEqual_IntInt"), Some(Native::AddEqual_IntInt));
    assert_eq!(Native::from_name("NoSuchNative"), None);
    assert_eq!(Native::of("ScriptedTexture", "NewDrawingOp"), None);
    assert_eq!(Native::of("ScriptedTexture", "drawtext"), Some(Native::DrawColoredText));
    assert_eq!(Native::of("Canvas", "drawtext"), Some(Native::DrawText));
}

#[test]
fn iterator_names_resolve_to_their_native() {
    let iterators: Vec<_> = Native::ALL.iter().copied().filter(|native| matches!(native.group(), NativeGroup::Iterator(_))).collect();
    assert!(!iterators.is_empty());
    for native in iterators {
        let name = format!("{native:?}");
        assert_eq!(Native::from_name(&name), Some(native), "{name}");
    }
}
