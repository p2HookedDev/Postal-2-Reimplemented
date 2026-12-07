use std::collections::BTreeMap;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::native_reads::{NATIVE_READS, NativeRead};
use crate::props::property_names;
use crate::{ClassId, Kind, LoaderRef, ObjectId, Prop, PropertyName, Vm};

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
    pub class: Kind,
    pub property: Prop,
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
        lines.extend(self.properties.iter().map(|gap| format!("  gap {:?}.{:?}: {} objects; retail: {}", gap.class, gap.property, gap.objects, gap.reader)));
        lines.extend(self.unknown.iter().map(|used| format!("  unknown {}.{}: {} objects (check retail; scripts may read it)", used.class, used.property, used.objects)));
        lines.extend(self.natives.iter().map(|(name, calls)| format!("  native {name}: {calls} calls")));
        lines
    }
}

impl<L: LoaderRef> Vm<L> {
    /// Each count is of objects whose value differs from their class's default: what the level itself set.
    pub(crate) fn retail_gaps(&mut self, objects: &[ObjectId]) -> RetailGaps {
        let known: FxHashSet<String> = property_names().map(str::to_ascii_lowercase).collect();
        let mut gaps: BTreeMap<usize, GapUse> = BTreeMap::new();
        let mut declared: FxHashMap<ClassId, Vec<(String, Arc<str>)>> = FxHashMap::default();
        let mut unknown: BTreeMap<(String, String), usize> = BTreeMap::new();
        for &object in objects {
            let Some(class) = self.store.object(object).class.filter(|_| !self.store.is_deleted(object)) else { continue };
            for (row, &(kind, property, read)) in NATIVE_READS.iter().enumerate() {
                if let NativeRead::Gap(reader) = read
                    && self.store.is_a(object, kind)
                    && self.set_by_level(object, class, property)
                {
                    gaps.entry(row).or_insert(GapUse { class: kind, property, reader, objects: 0 }).objects += 1;
                }
            }
            let names = declared.entry(class).or_insert_with(|| self.native_declared(class, &known));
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

    /// Properties the class chain's native-package classes declare that neither our code nor the native-reads table names.
    fn native_declared(&self, class: ClassId, known: &FxHashSet<String>) -> Vec<(String, Arc<str>)> {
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
            found.extend(own.iter().filter(|field| !known.contains(&field.name.to_ascii_lowercase())).map(|field| (owner.to_owned(), Arc::clone(&field.name))));
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_names_each_kind_of_gap_on_its_own_line() {
        let gaps = RetailGaps {
            properties: vec![GapUse { class: Kind::Actor, property: Prop::bLightChanged, reader: "the draw", objects: 3 }],
            unknown: vec![UnknownUse { class: "Mover".into(), property: "Thing".into(), objects: 2 }],
            natives: vec![("Foo".into(), 7)],
        };
        let lines = gaps.lines();
        assert_eq!(lines.len(), 4);
        assert!(lines[0].starts_with("retail gaps: 1 property gaps, 1 unknown"));
        assert_eq!(lines[1], "  gap Actor.bLightChanged: 3 objects; retail: the draw");
        assert_eq!(lines[3], "  native Foo: 7 calls");
    }
}
