use std::collections::HashSet;

use p2_package::Package;
use p2_script::{Expr, decode_script, read_export};

pub(crate) fn script_writes(pkg: &Package, data: &[u8], found: &mut impl Extend<(String, String, String)>) {
    const CODE_CLASSES: [&str; 2] = ["Function", "State"];
    for (export, entry) in pkg.exports.iter().enumerate() {
        if !pkg.object_name(entry.class_index).is_some_and(|class| CODE_CLASSES.contains(&class)) {
            continue;
        }
        let Ok(Some(object)) = read_export(pkg, data, export) else { continue };
        let Some(code) = object.as_struct() else { continue };
        let Ok(statements) = decode_script(pkg, &code.script, code.script_size) else { continue };
        let writer = format!("{}.{}", pkg.object_name(entry.package_index).unwrap_or_default(), pkg.name(entry.object_name));
        let mut targets = HashSet::new();
        for statement in &statements {
            statement.expr.visit(&mut |expr| match expr {
                Expr::Let { target, .. } | Expr::LetBool { target, .. } | Expr::LetDelegate { target, .. } => targets.extend(written_property(target)),
                Expr::DynArrayInsert { array, .. } | Expr::DynArrayRemove { array, .. } => targets.extend(written_property(array)),
                _ => {}
            });
        }
        found.extend(targets.into_iter().filter_map(|reference| p2_unreal::property_owner_and_name(pkg, reference)).map(|(class, name)| (class, name, writer.clone())));
    }
}

fn written_property(target: &Expr) -> Option<i32> {
    match target {
        Expr::InstanceVariable(reference) => Some(*reference),
        Expr::BoolVariable(inner) | Expr::DynArrayLength(inner) | Expr::Linked { expr: inner, .. } => written_property(inner),
        Expr::ArrayElement { array, .. } | Expr::DynArrayElement { array, .. } => written_property(array),
        Expr::StructMember { value, .. } => written_property(value),
        Expr::Context { member, .. } => written_property(member),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-dump/script_writes.rs"]
mod tests;
