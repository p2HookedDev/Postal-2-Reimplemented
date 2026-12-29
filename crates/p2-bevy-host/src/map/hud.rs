use super::*;

pub(super) mod canvas;
pub(super) mod canvas_actors;
pub(super) mod loading;
mod weapon_motion;
use p2_assets::MaterialClass;
use p2_bevy_assets::{texture_to_masked_ui_image, texture_to_ui_image};
use p2_render::hud::canvas::{CanvasFont, CanvasImage, CanvasSource, TileStyle};

const FIRST_READS: [std::time::Duration; 2] = [std::time::Duration::from_millis(1), std::time::Duration::from_millis(8)];
const FONT_CLASS: &str = "Font";
const CLASS_CLASS: &str = "Class";

#[derive(Resource, Default)]
pub struct Hud {
    motion: weapon_motion::WeaponMotion,
    placed: FxHashMap<crate::play::DrawKey, canvas_actors::ModelDraw>,
    /// In drawing order, which the numbers in `placed` do not keep: they count direct calls before attached ones.
    emitters: FxHashMap<ObjectId, Vec<canvas_actors::CanvasEmitter>>,
    sprites: FxHashMap<crate::play::DrawKey, canvas_actors::sprites::CanvasSprite>,
    last_shot_weapon: Option<ObjectId>,
    pub(super) movies: Movies,
    pub(super) hud_assets: HudAssets,
    pub(super) canvas_actors: Vec<CanvasActor>,
    pub(super) progress_bar_read: bool,
    pub(super) boot_cover: Option<BootCover>,
    painted_at: Option<std::time::Instant>,
    first_reads_left: std::time::Duration,
}

impl Hud {
    pub(super) fn leave_map(&mut self, map: Option<&str>, commands: &mut Commands) {
        if let Some(map) = map {
            self.hud_assets.fonts.retain(|path, _| !p2_render::hud::canvas::in_package(path, map));
            self.hud_assets.textures.retain(|path, _| !p2_render::hud::canvas::in_package(path, map));
        }
        self.movies.stop(commands);
        self.canvas_actors.clear();
        self.placed.clear();
        self.emitters.clear();
        self.sprites.clear();
        self.motion = Default::default();
        self.last_shot_weapon = None;
    }

    pub(super) fn start_frame(&mut self, now: std::time::Instant) {
        let [least, most] = FIRST_READS;
        self.first_reads_left = self.painted_at.replace(now).map_or(most, |before| ((now - before) / 2).clamp(least, most));
    }

    fn first_read<T>(&mut self, read: impl FnOnce(&mut Self) -> T) -> Option<T> {
        if self.first_reads_left.is_zero() {
            return None;
        }
        let started = std::time::Instant::now();
        let found = read(self);
        self.first_reads_left = self.first_reads_left.saturating_sub(started.elapsed());
        Some(found)
    }
}

const COVER_HOLD: f32 = 1.0;
const COVER_FADE: f32 = 0.5;

#[derive(Default)]
pub(super) struct BootCover {
    shown: f32,
    faded: Option<f32>,
}

impl BootCover {
    pub(super) fn opacity(&mut self, seconds: f32, scene_started: bool) -> f32 {
        self.shown += seconds;
        match &mut self.faded {
            Some(faded) => *faded += seconds,
            None if scene_started || self.shown >= COVER_HOLD => self.faded = Some(0.0),
            None => {}
        }
        self.faded.map_or(1.0, |faded| (1.0 - faded / COVER_FADE).max(0.0))
    }
}

#[derive(Default)]
pub(super) struct HudAssets {
    fonts: HashMap<String, CanvasFont>,
    textures: HashMap<String, CanvasImage>,
}

impl HudAssets {
    pub(super) fn paths(&self) -> impl Iterator<Item = &String> {
        self.fonts.keys().chain(self.textures.keys())
    }

    pub(super) fn add(&mut self, read: Self) {
        self.fonts.extend(read.fonts);
        self.textures.extend(read.textures);
    }

    pub(super) fn wanted(vm: &Vm<Arc<Loader>>, painted: &HashSet<String>) -> HudWanted {
        let mut found = Vec::new();
        for hud in vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::HUD)) {
            for value in vm.store.properties(hud) {
                object_refs(&value, &mut found);
            }
        }
        let is_font = |id: ObjectId| vm.store.name(vm.store.object(id).class_name).eq_ignore_ascii_case(FONT_CLASS);
        let unpainted = |path: &&str| !painted.contains(*path);
        let materials: HashSet<&str> = found
            .into_iter()
            .filter(|&id| vm.store.object(id).class.is_none() && !is_font(id) && !vm.store.name(vm.store.object(id).class_name).eq_ignore_ascii_case(CLASS_CLASS))
            .map(|id| vm.store.object(id).path.as_str())
            .filter(unpainted)
            .collect();
        let fonts: HashSet<&str> = vm.object_ids().filter(|&id| is_font(id)).map(|id| vm.store.object(id).path.as_str()).filter(unpainted).collect();
        HudWanted { fonts: fonts.into_iter().map(str::to_owned).collect(), materials: materials.into_iter().map(str::to_owned).collect() }
    }
}

pub(super) struct HudWanted {
    fonts: Vec<String>,
    materials: Vec<String>,
}

impl HudWanted {
    pub(super) fn read(self, game: &mut Game, mut add: impl FnMut(Image) -> Handle<Image>) -> HudAssets {
        let mut assets = HudAssets::default();
        for path in self.fonts {
            if let Some(font) = read_hud_font(game, &path, &mut add) {
                assets.fonts.insert(path, font);
            }
        }
        for path in self.materials {
            if let Some(texture) = read_hud_texture(game, &path, &mut add) {
                assets.textures.insert(path, texture);
            }
        }
        assets
    }
}

fn object_refs(value: &p2_unreal::Value, found: &mut Vec<ObjectId>) {
    match value {
        p2_unreal::Value::Object(Some(id)) => found.push(*id),
        p2_unreal::Value::Array(values) | p2_unreal::Value::Struct(values) => values.iter().for_each(|value| object_refs(value, found)),
        _ => {}
    }
}

fn read_hud_font(game: &mut Game, path: &str, mut add: impl FnMut(Image) -> Handle<Image>) -> Option<CanvasFont> {
    let (package, export) = game.export_by_path(path)?;
    let (pkg, data) = game.data(package);
    let font = read_font(pkg, data, &pkg.exports[export]).ok()?;
    let pages = font.textures.iter().map(|&reference| read_ui_image(game, package, reference, &mut add)).collect();
    Some(CanvasFont { font, pages })
}

fn read_hud_texture(game: &mut Game, material: &str, add: impl FnMut(Image) -> Handle<Image>) -> Option<CanvasImage> {
    let (package, export) = game.export_by_path(material)?;
    let reference = export_reference(export);
    let mut found = read_ui_image(game, package, reference, add)?;
    if takes_style(game, (package, export)) {
        found.pass = None;
    }
    if let Some([width, height]) = game.material_size(package, reference) {
        found.texels = egui::vec2(width as f32, height as f32);
    }
    Some(found)
}

fn read_ui_image(game: &mut Game, package: PackageId, reference: i32, mut add: impl FnMut(Image) -> Handle<Image>) -> Option<CanvasImage> {
    let (image, state) = game.ui_texture(package, reference)?;
    let pass = Some(state.frame_blend());
    let size = image.size().as_vec2();
    Some(CanvasImage { image: add(image), texels: egui::vec2(size.x, size.y), pass })
}

fn takes_style(game: &Game, root: (PackageId, usize)) -> bool {
    game.material_class(root).is_some_and(|class| class.is_a(MaterialClass::Texture))
}

fn read_styled_image(game: &mut Game, material: &str, style: TileStyle) -> Option<Image> {
    let (package, export) = game.export_by_path(material).filter(|&root| takes_style(game, root))?;
    let (package, export) = game.material_source(package, export_reference(export))?.0.texture?;
    let parsed = game.texture(package, export_reference(export))?;
    let (texture, palette) = (&parsed.texture, parsed.palette.as_deref());
    match style {
        TileStyle::Masked => texture_to_masked_ui_image(texture, palette),
        TileStyle::Translucent => texture_to_ui_image(texture, palette, true),
    }
}

pub(super) struct LibraryReads<'a> {
    pub(super) session: &'a mut Session,
    pub(super) hud: &'a mut Hud,
}

impl CanvasSource for LibraryReads<'_> {
    fn texture(&mut self, material: &str, images: &mut Assets<Image>) -> Option<Option<CanvasImage>> {
        let Self { session, hud } = self;
        hud.first_read(|hud| {
            let ahead = hud.hud_assets.textures.remove(material);
            ahead.or_else(|| read_hud_texture(open_game(&mut session.library, session.map_system.as_deref())?, material, |image| images.add(image)))
        })
    }

    fn styled_texture(&mut self, material: &str, style: TileStyle, images: &mut Assets<Image>) -> Option<Option<Handle<Image>>> {
        let Self { session, hud } = self;
        hud.first_read(|_| {
            let image = read_styled_image(open_game(&mut session.library, session.map_system.as_deref())?, material, style)?;
            Some(images.add(image))
        })
    }

    fn font(&mut self, path: &str, images: &mut Assets<Image>) -> Option<Option<CanvasFont>> {
        let Self { session, hud } = self;
        hud.first_read(|hud| {
            let ahead = hud.hud_assets.fonts.remove(path);
            ahead.or_else(|| read_hud_font(open_game(&mut session.library, session.map_system.as_deref())?, path, |image| images.add(image)))
        })
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-host/map/hud.rs"]
mod tests;
