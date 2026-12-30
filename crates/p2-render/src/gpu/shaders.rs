use bevy::app::{App, Plugin};
use bevy::asset::uuid::Uuid;
use bevy::asset::{AssetApp, Assets, Handle};
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef};
use bevy::pbr::{Material, MaterialPlugin, MeshPipelineKey};
use bevy::render::RenderApp;
use bevy::render::render_resource::{BlendComponent, BlendFactor, BlendOperation, BlendState, CompareFunction, PolygonMode, RenderPipelineDescriptor};
use bevy::render::renderer::RenderDevice;
use bevy::render::settings::WgpuFeatures;
use bevy::shader::{Shader, ShaderDefVal, ValidateShader};
use p2_assets::FrameBufferBlending;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::lighting::lamps::count_tracked;
use crate::post::reflections::{CLASS_PREPASS_SHADER, LayersHeld, write_class_in_prepass};
use crate::world::shader_layers::{PassState, ShaderLayers, StageRole};

static WIRE_FILL: AtomicBool = AtomicBool::new(false);

fn beside_exe(folder: &str, in_repo: &str) -> PathBuf {
    let beside = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join(folder)));
    beside.filter(|dir| dir.is_dir()).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(in_repo))
}

const SHADERS_FOLDER: &str = "assets/shaders";
static SHADER_DIR: LazyLock<PathBuf> = LazyLock::new(|| beside_exe(SHADERS_FOLDER, SHADERS_FOLDER));

pub(crate) const fn shader_handle(name: &str) -> Handle<Shader> {
    let (bytes, mut hash, mut i) = (name.as_bytes(), 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128, 0);
    while i < bytes.len() {
        hash = (hash ^ bytes[i] as u128).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b);
        i += 1;
    }
    Handle::Uuid(Uuid::from_u128(hash), PhantomData)
}

fn shader_file(name: &str) -> Shader {
    let file = SHADER_DIR.join(name);
    let source = std::fs::read_to_string(&file).unwrap_or_else(|error| {
        bevy::log::error!("shader {}: {error}", file.display());
        String::new()
    });
    let path = format!("p2_render/{name}");
    let mut shader = if name.ends_with(".wgsl") { Shader::from_wgsl(source, path) } else { Shader::from_wesl(source, path) };
    // Unchecked, an index past a buffer's end reads stray memory, and a loop counted by it can hang the GPU.
    shader.validate_shader = ValidateShader::Enabled;
    shader
}

pub(crate) fn add_shaders<'a>(app: &mut App, names: impl IntoIterator<Item = &'a str>) {
    let mut assets = app.world_mut().resource_mut::<Assets<Shader>>();
    for name in names {
        if let Err(error) = assets.insert(shader_handle(name).id(), shader_file(name)) {
            bevy::log::error!("shader {name}: {error}");
        }
    }
}

const PROJECTOR_FILE: &str = "projector.wesl";
const SKY_VERTEX_FILE: &str = "sky_vertex.wesl";
pub(crate) const GLOW_VERTEX_FILE: &str = "glow_vertex.wesl";
pub(crate) const LAYER_TYPES_FILE: &str = "layer_types.wesl";
const LIQUID_POOL_FILE: &str = "liquid_pool.wesl";
const LIQUID_POOL_SHADER: Handle<Shader> = shader_handle(LIQUID_POOL_FILE);
const SKY_VERTEX_SHADER: Handle<Shader> = shader_handle(SKY_VERTEX_FILE);
const LAMP_LOOP_FILE: &str = "lamp_loop.wesl";
const LAMP_LOOP_SHADER: Handle<Shader> = shader_handle(LAMP_LOOP_FILE);

pub(crate) struct ShaderLibraryPlugin;

impl Plugin for ShaderLibraryPlugin {
    fn build(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        add_shaders(app, [
            "dynamic_light.wesl",
            "shader_layers.wesl",
            "layer_bindings.wesl",
            "modern.wesl",
            "modern_base.wesl",
            "modern_flag.wesl",
            "relief.wesl",
            "shadow_common.wesl",
            "sun_shadow.wesl",
            "sun_leaves.wesl",
            "material_tables.wesl",
            "lamp_book.wesl",
            "lamp_tiles.wesl",
            "lamp_cache.wesl",
            LAMP_LOOP_FILE,
            "lamp_fragment.wesl",
            "screen_reads.wesl",
            "lamp_falloff.wesl",
            "reflections_prepass.wesl",
            "color.wesl",
            "noise.wesl",
            "room_glint.wesl",
            "decal_walk.wesl",
    LIQUID_POOL_FILE,
    PROJECTOR_FILE,
            "tone_curve.wesl",
            "screen_pass.wesl",
            "surface.wesl",
            "material_layers.wesl",
            LAYER_TYPES_FILE,
            "depth_surface.wesl",
            "sky_view.wesl",
            SKY_VERTEX_FILE,
            "mesh_vertex.wesl",
            GLOW_VERTEX_FILE,
            "glow.wesl",
            "liquid_look.wesl",
        ]);
    }

    fn finish(&self, app: &mut App) {
        if app.get_sub_app(RenderApp).is_none() {
            return;
        }
        let features = app.world().get_resource::<RenderDevice>().map_or(WgpuFeatures::empty(), RenderDevice::features);
        let half_floats = features.contains(WgpuFeatures::SHADER_F16);
        let subgroups = features.contains(WgpuFeatures::SUBGROUP);
        WIRE_FILL.store(features.contains(WgpuFeatures::POLYGON_MODE_LINE), Ordering::Relaxed);
        let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
        for (handle, def, on) in [(LIQUID_POOL_SHADER, ShaderDef::HalfFloats, half_floats), (LAMP_LOOP_SHADER, ShaderDef::SubgroupLamps, subgroups)] {
            if let Some(mut shader) = shaders.get_mut(handle.id()) {
                shader.shader_defs.push(ShaderDefVal::Bool(def.name().into(), on));
            }
        }
    }
}

pub(crate) fn add_libraries(app: &mut App) {
    if !app.is_plugin_added::<ShaderLibraryPlugin>() {
        app.add_plugins(ShaderLibraryPlugin);
    }
}

pub(crate) fn add_material<M: Material>(app: &mut App, file: Option<&str>)
where
    MaterialPlugin<M>: Plugin,
{
    count_tracked::<M>(app);
    if app.get_sub_app(RenderApp).is_none() {
        app.init_asset::<M>();
        return;
    }
    add_libraries(app);
    add_shaders(app, file);
    app.add_plugins(MaterialPlugin::<M>::default());
    crate::modern::add_modern_flags(app);
}

#[derive(Clone, Copy)]
pub(crate) enum ShaderDef {
    PrepassPipeline,
    Bindless,
    DistanceFog,
    VisibilityRangeDither,
    HalfFloats,
    SkyView,
    SeeThrough,
    BlendWritesDepth,
    PoolMirror,
    GlassMirror,
    ScreenSun,
    ScreenProbed,
    LampChart,
    CachedLamps,
    DebugViews,
    ActorShading,
    OverlayActor,
    CombinerStages,
    SpecularStages,
    SubgroupLamps,
    ClipDistances,
    Additive,
    Brighten,
    Darken,
    Modulate,
    AlphaModulate,
}

impl ShaderDef {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::PrepassPipeline => "PREPASS_PIPELINE",
            Self::Bindless => "BINDLESS",
            Self::DistanceFog => "DISTANCE_FOG",
            Self::VisibilityRangeDither => "VISIBILITY_RANGE_DITHER",
            Self::HalfFloats => "HALF_FLOATS",
            Self::SkyView => "SKY_VIEW",
            Self::SeeThrough => "P2_SEE_THROUGH",
            Self::BlendWritesDepth => "P2_BLEND_WRITES_DEPTH",
            Self::PoolMirror => "POOL_MIRROR",
            Self::GlassMirror => "GLASS_MIRROR",
            Self::ScreenSun => "SCREEN_SUN",
            Self::ScreenProbed => "SCREEN_PROBED",
            Self::LampChart => "LAMP_CHART",
            Self::CachedLamps => "CACHED_LAMPS",
            Self::DebugViews => "DEBUG_VIEWS",
            Self::ActorShading => "ACTOR_SHADING",
            Self::OverlayActor => "OVERLAY_ACTOR",
            Self::CombinerStages => "COMBINER_STAGES",
            Self::SpecularStages => "SPECULAR_STAGES",
            Self::SubgroupLamps => "SUBGROUP_LAMPS",
            Self::ClipDistances => "CLIP_DISTANCES",
            Self::Additive => "P2_ADDITIVE",
            Self::Brighten => "P2_BRIGHTEN",
            Self::Darken => "P2_DARKEN",
            Self::Modulate => "P2_MODULATE",
            Self::AlphaModulate => "P2_ALPHA_MODULATE",
        }
    }
}

impl From<ShaderDef> for ShaderDefVal {
    fn from(def: ShaderDef) -> Self {
        def.name().into()
    }
}

#[expect(clippy::struct_excessive_bools, reason = "independent pipeline key axes, each a shader def")]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct SkyKey {
    pub(crate) sky: bool,
    pub(crate) mirror: bool,
    pub(crate) glass: bool,
    pub(crate) pass: PassState,
    pub(crate) debug: DebugShading,
    pub(crate) overlay: bool,
    pub(crate) stages: Option<StageRole>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, bevy::reflect::Reflect)]
pub struct ModernKey {
    pub mirror: bool,
    pub debug_views: bool,
}

impl SkyKey {
    pub(crate) fn of_modern(sky: bool, modern: ModernKey) -> Self {
        Self {
            sky,
            mirror: modern.mirror,
            glass: false,
            pass: PassState::default(),
            debug: if modern.debug_views { DebugShading::Compiled } else { DebugShading::Off },
            overlay: false,
            stages: None,
        }
    }

    pub(crate) fn of_layers(sky: bool, modern: ModernKey, layers: &ShaderLayers) -> Self {
        Self { stages: layers.stage_role(), ..Self::of_modern(sky, modern) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum DebugShading {
    Off,
    Compiled,
}

#[derive(Clone, Copy)]
pub(crate) enum Mark {
    Pass,
    NoNormalMap,
    BothSides,
    SeeThrough,
    PoolMirror,
    GlassMirror,
    EarlyDepth,
    ScreenSun(Prepassed),
    DebugViews,
    Class(LayersHeld),
    Sky,
    Overlay,
    Stages,
}

#[derive(Clone, Copy)]
pub(crate) enum Prepassed {
    Own,
    OneSided,
    Coplanar,
}

impl Mark {
    pub(crate) const WORLD: &'static [Self] = &[
        Self::Pass,
        Self::NoNormalMap,
        Self::BothSides,
        Self::SeeThrough,
        Self::PoolMirror,
        Self::GlassMirror,
        Self::EarlyDepth,
        Self::ScreenSun(Prepassed::Own),
        Self::DebugViews,
        Self::Class(LayersHeld::Alone),
        Self::Sky,
        Self::Stages,
    ];
    pub(crate) const ACTOR: &'static [Self] = &[
        Self::Pass,
        Self::NoNormalMap,
        Self::BothSides,
        Self::Class(LayersHeld::InActorShading),
        Self::PoolMirror,
        Self::EarlyDepth,
        Self::ScreenSun(Prepassed::OneSided),
        Self::DebugViews,
        Self::Sky,
        Self::Overlay,
        Self::Stages,
    ];
    pub(crate) const TERRAIN: &'static [Self] =
        &[Self::NoNormalMap, Self::BothSides, Self::PoolMirror, Self::ScreenSun(Prepassed::Own), Self::DebugViews, Self::Sky];
    pub(crate) const TERRAIN_LAYER: &'static [Self] =
        &[Self::Pass, Self::NoNormalMap, Self::PoolMirror, Self::ScreenSun(Prepassed::Coplanar), Self::DebugViews, Self::Sky, Self::Stages];
    pub(crate) const DECALS: &'static [Self] = &[Self::Pass, Self::NoNormalMap, Self::Sky, Self::Stages];
}

pub(crate) fn apply_marks(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, key: SkyKey, marks: &[Mark]) {
    for &mark in marks {
        match mark {
            Mark::Pass => apply_pass(descriptor, mesh_key, key.pass),
            Mark::NoNormalMap => unmark_normal_map(descriptor),
            Mark::BothSides => cast_both_sides(descriptor, mesh_key),
            Mark::SeeThrough => {
                let straight = is_alpha_blend(mesh_key) && !fragment_has(descriptor, ShaderDef::AlphaModulate);
                let writes_depth = descriptor.depth_stencil.as_ref().is_some_and(|depth| depth.depth_write_enabled == Some(true));
                push_fragment_def(descriptor, straight.then_some(ShaderDef::SeeThrough));
                push_fragment_def(descriptor, (straight && writes_depth && is_main(descriptor)).then_some(ShaderDef::BlendWritesDepth));
            }
            Mark::PoolMirror => push_fragment_def(descriptor, (pool_mirror(mesh_key, key) && is_main(descriptor)).then_some(ShaderDef::PoolMirror)),
            Mark::GlassMirror => mark_glass_mirror(descriptor, mesh_key, key),
            Mark::EarlyDepth => test_depth_early(descriptor, mesh_key, key),
            Mark::ScreenSun(prepassed) => mark_over_screen(descriptor, mesh_key, key, prepassed, ShaderDef::ScreenSun),
            Mark::DebugViews => push_fragment_def(descriptor, (key.debug == DebugShading::Compiled).then_some(ShaderDef::DebugViews)),
            Mark::Class(held) => write_class_in_prepass(descriptor, held),
            Mark::Sky => mark_sky(descriptor, key),
            Mark::Overlay => push_fragment_def(descriptor, key.overlay.then_some(ShaderDef::OverlayActor)),
            Mark::Stages => {
                // A staged diffuse has no base texture for the standard prepass to test.
                if key.stages == Some(StageRole::Diffuse) && !is_main(descriptor)
                    && mesh_key.contains(MeshPipelineKey::MAY_DISCARD) && !mesh_key.contains(MeshPipelineKey::DEFERRED_PREPASS)
                    && let Some(fragment) = descriptor.fragment.as_mut()
                {
                    fragment.shader = CLASS_PREPASS_SHADER;
                }
                push_fragment_def(descriptor, key.stages.map(|role| match role {
                    StageRole::Diffuse => ShaderDef::CombinerStages,
                    StageRole::Specular => ShaderDef::SpecularStages,
                }));
            }
        }
    }
}

pub(crate) fn is_main(descriptor: &RenderPipelineDescriptor) -> bool {
    !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from(ShaderDef::PrepassPipeline))
}

fn fragment_has(descriptor: &RenderPipelineDescriptor, def: ShaderDef) -> bool {
    descriptor.fragment.as_ref().is_some_and(|fragment| fragment.shader_defs.contains(&ShaderDefVal::from(def)))
}

fn push_fragment_def(descriptor: &mut RenderPipelineDescriptor, def: Option<ShaderDef>) {
    if let (Some(fragment), Some(def)) = (descriptor.fragment.as_mut(), def) {
        fragment.shader_defs.push(def.into());
    }
}

pub(crate) fn is_alpha_blend(mesh_key: MeshPipelineKey) -> bool {
    mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS) == MeshPipelineKey::BLEND_ALPHA
}

fn target_blend(descriptor: &mut RenderPipelineDescriptor) -> Option<&mut BlendState> {
    descriptor.fragment.as_mut()?.targets.first_mut()?.as_mut()?.blend.as_mut()
}

pub(crate) fn keep_destination_alpha(descriptor: &mut RenderPipelineDescriptor) {
    if let Some(blend) = target_blend(descriptor) {
        blend.alpha = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
    }
}

/// A surface can keep its alpha mode when a switch replaces its pass, so the mode must fit the key.
fn special_blend(descriptor: &RenderPipelineDescriptor, mesh_key: MeshPipelineKey, pass: PassState) -> Option<(ShaderDef, BlendFactor, BlendFactor)> {
    let (key, def, source, destination) = match pass.blend? {
        FrameBufferBlending::Translucent => (MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, ShaderDef::Additive, BlendFactor::One, BlendFactor::One),
        FrameBufferBlending::Brighten => (MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, ShaderDef::Brighten, BlendFactor::One, BlendFactor::OneMinusSrc),
        FrameBufferBlending::Darken => (MeshPipelineKey::BLEND_MULTIPLY, ShaderDef::Darken, BlendFactor::Zero, BlendFactor::OneMinusSrc),
        FrameBufferBlending::Modulate => (MeshPipelineKey::BLEND_MULTIPLY, ShaderDef::Modulate, BlendFactor::Dst, BlendFactor::Src),
        FrameBufferBlending::AlphaModulate => (MeshPipelineKey::BLEND_ALPHA, ShaderDef::AlphaModulate, BlendFactor::One, BlendFactor::OneMinusSrcAlpha),
        FrameBufferBlending::Overwrite | FrameBufferBlending::AlphaBlend | FrameBufferBlending::Invisible => return None,
    };
    let fits = is_main(descriptor) && mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS) == key;
    fits.then_some((def, source, destination))
}

fn apply_pass(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, pass: PassState) {
    if let Some((def, src_factor, dst_factor)) = special_blend(descriptor, mesh_key, pass) {
        push_fragment_def(descriptor, Some(def));
        if let Some(blend) = target_blend(descriptor) {
            blend.color = BlendComponent { src_factor, dst_factor, operation: BlendOperation::Add };
        }
        if !is_alpha_blend(mesh_key) {
            keep_destination_alpha(descriptor);
        }
    }
    if pass.wire && WIRE_FILL.load(Ordering::Relaxed) {
        descriptor.primitive.polygon_mode = PolygonMode::Line;
    }
    let main = is_main(descriptor);
    if let Some(depth) = descriptor.depth_stencil.as_mut() {
        if let Some(write) = pass.depth_write {
            depth.depth_write_enabled = Some(write);
        }
        if pass.no_depth_test && main {
            depth.depth_compare = Some(CompareFunction::Always);
        }
    }
}

fn mark_sky(descriptor: &mut RenderPipelineDescriptor, key: SkyKey) {
    if key.sky {
        sky_vertex(descriptor);
    }
}

pub(crate) fn sky_vertex(descriptor: &mut RenderPipelineDescriptor) {
    descriptor.vertex.entry_point = Some(if is_main(descriptor) { "vertex" } else { "prepass_vertex" }.into());
    descriptor.vertex.shader = SKY_VERTEX_SHADER;
    sky_view_defs(descriptor);
}

pub(crate) fn stage_defs(descriptor: &mut RenderPipelineDescriptor, def: ShaderDefVal) {
    descriptor.vertex.shader_defs.push(def.clone());
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push(def);
    }
}

pub(crate) fn sky_view_defs(descriptor: &mut RenderPipelineDescriptor) {
    descriptor.vertex.shader_defs.push(ShaderDef::SkyView.into());
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.retain(|def| !matches!(def, ShaderDefVal::Bool(name, _) if name == ShaderDef::DistanceFog.name()));
        fragment.shader_defs.push(ShaderDef::SkyView.into());
    }
}

fn unmark_normal_map(descriptor: &mut RenderPipelineDescriptor) {
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.retain(|def| !matches!(def, ShaderDefVal::Bool(name, _) if name.starts_with("STANDARD_MATERIAL_NORMAL_MAP")));
    }
}

fn pool_mirror(mesh_key: MeshPipelineKey, key: SkyKey) -> bool {
    key.mirror && !key.sky && mesh_key.msaa_samples() == 1 && mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS) == MeshPipelineKey::BLEND_OPAQUE
}

fn mark_glass_mirror(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, key: SkyKey) {
    let blend = mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS);
    let premultiplied = blend == MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA;
    let wanted = key.glass
        && !key.sky
        && mesh_key.msaa_samples() == 1
        && (blend == MeshPipelineKey::BLEND_ALPHA || premultiplied)
        && !fragment_has(descriptor, ShaderDef::AlphaModulate)
        && mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::VIEW_TRANSMISSION_TEXTURE);
    let Some(fragment) = descriptor.fragment.as_mut().filter(|_| wanted) else {
        return;
    };
    fragment.shader_defs.push(ShaderDef::GlassMirror.into());
    if premultiplied {
        fragment.shader_defs.push(ShaderDef::SeeThrough.into());
    }
    if let Some(blend) = fragment.targets.first_mut().and_then(|target| target.as_mut()).and_then(|target| target.blend.as_mut()) {
        blend.alpha = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::DstAlpha, operation: BlendOperation::Subtract };
    }
}

fn over_prepass(descriptor: &RenderPipelineDescriptor, mesh_key: MeshPipelineKey, key: SkyKey, prepassed: Prepassed) -> bool {
    let opaque = mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS) == MeshPipelineKey::BLEND_OPAQUE;
    let held = match prepassed {
        Prepassed::Own => opaque,
        Prepassed::OneSided => opaque && descriptor.primitive.cull_mode.is_some(),
        Prepassed::Coplanar => true,
    };
    is_main(descriptor) && held && !key.sky && mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS)
}

fn test_depth_early(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, key: SkyKey) {
    let discards = mesh_key.intersects(MeshPipelineKey::MAY_DISCARD | MeshPipelineKey::VISIBILITY_RANGE_DITHER);
    if discards && over_prepass(descriptor, mesh_key, key, Prepassed::Own)
        && let Some(depth) = descriptor.depth_stencil.as_mut()
    {
        depth.depth_write_enabled = Some(false);
    }
}

fn mark_over_screen(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, key: SkyKey, prepassed: Prepassed, def: ShaderDef) {
    let screen = mesh_key.contains(MeshPipelineKey::NORMAL_PREPASS) && mesh_key.msaa_samples() == 1 && fragment_has(descriptor, ShaderDef::Bindless);
    let own_depth = matches!(prepassed, Prepassed::Coplanar) || (key.pass.depth_write != Some(false) && !key.pass.no_depth_test);
    let wanted = screen && own_depth && over_prepass(descriptor, mesh_key, key, prepassed);
    let probed = screen && !wanted && matches!(prepassed, Prepassed::Own) && is_alpha_blend(mesh_key) && !key.sky && is_main(descriptor) && mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS);
    push_fragment_def(descriptor, (wanted || probed).then_some(def));
    push_fragment_def(descriptor, (probed && !fragment_has(descriptor, ShaderDef::ScreenProbed)).then_some(ShaderDef::ScreenProbed));
}

pub(crate) fn mark_cached_lamps(descriptor: &mut RenderPipelineDescriptor, layout: &MeshVertexBufferLayoutRef) {
    if !layout.0.contains(Mesh::ATTRIBUTE_COLOR) {
        return;
    }
    let chart = fragment_has(descriptor, ShaderDef::CombinerStages);
    push_fragment_def(descriptor, chart.then_some(ShaderDef::LampChart));
    let wanted = is_main(descriptor) && fragment_has(descriptor, ShaderDef::Bindless);
    push_fragment_def(descriptor, wanted.then_some(ShaderDef::CachedLamps));
}

fn cast_both_sides(descriptor: &mut RenderPipelineDescriptor, key: MeshPipelineKey) {
    if key.contains(MeshPipelineKey::UNCLIPPED_DEPTH_ORTHO) {
        descriptor.primitive.cull_mode = None;
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/gpu/shaders.rs"]
mod tests;

#[cfg(test)]
include!("../../../p2-tests/unit/p2-render/gpu/shaders/support.rs");
