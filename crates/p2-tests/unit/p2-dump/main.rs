use super::*;

#[test]
fn dump_core_u() {
    let Some(dir) = std::env::var_os("P2_GAME_DIR") else {
        eprintln!("P2_GAME_DIR unset, skipping");
        return;
    };
    let data = std::fs::read(Path::new(&dir).join("System/Core.u")).unwrap();
    let pkg = Package::parse(&data).unwrap();
    let mut out = Vec::new();
    dump(&pkg, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.starts_with("version 118 licensee 2"));
    assert!(!text.contains("<invalid>"));
}

#[test]
fn combiner_inputs_use_material_ancestry_and_ignore_diagnostic_suffixes() {
    let valid = ["mAtTyPeMoDiFiEr>TexPanner>FireTexture(alpha)", "ColorModifier>FadeColor", "TexCoordSource>IceTexture(masked)"];
    assert_eq!(combiner_retail(valid, MaskIs::Other, 0, 0), "ok");
    let nested = ["TexMatrix>WaveTexture", "MaterialSwitch>combiner", "-"];
    assert_eq!(combiner_retail(nested, MaskIs::None, 0, 1), "ok");
    for broken in ["Shader>Texture", "Unknown>Texture", "AnotherTexture", "ParticleMaterial"] {
        assert!(combiner_retail([broken, "VertexColor", "-"], MaskIs::None, 0, 1).starts_with("ERROR"));
    }
}
