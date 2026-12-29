use std::path::Path;
use std::sync::Arc;

use p2_package::{ExportsByName, Mmap, Package};

use crate::{LoaderRef, Vm};

pub(crate) struct SidePackage {
    pub package: Package,
    pub data: Mmap,
    by_name: ExportsByName,
}

impl SidePackage {
    fn open(file: &Path) -> Option<Self> {
        let data = p2_package::map_file(file).ok()?;
        let package = Package::parse(&data).ok()?;
        let by_name = ExportsByName::new(&package);
        Some(Self { package, data, by_name })
    }
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn side_export(&mut self, path: &str) -> Option<(Arc<SidePackage>, usize)> {
        let (package, rest) = path.split_once('.')?;
        let key = package.to_ascii_lowercase();
        if !self.side_packages.contains_key(&key) {
            let phase = self.profile_start();
            let opened = self.loader.find(package).and_then(SidePackage::open);
            self.side_packages.insert(key.clone(), opened.map(Arc::new));
            self.profile_phase("load: package file", phase);
        }
        let side = self.side_packages.get(&key)?.as_ref()?;
        let export = side.by_name.export_by_path(&side.package, rest)?;
        Some((Arc::clone(side), export))
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/side_packages.rs"]
mod tests;
