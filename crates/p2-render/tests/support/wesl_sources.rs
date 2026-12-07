use std::borrow::Cow;
use std::path::{Path, PathBuf};

use wesl::syntax::{ModulePath, PathOrigin};
use wesl::{CompileOptions, Feature};

pub(crate) const BEVY: &str = "0.20.0";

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

pub(crate) struct Sources {
    registry: PathBuf,
    vendor: PathBuf,
    pub(crate) ours: PathBuf,
}

impl Sources {
    pub(crate) fn find() -> Option<Self> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        Some(Self { registry: registry()?, vendor: root.join("vendor"), ours: root.join("assets/shaders") })
    }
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

pub(crate) fn ours(entry: &str) -> ModulePath {
    let mut components = vec!["p2_render".to_string()];
    components.extend(entry.split('/').map(str::to_string));
    ModulePath { origin: PathOrigin::Absolute, components }
}

pub(crate) fn options(extra: &[&str], entry: &[&str]) -> CompileOptions {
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
