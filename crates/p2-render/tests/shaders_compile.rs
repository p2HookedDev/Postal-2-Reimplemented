use std::borrow::Cow;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use wesl::syntax::{ModulePath, PathOrigin};
use wesl::{CompileOptions, Feature};

const BEVY: &str = "0.20.0";
const PROJECTOR: &str = "projector";
const BEFORE_BATCH_TWO: &str = "e4a32cfb";

const ENTRIES: [(&str, &[&str]); 80] = [
    ("particle", &["P2_PARTICLE_LEVELS", "SKY_VIEW"]),
    ("actor_light", &["SKY_VIEW"]),
    ("sun_levels", &[]),
    ("sky_view", &[]),
    ("sky_vertex", &["SKY_VIEW"]),
    ("glow_vertex", &[]),
    ("glow_vertex", &["SKY_VIEW"]),
    ("mesh_light", &["GLOW_LIFT"]),
    ("mesh_light", &["GLOW_LIFT", "POOL_MIRROR"]),
    ("lightmapped", &["LIGHTMAP", "SKY_VIEW"]),
    ("lightmapped", &["LIGHTMAP", "VISIBILITY_RANGE_DITHER"]),
    ("mesh_light", &["SKY_VIEW"]),
    ("terrain", &["SKY_VIEW"]),
    ("terrain_layer", &["TERRAIN_LAYER", "SKY_VIEW"]),
    ("lightmapped", &["LIGHTMAP", "RETAIL_LIGHT"]),
    ("lightmapped", &["LIGHTMAP", "SKY_VIEW", "RETAIL_LIGHT"]),
    ("mesh_light", &["RETAIL_LIGHT"]),
    ("mesh_light", &["VERTEX_COLORS", "RETAIL_LIGHT"]),
    ("terrain", &["RETAIL_LIGHT"]),
    ("terrain_layer", &["TERRAIN_LAYER", "RETAIL_LIGHT"]),
    ("blended", &["SKY_VIEW"]),
    ("level_caster", &[]),
    ("mover_caster", &[]),
    ("actor_light", &[]),
    ("actor_light", &["VISIBILITY_RANGE_DITHER"]),
    ("actor_light", &["POOL_MIRROR"]),
    ("lightmapped", &["LIGHTMAP", "POOL_MIRROR"]),
    ("mesh_light", &["POOL_MIRROR"]),
    ("mesh_light", &["VERTEX_COLORS", "POOL_MIRROR"]),
    ("terrain", &["POOL_MIRROR"]),
    ("terrain_layer", &["TERRAIN_LAYER", "POOL_MIRROR"]),
    ("blended", &["POOL_MIRROR"]),
    ("mesh_light", &["VISIBILITY_RANGE_DITHER"]),
    ("lightmapped", &[]),
    ("lightmapped", &["LIGHTMAP"]),
    ("mesh_light", &[]),
    ("terrain", &[]),
    ("terrain_layer", &["TERRAIN_LAYER"]),
    ("blended", &[]),
    ("blended", &["PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA"]),
    ("lightmapped", &["PREMULTIPLY_ALPHA", "BLEND_MULTIPLY"]),
    ("lightmapped", &["P2_SEE_THROUGH"]),
    ("lightmapped", &["CACHED_LAMPS"]),
    ("lightmapped", &["LIGHTMAP", "VERTEX_COLORS", "CACHED_LAMPS"]),
    ("mesh_light", &["P2_SEE_THROUGH"]),
    ("lightmapped", &["P2_SEE_THROUGH", "GLASS_MIRROR", "VIEW_TRANSMISSION_TEXTURE"]),
    ("mesh_light", &["P2_SEE_THROUGH", "GLASS_MIRROR", "VIEW_TRANSMISSION_TEXTURE"]),
    ("mesh_light", &["PREMULTIPLY_ALPHA", "BLEND_PREMULTIPLIED_ALPHA", "P2_SEE_THROUGH", "GLASS_MIRROR", "VIEW_TRANSMISSION_TEXTURE"]),
    ("particle", &["P2_PARTICLE_LEVELS"]),
    ("debris", &[]),
    ("debris", &["SHADOW_FILTER_METHOD_GAUSSIAN"]),
    ("particle", &["P2_PARTICLE_LEVELS"]),
    ("particle", &["PARTICLE_MESH", "P2_PARTICLE_LEVELS"]),
    ("tone", &[]),
    ("sun_shafts", &[]),
    ("motion_blur", &[]),
    ("corona", &[]),
    ("reflections", &[]),
    ("lamp_fog", &[]),
    ("bounce", &[]),
    ("fire_volume", &[]),
    ("gpu_particles", &["P2_PARTICLE_LEVELS"]),
    ("gpu_particles", &["P2_PARTICLE_LEVELS", "SHADOW_FILTER_METHOD_HARDWARE_2X2"]),
    ("gpu_particles", &["P2_PARTICLE_LEVELS", "SHADOW_FILTER_METHOD_GAUSSIAN"]),
    ("liquid_ribbon", &["P2_PARTICLE_LEVELS"]),
    ("liquid_drops", &["P2_PARTICLE_LEVELS"]),
    ("liquid_drops", &["P2_PARTICLE_LEVELS", "DEPTH_PREPASS"]),
    ("modern_bloom", &[]),
    ("liquid_layer", &[]),
    ("decal_bins", &[]),
    ("screen_ao", &[]),
    ("sky_light", &[]),
    ("lamp_mask", &["LAMP_MASK_PASS", "DEPTH_PREPASS", "SHADOW_FILTER_METHOD_HARDWARE_2X2"]),
    ("lamp_mask", &["LAMP_MASK_PASS", "DEPTH_PREPASS", "SHADOW_FILTER_METHOD_GAUSSIAN", "CONTACT_SHADOWS"]),
    ("lamp_mask", &["LAMP_MASK_PASS", "DEPTH_PREPASS", "SHADOW_FILTER_METHOD_GAUSSIAN", "SHADOW_SOFT"]),
    ("lamp_mask", &["LAMP_MASK_PASS", "DEPTH_PREPASS", "SHADOW_FILTER_METHOD_GAUSSIAN", "SHADOW_SOFTER"]),
    ("lamp_mask", &["LAMP_MASK_PASS", "DEPTH_PREPASS", "SHADOW_FILTER_METHOD_GAUSSIAN", "SHADOW_CONTACT_HARDENING", "CONTACT_SHADOWS"]),
    ("lamp_visibility", &["LAMP_MASK_PASS", "SHADOW_FILTER_METHOD_HARDWARE_2X2"]),
    ("reflections_prepass", &["PREPASS_FRAGMENT", "NORMAL_PREPASS", "NORMAL_PREPASS_OR_DEFERRED_PREPASS"]),
    ("reflections_prepass", &["PREPASS_FRAGMENT", "NORMAL_PREPASS", "NORMAL_PREPASS_OR_DEFERRED_PREPASS", "ACTOR_SHADING"]),
];

const CONSTANTS: &str = "const MATERIAL_BIND_GROUP = 3;
const MAX_CASCADES_PER_LIGHT = 4;
const MAX_DIRECTIONAL_LIGHTS = 10;
const MAX_RECT_LIGHTS = 8;
const PER_OBJECT_BUFFER_BATCH_SIZE = 128;
const SAMPLES_PER_SLICE_SIDE = 3;
const SLICE_COUNT = 4;
const SORTED_FRAGMENT_MAX_COUNT = 8;
const SCREEN_SPACE_SPECULAR_TRANSMISSION_BLUR_TAPS = 8;
const TONEMAPPING_LUT_TEXTURE_BINDING_INDEX = 20;
const TONEMAPPING_LUT_SAMPLER_BINDING_INDEX = 21;
const AVAILABLE_STORAGE_BUFFER_BINDINGS = 8;
";

fn registry() -> Option<PathBuf> {
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| std::env::var_os("USERPROFILE").map(|home| Path::new(&home).join(".cargo")))?;
    let sources = std::fs::read_dir(home.join("registry").join("src")).ok()?;
    sources.flatten().map(|entry| entry.path()).find(|index| index.join(format!("bevy_pbr-{BEVY}")).is_dir())
}

struct Sources {
    registry: PathBuf,
    vendor: PathBuf,
    ours: PathBuf,
}

impl wesl::Resolver for Sources {
    fn resolve_source<'a>(&'a self, path: &ModulePath) -> Result<Cow<'a, str>, wesl::error::ResolveError> {
        let missing = |why: &str| wesl::error::ResolveError::ModuleNotFound(path.clone(), why.to_string());
        let file = match &path.origin {
            PathOrigin::Package(package) => {
                let package = package.rsplit('/').next().unwrap_or(package);
                if package == "constants" && path.components.is_empty() {
                    return Ok(Cow::Borrowed(CONSTANTS));
                }
                // A crate patched from vendor/ is never fetched into the registry.
                let vendored = self.vendor.join(package).join("src");
                let root = if vendored.is_dir() { vendored } else { self.registry.join(format!("{package}-{BEVY}")).join("src") };
                root.join(path.components.join("/"))
            }
            PathOrigin::Absolute => match path.components.split_first() {
                Some((first, rest)) if first == "p2_render" => self.ours.join(rest.join("/")),
                _ => return Err(missing("not ours")),
            },
            _ => return Err(missing("relative path")),
        };
        std::fs::read_to_string(file.with_extension("wesl")).map(Cow::Owned).map_err(|error| missing(&error.to_string()))
    }
}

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

fn options(extra: &[&str], entry: &[&str]) -> CompileOptions {
    let mut options = CompileOptions { imports: true, condcomp: true, visibility: false, ..Default::default() };
    let base = [
        "VERTEX_POSITIONS",
        "VERTEX_NORMALS",
        "VERTEX_UVS",
        "VERTEX_UVS_A",
        "VERTEX_UVS_B",
        "VERTEX_COLORS",
        "VERTEX_OUTPUT_INSTANCE_INDEX",
        "PER_OBJECT_BUFFER_BATCH_SIZE",
        "MAX_CASCADES_PER_LIGHT",
        "MAX_DIRECTIONAL_LIGHTS",
        "MAX_RECT_LIGHTS",
        "AVAILABLE_STORAGE_BUFFER_BINDINGS",
        "CLUSTERED_FORWARD_DEBUG_Z_SLICES",
        "SIXTEEN_BYTE_ALIGNMENT",
        "DISTANCE_FOG",
        "PBR_SPECULAR_TEXTURES_SUPPORTED",
    ];
    for name in base.iter().chain(extra).chain(entry) {
        options.features.flags.insert((*name).to_string(), Feature::Enable);
    }
    options
}

#[test]
fn the_suns_soft_edge_keeps_its_accepted_width() {
    assert!(include_str!("../../../assets/shaders/sun_shadow.wesl").contains("const SOFT_EDGE_UNITS: f32 = 1.5;"));
}

#[test]
fn engine_shaders_compose_and_validate() {
    let Some(registry) = registry() else {
        eprintln!("skipped: bevy_pbr-{BEVY} not in the cargo registry");
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sources = Sources { registry, vendor: root.join("vendor"), ours: root.join("assets/shaders") };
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
    for (entry, defs) in ENTRIES {
        for features in feature_sets {
            let mut components = vec!["p2_render".to_string()];
            components.extend(entry.split('/').map(str::to_string));
            let main = ModulePath { origin: PathOrigin::Absolute, components };
            let wgsl = match wesl::compile(&main, &options(features, defs), &sources) {
                Ok(compiled) => compiled.to_string(),
                Err(error) => {
                    failures.push(format!("{entry} {features:?}: compose: {}", error.diagnostic().render_plain()));
                    continue;
                }
            };
            let module = match naga::front::wgsl::parse_str(&wgsl) {
                Ok(module) => module,
                Err(error) => {
                    failures.push(format!("{entry} {features:?}: parse: {}", error.emit_to_string(&wgsl)));
                    continue;
                }
            };
            let mut flags = naga::valid::ValidationFlags::all();
            if features.contains(&"BINDLESS") {
                flags.remove(naga::valid::ValidationFlags::BINDINGS);
            }
            let mut validator = naga::valid::Validator::new(flags, naga::valid::Capabilities::all());
            if let Err(error) = validator.validate(&module) {
                failures.push(format!("{entry} {features:?}: validate: {}", error.emit_to_string(&wgsl)));
            }
        }
    }
    assert!(failures.is_empty(), "{} shader failures:\n{}", failures.len(), failures.join("\n\n"));
}

#[test]
#[ignore = "prints sizes; run with --ignored --nocapture"]
fn world_fragment_sizes() {
    let Some(registry) = registry() else {
        eprintln!("skipped: bevy_pbr-{BEVY} not in the cargo registry");
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let sources = Sources { registry, vendor: root.join("vendor"), ours: root.join("assets/shaders") };
    let shown = std::process::Command::new("git").arg("show").arg(format!("{BEFORE_BATCH_TWO}:assets/shaders/{PROJECTOR}.wesl")).current_dir(&root).output().expect("git runs");
    assert!(shown.status.success(), "{}", String::from_utf8_lossy(&shown.stderr));
    let projectors = [Projector { sources: &sources, source: None }, Projector { sources: &sources, source: Some(String::from_utf8(shown.stdout).expect("utf-8")) }];
    let pipelines: [(&str, &[&str]); 4] = [("lightmapped", &["LIGHTMAP"]), ("mesh_light", &[]), ("terrain", &[]), ("terrain_layer", &["TERRAIN_LAYER"])];
    let lights: [&[&str]; 2] = [&[], &["RETAIL_LIGHT"]];
    let features = ["CLUSTERED_DECALS_ARE_USABLE"];
    eprintln!("fragment entry and the functions it reaches: functions / statements / expressions");
    for (entry, defs) in pipelines {
        for light in lights {
            let defs: Vec<&str> = defs.iter().chain(light).copied().collect();
            let sizes: Vec<String> = projectors
                .iter()
                .map(|projector| {
                    let main = ModulePath { origin: PathOrigin::Absolute, components: vec!["p2_render".to_string(), entry.to_string()] };
                    let wgsl = wesl::compile(&main, &options(&features, &defs), projector).unwrap_or_else(|error| panic!("{entry} {defs:?}: {}", error.diagnostic().render_plain())).to_string();
                    let module = naga::front::wgsl::parse_str(&wgsl).unwrap_or_else(|error| panic!("{entry} {defs:?}: {}", error.emit_to_string(&wgsl)));
                    let size = fragment_size(&module);
                    format!("{} / {} / {}", size.functions, size.statements, size.expressions)
                })
                .collect();
            eprintln!("{entry} {defs:?}: HEAD {} | projector at {BEFORE_BATCH_TWO} {}", sizes[0], sizes[1]);
        }
    }
}
