use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use rustc_hash::{FxHashMap, FxHashSet};

use crate::caseless::{Caseless, Text, caseless_cmp};
use crate::flags::RF_PUBLIC;
use crate::{Error, Export, Ini, NAME_CLASS, NAME_CORE, NAME_PACKAGE, Package, split_path};

const MAX_IMPORT_DEPTH: usize = 64;
const PACKAGE_REMAP: &str = "PackageRemap";
pub const NAME_MESH: &str = "Mesh";
pub const NAME_LOD_MESH: &str = "LodMesh";
const SYSTEM_SECTION: &str = "Core.System";
const PATHS_KEY: &str = "Paths";
const EXE_EXTENSION: &str = "exe";
const INI_EXTENSION: &str = "ini";
const PREFERRED_EXE: &str = "Postal2";
pub const DEFAULT_INI: &str = "Default.ini";

#[derive(Debug, thiserror::Error)]
pub enum ResolveError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path}: {source}")]
    Parse { path: PathBuf, source: Error },
    #[error("package {0} not found in the search paths")]
    PackageNotFound(String),
    #[error("{class} {path} not found")]
    ObjectNotFound { class: String, path: String },
    #[error("{class} {path} is not public")]
    Private { class: String, path: String },
    #[error("malformed import {0}")]
    BadImport(String),
    #[error("object reference {0} out of range")]
    BadReference(i32),
    #[error("package {0} is not loaded, and this loader loads no more")]
    Frozen(String),
}

#[derive(Debug)]
pub struct ExportsByName(Box<[usize]>);

impl ExportsByName {
    pub fn new(package: &Package) -> Self {
        let names: Vec<_> = package.exports.iter().map(|export| package.name(export.object_name)).collect();
        let mut order: Vec<usize> = (0..package.exports.len()).collect();
        order.sort_by(|&a, &b| caseless_cmp(names[a], names[b]));
        Self(order.into_boxed_slice())
    }

    pub fn get(&self, package: &Package, name: &str) -> &[usize] {
        let order_of = |index: &usize| caseless_cmp(package.name(package.exports[*index].object_name), name);
        let start = self.0.partition_point(|index| order_of(index).is_lt());
        let len = self.0[start..].partition_point(|index| order_of(index).is_eq());
        &self.0[start..start + len]
    }

    pub fn export_by_path(&self, package: &Package, path: &str) -> Option<usize> {
        let (outers, name) = split_path(path);
        package.export_among(self.get(package, name).iter().copied(), outers)
    }
}

pub fn map_file(path: &Path) -> std::io::Result<memmap2::Mmap> {
    let file = std::fs::File::open(path)?;
    #[expect(unsafe_code, reason = "package files memory-mapped")]
    // SAFETY: the map is read-only; another process truncating the file during play would fault, which we accept.
    unsafe { memmap2::Mmap::map(&file) }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PackageId(usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolved {
    pub package: PackageId,
    pub export: Option<usize>,
}

#[derive(Debug)]
pub struct LoadedPackage {
    pub name: String,
    pub path: PathBuf,
    pub package: Package,
    pub data: memmap2::Mmap,
    exports_by_name: ExportsByName,
}

#[derive(Debug, Default, Clone)]
pub struct Loader {
    files: Arc<FxHashMap<Caseless, PathBuf>>,
    system_dir: PathBuf,
    system_ini: PathBuf,
    search: Arc<[(String, Option<String>)]>,
    paths: Arc<[String]>,
    loaded: Arc<PackageSet>,
    frozen: bool,
    package_remap: Arc<FxHashMap<Caseless, Vec<String>>>,
}

/// Ids belong to exactly this set. Loaders that diverge may assign the same id twice.
#[derive(Debug, Default, Clone)]
struct PackageSet {
    packages: Vec<Arc<LoadedPackage>>,
    ids: FxHashMap<Caseless, PackageId>,
    ids_by_address: FxHashMap<usize, PackageId>,
    resolved_imports: Vec<Box<[OnceLock<Resolved>]>>,
}

pub fn search_paths(ini: &str) -> Vec<String> {
    Ini::parse(ini).get_all(SYSTEM_SECTION, PATHS_KEY).map(str::to_owned).collect()
}

pub fn system_ini_path(system_dir: &Path, explicit: Option<&str>) -> PathBuf {
    match explicit {
        Some(name) => system_dir.join(name),
        None => exe_named_ini(system_dir),
    }
}

pub fn system_ini_source(system_dir: &Path, system_ini: &Path) -> PathBuf {
    if system_ini.is_file() { system_ini.to_path_buf() } else { system_dir.join(DEFAULT_INI) }
}

pub fn system_ini_file(system_dir: &Path, system_ini: &Path, copies: Option<&Path>) -> PathBuf {
    let copy = system_ini.file_name().zip(copies).and_then(|(name, copies)| mirrored_path(system_dir, copies, &name.to_string_lossy()));
    copy.filter(|copy| copy.is_file()).unwrap_or_else(|| system_ini_source(system_dir, system_ini))
}

pub fn mirrored_path(system_dir: &Path, mirror: &Path, path: &str) -> Option<PathBuf> {
    let mut parts = vec![system_dir.file_name()?.to_string_lossy().into_owned()];
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            part if part.contains(':') => return None,
            part => parts.push(part.to_owned()),
        }
    }
    Some(parts.iter().fold(mirror.to_path_buf(), |dir, part| dir.join(part)))
}

fn exe_named_ini(system_dir: &Path) -> PathBuf {
    std::fs::read_dir(system_dir)
        .into_iter()
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(EXE_EXTENSION)))
        .map(|exe| exe.with_extension(INI_EXTENSION))
        .min_by_key(|ini| {
            let lists_paths = Ini::read(ini).is_ok_and(|ini| ini.get(SYSTEM_SECTION, PATHS_KEY).is_some());
            let stem = ini.file_stem().map(|stem| stem.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            (!lists_paths, !stem.eq_ignore_ascii_case(PREFERRED_EXE), stem)
        })
        .unwrap_or_else(|| system_dir.join(PREFERRED_EXE).with_extension(INI_EXTENSION))
}

fn package_remap(ini: &str) -> FxHashMap<Caseless, Vec<String>> {
    let mut remap: FxHashMap<Caseless, Vec<String>> = FxHashMap::default();
    for (from, to) in Ini::parse(ini).section(PACKAGE_REMAP) {
        remap.entry(Caseless(from.as_str().into())).or_default().push(to.clone());
    }
    remap
}

impl Loader {
    pub fn open(system_dir: &Path) -> Result<Self, ResolveError> {
        Self::open_with(system_dir, &[])
    }

    pub fn open_with(system_dir: &Path, extra: &[String]) -> Result<Self, ResolveError> {
        Self::open_with_ini(system_dir, system_ini_path(system_dir, None), None, extra)
    }

    pub fn open_with_ini(system_dir: &Path, system_ini: PathBuf, copies: Option<&Path>, extra: &[String]) -> Result<Self, ResolveError> {
        let mirror = |path: &str| copies.and_then(|copies| mirrored_path(system_dir, copies, path));
        let file = system_ini_file(system_dir, &system_ini, copies);
        let text = std::fs::read(&file).map_err(|source| ResolveError::Io { path: file, source })?;
        let text = crate::ini::file_text(&text);
        let listed = search_paths(&text);
        let mut paths: Vec<String> = listed.iter().flat_map(|path| [mirror(path).map(|copy| copy.to_string_lossy().into_owned()), Some(path.clone())]).flatten().collect();
        paths.extend_from_slice(extra);
        Ok(Self { package_remap: Arc::new(package_remap(&text)), system_ini, paths: listed.into(), ..Self::new(system_dir, &paths)? })
    }

    pub fn new(system_dir: &Path, search_paths: &[String]) -> Result<Self, ResolveError> {
        let mut files = FxHashMap::default();
        let mut search = Vec::new();
        for pattern in search_paths {
            let Some((dir, ext)) = pattern.split_once('*') else {
                search.push((pattern.clone(), None));
                continue;
            };
            search.push((dir.to_owned(), Some(ext.to_owned())));
            let dir = system_dir.join(dir.replace('\\', "/"));
            let ext = ext.to_ascii_lowercase();
            let entries = match std::fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(source) => return Err(ResolveError::Io { path: dir, source }),
            };
            for entry in entries {
                let entry = entry.map_err(|source| ResolveError::Io { path: dir.clone(), source })?;
                let Some(file_name) = entry.file_name().to_str().map(str::to_ascii_lowercase) else { continue };
                if let Some(name) = file_name.strip_suffix(&ext) {
                    files.entry(Caseless(name.into())).or_insert_with(|| entry.path());
                }
            }
        }
        Ok(Self { files: Arc::new(files), system_dir: system_dir.to_path_buf(), search: search.into(), paths: search_paths.into(), ..Self::default() })
    }

    pub fn find_file(&self, name: &str) -> Option<PathBuf> {
        let at = |text: &str| Some(self.system_dir.join(text.replace('\\', "/"))).filter(|path| path.is_file());
        at(name).or_else(|| self.search.iter().find_map(|(folder, extension)| at(&format!("{folder}{name}")).or_else(|| at(&format!("{folder}{name}{}", extension.as_deref()?)))))
    }

    pub fn system_dir(&self) -> &Path {
        &self.system_dir
    }

    pub fn system_ini(&self) -> &Path {
        &self.system_ini
    }

    pub fn paths(&self) -> &[String] {
        &self.paths
    }

    pub fn search_folders(&self) -> impl Iterator<Item = PathBuf> + use<'_> {
        self.search.iter().map(|(prefix, _)| {
            let folder = prefix.rfind(['/', '\\']).map_or("", |at| &prefix[..=at]);
            self.system_dir.join(folder.replace('\\', "/"))
        })
    }

    pub fn package_names(&self) -> impl Iterator<Item = &str> {
        self.files.keys().map(|key| &*key.0)
    }

    pub fn find(&self, name: &str) -> Option<&Path> {
        self.files.get(&name as &dyn Text).map(PathBuf::as_path)
    }

    pub fn load(&mut self, name: &str) -> Result<PackageId, ResolveError> {
        if let Some(id) = self.loaded_id(name) {
            return Ok(id);
        }
        if self.frozen {
            return Err(ResolveError::Frozen(name.to_owned()));
        }
        // As retail, a package file put in a `Paths` folder after the start is found when first loaded.
        let (key, path) = match self.files.get_key_value(&name as &dyn Text) {
            Some((key, path)) => (key.clone(), path.clone()),
            None => (Caseless(name.into()), self.find_file(name).ok_or_else(|| ResolveError::PackageNotFound(name.to_owned()))?),
        };
        let data = map_file(&path).map_err(|source| ResolveError::Io { path: path.clone(), source })?;
        let package = Package::parse(&data).map_err(|source| ResolveError::Parse { path: path.clone(), source })?;

        let exports_by_name = ExportsByName::new(&package);
        let name = path.file_stem().map_or_else(|| name.to_owned(), |s| s.to_string_lossy().into_owned());
        Ok(self.push(key, Arc::new(LoadedPackage { name, path, package, data, exports_by_name })))
    }

    pub fn freeze(&mut self) {
        self.frozen = true;
    }

    fn push(&mut self, key: Caseless, loaded: Arc<LoadedPackage>) -> PackageId {
        let set = Arc::make_mut(&mut self.loaded);
        let id = PackageId(set.packages.len());
        set.ids_by_address.insert(std::ptr::from_ref(&loaded.package) as usize, id);
        set.resolved_imports.push(loaded.package.imports.iter().map(|_| OnceLock::new()).collect());
        set.packages.push(loaded);
        set.ids.insert(key, id);
        id
    }

    pub fn load_scripts(&mut self) -> Result<(), ResolveError> {
        let is_script = |path: &PathBuf| path.extension().is_some_and(|e| e.eq_ignore_ascii_case("u"));
        let names: Vec<Caseless> = self.files.iter().filter(|(_, path)| is_script(path)).map(|(n, _)| n.clone()).collect();
        for name in names {
            match self.load(&name.0) {
                Err(ResolveError::Parse { source: Error::BadTag(_) | Error::Eof { offset: 0, .. }, .. }) => {}
                loaded => {
                    loaded?;
                }
            }
        }
        Ok(())
    }

    pub fn package(&self, id: PackageId) -> &LoadedPackage {
        &self.loaded.packages[id.0]
    }

    pub fn resolve(&mut self, id: PackageId, reference: i32) -> Result<Option<Resolved>, ResolveError> {
        match reference {
            0 => Ok(None),
            ..0 => self.resolve_import(id, reference.unsigned_abs() as usize - 1).map(Some),
            1.. => self.resolve_loaded(id, reference).map(Some).ok_or(ResolveError::BadReference(reference)),
        }
    }

    pub fn resolve_import(&mut self, id: PackageId, index: usize) -> Result<Resolved, ResolveError> {
        if let Some(&resolved) = self.loaded.resolved_imports[id.0].get(index).and_then(OnceLock::get) {
            return Ok(resolved);
        }
        let top = self.top_package(id, index)?;
        let loaded = Arc::clone(&self.loaded.packages[id.0]);
        let top = loaded.package.name(top);
        self.load(top)?;
        match self.resolve_loaded_import(id, index) {
            Err(ResolveError::ObjectNotFound { .. }) => {
                self.load_remap_targets(top)?;
                self.resolve_loaded_import(id, index)
            }
            resolved => resolved,
        }
    }

    /// Retail looks the section up newest first, so the last target listed is tried first.
    pub fn remap_targets<'a>(&'a self, name: &str) -> impl Iterator<Item = &'a str> + use<'a> {
        self.package_remap.get(&name as &dyn Text).into_iter().flatten().rev().map(String::as_str)
    }

    fn load_remap_targets(&mut self, name: &str) -> Result<(), ResolveError> {
        let targets: Vec<String> = self.remap_targets(name).map(str::to_owned).collect();
        for target in targets {
            match self.load(&target) {
                Err(ResolveError::PackageNotFound(_)) => break,
                Err(ResolveError::Frozen(_)) => {}
                loaded => {
                    loaded?;
                }
            }
        }
        Ok(())
    }

    pub fn resolve_loaded(&self, id: PackageId, reference: i32) -> Option<Resolved> {
        match reference {
            1.. if (reference as usize) <= self.package(id).package.exports.len() => {
                Some(Resolved { package: id, export: Some(reference as usize - 1) })
            }
            ..=-1 => self.resolve_loaded_import(id, reference.unsigned_abs() as usize - 1).ok(),
            _ => None,
        }
    }

    pub fn export_by_path(&mut self, path: &str) -> Result<Option<(PackageId, usize)>, ResolveError> {
        self.load_path_package(path)?;
        Ok(self.find_loaded_export(path, None))
    }

    pub fn export_by_path_of_class(&mut self, path: &str, class: &str) -> Result<Option<(PackageId, usize)>, ResolveError> {
        self.load_path_package(path)?;
        Ok(self.find_loaded_export(path, Some(class)))
    }

    fn load_path_package(&mut self, path: &str) -> Result<(), ResolveError> {
        if let Some((package, _)) = path.split_once('.') {
            self.load(package)?;
        }
        Ok(())
    }

    pub fn loaded_export_by_path(&self, path: &str) -> Option<(PackageId, usize)> {
        self.find_loaded_export(path, None)
    }

    pub fn loaded_export_by_path_of_class(&self, path: &str, class: &str) -> Option<(PackageId, usize)> {
        self.find_loaded_export(path, Some(class))
    }

    fn find_loaded_export(&self, path: &str, class: Option<&str>) -> Option<(PackageId, usize)> {
        let (package, rest) = path.split_once('.')?;
        let id = self.loaded_id(package)?;
        let loaded = self.package(id);
        let pkg = &loaded.package;
        let (outers, name) = split_path(rest);
        let of_class = |index: &usize| {
            class.is_none_or(|class| pkg.object_name(pkg.exports[*index].class_index).unwrap_or(NAME_CLASS).eq_ignore_ascii_case(class))
        };
        let candidates = loaded.exports_by_name.get(pkg, name).iter().copied().filter(of_class);
        pkg.export_among(candidates, outers).map(|index| (id, index))
    }

    pub fn load_imports(&mut self, id: PackageId) -> Result<(), ResolveError> {
        self.load_imports_with(id, |_, _| {})
    }

    pub fn load_imports_with(&mut self, id: PackageId, mut progress: impl FnMut(usize, usize)) -> Result<(), ResolveError> {
        let mut pending = vec![id];
        let mut reached: FxHashSet<PackageId> = [id].into_iter().collect();
        let mut done = 0;
        while let Some(id) = pending.pop() {
            done += 1;
            progress(done, done + pending.len());
            let pkg = &self.package(id).package;
            let names: Vec<String> = pkg
                .imports
                .iter()
                .filter(|import| import.package_index == 0)
                .flat_map(|import| {
                    let name = pkg.name(import.object_name);
                    std::iter::once(name).chain(self.remap_targets(name))
                })
                .filter(|name| self.find(name).is_some())
                .map(str::to_owned)
                .collect();
            for name in names {
                let next = self.load(&name)?;
                if reached.insert(next) {
                    pending.push(next);
                }
            }
        }
        Ok(())
    }

    pub fn load_imported(&mut self, classes: &[&str]) -> Result<usize, ResolveError> {
        let (mut scanned, mut count) = (0, 0);
        while scanned < self.loaded.packages.len() {
            let mut wanted: Vec<String> = Vec::new();
            for index in scanned..self.loaded.packages.len() {
                let pkg = &self.loaded.packages[index].package;
                for (i, import) in pkg.imports.iter().enumerate() {
                    if classes.iter().any(|c| pkg.name(import.class_name).eq_ignore_ascii_case(c))
                        && let Ok(name) = self.top_package(PackageId(index), i).map(|top| pkg.name(top))
                        && self.loaded_id(name).is_none()
                        && self.find(name).is_some()
                        && !wanted.iter().any(|known| known.eq_ignore_ascii_case(name))
                    {
                        wanted.push(name.to_owned());
                    }
                }
            }
            scanned = self.loaded.packages.len();
            for name in wanted {
                self.load(&name)?;
                count += 1;
            }
        }
        Ok(count)
    }

    pub fn shares_packages(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.loaded, &other.loaded)
    }

    pub fn adopt(&mut self, other: &Self) {
        if self.shares_packages(other) {
            return;
        }
        if self.loaded.packages.len() < other.loaded.packages.len()
            && Arc::ptr_eq(&self.files, &other.files)
            && self.loaded.packages.iter().zip(&other.loaded.packages).all(|(a, b)| Arc::ptr_eq(a, b))
        {
            self.loaded = Arc::clone(&other.loaded);
            return;
        }
        let mut added: Vec<(&Caseless, PackageId)> = other.loaded.ids.iter().filter(|(key, _)| !self.loaded.ids.contains_key(*key)).map(|(k, &id)| (k, id)).collect();
        added.sort_by_key(|(_, id)| id.0);
        for (key, id) in added {
            self.push(key.clone(), Arc::clone(&other.loaded.packages[id.0]));
        }
    }

    pub fn has_loaded_class(&self, name: &str) -> bool {
        self.loaded.packages.iter().any(|loaded| loaded.find_export(name, NAME_CLASS, NAME_CORE, None).is_some())
    }

    pub fn loaded_id(&self, name: &str) -> Option<PackageId> {
        self.loaded.ids.get(&name as &dyn Text).copied()
    }

    pub fn id_of(&self, package: &Package) -> Option<PackageId> {
        self.loaded.ids_by_address.get(&(std::ptr::from_ref(package) as usize)).copied()
    }

    pub fn loaded_export(&self, id: PackageId, reference: i32) -> Option<(PackageId, usize)> {
        let resolved = self.resolve_loaded(id, reference)?;
        Some((resolved.package, resolved.export?))
    }

    fn top_package(&self, id: PackageId, index: usize) -> Result<usize, ResolveError> {
        let pkg = &self.package(id).package;
        let mut current = index;
        for _ in 0..=pkg.imports.len() {
            let import = pkg.imports.get(current).ok_or(ResolveError::BadReference(-(current as i32) - 1))?;
            match import.package_index {
                0 => return Ok(import.object_name),
                n @ ..0 => current = n.unsigned_abs() as usize - 1,
                _ => break,
            }
        }
        Err(ResolveError::BadImport(import_path(pkg, index)))
    }

    pub fn resolve_loaded_import(&self, id: PackageId, index: usize) -> Result<Resolved, ResolveError> {
        self.resolve_import_at(id, index, 0)
    }

    fn resolve_import_at(&self, id: PackageId, index: usize, depth: usize) -> Result<Resolved, ResolveError> {
        let cached = self.loaded.resolved_imports[id.0].get(index).ok_or(ResolveError::BadReference(-(index as i32) - 1))?;
        if let Some(&resolved) = cached.get() {
            return Ok(resolved);
        }
        let resolved = self.resolve_uncached_import(id, index, depth)?;
        Ok(*cached.get_or_init(|| resolved))
    }

    fn resolve_uncached_import(&self, id: PackageId, index: usize, depth: usize) -> Result<Resolved, ResolveError> {
        let pkg = &self.package(id).package;
        let import = &pkg.imports[index];
        if depth > MAX_IMPORT_DEPTH {
            return Err(ResolveError::BadImport(import_path(pkg, index)));
        }
        let object_name = pkg.name(import.object_name);
        let class_name = pkg.name(import.class_name);
        let class_package = pkg.name(import.class_package);

        let outer = match import.package_index {
            0 if class_name.eq_ignore_ascii_case(NAME_PACKAGE) && class_package.eq_ignore_ascii_case(NAME_CORE) => {
                let package = self.loaded_id(object_name).ok_or_else(|| ResolveError::PackageNotFound(object_name.to_owned()))?;
                return Ok(Resolved { package, export: None });
            }
            n @ ..0 => self.resolve_import_at(id, n.unsigned_abs() as usize - 1, depth + 1)?,
            _ => return Err(ResolveError::BadImport(import_path(pkg, index))),
        };

        let search = |package: PackageId, outer: Option<usize>, class: &str| {
            let source = self.package(package);
            match source.find_export(object_name, class, class_package, outer) {
                Some(export) if source.package.exports[export].object_flags & RF_PUBLIC == 0 => {
                    Err(ResolveError::Private { class: format!("{class_package}.{class}"), path: import_path(pkg, index) })
                }
                found => Ok(found.map(|export| Resolved { package, export: Some(export) })),
            }
        };
        let mut found = search(outer.package, outer.export, class_name)?;
        // Retail searches a Mesh import again as LodMesh and keeps that class: a LodMesh hit wins, remaps find LodMesh only.
        let class_name = if class_name.eq_ignore_ascii_case(NAME_MESH) {
            found = search(outer.package, outer.export, NAME_LOD_MESH)?.or(found);
            NAME_LOD_MESH
        } else {
            class_name
        };
        // No outer export: the import sits directly in its top-level package, the only case retail remaps.
        if found.is_none() && outer.export.is_none() {
            for target in self.remap_targets(&self.package(outer.package).name) {
                let Some(package) = self.loaded_id(target) else {
                    if self.find(target).is_none() {
                        return Err(ResolveError::PackageNotFound(target.to_owned()));
                    }
                    break;
                };
                found = search(package, None, class_name)?;
                if found.is_some() {
                    break;
                }
            }
        }
        found.ok_or_else(|| ResolveError::ObjectNotFound { class: format!("{class_package}.{class_name}"), path: import_path(pkg, index) })
    }
}

impl LoadedPackage {
    fn find_export(&self, name: &str, class_name: &str, class_package: &str, outer: Option<usize>) -> Option<usize> {
        self.exports_by_name.get(&self.package, name).iter().rev().copied().find(|&index| {
            let export = &self.package.exports[index];
            let (export_class, export_class_package) = self.export_class(export);
            let outer_matches = match outer {
                None => export.package_index == 0,
                Some(outer) => export.package_index == 0 || export.package_index == outer as i32 + 1,
            };
            outer_matches
                && export_class.eq_ignore_ascii_case(class_name)
                && export_class_package.eq_ignore_ascii_case(class_package)
        })
    }

    fn export_class(&self, export: &Export) -> (&str, &str) {
        let pkg = &self.package;
        match export.class_index {
            0 => (NAME_CLASS, NAME_CORE),
            1.. => (pkg.object_name(export.class_index).unwrap_or(""), &self.name),
            n => {
                let class_package = pkg
                    .imports
                    .get(n.unsigned_abs() as usize - 1)
                    .and_then(|import| pkg.object_name(import.package_index))
                    .unwrap_or("");
                (pkg.object_name(n).unwrap_or(""), class_package)
            }
        }
    }
}

pub fn import_path(pkg: &Package, index: usize) -> String {
    let mut parts = Vec::new();
    let mut reference = -(index as i32) - 1;
    while reference != 0 && parts.len() <= pkg.imports.len() {
        let Some(name) = pkg.object_name(reference) else { break };
        parts.push(name);
        reference = match reference {
            ..0 => pkg.imports[reference.unsigned_abs() as usize - 1].package_index,
            _ => pkg.exports[reference as usize - 1].package_index,
        };
    }
    parts.reverse();
    parts.join(".")
}

#[cfg(test)]
mod tests {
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
}
