use std::collections::HashMap;
use std::fmt::Write as _;

use p2_script::{StructLayout, Type};
use p2_unreal::native::{own_count, type_text};
use p2_unreal::{ClassId, LoaderRef, Vm};

const DWORD: u32 = 4;
const BOOL_BITS: u32 = 32;
const ARRAY_SIZE: u32 = 12;
const DELEGATE_SIZE: u32 = 8;

struct Placed {
    offset: u32,
    mask: u32,
    size: u32,
}

/// Link rule: a byte packs, others start on a dword, a bool takes the previous bool's next free bit.
fn lay_out<'a>(properties: impl Iterator<Item = (&'a Type, u32)>, start: u32) -> (Vec<Placed>, u32) {
    let (mut end, mut last_bool, mut placed) = (start, None, Vec::new());
    for (ty, dim) in properties {
        if matches!(ty, Type::Bool) && dim == 1 {
            let (offset, mask) = match last_bool {
                Some((offset, mask)) if mask < 1 << (BOOL_BITS - 1) => (offset, mask << 1),
                _ => {
                    let offset = end.next_multiple_of(DWORD);
                    end = offset + DWORD;
                    (offset, 1)
                }
            };
            last_bool = Some((offset, mask));
            placed.push(Placed { offset, mask, size: DWORD });
            continue;
        }
        last_bool = None;
        let (size, align) = size_of(ty);
        let offset = end.next_multiple_of(align);
        end = offset + size * dim;
        placed.push(Placed { offset, mask: 0, size: size * dim });
    }
    (placed, end)
}

fn size_of(ty: &Type) -> (u32, u32) {
    match ty {
        Type::Byte => (1, 1),
        Type::Bool | Type::Int | Type::Float | Type::Object | Type::Class | Type::Name => (DWORD, DWORD),
        Type::Str | Type::String | Type::Array(_) | Type::Map => (ARRAY_SIZE, DWORD),
        Type::Delegate => (DELEGATE_SIZE, DWORD),
        Type::Struct(layout) => (struct_size(layout), DWORD),
        Type::FixedArray(inner, count) => {
            let (size, align) = size_of(inner);
            (size * count, align)
        }
    }
}

fn struct_size(layout: &StructLayout) -> u32 {
    lay_out(layout.properties.iter().map(|p| (&p.ty, p.array_dim.max(1))), 0).1.next_multiple_of(DWORD)
}

pub(crate) fn retail_layout(vm: &mut Vm<impl LoaderRef>) -> Result<String, p2_unreal::Error> {
    let classes = vm.native_classes()?;
    let store = &vm.store;
    let mut sizes: HashMap<ClassId, u32> = HashMap::new();
    let mut out = String::from("# class\tpackage\tname\tsuper\tsize\n# field\tname\toffset\tmask\tsize\ttype\n");
    for (package, id) in classes {
        let chain: Vec<ClassId> = std::iter::successors(Some(id), |&c| store.class(c).super_class).collect();
        for &class in chain.iter().rev() {
            if sizes.contains_key(&class) {
                continue;
            }
            let info = store.class(class);
            let super_layout = info.super_class.map(|s| &*store.class(s).layout);
            let start = info.super_class.map_or(0, |s| sizes[&s]);
            let own = &info.layout.properties[..own_count(&info.layout, super_layout)];
            let end = lay_out(own.iter().map(|p| (&p.ty, p.array_dim.max(1))), start).1;
            sizes.insert(class, end.next_multiple_of(DWORD));
        }
        let info = store.class(id);
        let super_name = info.super_class.map_or("", |s| store.name(store.class(s).name));
        let start = info.super_class.map_or(0, |s| sizes[&s]);
        let super_layout = info.super_class.map(|s| &*store.class(s).layout);
        let own = &info.layout.properties[..own_count(&info.layout, super_layout)];
        let (placed, _) = lay_out(own.iter().map(|p| (&p.ty, p.array_dim.max(1))), start);
        let _ = writeln!(out, "class\t{package}\t{}\t{super_name}\t{:#x}", store.name(info.name), sizes[&id]);
        for (property, place) in own.iter().zip(&placed) {
            let _ = writeln!(out, "field\t{}\t{:#x}\t{:#x}\t{}\t{}", property.name, place.offset, place.mask, place.size, type_text(&property.ty));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::{Type, lay_out};

    #[test]
    fn bools_share_a_dword_and_bytes_pack() {
        let types = [Type::Byte, Type::Bool, Type::Bool, Type::Byte, Type::Byte, Type::Float, Type::Bool];
        let (placed, end) = lay_out(types.iter().map(|t| (t, 1)), 0x28);
        let places: Vec<(u32, u32)> = placed.iter().map(|p| (p.offset, p.mask)).collect();
        assert_eq!(places, [(0x28, 0), (0x2c, 1), (0x2c, 2), (0x30, 0), (0x31, 0), (0x34, 0), (0x38, 1)]);
        assert_eq!(end, 0x3c);
    }
}
