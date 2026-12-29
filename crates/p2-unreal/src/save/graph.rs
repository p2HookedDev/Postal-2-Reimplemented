use super::*;
use super::callbacks::save_fixture;
use p2_test_package::{PackageBuilder, PropertyType as Ty};
use Value::Object;

const PACKAGE: &str = "Fixture";
const ACTOR: &str = "Actor";
const LEVEL: &str = "LevelInfo";
const CACHE: &str = "ScratchCache";
const ANCHOR: &str = "Anchor";
const STACK: &str = "Entries";
const PEER: &str = "Peer";

fn cached_level(tag: &str, count: usize) -> Vm<std::sync::Arc<p2_package::Loader>> {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let level = p.class(LEVEL, Some(actor));
    p.object(level, "SavedLevel");
    p.property(level, ANCHOR, Ty::Object, 0);
    p.array_property(level, STACK, Ty::Object, CPF_TRANSIENT);
    let cache = p.class(CACHE, None);
    p.property(cache, PEER, Ty::Object, 0);
    let mut vm = save_fixture(p, tag);
    let class = vm.find_class(PACKAGE, CACHE).unwrap();
    let level = vm.level().unwrap();
    let shared = vm.new_object(class, None);
    let nested = vm.new_object(class, None);
    vm.store.set(shared, PEER, Object(Some(nested)));
    vm.store.set(nested, PEER, Object(Some(shared)));
    let mut stack = vec![Object(Some(shared))];
    for _ in 0..count {
        let item = vm.new_object(class, None);
        vm.store.set(item, PEER, Object(Some(shared)));
        stack.push(Object(Some(item)));
    }
    assert!(vm.store.set(level, ANCHOR, Object(Some(shared))));
    assert!(vm.store.set(level, STACK, Value::Array(stack)));
    vm
}

#[test]
fn transient_arrays_do_not_keep_an_orphan_graph_in_the_save() {
    let mut vm = cached_level("save-scratch", 4);
    let level = vm.level().unwrap();
    let before = vm.store.get(level, STACK);
    let save = vm.snapshot();
    assert_eq!(vm.store.get(level, STACK), before);
    assert_eq!(save.objects.len(), 3);
    let map = vm.loader.loaded_id(PACKAGE).unwrap();
    let mut restored = Vm::new(vm.loader.clone());
    let class = restored.find_class(PACKAGE, CACHE).unwrap();
    restored.new_object(class, Some("Unrelated"));
    restored.restore(map, &SaveGame::decode(&save.encode().unwrap()).unwrap()).unwrap();
    let level = restored.level().unwrap();
    assert_eq!(restored.store.get(level, STACK), Some(Value::Array(Vec::new())));
    let Some(Object(Some(shared))) = restored.store.get(level, ANCHOR) else { panic!() };
    let Some(Object(Some(nested))) = restored.store.get(shared, PEER) else { panic!() };
    assert_ne!(shared, nested);
    assert_eq!(restored.store.get(nested, PEER), Some(Object(Some(shared))));
}

#[test]
#[ignore = "opt-in CPU timing"]
#[expect(clippy::print_stdout, reason = "Report the opt-in benchmark")]
fn measure_snapshot_graph() {
    for count in [0, 256] {
        let mut vm = cached_level("snapshot-cost", count);
        let save = vm.snapshot();
        let size = save.encode().unwrap().len();
        let mut samples = [0; 51];
        let mut allocations = 0;
        for sample in &mut samples {
            allocations += allocation_counter::measure(|| {
                let start = std::time::Instant::now();
                for _ in 0..100 {
                    std::hint::black_box(vm.snapshot());
                }
                *sample = start.elapsed().as_nanos() / 100;
            }).count_total;
        }
        samples.sort_unstable();
        println!("Scratch {count} median {} ns, p95 {} ns, {allocations} allocations / 5100, {} objects, {size} bytes", samples[25], samples[48], save.objects.len());
    }
}

#[test]
fn map_objects_keep_persistent_arrays_and_drop_transient_fixed_references() {
    const PERSIST: &str = "Persist";
    const TEMP: &str = "Temp";
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    let level = p.class(LEVEL, Some(actor));
    p.object(level, "MapLevel");
    let cache = p.class(CACHE, None);
    p.object(cache, "MapCache");
    let temp = p.property(cache, TEMP, Ty::Object, CPF_TRANSIENT);
    p.array_dim(temp, 2);
    p.array_property(cache, PERSIST, Ty::Object, 0);
    let mut vm = save_fixture(p, "save-map-cache");
    vm.level_url.map.make_ascii_uppercase();
    let class = vm.find_class(PACKAGE, CACHE).unwrap();
    let map_cache = vm.object_ids().find(|&id| vm.store.object(id).class == Some(class)).unwrap();
    let [retained, dropped] = [(); 2].map(|()| vm.new_object(class, None));
    let refs = Value::Array(vec![Object(Some(retained)), Object(Some(dropped))]);
    assert!(vm.store.set(map_cache, TEMP, refs.clone()));
    assert!(vm.store.set(map_cache, PERSIST, Value::Array(vec![Object(Some(retained))])));
    let save = vm.snapshot();
    assert_eq!(save.objects.len(), 3);
    assert_eq!(vm.store.get(map_cache, TEMP), Some(refs));
    let mut restored = Vm::new(vm.loader.clone());
    restored.restore(vm.loader.loaded_id(PACKAGE).unwrap(), &save).unwrap();
    let map_cache = restored.store.object_ids["fixture.mapcache"];
    assert_eq!(restored.store.get(map_cache, TEMP), Some(Value::Array(vec![Object(None); 2])));
    let Some(Value::Array(items)) = restored.store.get(map_cache, PERSIST) else { panic!() };
    let [Object(Some(item))] = items.as_slice() else { panic!() };
    assert_eq!(restored.store.object(*item).path, vm.store.object(retained).path);
}
