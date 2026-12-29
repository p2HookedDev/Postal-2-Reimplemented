use bevy::math::Vec3;
use p2_handoff::FluidType;

use super::*;
use crate::effects::liquids::drops::{Drop, Drops};
use crate::gpu::shaders::shader_const;

const DROPS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/shaders/liquid_drops.wesl"));

fn at_death(drop: Drop) -> Drop {
    let mut drops = Drops::default();
    drops.list.push(drop);
    let mut last = drop;
    while let Some(&now) = drops.list.first() {
        last = now;
        drops.step(1.0 / 240.0, |_, _| None, &[], &mut Vec::new());
    }
    last
}

fn stretched(speed: f32, [least, most]: [&str; 2]) -> f32 {
    let [least, most, top] = [least, most, "SHEET_STRETCH_SPEED"].map(|name| shader_const(DROPS, name) as f32);
    least + (most - least) * (speed / top).clamp(0.0, 1.0)
}

#[test]
fn heavy_hit_drops_carry_blood_by_their_size() {
    let spray = LiquidSpray { at: Vec3::ONE, form: SprayForm::Drop { velocity: Vec3::X, radius: 0.14, life: 0.4 }, kind: FluidType::Blood, source: 3 };
    let [small, middle, big] = [0.08, 0.14, 0.2].map(|radius| heavy_drop(&spray, Vec3::X, radius, 0.4));
    assert!(small.volume > 0.0 && small.volume < middle.volume && middle.volume < big.volume);
    assert!(middle.volume > 0.075 * std::f32::consts::PI * 3.0 * 3.0, "a middling drop lands deep enough to draw even at a three unit blot: {}", middle.volume);
    assert_eq!((big.at, big.gravity, big.life, big.kind, big.source), (Vec3::ONE, HIT_GRAVITY, 0.4, FluidType::Blood, 3));
}

#[test]
fn hit_sheets_end_seven_to_eighteen_units_long_and_the_bloom_about_thirteen_wide() {
    let mut drops = Drops::default();
    for _ in 0..64 {
        drops.tear(&HIT_SHEET, Vec3::ZERO, Vec3::X, FluidType::Blood, 1, usize::MAX);
    }
    drops.tear(&HIT_BLOOM, Vec3::ZERO, Vec3::X, FluidType::Blood, 1, usize::MAX);
    let Some((bloom, sheets)) = drops.list.split_last() else { panic!("nothing torn") };
    for sheet in sheets {
        let dead = at_death(*sheet);
        let length = sheet.sheet.map_or(0.0, |torn| torn.length) * stretched(dead.velocity.length(), ["SHEET_LONG_LEAST", "SHEET_LONG_MOST"]);
        assert!((6.5..=18.5).contains(&length) && sheet.life <= 0.5, "{length}");
    }
    let dead = at_death(*bloom);
    let width = bloom.sheet.map_or(0.0, |torn| torn.width) * stretched(dead.velocity.length(), ["SHEET_WIDE_LEAST", "SHEET_WIDE_MOST"]);
    assert!((12.0..=15.0).contains(&width), "{width}");
}

#[test]
fn a_blowouts_sheets_are_gone_within_a_fifth_of_a_second_and_pour_nothing() {
    let mut drops = Drops::default();
    for _ in 0..32 {
        drops.tear(&BURST_SHEET, Vec3::ZERO, Vec3::Y, FluidType::Blood, 1, usize::MAX);
    }
    assert!(drops.list.iter().all(|sheet| sheet.life <= 0.2 && sheet.volume == 0.0 && sheet.velocity.length() >= METRE - 1e-3));
}
