use super::*;

#[test]
fn a_system_relative_path_mirrors_under_the_copies_folder_and_never_leaves_it() {
    let (system, copies) = (Path::new("Game/System"), Path::new("Copies"));
    assert_eq!(mirrored_path(system, copies, "..\\Maps\\*.fuk"), Some(copies.join("Maps").join("*.fuk")));
    assert_eq!(mirrored_path(system, copies, "./User.ini"), Some(copies.join("System").join("User.ini")));
    assert_eq!(mirrored_path(system, copies, "../../Other/x.u"), None);
    assert_eq!(mirrored_path(system, copies, "C:\\Cache"), None);
}

#[test]
fn search_paths_from_core_system_only() {
    let ini = "[Engine.Engine]\nPaths=nope\n[Core.System]\nCachePath=..\\Cache\nPaths=..\\System\\*.u\n\
                   paths=..\\Maps\\*.fuk\nPaths =..\\Spaced\\*.u\n[Other]\nPaths=..\\x\\*.y\n";
    assert_eq!(search_paths(ini), ["..\\System\\*.u", "..\\Maps\\*.fuk"]);
}

#[test]
fn the_system_ini_is_named_after_the_game_exe() {
    let root = std::env::temp_dir().join(format!("p2-system-ini-{}", std::process::id()));
    let folder = |name: &str, files: &[(&str, &str)]| {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        dir
    };
    let paths = "[Core.System]\nPaths=..\\System\\*.u\n";
    let base = folder("base", &[("Postal2.exe", ""), ("Postal2.ini", paths), ("Launcher.exe", ""), ("Launcher.ini", "[Launcher]\nx=1\n"), (DEFAULT_INI, paths)]);
    assert_eq!(system_ini_path(&base, None), base.join("Postal2.ini"));
    let edition = folder("edition", &[("ParadiseLost.exe", ""), ("ParadiseLost.ini", paths), (DEFAULT_INI, paths)]);
    assert_eq!(system_ini_path(&edition, None), edition.join("ParadiseLost.ini"));
    let both = folder("both", &[("ParadiseLost.exe", ""), ("ParadiseLost.ini", paths), ("Postal2.exe", ""), ("Postal2.ini", paths)]);
    assert_eq!(system_ini_path(&both, None), both.join("Postal2.ini"));
    let fresh = folder("fresh", &[("Postal2.exe", ""), ("Launcher.exe", ""), ("Launcher.ini", "[Launcher]\nx=1\n"), ("Loose.ini", paths)]);
    assert_eq!(system_ini_path(&fresh, None), fresh.join("Postal2.ini"));
    assert_eq!(system_ini_path(&fresh, Some("Loose.ini")), fresh.join("Loose.ini"));
    assert_eq!(system_ini_source(&fresh, &fresh.join("Loose.ini")), fresh.join("Loose.ini"));
    assert_eq!(system_ini_path(&base, Some("Missing.ini")), base.join("Missing.ini"));
    assert_eq!(system_ini_source(&base, &base.join("Missing.ini")), base.join(DEFAULT_INI));
    let no_exe = folder("no-exe", &[(DEFAULT_INI, paths)]);
    assert_eq!(system_ini_path(&no_exe, None), no_exe.join("Postal2.ini"));
    let loader = Loader::open(&edition).unwrap();
    assert_eq!((loader.system_dir(), loader.system_ini()), (edition.as_path(), edition.join("ParadiseLost.ini").as_path()));
    assert_eq!(loader.search_folders().collect::<Vec<_>>(), [edition.join("../System/")]);
    let lone = folder("lone", &[("ParadiseLost.exe", ""), (DEFAULT_INI, "[Core.System]\nPaths=..\\Maps\\*.fuk\n")]);
    let loader = Loader::open(&lone).unwrap();
    assert_eq!(loader.system_ini(), lone.join("ParadiseLost.ini"), "a missing exe-named ini keeps its name");
    assert_eq!(loader.search_folders().collect::<Vec<_>>(), [lone.join("../Maps/")], "and is read from Default.ini");
}

#[test]
fn the_game_copies_win_over_the_install_and_a_package_added_later_is_found() {
    let run = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("p2-loader-copies-{}-{run}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let (system, copies) = (root.join("Game").join("System"), root.join("Copies"));
    let files = [
        (system.join("Postal2.exe"), ""),
        (system.join("Postal2.ini"), "[Core.System]\nPaths=..\\Maps\\*.fuk\n"),
        (root.join("Game/Maps/Town.fuk"), "install"),
        (root.join("Game/Maps/Farm.fuk"), "install"),
        (copies.join("Maps/Town.fuk"), "copy"),
        (copies.join("System/Postal2.ini"), "[Core.System]\nPaths=..\\Maps\\*.fuk\n[PackageRemap]\nOld=Town\n"),
    ];
    for (file, text) in files {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let loader = Loader::open_with_ini(&system, system_ini_path(&system, None), Some(&copies), &[]).unwrap();
    assert_eq!((loader.find("Town"), loader.find("Farm")), (Some(copies.join("Maps").join("Town.fuk").as_path()), Some(system.join("../Maps").join("Farm.fuk").as_path())));
    assert_eq!(loader.system_ini(), system.join("Postal2.ini"));
    assert_eq!(loader.paths(), ["..\\Maps\\*.fuk"], "retail's list holds no copy folder");
    assert!(loader.package_remap.contains_key(&"old" as &dyn Text), "the system ini is read from its copy");
    let mut loader = loader;
    std::fs::write(copies.join("Maps/Moved.fuk"), "copy").unwrap();
    assert!(loader.find("Moved").is_none());
    assert!(matches!(loader.load("Moved"), Err(ResolveError::Parse { path, .. }) if path == copies.join("Maps/Moved.fuk")));
    drop(loader);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_written_name_is_found_in_retail_order() {
    let root = std::env::temp_dir().join(format!("p2-loader-find-file-{}", std::process::id()));
    let system = root.join("System");
    for (dir, file) in [("System", "Here.fuk"), ("Textures", "Same.utx"), ("Maps", "Same.fuk"), ("Extra", "Loose.fuk")] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
        std::fs::write(root.join(dir).join(file), b"").unwrap();
    }
    let loader = Loader::new(&system, &[r"..\Textures\*.utx".into(), r"..\Maps\*.fuk".into(), r"..\Extra\".into()]).unwrap();
    assert_eq!(loader.find_file("Same"), Some(system.join("../Textures/Same.utx")));
    assert_eq!(loader.find_file("Same.fuk"), Some(system.join("../Maps/Same.fuk")));
    assert_eq!(loader.find_file("Loose.fuk"), Some(system.join("../Extra/Loose.fuk")));
    assert_eq!(loader.find_file("Loose"), None);
    assert_eq!(loader.find_file("Here.fuk"), Some(system.join("Here.fuk")));
}

#[test]
fn extra_search_dir_found_after_install() {
    let root = std::env::temp_dir().join(format!("p2-loader-extra-{}", std::process::id()));
    let (system, extra) = (root.join("System"), root.join("Packages"));
    for dir in [&system, &extra] {
        std::fs::create_dir_all(dir).unwrap();
    }
    std::fs::write(system.join("Postal2.ini"), "[Core.System]\nPaths=..\\System\\*.u\n").unwrap();
    for file in [system.join("Postal2.exe"), system.join("Shell.u"), extra.join("Shell.u"), extra.join("P2Modern.u")] {
        std::fs::write(file, b"").unwrap();
    }
    let loader = Loader::open_with(&system, &[format!("{}/*.u", extra.display())]).unwrap();
    assert!(loader.find("P2Modern").is_some_and(|path| path.starts_with(&extra)));
    assert!(loader.find("Shell").is_some_and(|path| path.starts_with(&system)));
}

#[test]
fn script_load_passes_over_a_file_that_is_no_package() {
    let root = std::env::temp_dir().join(format!("p2-loader-placeholder-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("samplefile.u"), b"").unwrap();
    std::fs::write(root.join("Notes.u"), b"not a package at all").unwrap();
    let mut loader = Loader::new(&root, &["*.u".to_owned()]).unwrap();
    assert!(loader.load_scripts().is_ok());
    assert!(loader.loaded_id("samplefile").is_none());
}

#[test]
fn a_frozen_loader_loads_no_new_package() {
    let mut loader = Loader { files: Arc::new([(Caseless("Engine".into()), PathBuf::from("Engine.u"))].into_iter().collect()), ..Loader::default() };
    loader.freeze();
    assert!(matches!(loader.load("Engine"), Err(ResolveError::Frozen(name)) if name == "Engine"));
}

fn add(loader: &mut Loader, name: &str, imports: &[(&str, &str, i32, &str)], exports: &[(i32, &str)]) -> PackageId {
    let mut names: Vec<crate::Name> = Vec::new();
    let mut intern = |text: &str| {
        names.iter().position(|name| name.text == text).unwrap_or_else(|| {
            names.push(crate::Name { text: text.to_owned(), flags: 0 });
            names.len() - 1
        })
    };
    let imports: Vec<crate::Import> = imports
        .iter()
        .map(|&(class_package, class_name, package_index, object)| crate::Import {
            class_package: intern(class_package),
            class_name: intern(class_name),
            package_index,
            object_name: intern(object),
        })
        .collect();
    let exports: Vec<Export> = exports
        .iter()
        .map(|&(class_index, object)| Export { class_index, super_index: 0, package_index: 0, object_name: intern(object), object_flags: RF_PUBLIC, serial_size: 0, serial_offset: 0 })
        .collect();
    let summary = crate::Summary {
        version: 118,
        licensee: 2,
        package_flags: 0,
        name_count: names.len(),
        name_offset: 0,
        export_count: exports.len(),
        export_offset: 0,
        import_count: imports.len(),
        import_offset: 0,
        guid: [0; 16],
        generations: Vec::new(),
    };
    let package = Package { summary, names, imports, exports };
    let data = memmap2::MmapMut::map_anon(1).unwrap().make_read_only().unwrap();
    let loaded = LoadedPackage { name: name.to_owned(), path: PathBuf::from(name), exports_by_name: ExportsByName::new(&package), package, data };
    loader.push(Caseless(name.into()), Arc::new(loaded))
}

fn with_thing(loader: &mut Loader, name: &str, class: &str) -> PackageId {
    add(loader, name, &[(NAME_CORE, NAME_PACKAGE, 0, "Engine"), (NAME_CORE, NAME_CLASS, -1, class)], &[(-2, "Thing")])
}

fn importer(loader: &mut Loader) -> PackageId {
    add(loader, "Map", &[(NAME_CORE, NAME_PACKAGE, 0, "Old"), ("Engine", NAME_MESH, -1, "Thing")], &[])
}

#[test]
fn loaded_class_lookup_skips_instances_and_sees_new_packages() {
    let mut loader = Loader::default();
    with_thing(&mut loader, "Objects", NAME_MESH);
    assert!(!loader.has_loaded_class("Thing"));
    add(&mut loader, "Classes", &[], &[(0, "Thing")]);
    assert!(loader.has_loaded_class("thing"));
    assert!(!loader.has_loaded_class("Missing"));
}

#[test]
fn loader_forks_share_reads_and_isolate_imports_when_package_ids_diverge() {
    let mut main = Loader::default();
    let map = importer(&mut main);
    let mut worker = main.clone();
    assert!(Arc::ptr_eq(&main.loaded, &worker.loaded));
    let old = with_thing(&mut worker, "Old", NAME_LOD_MESH);
    assert!(!Arc::ptr_eq(&main.loaded, &worker.loaded));
    assert_eq!(worker.resolve_loaded(map, -2).unwrap().package, old);
    assert!(main.resolve_loaded(map, -2).is_none());
    let mut clean = main.clone();
    clean.adopt(&worker);
    assert!(Arc::ptr_eq(&clean.loaded, &worker.loaded));
    let different = add(&mut main, "Different", &[], &[]);
    assert_eq!(old, different);
    main.adopt(&worker);
    let remapped = main.resolve_loaded(map, -2).unwrap().package;
    assert_ne!(remapped, different);
    assert_eq!(main.id_of(&worker.package(old).package), Some(remapped));
    assert_eq!(worker.resolve_loaded(map, -2).unwrap().package, old);
    assert_eq!(main.package(different).name, "Different");
}

#[test]
fn a_missing_import_is_found_in_the_last_listed_remap_target_holding_it() {
    let mut loader = Loader { package_remap: Arc::new(package_remap("[PackageRemap]\nOld=Missing\nOld=Early\nold=New\n")), ..Loader::default() };
    add(&mut loader, "Old", &[], &[]);
    with_thing(&mut loader, "Early", NAME_LOD_MESH);
    let new = with_thing(&mut loader, "New", NAME_LOD_MESH);
    let map = importer(&mut loader);
    assert_eq!(loader.resolve_import(map, 1).unwrap(), Resolved { package: new, export: Some(0) });
}

#[test]
fn the_import_fails_at_the_first_missing_remap_target() {
    let mut loader = Loader { package_remap: Arc::new(package_remap("[PackageRemap]\nOld=Early\nOld=Missing\n")), ..Loader::default() };
    add(&mut loader, "Old", &[], &[]);
    with_thing(&mut loader, "Early", NAME_LOD_MESH);
    let map = importer(&mut loader);
    assert!(matches!(loader.resolve_import(map, 1), Err(ResolveError::PackageNotFound(target)) if target == "Missing"));
}

#[test]
fn a_mesh_import_is_searched_again_as_lod_mesh() {
    let mut loader = Loader::default();
    let old = with_thing(&mut loader, "Old", NAME_LOD_MESH);
    let map = importer(&mut loader);
    assert_eq!(loader.resolve_loaded(map, -2), Some(Resolved { package: old, export: Some(0) }));

    let classes = [(NAME_CORE, NAME_PACKAGE, 0, "Engine"), (NAME_CORE, NAME_CLASS, -1, NAME_MESH), (NAME_CORE, NAME_CLASS, -1, NAME_LOD_MESH)];
    for lod_mesh_flags in [RF_PUBLIC, 0] {
        let mut loader = Loader::default();
        let old = add(&mut loader, "Old", &classes, &[(-2, "Thing"), (-3, "Thing")]);
        Arc::get_mut(&mut Arc::make_mut(&mut loader.loaded).packages[old.0]).unwrap().package.exports[1].object_flags = lod_mesh_flags;
        let map = importer(&mut loader);
        let resolved = loader.resolve_import(map, 1);
        if lod_mesh_flags == RF_PUBLIC {
            assert_eq!(resolved.unwrap(), Resolved { package: old, export: Some(1) });
        } else {
            assert!(matches!(resolved, Err(ResolveError::Private { class, .. }) if class == "Engine.LodMesh"));
        }
    }
}

#[test]
fn without_a_remap_target_holding_it_the_import_still_fails() {
    for ini in ["", "[PackageRemap]\nOther=New\n", "[PackageRemap]\nOld=New\n"] {
        let mut loader = Loader { package_remap: Arc::new(package_remap(ini)), ..Loader::default() };
        add(&mut loader, "Old", &[], &[]);
        with_thing(&mut loader, "New", NAME_MESH);
        let map = importer(&mut loader);
        assert!(matches!(loader.resolve_import(map, 1), Err(ResolveError::ObjectNotFound { class, .. }) if class == "Engine.LodMesh"));
    }
}
