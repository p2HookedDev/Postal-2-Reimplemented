use std::f32::consts::PI;
use std::time::Instant;

use bevy::app::{App, Plugin, PostUpdate, Startup};
use bevy::ecs::message::MessageReader;
use bevy::ecs::prelude::{Commands, DetectChanges, Local, Res, ResMut};
use bevy::ecs::schedule::IntoScheduleConfigs;
use bevy::light::SimulationLightSystems;
use bevy::math::Vec3;
use bevy::render::RenderApp;
use bevy::render::extract_resource::ExtractResourcePlugin;
use p2_bevy_assets::to_bevy;
use p2_host::frame_times::FrameTimes;
use p2_host::settings::{NORMAL_FLUID_DETAIL, ModernLevel, Settings};
use p2_math::Vector;
use p2_particles::SpriteParticle;
use p2_handoff::{FluidHit, FluidType};

use super::LiquidLanding;
use super::air_draw::AirLiquids;
use super::drops::drop_cap;
use super::kicks::{Kicks, splash_kicks};
use super::layer::{make_liquid_atlas, FILM_LIFE, Feed, Feeding, LayerFrame, Level, LiquidLayer, STEP, TEXEL, capacity, film_of, fluid_life};
use crate::world::frame_facts::FrameFacts;
use crate::world::level_collision::LevelCollision;
use crate::effects::particle_draw::draw_particles;
use crate::effects::particle_frame::{DrawnParticles, Liquid, LiquidRole, push_from_person_hits};
use crate::modern::modern_level;

const MOST_STEPS: u32 = 4;
const SPRITE_FILL: f32 = 0.85;
const MOST_FEED_RADIUS: f32 = 280.0;
const DROP_TEXELS: f32 = 1.0;
const IMPACT_VOLUME: f32 = 30.0;
const IMPACT_TEXELS: f32 = 2.0;
const POURED_REACH: f32 = 32.0;
const POURED_SECONDS: f32 = 0.3;
const SMEAR_SPEED: f32 = 120.0;
const SMEAR_SECONDS: f32 = 0.03;
const MOST_SMEAR: f32 = 16.0;
const SMEAR_ALONG: [f32; 3] = [0.0, 0.5, 1.0];
const SMEAR_SHARES: [f32; 2] = [0.5, 0.3];
/// Must match `HOLD_BAND` in `liquid_layer.wesl`.
pub(super) const HOLD_BAND: f32 = 4.0;

pub(crate) struct LiquidWorldPlugin;

impl Plugin for LiquidWorldPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<LiquidLayer>().init_resource::<LayerFrame>().init_resource::<Kicks>().add_systems(Startup, make_liquid_atlas).add_systems(
            PostUpdate,
            (step_liquids.after(draw_particles).after(push_from_person_hits).before(SimulationLightSystems::AssignLightsToClusters), splash_kicks.after(step_liquids)),
        );
        if app.get_sub_app(RenderApp).is_some() {
            app.add_plugins(ExtractResourcePlugin::<LayerFrame>::default());
        }
    }
}

fn deposits(drawn: &DrawnParticles, feeds: &mut Vec<Feeding>) {
    for actor in drawn.actors.iter().filter(|actor| actor.drawn && actor.overlay.is_none()) {
        let Some(Liquid { kind, role: role @ (LiquidRole::Puddle | LiquidRole::Trail | LiquidRole::Flow), burning, .. }) = actor.liquid else { continue };
        let splats = actor
            .emitters
            .iter()
            .filter_map(|emitter| Some((emitter.shape.facing.filter(|facing| *facing != Vec3::ZERO)?, &emitter.sprites)))
            .flat_map(|(facing, sprites)| sprites.iter().map(move |sprite| (sprite, Vector::from(facing.to_array()))))
            .filter(|(sprite, normal)| sprite.color[3] > 0 && sprite.right.cross(sprite.up).dot(*normal).abs() >= 0.5 * sprite.right.size() * sprite.up.size());
        let fed = |(sprite, normal): (&SpriteParticle, Vector)| Feeding {
            at: sprite.location,
            radius: (sprite.right.size().max(sprite.up.size()) * SPRITE_FILL).min(MOST_FEED_RADIUS),
            kind,
            feed: Feed::Hold(film_of(kind) * f32::from(sprite.color[3]) / 255.0),
            burning,
            normal,
        };
        match role {
            LiquidRole::Trail => feeds.extend(splats.map(fed)),
            LiquidRole::Flow => feeds.extend(splats.map(fed).filter(|feeding| feeding.face().is_none())),
            _ => {
                let mut floor = splats.filter(|(_, normal)| normal.z > 0.5).map(|(sprite, normal)| (sprite.color[3], fed((sprite, normal))));
                let Some((mut alpha, mut widest)) = floor.next() else { continue };
                for (opacity, candidate) in floor {
                    alpha = alpha.max(opacity);
                    if !candidate.radius.total_cmp(&widest.radius).is_lt() {
                        widest = candidate;
                    }
                }
                let shown = f32::from(alpha) / 255.0;
                feeds.push(Feeding { feed: Feed::Hold(film_of(kind) * shown), ..widest });
            }
        }
    }
}

fn impact(hit: &FluidHit) -> Feeding {
    Feeding { at: hit.at, radius: IMPACT_TEXELS * TEXEL, kind: hit.kind, feed: Feed::Add(IMPACT_VOLUME * hit.seconds), burning: false, normal: hit.normal }
}

fn stream_impact(hit: &FluidHit, velocity: Vector, kicks: &mut Kicks, now: f32) -> Feeding {
    let mut feed = impact(hit);
    let speed = velocity.size();
    let into = -velocity.dot(hit.normal);
    if !speed.is_finite() || speed < 1.0 || into <= 0.0 || hit.seconds <= 0.0 {
        return feed;
    }
    let slide = velocity + hit.normal * into;
    let volume = IMPACT_VOLUME * hit.seconds;
    let rate = if hit.quantity.is_finite() && hit.quantity > 0.0 { hit.quantity.sqrt().clamp(0.75, 1.5) } else { 1.0 };
    feed.feed = Feed::Jet(volume, slide / speed);
    if feed.face().is_none() {
        kicks.jet(hit, slide, into, rate, now);
    }
    feed
}

fn landing_radius(landing: &LiquidLanding) -> f32 {
    (landing.volume / (PI * film_of(landing.kind))).sqrt().max(DROP_TEXELS * TEXEL)
}

fn smear(landing: &LiquidLanding, at: Vector, floor: impl Fn(Vector) -> Option<f32>, feeds: &mut Vec<Feeding>) {
    let normal = Vector::from(to_bevy(landing.normal));
    let feeding = |at: Vector, volume: f32| Feeding { at, radius: landing_radius(&LiquidLanding { volume, ..*landing }), kind: landing.kind, feed: Feed::Add(volume), burning: false, normal };
    let whole = feeding(at, landing.volume);
    let slide = landing.velocity - landing.normal * landing.velocity.dot(landing.normal);
    let speed = slide.length();
    if speed <= SMEAR_SPEED || whole.face().is_some() {
        feeds.push(whole);
        return;
    }
    let reach = slide * ((speed * SMEAR_SECONDS).min(MOST_SMEAR) / speed);
    let spots = SMEAR_ALONG.map(|along| at + Vector::from(to_bevy(reach * along)));
    let last = spots.iter().take_while(|spot| floor(**spot).is_some_and(|z| (z - spot.z).abs() <= HOLD_BAND)).count().saturating_sub(1);
    let shares = SMEAR_SHARES.map(|share| landing.volume * share);
    feeds.extend(spots.into_iter().zip(shares).take(last).map(|(spot, volume)| feeding(spot, volume)));
    feeds.push(feeding(spots[last], landing.volume - shares[..last].iter().sum::<f32>()));
}

#[expect(clippy::too_many_arguments, reason = "a Bevy system's parameters")]
pub(super) fn step_liquids(
    settings: Option<Res<Settings>>,
    facts: Res<FrameFacts>,
    drawn: Option<Res<DrawnParticles>>,
    collision: Option<Res<LevelCollision>>,
    mut landings: MessageReader<LiquidLanding>,
    mut layer: ResMut<LiquidLayer>,
    mut frame: ResMut<LayerFrame>,
    mut kicks: ResMut<Kicks>,
    mut air: Option<ResMut<AirLiquids>>,
    mut poured: Local<Vec<(Vector, f32)>>,
    (mut held_back, mut scratch): (Local<Vec<Feeding>>, Local<Vec<Feeding>>),
    mut commands: Commands,
    mut times: Option<ResMut<FrameTimes>>,
) {
    let started = Instant::now();
    let level = modern_level(settings.as_deref(), ModernLevel::Liquids);
    let new_level = collision.as_ref().is_some_and(DetectChanges::is_changed);
    let wanted = if level == 0 || !facts.in_play { 0 } else { capacity(level) };
    if new_level || wanted != frame.capacity {
        layer.reset(&mut commands, wanted);
        held_back.clear();
        poured.clear();
        *kicks = Kicks::default();
    }
    if wanted == 0 {
        landings.clear();
        if frame.capacity != 0 {
            *frame = LayerFrame { level: frame.level, ..LayerFrame::default() };
        }
        return;
    }
    scratch.clear();
    let feeds = &mut *scratch;
    if let Some(drawn) = drawn.as_deref() {
        deposits(drawn, feeds);
    }
    let lift = facts.origin.y;
    let cap = drop_cap(level);
    for landing in landings.read() {
        let at = Vector::from(to_bevy(landing.at - facts.origin));
        if landing.kind == FluidType::Blood {
            poured.push((at, facts.level_time));
        }
        let mut volume = landing.volume;
        if Vector::from(to_bevy(landing.normal)).z > 0.5 {
            let into = -landing.velocity.dot(landing.normal);
            kicks.impulse(at, Vector::from(to_bevy(landing.velocity + landing.normal * into)), into, landing.volume, facts.level_time);
            if let Some(air) = air.as_deref_mut() {
                volume = kicks.splash_back(landing, at, facts.level_time, &mut air.drops, cap);
            }
        }
        smear(&LiquidLanding { volume, ..*landing }, at, |spot| layer.floor_at(spot, lift, HOLD_BAND), feeds);
    }
    poured.retain(|&(_, when)| (0.0..POURED_SECONDS).contains(&(facts.level_time - when)));
    let [arcs, contacts, beads] = air.as_deref().map_or([0; 3], |air| air.streams);
    frame.stream_stats = [arcs, contacts, 0, beads];
    for hit in &facts.fluid_hits {
        if hit.kind == FluidType::Blood && poured.iter().any(|&(at, _)| (at - hit.at).size() < POURED_REACH) {
            continue;
        }
        let incoming = air.as_deref().and_then(|air| air.arrivals.get(&hit.feeder));
        feeds.push(match incoming {
            Some(&(contact, velocity)) if contact == *hit && hit.kind != FluidType::Blood => {
                frame.stream_stats[2] += 1;
                stream_impact(hit, velocity, &mut kicks, facts.level_time)
            }
            _ => impact(hit),
        });
    }
    let steps = layer.steps(facts.step(), STEP, MOST_STEPS);
    if steps == 0 {
        held_back.extend(feeds.extract_if(.., |feeding| !matches!(feeding.feed, Feed::Hold(_))));
    } else {
        feeds.append(&mut held_back);
    }
    frame.film_life = fluid_life(settings.as_deref().map_or(NORMAL_FLUID_DETAIL, Settings::fluid_detail), FILM_LIFE);
    let level = Level { collision: collision.as_deref().and_then(|collision| collision.0.as_ref()), origin: facts.origin, now: facts.level_time };
    let tiled = Instant::now();
    layer.frame(feeds, level, steps, &mut commands, &mut frame);
    let kicked = Instant::now();
    kicks.strike(drawn.as_deref().map_or(&[][..], |drawn| &drawn.blasts), facts.level_time);
    kicks.hand(layer.floor_tiles(), layer.plane_tiles(facts.origin), facts.origin.y, facts.level_time, &mut frame);
    if let Some(times) = times.as_deref_mut() {
        times.add_between("liquids: layer feeds", started, tiled);
        times.add_between("liquids: layer tiles", tiled, kicked);
        times.add("liquids: layer kicks", kicked);
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/effects/liquids/world.rs"]
mod tests;
