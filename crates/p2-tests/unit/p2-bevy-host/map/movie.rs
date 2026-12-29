use super::*;
use bevy::ecs::world::{CommandQueue, World};
use bevy::tasks::TaskPool;
use p2_bevy_assets::TextureDecode;
use p2_bevy_assets::library::{Game, Library};
use p2_package::PackageId;
use p2_test_package::{DefaultValue, PackageBuilder, PropertyType};

#[test]
fn only_a_movie_texture_needs_sizes_that_are_powers_of_two() {
    assert!(Sizes::PowersOfTwo.allow([256, 128]));
    assert!(!Sizes::PowersOfTwo.allow([320, 256]));
    assert!(Sizes::Any.allow([320, 240]));
}

const SIDE: u16 = 16;
const GREY: ([u8; 4], u8) = ([128, 128, 128, 255], 0);
const RED: ([u8; 4], u8) = ([254, 0, 0, 255], 1);
const POSTER: [u8; 4] = [200, 20, 10, 255];
const CLIP: usize = 0;
const TRAILER: usize = 1;
const PATHS: [&str; 2] = ["Clips.Reels.Clip", "Clips.Reels.Trailer"];
const FILE: &str = "Clip.roq";
const NEXT_FRAME: f32 = 0.05;

fn chunk(id: u16, arg: u16, payload: &[u8]) -> Vec<u8> {
    [&id.to_le_bytes()[..], &(payload.len() as u32).to_le_bytes(), &arg.to_le_bytes(), payload].concat()
}

fn info(width: u16) -> Vec<u8> {
    let payload: Vec<u8> = [width, SIDE, 8, 4].iter().flat_map(|value| value.to_le_bytes()).collect();
    chunk(0x1001, 0, &payload)
}

fn frame(width: u16, (_, cell): ([u8; 4], u8)) -> Vec<u8> {
    let mut payload = Vec::new();
    for row in vec![cell; usize::from(width / SIDE) * 4].chunks(8) {
        payload.extend(0xAAAAu16.to_le_bytes());
        payload.extend(row);
    }
    chunk(0x1011, 0, &payload)
}

fn roq(width: u16, frames: &[([u8; 4], u8)]) -> Vec<u8> {
    let mut bytes = vec![0x84, 0x10, 0xFF, 0xFF, 0xFF, 0xFF, 30, 0];
    bytes.extend(info(width));
    let cells = [&[128; 6][..], &[76, 76, 76, 76, 85, 255], &[0, 0, 0, 0, 1, 1, 1, 1]].concat();
    bytes.extend(chunk(0x1002, 0x0202, &cells));
    bytes.extend(frames.iter().flat_map(|&texel| frame(width, texel)));
    bytes
}

fn player(sizes: Sizes, bytes: Vec<u8>) -> Player {
    let bytes: Arc<[u8]> = bytes.into();
    let decoder = RoqDecoder::from_shared(Arc::clone(&bytes)).unwrap();
    Player::new(Opened { bytes, decoder }, sizes, 30)
}

fn filled(texel: [u8; 4]) -> Vec<u8> {
    texel.repeat(usize::from(SIDE) * usize::from(SIDE))
}

struct Stage {
    root: PathBuf,
    game: Game,
    clips: [(PackageId, i32); 2],
    world: World,
    movies: Movies,
    images: Assets<Image>,
    animated: AnimatedImages,
}

impl Stage {
    fn new(tag: &str, file: &str, bytes: Option<Vec<u8>>) -> Self {
        AsyncComputeTaskPool::get_or_init(TaskPool::default);
        let mut p = PackageBuilder::new("Clips");
        let texture = p.class("Texture", None);
        p.property(texture, "Format", PropertyType::Byte, 0);
        let movie = p.class("MovieTexture", Some(texture));
        p.property(movie, "MovieFilename", PropertyType::Str, 0);
        let group = p.class("Package", None);
        let group = p.object(group, "Reels");
        let clips = ["Clip", "Trailer"].map(|name| {
            let clip = p.texture(movie, name, vec![([SIDE.into(); 2], [10, 20, 200, 255].repeat(256))]);
            p.set_outer(clip, group);
            p.default_value(clip, "Format", DefaultValue::Byte(5));
            p.default_value(clip, "MovieFilename", DefaultValue::Str(file.to_owned()));
            clip
        });
        let system = p.write_to_temp(&format!("host-movie-{tag}/System")).unwrap();
        std::fs::write(system.join("Default.ini"), "[Core.System]\nPaths=*.u\n").unwrap();
        let root = system.parent().unwrap().to_owned();
        if let Some(bytes) = bytes {
            let path = movie_file(&root, file).unwrap();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let mut library = Library::new(None);
        let (game, id) = library.open(&root, "System/Clips.u").unwrap();
        let game = game.clone();
        Self { root, game, clips: clips.map(|clip| (id, clip)), world: World::new(), movies: Movies::default(), images: Assets::default(), animated: AnimatedImages::default() }
    }

    fn surface(&mut self, clip: usize) -> Handle<Image> {
        let (package, material) = self.clips[clip];
        let (source, _) = self.game.material_source(package, material).unwrap();
        let picture = self.game.source_layers(source, TextureDecode::Keep).unwrap().picture;
        self.animated.add_picture(&mut self.images, picture)
    }

    fn step(&mut self, delta: f32, scripted: &[(String, ObjectId, MovieState)]) -> Vec<String> {
        let mut queue = CommandQueue::default();
        let mut commands = Commands::new(&mut queue, &self.world);
        let attached = self.movies.present_scripted(scripted, &mut commands, &mut self.images, &mut self.animated);
        self.movies.update_scenes(&self.root, delta, scripted, &mut commands, &mut self.images, &mut self.animated);
        queue.apply(&mut self.world);
        attached
    }

    fn add_script_picture(&mut self, movie: ObjectId) {
        let image = self.images.add(black_image(SIDE.into(), SIDE.into()));
        self.movies.pictures.insert(movie, ScriptPicture { image, drawn: Drawn::Nothing });
    }

    fn draw(&mut self, movie: ObjectId, bytes: Vec<u8>) {
        let mut reel = player(Sizes::Any, bytes);
        assert_eq!(reel.advance(0.0, AtEnd::Stop), Advance::NewFrame);
        self.movies.pictures.get_mut(&movie).unwrap().draw(&reel, &mut self.images);
    }

    fn open(&mut self) {
        self.step(0.0, &[]);
        let opened = Instant::now();
        for scene in &self.movies.scenes {
            while matches!(&scene.state, SceneState::Opening(task) if !task.is_finished()) {
                assert!(opened.elapsed() < std::time::Duration::from_secs(10), "movie open did not finish");
                std::thread::yield_now();
            }
        }
        self.step(0.0, &[]);
    }

    fn pixels(&self, image: &Handle<Image>) -> Vec<u8> {
        self.images.get(image).unwrap().data.clone().unwrap()
    }
}

#[test]
fn a_looping_player_keeps_its_last_frame_until_the_first_one_returns() {
    let mut reel = player(Sizes::PowersOfTwo, roq(SIDE, &[RED, GREY]));
    for (delta, advance, texel) in [
        (0.0, Advance::NewFrame, RED.0),
        (0.0, Advance::Unchanged, RED.0),
        (NEXT_FRAME, Advance::NewFrame, GREY.0),
        (NEXT_FRAME, Advance::Unchanged, GREY.0),
        (0.0, Advance::NewFrame, RED.0),
        (f32::MAX, Advance::NewFrame, GREY.0),
        (0.0, Advance::NewFrame, RED.0),
    ] {
        assert_eq!(reel.advance(delta, AtEnd::Rewind), advance);
        assert_eq!(reel.decoder.pixels(), filled(texel));
    }
}

#[test]
fn stop_at_end_cancels_a_rewind_before_the_first_frame_of_the_next_loop() {
    let mut reel = player(Sizes::PowersOfTwo, roq(SIDE, &[RED, GREY]));
    assert_eq!(reel.advance(f32::MAX, AtEnd::Rewind), Advance::NewFrame);
    assert_eq!(reel.advance(0.0, AtEnd::Stop), Advance::Ended);
    assert_eq!(reel.decoder.pixels(), filled(GREY.0));
}

#[test]
fn a_late_update_shows_the_last_frame_before_the_movie_ends() {
    let mut reel = player(Sizes::Any, roq(SIDE, &[RED, GREY]));
    assert_eq!(reel.advance(f32::MAX, AtEnd::Stop), Advance::NewFrame);
    assert_eq!(reel.decoder.pixels(), filled(GREY.0));
    assert_eq!(reel.advance(0.0, AtEnd::Stop), Advance::Ended);
}

#[test]
fn a_damaged_movie_shows_its_last_good_frame_and_ends_even_when_it_loops() {
    let mut cut = roq(SIDE, &[RED, GREY]);
    cut.truncate(cut.len() - 1);
    let mut broken = roq(SIDE, &[RED]);
    broken.extend(chunk(0x1002, 0x0202, &[0; 3]));
    broken.extend(frame(SIDE, GREY));
    for bytes in [cut, broken] {
        for at_end in [AtEnd::Rewind, AtEnd::Stop] {
            for first in [0.0, f32::MAX] {
                let mut reel = player(Sizes::Any, bytes.clone());
                assert_eq!(reel.advance(first, at_end), Advance::NewFrame);
                assert_eq!(reel.decoder.pixels(), filled(RED.0));
                assert_eq!(reel.advance(NEXT_FRAME, at_end), Advance::Ended);
            }
        }
    }
    for at_end in [AtEnd::Rewind, AtEnd::Stop] {
        assert_eq!(player(Sizes::Any, roq(SIDE, &[])).advance(0.0, at_end), Advance::Ended);
    }
}

#[test]
fn a_movie_that_changes_size_ends_only_where_the_new_size_is_not_allowed() {
    for (sizes, width, advance) in [
        (Sizes::PowersOfTwo, 48, Advance::Ended),
        (Sizes::PowersOfTwo, 32, Advance::NewFrame),
        (Sizes::Any, 48, Advance::NewFrame),
    ] {
        let mut reel = player(sizes, [roq(SIDE, &[RED]), info(width), frame(width, GREY)].concat());
        assert_eq!(reel.advance(0.0, AtEnd::Rewind), Advance::NewFrame);
        assert_eq!(reel.advance(NEXT_FRAME, AtEnd::Rewind), advance);
        assert_eq!(reel.size(), [width, SIDE].map(u32::from));
        if advance == Advance::NewFrame {
            assert_eq!(reel.decoder.pixels(), GREY.0.repeat(usize::from(width) * usize::from(SIDE)));
        }
    }
    let mut reel = player(Sizes::Any, [roq(SIDE, &[RED]), info(32)].concat());
    assert_eq!(reel.advance(0.0, AtEnd::Rewind), Advance::NewFrame);
    assert_eq!(reel.advance(NEXT_FRAME, AtEnd::Rewind), Advance::Ended);
}

#[test]
fn surfaces_of_one_texture_share_a_silent_player_that_leaves_with_the_last_of_them() {
    let mut stage = Stage::new("shared", FILE, Some(roq(SIDE, &[RED, GREY])));
    stage.open();
    assert!(stage.movies.scenes.is_empty());

    let first = stage.surface(CLIP);
    stage.open();
    assert_eq!(stage.pixels(&first), filled(POSTER));
    stage.step(0.0, &[]);
    assert_eq!(stage.pixels(&first), filled(RED.0));

    let late = stage.surface(CLIP);
    assert_eq!(stage.pixels(&late), filled(POSTER));
    stage.step(0.0, &[]);
    assert_eq!(stage.pixels(&late), filled(RED.0));
    stage.step(NEXT_FRAME, &[]);
    assert_eq!([&first, &late].map(|image| stage.pixels(image)), [filled(GREY.0), filled(GREY.0)]);
    assert_eq!((stage.movies.scenes.len(), stage.images.len()), (1, 2));
    assert!(stage.movies.playing.is_empty() && stage.movies.pictures.is_empty());

    stage.animated = AnimatedImages::default();
    stage.step(0.0, &[]);
    assert!(stage.movies.scenes.is_empty());
}

#[test]
fn every_texture_of_a_scripted_movie_shows_its_one_picture() {
    const MOVIE: ObjectId = ObjectId(7);
    const OTHER: ObjectId = ObjectId(8);
    let paths = PATHS.map(str::to_uppercase);
    let report = |movies: &[(usize, ObjectId)]| movies.iter().map(|&(clip, movie)| (paths[clip].clone(), movie, MovieState::default())).collect::<Vec<_>>();
    let mut stage = Stage::new("scripted", FILE, Some(roq(SIDE, &[RED, GREY])));
    let surfaces = [CLIP, TRAILER].map(|clip| stage.surface(clip));
    let shown = |stage: &Stage| surfaces.each_ref().map(|image| stage.pixels(image));
    stage.open();
    assert_eq!(stage.movies.scenes.len(), 2);

    stage.add_script_picture(MOVIE);
    assert_eq!(stage.step(0.0, &report(&[(CLIP, MOVIE)])), paths[..1]);
    assert_eq!(stage.movies.scenes.len(), 1);
    assert_eq!(shown(&stage), [filled(POSTER), filled(RED.0)]);
    stage.draw(MOVIE, roq(SIDE, &[GREY]));
    assert!(stage.step(0.0, &report(&[(CLIP, MOVIE)])).is_empty());
    assert_eq!(shown(&stage), [filled(GREY.0), filled(RED.0)]);

    let both = report(&[(CLIP, MOVIE), (TRAILER, MOVIE)]);
    assert_eq!(stage.step(0.0, &both), paths[1..]);
    assert!(stage.movies.scenes.is_empty());
    assert_eq!(shown(&stage), [filled(GREY.0), filled(GREY.0)]);
    stage.draw(MOVIE, roq(SIDE, &[RED]));
    assert!(stage.step(0.0, &both).is_empty());
    assert_eq!(shown(&stage), [filled(RED.0), filled(RED.0)]);
    let late = [CLIP, TRAILER].map(|clip| stage.surface(clip));
    assert!(stage.step(NEXT_FRAME, &both).is_empty());
    assert_eq!(late.each_ref().map(|image| stage.pixels(image)), [filled(RED.0), filled(RED.0)]);

    stage.add_script_picture(OTHER);
    stage.draw(OTHER, roq(SIDE, &[GREY]));
    assert_eq!(stage.step(0.0, &report(&[(CLIP, MOVIE), (TRAILER, OTHER)])), paths[1..]);
    assert_eq!(shown(&stage), [filled(RED.0), filled(GREY.0)]);
    assert_eq!(stage.step(0.0, &both), paths[1..]);
    assert_eq!(shown(&stage), [filled(RED.0), filled(RED.0)]);
    assert!(!stage.movies.pictures.contains_key(&OTHER));
}

#[test]
fn a_new_size_or_picture_reaches_the_canvas_paths_and_leaving_the_map_forgets_them() {
    const MOVIE: ObjectId = ObjectId(7);
    let both = PATHS.map(|path| (path.to_owned(), MOVIE, MovieState::default()));
    let mut stage = Stage::new("canvas", FILE, None);
    stage.add_script_picture(MOVIE);
    assert_eq!(stage.step(0.0, &both), PATHS);
    stage.draw(MOVIE, roq(32, &[RED]));
    assert_eq!(stage.step(0.0, &both), PATHS);
    assert!(stage.movies.painted.values().all(|(_, size)| *size == [32, u32::from(SIDE)]));
    assert!(stage.step(0.0, &both).is_empty());

    stage.add_script_picture(MOVIE);
    assert_eq!(stage.step(0.0, &both), PATHS);
    let replayed = &stage.movies.pictures[&MOVIE].image;
    assert!(stage.movies.painted.values().all(|(image, _)| image == replayed));

    let mut queue = CommandQueue::default();
    stage.movies.stop(&mut Commands::new(&mut queue, &stage.world));
    assert!(stage.movies.painted.is_empty() && stage.movies.pictures.is_empty());
}

#[test]
fn a_movie_that_cannot_play_keeps_the_poster_and_is_not_tried_again() {
    for (tag, file, bytes) in [
        ("missing", "Missing.roq", None),
        ("outside", "../Clip.roq", None),
        ("not-roq", FILE, Some(b"not a movie".to_vec())),
        ("wide", FILE, Some(roq(48, &[RED]))),
        ("empty", FILE, Some(roq(SIDE, &[]))),
    ] {
        let mut stage = Stage::new(tag, file, bytes);
        let surface = stage.surface(CLIP);
        stage.open();
        for _ in 0..3 {
            stage.step(NEXT_FRAME, &[]);
            assert!(matches!(stage.movies.scenes[..], [SceneMovie { state: SceneState::Failed, .. }]), "{tag}");
        }
        assert_eq!(stage.pixels(&surface), filled(POSTER), "{tag}");
    }
}

#[test]
fn a_saved_movie_name_stays_inside_the_movies_folder() {
    let root = Path::new("game");
    let folder = root.join(MOVIES_FOLDER);
    for name in ["Reels/Clip.roq", "Reels\\Clip.roq"] {
        assert_eq!(movie_file(root, name), Some(folder.join("Reels").join(FILE)));
    }
    assert_eq!(movie_file(root, "..Clip.roq"), Some(folder.join("..Clip.roq")));
    for name in ["", "/Clip.roq", "\\\\host\\Clip.roq", "C:Clip.roq", "C:\\Clip.roq", "../Clip.roq", "Reels\\..\\..\\Clip.roq", "Reels/.. /Clip.roq", "Reels//Clip.roq"] {
        assert_eq!(movie_file(root, name), None, "{name}");
    }
}
