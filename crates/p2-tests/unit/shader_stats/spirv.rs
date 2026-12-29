use super::*;
use crate::sources::BEVY;

const NVIDIA: u32 = 0x10de;

#[test]
fn every_variant_composes_validates_and_writes_spirv() {
    let Some(sources) = Sources::find() else {
        eprintln!("skipped: bevy_pbr-{BEVY} is not in the cargo registry");
        return;
    };
    let facts = DeviceFacts {
        features: Features::all(),
        downlevel: wgpu::DownlevelFlags::all(),
        instance_flags: wgpu::InstanceFlags::empty(),
        api_version: vk::API_VERSION_1_3,
        vendor: NVIDIA,
        storage_buffers: wgpu::Limits::default().max_storage_buffers_per_shader_stage,
        support: ShaderSupport { integer_dot_product: true, int8: true, storage_io16: true },
    };
    let builds = prepare_all(&sources, &facts, None);
    assert_eq!(builds.len(), VARIANTS.len() + 1, "the what-if row is missing");
    let failures: Vec<String> = builds
        .into_iter()
        .filter_map(|build| build.outcome.err().map(|error| format!("{} {}:{}: {error}", build.id, build.variant.file, build.variant.entry())))
        .collect();
    assert!(failures.is_empty(), "{} variants failed:\n{}", failures.len(), failures.join("\n\n"));
}
