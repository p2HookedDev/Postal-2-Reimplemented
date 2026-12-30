use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use bevy::image::Image;
use p2_assets::combiner::{MaskInput, StageProgram};
use p2_assets::{BaseTexture, Blending, CombineOps, MaterialWalk, Mip, RenderState, Texture, TextureAnimation, TextureFormat, UvModifier, material_segment, read_combiner, read_cubemap_faces, read_palette, read_texture, read_wet_params};
use p2_render_cpu::FlipbookClock;
use crate::{alpha_on_color_image, TextureDecode, texture_image, texture_with_constant_alpha, texture_with_opacity};
use p2_package::{Loader, Package, PackageId, ResolveError, Resolved};
use p2_script::{LayoutCache, Objects, Source};
use rustc_hash::FxHashMap;
mod combiner;
mod materials;
mod procedural;
mod projector;
mod residency;
mod single_image;
pub use projector::ProjectorUv;
pub use procedural::ProceduralSource;
pub use combiner::{StageInput, StagePicture};

const MAX_HOPS: usize = 16;
pub const SYSTEM_FOLDER: &str = "System";
pub const PARADISE_LOST_FOLDER: &str = "Paradise Lost";

pub fn game_folder_of(user_data: &Path, root: &Path, system: &Path) -> PathBuf {
    let inside = system.parent().and_then(|game| game.strip_prefix(root).ok()).unwrap_or(Path::new(""));
    user_data.join(root.file_name().unwrap_or_default()).join(inside)
}

pub struct Library {
    games: FxHashMap<PathBuf, Game>,
    user_data: Option<PathBuf>,
}

type MaterialId = (PackageId, usize);
pub type MaterialChoices = FxHashMap<MaterialId, Option<MaterialId>>;

#[derive(Default, Clone, PartialEq, Eq, Debug)]
pub struct SwitchReads {
    pub inputs: Vec<(MaterialId, Option<MaterialId>)>,
    pub cycle: bool,
}

#[derive(Default, Clone)]
struct SwitchWalk {
    selected: MaterialChoices,
    reads: Option<SwitchReads>,
    visits: u64,
}

#[derive(Clone)]
pub struct Game {
    loader: Loader,
    pub system: PathBuf,
    /// Safe to keep: the loader never drops a package, so no address in its keys is reused.
    layouts: LayoutCache,
    switches: SwitchWalk,
    stage_programs: Arc<FxHashMap<(PackageId, usize), Option<StageProgram<StageInput>>>>,
    textures: Arc<residency::Textures>,
    resident: Arc<residency::Textures>,
    relaunches: u32,
}

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error(transparent)]
    Resolve(#[from] ResolveError),
    #[error("{name} is not the package the search paths find under that name")]
    NotOnSearchPaths { name: String },
    #[error("Loading slot {slot} would switch games at {package}. Start the game that created the save and load it there.")]
    SaveMapInOtherGame { slot: i32, package: String },
    #[error(transparent)]
    Thread(std::io::Error),
    #[error("{package}: loading failed")]
    Panicked { package: String },
    #[error("{package}: {source}")]
    Play { package: String, source: ResolveError },
    #[error("{package}: {source}")]
    Read { package: String, source: std::io::Error },
    #[error("{package}: {source}")]
    Parse { package: String, source: p2_package::Error },
    #[error("{package}: no level")]
    NoLevel { package: String },
    #[error("{name}: {source}")]
    Level { name: String, source: p2_assets::Error },
    #[error("{name}: level has no model")]
    NoModel { name: String },
    #[error("{name}: no drawn polygons")]
    NoPolygons { name: String },
    #[error("the Entry map could not be loaded: the settings were reset to the defaults, start again")]
    EntryReset,
    #[error("the Entry map could not be loaded")]
    EntryFailed,
}

#[derive(Debug, Default)]
pub struct LoadProgress(AtomicU32);

impl LoadProgress {
    pub fn get(&self) -> f32 {
        f32::from_bits(self.0.load(Ordering::Relaxed))
    }

    pub fn set(&self, value: f32) {
        self.0.fetch_max(value.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TextureSource {
    pub texture: Option<(PackageId, usize)>,
    pub opacity: Option<Opacity>,
    pub base_picture: BasePicture,
    pub wet: Option<(PackageId, usize)>,
    pub combine: Option<CombineSource>,
    pub stages: Option<(PackageId, usize)>,
    pub cube_base: bool,
    pub glow: Option<GlowSource>,
    pub detail: Option<(PackageId, usize)>,
    pub specular: Option<SpecularSource>,
    pub switch: Option<(PackageId, usize)>,
}

impl TextureSource {
    fn separate_reflection_mask(self) -> bool {
        self.opacity.is_some() || matches!(self.base_picture, BasePicture::Original | BasePicture::Coverage) || self.stages.is_some()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BasePicture {
    #[default]
    LastMask,
    Original,
    Coverage,
    GlowOverOpacity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Opacity {
    Texture((PackageId, usize)),
    Constant(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlowSource {
    /// The glow colour and its mask.
    Baked([(PackageId, usize); 2]),
    /// The mask of a second pass that repeats the staged colour without light.
    StageMask((PackageId, usize)),
    DiffuseMask((PackageId, usize)),
    /// A colour with its own coordinates, blended over the lit base by the mask in the base alpha.
    Moving { color: (PackageId, usize), mask: (PackageId, usize) },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SpecularSource {
    pub picture: StagePicture,
    pub combine: Option<CombineSource>,
    pub env_map: Option<u8>,
    pub mask: SpecularMask,
    /// Multiplies the colour of a cube. 255 leaves a channel as it is.
    pub tint: Option<[u16; 3]>,
    pub stages: Option<(PackageId, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpecularMask {
    None,
    BaseAlpha,
    Texture((PackageId, usize)),
    Constant(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CombineSource {
    pub ops: CombineOps,
    pub material1: (PackageId, usize),
    pub material2: (PackageId, usize),
    pub mask: MaskInput<(PackageId, usize)>,
}

struct Walk {
    texture: Option<(PackageId, usize)>,
    opacity: Option<(PackageId, i32)>,
    wet: Option<(PackageId, usize)>,
    combiner: Option<(PackageId, usize)>,
    glow: Option<(PackageId, p2_assets::GlowLayer)>,
    detail: Option<(PackageId, i32)>,
    specular: Option<(PackageId, p2_assets::SpecularLayer)>,
    cube: Option<(PackageId, usize)>,
    switch: Option<(PackageId, usize)>,
    stop: Option<(PackageId, usize, p2_assets::StopKind)>,
}

impl Walk {
    fn stage_picture(&self) -> Option<StagePicture> {
        Some(StagePicture { texture: self.cube.or(self.texture)?, cube: self.cube.is_some(), wet: self.wet })
    }
}

pub struct SectionTexture {
    pub picture: Picture,
    pub glow: Option<Picture>,
    pub detail: Option<Picture>,
    pub specular: Option<(Picture, SpecularParams)>,
    pub state: RenderState,
}

pub struct UnlitPicture {
    pub picture: Picture,
    pub state: RenderState,
    pub clamp: [bool; 2],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TileStyle {
    Masked,
    Translucent,
}

pub struct SourceLayers {
    pub picture: Picture,
    pub glow: Option<Picture>,
}

pub struct Picture {
    image: Image,
    animation: Option<ImageAnimation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MovieTexture {
    pub path: String,
    pub file: String,
    pub frame_rate: i32,
}

pub enum ImageAnimation {
    Movie(Box<MovieTexture>),
    Flipbook(Flipbook),
    Procedural(Box<ProceduralSource>),
    Projector(Box<ProjectorUv>),
}

pub struct ParsedTexture {
    pub texture: Texture,
    pub palette: Option<Vec<[u8; 4]>>,
}

pub struct Flipbook {
    frames: Vec<Vec<u8>>,
    clock: FlipbookClock,
}

impl From<ProceduralSource> for ImageAnimation {
    fn from(procedural: ProceduralSource) -> Self {
        Self::Procedural(Box::new(procedural))
    }
}

impl From<Flipbook> for ImageAnimation {
    fn from(flipbook: Flipbook) -> Self {
        Self::Flipbook(flipbook)
    }
}

impl ImageAnimation {
    pub fn tick(&mut self, delta: f32, seconds: f64) -> bool {
        match self {
            Self::Movie(_) => false,
            Self::Flipbook(flipbook) => flipbook.clock.tick(delta),
            Self::Procedural(procedural) => procedural.tick(delta, crate::texture_quality().no_fractal_anim),
            Self::Projector(uv) => uv.tick(seconds),
        }
    }

    pub fn write(&self, data: &mut [u8]) {
        match self {
            Self::Movie(_) => {}
            Self::Procedural(procedural) => procedural.write(data),
            Self::Projector(uv) => uv.write(data),
            Self::Flipbook(flipbook) => {
                if let Some(frame) = flipbook.frames.get(flipbook.clock.shown()).filter(|frame| frame.len() == data.len()) {
                    data.copy_from_slice(frame);
                }
            }
        }
    }
}

impl Picture {
    pub fn still(image: Image) -> Self {
        Self { image, animation: None }
    }

    pub fn image(&self) -> &Image {
        &self.image
    }

    pub fn into_parts(self) -> (Image, Option<ImageAnimation>) {
        (self.image, self.animation)
    }

    pub fn sync_flipbook(&mut self, source: &ImageAnimation) {
        if let (Some(ImageAnimation::Flipbook(target)), ImageAnimation::Flipbook(source)) = (&mut self.animation, source)
            && target.frames.len() == source.frames.len()
            && let Some(data) = self.image.data.as_mut()
        {
            target.clock.clone_from(&source.clock);
            data.copy_from_slice(&target.frames[target.clock.shown()]);
        }
    }

    pub fn into_first_frame(self) -> Image {
        self.image
    }

    fn new(mut image: Image, animation: Option<impl Into<ImageAnimation>>) -> Self {
        let animation = animation.map(Into::into);
        if animation.is_some() {
            image.asset_usage = bevy::asset::RenderAssetUsages::all();
        }
        Self { image, animation }
    }

    /// Changes every frame, mip and palette entry. The image must not be compressed.
    fn map_texels(&mut self, change: impl Fn(&mut [u8; 4])) {
        let change_all = |data: &mut [u8]| data.as_chunks_mut::<4>().0.iter_mut().for_each(&change);
        match &mut self.animation {
            Some(ImageAnimation::Flipbook(flipbook)) => flipbook.frames.iter_mut().for_each(|frame| change_all(frame)),
            Some(ImageAnimation::Procedural(procedural)) => procedural.palette.iter_mut().for_each(&change),
            Some(ImageAnimation::Movie(_)) => self.animation = None,
            Some(ImageAnimation::Projector(_)) => return,
            None => {}
        }
        if let Some(data) = self.image.data.as_mut() {
            change_all(data);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecularMode {
    Add = 1,
    BaseAlpha = 2,
    Constant = 3,
    GlowAlpha = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpecularCoords {
    Cube = 0,
    EnvMap = 1,
    BaseUv = 2,
    /// The renderer runs `SpecularSource::stages`. `specular_params` describes the fallback and never returns this.
    Staged = 3,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpecularParams {
    pub mode: SpecularMode,
    pub world: bool,
    pub constant: f32,
    pub coords: SpecularCoords,
}

pub fn specular_params(source: TextureSource) -> Option<SpecularParams> {
    let specular = source.specular?;
    let (mode, constant) = match specular.mask {
        SpecularMask::None => (SpecularMode::Add, 1.0),
        SpecularMask::BaseAlpha if source.opacity.is_some() => (SpecularMode::GlowAlpha, 1.0),
        SpecularMask::Texture(_) if source.separate_reflection_mask() => (SpecularMode::GlowAlpha, 1.0),
        SpecularMask::BaseAlpha | SpecularMask::Texture(_) => (SpecularMode::BaseAlpha, 1.0),
        SpecularMask::Constant(alpha) => (SpecularMode::Constant, f32::from(alpha) / 255.0),
    };
    // Without a `TexEnvMap` a cube is a camera-space env map and a 2D texture reads the UVs (unverified).
    let coords = match (specular.picture.cube, specular.env_map) {
        (true, _) => SpecularCoords::Cube,
        (false, Some(_)) => SpecularCoords::EnvMap,
        (false, None) => SpecularCoords::BaseUv,
    };
    Some(SpecularParams { mode, world: specular.env_map == Some(0), constant, coords })
}

pub fn export_reference(export: usize) -> i32 {
    export as i32 + 1
}

fn export_index(reference: i32) -> Option<usize> {
    usize::try_from(reference).ok()?.checked_sub(1)
}

impl Library {
    pub fn new(user_data: Option<PathBuf>) -> Self {
        Self { games: FxHashMap::default(), user_data }
    }

    pub fn system_of(root: &Path, package: &str) -> PathBuf {
        let pl_system = root.join(PARADISE_LOST_FOLDER).join(SYSTEM_FOLDER);
        if package.to_lowercase().starts_with("paradise lost\\") && pl_system.is_dir() {
            pl_system
        } else {
            root.join(SYSTEM_FOLDER)
        }
    }

    pub fn game(&mut self, system: &Path) -> Option<&mut Game> {
        self.games.get_mut(system)
    }

    pub fn open(&mut self, root: &Path, package: &str) -> Result<(&mut Game, PackageId), LoadError> {
        let system = Self::system_of(root, package);
        let relaunches = p2_package::relaunches();
        let built = || -> Result<Game, LoadError> {
            let copies = self.user_data.as_deref().map(|data| game_folder_of(data, root, &system));
            let loader = Game::script_loader(&system, self.user_data.clone(), copies.as_deref())?;
            Ok(Game { loader, system: system.clone(), layouts: LayoutCache::default(), switches: SwitchWalk::default(), stage_programs: Arc::default(), textures: Arc::default(), resident: Arc::default(), relaunches })
        };
        let game = match self.games.entry(system.clone()) {
            std::collections::hash_map::Entry::Occupied(entry) => {
                let game = entry.into_mut();
                if game.relaunches != relaunches {
                    *game = built()?;
                }
                game
            }
            std::collections::hash_map::Entry::Vacant(entry) => entry.insert(built()?),
        };

        let path = root.join(package);
        let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let found = game.loader.find(name).map(Path::to_path_buf);
        if !found.is_some_and(|found| same_file(&found, &path)) {
            return Err(LoadError::NotOnSearchPaths { name: name.to_owned() });
        }
        let id = game.loader.load(name)?;
        Ok((game, id))
    }
}

impl Game {
    pub fn script_loader(system: &Path, user_data: Option<PathBuf>, copies: Option<&Path>) -> Result<Loader, ResolveError> {
        let beside_exe = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.to_path_buf()));
        let own: Vec<String> = [user_data, beside_exe]
            .into_iter()
            .flatten()
            .map(|dir| dir.join("Packages").join("*.u").to_string_lossy().into_owned())
            .collect();
        let mut loader = Loader::open_with_ini(system, p2_package::system_ini_path(system, p2_package::launch_options_for(system).ini.as_deref()), copies, &own)?;
        loader.load_scripts()?;
        Ok(loader)
    }

    pub fn add_map(mut loader: Loader, map: &str, progress: &LoadProgress) -> Result<(Arc<Loader>, PackageId), ResolveError> {
        let id = loader.load(map)?;
        loader.load_imports_with(id, |done, known| progress.set(0.02 * done as f32 / known as f32))?;
        loader.load_imported(&[p2_assets::MeshAnimation::CLASS, p2_assets::SKELETAL_MESH_CLASS, "Texture"])?;
        progress.set(0.02);
        Ok((Arc::new(loader), id))
    }

    pub fn adopt(&mut self, clone: &Self) {
        self.loader.adopt(&clone.loader);
    }

    pub fn forget_textures(&mut self) {
        self.textures = Arc::default();
    }

    pub fn frozen_clone(&self) -> Self {
        let mut game = self.clone();
        game.loader.freeze();
        game
    }

    pub fn adopt_loader(&mut self, loader: &Loader) {
        self.loader.adopt(loader);
    }

    pub fn same_package(&self, other: &Self, id: PackageId) -> Option<PackageId> {
        self.loader.loaded_id(&other.loader.package(id).name)
    }

    pub fn export_by_path(&mut self, path: &str) -> Option<(PackageId, usize)> {
        self.loader.export_by_path(path).ok().flatten()
    }

    pub fn export_by_path_of_class(&mut self, path: &str, class: &str) -> Option<(PackageId, usize)> {
        self.loader.export_by_path_of_class(path, class).ok().flatten()
    }

    pub fn package_name(&self, id: PackageId) -> &str {
        &self.loader.package(id).name
    }

    pub fn data(&self, id: PackageId) -> (&Package, &[u8]) {
        let loaded = self.loader.package(id);
        (&loaded.package, &loaded.data)
    }

    pub fn objects(&self) -> Objects<'_, Loader> {
        Objects::new(&self.loader)
    }

    fn with_objects<T>(&mut self, id: PackageId, read: impl for<'a> FnOnce(&mut Objects<'a, Loader>, Source<'a>) -> T) -> T {
        let loaded = self.loader.package(id);
        let mut objects = Objects::with_layout_cache(&self.loader, std::mem::take(&mut self.layouts));
        let value = read(&mut objects, Source { package: &loaded.package, data: &loaded.data });
        self.layouts = objects.into_layout_cache();
        value
    }

    pub fn export_of(&mut self, id: PackageId, reference: i32) -> Option<(PackageId, usize)> {
        match self.loader.resolve(id, reference).ok()?? {
            Resolved { package, export: Some(export) } => Some((package, export)),
            Resolved { export: None, .. } => None,
        }
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}
