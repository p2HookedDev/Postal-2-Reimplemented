#[path = "support/wesl_sources.rs"]
mod wesl_sources;

use std::borrow::Cow;
use std::collections::HashSet;
use std::path::Path;

use wesl::syntax::{ModulePath, PathOrigin};
use wesl_sources::{BEVY, Sources, options, ours};

const PROJECTOR: &str = "projector";
const BEFORE_BATCH_TWO: &str = "e4a32cfb";

const ENTRIES: &[(&str, &[&str])] = &[
    ("world_resolve", &[]),
    ("actor_light", &["ACTOR_SHADING"]),
    ("lightmapped", &["LIGHTMAP"]),
    ("mesh_light", &[]),
    ("terrain_layer", &["TERRAIN_LAYER"]),
    ("particle", &["P2_PARTICLE_LAMPS", "SKY_VIEW"]),
    ("actor_light", &["SKY_VIEW", "ACTOR_SHADING"]),
    ("sky_view", &[]),
    ("sky_vertex", &["SKY_VIEW"]),
    ("glow_vertex", &[]),
    ("glow_vertex", &["SKY_VIEW"]),
    ("mesh_light", &["GLOW_LIFT"]),
    ("mesh_light", &["GLOW_LIFT", "POOL_MIRROR"]),
    ("lightmapped", &["LIGHTMAP", "SKY_VIEW"]),
    ("lightmapped", &["LIGHTMAP", "VISIBILITY_RANGE_DITHER"]),
    ("mesh_light", &["SKY_VIEW"]),
    ("terrain", &["SKY_VIEW", "TERRAIN_INDICES"]),
    ("terrain_layer", &["TERRAIN_LAYER", "SKY_VIEW"]),
    ("lightmapped", &["LIGHTMAP", "RETAIL_LIGHT"]),
    ("lightmapped", &["LIGHTMAP", "SKY_VIEW", "RETAIL_LIGHT"]),
    ("mesh_light", &["RETAIL_LIGHT"]),
    ("mesh_light", &["VERTEX_COLORS", "RETAIL_LIGHT"]),
    ("terrain", &["RETAIL_LIGHT", "TERRAIN_INDICES"]),
    ("terrain_layer", &["TERRAIN_LAYER", "RETAIL_LIGHT"]),
    ("lightmapped", &["LIGHTMAP", "DEBUG_VIEWS"]),
    ("mesh_light", &["DEBUG_VIEWS"]),
    ("mesh_light", &["VERTEX_COLORS", "MAY_DISCARD"]),
    ("mesh_light", &["VERTEX_COLORS", "MAY_DISCARD", "DEBUG_VIEWS"]),
    ("terrain", &["DEBUG_VIEWS", "TERRAIN_INDICES"]),
    ("terrain_layer", &["TERRAIN_LAYER", "DEBUG_VIEWS"]),
    ("actor_light", &["DEBUG_VIEWS", "ACTOR_SHADING"]),
    ("blended", &["SKY_VIEW"]),
    ("mover_caster", &[]),
    ("mover_caster", &["CLIP_DISTANCES"]),
    ("actor_light", &["ACTOR_SHADING"]),
    ("actor_light", &["VISIBILITY_RANGE_DITHER", "ACTOR_SHADING"]),
    ("actor_light", &["POOL_MIRROR", "ACTOR_SHADING"]),
    ("actor_light", &["OVERLAY_ACTOR", "ACTOR_SHADING"]),
    ("actor_light", &["OVERLAY_ACTOR", "POOL_MIRROR", "ACTOR_SHADING"]),
    ("lightmapped", &["LIGHTMAP", "POOL_MIRROR"]),
    ("mesh_light", &["POOL_MIRROR"]),
    ("mesh_light", &["VERTEX_COLORS", "POOL_MIRROR"]),
    ("terrain", &["POOL_MIRROR", "TERRAIN_INDICES"]),
    ("terrain_layer", &["TERRAIN_LAYER", "POOL_MIRROR"]),
    ("blended", &["POOL_MIRROR"]),
    ("mesh_light", &["VISIBILITY_RANGE_DITHER"]),
    ("lightmapped", &[]),
    ("lightmapped", &["LIGHTMAP"]),
    ("mesh_light", &[]),
    ("terrain", &["TERRAIN_INDICES"]),
    ("terrain_layer", &["TERRAIN_LAYER"]),
    ("blended", &[]),
    ("blended", &["PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"]),
    ("lightmapped", &["PREMULTIPLY_ALPHA", "BLEND_MULTIPLY"]),
    ("lightmapped", &["P2_SEE_THROUGH"]),
    ("lightmapped", &["BLEND_ALPHA", "P2_SEE_THROUGH", "P2_BLEND_WRITES_DEPTH", "LIGHTMAP"]),
    ("lightmapped", &["CACHED_LAMPS"]),
    ("lightmapped", &["LIGHTMAP", "VERTEX_COLORS", "CACHED_LAMPS"]),
    ("mesh_light", &["P2_SEE_THROUGH"]),
    ("mesh_light", &["BLEND_ALPHA", "P2_SEE_THROUGH", "P2_BLEND_WRITES_DEPTH", "SKY_VIEW"]),
    ("mesh_light", &["P2_SEE_THROUGH", "SCREEN_PROBED", "CACHED_LAMPS"]),
    ("lightmapped", &["LIGHTMAP", "P2_SEE_THROUGH", "SCREEN_PROBED"]),
    ("lightmapped", &["P2_SEE_THROUGH", "GLASS_MIRROR", "VIEW_TRANSMISSION_TEXTURE"]),
    ("mesh_light", &["P2_SEE_THROUGH", "GLASS_MIRROR", "VIEW_TRANSMISSION_TEXTURE"]),
    ("mesh_light", &["PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA", "P2_SEE_THROUGH", "GLASS_MIRROR", "VIEW_TRANSMISSION_TEXTURE"]),
    ("particle", &["P2_PARTICLE_LAMPS"]),
    ("debris", &["TERRAIN_INDICES"]),
    ("debris", &["TERRAIN_INDICES", "SHADOW_FILTER_METHOD_GAUSSIAN"]),
    ("particle", &["P2_PARTICLE_LAMPS"]),
    ("particle", &["PARTICLE_MESH", "P2_PARTICLE_LAMPS"]),
    ("particle", &["P2_PARTICLE_LAMPS", "DEPTH_PREPASS"]),
    ("particle", &["P2_PARTICLE_LAMPS", "PARTICLE_PUFF_LIGHT"]),
    ("particle", &["P2_PARTICLE_LAMPS", "PARTICLE_LYING_LIGHT", "DEPTH_PREPASS"]),
    ("tone", &[]),
    ("sun_shafts", &[]),
    ("motion_blur", &[]),
    ("heat_haze", &[]),
    ("corona", &[]),
    ("reflections", &[]),
    ("bounce", &[]),
    ("bounce", &["QUAD_TAPS"]),
    ("gpu_particles", &["P2_PARTICLE_LAMPS"]),
    ("liquid_ribbon", &["P2_PARTICLE_LAMPS"]),
    ("liquid_drops", &["P2_PARTICLE_LAMPS"]),
    ("liquid_drops", &["P2_PARTICLE_LAMPS", "DEPTH_PREPASS"]),
    ("modern_bloom", &[]),
    ("liquid_layer", &[]),
    ("decal_bins", &[]),
    ("screen_ao", &["LAMP_PASS_BINDINGS"]),
    ("screen_header", &[]),
    ("sky_light", &[]),
    ("sun_screen", &["LAMP_PASS_BINDINGS"]),
    ("reflections_prepass", &["PREPASS_FRAGMENT", "NORMAL_PREPASS", "NORMAL_PREPASS_OR_DEFERRED_PREPASS"]),
    ("reflections_prepass", &["PREPASS_FRAGMENT", "NORMAL_PREPASS", "NORMAL_PREPASS_OR_DEFERRED_PREPASS", "ACTOR_SHADING"]),
    ("lightmapped", &["LIGHTMAP", "COMBINER_STAGES"]),
    ("lightmapped", &["CACHED_LAMPS", "SUBGROUP_LAMPS", "COMBINER_STAGES", "LAMP_CHART", "VERTEX_COLORS"]),
    ("mesh_light", &["COMBINER_STAGES", "SUBGROUP_LAMPS"]),
    ("terrain_layer", &["TERRAIN_LAYER", "COMBINER_STAGES"]),
    ("blended", &["COMBINER_STAGES"]),
    ("actor_light", &["ACTOR_SHADING", "COMBINER_STAGES"]),
    ("actor_light", &["OVERLAY_ACTOR", "ACTOR_SHADING", "COMBINER_STAGES", "SUBGROUP_LAMPS"]),
    ("lightmapped", &["SPECULAR_STAGES"]),
    ("mesh_light", &["SPECULAR_STAGES", "P2_SEE_THROUGH", "GLASS_MIRROR", "VIEW_TRANSMISSION_TEXTURE"]),
    ("lightmapped", &["LIGHTMAP", "SPECULAR_STAGES", "PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"]),
    ("mesh_light", &["SPECULAR_STAGES", "VERTEX_COLORS", "PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"]),
    ("terrain_layer", &["TERRAIN_LAYER", "SPECULAR_STAGES", "PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"]),
    ("blended", &["SPECULAR_STAGES", "PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"]),
    ("actor_light", &["ACTOR_SHADING", "SPECULAR_STAGES", "PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"]),
    ("actor_light", &["OVERLAY_ACTOR", "ACTOR_SHADING", "PREMULTIPLY_ALPHA", "BLEND_MULTIPLY", "P2_DARKEN"]),
    ("lightmapped", &["LIGHTMAP", "PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA", "P2_ADDITIVE", "P2_SEE_THROUGH", "GLASS_MIRROR", "VIEW_TRANSMISSION_TEXTURE"]),
    ("mesh_light", &["VERTEX_COLORS", "PREMULTIPLY_ALPHA", "BLEND_MULTIPLY", "P2_MODULATE", "COMBINER_STAGES"]),
    ("lightmapped", &["LIGHTMAP", "DEBUG_VIEWS"]),
    ("lightmapped", &["LIGHTMAP", "VERTEX_COLORS", "CACHED_LAMPS", "DEBUG_VIEWS", "SUBGROUP_LAMPS"]),
    ("mesh_light", &["VERTEX_COLORS", "DEBUG_VIEWS", "SUBGROUP_LAMPS"]),
];

struct Projector<'a> {
    sources: &'a Sources,
    source: Option<String>,
}

impl wesl::Resolver for Projector<'_> {
    fn resolve_source<'a>(&'a self, path: &ModulePath) -> Result<Cow<'a, str>, wesl::error::ResolveError> {
        match &self.source {
            Some(source) if matches!(path.origin, PathOrigin::Absolute) && path.components == ["p2_render", PROJECTOR] => Ok(Cow::Borrowed(source)),
            _ => self.sources.resolve_source(path),
        }
    }
}

struct Size {
    functions: usize,
    statements: usize,
    expressions: usize,
}

fn statements(block: &naga::Block, calls: &mut Vec<naga::Handle<naga::Function>>) -> usize {
    block
        .iter()
        .map(|statement| {
            1 + match statement {
                naga::Statement::Block(inner) => statements(inner, calls),
                naga::Statement::If { accept, reject, .. } => statements(accept, calls) + statements(reject, calls),
                naga::Statement::Switch { cases, .. } => cases.iter().map(|case| statements(&case.body, calls)).sum(),
                naga::Statement::Loop { body, continuing, .. } => statements(body, calls) + statements(continuing, calls),
                naga::Statement::Call { function, .. } => {
                    calls.push(*function);
                    0
                }
                _ => 0,
            }
        })
        .sum()
}

fn fragment_size(module: &naga::Module) -> Size {
    let entry = module.entry_points.iter().find(|entry| entry.stage == naga::ShaderStage::Fragment).expect("a fragment entry point");
    let mut calls = Vec::new();
    let mut size = Size { functions: 1, statements: statements(&entry.function.body, &mut calls), expressions: entry.function.expressions.len() };
    let mut seen = HashSet::new();
    while let Some(handle) = calls.pop() {
        if seen.insert(handle) {
            let function = &module.functions[handle];
            size.functions += 1;
            size.statements += statements(&function.body, &mut calls);
            size.expressions += function.expressions.len();
        }
    }
    size
}

#[test]
fn every_stage_attribute_sits_on_its_function() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/shaders");
    let mut stray = Vec::new();
    for path in std::fs::read_dir(&folder).expect("the shader folder is read").map(|entry| entry.expect("an entry").path()) {
        let Ok(source) = std::fs::read_to_string(&path) else { continue };
        for stage in ["@fragment", "@vertex", "@compute"] {
            for (at, _) in source.match_indices(stage) {
                let mut rest = source[at + stage.len()..].trim_start();
                while let Some(attribute) = rest.strip_prefix('@') {
                    let name_end = attribute.find(|c: char| !(c.is_alphanumeric() || c == '_')).unwrap_or(attribute.len());
                    let after = &attribute[name_end..];
                    rest = after.strip_prefix('(').map_or(after, |inside| inside.split_once(')').map_or("", |(_, tail)| tail)).trim_start();
                }
                if !rest.starts_with("fn ") {
                    stray.push(format!("{} at byte {at}: {stage}", path.display()));
                }
            }
        }
    }
    assert!(stray.is_empty(), "a stage attribute not on a function:\n{}", stray.join("\n"));
}
fn checks_alpha_before_lighting(module: &naga::Module) -> bool {
    use wesl::{Mangler, mangler::EscapeMangler};
    let layers = ours("layer_bindings");
    let base = EscapeMangler.mangle(&layers, "combined_base");
    let cutoff = EscapeMangler.mangle(&layers, "test_blend_alpha");
    let clusters = EscapeMangler.mangle(&ours("decal_walk"), "cluster_ranges");
    let expected = [base.as_str(), cutoff.as_str(), clusters.as_str()];
    let fragment = module.entry_points.iter().find(|entry| entry.stage == naga::ShaderStage::Fragment).unwrap();
    fragment.function.body.iter().filter_map(|statement| {
        let naga::Statement::Call { function, .. } = statement else { return None };
        module.functions[*function].name.as_deref().filter(|name| expected.contains(name))
    }).eq(expected)
}

#[test]
fn rejected_alpha_discards_but_clear_colour_can_still_write_depth() {
    use naga::Statement;
    use wesl::{Mangler, mangler::EscapeMangler};

    let Some(sources) = Sources::find() else { return };
    let clear = EscapeMangler.mangle(&ours("layer_bindings"), "clear_texel");
    let cutoff = EscapeMangler.mangle(&ours("layer_bindings"), "test_blend_alpha");
    for entry in ["lightmapped", "mesh_light"] {
        for write in [false, true] {
            let mut defs = vec!["BLEND_ALPHA", "P2_SEE_THROUGH"];
            if write {
                defs.push("P2_BLEND_WRITES_DEPTH");
            }
            let wgsl = wesl::compile(&ours(entry), &options(&[], &defs), &sources).unwrap().to_string();
            let module = naga::front::wgsl::parse_str(&wgsl).unwrap();
            let fragment = &module.entry_points.iter().find(|e| e.stage == naga::ShaderStage::Fragment).unwrap().function;
            let mut body = fragment.body.iter();
            let called = |f: naga::Handle<naga::Function>| module.functions[f].name.as_deref();
            assert!(body.any(|s| matches!(s, Statement::Call { function, .. } if called(*function) == Some(&cutoff))));
            let zero = body.find_map(|s| match s {
                Statement::Call { function, result, .. } if called(*function) == Some(&clear) => *result,
                _ => None,
            }).unwrap();
            let branch = body.find_map(|s| match s {
                Statement::If { condition, accept, .. } if *condition == zero => Some(accept),
                _ => None,
            }).unwrap();
            assert_eq!(branch.iter().any(|s| matches!(s, Statement::Kill)), !write, "{entry} {defs:?}");
            assert_eq!(branch.iter().any(|s| matches!(s, Statement::Return { value: Some(_) })), write, "{entry} {defs:?}");
        }
    }
}

#[test]
fn foreground_materials_use_their_depth_probe_for_screen_shading() {
    use naga::{Expression, Statement};
    use wesl::{Mangler, mangler::EscapeMangler};

    let Some(sources) = Sources::find() else { return };
    let features = ["BINDLESS", "DEPTH_PREPASS", "NORMAL_PREPASS"];
    let reads = ours("screen_reads");
    let surface = ours("surface");
    let name = |module, item| EscapeMangler.mangle(module, item);
    for (entry, defs, callers) in [
        ("mesh_light", &["P2_SEE_THROUGH", "SCREEN_SUN", "SCREEN_PROBED"][..], &["modern_seen"][..]),
        ("lightmapped", &["LIGHTMAP", "PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"], &["modern_seen"]),
        ("actor_light", &["ACTOR_SHADING", "OVERLAY_ACTOR"], &["modern_seen", "material_screen_ao"]),
    ] {
        let wgsl = wesl::compile(&ours(entry), &options(&features, defs), &sources).unwrap().to_string();
        let module = naga::front::wgsl::parse_str(&wgsl).unwrap();
        let find = |name: String| module.functions.iter().find(|(_, f)| f.name.as_deref() == Some(&name)).unwrap().0;
        let probe = find(name(&reads, "on_screen_surface"));
        let ao = find(name(&reads, "screen_ao"));
        let loads = module.functions[probe].expressions.iter().filter(|(_, expr)| matches!(expr, Expression::ImageLoad { .. })).count();
        assert_eq!(loads, 1, "{entry} must check the depth at this pixel");
        for caller in callers {
            let f = &module.functions[find(name(&surface, caller))];
            let checks = f.body.iter().filter_map(|s| match s {
                Statement::Call { function, result, .. } if *function == probe => *result,
                _ => None,
            }).collect::<Vec<_>>();
            assert_eq!(checks.len(), 1, "{entry} {caller}");
            assert!(f.body.iter().any(|s| matches!(s,
                Statement::Call { function, arguments, .. } if *function == ao && arguments.contains(&checks[0])
            )), "{entry} {caller} must pass the depth match to the AO read");
        }
    }
}

#[test]
fn staged_cutouts_sample_the_combiner_in_the_depth_and_normal_passes() {
    use naga::valid::{Capabilities, GlobalUse, ValidationFlags, Validator};

    let Some(sources) = Sources::find() else { return };
    let variants: &[&[&str]] = &[
        &[],
        &["LIGHTMAP", "LAMP_CHART"],
        &["PREPASS_FRAGMENT", "NORMAL_PREPASS", "NORMAL_PREPASS_OR_DEFERRED_PREPASS", "LIGHTMAP", "LAMP_CHART"],
        &["PREPASS_FRAGMENT", "NORMAL_PREPASS", "NORMAL_PREPASS_OR_DEFERRED_PREPASS"],
        &["PREPASS_FRAGMENT", "NORMAL_PREPASS", "NORMAL_PREPASS_OR_DEFERRED_PREPASS", "ACTOR_SHADING"],
        &["PREPASS_FRAGMENT", "MOTION_VECTOR_PREPASS", "ACTOR_SHADING"],
        &["PREPASS_FRAGMENT", "UNCLIPPED_DEPTH_ORTHO_EMULATION", "VISIBILITY_RANGE_DITHER"],
    ];
    for defs in variants {
        for bindless in [false, true] {
            let mut features = vec!["PREPASS_PIPELINE", "MAY_DISCARD", "COMBINER_STAGES"];
            let mut flags = ValidationFlags::all();
            if bindless {
                features.push("BINDLESS");
                flags.remove(ValidationFlags::BINDINGS);
            }
            let mut config = options(&features, defs);
            if defs.is_empty() {
                config.features.flags.remove("VERTEX_COLORS");
                config.features.flags.remove("VERTEX_UVS_B");
            }
            let wgsl = wesl::compile(&ours("reflections_prepass"), &config, &sources)
                .unwrap_or_else(|e| panic!("{defs:?} {features:?}: {}", e.diagnostic().render_plain())).to_string();
            let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
            let info = Validator::new(flags, Capabilities::all()).validate(&module).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
            let entry = info.get_entry_point(0);
            assert!(entry.may_kill, "the pass must be able to discard transparent texels");
            let stage_binding = if bindless { 108 } else { 111 };
            assert!(module.global_variables.iter().any(|(handle, var)| {
                var.binding.as_ref().is_some_and(|b| b.group == 3 && b.binding == stage_binding) && entry[handle].contains(GlobalUse::READ)
            }), "{defs:?} {features:?} must sample staged alpha");
        }
    }
}

#[test]
fn reflections_check_visible_depth_in_both_stages_and_march_to_the_visible_surface() {
    use naga::valid::{Capabilities, GlobalUse, ValidationFlags, Validator};

    let Some(sources) = Sources::find() else { return };
    let shader = ours("reflections");
    let wgsl = wesl::compile(&shader, &options(&[], &[]), &sources).unwrap().to_string();
    let module = naga::front::wgsl::parse_str(&wgsl).unwrap();
    let info = Validator::new(ValidationFlags::all(), Capabilities::all()).validate(&module).unwrap();
    let texture = |binding| {
        let (handle, var) = module.global_variables.iter().find(|(_, var)| var.binding.as_ref().is_some_and(|b| b.binding == binding)).unwrap();
        assert!(matches!(module.types[var.ty].inner, naga::TypeInner::Image { class: naga::ImageClass::Depth { multi: false }, .. }));
        handle
    };
    let prepass = texture(2);
    let visible = texture(5);
    assert_eq!(module.entry_points.len(), 2);
    for (index, entry) in module.entry_points.iter().enumerate() {
        let uses = info.get_entry_point(index);
        assert!(uses[prepass].contains(GlobalUse::READ) && uses[visible].contains(GlobalUse::READ), "{}", entry.name);
    }
    let function = |name| module.functions.iter().find(|(_, f)| f.name.as_deref() == Some(name)).unwrap().0;
    let spot = &info[function("spot_at")];
    assert!(spot[prepass].contains(GlobalUse::READ) && spot[visible].contains(GlobalUse::READ));
    let march = &info[function("march")];
    assert!(march[visible].contains(GlobalUse::READ) && !march[prepass].contains(GlobalUse::READ));
}

#[test]
fn engine_shaders_compose_and_validate() {
    let Some(sources) = Sources::find() else {
        eprintln!("skipped: bevy_pbr-{BEVY} not in the cargo registry");
        return;
    };
    let feature_sets: [&[&str]; 9] = [
        &[],
        &["BINDLESS"],
        &["LIGHTMAP"],
        &["BINDLESS", "LIGHTMAP", "MULTIPLE_LIGHTMAPS_IN_ARRAY"],
        &["DEPTH_PREPASS", "NORMAL_PREPASS", "SCREEN_SPACE_AMBIENT_OCCLUSION", "CONTACT_SHADOWS"],
        &["BINDLESS", "DEPTH_PREPASS", "NORMAL_PREPASS", "SCREEN_SPACE_AMBIENT_OCCLUSION", "CONTACT_SHADOWS"],
        &["BINDLESS", "DEPTH_PREPASS", "NORMAL_PREPASS", "SCREEN_SPACE_AMBIENT_OCCLUSION", "CONTACT_SHADOWS", "SCREEN_SUN"],
        &["CLUSTERED_DECALS_ARE_USABLE"],
        &["CLUSTERED_DECALS_ARE_USABLE", "HALF_FLOATS"],
    ];
    let mut failures = Vec::new();
    let blends: [&[&str]; 5] = [
        &["PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA", "P2_ADDITIVE"],
        &["PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA", "P2_BRIGHTEN"],
        &["PREMULTIPLY_ALPHA", "BLEND_MULTIPLY", "P2_DARKEN"],
        &["PREMULTIPLY_ALPHA", "BLEND_MULTIPLY", "P2_MODULATE"],
        &["BLEND_ALPHA", "P2_ALPHA_MODULATE"],
    ];
    let materials = ["lightmapped", "mesh_light", "blended", "actor_light"];
    let special = materials.into_iter().flat_map(|entry| blends.into_iter().map(move |defs| (entry, defs)));
    for (entry, defs) in ENTRIES.iter().copied().chain(special) {
        for features in feature_sets {
            let main = ours(entry);
            let wgsl = match wesl::compile(&main, &options(features, defs), &sources) {
                Ok(compiled) => compiled.to_string(),
                Err(error) => {
                    failures.push(format!("{entry} {defs:?} {features:?}: compose: {}", error.diagnostic().render_plain()));
                    continue;
                }
            };
            let module = match naga::front::wgsl::parse_str(&wgsl) {
                Ok(module) => module,
                Err(error) => {
                    failures.push(format!("{entry} {defs:?} {features:?}: parse: {}", error.emit_to_string(&wgsl)));
                    continue;
                }
            };
            if matches!(entry, "blended" | "actor_light" | "mesh_light" | "lightmapped") && !checks_alpha_before_lighting(&module) {
                failures.push(format!("{entry} {defs:?} {features:?} must test the combined alpha before lighting"));
            }
            let mut flags = naga::valid::ValidationFlags::all();
            if features.contains(&"BINDLESS") {
                flags.remove(naga::valid::ValidationFlags::BINDINGS);
            }
            let mut validator = naga::valid::Validator::new(flags, naga::valid::Capabilities::all());
            if let Err(error) = validator.validate(&module) {
                failures.push(format!("{entry} {defs:?} {features:?}: validate: {}", error.emit_to_string(&wgsl)));
            }
        }
    }
    assert!(failures.is_empty(), "{} shader failures:\n{}", failures.len(), failures.join("\n\n"));
}

#[test]
#[ignore = "prints sizes; run with --ignored --nocapture"]
fn world_fragment_sizes() {
    let Some(sources) = Sources::find() else {
        eprintln!("skipped: bevy_pbr-{BEVY} not in the cargo registry");
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let shown = std::process::Command::new("git").arg("show").arg(format!("{BEFORE_BATCH_TWO}:assets/shaders/{PROJECTOR}.wesl")).current_dir(&root).output().expect("git runs");
    assert!(shown.status.success(), "{}", String::from_utf8_lossy(&shown.stderr));
    let projectors = [Projector { sources: &sources, source: None }, Projector { sources: &sources, source: Some(String::from_utf8(shown.stdout).expect("utf-8")) }];
    let pipelines: [(&str, &[&str]); 4] = [("lightmapped", &["LIGHTMAP"]), ("mesh_light", &[]), ("terrain", &["TERRAIN_INDICES"]), ("terrain_layer", &["TERRAIN_LAYER"])];
    let lights: [&[&str]; 2] = [&[], &["RETAIL_LIGHT"]];
    let features = ["CLUSTERED_DECALS_ARE_USABLE"];
    eprintln!("fragment entry and the functions it reaches: functions / statements / expressions");
    for (entry, defs) in pipelines {
        for light in lights {
            let defs: Vec<&str> = defs.iter().chain(light).copied().collect();
            let sizes: Vec<String> = projectors
                .iter()
                .map(|projector| {
                    let main = ours(entry);
                    let wgsl = match wesl::compile(&main, &options(&features, &defs), projector) {
                        Ok(wgsl) => wgsl.to_string(),
                        Err(_) if projector.source.is_some() => return "no longer fits these shaders".to_owned(),
                        Err(error) => panic!("{entry} {defs:?}: {}", error.diagnostic().render_plain()),
                    };
                    let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|error| panic!("{entry} {defs:?}: {}", error.emit_to_string(&wgsl)));
                    let size = fragment_size(&module);
                    format!("{} / {} / {}", size.functions, size.statements, size.expressions)
                })
                .collect();
            eprintln!("{entry} {defs:?}: HEAD {} | projector at {BEFORE_BATCH_TWO} {}", sizes[0], sizes[1]);
        }
    }
}
