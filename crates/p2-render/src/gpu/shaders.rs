use bevy::app::{App, Plugin};
use bevy::asset::uuid::Uuid;
use bevy::asset::{AssetApp, Assets, Handle};
use bevy::mesh::{Mesh, MeshVertexBufferLayoutRef};
use bevy::pbr::{Material, MaterialPlugin, MeshPipelineKey};
use bevy::render::RenderApp;
use bevy::render::render_resource::{BlendComponent, BlendFactor, BlendOperation, CompareFunction, PolygonMode, RenderPipelineDescriptor};
use bevy::render::renderer::RenderDevice;
use bevy::render::settings::WgpuFeatures;
use bevy::shader::{Shader, ShaderDefVal, ValidateShader};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::post::reflections::{LayersHeld, write_class_in_prepass};
use crate::world::shader_layers::{PassState, ShaderLayers};

/// Whether the device draws triangles as lines; a pipeline asking for it without the feature fails to build.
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
const PROJECTOR_SHADER: Handle<Shader> = shader_handle(PROJECTOR_FILE);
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
            "relief.wesl",
            "shadow_common.wesl",
            "sun_shadow.wesl",
            "sun_leaves.wesl",
            "material_tables.wesl",
            "lamp_book.wesl",
            "lamp_tiles.wesl",
            "page_marks.wesl",
            "lamp_pages.wesl",
            "lamp_cache.wesl",
            LAMP_LOOP_FILE,
            "lamp_fragment.wesl",
            "screen_reads.wesl",
            "lamp_falloff.wesl",
            "reflections_prepass.wesl",
            "color.wesl",
            "noise.wesl",
            "room_glint.wesl",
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
        for (handle, def, on) in [(PROJECTOR_SHADER, ShaderDef::HalfFloats, half_floats), (LAMP_LOOP_SHADER, ShaderDef::SubgroupLamps, subgroups)] {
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
    if app.get_sub_app(RenderApp).is_none() {
        app.init_asset::<M>();
        return;
    }
    add_libraries(app);
    add_shaders(app, file);
    app.add_plugins(MaterialPlugin::<M>::default());
}

#[cfg(test)]
pub(crate) fn shader_const(source: &str, name: &str) -> f64 {
    let head = format!("const {name}:");
    let line = source.lines().map(str::trim).find(|line| line.starts_with(&head)).unwrap_or_else(|| panic!("no const {name} in the shader"));
    let value = line.split_once('=').map(|(_, value)| value.trim().trim_end_matches(';').trim()).unwrap_or_else(|| panic!("const {name} has no value"));
    let value = value.strip_suffix(['u', 'i']).unwrap_or(value);
    let parsed = match value.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).map(|bits| bits as f64).ok(),
        None => value.trim_end_matches('f').parse().ok(),
    };
    parsed.unwrap_or_else(|| panic!("const {name} = {value} is not a number"))
}

#[derive(Clone, Copy)]
pub(crate) enum ShaderDef {
    PrepassPipeline,
    Bindless,
    DistanceFog,
    HalfFloats,
    SkyView,
    SeeThrough,
    PoolMirror,
    GlassMirror,
    ScreenSun,
    ScreenLamps,
    ScreenProbed,
    CachedLamps,
    RetailLight,
    DebugViews,
    ActorShading,
    OverlayActor,
    CombinerStages,
    SubgroupLamps,
    ClipDistances,
    PageBounds,
}

impl ShaderDef {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::PrepassPipeline => "PREPASS_PIPELINE",
            Self::Bindless => "BINDLESS",
            Self::DistanceFog => "DISTANCE_FOG",
            Self::HalfFloats => "HALF_FLOATS",
            Self::SkyView => "SKY_VIEW",
            Self::SeeThrough => "P2_SEE_THROUGH",
            Self::PoolMirror => "POOL_MIRROR",
            Self::GlassMirror => "GLASS_MIRROR",
            Self::ScreenSun => "SCREEN_SUN",
            Self::ScreenLamps => "SCREEN_LAMPS",
            Self::ScreenProbed => "SCREEN_PROBED",
            Self::CachedLamps => "CACHED_LAMPS",
            Self::RetailLight => "RETAIL_LIGHT",
            Self::DebugViews => "DEBUG_VIEWS",
            Self::ActorShading => "ACTOR_SHADING",
            Self::OverlayActor => "OVERLAY_ACTOR",
            Self::CombinerStages => "COMBINER_STAGES",
            Self::SubgroupLamps => "SUBGROUP_LAMPS",
            Self::ClipDistances => "CLIP_DISTANCES",
            Self::PageBounds => "PAGE_BOUNDS",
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
    pub sky: bool,
    pub mirror: bool,
    pub light: LightSource,
    pub glass: bool,
    pub pass: PassState,
    pub debug: DebugShading,
    pub overlay: bool,
    pub stages: bool,
}

impl SkyKey {
    pub(crate) fn of_modern_flag(sky: bool, modern_flag: u32) -> Self {
        Self {
            sky,
            mirror: crate::modern::pool_mirror_on(modern_flag),
            light: crate::modern::light_source(modern_flag),
            glass: false,
            pass: PassState::default(),
            debug: if crate::post::debug_view::debug_view_on(modern_flag) { DebugShading::Compiled } else { DebugShading::Off },
            overlay: false,
            stages: false,
        }
    }

    pub(crate) fn of_layers(sky: bool, layers: &ShaderLayers) -> Self {
        Self { stages: layers.stage_count > 0, ..Self::of_modern_flag(sky, layers.detail.z as u32) }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DebugShading {
    Off,
    Compiled,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum LightSource {
    Retail,
    Modern,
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
    ScreenLamps,
    RetailLight,
    DebugViews,
    Class(LayersHeld),
    Sky,
    Overlay,
    Stages,
}

#[derive(Clone, Copy)]
pub(crate) enum Prepassed {
    Own,
    /// Read only where one side is drawn: the prepass turns a two-sided back face's normal, actor light does not.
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
        Self::ScreenLamps,
        Self::RetailLight,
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
        &[Self::NoNormalMap, Self::BothSides, Self::PoolMirror, Self::ScreenSun(Prepassed::Own), Self::RetailLight, Self::DebugViews, Self::Sky];
    pub(crate) const TERRAIN_LAYER: &'static [Self] =
        &[Self::Pass, Self::NoNormalMap, Self::PoolMirror, Self::ScreenSun(Prepassed::Coplanar), Self::RetailLight, Self::DebugViews, Self::Sky, Self::Stages];
    pub(crate) const DECALS: &'static [Self] = &[Self::NoNormalMap, Self::Sky, Self::Stages];
}

pub(crate) fn apply_marks(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, key: SkyKey, marks: &[Mark]) {
    for &mark in marks {
        match mark {
            Mark::Pass => apply_pass(descriptor, key.pass),
            Mark::NoNormalMap => unmark_normal_map(descriptor),
            Mark::BothSides => cast_both_sides(descriptor, mesh_key),
            Mark::SeeThrough => push_fragment_def(descriptor, is_alpha_blend(mesh_key), ShaderDef::SeeThrough),
            Mark::PoolMirror => push_fragment_def(descriptor, pool_mirror(mesh_key, key), ShaderDef::PoolMirror),
            Mark::GlassMirror => mark_glass_mirror(descriptor, mesh_key, key),
            Mark::EarlyDepth => test_depth_early(descriptor, mesh_key, key),
            Mark::ScreenSun(prepassed) => mark_over_screen(descriptor, mesh_key, key, prepassed, ShaderDef::ScreenSun),
            Mark::ScreenLamps => mark_over_screen(descriptor, mesh_key, key, Prepassed::Own, ShaderDef::ScreenLamps),
            Mark::RetailLight => push_fragment_def(descriptor, key.light == LightSource::Retail, ShaderDef::RetailLight),
            Mark::DebugViews => push_fragment_def(descriptor, key.debug == DebugShading::Compiled, ShaderDef::DebugViews),
            Mark::Class(held) => write_class_in_prepass(descriptor, held),
            Mark::Sky => mark_sky(descriptor, key),
            Mark::Overlay => push_fragment_def(descriptor, key.overlay, ShaderDef::OverlayActor),
            Mark::Stages => push_fragment_def(descriptor, key.stages, ShaderDef::CombinerStages),
        }
    }
}

pub(crate) fn is_main(descriptor: &RenderPipelineDescriptor) -> bool {
    !descriptor.vertex.shader_defs.contains(&ShaderDefVal::from(ShaderDef::PrepassPipeline))
}

fn fragment_has(descriptor: &RenderPipelineDescriptor, def: ShaderDef) -> bool {
    descriptor.fragment.as_ref().is_some_and(|fragment| fragment.shader_defs.contains(&ShaderDefVal::from(def)))
}

fn push_fragment_def(descriptor: &mut RenderPipelineDescriptor, wanted: bool, def: ShaderDef) {
    if wanted && let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.push(def.into());
    }
}

pub(crate) fn is_alpha_blend(mesh_key: MeshPipelineKey) -> bool {
    mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS) == MeshPipelineKey::BLEND_ALPHA
}

pub(crate) fn keep_destination_alpha(descriptor: &mut RenderPipelineDescriptor) {
    if let Some(blend) = descriptor.fragment.as_mut().and_then(|fragment| fragment.targets.first_mut()).and_then(|target| target.as_mut()).and_then(|target| target.blend.as_mut()) {
        blend.alpha = BlendComponent { src_factor: BlendFactor::Zero, dst_factor: BlendFactor::One, operation: BlendOperation::Add };
    }
}

fn apply_pass(descriptor: &mut RenderPipelineDescriptor, pass: PassState) {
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

/// The normal map slot holds lamp screen shadows; Bevy's def for one would stop back faces flipping normals.
fn unmark_normal_map(descriptor: &mut RenderPipelineDescriptor) {
    if let Some(fragment) = descriptor.fragment.as_mut() {
        fragment.shader_defs.retain(|def| !matches!(def, ShaderDefVal::Bool(name, _) if name.starts_with("STANDARD_MATERIAL_NORMAL_MAP")));
    }
}

fn pool_mirror(mesh_key: MeshPipelineKey, key: SkyKey) -> bool {
    key.mirror && !key.sky && mesh_key.msaa_samples() == 1 && mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS) == MeshPipelineKey::BLEND_OPAQUE
}

/// Glass blends minus the frame's alpha squared; the negative alpha tells the reflections pass to skip the pixel.
fn mark_glass_mirror(descriptor: &mut RenderPipelineDescriptor, mesh_key: MeshPipelineKey, key: SkyKey) {
    let blend = mesh_key.intersection(MeshPipelineKey::BLEND_RESERVED_BITS);
    let premultiplied = blend == MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA;
    let wanted = key.glass
        && !key.sky
        && mesh_key.msaa_samples() == 1
        && (blend == MeshPipelineKey::BLEND_ALPHA || premultiplied)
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
    // A draw without its own depth write and test may sit over another surface's prepass pixel.
    let own_depth = matches!(prepassed, Prepassed::Coplanar) || (key.pass.depth_write != Some(false) && !key.pass.no_depth_test);
    let wanted = screen && own_depth && over_prepass(descriptor, mesh_key, key, prepassed);
    push_fragment_def(descriptor, wanted, def);
    let probed = screen && !wanted && matches!(prepassed, Prepassed::Own) && is_alpha_blend(mesh_key) && !key.sky && is_main(descriptor) && mesh_key.contains(MeshPipelineKey::DEPTH_PREPASS);
    push_fragment_def(descriptor, probed, def);
    push_fragment_def(descriptor, probed && !fragment_has(descriptor, ShaderDef::ScreenProbed), ShaderDef::ScreenProbed);
}

pub(crate) fn mark_cached_lamps(descriptor: &mut RenderPipelineDescriptor, layout: &MeshVertexBufferLayoutRef) {
    let wanted = is_main(descriptor) && layout.0.contains(Mesh::ATTRIBUTE_COLOR) && fragment_has(descriptor, ShaderDef::Bindless);
    push_fragment_def(descriptor, wanted, ShaderDef::CachedLamps);
}

/// A level's faces look inward, so from the sun a sealed room's roof is a back face.
fn cast_both_sides(descriptor: &mut RenderPipelineDescriptor, key: MeshPipelineKey) {
    if key.contains(MeshPipelineKey::UNCLIPPED_DEPTH_ORTHO) {
        descriptor.primitive.cull_mode = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::render::render_resource::FragmentState;

    fn world() -> SkyKey {
        SkyKey { sky: false, mirror: false, light: LightSource::Retail, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false }
    }

    #[test]
    fn a_lit_pipeline_keeps_no_normal_map_def() {
        let defs = ["STANDARD_MATERIAL_NORMAL_MAP", "STANDARD_MATERIAL_NORMAL_MAP_UV_B", "VERTEX_UVS"].map(ShaderDefVal::from).to_vec();
        let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState { shader_defs: defs, ..Default::default() }), ..Default::default() };
        unmark_normal_map(&mut descriptor);
        assert_eq!(descriptor.fragment.expect("a fragment stage").shader_defs, [ShaderDefVal::from("VERTEX_UVS")]);
    }

    #[test]
    fn only_an_unblended_world_pipeline_with_the_flag_writes_the_pool_record() {
        let marked = |mesh_key: MeshPipelineKey, key: SkyKey| {
            let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..Default::default() };
            apply_marks(&mut descriptor, mesh_key, key, &[Mark::PoolMirror]);
            descriptor.fragment.expect("a fragment stage").shader_defs.contains(&ShaderDefVal::from("POOL_MIRROR"))
        };
        let world = SkyKey { sky: false, mirror: true, light: LightSource::Retail, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false };
        assert!(marked(MeshPipelineKey::BLEND_OPAQUE, world));
        assert!(marked(MeshPipelineKey::BLEND_OPAQUE | MeshPipelineKey::MAY_DISCARD, world));
        assert!(!marked(MeshPipelineKey::BLEND_OPAQUE, SkyKey { sky: false, mirror: false, light: LightSource::Retail, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false }));
        assert!(!marked(MeshPipelineKey::BLEND_OPAQUE, SkyKey { sky: true, mirror: true, light: LightSource::Retail, glass: false, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false }));
        for blend in [
            MeshPipelineKey::BLEND_ALPHA,
            MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA,
            MeshPipelineKey::BLEND_MULTIPLY,
            MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE,
        ] {
            assert!(!marked(blend, world));
        }
        let mut depth_only = RenderPipelineDescriptor::default();
        apply_marks(&mut depth_only, MeshPipelineKey::BLEND_OPAQUE, world, &[Mark::PoolMirror]);
        assert!(depth_only.fragment.is_none());
    }

    #[test]
    fn only_see_through_glass_over_the_depth_and_the_copy_mirrors_and_marks_its_alpha() {
        use bevy::render::render_resource::{BlendState, ColorTargetState, ColorWrites, TextureFormat};
        let marked = |mesh_key: MeshPipelineKey, key: SkyKey| {
            let target = ColorTargetState { format: TextureFormat::Rgba16Float, blend: Some(BlendState::ALPHA_BLENDING), write_mask: ColorWrites::ALL };
            let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState { targets: vec![Some(target)], ..Default::default() }), ..Default::default() };
            mark_glass_mirror(&mut descriptor, mesh_key, key);
            let fragment = descriptor.fragment.expect("a fragment stage");
            let alpha = fragment.targets[0].as_ref().and_then(|target| target.blend).map(|blend| blend.alpha);
            let def = fragment.shader_defs.contains(&ShaderDefVal::from("GLASS_MIRROR"));
            assert_eq!(def, alpha != Some(BlendState::ALPHA_BLENDING.alpha));
            def
        };
        let glass = SkyKey { sky: false, mirror: true, light: LightSource::Modern, glass: true, pass: PassState::default(), debug: DebugShading::Off, overlay: false, stages: false };
        let over = MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::VIEW_TRANSMISSION_TEXTURE;
        assert!(marked(over | MeshPipelineKey::BLEND_ALPHA, glass));
        assert!(!marked(over | MeshPipelineKey::BLEND_ALPHA, SkyKey { glass: false, ..glass }));
        assert!(!marked(over | MeshPipelineKey::BLEND_ALPHA, SkyKey { sky: true, ..glass }));
        assert!(marked(over | MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA, glass));
        assert!(!marked(over | MeshPipelineKey::BLEND_OPAQUE, glass));
        let see_through = |blend: MeshPipelineKey| {
            let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..Default::default() };
            mark_glass_mirror(&mut descriptor, over | blend, glass);
            descriptor.fragment.is_some_and(|fragment| fragment.shader_defs.contains(&ShaderDefVal::from("P2_SEE_THROUGH")))
        };
        assert!(see_through(MeshPipelineKey::BLEND_PREMULTIPLIED_ALPHA) && !see_through(MeshPipelineKey::BLEND_ALPHA));
        assert!(!marked(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::BLEND_ALPHA, glass));
        assert!(!marked(over | MeshPipelineKey::BLEND_ALPHA | MeshPipelineKey::from_msaa_samples(4), glass));
    }

    #[test]
    fn the_shaders_know_glass_by_its_class_number() {
        let glass = p2_assets::SurfaceClass::TileOrGlass as u8;
        assert_eq!(shader_const(include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/modern.wesl")), "GLASS_CLASS"), f64::from(glass));
    }

    #[test]
    fn a_final_blend_sets_the_main_pass_depth_and_only_the_write_of_a_prepass() {
        use bevy::render::render_resource::{DepthStencilState, TextureFormat, VertexState};
        let depth = |pass: PassState, defs: &[&'static str]| {
            let mut descriptor = RenderPipelineDescriptor {
                vertex: VertexState { shader_defs: defs.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() },
                depth_stencil: Some(DepthStencilState {
                    format: TextureFormat::Depth32Float,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                ..Default::default()
            };
            apply_pass(&mut descriptor, pass);
            descriptor.depth_stencil.map(|depth| (depth.depth_write_enabled, depth.depth_compare))
        };
        let final_blend = PassState { depth_write: Some(true), no_depth_test: true, wire: false };
        assert_eq!(depth(final_blend, &[]), Some((Some(true), Some(CompareFunction::Always))));
        assert_eq!(depth(final_blend, &["PREPASS_PIPELINE"]), Some((Some(true), Some(CompareFunction::GreaterEqual))));
        assert_eq!(depth(PassState::default(), &[]), Some((Some(false), Some(CompareFunction::GreaterEqual))));
    }

    #[test]
    fn only_a_main_pipeline_that_may_discard_over_a_depth_prepass_leaves_the_depth_alone() {
        use bevy::render::render_resource::{CompareFunction, DepthStencilState, TextureFormat, VertexState};
        let writes = |mesh_key: MeshPipelineKey, key: SkyKey, defs: &[&'static str]| {
            let mut descriptor = RenderPipelineDescriptor {
                vertex: VertexState { shader_defs: defs.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() },
                depth_stencil: Some(DepthStencilState {
                    format: TextureFormat::Depth32Float,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                ..Default::default()
            };
            test_depth_early(&mut descriptor, mesh_key, key);
            descriptor.depth_stencil.and_then(|depth| depth.depth_write_enabled) == Some(true)
        };
        let world = world();
        let prepass = MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::BLEND_OPAQUE;
        assert!(!writes(prepass | MeshPipelineKey::MAY_DISCARD, world, &[]));
        assert!(!writes(prepass | MeshPipelineKey::VISIBILITY_RANGE_DITHER, world, &[]));
        assert!(writes(prepass, world, &[]));
        assert!(writes(MeshPipelineKey::BLEND_OPAQUE | MeshPipelineKey::MAY_DISCARD, world, &[]));
        assert!(writes(prepass | MeshPipelineKey::MAY_DISCARD, world, &["PREPASS_PIPELINE"]));
        assert!(writes(prepass | MeshPipelineKey::MAY_DISCARD, SkyKey { sky: true, ..world }, &[]));
        assert!(writes(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::BLEND_ALPHA_TO_COVERAGE | MeshPipelineKey::MAY_DISCARD, world, &[]));
    }

    #[test]
    fn only_the_world_cameras_opaque_and_masked_surfaces_read_the_screen_sun_and_lamps_and_blended_ones_probe_it() {
        use bevy::render::render_resource::VertexState;
        let world = world();
        let both =MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS | MeshPipelineKey::BLEND_OPAQUE;
        let bindless: &[&str] = &["BINDLESS"];
        for (mark, screen) in [(Mark::ScreenSun(Prepassed::Own), ShaderDef::ScreenSun), (Mark::ScreenLamps, ShaderDef::ScreenLamps)] {
            let marked = |mesh_key: MeshPipelineKey, key: SkyKey, vertex: &[&'static str], fragment: &[&'static str]| {
                let mut descriptor = RenderPipelineDescriptor {
                    vertex: VertexState { shader_defs: vertex.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() },
                    fragment: Some(FragmentState { shader_defs: fragment.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() }),
                    ..Default::default()
                };
                apply_marks(&mut descriptor, mesh_key, key, &[mark]);
                descriptor.fragment.expect("a fragment stage").shader_defs.contains(&ShaderDefVal::from(screen))
            };
            assert!(marked(both, world, &[], bindless));
            assert!(marked(both | MeshPipelineKey::MAY_DISCARD, world, &[], bindless));
            assert!(!marked(both, world, &[], &[]));
            assert!(!marked(both, world, &["PREPASS_PIPELINE"], bindless));
            assert!(!marked(both, SkyKey { sky: true, ..world }, &[], bindless));
            assert!(!marked(both, SkyKey { pass: PassState { depth_write: Some(false), ..world.pass }, ..world }, &[], bindless));
            assert!(!marked(both, SkyKey { pass: PassState { no_depth_test: true, ..world.pass }, ..world }, &[], bindless));
            assert!(!marked(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::BLEND_OPAQUE, world, &[], bindless));
            assert!(!marked(both | MeshPipelineKey::from_msaa_samples(4), world, &[], bindless));
            assert!(marked(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS | MeshPipelineKey::BLEND_ALPHA, world, &[], bindless));
        }
        let probed = |mesh_key: MeshPipelineKey| {
            let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState { shader_defs: vec![ShaderDef::Bindless.into()], ..Default::default() }), ..Default::default() };
            apply_marks(&mut descriptor, mesh_key, world, &[Mark::ScreenSun(Prepassed::Own), Mark::ScreenLamps]);
            let defs = &descriptor.fragment.expect("a fragment stage").shader_defs;
            defs.iter().filter(|&def| *def == ShaderDefVal::from(ShaderDef::ScreenProbed)).count()
        };
        assert_eq!([probed(both), probed(MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS | MeshPipelineKey::BLEND_ALPHA)], [0, 1], "a blended draw probes the prepass, once");
    }

    #[test]
    fn one_sided_opaque_actors_and_any_terrain_layer_over_the_prepass_read_the_screen_sun() {
        use bevy::render::render_resource::{Face, PrimitiveState};
        let marked = |marks: &[Mark], mesh_key: MeshPipelineKey, cull_mode: Option<Face>| {
            let mut descriptor = RenderPipelineDescriptor {
                primitive: PrimitiveState { cull_mode, ..Default::default() },
                fragment: Some(FragmentState { shader_defs: vec![ShaderDef::Bindless.into()], ..Default::default() }),
                ..Default::default()
            };
            apply_marks(&mut descriptor, mesh_key, world(), marks);
            fragment_has(&descriptor, ShaderDef::ScreenSun)
        };
        let prepassed = MeshPipelineKey::DEPTH_PREPASS | MeshPipelineKey::NORMAL_PREPASS;
        let opaque = prepassed | MeshPipelineKey::BLEND_OPAQUE;
        assert!(marked(Mark::ACTOR, opaque, Some(Face::Back)));
        assert!(!marked(Mark::ACTOR, opaque, None));
        assert!(!marked(Mark::ACTOR, prepassed | MeshPipelineKey::BLEND_ALPHA, Some(Face::Back)));
        assert!(marked(Mark::TERRAIN_LAYER, prepassed | MeshPipelineKey::BLEND_ALPHA, None));
        assert!(marked(Mark::TERRAIN_LAYER, opaque, None));
    }

    #[test]
    fn only_the_world_marks_read_the_lamp_screen() {
        let lamp_screen = [Mark::WORLD, Mark::ACTOR, Mark::TERRAIN, Mark::TERRAIN_LAYER, Mark::DECALS].map(|marks| marks.iter().any(|mark| matches!(mark, Mark::ScreenLamps)));
        assert_eq!(lamp_screen, [true, false, false, false, false]);
    }

    #[test]
    fn only_a_bindless_main_pipeline_over_coloured_vertices_reads_the_cached_lamps() {
        use bevy::mesh::{MeshAttributeCompressionFlags, MeshVertexAttributeId, MeshVertexBufferLayout, VertexBufferLayout};
        use bevy::render::render_resource::VertexState;
        use std::sync::Arc;
        let marked = |attributes: Vec<MeshVertexAttributeId>, vertex: &[&'static str], fragment: &[&'static str]| {
            let layout = MeshVertexBufferLayoutRef(Arc::new(MeshVertexBufferLayout::new(attributes, VertexBufferLayout::default(), MeshAttributeCompressionFlags::empty())));
            let mut descriptor = RenderPipelineDescriptor {
                vertex: VertexState { shader_defs: vertex.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() },
                fragment: Some(FragmentState { shader_defs: fragment.iter().map(|&def| ShaderDefVal::from(def)).collect(), ..Default::default() }),
                ..Default::default()
            };
            mark_cached_lamps(&mut descriptor, &layout);
            descriptor.fragment.expect("a fragment stage").shader_defs.contains(&ShaderDefVal::from("CACHED_LAMPS"))
        };
        let coloured = || vec![Mesh::ATTRIBUTE_POSITION.id, Mesh::ATTRIBUTE_COLOR.id];
        let bindless: &[&str] = &["BINDLESS"];
        assert!(marked(coloured(), &[], bindless));
        assert!(!marked(vec![Mesh::ATTRIBUTE_POSITION.id], &[], bindless));
        assert!(!marked(coloured(), &["PREPASS_PIPELINE"], bindless));
        assert!(!marked(coloured(), &[], &[]));
    }

    #[test]
    fn only_a_flag_with_a_debug_view_compiles_the_debug_views() {
        use crate::post::debug_view::DebugView;
        let marked = |flag: u32| {
            let key = SkyKey::of_modern_flag(false, flag);
            let mut descriptor = RenderPipelineDescriptor { fragment: Some(FragmentState::default()), ..Default::default() };
            apply_marks(&mut descriptor, MeshPipelineKey::BLEND_OPAQUE, key, &[Mark::DebugViews]);
            (key.debug == DebugShading::Compiled, descriptor.fragment.expect("a fragment stage").shader_defs.contains(&ShaderDefVal::from(ShaderDef::DebugViews)))
        };
        let modern = u32::from(crate::modern::MODERN_ON) | u32::from(crate::modern::POOL_MIRROR);
        assert_eq!(marked(modern | u32::from(DebugView::Lamps.flag_bits())), (true, true));
        assert_eq!(marked(modern), (false, false));
        assert_eq!(marked(u32::from(DebugView::Off.flag_bits())), (false, false));
    }
}
