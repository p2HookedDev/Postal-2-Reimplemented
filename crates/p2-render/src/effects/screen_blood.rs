use std::f32::consts::{PI, TAU};

use bevy::app::{App, Plugin};
use bevy::ecs::prelude::{Local, Query, Res, With, Without};
use bevy::ecs::schedule::{IntoScheduleConfigs, SystemSet};
use bevy::math::{Vec2, Vec3};
use bevy::transform::components::Transform;
use bevy::ecs::schedule::common_conditions::resource_exists;
use bevy_egui::{EguiContexts, EguiPrimaryContextPass, EguiUserTextures, egui};
use p2_bevy_assets::to_bevy;
use p2_host::settings::{ModernLevel, Settings};
use p2_handoff::PersonHit;

use crate::effects::particle_throw::{between, next_unit};
use crate::gpu::screen_pass::modern_level;
use crate::world::components::SceneView;
use crate::world::frame_facts::FrameFacts;
use crate::world::view::OverlayCamera;

const REACH: f32 = 96.0;
const FRONT: f32 = 0.5;
const DAMAGE_PER_DROP: f32 = 12.0;
const MOST_PER_HIT: f32 = 6.0;
const HEADSHOT: f32 = 2.0;
const HEAD_LOST_DROPS: f32 = 10.0;
const MOST_DROPS: usize = 24;
const MOST_COVER: f32 = 0.08;
const CLEAR_CENTRE: f32 = 0.4;
const SIZE: [f32; 2] = [0.012, 0.034];
const LIFE: [f32; 2] = [2.0, 4.0];
const FADE_FROM: f32 = 0.4;
const RUN_SHARE: f32 = 0.45;
const RUN_SPEED: [f32; 2] = [0.012, 0.045];
const RUN_SLOWING: f32 = 1.5;
const RUN_STRETCH: f32 = 1.2;
const RIM_POINTS: u32 = 14;
const SATELLITES: f32 = 3.0;
const THICK: [u8; 4] = [30, 2, 3, 235];
const BODY: [u8; 4] = [70, 6, 7, 205];

#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct ScreenBloodSystems;

pub struct ScreenBloodPlugin;

impl Plugin for ScreenBloodPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(EguiPrimaryContextPass, show_screen_blood.in_set(ScreenBloodSystems).run_if(resource_exists::<EguiUserTextures>));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Head {
    Kept,
    Lost,
}

/// In normalised view space: x right and y down, -1 to 1 edge to edge.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Drop {
    at: Vec2,
    size: f32,
    age: f32,
    life: f32,
    run: f32,
    seed: u32,
}

impl Drop {
    fn fade(&self) -> f32 {
        let start = self.life * FADE_FROM;
        (1.0 - (self.age - start) / (self.life - start)).clamp(0.0, 1.0)
    }

    fn ran(&self) -> f32 {
        self.run * RUN_SLOWING * (1.0 - (-self.age / RUN_SLOWING).exp())
    }

    fn cover(&self, aspect: f32) -> f32 {
        PI * self.size * self.size / aspect
    }
}

#[derive(Default)]
struct ScreenBlood {
    drops: Vec<Drop>,
    seed: u32,
}

impl ScreenBlood {
    fn age(&mut self, step: f32) {
        self.drops.retain_mut(|drop| {
            drop.age += step;
            drop.age < drop.life
        });
    }

    fn spatter(&mut self, strength: f32, aspect: f32) {
        let count = if strength >= 0.3 { strength.round().max(1.0) as usize } else { 0 };
        let big = 1.0 + 0.4 * (strength / MOST_PER_HIT).min(1.0);
        for _ in 0..count {
            let [angle, reach, size, life, runs, speed] = [(); 6].map(|()| next_unit(&mut self.seed));
            let way = Vec2::from_angle(angle * TAU);
            let at = way / way.abs().max_element() * (CLEAR_CENTRE + (1.0 - CLEAR_CENTRE) * reach.sqrt()) * 0.97;
            let run = if runs < RUN_SHARE { between(RUN_SPEED, speed) } else { 0.0 };
            let drop = Drop { at, size: between(SIZE, size) * big, age: 0.0, life: between(LIFE, life), run, seed: self.seed };
            let covered = |drops: &[Drop]| drops.iter().map(|drop| drop.cover(aspect)).sum::<f32>();
            while !self.drops.is_empty() && (self.drops.len() >= MOST_DROPS || covered(&self.drops) + drop.cover(aspect) > MOST_COVER) {
                if let Some((faded, _)) = self.drops.iter().enumerate().max_by(|(_, a), (_, b)| (a.age / a.life).total_cmp(&(b.age / b.life))) {
                    self.drops.swap_remove(faded);
                }
            }
            if drop.cover(aspect) <= MOST_COVER {
                self.drops.push(drop);
            }
        }
    }
}

fn spatter_strength(eye: Vec3, forward: Vec3, at: Vec3, hit: &PersonHit, head: Head) -> f32 {
    let to = at - eye;
    let distance = to.length();
    if hit.damage <= 0.0 || !(f32::EPSILON..REACH).contains(&distance) {
        return 0.0;
    }
    let facing = to.dot(forward) / distance;
    if facing < FRONT {
        return 0.0;
    }
    let near = (1.0 - distance / REACH) * ((facing - FRONT) / (1.0 - FRONT)).sqrt();
    let headshot = if hit.headshot { HEADSHOT } else { 1.0 };
    let lost = if head == Head::Lost { HEAD_LOST_DROPS } else { 0.0 };
    ((hit.damage / DAMAGE_PER_DROP * headshot).min(MOST_PER_HIT) + lost) * near
}

fn show_screen_blood(
    mut contexts: EguiContexts,
    (settings, facts): (Option<Res<Settings>>, Res<FrameFacts>),
    eyes: Query<&Transform, (With<SceneView>, Without<OverlayCamera>)>,
    mut blood: Local<ScreenBlood>,
) {
    if modern_level(settings.as_deref(), ModernLevel::ScreenBlood) == 0 || !facts.in_play {
        blood.drops.clear();
        return;
    }
    let Ok(ctx) = contexts.ctx_mut() else { return };
    let rect = ctx.viewport_rect();
    if rect.height() <= 0.0 {
        return;
    }
    blood.age(facts.step());
    if let Some(eye) = eyes.iter().next().filter(|_| !facts.cutscene) {
        for hit in &facts.person_hits {
            let head = if facts.heads_lost.iter().any(|lost| lost.person == hit.person) { Head::Lost } else { Head::Kept };
            let strength = spatter_strength(eye.translation, eye.forward().into(), facts.origin + Vec3::from(to_bevy(hit.at)), hit, head);
            blood.spatter(strength, rect.aspect_ratio());
        }
    }
    let hidden = facts.paused || facts.cutscene || settings.as_deref().is_some_and(Settings::photo_active);
    if !hidden && !blood.drops.is_empty() {
        paint(ctx, rect, &blood.drops);
    }
}

fn tone([r, g, b, a]: [u8; 4], fade: f32) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(r, g, b, (f32::from(a) * fade) as u8)
}

fn blob(mesh: &mut egui::Mesh, centre: egui::Pos2, radius: f32, stretch: f32, mut seed: u32, fade: f32) {
    let (first, wobble_a, wobble_b) = (mesh.vertices.len() as u32, next_unit(&mut seed) * TAU, next_unit(&mut seed) * TAU);
    mesh.colored_vertex(centre, tone(THICK, fade));
    for point in 0..RIM_POINTS {
        let angle = point as f32 / RIM_POINTS as f32 * TAU;
        let wobble = 1.0 + 0.22 * (3.0 * angle + wobble_a).sin() + 0.1 * (5.0 * angle + wobble_b).sin();
        let way = egui::vec2(angle.cos(), angle.sin() * stretch) * radius * wobble;
        mesh.colored_vertex(centre + way * 0.7, tone(BODY, fade));
        mesh.colored_vertex(centre + way, egui::Color32::TRANSPARENT);
    }
    for point in 0..RIM_POINTS {
        let next = (point + 1) % RIM_POINTS;
        let (inner, outer, inner_next, outer_next) = (first + 1 + 2 * point, first + 2 + 2 * point, first + 1 + 2 * next, first + 2 + 2 * next);
        mesh.add_triangle(first, inner, inner_next);
        mesh.add_triangle(inner, outer, outer_next);
        mesh.add_triangle(inner, outer_next, inner_next);
    }
}

fn trail(mesh: &mut egui::Mesh, start: egui::Pos2, head: egui::Pos2, radius: f32, fade: f32) {
    let first = mesh.vertices.len() as u32;
    for (at, width, alpha) in [(start, 0.22 * radius, 0.55 * fade), (head, 0.5 * radius, fade)] {
        for (side, inner) in [(-1.0, false), (-0.6, true), (0.6, true), (1.0, false)] {
            let colour = if inner { tone(BODY, alpha) } else { egui::Color32::TRANSPARENT };
            mesh.colored_vertex(at + egui::vec2(side * width, 0.0), colour);
        }
    }
    for column in 0..3 {
        let (top, bottom) = (first + column, first + 4 + column);
        mesh.add_triangle(top, bottom, top + 1);
        mesh.add_triangle(top + 1, bottom, bottom + 1);
    }
}

fn paint(ctx: &egui::Context, rect: egui::Rect, drops: &[Drop]) {
    let mut mesh = egui::Mesh::default();
    for drop in drops {
        let (fade, radius) = (drop.fade(), drop.size * rect.height());
        let start = rect.center() + egui::vec2(drop.at.x * rect.width(), drop.at.y * rect.height()) * 0.5;
        let head = start + egui::vec2(0.0, drop.ran() * rect.height());
        let mut seed = drop.seed;
        if drop.run > 0.0 {
            trail(&mut mesh, start, head, radius, fade);
        }
        blob(&mut mesh, head, radius, if drop.run > 0.0 { RUN_STRETCH } else { 1.0 }, next_unit(&mut seed).to_bits(), fade);
        for _ in 0..(next_unit(&mut seed) * (SATELLITES + 1.0)) as u32 {
            let [angle, reach, size, shape] = [(); 4].map(|()| next_unit(&mut seed));
            let at = start + egui::Vec2::angled(angle * TAU) * radius * between([1.4, 2.4], reach);
            blob(&mut mesh, at, radius * between([0.18, 0.38], size), 1.0, shape.to_bits(), fade);
        }
    }
    let layer = egui::LayerId::new(egui::Order::Background, egui::Id::new("screen blood"));
    ctx.layer_painter(layer).with_clip_rect(rect).add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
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
}
