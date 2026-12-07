use std::collections::BTreeMap;
use std::sync::Arc;

use p2_package::Package;
use p2_script::{Expr, decode_script, read_export};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::native::{NativeRead, ROWS};
use crate::props::property_names;
use crate::{ClassId, LoaderRef, ObjectId, PropertyName, Vm};

/// Packages with retail C++ behind them: a property one of their classes declares may be read by that code.
const NATIVE_PACKAGES: [&str; 5] = ["Core", "Engine", "Fire", "FPSGame", "BaseFX"];

/// What a level uses that our engine does not handle yet, read when it loads, before its scripts run.
#[derive(Debug, Default, PartialEq)]
pub struct RetailGaps {
    pub properties: Vec<GapUse>,
    pub unknown: Vec<UnknownUse>,
    pub natives: Vec<(String, usize)>,
}

#[derive(Debug, PartialEq)]
pub struct GapUse {
    pub class: &'static str,
    pub property: &'static str,
    pub reader: &'static str,
    pub objects: usize,
}

#[derive(Debug, PartialEq)]
pub struct UnknownUse {
    pub class: String,
    pub property: String,
    pub objects: usize,
}

impl RetailGaps {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "retail gaps: {} property gaps, {} unknown native-class properties, {} script natives we lack",
            self.properties.len(),
            self.unknown.len(),
            self.natives.len()
        )];
        lines.extend(self.properties.iter().map(|gap| format!("  gap {}.{}: {} objects; retail: {}", gap.class, gap.property, gap.objects, gap.reader)));
        lines.extend(self.unknown.iter().map(|used| format!("  unknown {}.{}: {} objects (check retail; scripts may read it)", used.class, used.property, used.objects)));
        lines.extend(self.natives.iter().map(|(name, calls)| format!("  native {name}: {calls} calls")));
        lines
    }
}

impl<L: LoaderRef> Vm<L> {
    /// Each count is of objects whose value differs from their class's default: what the level itself set.
    pub(crate) fn retail_gaps(&mut self, objects: &[ObjectId]) -> RetailGaps {
        let known: FxHashSet<String> = property_names().map(str::to_ascii_lowercase).collect();
        let mut scripted = FxHashSet::default();
        for package in self.store.classes.iter().map(|class| class.package).collect::<FxHashSet<_>>() {
            let loaded = self.loader.package(package);
            script_properties(&loaded.package, &loaded.data, &mut scripted);
        }
        let mut gaps: BTreeMap<usize, GapUse> = BTreeMap::new();
        let mut declared: FxHashMap<ClassId, Vec<(String, Arc<str>)>> = FxHashMap::default();
        let mut unknown: BTreeMap<(String, String), usize> = BTreeMap::new();
        let gap_rows: Vec<_> = ROWS.iter().enumerate().filter_map(|(row, &(field, read))| match read {
            NativeRead::Gap(reader) => Some((row, field, reader)),
            _ => None,
        }).collect();
        for &object in objects {
            let Some(class) = self.store.object(object).class.filter(|_| !self.store.is_deleted(object)) else { continue };
            for &(row, field, reader) in &gap_rows {
                if self.store.is_a(object, field.class().name) && self.set_by_level(object, class, field) {
                    gaps.entry(row).or_insert(GapUse { class: field.class().name, property: field.declared().name, reader, objects: 0 }).objects += 1;
                }
            }
            let names = declared.entry(class).or_insert_with(|| self.native_declared(class, &known, &scripted));
            for (owner, name) in names.iter() {
                if self.set_by_level(object, class, &**name) {
                    *unknown.entry((owner.clone(), name.to_string())).or_default() += 1;
                }
            }
        }
        let mut unknown: Vec<UnknownUse> = unknown.into_iter().map(|((class, property), objects)| UnknownUse { class, property, objects }).collect();
        unknown.sort_by_key(|used| std::cmp::Reverse(used.objects));
        RetailGaps {
            properties: gaps.into_values().collect(),
            unknown,
            natives: std::mem::take(&mut self.diagnostics.missing_natives).into_iter().collect(),
        }
    }

    fn set_by_level(&self, object: ObjectId, class: ClassId, property: impl PropertyName) -> bool {
        self.store.get(object, property) != self.store.default_value(class, property)
    }

    /// Properties the class chain's native-package classes declare that neither our code, the native-reads table nor
    /// any script names: script code runs in our VM, so a property it reads is handled.
    fn native_declared(&self, class: ClassId, known: &FxHashSet<String>, scripted: &FxHashSet<(String, String)>) -> Vec<(String, Arc<str>)> {
        let mut found = Vec::new();
        let mut at = Some(class);
        while let Some(id) = at {
            let info = self.store.class(id);
            at = info.super_class;
            let package = &self.loader.package(info.package).name;
            if !NATIVE_PACKAGES.iter().any(|native| native.eq_ignore_ascii_case(package)) {
                continue;
            }
            let inherited = at.map_or(0, |parent| self.store.class(parent).layout.properties.len());
            let own = &info.layout.properties[..info.layout.properties.len().saturating_sub(inherited)];
            let owner = self.store.name(info.name);
            let owner_key = owner.to_ascii_lowercase();
            found.extend(
                own.iter()
                    .filter(|field| {
                        let name = field.name.to_ascii_lowercase();
                        !known.contains(&name) && !scripted.contains(&(owner_key.clone(), name))
                    })
                    .map(|field| (owner.to_owned(), Arc::clone(&field.name))),
            );
        }
        found
    }
}

/// Adds each (class, property) pair, lowercase, that the package's script code reads or writes.
/// Every (class, property) a package's script code names, both lowercase.
pub fn script_properties(pkg: &Package, data: &[u8], found: &mut impl Extend<(String, String)>) {
    let mut references = FxHashSet::default();
    for export in 0..pkg.exports.len() {
        let Ok(Some(object)) = read_export(pkg, data, export) else { continue };
        let Some(code) = object.as_struct() else { continue };
        let Ok(statements) = decode_script(pkg, &code.script, code.script_size) else { continue };
        for statement in &statements {
            statement.expr.visit(&mut |expr| {
                if let Expr::InstanceVariable(reference) | Expr::DefaultVariable(reference) = expr {
                    references.insert(*reference);
                }
            });
        }
    }
    found.extend(references.into_iter().filter_map(|reference| owner_and_name(pkg, reference)));
}

fn owner_and_name(pkg: &Package, reference: i32) -> Option<(String, String)> {
    let index = (reference.unsigned_abs() as usize).checked_sub(1)?;
    let outer = if reference > 0 { pkg.exports.get(index)?.package_index } else { pkg.imports.get(index)?.package_index };
    Some((pkg.object_name(outer)?.to_ascii_lowercase(), pkg.object_name(reference)?.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use p2_test_package::token::Token;
    use p2_test_package::{PackageBuilder, Script};

    use super::*;

    #[test]
    fn the_report_names_each_kind_of_gap_on_its_own_line() {
        let gaps = RetailGaps {
            properties: vec![GapUse { class: "Actor", property: "bLightChanged", reader: "the draw", objects: 3 }],
            unknown: vec![UnknownUse { class: "Mover".into(), property: "Thing".into(), objects: 2 }],
            natives: vec![("Foo".into(), 7)],
        };
        let lines = gaps.lines();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with("retail gaps: 1 property gaps, 1 unknown"));
        assert_eq!(lines[1], "  gap Actor.bLightChanged: 3 objects; retail: the draw");
        assert_eq!(lines[3], "  native Foo: 7 calls");
    }

    #[test]
    fn only_properties_script_code_names_count_as_read_by_script() {
        let mut builder = PackageBuilder::new("Fixture");
        let class = builder.class("Spawner", None);
        let rate = builder.int_property(class, "SpawnRate", 0);
        builder.int_property(class, "Unread", 0);
        let function = builder.function(class, "Run", 0);
        builder.script(function, Script::new().token(Token::Let).token(Token::InstanceVariable).object(rate).token(Token::IntConst).int(1));
        let bytes = builder.bytes();
        let package = Package::parse(&bytes).unwrap();
        let mut found = FxHashSet::default();
        script_properties(&package, &bytes, &mut found);
        assert_eq!(found, FxHashSet::from_iter([("spawner".to_owned(), "spawnrate".to_owned())]));
    }
}
