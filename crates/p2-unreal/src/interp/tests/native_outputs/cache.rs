use std::fs;

use super::*;
use crate::{ConfigFiles, config::SYSTEM, test_dir::TestDir};
use p2_package::Ini;

const MOVE: &str = "MoveListed";
const RENAME: &str = "MoveRenamed";
const GUID: &str = "Guid";
const FILENAME: &str = "NewFilename";
const LIST: &str = "[Cache]\nEmpty=\nABC=old\\Town.v2.FUK\nDEF=Asset.utx\nGone=\nGHI=Missing.fuk\n";
const CONFIG: &str = "[Core.System]\nCachePath=../Cache\nCacheExt=.bin\nPaths=../Textures/*.utx\nPaths=..\\Maps\\*.fuk\nPaths=../Later/*.fuk\n";
const CACHE: &str = "Cache";
const COPIES: &str = "Copies";
const INDEX: &str = "cache.ini";
const MAP: &str = "Maps/Town.v2.FUK";
const ABC: &str = "ABC";
const DEF: &str = "DEF";
const GHI: &str = "GHI";
const MISSING: &str = "Missing.fuk";
const ASSET: &str = "Asset.utx";
const SOURCE: &str = "ABC.bin";
const TEXTURE: &str = "DEF.bin";
const RESULT: &str = "ReturnValue";
const MAPS: &str = "Maps";
const LATER: &str = "Later";
const ASSET_PATH: &str = "Textures/Asset.utx";

fn cache_fixture(root: &TestDir) -> (Vm<Arc<Loader>>, ObjectId) {
    let mut p = PackageBuilder::new(PACKAGE);
    let actor = p.class(ACTOR, None);
    probes(&mut p, actor, GET_CACHE_ENTRY, 0, &[Input(Ty::Int), Output(FIRST, Ty::Str), Output(SECOND, Ty::Str)], Some(Ty::Bool));
    let native = p.native_function(actor, "MoveCacheEntry", 0);
    p.property(native, GUID, Ty::Str, CPF_PARM);
    p.property(native, FILENAME, Ty::Str, CPF_PARM | CPF_OPTIONAL_PARM);
    p.property(native, RESULT, Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
    for entry in [MOVE, RENAME] {
        let caller = p.function(actor, entry, 0);
        let mut code = Script::new().token(Token::Return).token(Token::FinalFunction).object(native)
            .token(Token::LocalVariable).object(p.property(caller, GUID, Ty::Str, CPF_PARM));
        if entry == RENAME {
            code = code.token(Token::LocalVariable).object(p.property(caller, FILENAME, Ty::Str, CPF_PARM));
        }
        p.property(caller, RESULT, Ty::Bool, CPF_PARM | CPF_RETURN_PARM);
        p.script(caller, code.token(Token::EndFunctionParms));
    }

    let system = root.join(SYSTEM);
    let cache = root.join(CACHE);
    fs::create_dir(&system).unwrap();
    fs::create_dir(&cache).unwrap();
    fs::write(system.join(format!("{PACKAGE}.u")), p.bytes()).unwrap();
    fs::write(cache.join(INDEX), LIST).unwrap();
    fs::write(cache.join(SOURCE), b"map").unwrap();
    fs::write(cache.join(TEXTURE), b"original").unwrap();
    let mut loader = Loader::new(&system, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(Arc::new(loader));
    vm.set_config_files(ConfigFiles { copies_dir: Some(root.join(COPIES)), ..ConfigFiles::default() });
    vm.add_config(SYSTEM, Ini::parse(CONFIG));
    let class = vm.find_class(PACKAGE, CLASS).unwrap();
    let this = vm.new_object(class, None);
    (vm, this)
}

fn check_cache_slot(vm: &mut Vm<Arc<Loader>>, this: ObjectId, index: i32, expected: Option<(&str, &str)>) {
    assert_eq!(invoke(vm, this, SEPARATE, [Int(index)]), Some(Bool(expected.is_some())));
    let (guid, name) = expected.unwrap_or_default();
    assert_eq!(pair(vm, this), [text(guid), text(name)]);
}

#[test]
fn cache_moves_consume_one_entry_and_preserve_the_install() {
    let root = TestDir::new("cache-list");
    let (mut vm, this) = cache_fixture(&root);
    let copies = root.join(COPIES);
    check_cache_slot(&mut vm, this, 0, Some((ABC, "old\\Town.v2.FUK")));
    check_cache_slot(&mut vm, this, 1, Some((DEF, ASSET)));
    check_cache_slot(&mut vm, this, -1, None);
    check_cache_slot(&mut vm, this, 2, Some((GHI, MISSING)));
    check_cache_slot(&mut vm, this, 3, None);
    assert_eq!(invoke(&mut vm, this, MOVE, [text(ABC)]), Some(Bool(true)));
    assert_eq!(fs::read(copies.join(MAP)).unwrap(), b"map");
    assert!(!copies.join(LATER).exists());
    check_cache_slot(&mut vm, this, 0, Some((DEF, ASSET)));
    assert_eq!(invoke(&mut vm, this, RENAME, [text(ABC), text("Again.fuk")]), Some(Bool(false)));
    assert!(!copies.join("Maps/Again.fuk").exists());

    fs::write(copies.join(CACHE).join(TEXTURE), b"saved").unwrap();
    assert_eq!(invoke(&mut vm, this, RENAME, [text(DEF), text(r"old/dir\drive:New.fuk")]), Some(Bool(true)));
    assert_eq!(fs::read(copies.join("Maps/New.fuk")).unwrap(), b"saved");
    check_cache_slot(&mut vm, this, 0, Some((GHI, MISSING)));
    check_cache_slot(&mut vm, this, 1, None);
    assert_eq!(fs::read_to_string(root.join(CACHE).join(INDEX)).unwrap(), LIST);
    assert_eq!(fs::read(root.join(CACHE).join(SOURCE)).unwrap(), b"map");
    assert!(!root.join(MAPS).exists());
}

#[test]
fn failed_cache_moves_leave_the_list_and_later_paths_alone() {
    let root = TestDir::new("cache-failure");
    let (mut vm, this) = cache_fixture(&root);
    let copies = root.join(COPIES);
    fs::create_dir_all(copies.join(MAP)).unwrap();
    for guid in [ABC, GHI, "Absent"] {
        assert_eq!(invoke(&mut vm, this, MOVE, [text(guid)]), Some(Bool(false)));
    }
    for name in ["NoExtension", "Unknown.xyz"] {
        assert_eq!(invoke(&mut vm, this, RENAME, [text(DEF), text(name)]), Some(Bool(false)));
    }
    assert!(!copies.join(CACHE).join(INDEX).exists());
    assert!(!copies.join(LATER).exists());
    check_cache_slot(&mut vm, this, 1, Some((DEF, ASSET)));
    assert_eq!(invoke(&mut vm, this, MOVE, [text(DEF)]), Some(Bool(true)));
    assert_eq!(fs::read(copies.join(ASSET_PATH)).unwrap(), b"original");
}

#[test]
fn an_unwritable_cache_list_cannot_replace_the_destination() {
    let root = TestDir::new("cache-unwritable");
    let (mut vm, this) = cache_fixture(&root);
    let copies = root.join(COPIES);
    fs::create_dir_all(copies.join(CACHE).join(INDEX)).unwrap();
    fs::create_dir_all(copies.join(MAPS)).unwrap();
    fs::write(copies.join(MAP), b"existing").unwrap();
    assert_eq!(invoke(&mut vm, this, MOVE, [text(ABC)]), Some(Bool(false)));
    assert_eq!(fs::read(copies.join(MAP)).unwrap(), b"existing");
    assert_eq!(invoke(&mut vm, this, MOVE, [text(DEF)]), Some(Bool(false)));
    assert!(!copies.join(ASSET_PATH).exists());
    fs::remove_dir(copies.join(CACHE).join(INDEX)).unwrap();
    check_cache_slot(&mut vm, this, 1, Some((DEF, ASSET)));
    assert_eq!(invoke(&mut vm, this, MOVE, [text(ABC)]), Some(Bool(true)));
    assert_eq!(fs::read(copies.join(MAP)).unwrap(), b"map");
}

#[test]
fn cache_sources_stay_in_the_cache_and_cannot_replace_the_list_or_themselves() {
    let root = TestDir::new("cache-boundaries");
    let (mut vm, this) = cache_fixture(&root);
    let cache = root.join(COPIES).join(CACHE);
    fs::create_dir_all(&cache).unwrap();
    let invalid = "../Outside";
    let list = format!("{LIST}{invalid}=Bad.fuk\n");
    fs::write(cache.join(INDEX), &list).unwrap();
    fs::write(cache.join(SOURCE), b"local").unwrap();
    fs::write(root.join(COPIES).join("Outside.bin"), b"outside").unwrap();
    vm.add_config(SYSTEM, Ini::parse(&format!("{CONFIG}Paths=../Cache/*.ini\nPaths=../Cache/*.bin\n")));
    assert_eq!(invoke(&mut vm, this, MOVE, [text(invalid)]), Some(Bool(false)));
    for name in [INDEX, SOURCE] {
        assert_eq!(invoke(&mut vm, this, RENAME, [text(ABC), text(name)]), Some(Bool(false)));
    }
    assert_eq!(fs::read_to_string(cache.join(INDEX)).unwrap(), list);
    assert_eq!(fs::read(cache.join(SOURCE)).unwrap(), b"local");
    assert!(!root.join(COPIES).join(MAPS).exists());
}
