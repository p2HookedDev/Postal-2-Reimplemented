use super::*;
use crate::effects::particle_frame::{DrawnActor, DrawnEmitter, EmitterLook, MeshEmitterLook};

const SHARD: Throws = Throws::Pieces(PieceKind::Flat);
const HEAD: Throws = Throws::Pieces(PieceKind::Lump);

#[test]
fn a_blood_hits_specks_and_mist_take_the_blood_ramp() {
    let shader = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/gpu_particles.wesl"));
    assert!(shader.contains("blood_body(STREAK_DEPTH) * lit(in)") && shader.contains("blood_body(mix(MIST_THINNEST, 1.0, density)) * lit(in)"));
}

fn drawn_as(draw_style: DrawStyle, use_direction_as: DirectionUsage) -> EmitterProperties {
    EmitterProperties { draw_style, use_direction_as, ..EmitterProperties::default() }
}

#[test]
fn chunks_and_sparks_are_told_by_the_scripts_textures() {
    let blended = drawn_as(DrawStyle::AlphaBlend, DirectionUsage::None);
    for chunk in ["nathans.Skins.bloodchunks1", "nathans.Skins.darkchunks", "nathans.Skins.concrete1"] {
        assert_eq!(detail_of(chunk, &blended), Some(Throws::Droplets), "{chunk}");
    }
    for head in ["nathans.Skins.skullchunks", "nathans.Skins.brainchunks"] {
        assert_eq!(detail_of(head, &blended), Some(HEAD), "{head}");
    }
    for shard in ["nathans.Skins.glassshards", "AW_Textures.plywoodparts_AW", "nathans.Skins.plywoodparts"] {
        assert_eq!(detail_of(shard, &blended), Some(SHARD), "{shard}");
    }
    assert_eq!(detail_of("nathans.Skins.glassshards", &drawn_as(DrawStyle::AlphaModulate, DirectionUsage::None)), Some(SHARD));
    assert_eq!(detail_of("AW_Textures.plywoodparts_AW", &drawn_as(DrawStyle::AlphaBlend, DirectionUsage::Right)), Some(SHARD));
    assert_eq!(detail_of("nathans.Skins.bloodchunks1", &drawn_as(DrawStyle::Translucent, DirectionUsage::None)), None);
    assert_eq!(detail_of("nathans.Skins.concrete1", &drawn_as(DrawStyle::AlphaModulate, DirectionUsage::None)), Some(Throws::Droplets));
    assert_eq!(detail_of("nathans.Skins.kevlar_chunks", &blended), Some(Throws::Droplets));
    assert_eq!(detail_of("nathans.Skins.glassshards", &drawn_as(DrawStyle::AlphaBlend, DirectionUsage::Normal)), None, "a shard lying where it fell");
    assert_eq!(detail_of("xPatchTex.FX.fusesparkler", &drawn_as(DrawStyle::Brighten, DirectionUsage::None)), Some(SPARK));
    assert_eq!(detail_of("nathans.Skins.bloodimpacts", &blended), None);
    assert_eq!(detail_of("nathans.Skins.smoke5", &blended), None);
    let dot = "nathans.Skins.softwhitedot";
    assert_eq!(detail_of(dot, &drawn_as(DrawStyle::Translucent, DirectionUsage::Up)), Some(SPARK));
    assert_eq!(detail_of(dot, &drawn_as(DrawStyle::Translucent, DirectionUsage::None)), None);
}

#[test]
fn droplets_grow_with_the_level_and_stop_at_zero() {
    for throws in [Throws::Droplets, SHARD, SPARK] {
        assert_eq!(droplets_per_sprite(0, throws), 0);
        assert!(droplets_per_sprite(1, throws) >= 1);
        assert!(droplets_per_sprite(10, throws) > droplets_per_sprite(5, throws));
    }
    assert!(droplets_per_sprite(10, SHARD) > droplets_per_sprite(10, Throws::Droplets));
}

#[test]
fn the_amount_climbs_slower_past_level_five() {
    assert_eq!((amount(0), amount(1), amount(5)), (0.0, 1.0, 5.0));
    assert!((amount(10) - 7.0).abs() < 1e-5, "level 10 throws 70% of twice level 5");
    assert!(amount(6) > amount(5) && amount(6) - amount(5) < amount(5) - amount(4));
}

#[test]
fn a_ninth_texture_finds_no_slot() {
    let mut spawner = Spawner::default();
    let mut images = bevy::asset::Assets::<Image>::default();
    let held: Vec<Handle<Image>> = (0..9).map(|_| images.add(Image::default())).collect();
    let slots: Vec<Option<u32>> = held.iter().map(|image| spawner.slot_of(image)).collect();
    assert_eq!(slots[..8], [0, 1, 2, 3, 4, 5, 6, 7].map(Some));
    assert_eq!(slots[8], None);
    assert_eq!(spawner.slot_of(&held[3]), Some(3));
}

fn rising_sprite() -> SpriteParticle {
    let nowhere = Vector::new(0.0, 0.0, 0.0);
    SpriteParticle {
        location: Vector::new(0.0, 0.0, 4.0),
        previous: nowhere,
        size: [5.0, 5.0],
        up: nowhere,
        right: nowhere,
        color: [255; 4],
        uv: [0.0, 0.25, 1.0, 0.5],
        blend: None,
        serial: 1,
    }
}

#[test]
fn a_shard_is_larger_and_longer_lived_than_a_chunk() {
    let sprite = rising_sprite();
    let half = |throws| thrown(&sprite, &throw_of(throws), 0.02, &mut 7).2;
    let (chunk, shard) = (half(Throws::Droplets), half(SHARD));
    assert!(shard > chunk, "half size {shard} against {chunk}");
    assert!(shard <= throw_of(SHARD).most);
    let chunk_life = droplet(&sprite, &CHUNK, 0, Vec3::ZERO, 0.02, UNLIT, &mut 7).velocity.w;
    assert!(throw_of(SHARD).seconds > 20.0 && throw_of(SHARD).seconds > chunk_life, "lifetime against {chunk_life}");
}

#[test]
fn a_droplet_keeps_its_sprites_motion_and_texture_cell() {
    let light = Vec4::new(1.0, 0.5, 0.0, 0.5);
    let made = droplet(&rising_sprite(), &CHUNK, 2, Vec3::ZERO, 0.02, light, &mut 7);
    assert!(made.velocity.y > 0.0, "a sprite moving up throws upward: {made:?}");
    assert_eq!(made.rect, Vec4::new(0.0, 0.25, 1.0, 0.5));
    assert_eq!(made.shape.x, 2.0);
    assert!((0.3..=3.0).contains(&made.colour.w));
    assert_eq!(made.shape.w, DROPLET_GRAVITY);
    assert_eq!(made.colour.truncate(), Vec3::ONE, "the white sprite's own colour; the room's light stays apart");
    assert_eq!(made.light, light, "the room's light and the sun's share go to the shader as given");
    assert_eq!(made.rest, Vec4::ZERO, "a droplet is born in the air");
}

#[test]
fn no_droplet_outlives_the_longest_life() {
    let mut seed = 3;
    for _ in 0..1000 {
        let made = droplet(&rising_sprite(), &CHUNK, 0, Vec3::ZERO, 0.02, UNLIT, &mut seed);
        assert!(made.velocity.w < LONGEST_DROPLET_LIFE, "lifetime {}", made.velocity.w);
        let blood = droplet(&rising_sprite(), &BLOOD_CHUNK, 0, Vec3::ZERO, 0.02, UNLIT, &mut seed);
        assert!(blood.velocity.w < 0.5 && blood.colour.w <= 0.25, "a blood chunk is a fine, short spatter: {blood:?}");
    }
}

#[test]
fn a_shard_throws_pieces_and_a_chunk_droplets() {
    let mut spawner = Spawner::default();
    let mut images = bevy::asset::Assets::<Image>::default();
    spawner.textures.push(images.add(Image::default()));
    let parent = Entity::PLACEHOLDER;
    spawner.sources.insert((parent, 0), Source { throws: SHARD, slot: 0, blood: false, seen: 0 });
    spawner.sources.insert((parent, 1), Source { throws: Throws::Droplets, slot: 0, blood: false, seen: 0 });
    let emitter = || DrawnEmitter { sprites: vec![rising_sprite()], ..DrawnEmitter::default() };
    let actor = DrawnActor { parent, drawn: true, emitters: vec![emitter(), emitter()], ..DrawnActor::default() };
    let drawn = DrawnParticles { actors: vec![actor], ..DrawnParticles::default() };
    let mut births = PieceBirths::default();
    let droplets = spawner.throw(&drawn, 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut births);
    assert_eq!(droplets.len() as u32, droplets_per_sprite(5, Throws::Droplets), "only the chunk throws droplets");
    assert_eq!(births.0.len() as u32, droplets_per_sprite(5, SHARD));
    assert!(births.0.iter().all(|birth| birth.half > 0.0 && birth.uv == [0.0, 0.25, 1.0, 0.5] && birth.velocity.z > 0.0), "a rising sprite throws upward in Unreal axes");
    assert!(births.0.iter().all(|birth| birth.kind == PieceKind::Flat && birth.seconds == throw_of(SHARD).seconds));
    assert!(births.1.len() == births.0.len() && births.1.iter().enumerate().all(|(at, &(index, sun))| index == at && sun == Vec4::new(1.0, 1.0, 1.0, 0.0)), "each piece names its place, its white sprite and no sun");
}

#[test]
fn sparks_throw_pieces_and_no_droplets() {
    let mut spawner = Spawner::default();
    let mut images = bevy::asset::Assets::<Image>::default();
    spawner.textures.push(images.add(Image::default()));
    spawner.sources.insert((Entity::PLACEHOLDER, 0), Source { throws: SPARK, slot: 0, blood: false, seen: 0 });
    let emitter = DrawnEmitter { sprites: vec![rising_sprite()], ..DrawnEmitter::default() };
    let actor = DrawnActor { parent: Entity::PLACEHOLDER, drawn: true, emitters: vec![emitter], ..DrawnActor::default() };
    let drawn = DrawnParticles { actors: vec![actor], ..DrawnParticles::default() };
    let mut births = PieceBirths::default();
    let droplets = spawner.throw(&drawn, 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut births);
    assert!(droplets.is_empty());
    assert_eq!(births.0.len() as u32, droplets_per_sprite(5, SPARK));
    assert!(births.0.iter().all(|birth| birth.kind == PieceKind::Spark && birth.seconds == throw_of(SPARK).seconds));
}

#[test]
fn a_heads_skull_and_brain_throw_lumps_and_its_blood_droplets() {
    let mut world = bevy::ecs::world::World::new();
    let head = world.spawn_empty().id();
    let mut images = bevy::asset::Assets::<Image>::default();
    let image = images.add(Image::default());
    let look = |order, name: &str| EmitterLook {
        parent: head,
        order,
        image: image.clone(),
        props: drawn_as(DrawStyle::AlphaBlend, DirectionUsage::None),
        name: name.to_owned(),
        fogless: false,
        after_serial: 0,
    };
    let born = vec![look(0, "nathans.Skins.skullchunks"), look(1, "nathans.Skins.brainchunks"), look(2, "nathans.Skins.bloodchunks1")];
    let mut spawner = Spawner::default();
    spawner.note(&DrawnParticles { born, ..DrawnParticles::default() });
    let emitter = || DrawnEmitter { sprites: vec![rising_sprite()], ..DrawnEmitter::default() };
    let actor = DrawnActor { parent: head, drawn: true, emitters: vec![emitter(), emitter(), emitter()], ..DrawnActor::default() };
    let drawn = DrawnParticles { actors: vec![actor], ..DrawnParticles::default() };
    let mut births = PieceBirths::default();
    let droplets = spawner.throw(&drawn, 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut births);
    let chunks = droplets.iter().filter(|droplet| droplet.shape.y == 0.0).count() as u32;
    assert_eq!(chunks, droplets_per_sprite(5, Throws::Droplets), "the blood throws droplets, its spray besides");
    assert_eq!(births.0.len() as u32, 2 * droplets_per_sprite(5, HEAD));
    assert!(births.0.iter().all(|birth| birth.kind == PieceKind::Lump && birth.seconds == throw_of(HEAD).seconds));
    assert!(spawner.sprays.iter().all(|spray| !matches!(spray.form, SprayForm::Carrier { .. } | SprayForm::Burst { .. })), "retail gore adds nothing");
}

fn look_of(parent: Entity, order: u32, name: &str, image: &Handle<Image>) -> EmitterLook {
    EmitterLook { parent, order, image: image.clone(), props: drawn_as(DrawStyle::AlphaBlend, DirectionUsage::None), name: name.to_owned(), fogless: false, after_serial: 0 }
}

fn meat_of(parent: Entity, order: u32) -> MeshEmitterLook {
    MeshEmitterLook { parent, order, sections: Vec::new(), props: EmitterProperties::default() }
}

fn carriers(spawner: &Spawner) -> Vec<(Vec3, Vec3)> {
    spawner.sprays.iter().filter_map(|spray| if let SprayForm::Carrier { velocity, volume } = spray.form { (volume == LUMP_BLOOD).then_some((spray.at, velocity)) } else { None }).collect()
}

fn bursts(spawner: &Spawner) -> usize {
    spawner.sprays.iter().filter(|spray| matches!(spray.form, SprayForm::Burst { .. })).count()
}

#[test]
fn an_exploded_heads_lumps_carry_blood_where_they_fly_and_its_brain_blows_out_once() {
    let mut world = bevy::ecs::world::World::new();
    let (head, shot) = (world.spawn_empty().id(), world.spawn_empty().id());
    let mut images = bevy::asset::Assets::<Image>::default();
    let image = images.add(Image::default());
    let born = vec![look_of(head, 0, "nathans.Skins.skullchunks", &image), look_of(head, 1, "nathans.Skins.brainchunks", &image), look_of(shot, 0, "nathans.Skins.skullchunks", &image)];
    let mut spawner = Spawner::default();
    spawner.note(&DrawnParticles { born, ..DrawnParticles::default() });
    let drawn_with = |serial| {
        let emitter = || DrawnEmitter { sprites: vec![SpriteParticle { serial, ..rising_sprite() }], ..DrawnEmitter::default() };
        let actor = |parent, emitters| DrawnActor { parent, drawn: true, emitters, ..DrawnActor::default() };
        DrawnParticles { actors: vec![actor(head, vec![emitter(), emitter()]), actor(shot, vec![emitter()])], ..DrawnParticles::default() }
    };
    let mut births = PieceBirths::default();
    let origin = Vec3::new(5.0, 0.0, 0.0);
    let droplets = spawner.throw(&drawn_with(1), 5, Gore::Extra, Some(origin), 0.02, &[], |_| UNLIT, &mut births);
    let per_sprite = droplets_per_sprite(5, HEAD) as usize;
    assert_eq!(births.0.len(), 3 * per_sprite);
    let firsts = [0, per_sprite].map(|at| (Vec3::from(to_bevy(births.0[at].place)) + origin, Vec3::from(to_bevy(births.0[at].velocity))));
    let carried = carriers(&spawner);
    assert!(carried.len() == 2 && carried.iter().zip(firsts).all(|(&(at, velocity), first)| at.distance(first.0) < 1e-3 && velocity.distance(first.1) < 1e-3), "the head's lumps only, a head shot's skull carries none: {carried:?}");
    assert_eq!(bursts(&spawner), HEAD_BLOWOUT.sheets as usize);
    assert_eq!(droplets.iter().filter(|droplet| droplet.shape.y == MIST).count(), 1);
    spawner.sprays.clear();
    spawner.throw(&drawn_with(2), 5, Gore::Extra, Some(origin), 0.02, &[], |_| UNLIT, &mut births);
    assert!(carriers(&spawner).len() == 2 && bursts(&spawner) == 0, "later sprites carry, the blowout was once");
}

#[test]
fn a_blown_up_bodys_chunks_lie_as_lumps_and_carry_blood_with_the_extra_gore_only() {
    let mut world = bevy::ecs::world::World::new();
    let body = world.spawn_empty().id();
    let mut images = bevy::asset::Assets::<Image>::default();
    let image = images.add(Image::default());
    let thrown_with = |gore| {
        let mut spawner = Spawner::default();
        spawner.note(&DrawnParticles { born: vec![look_of(body, 0, "nathans.Skins.bloodchunks1", &image)], born_meshes: vec![meat_of(body, 1)], ..DrawnParticles::default() });
        let emitter = DrawnEmitter { sprites: vec![rising_sprite()], ..DrawnEmitter::default() };
        let drawn = DrawnParticles { actors: vec![DrawnActor { parent: body, drawn: true, emitters: vec![emitter, DrawnEmitter::default()], ..DrawnActor::default() }], ..DrawnParticles::default() };
        let mut births = PieceBirths::default();
        spawner.throw(&drawn, 5, gore, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut births);
        (births, carriers(&spawner).len(), bursts(&spawner))
    };
    let (births, carried, burst) = thrown_with(Gore::Retail);
    assert!(births.0.is_empty() && carried == 0 && burst == 0);
    let (births, carried, burst) = thrown_with(Gore::Extra);
    assert!(births.0.len() as u32 == droplets_per_sprite(5, HEAD) && births.0.iter().all(|birth| birth.kind == PieceKind::Lump && birth.seconds == throw_of(HEAD).seconds));
    assert_eq!((carried, burst), (1, GIB_BLOWOUT.sheets as usize));
}

fn throw_serials(spawner: &mut Spawner, parent: Entity, serials: &[u32]) -> (Vec<Droplet>, PieceBirths) {
    let emitters = serials.iter().map(|&serial| DrawnEmitter { sprites: vec![SpriteParticle { serial, ..rising_sprite() }], ..DrawnEmitter::default() }).chain([DrawnEmitter::default()]).collect();
    let drawn = DrawnParticles { actors: vec![DrawnActor { parent, drawn: true, emitters, ..DrawnActor::default() }], ..DrawnParticles::default() };
    let mut births = PieceBirths::default();
    let droplets = spawner.throw(&drawn, 5, Gore::Extra, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut births);
    (droplets, births)
}

#[test]
fn a_cleared_or_replaced_source_stops_and_its_sibling_throws_on() {
    const CHUNK_NAME: &str = "nathans.Skins.concrete1";
    let parent = bevy::ecs::world::World::new().spawn_empty().id();
    let mut images = bevy::asset::Assets::<Image>::default();
    let [image, ninth] = [(); 2].map(|()| images.add(Image::default()));
    let ends = [
        ("cleared", DrawnParticles { cleared: vec![(parent, 0)], ..DrawnParticles::default() }),
        ("a plain sprite", DrawnParticles { born: vec![look_of(parent, 0, "nathans.Skins.smoke5", &image)], ..DrawnParticles::default() }),
        ("a texture past the last slot", DrawnParticles { born: vec![look_of(parent, 0, CHUNK_NAME, &ninth)], ..DrawnParticles::default() }),
        ("a mesh", DrawnParticles { born_meshes: vec![meat_of(parent, 0)], ..DrawnParticles::default() }),
    ];
    let per_sprite = droplets_per_sprite(5, Throws::Droplets) as usize;
    for (end, ending) in ends {
        let mut spawner = Spawner::default();
        spawner.note(&DrawnParticles { born: [0, 1].map(|order| look_of(parent, order, CHUNK_NAME, &image)).into(), ..DrawnParticles::default() });
        spawner.textures.resize_with(TEXTURE_SLOTS, || images.add(Image::default()));
        let thrown = |spawner: &mut Spawner, serials: &[u32]| throw_serials(spawner, parent, serials).0.len() / per_sprite;
        assert_eq!(thrown(&mut spawner, &[1, 1]), 2);
        spawner.note(&ending);
        assert_eq!(thrown(&mut spawner, &[2, 2]), 1, "{end}: only the sibling");
        spawner.note(&DrawnParticles { born: vec![EmitterLook { after_serial: 2, ..look_of(parent, 0, CHUNK_NAME, &image) }], ..DrawnParticles::default() });
        assert_eq!(thrown(&mut spawner, &[2, 2]), 0, "{end}: the sprites of the pause stay as they are");
        assert_eq!(thrown(&mut spawner, &[3, 2]), 1, "{end}: thrown again once back");
    }
}

#[test]
fn a_refreshed_sprite_keeps_its_wet_class_and_never_bursts_again() {
    let parent = bevy::ecs::world::World::new().spawn_empty().id();
    let mut images = bevy::asset::Assets::<Image>::default();
    let image = images.add(Image::default());
    let body: &[&str] = &["nathans.Skins.bloodchunks1"];
    let head: &[&str] = &["nathans.Skins.skullchunks", "nathans.Skins.brainchunks"];
    for (names, meat, sheets) in [(body, true, GIB_BLOWOUT.sheets), (head, false, HEAD_BLOWOUT.sheets)] {
        for cleared in [vec![], vec![(parent, 0)]] {
            let born = (0..).zip(names).map(|(order, name)| look_of(parent, order, name, &image)).collect();
            let born_meshes = meat.then(|| meat_of(parent, 1)).into_iter().collect();
            let mut spawner = Spawner::default();
            spawner.note(&DrawnParticles { born, born_meshes, ..DrawnParticles::default() });
            throw_serials(&mut spawner, parent, &vec![1; names.len()]);
            assert_eq!((carriers(&spawner).len(), bursts(&spawner)), (names.len(), sheets as usize));
            spawner.sprays.clear();

            spawner.note(&DrawnParticles { cleared, ..DrawnParticles::default() });
            spawner.note(&DrawnParticles { born: vec![EmitterLook { after_serial: 1, ..look_of(parent, 0, names[0], &image) }], ..DrawnParticles::default() });
            let (droplets, births) = throw_serials(&mut spawner, parent, &vec![1; names.len()]);
            assert!(droplets.is_empty() && births.0.is_empty() && spawner.sprays.is_empty(), "the same sprites throw nothing more");
            let (droplets, births) = throw_serials(&mut spawner, parent, &vec![2; names.len()]);
            assert_eq!(births.0.len(), names.len() * droplets_per_sprite(5, HEAD) as usize);
            assert_eq!((carriers(&spawner).len(), spawner.sprays.len()), (names.len(), names.len()), "still wet, with no second burst");
            assert!(droplets.iter().all(|droplet| droplet.shape.y == 0.0));
        }
    }
}

#[test]
fn a_late_first_look_bursts_and_smoke_turned_to_blood_does_not() {
    let parent = bevy::ecs::world::World::new().spawn_empty().id();
    let mut images = bevy::asset::Assets::<Image>::default();
    let image = images.add(Image::default());
    let look = |name, after_serial| DrawnParticles { born: vec![EmitterLook { after_serial, ..look_of(parent, 0, name, &image) }], ..DrawnParticles::default() };
    let waiting = DrawnParticles { cleared: vec![(parent, 0)], ..DrawnParticles::default() };
    for (first, after_serial, mists) in [(waiting, 0, 1), (look("nathans.Skins.smoke5", 0), 1, 0)] {
        let mut spawner = Spawner::default();
        spawner.note(&first);
        assert!(throw_serials(&mut spawner, parent, &[1]).0.is_empty());
        let blood = look("nathans.Skins.bloodchunks1", after_serial);
        spawner.note(&blood);
        let (droplets, _) = throw_serials(&mut spawner, parent, &[1]);
        assert_eq!(droplets.iter().filter(|droplet| droplet.shape.y == MIST).count(), mists);
        assert_eq!((droplets.is_empty(), spawner.sprays.is_empty()), (mists == 0, mists == 0));
        spawner.note(&blood);
        assert!(throw_serials(&mut spawner, parent, &[1]).0.is_empty(), "the same look read twice throws nothing more");
        let (droplets, _) = throw_serials(&mut spawner, parent, &[2]);
        assert_eq!(droplets.len() as u32, droplets_per_sprite(5, Throws::Droplets), "a new sprite throws its chunks alone");
    }
}

#[test]
fn a_sibling_that_comes_or_goes_later_decides_only_the_next_sprites() {
    let parent = bevy::ecs::world::World::new().spawn_empty().id();
    let mut images = bevy::asset::Assets::<Image>::default();
    let image = images.add(Image::default());
    for (name, brain) in [("nathans.Skins.bloodchunks1", None), ("nathans.Skins.skullchunks", Some("nathans.Skins.brainchunks"))] {
        let removed = DrawnParticles { cleared: vec![(parent, 1)], ..DrawnParticles::default() };
        let replaced = DrawnParticles { born: vec![look_of(parent, 1, "nathans.Skins.smoke5", &image)], ..DrawnParticles::default() };
        for ending in [removed, replaced] {
            let mut spawner = Spawner::default();
            let mut carried = |noted: &DrawnParticles, serial| {
                spawner.sprays.clear();
                spawner.note(noted);
                throw_serials(&mut spawner, parent, &[serial]);
                (carriers(&spawner).len(), bursts(&spawner))
            };
            let alone = DrawnParticles { born: vec![look_of(parent, 0, name, &image)], ..DrawnParticles::default() };
            let born = brain.map(|brain| look_of(parent, 1, brain, &image)).into_iter().collect();
            let born_meshes = brain.is_none().then(|| meat_of(parent, 1)).into_iter().collect();
            assert_eq!(carried(&alone, 1), (0, 0), "{name} alone");
            assert_eq!(carried(&DrawnParticles { born, born_meshes, ..DrawnParticles::default() }, 2), (1, 0), "{name} with its sibling, too late to blow out");
            assert_eq!(carried(&ending, 3), (0, 0), "{name} left alone");
        }
    }
}

#[test]
fn turned_off_and_on_again_only_new_sprites_throw_and_none_burst() {
    let parent = bevy::ecs::world::World::new().spawn_empty().id();
    let mut images = bevy::asset::Assets::<Image>::default();
    let image = images.add(Image::default());
    let looks = |after_serial| DrawnParticles {
        born: vec![EmitterLook { after_serial, ..look_of(parent, 0, "nathans.Skins.bloodchunks1", &image) }],
        born_meshes: vec![meat_of(parent, 1)],
        ..DrawnParticles::default()
    };
    let mut spawner = Spawner::default();
    spawner.note(&looks(0));
    assert!(!throw_serials(&mut spawner, parent, &[2]).0.is_empty());
    spawner.forget();
    spawner.sprays.clear();
    spawner.note(&looks(5));
    let (droplets, births) = throw_serials(&mut spawner, parent, &[5]);
    assert!(droplets.is_empty() && births.0.is_empty() && spawner.sprays.is_empty(), "the living sprites throw nothing");
    let (droplets, _) = throw_serials(&mut spawner, parent, &[6]);
    assert_eq!(droplets.len() as u32, droplets_per_sprite(5, Throws::Droplets));
    assert_eq!((carriers(&spawner).len(), spawner.sprays.len()), (1, 1), "wet, with no burst");
}

#[test]
fn actors_of_meshes_alone_are_forgotten_once_gone() {
    let mut world = bevy::ecs::world::World::new();
    let parents: Vec<Entity> = (0..=SOURCES_KEPT).map(|_| world.spawn_empty().id()).collect();
    let mut spawner = Spawner::default();
    spawner.note(&DrawnParticles { born_meshes: parents.iter().map(|&parent| meat_of(parent, 0)).collect(), ..DrawnParticles::default() });
    throw_serials(&mut spawner, parents[0], &[]);
    assert!(spawner.companions.len() == 1 && spawner.companions.contains_key(&(parents[0], 0)));
}

#[test]
fn a_blowout_is_brief_and_its_spatter_and_heavy_drops_carry_blood_from_its_middle() {
    let mut spawner = Spawner::default();
    let made = spawner.blow_out(&GIB_BLOWOUT, Vec3::ONE, Vec3::ONE, UNLIT, 5, 7);
    assert_eq!(made.iter().filter(|droplet| droplet.shape.y == MIST).count(), 1);
    assert_eq!(made.iter().filter(|droplet| droplet.shape.y == STREAK).count(), GIB_BLOWOUT.specks as usize);
    assert!(made.iter().all(|droplet| droplet.velocity.w <= BLOWOUT_SECONDS[1] && droplet.place.truncate() == Vec3::ONE), "gone within a fifth of a second");
    let drops: Vec<f32> = spawner.sprays.iter().filter_map(|spray| if let SprayForm::Drop { velocity, .. } = spray.form { Some(velocity.length()) } else { None }).collect();
    assert_eq!(drops.len() as u32, GIB_BLOWOUT.spatter + GIB_BLOWOUT.heavies);
    assert!(drops[..GIB_BLOWOUT.spatter as usize].iter().all(|&speed| speed >= SPATTER_SPEED[0] - 1e-3), "spatter fast enough to reach the walls");
    assert!(spawner.sprays.iter().all(|spray| spray.at == Vec3::ONE && spray.source == 7 && spray.kind == FluidType::Blood));
}

#[test]
fn a_blood_bursts_first_frame_sprays_once_along_its_hit() {
    let mut spawner = Spawner::default();
    let mut images = bevy::asset::Assets::<Image>::default();
    spawner.textures.push(images.add(Image::default()));
    spawner.sources.insert((Entity::PLACEHOLDER, 0), Source { throws: Throws::Droplets, slot: 0, blood: true, seen: 0 });
    spawner.sources.insert((Entity::PLACEHOLDER, 1), Source { throws: Throws::Droplets, slot: 0, blood: true, seen: 0 });
    let drawn_with = |serial| {
        let emitter = || DrawnEmitter { sprites: vec![SpriteParticle { serial, ..rising_sprite() }], ..DrawnEmitter::default() };
        DrawnParticles { actors: vec![DrawnActor { parent: Entity::PLACEHOLDER, drawn: true, emitters: vec![emitter(), emitter()], ..DrawnActor::default() }], ..DrawnParticles::default() }
    };
    let shot = Vector::new(900.0, 0.0, 0.0);
    let hits = [PersonHit { person: ObjectId::from_index(1), at: Vector::new(0.0, 10.0, 4.0), momentum: shot, damage: 20.0, alive: true, headshot: false }];
    let droplets = spawner.throw(&drawn_with(1), 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &hits, |_| UNLIT, &mut PieceBirths::default());
    let way = Vec3::from(to_bevy(shot)).normalize();
    let streaks: Vec<&Droplet> = droplets.iter().filter(|droplet| droplet.shape.y == STREAK).collect();
    assert_eq!(droplets.iter().filter(|droplet| droplet.shape.y == MIST).count(), 1, "the hit's second emitter sprays nothing more");
    assert!(streaks.iter().filter(|streak| streak.velocity.truncate().dot(way) > 0.0).count() > streaks.len() / 2, "the shot's way, not the sprite's rise");
    assert!(droplets.iter().filter(|droplet| droplet.shape.y == 0.0).all(|chunk| chunk.rest.w == UNPUSHED && chunk.velocity.w < 0.5));
    let heavies: Vec<Vec3> = spawner.sprays.iter().filter_map(|spray| if let SprayForm::Drop { velocity, .. } = spray.form { Some(velocity) } else { None }).collect();
    let sheets: Vec<Vec3> = spawner.sprays.iter().filter_map(|spray| if let SprayForm::Sheet { way } = spray.form { Some(way) } else { None }).collect();
    let blooms = spawner.sprays.iter().filter(|spray| matches!(spray.form, SprayForm::Bloom { way: toward } if toward.dot(way) < 0.0)).count();
    assert!(spawner.sprays.iter().all(|spray| spray.kind == FluidType::Blood));
    assert!(!heavies.is_empty() && heavies.iter().all(|velocity| velocity.dot(way) > 0.0));
    assert!((2..=4).contains(&sheets.len()) && sheets.iter().all(|sheet| sheet.dot(way) < 0.0), "sheets torn out of the wound the shooter sees");
    assert_eq!(blooms, 1);
    assert!(streaks.iter().all(|streak| (STREAK_DRAG[0]..=STREAK_DRAG[1]).contains(&streak.rect.x) && (STREAK_GRAVITY[0]..=STREAK_GRAVITY[1]).contains(&streak.shape.w)));
    let taken = std::mem::take(&mut spawner.sprays).len();
    let later = spawner.throw(&drawn_with(2), 5, Gore::Retail, Some(Vec3::ZERO), 0.02, &[], |_| UNLIT, &mut PieceBirths::default());
    assert!(taken > 0 && later.iter().all(|droplet| droplet.shape.y == 0.0) && spawner.sprays.is_empty(), "only the first burst sprays");
}

#[test]
fn a_hits_burst_follows_its_momentum_and_grows_with_its_damage() {
    let sprite = rising_sprite();
    let way = Vec3::from(to_bevy(Vector::new(0.0, 900.0, 0.0))).normalize();
    let sprayed = |damage| {
        let hit = RecentHit { person: ObjectId::from_index(1), at: Vec3::ZERO, momentum: way * 900.0, damage, spread: 0.0, age: 0.0, sprayed: false, headshot: false };
        let burst = burst_of(&[&sprite], 0.02, Some(&hit));
        assert!(burst.axis.distance(way) < 1e-5 && burst.back && !burst.radial, "{burst:?}");
        let (mut made, mut heavy) = (Vec::new(), Vec::new());
        spray(&Hit { at: Vec3::ZERO, colour: Vec3::ONE, light: UNLIT, burst, source: 0 }, 5, &mut 11, &mut made, &mut heavy);
        let ahead = made.iter().filter(|droplet| droplet.shape.y == STREAK && droplet.velocity.truncate().dot(way) > 0.0);
        assert!(ahead.clone().count() > 0 && ahead.into_iter().all(|streak| streak.place.truncate().distance(way * EXIT) < 1e-4), "the main spray leaves past the body");
        made.into_iter().filter(|droplet| droplet.shape.y == STREAK).map(|streak| streak.velocity.truncate()).collect::<Vec<_>>()
    };
    let (pistol, shotgun) = (sprayed(10.0), sprayed(60.0));
    assert!(shotgun.len() > pistol.len(), "{} streaks against {}", shotgun.len(), pistol.len());
    let back = pistol.iter().filter(|velocity| velocity.dot(way) < 0.0).count();
    assert_eq!(back, (pistol.len() as f32 * BACK_SHARE).round() as usize, "a fifth goes back toward the shooter");
    let leading = |streaks: &[Vec3]| streaks.iter().map(|velocity| velocity.dot(way)).fold(0.0, f32::max);
    assert!(leading(&shotgun) > leading(&pistol));
}

fn sprayed_of(burst: Burst, mut seed: u32) -> Vec<Droplet> {
    let (mut made, mut sprays) = (Vec::new(), Vec::new());
    spray(&Hit { at: Vec3::ZERO, colour: Vec3::ONE, light: UNLIT, burst, source: 0 }, 5, &mut seed, &mut made, &mut sprays);
    made
}

#[test]
fn one_draw_makes_a_speck_big_fast_long_lived_and_dragged() {
    let made = sprayed_of(Burst { axis: Vec3::X, radial: false, back: true, big: 0.5 }, 5);
    let mut specks: Vec<&Droplet> = made.iter().filter(|droplet| droplet.shape.y == STREAK).collect();
    specks.sort_by(|a, b| a.velocity.truncate().length().total_cmp(&b.velocity.truncate().length()));
    let rising = |of: fn(&Droplet) -> f32| specks.windows(2).all(|pair| of(pair[0]) <= of(pair[1]) + 1e-4);
    assert!(specks.len() > 10 && rising(|speck| speck.colour.w) && rising(|speck| speck.velocity.w) && rising(|speck| speck.rect.x) && rising(|speck| speck.shape.w));
    assert!(specks.iter().all(|speck| speck.velocity.w <= STREAK_SECONDS[1] && speck.velocity.truncate().length() <= STREAK_SPEED[1] + 1e-3), "hit blood is gone within 0.7 s");
}

#[test]
fn a_hit_puffs_one_mist_over_the_wound_the_shooter_sees() {
    for (radial, big) in [(false, 0.0), (false, 1.0), (true, 1.0)] {
        let made = sprayed_of(Burst { axis: if radial { Vec3::ZERO } else { Vec3::X }, radial, back: !radial, big }, 3);
        let mists: Vec<&Droplet> = made.iter().filter(|droplet| droplet.shape.y == MIST).collect();
        assert_eq!(mists.len(), 1);
        let mist = mists[0];
        assert!(mist.place.truncate() == Vec3::ZERO && mist.velocity.w == MIST_SECONDS && mist.colour.w == between(MIST_HALF, big) && mist.shape.w == 0.0, "{mist:?}");
        assert!(mist.velocity.truncate().dot(Vec3::X) <= 0.0, "it drifts back toward the shooter: {mist:?}");
    }
}

#[test]
fn only_a_headshot_bursts_in_full() {
    let sprite = rising_sprite();
    let big = |headshot| {
        let hit = RecentHit { person: ObjectId::from_index(1), at: Vec3::ZERO, momentum: Vec3::X * 900.0, damage: 20.0, spread: 0.0, age: 0.0, sprayed: false, headshot };
        burst_of(&[&sprite], 0.02, Some(&hit)).big
    };
    assert!(big(false) <= BODY_MOST);
    assert_eq!(big(true), 1.0);
    let huge = RecentHit { person: ObjectId::from_index(1), at: Vec3::ZERO, momentum: Vec3::X, damage: 500.0, spread: 0.0, age: 0.0, sprayed: false, headshot: false };
    assert_eq!(burst_of(&[&sprite], 0.02, Some(&huge)).big, BODY_MOST);
}

#[test]
fn fresh_rounds_at_the_same_position_and_different_victims_are_distinct() {
    let mut spawner = Spawner::default();
    let hit = PersonHit { person: ObjectId::from_index(1), at: Vector::ZERO, momentum: Vector::ZERO, damage: 8.0, alive: true, headshot: false };
    spawner.hear(&[hit], 0.02);
    spawner.hear(&[], 0.0);
    assert_eq!(spawner.hits.len(), 1);
    spawner.hear(&[hit, PersonHit { person: ObjectId::from_index(2), ..hit }], 0.02);
    assert_eq!(spawner.hits.len(), 3);
}

#[test]
fn pellets_on_one_body_sum_and_keep_its_headshot() {
    let hit = PersonHit { person: ObjectId::from_index(1), at: Vector::new(0.0, 10.0, 4.0), momentum: Vector::new(900.0, 0.0, 0.0), damage: 11.0, alive: true, headshot: true };
    let pellet = PersonHit { at: Vector::new(0.0, 12.0, 4.0), headshot: false, ..hit };
    let mut spawner = Spawner::default();
    spawner.hear(&[pellet, hit], 0.02);
    assert_eq!(spawner.hits.len(), 1);
    assert!(spawner.hits[0].damage == 22.0 && spawner.hits[0].headshot);
}

#[test]
fn a_burst_with_no_shared_way_is_radial_and_none_goes_straight_up() {
    let way = |x: f32, y: f32| SpriteParticle { location: Vector::new(x, y, 0.0), previous: Vector::ZERO, ..rising_sprite() };
    let spread = [way(4.0, 0.0), way(-4.0, 0.0), way(0.0, 4.0), way(0.0, -4.0)];
    assert!(burst_of(&spread.iter().collect::<Vec<_>>(), 0.02, None).radial);
    let rising = [rising_sprite(), rising_sprite(), rising_sprite(), rising_sprite()];
    let burst = burst_of(&rising.iter().collect::<Vec<_>>(), 0.02, None);
    assert!(!burst.radial && burst.axis == Vec3::ZERO && !burst.back, "a rising burst with no hit has no way: {burst:?}");
    let sideways = [0; 2].map(|_| SpriteParticle { location: Vector::new(4.0, 0.0, 4.0), previous: Vector::ZERO, ..rising_sprite() });
    let burst = burst_of(&sideways.iter().collect::<Vec<_>>(), 0.02, None);
    assert!(burst.axis.y.abs() < 1e-6 && burst.axis.length() > 0.99, "level along the sprites: {burst:?}");
    let mut seed = 9;
    assert!((0..100).all(|_| in_cone(Vec3::Y, 15.0, &mut seed).y >= 15f32.to_radians().cos() - 1e-4));
}
