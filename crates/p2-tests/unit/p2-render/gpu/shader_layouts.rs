#[path = "../../../tests/p2-render/support/wesl_sources.rs"]
mod wesl_sources;

use wesl_sources::{BEVY, Sources, options, ours};

fn shader_struct(module: &naga::Module, name: &str) -> Option<(u32, Vec<String>)> {
    module.types.iter().find_map(|(_, ty)| match &ty.inner {
        naga::TypeInner::Struct { members, span } if ty.name.as_deref() == Some(name) => Some((*span, members.iter().map(|member| member.name.clone().unwrap_or_default()).collect())),
        _ => None,
    })
}

fn parsed(file: &str, name: &str, sources: &Sources) -> naga::Module {
    let wgsl = match file.strip_suffix(".wesl") {
        Some(module) => {
            let keep = wesl::CompileOptions { keep: Some(vec![name.to_owned()]), ..options(&[], &[]) };
            wesl::compile(&ours(module), &keep, sources).unwrap_or_else(|error| panic!("{file}: {}", error.diagnostic().render_plain())).to_string()
        }
        None => std::fs::read_to_string(sources.ours.join(file)).unwrap_or_else(|error| panic!("{file}: {error}")),
    };
    naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|error| panic!("{file}: {}", error.emit_to_string(&wgsl)))
}

pub(crate) fn assert_layout(file: &str, name: &str, rust_size: u64, members: &[&str]) {
    let Some(sources) = Sources::find() else {
        eprintln!("skipped: bevy_pbr-{BEVY} not in the cargo registry");
        return;
    };
    let module = parsed(file, name, &sources);
    let (span, shader_members) = shader_struct(&module, name).unwrap_or_else(|| panic!("{file} declares no struct {name}"));
    assert_eq!(shader_members, members, "{file} {name}: members");
    assert_eq!(u64::from(span), rust_size, "{file} {name}: size in bytes");
}

macro_rules! shader_layout {
    ($rust:path as $shader:literal in $file:expr, { $($field:ident),+ $(,)? }) => {{
        let _all_fields = |value: $rust| {
            let $rust { $($field: _),+ } = value;
        };
        $crate::gpu::shader_layouts::assert_layout($file, $shader, <$rust as bevy::render::render_resource::ShaderType>::min_size().get(), &[$(stringify!($field)),+]);
    }};
}
pub(crate) use shader_layout;

#[test]
#[should_panic(expected = "size in bytes")]
fn a_rust_struct_larger_than_its_shader_struct_fails() {
    assert_layout("sun_shafts.wesl", "Shafts", 32, &["sun"]);
}
