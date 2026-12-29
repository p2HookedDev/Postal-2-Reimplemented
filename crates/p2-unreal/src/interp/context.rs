use std::sync::OnceLock;
use p2_package::PackageId;
use p2_script::{Callee, Expr, Source, Type, flags::CPF_RETURN_PARM};
use crate::{LoaderRef, Value, Vm};

enum Declaration {
    Field(i32),
    Final(i32),
    Unknown,
}

pub(super) struct EmptyResult {
    declaration: Declaration,
    elements: usize,
    zero: OnceLock<Value>,
}

impl EmptyResult {
    pub(super) fn of(mut expr: &Expr) -> Self {
        let mut elements = 0;
        let declaration = loop {
            match super::unlink(expr).0 {
                Expr::Context { member, .. } | Expr::ClassContext { member, .. } | Expr::BoolVariable(member) => expr = member,
                Expr::ArrayElement { array, .. } | Expr::DynArrayElement { array, .. } => {
                    elements += 1;
                    expr = array;
                }
                Expr::LocalVariable(field) | Expr::InstanceVariable(field) | Expr::DefaultVariable(field)
                | Expr::StructMember { member: field, .. } => break Declaration::Field(*field),
                Expr::Call { callee: Callee::Final(reference), .. } => break Declaration::Final(*reference),
                _ => break Declaration::Unknown,
            }
        };
        Self { declaration, elements, zero: OnceLock::new() }
    }

    pub(super) fn value<L: LoaderRef>(&self, vm: &mut Vm<L>, package: PackageId) -> Value {
        if let Some(value) = self.zero.get() {
            return value.clone();
        }
        let Some(value) = self.resolve(vm, package) else { return Value::Int(0) };
        self.zero.get_or_init(|| value).clone()
    }

    fn resolve<L: LoaderRef>(&self, vm: &mut Vm<L>, package: PackageId) -> Option<Value> {
        let reference = match self.declaration {
            Declaration::Field(id) | Declaration::Final(id) => id,
            Declaration::Unknown => return None,
        };
        let (package, export) = vm.loader.loaded_export(package, reference)?;
        let loaded = vm.loader.package(package);
        let source = Source { package: &loaded.package, data: &loaded.data };
        let entry = source.package.exports.get(export)?;
        let layout;
        let field = match self.declaration {
            Declaration::Field(_) => {
                let owner = usize::try_from(entry.package_index).ok()?.checked_sub(1)?;
                layout = vm.layouts.layout(source, owner).ok()?;
                layout.find(source.package.name(entry.object_name))?
            }
            Declaration::Final(_) => {
                layout = vm.layouts.layout(source, export).ok()?;
                layout.properties.iter().find(|field| field.flags & CPF_RETURN_PARM != 0)?
            }
            Declaration::Unknown => return None,
        };
        let (mut ty, mut dim) = (&field.ty, field.array_dim);
        for _ in 0..self.elements {
            if dim > 1 {
                dim = 1;
            } else if let Type::Array(inner) | Type::FixedArray(inner, _) = ty {
                ty = inner;
            } else {
                return None;
            }
        }
        Some(crate::zero_slot(ty, dim))
    }
}
