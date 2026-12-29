use super::*;

fn hit(damage: f32) -> PersonHit {
    PersonHit { person: p2_handoff::ObjectId::from_index(1), at: [0.0; 3].into(), momentum: [0.0; 3].into(), damage, alive: true, headshot: false }
}

#[test]
fn only_a_bleeding_hit_close_in_front_spatters() {
    let strength = |at: Vec3, hit: &PersonHit, head| spatter_strength(Vec3::ZERO, Vec3::NEG_Z, at, hit, head);
    let (shot, headshot) = (hit(30.0), PersonHit { headshot: true, ..hit(30.0) });
    assert!(strength(Vec3::new(0.0, 0.0, -40.0), &shot, Head::Kept) > 0.0);
    assert_eq!(strength(Vec3::new(0.0, 0.0, -100.0), &shot, Head::Kept), 0.0);
    assert_eq!(strength(Vec3::new(0.0, 0.0, 40.0), &shot, Head::Kept), 0.0);
    assert_eq!(strength(Vec3::new(40.0, 0.0, -5.0), &shot, Head::Kept), 0.0);
    assert_eq!(strength(Vec3::new(0.0, 0.0, -40.0), &hit(0.0), Head::Kept), 0.0);
    assert!(strength(Vec3::new(0.0, 0.0, -20.0), &shot, Head::Kept) > strength(Vec3::new(0.0, 0.0, -60.0), &shot, Head::Kept));
    let near = Vec3::new(0.0, 0.0, -30.0);
    assert!(strength(near, &headshot, Head::Lost) > strength(near, &headshot, Head::Kept));
    assert!(strength(near, &headshot, Head::Kept) > strength(near, &shot, Head::Kept));
}

#[test]
fn drops_keep_off_the_middle_inside_the_cover_cap() {
    let mut blood = ScreenBlood { drops: Vec::new(), seed: 7 };
    for _ in 0..40 {
        blood.spatter(MOST_PER_HIT + HEAD_LOST_DROPS, 16.0 / 9.0);
        let cover: f32 = blood.drops.iter().map(|drop| drop.cover(16.0 / 9.0)).sum();
        assert!(cover <= MOST_COVER + 1e-5 && blood.drops.len() <= MOST_DROPS);
    }
    assert!(!blood.drops.is_empty());
    assert!(blood.drops.iter().all(|drop| drop.at.abs().max_element() >= CLEAR_CENTRE * 0.97 - 1e-4 && drop.at.abs().max_element() <= 1.0));
}

#[test]
fn a_drop_runs_slower_and_fades_out_within_its_life() {
    let drop = Drop { at: Vec2::ZERO, size: 0.02, age: 0.0, life: 3.0, run: 0.03, seed: 1 };
    let at = |age: f32| Drop { age, ..drop };
    assert_eq!(at(0.0).fade(), 1.0);
    assert_eq!(at(3.0).fade(), 0.0);
    assert!(at(2.0).fade() < at(1.5).fade());
    assert!(at(1.0).ran() > 0.0 && at(1.0).ran() - at(0.0).ran() > at(4.0).ran() - at(3.0).ran());
    assert!(at(100.0).ran() <= drop.run * RUN_SLOWING);
    let mut blood = ScreenBlood { drops: vec![drop], seed: 1 };
    blood.age(2.9);
    assert_eq!(blood.drops.len(), 1);
    blood.age(0.2);
    assert!(blood.drops.is_empty());
}

#[test]
fn a_weak_far_hit_draws_nothing() {
    let mut blood = ScreenBlood::default();
    blood.spatter(0.1, 1.0);
    assert!(blood.drops.is_empty());
}
