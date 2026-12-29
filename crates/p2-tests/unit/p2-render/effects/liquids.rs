use super::*;
use crate::gpu::shaders::shader_const;

#[test]
fn the_shader_knows_the_puke_splat_tag() {
    let projector = crate::gpu::shaders::DECAL_SHADERS;
    let low = shader_const(projector, "PROJECTOR") as u32 | shader_const(projector, "FB_LIQUID") as u32;
    let bit = shader_const(projector, "PUKE_SPLAT") as u32;
    assert_eq!(PUKE_SPLAT_TAG, low | bit);
}

#[test]
fn the_pool_shader_reads_every_kind_by_its_byte() {
    let projector = crate::gpu::shaders::DECAL_SHADERS;
    let kinds = [
        ("POOL_GAS", FluidType::Gas),
        ("POOL_URINE", FluidType::Urine),
        ("POOL_BLOOD", FluidType::Blood),
        ("POOL_PUKE", FluidType::Puke),
        ("POOL_BLOODY_PUKE", FluidType::BloodyPuke),
        ("POOL_BLOODY_URINE", FluidType::BloodyUrine),
        ("POOL_NAPALM", FluidType::Napalm),
    ];
    for (name, kind) in kinds {
        assert_eq!(shader_const(projector, name), f64::from(kind as u8), "{name}");
    }
    let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
    for name in ["BLOODY_PUKE_SHARE", "BLOODY_URINE_SHARE"] {
        let share = shader_const(projector, &format!("POOL_{name}"));
        assert!((0.0..1.0).contains(&share), "{name} is a share");
        assert_eq!(share, shader_const(layer, name), "{name} is drawn as the layer keeps it");
    }
}

#[test]
fn the_riser_run_spills_where_the_layer_spills() {
    let projector = crate::gpu::shaders::DECAL_SHADERS;
    let layer = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_layer.wesl"));
    for name in ["CLIFF_UU", "SPILL_TEXELS"] {
        assert_eq!(shader_const(projector, &format!("POOL_{name}")), shader_const(layer, name), "{name}");
    }
    assert_eq!(shader_const(layer, "HOLD_BAND") as f32, world::HOLD_BAND);
}
