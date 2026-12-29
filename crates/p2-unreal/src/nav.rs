use std::cmp::Reverse;

use p2_math::Vector;
use rustc_hash::FxHashMap;
use crate::enums::{EPhysics, EProbe};
use crate::native_id::group;
use crate::Prop;
use crate::interp::float;
use crate::natives::{bool_arg, float_arg, given, object_arg, vec3};
use crate::physics::{MAX_STEP_HEIGHT, MIN_FLOOR_Z, MoveHit, SweepAgainst, nearly_zero};
use crate::volumes::{OldZone, ZoneEvents};
use crate::world::trace;
use crate::{ClassNames, Error, Kind, LoaderRef, NameId, ObjectId, ObjectStore, Value, Vm};
use crate::classes;

const LADDER_VOLUME: &str = "LadderVolume";

const UNVISITED: i32 = 10_000_000;
const RANDOM_ENDPOINT_BONUS: f32 = 1000.0;
const ANCHOR_DISTANCE_SQUARED: i32 = 1_440_000;
const ANCHOR_CANDIDATES: usize = 32;
const ANCHOR_CELL: f32 = 1200.0;
const ANCHOR_REACH: f32 = 1201.0;
const ANCHOR_GRID_LIMIT: f32 = 1_048_576.0;
const REACH_DISTANCE_SQUARED: f32 = 1_440_000.0;
const ANCHOR_SHORTCUT_MAX_RADIUS: f32 = 120.0;
const ANCHOR_SHORTCUT_MIN_REACH: f32 = 48.0;
const PICKUP_RESPAWN_WAIT: f32 = 5.0;
const WALK_STEPS: usize = 100;
pub(crate) const WALK_MIN_MOVE: f32 = 4.1;
const WALK_MIN_LAST_MOVE: f32 = 8.0;
const FLY_STEP: f32 = 200.0;
const FLOOR_DROP: f32 = MAX_STEP_HEIGHT + 2.0;
const HAND_OFFS: u32 = 64;
const SWIM_EXIT_HEIGHT: f32 = 78.0 + MAX_STEP_HEIGHT;
const SKIP_ANCHOR_DISTANCE: f32 = 1200.0;
const SKIP_ANCHOR_SHARE: f32 = 0.85;
const R_FORCED: i32 = 256;
const ROUTE_CACHE: usize = 16;
const GOAL_LIST: usize = 4;
const GOAL_DROP: f32 = 1000.0;
const VISIT_CAP: i32 = 250;
const VISIT_CAP_RESET: i32 = 200;
const MIDDLE_SHARE: f64 = 0.5;
const MAX_INSERT_STEPS: usize = 500;
const MAX_SEARCH_VISITS: usize = 1_000_000;

#[derive(Debug, Clone)]
struct Spec {
    object: ObjectId,
    end: usize,
    distance: i32,
    radius: i32,
    height: i32,
    flags: i32,
    max_landing: i32,
    forced: bool,
}

#[derive(Debug, Clone)]
struct Node {
    actor: ObjectId,
    location: Vector,
    radius: f32,
    height: f32,
    specs: Vec<Spec>,
}

#[derive(Debug, Default)]
pub(crate) struct Graph {
    nodes: Vec<Node>,
    index: FxHashMap<ObjectId, usize>,
    cells: FxHashMap<(i32, i32), Vec<usize>>,
    wide: Vec<usize>,
    special_paths: [Option<ObjectId>; GOAL_LIST],
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathGoal {
    Initial,
    Intermediate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathReset {
    Clear,
    Keep,
}

fn path_reset(args: &[Value], n: usize) -> PathReset {
    if !given(args, n) || bool_arg(args, n) { PathReset::Clear } else { PathReset::Keep }
}

fn note_goal(goals: &mut [Option<ObjectId>; GOAL_LIST], goal: Option<ObjectId>) {
    if let Some(slot) = goals.iter_mut().find(|slot| **slot == goal || slot.is_none()) {
        *slot = goal;
    }
}

fn first_visit(paths: &mut [Option<ObjectId>; GOAL_LIST], path: Option<ObjectId>) -> bool {
    for slot in paths.iter_mut() {
        if slot.is_none() {
            *slot = path;
            return true;
        }
        if *slot == path {
            return false;
        }
    }
    true
}

fn goal_list(store: &ObjectStore, controller: ObjectId) -> [Option<ObjectId>; GOAL_LIST] {
    let mut goals = [None; GOAL_LIST];
    if let Some(Value::Array(list)) = store.get(controller, classes::Controller::GoalList) {
        for (goal, value) in goals.iter_mut().zip(list) {
            if let Value::Object(object) = value {
                *goal = object;
            }
        }
    }
    goals
}

fn set_goal_list(store: &mut ObjectStore, controller: ObjectId, goals: [Option<ObjectId>; GOAL_LIST]) {
    store.set(controller, classes::Controller::GoalList, Value::Array(goals.map(Value::Object).to_vec()));
}

fn anchor_cell(v: f32) -> i32 {
    (v / ANCHOR_CELL).floor() as i32
}

fn gridded(location: Vector) -> bool {
    location.x.abs() < ANCHOR_GRID_LIMIT && location.y.abs() < ANCHOR_GRID_LIMIT && location.z.is_finite()
}

fn keep_nearest(near: &mut Vec<(i32, usize)>) {
    near.sort_unstable_by_key(|&(squared, node)| (squared, Reverse(node)));
    near.truncate(ANCHOR_CANDIDATES);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Evaluator {
    EndPoint,
    Random,
    Inventory(f32),
}

struct Order {
    middle: ObjectId,
    pace: i32,
}

#[derive(Clone, Copy)]
struct FoundRoute {
    best: usize,
    start_distance: f32,
    end_distance: f32,
}

impl Graph {
    fn nodes_near(&self, store: &ObjectStore, location: Vector) -> Vec<(i32, usize)> {
        let anchor = |i: usize| {
            let node = &self.nodes[i];
            let offset = location - node.location;
            let squared = offset.dot(offset) as i32;
            (squared < ANCHOR_DISTANCE_SQUARED && !store.read_or(node.actor, classes::NavigationPoint::bBlocked, false)).then_some((squared, i))
        };
        let mut near: Vec<(i32, usize)> = if gridded(location) {
            let span = |v: f32| anchor_cell(v - ANCHOR_REACH)..=anchor_cell(v + ANCHOR_REACH);
            let ys = span(location.y);
            span(location.x)
                .flat_map(|x| ys.clone().map(move |y| (x, y)))
                .filter_map(|cell| self.cells.get(&cell))
                .flatten()
                .chain(&self.wide)
                .filter_map(|&i| anchor(i))
                .collect()
        } else {
            (0..self.nodes.len()).filter_map(anchor).collect()
        };
        keep_nearest(&mut near);
        near
    }

    fn start_route(&self, store: &mut ObjectStore, controller: ObjectId, found: &FoundRoute) -> Vec<usize> {
        let FoundRoute { best, end_distance, .. } = *found;
        let mut route = vec![best];
        while let Some(&before) = store.read_or(self.nodes[route[route.len() - 1]].actor, classes::NavigationPoint::previousPath, None).and_then(|path| self.index.get(&path)) {
            if route.len() > self.nodes.len() {
                break;
            }
            route.push(before);
        }
        route.reverse();
        for (i, &node) in route.iter().enumerate() {
            store.set(self.nodes[node].actor, classes::NavigationPoint::nextOrdered, Value::Object(route.get(i + 1).map(|&next| self.nodes[next].actor)));
        }
        let goal = self.nodes[best].actor;
        store.set(controller, classes::Controller::RouteGoal, Value::Object(Some(goal)));
        let weight = store.read_or(goal, classes::NavigationPoint::visitedWeight, UNVISITED);
        store.set(controller, classes::Controller::RouteDist, Value::Float(weight as f32 + end_distance));
        route
    }

    fn finish_route(&self, store: &mut ObjectStore, controller: ObjectId, route: &[usize], first: usize) {
        let cache: Vec<Value> = (0..ROUTE_CACHE).map(|i| Value::Object(route.get(first + i).map(|&n| self.nodes[n].actor))).collect();
        store.set(controller, classes::Controller::RouteCache, Value::Array(cache));
        if let (Some(&a), Some(&b)) = (route.get(first), route.get(first + 1))
            && let Some(pawn) = store.read_or(controller, classes::Controller::Pawn, None)
        {
            let radius = self.nodes[a].specs.iter().find(|s| s.end == b).map_or(0.0, |spec| spec.radius as f32);
            store.set(pawn, classes::Pawn::NextPathRadius, Value::Float(radius));
        }
    }
}

fn read_graph(store: &ObjectStore, level: Option<ObjectId>) -> Graph {
    let mut graph = Graph::default();
    let mut current = level.and_then(|level| store.read_or(level, classes::LevelInfo::NavigationPointList, None));
    let mut actors = Vec::new();
    while let Some(nav) = current {
        if graph.index.contains_key(&nav) {
            break;
        }
        graph.index.insert(nav, actors.len());
        actors.push(nav);
        current = store.read_or(nav, classes::NavigationPoint::nextNavigationPoint, None);
    }
    for &actor in &actors {
        let specs = store
            .objects_of(actor, classes::NavigationPoint::PathList)
            .flatten()
            .filter_map(|spec| {
                let end = *graph.index.get(&store.read_or(spec, classes::ReachSpec::End, None)?)?;
                Some(Spec {
                    object: spec,
                    end,
                    distance: store.read_or(spec, classes::ReachSpec::Distance, 0),
                    radius: store.read_or(spec, classes::ReachSpec::CollisionRadius, 0),
                    height: store.read_or(spec, classes::ReachSpec::CollisionHeight, 0),
                    flags: store.read_or(spec, classes::ReachSpec::reachFlags, 0),
                    max_landing: store.read_or(spec, classes::ReachSpec::MaxLandingVelocity, 0),
                    forced: store.read_or(spec, classes::ReachSpec::bForced, false),
                })
            })
            .collect();
        graph.nodes.push(Node {
            actor,
            location: store.vector(actor, classes::Actor::Location),
            radius: store.read_or(actor, classes::Actor::CollisionRadius, 0.0),
            height: store.read_or(actor, classes::Actor::CollisionHeight, 0.0),
            specs,
        });
    }
    for (i, node) in graph.nodes.iter().enumerate() {
        if gridded(node.location) {
            graph.cells.entry((anchor_cell(node.location.x), anchor_cell(node.location.y))).or_default().push(i);
        } else {
            graph.wide.push(i);
        }
    }
    graph
}

pub(crate) fn move_flags(store: &ObjectStore, pawn: ObjectId) -> i32 {
    let controller = store.read_or(pawn, classes::Pawn::Controller, None);
    let pawn_flag = |name: crate::native::Field<bool>| i32::from(store.read_or(pawn, name, false));
    let controller_flag = |name: crate::native::Field<bool>| controller.map_or(0, |c| i32::from(store.read_or(c, name, false)));
    pawn_flag(classes::Pawn::bCanWalk)
        | pawn_flag(classes::Pawn::bCanFly) << 1
        | pawn_flag(classes::Pawn::bCanSwim) << 2
        | pawn_flag(classes::Pawn::bCanJump) << 3
        | controller_flag(classes::Controller::bCanOpenDoors) << 4
        | controller_flag(classes::Controller::bCanDoSpecial) << 5
        | pawn_flag(classes::Pawn::bCanClimbLadders) << 6
        | controller_flag(classes::Controller::bIsPlayer) << 9
        | R_FORCED
}

fn build_node_lists(store: &mut ObjectStore, class_names: &ClassNames, game: ObjectId, homes: bool) {
    let (path_node, home_node) = (class_names.path_node, class_names.home_node);
    let mut by_tag = FxHashMap::default();
    let mut lists: Vec<Vec<ObjectId>> = Vec::new();
    for &node in &store.actor_ids {
        if !store.is_a(node, path_node) || store.is_deleted(node) || store.is_a(node, home_node) != homes {
            continue;
        }
        let tag = if homes { store.read_or(node, classes::Actor::Tag, NameId::NONE) } else { NameId::NONE };
        let index = by_tag.entry(tag).or_insert_with(|| {
            lists.push(Vec::new());
            lists.len() - 1
        });
        lists[*index].push(node);
    }
    let mut entries = Vec::new();
    for list in &lists {
        for (i, &node) in list.iter().enumerate() {
            store.set(node, classes::PathNode::NextNode, Value::Object(Some(list[(i + 1) % list.len()])));
        }
        entries.push(Value::Struct(vec![Value::Object(Some(list[0])), Value::Int(list.len() as i32)]));
    }
    if homes {
        store.set(game, classes::FPSGameInfo::HomeNodeLists, Value::Array(entries));
    } else {
        let entry = entries.pop().unwrap_or_else(|| Value::Struct(vec![Value::Object(None), Value::Int(0)]));
        store.set(game, classes::FPSGameInfo::PathNodeList, entry);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineOfSight {
    Unknown,
    Known,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnchorCheck {
    Checked,
    Skipped,
}

fn hurt_by_volume(store: &ObjectStore, pawn: ObjectId, actor: ObjectId) -> bool {
    let spared = store.read_or(pawn, classes::Pawn::ReducedDamageType, None);
    store.objects_of(actor, classes::Actor::Touching).flatten().any(|volume| {
        store.is_a(volume, Kind::PhysicsVolume)
            && store.read_or(volume, classes::PhysicsVolume::bPainCausing, false)
            && store.read_or(volume, classes::PhysicsVolume::DamageType, None) != spared
            && store.read_or(volume, classes::PhysicsVolume::DamagePerSec, 0.0) > 0.0
    })
}

impl<L: LoaderRef> Vm<L> {
    fn graph(&mut self) -> &Graph {
        self.nav_graph.get_or_insert_with(|| read_graph(&self.store, self.level))
    }

    pub(crate) fn nav_native(&mut self, native: group::Nav, this: ObjectId, args: &mut [Value], mut outputs: crate::interp::NativeOutputs<'_>) -> Result<Option<Value>, Error> {
        Ok(Some(match native {
            group::Nav::FindPathToward => {
                let Some(goal) = object_arg(args, 0) else {
                    self.diagnostics.log.push(format!("Warning: No goal for FindPathToward by {}", self.store.object(this).path));
                    return Ok(Some(Value::Object(None)));
                };
                Value::Object(self.find_path(this, Some(goal), Vector::ZERO, path_reset(args, 1))?)
            }
            group::Nav::FindPathTo => Value::Object(self.find_path(this, None, vec3(args.first()), path_reset(args, 1))?),
            group::Nav::FindRandomDest => {
                let Some(pawn) = self.store.read_or(this, classes::Controller::Pawn, None) else { return Ok(None) };
                // The optional reset precedes the controller check. A search that starts always needs clean nodes.
                let reset = match path_reset(args, 0) {
                    PathReset::Clear => {
                        self.clear_paths();
                        PathReset::Keep
                    }
                    PathReset::Keep => PathReset::Clear,
                };
                let weight = self.find_path_toward(pawn, None, Vector::ZERO, Evaluator::Random, reset)?;
                let goal = self.store.read_or(this, classes::Controller::RouteGoal, None).filter(|&g| weight > 0.0 && self.store.is_a(g, Kind::NavigationPoint));
                Value::Object(goal)
            }
            group::Nav::FindBestInventoryPath => {
                let Some(pawn) = self.store.read_or(this, classes::Controller::Pawn, None) else { return Ok(Some(Value::Object(None))) };
                let weight = self.find_path_toward(pawn, None, Vector::ZERO, Evaluator::Inventory(float_arg(args, 0)), PathReset::Clear)?;
                if let Some(min_weight) = args.first_mut() {
                    *min_weight = Value::Float(weight);
                    outputs.publish(self, 0, Value::Float(weight));
                }
                Value::Object(if weight > 0.0 { self.set_path(this, PathGoal::Initial)? } else { None })
            }
            group::Nav::actorReachable => {
                let reachable = match (self.store.read_or(this, classes::Controller::Pawn, None), object_arg(args, 0)) {
                    (Some(pawn), Some(target)) => self.actor_reachable(pawn, target, LineOfSight::Unknown, AnchorCheck::Checked),
                    _ => {
                        self.diagnostics.log.push(format!("Warning: No pawn or goal for ActorReachable by {}", self.store.object(this).path));
                        false
                    }
                };
                Value::Bool(reachable)
            }
            group::Nav::pointReachable => {
                let reachable = match self.store.read_or(this, classes::Controller::Pawn, None) {
                    Some(pawn) => self.point_reachable(pawn, vec3(args.first()), LineOfSight::Unknown),
                    None => {
                        self.diagnostics.log.push(format!("Warning: No pawn for pointReachable by {}", self.store.object(this).path));
                        false
                    }
                };
                Value::Bool(reachable)
            }
            group::Nav::ClearPaths => {
                if self.store.read_or(this, classes::Controller::Pawn, None).is_some() {
                    self.clear_paths();
                }
                return Ok(None);
            }
            group::Nav::BuildPathNodeLists | group::Nav::BuildHomeNodeLists => {
                build_node_lists(&mut self.store, &self.script.lookups.class_names, this, native == group::Nav::BuildHomeNodeLists);
                return Ok(None);
            }
        }))
    }

    pub(crate) fn clear_paths(&mut self) {
        self.graph();
        let Some(graph) = &self.nav_graph else { return };
        for node in &graph.nodes {
            let actor = node.actor;
            if self.store.read_or(actor, classes::NavigationPoint::bEndPoint, false) {
                self.store.set(actor, classes::NavigationPoint::bEndPoint, Value::Bool(false));
            }
            if self.store.read_or(actor, classes::NavigationPoint::visitedWeight, 0) != UNVISITED {
                self.store.set(actor, classes::NavigationPoint::visitedWeight, Value::Int(UNVISITED));
            }
            for link in [classes::NavigationPoint::nextOrdered, classes::NavigationPoint::prevOrdered, classes::NavigationPoint::previousPath] {
                if self.store.read_or(actor, link, None).is_some() {
                    self.store.set(actor, link, Value::Object(None));
                }
            }
            let extra = self.store.read_or(actor, classes::NavigationPoint::ExtraCost, 0);
            if self.store.read_or(actor, classes::NavigationPoint::cost, 0) != extra {
                self.store.set(actor, classes::NavigationPoint::cost, Value::Int(extra));
            }
        }
    }

    pub(crate) fn find_path(&mut self, controller: ObjectId, goal: Option<ObjectId>, location: Vector, reset: PathReset) -> Result<Option<ObjectId>, Error> {
        let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None) else {
            self.diagnostics.log.push(format!("Warning: No pawn for FindPath by {}", self.store.object(controller).path));
            return Ok(None);
        };
        self.store.set(controller, classes::Controller::PendingMover, Value::Object(None));
        self.store.set(controller, classes::Controller::bPreparingMove, Value::Bool(false));
        let weight = self.find_path_toward(pawn, goal, location, Evaluator::EndPoint, reset)?;
        if weight <= 0.0 {
            return Ok(None);
        }
        self.set_path(controller, PathGoal::Initial)
    }

    fn set_path(&mut self, controller: ObjectId, goal: PathGoal) -> Result<Option<ObjectId>, Error> {
        let mut best = match self.store.element_of(controller, classes::Controller::RouteCache, 0) {
            Some(Value::Object(next)) => next,
            _ => None,
        };
        // Script events during the search can replace the controller's pawn.
        let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None) else { return Ok(best) };
        if !self.valid_anchor(pawn) {
            return Ok(best);
        }
        let route_goal = self.store.read_or(controller, classes::Controller::RouteGoal, None);
        let mut goals = goal_list(&self.store, controller);
        match goal {
            PathGoal::Intermediate => {
                note_goal(&mut goals, route_goal);
                set_goal_list(&mut self.store, controller, goals);
            }
            PathGoal::Initial => {
                self.nav_graph.get_or_insert_with(Graph::default).special_paths = [None; GOAL_LIST];
                if route_goal != goals[0] {
                    set_goal_list(&mut self.store, controller, [route_goal, None, None, None]);
                } else if goals[1].is_some() {
                    let last = goals[1..].iter().take_while(|g| g.is_some()).count();
                    if let Some(detour) = goals[last] {
                        if self.actor_reachable(pawn, detour, LineOfSight::Unknown, AnchorCheck::Checked) {
                            goals[last] = None;
                            set_goal_list(&mut self.store, controller, goals);
                            return Ok(Some(detour));
                        }
                        if self.find_path_toward(pawn, Some(detour), Vector::ZERO, Evaluator::EndPoint, PathReset::Clear)? > 0.0 {
                            best = self.set_path(controller, PathGoal::Intermediate)?;
                        }
                    }
                }
            }
        }
        if !first_visit(&mut self.nav_graph.get_or_insert_with(Graph::default).special_paths, best) {
            return Ok(best);
        }
        match best {
            Some(path) => self.handle_special(controller, path),
            None => Ok(None),
        }
    }

    fn handle_special(&mut self, controller: ObjectId, path: ObjectId) -> Result<Option<ObjectId>, Error> {
        if !self.store.read_or(controller, classes::Controller::bCanDoSpecial, false) || goal_list(&self.store, controller)[GOAL_LIST - 1].is_some() {
            return Ok(Some(path));
        }
        let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None) else { return Ok(Some(path)) };
        let Some(Value::Object(Some(goal))) = self.event_value(path, crate::states::Event::SpecialHandling, [Value::Object(Some(pawn))])? else {
            return Ok(Some(path));
        };
        if goal == path {
            return Ok(Some(path));
        }
        let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None) else { return Ok(Some(path)) };
        if self.actor_reachable(pawn, goal, LineOfSight::Unknown, AnchorCheck::Checked) {
            return Ok(Some(goal));
        }
        if self.find_path_toward(pawn, Some(goal), Vector::ZERO, Evaluator::EndPoint, PathReset::Clear)? > 0.0 {
            return self.set_path(controller, PathGoal::Intermediate);
        }
        Ok(Some(path))
    }

    fn breadth_path_to(&mut self, graph: &Graph, pawn: ObjectId, start: ObjectId, evaluator: Evaluator) -> Result<(Option<ObjectId>, f32), Error> {
        let can_crouch = self.store.read_or(pawn, classes::Pawn::bCanCrouch, false);
        let (radius, height) = match can_crouch {
            true => self.crouch_size(pawn),
            false => self.store.collision_size(pawn),
        };
        let (radius, height) = (radius as i32, height as i32);
        let max_fall = self.store.read_or(pawn, classes::Pawn::MaxFallSpeed, 0.0) as i32;
        let crouch_cost = 1.1 / self.store.read_or(pawn, classes::Pawn::WalkingPct, 0.0);
        let default_height = self.store.object(pawn).class.and_then(|c| self.store.default_value(c, classes::Actor::CollisionHeight)).as_ref().map_or(0.0, float);
        let flags = move_flags(&self.store, pawn);
        let (mut best, mut best_weight) = (start, match evaluator { Evaluator::Inventory(least) => least, _ => 0.0 });
        let mut order = Order { middle: start, pace: 1 };
        let (mut middle_steps, mut visits) = (0, 0);
        let mut current = Some(start);
        for _ in 0..MAX_SEARCH_VISITS {
            let Some(node) = current else { break };
            let value = match evaluator {
                Evaluator::EndPoint => if self.store.read_or(node, classes::NavigationPoint::bEndPoint, false) { 1.0 } else { 0.0 },
                Evaluator::Random => {
                    let bonus = if self.store.read_or(node, classes::NavigationPoint::bEndPoint, false) { RANDOM_ENDPOINT_BONUS } else { 0.0 };
                    self.rng.frand() + bonus
                }
                Evaluator::Inventory(_) => {
                    let visited = self.store.read_or(node, classes::NavigationPoint::visitedWeight, UNVISITED);
                    self.inventory_weight(node, pawn, visited, best_weight)?
                }
            };
            let blocked = self.store.read_or(node, classes::NavigationPoint::bBlocked, false);
            if value > best_weight && !blocked {
                best_weight = value;
                best = node;
            }
            if best_weight >= 1.0 {
                break;
            }
            let over = visits > VISIT_CAP;
            visits += 1;
            if over {
                if best_weight > 0.0 {
                    break;
                }
                visits = VISIT_CAP_RESET;
            }
            let specs = graph.index.get(&node).map(|&i| &graph.nodes[i].specs);
            if !blocked && !hurt_by_volume(&self.store, pawn, node) {
                for spec in specs.into_iter().flatten() {
                    let end = graph.nodes[spec.end].actor;
                    let supported = spec.radius >= radius && spec.height >= height && spec.flags & flags == spec.flags && spec.max_landing <= max_fall;
                    if !supported || end == node {
                        continue;
                    }
                    let cost = self.store.read_or(end, classes::NavigationPoint::cost, 0);
                    let edge = if spec.forced && self.store.read_or(end, classes::NavigationPoint::bSpecialForced, false) {
                        let args = [Value::Object(Some(pawn)), Value::Object(Some(spec.object))];
                        let special = match self.event_value(end, crate::states::Event::SpecialCost, args)? {
                            Some(Value::Int(cost)) => cost,
                            _ => 0,
                        };
                        special.saturating_add(spec.distance)
                    } else if (spec.height as f32) < default_height {
                        (spec.distance as f32 * crouch_cost + cost as f32) as i32
                    } else {
                        cost + spec.distance
                    };
                    let next = self.store.read_or(node, classes::NavigationPoint::visitedWeight, UNVISITED).saturating_add(edge);
                    if next < self.store.read_or(end, classes::NavigationPoint::visitedWeight, UNVISITED) && !self.relist(end, node, next, &mut order) {
                        return Ok((None, best_weight));
                    }
                }
            }
            order.pace += 1;
            while middle_steps < (f64::from(order.pace) * MIDDLE_SHARE) as i32 {
                middle_steps += 1;
                if let Some(next) = self.store.read_or(order.middle, classes::NavigationPoint::nextOrdered, None) {
                    order.middle = next;
                }
            }
            current = self.store.read_or(node, classes::NavigationPoint::nextOrdered, None);
        }
        Ok((Some(best), best_weight))
    }

    fn relist(&mut self, end: ObjectId, from: ObjectId, weight: i32, order: &mut Order) -> bool {
        let middle_weight = self.store.read_or(order.middle, classes::NavigationPoint::visitedWeight, UNVISITED);
        self.store.set(end, classes::NavigationPoint::previousPath, Value::Object(Some(from)));
        match self.store.read_or(end, classes::NavigationPoint::prevOrdered, None) {
            None => order.pace += if middle_weight < weight { 1 } else { -1 },
            Some(before) => {
                let after = self.store.read_or(end, classes::NavigationPoint::nextOrdered, None);
                self.store.set(before, classes::NavigationPoint::nextOrdered, Value::Object(after));
                if let Some(after) = after {
                    self.store.set(after, classes::NavigationPoint::prevOrdered, Value::Object(Some(before)));
                }
                if order.middle == end {
                    if weight < self.store.read_or(before, classes::NavigationPoint::visitedWeight, UNVISITED) {
                        order.middle = before;
                    }
                } else if middle_weight < self.store.read_or(end, classes::NavigationPoint::visitedWeight, UNVISITED) && weight < middle_weight {
                    order.pace -= 1;
                }
            }
        }
        self.store.set(end, classes::NavigationPoint::visitedWeight, Value::Int(weight));
        let mut place = if self.store.read_or(order.middle, classes::NavigationPoint::visitedWeight, UNVISITED) < weight { order.middle } else { from };
        let mut steps = 0;
        let following = loop {
            match self.store.read_or(place, classes::NavigationPoint::nextOrdered, None) {
                Some(next) if self.store.read_or(next, classes::NavigationPoint::visitedWeight, UNVISITED) < weight => {
                    if steps > MAX_INSERT_STEPS {
                        return false;
                    }
                    place = next;
                    steps += 1;
                }
                following => break following,
            }
        };
        if following != Some(end) {
            if let Some(following) = following {
                self.store.set(following, classes::NavigationPoint::prevOrdered, Value::Object(Some(end)));
            }
            self.store.set(end, classes::NavigationPoint::nextOrdered, Value::Object(following));
            self.store.set(place, classes::NavigationPoint::nextOrdered, Value::Object(Some(end)));
            self.store.set(end, classes::NavigationPoint::prevOrdered, Value::Object(Some(place)));
        }
        true
    }

    fn inventory_weight(&mut self, spot: ObjectId, pawn: ObjectId, visited: i32, best: f32) -> Result<f32, Error> {
        let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None).filter(|_| self.store.is_a(spot, Kind::InventorySpot)) else { return Ok(0.0) };
        let Some(item) = self.store.read_or(spot, classes::InventorySpot::markedItem, None).filter(|&item| !self.store.is_deleted(item)) else { return Ok(0.0) };
        let ready = self.is_probing(item, EProbe::Touch as u32) || self.store.read_or(item, classes::Actor::LatentFloat, 0.0) < PICKUP_RESPAWN_WAIT;
        let visited = visited as f32;
        if ready && best < self.store.read_or(item, classes::Pickup::MaxDesireability, 0.0) / visited {
            let desire = self.event_value(controller, "Desireability", [Value::Object(Some(item))])?;
            // The script can change the marker's cost while rating the pickup.
            let cost = self.store.read_or(spot, classes::NavigationPoint::visitedWeight, UNVISITED);
            return Ok(desire.as_ref().map_or(0.0, float) / cost as f32);
        }
        Ok(0.0)
    }

    fn find_path_toward(&mut self, pawn: ObjectId, goal: Option<ObjectId>, goal_location: Vector, evaluator: Evaluator, reset: PathReset) -> Result<f32, Error> {
        self.store.set(pawn, classes::Pawn::NextPathRadius, Value::Float(0.0));
        let Some(controller) = self.store.read_or(pawn, classes::Pawn::Controller, None) else { return Ok(0.0) };
        if self.graph().nodes.is_empty() {
            return Ok(0.0);
        }
        let specified_end = evaluator == Evaluator::EndPoint;
        let mut goal_location = goal_location;
        let mut goal = goal;
        if let Some(falling) = goal.filter(|&g| self.store.physics_of(pawn) != Some(EPhysics::Flying) && self.store.is_a(g, Kind::Pawn) && self.store.physics_of(g) == Some(EPhysics::Falling)) {
            goal_location = self.store.vector(falling, classes::Actor::Location);
            goal = None;
        }
        let mut end_anchor = None;
        let mut end_distance = 0.0;
        if let Some(goal) = goal {
            goal_location = self.store.vector(goal, classes::Actor::Location);
            if self.store.physics_of(pawn) == Some(EPhysics::Walking) && !self.immovable(pawn) {
                let (radius, height) = self.store.collision_size(pawn);
                let places_freely = !self.store.read_or(pawn, classes::Actor::bCollideWorld, false) && !self.store.read_or(pawn, classes::Actor::bCollideWhenPlacing, false);
                let mut spot = goal_location;
                if places_freely || crate::find_spot::find_spot(&mut crate::find_spot::Placing { vm: self, moved: Some(pawn) }, Vector::new(radius, radius, height), &mut spot) {
                    self.test_move(pawn, &mut spot, Vector::new(0.0, 0.0, -GOAL_DROP));
                    goal_location = spot;
                }
            }
            let node = self.graph().index.get(&goal).copied();
            if let Some(node) = node {
                end_anchor = Some(node);
            } else if self.store.is_a(goal, Kind::Pawn) && self.valid_anchor(goal) {
                let anchor = self.store.read_or(goal, classes::Pawn::Anchor, None).and_then(|a| self.graph().index.get(&a).copied());
                if let Some(anchor) = anchor {
                    end_anchor = Some(anchor);
                    end_distance = (self.graph().nodes[anchor].location - goal_location).size();
                }
            }
        }
        if !self.valid_anchor(pawn) {
            self.store.set(pawn, classes::Pawn::Anchor, Value::Object(None));
        }
        let mut anchor = self.store.read_or(pawn, classes::Pawn::Anchor, None).and_then(|a| self.graph().index.get(&a).copied());
        let mut start_distance = 0.0;
        if anchor.is_none() || (end_anchor.is_none() && specified_end) {
            if reset == PathReset::Clear {
                self.clear_paths();
            }
            let location = self.store.vector(pawn, classes::Actor::Location);
            if anchor.is_none() {
                let Some(found) = self.find_start_anchor(pawn, location) else { return Ok(0.0) };
                let node = &self.graph().nodes[found];
                let (actor, node_location, node_radius) = (node.actor, node.location, node.radius);
                self.store.set(pawn, classes::Pawn::Anchor, Value::Object(Some(actor)));
                start_distance = (node_location - location).size();
                if start_distance <= node_radius + self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0) {
                    start_distance = 0.0;
                }
                anchor = Some(found);
            }
            if end_anchor.is_none() && specified_end {
                let accept_nearby = goal.is_some_and(|g| self.store.is_a(g, Kind::Pawn)) && self.store.is_a(controller, Kind::AIController);
                let Some(found) = self.find_end_anchor(pawn, goal, goal_location, accept_nearby)? else {
                    if let Some(decoration) = goal.filter(|&goal| self.store.is_a(goal, Kind::Decoration)) {
                        self.event(decoration, "NotReachableBy", [Value::Object(Some(pawn))])?;
                    }
                    return Ok(0.0);
                };
                end_distance = (self.graph().nodes[found].location - goal_location).size();
                end_anchor = Some(found);
            }
            let Some(start) = anchor else { return Ok(0.0) };
            if end_anchor == Some(start) && specified_end {
                return Ok(self.same_anchor_route(controller, pawn, start, goal, goal_location));
            }
        } else if reset == PathReset::Clear {
            self.clear_paths();
        }
        let Some(start) = anchor else { return Ok(0.0) };
        if let Some(end) = end_anchor {
            let end_actor = self.graph().nodes[end].actor;
            self.store.set(end_actor, classes::NavigationPoint::bEndPoint, Value::Bool(true));
        }
        let start_actor = self.graph().nodes[start].actor;
        self.store.set(start_actor, classes::NavigationPoint::visitedWeight, Value::Int(start_distance as i32));
        let graph = self.nav_graph.take().unwrap_or_default();
        let searched = self.breadth_path_to(&graph, pawn, start_actor, evaluator);
        self.nav_graph = Some(graph);
        let (best, best_weight) = searched?;
        let best = best.and_then(|best| self.graph().index.get(&best).copied());
        // A path evaluator can transfer the searching pawn to another controller.
        if let Some(best) = best
            && let Some(owner) = self.store.read_or(pawn, classes::Pawn::Controller, None)
        {
            self.set_route_cache(owner, &FoundRoute { best, start_distance, end_distance });
        }
        Ok(best_weight)
    }

    fn same_anchor_route(&mut self, controller: ObjectId, pawn: ObjectId, anchor: usize, goal: Option<ObjectId>, goal_location: Vector) -> f32 {
        let (node_actor, node_location) = (self.graph().nodes[anchor].actor, self.graph().nodes[anchor].location);
        let location = self.store.vector(pawn, classes::Actor::Location);
        let first = if self.reached_destination(pawn, location, node_location - location, goal) {
            if goal.is_none() {
                return 0.0;
            }
            goal
        } else {
            let to_goal = (goal_location - node_location).safe_normal();
            let to_pawn = (location - node_location).safe_normal();
            if to_goal.dot(to_pawn) > 0.9 { goal } else { Some(node_actor) }
        };
        let mut cache = match self.store.get(controller, classes::Controller::RouteCache) {
            Some(Value::Array(cache)) if !cache.is_empty() => cache,
            _ => vec![Value::Object(None); ROUTE_CACHE],
        };
        cache[0] = Value::Object(first);
        self.store.set(controller, classes::Controller::RouteCache, Value::Array(cache));
        (goal_location - location).size()
    }

    fn find_start_anchor(&mut self, pawn: ObjectId, location: Vector) -> Option<usize> {
        let height = self.store.read_or(pawn, classes::Actor::CollisionHeight, 0.0);
        for (_, candidate) in self.nav_graph.as_ref().map_or_else(Vec::new, |graph| graph.nodes_near(&self.store, location)) {
            let node = &self.graph().nodes[candidate];
            let (actor, node_location, node_height) = (node.actor, node.location, node.height);
            let visible = !self.any_hit(location, node_location, Vector::ZERO, Some(pawn), trace::WORLD)
                || !self.any_hit(Vector::new(location.x, location.y, location.z + height), Vector::new(node_location.x, node_location.y, node_location.z + node_height), Vector::ZERO, Some(pawn), trace::WORLD);
            if visible && self.actor_reachable(pawn, actor, LineOfSight::Known, AnchorCheck::Skipped) {
                return Some(candidate);
            }
        }
        None
    }

    fn find_end_anchor(&mut self, pawn: ObjectId, goal: Option<ObjectId>, goal_location: Vector, accept_nearby: bool) -> Result<Option<usize>, Error> {
        let height = self.store.read_or(pawn, classes::Actor::CollisionHeight, 0.0);
        let goal_top = Vector::new(goal_location.x, goal_location.y, goal_location.z + goal.map_or(0.0, |g| self.store.read_or(g, classes::Actor::CollisionHeight, 0.0)));
        let home = self.store.vector(pawn, classes::Actor::Location);
        let (mut found, mut nearby) = (None, None);
        for (_, candidate) in self.nav_graph.as_ref().map_or_else(Vec::new, |graph| graph.nodes_near(&self.store, goal_location)) {
            let node = &self.graph().nodes[candidate];
            let (node_location, node_height) = (node.location, node.height);
            let node_top = Vector::new(node_location.x, node_location.y, node_location.z + node_height);
            if self.any_hit(node_location, goal_location, Vector::ZERO, Some(pawn), trace::WORLD) && self.any_hit(node_top, goal_top, Vector::ZERO, Some(pawn), trace::WORLD) {
                continue;
            }
            self.place_for_reach_test(pawn, Vector::new(node_location.x, node_location.y, node_location.z + height - node_height))?;
            let reached = match goal {
                Some(goal) => self.actor_reachable(pawn, goal, LineOfSight::Known, AnchorCheck::Skipped),
                None => self.point_reachable(pawn, goal_location, LineOfSight::Known),
            };
            if reached {
                found = Some(candidate);
                break;
            }
            if accept_nearby && nearby.is_none() {
                nearby = Some(candidate);
            }
        }
        if self.store.vector(pawn, classes::Actor::Location) != home {
            self.place_for_reach_test(pawn, home)?;
        }
        Ok(found.or(nearby))
    }

    fn place_for_reach_test(&mut self, pawn: ObjectId, at: Vector) -> Result<(), Error> {
        self.store.set_vector(pawn, classes::Actor::Location, at);
        self.relocate(pawn);
        self.set_zone(pawn, ZoneEvents::Silent, OldZone::Region)
    }

    pub(crate) fn valid_anchor(&mut self, pawn: ObjectId) -> bool {
        let Some(anchor) = self.store.read_or(pawn, classes::Pawn::Anchor, None) else { return false };
        let location = self.store.vector(pawn, classes::Actor::Location);
        !self.store.read_or(anchor, classes::NavigationPoint::bBlocked, false)
            && self.reached_destination(pawn, location, self.store.vector(anchor, classes::Actor::Location) - location, Some(anchor))
    }

    fn set_route_cache(&mut self, controller: ObjectId, found: &FoundRoute) {
        let graph = self.nav_graph.get_or_insert_with(Graph::default);
        let route = graph.start_route(&mut self.store, controller, found);
        let mut first = 0;
        if let Some(&n) = route.get(1) {
            let (next, next_location, start_location) = (graph.nodes[n].actor, graph.nodes[n].location, graph.nodes[route[0]].location);
            first = 1;
            if found.start_distance > 0.0 && let Some(pawn) = self.store.read_or(controller, classes::Controller::Pawn, None) {
                let location = self.store.vector(pawn, classes::Actor::Location);
                let to_pawn = (location - next_location).size();
                let along = (start_location - next_location).size();
                let skip = to_pawn < SKIP_ANCHOR_DISTANCE
                    && to_pawn < (along + found.start_distance) * SKIP_ANCHOR_SHARE
                    && !self.any_hit(location, next_location, Vector::ZERO, Some(controller), trace::WORLD)
                    && self.actor_reachable(pawn, next, LineOfSight::Known, AnchorCheck::Skipped);
                first = usize::from(skip);
            }
        }
        self.nav_graph.get_or_insert_with(Graph::default).finish_route(&mut self.store, controller, &route, first);
    }

    pub(crate) fn actor_reachable(&mut self, pawn: ObjectId, target: ObjectId, sight: LineOfSight, anchor: AnchorCheck) -> bool {
        if self.store.is_deleted(target) {
            return false;
        }
        let location = self.store.vector(pawn, classes::Actor::Location);
        let there = self.store.vector(target, classes::Actor::Location);
        let node = self.store.read_or(target, Prop::MyMarker, None).filter(|_| self.store.is_a(target, Kind::Pickup)).unwrap_or(target);
        let radius = self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0);
        if anchor == AnchorCheck::Checked
            && radius <= ANCHOR_SHORTCUT_MAX_RADIUS
            && self.store.is_a(node, Kind::NavigationPoint)
            && self.store.read_or(pawn, classes::Pawn::Anchor, None) == Some(node)
            && self.valid_anchor(pawn)
        {
            let reach = radius.max(ANCHOR_SHORTCUT_MIN_REACH);
            let offset = self.store.vector(node, classes::Actor::Location) - location;
            if offset.x * offset.x + offset.y * offset.y < reach * reach {
                return true;
            }
        }
        let offset = there - location;
        let squared = offset.dot(offset);
        if squared > REACH_DISTANCE_SQUARED || hurt_by_volume(&self.store, pawn, target) {
            return false;
        }
        let in_water = self.store.read_or(target, classes::Actor::PhysicsVolume, None).is_some_and(|volume| self.store.read_or(volume, classes::PhysicsVolume::bWaterVolume, false));
        let able = if in_water { self.store.read_or(pawn, classes::Pawn::bCanSwim, false) } else { self.store.read_or(pawn, classes::Pawn::bCanWalk, false) || self.store.read_or(pawn, classes::Pawn::bCanFly, false) };
        if !able {
            return false;
        }
        if sight == LineOfSight::Unknown {
            let eyes = [location[0], location[1], location[2] + self.store.read_or(pawn, classes::Pawn::BaseEyeHeight, 0.0)];
            let blocked = if self.world_trace_can_hit(target) {
                self.first_hit(eyes.into(), there, Vector::ZERO, Some(pawn), trace::WORLD).is_some_and(|(actor, _)| actor != Some(target))
            } else {
                self.any_hit(eyes.into(), there, Vector::ZERO, Some(pawn), trace::WORLD)
            };
            if blocked {
                return false;
            }
        }
        if self.store.is_a(target, Kind::Pawn) {
            let reach = radius + self.store.read_or(pawn, classes::Pawn::MeleeRange, 0.0).min(radius * 1.5) + self.store.read_or(target, classes::Actor::CollisionRadius, 0.0);
            if squared <= reach * reach {
                return true;
            }
        }
        let to = self.fitted_destination(pawn, there);
        self.reachable(pawn, location, to, Some(target))
    }

    fn fitted_destination(&mut self, pawn: ObjectId, point: Vector) -> Vector {
        let (radius, height) = self.store.collision_size(pawn);
        let mut spot = point;
        let fits = self.store.read_or(pawn, classes::Actor::bCollideWorld, false) && crate::find_spot::find_spot(&mut crate::find_spot::Placing { vm: self, moved: Some(pawn) }, Vector::new(radius, radius, height), &mut spot);
        if fits { spot } else { point }
    }

    pub(crate) fn point_reachable(&mut self, pawn: ObjectId, point: Vector, sight: LineOfSight) -> bool {
        let location = self.store.vector(pawn, classes::Actor::Location);
        let (dx, dy) = (point[0] - location[0], point[1] - location[1]);
        if dx * dx + dy * dy > REACH_DISTANCE_SQUARED {
            return false;
        }
        if sight == LineOfSight::Unknown {
            let eyes = [location[0], location[1], location[2] + self.store.read_or(pawn, classes::Pawn::BaseEyeHeight, 0.0)];
            if self.any_hit(eyes.into(), point, Vector::ZERO, Some(pawn), trace::WORLD) {
                return false;
            }
        }
        let to = self.fitted_destination(pawn, point);
        self.reachable(pawn, location, to, None)
    }

    fn reachable(&mut self, pawn: ObjectId, from: Vector, to: Vector, goal: Option<ObjectId>) -> bool {
        let crouches = self.store.read_or(pawn, classes::Pawn::bCanCrouch, false) && !self.store.read_or(pawn, classes::Pawn::bIsCrouched, false) && !self.store.is_a(pawn, Kind::FPSPawn);
        let standing = self.store.collision_size(pawn);
        let crouched = self.crouch_size(pawn);
        if !crouches || standing == crouched {
            return self.physics_reachable(pawn, from, to, goal);
        }
        self.set_collision_size(pawn, crouched);
        let reached = self.physics_reachable(pawn, from - Vector::new(0.0, 0.0, standing.1 - crouched.1), to, goal);
        self.set_collision_size(pawn, standing);
        reached
    }

    fn physics_reachable(&mut self, pawn: ObjectId, from: Vector, to: Vector, goal: Option<ObjectId>) -> bool {
        let volume = self.store.read_or(pawn, classes::Actor::PhysicsVolume, None);
        if volume.is_some_and(|volume| self.store.read_or(volume, classes::PhysicsVolume::bWaterVolume, false)) {
            return self.medium_reachable(pawn, from, to, goal, HAND_OFFS, Medium::Water);
        }
        if volume.is_some_and(|volume| self.store.is_a(volume, LADDER_VOLUME)) {
            return self.ladder_reachable(pawn, from, to, goal);
        }
        match self.store.physics_of(pawn) {
            Some(EPhysics::Walking | EPhysics::Falling | EPhysics::Swimming | EPhysics::Ladder) => self.walk_reachable(pawn, from, to, goal),
            Some(EPhysics::Flying) => self.medium_reachable(pawn, from, to, goal, HAND_OFFS, Medium::Air),
            _ => false,
        }
    }

    fn ladder_reachable(&mut self, pawn: ObjectId, from: Vector, to: Vector, goal: Option<ObjectId>) -> bool {
        if let Some(goal) = goal
            && let Some(ladder) = self.store.read_or(pawn, classes::Pawn::OnLadder, None)
        {
            let goal_ladder = if self.store.is_a(goal, Kind::Ladder) {
                self.store.read_or(goal, classes::Ladder::MyLadder, None)
            } else if self.store.physics_of(goal) == Some(EPhysics::Ladder) && self.store.is_a(goal, Kind::Pawn) {
                self.store.read_or(goal, classes::Pawn::OnLadder, None)
            } else {
                None
            };
            if goal_ladder == Some(ladder) {
                return true;
            }
        }
        self.walk_reachable(pawn, from, to, goal)
    }

    fn medium_reachable(&mut self, pawn: ObjectId, from: Vector, to: Vector, goal: Option<ObjectId>, hand_offs: u32, medium: Medium) -> bool {
        let step_size = self.store.read_or(pawn, classes::Actor::CollisionRadius, 0.0).max(FLY_STEP);
        let mut location = from;
        let reached = 'reach: {
            for _ in 0..WALK_STEPS {
                let direction = to - location;
                if self.reached_destination(pawn, location, direction, goal) {
                    break 'reach true;
                }
                let (step, threshold) = test_step(direction, step_size);
                let moved;
                (location, moved) = self.fly_move(pawn, location, step, threshold, goal, medium);
                match medium {
                    Medium::Air => match moved {
                        WalkMove::HitGoal => break 'reach true,
                        WalkMove::Moved if self.water_at(location) => {
                            break 'reach self.store.read_or(pawn, classes::Pawn::bCanSwim, false) && !hurt_by_volume(&self.store, pawn, pawn) && hand_offs > 0 && self.medium_reachable(pawn, location, to, goal, hand_offs - 1, Medium::Water);
                        }
                        WalkMove::Moved => {}
                        WalkMove::Stopped | WalkMove::Fell => break 'reach false,
                    },
                    Medium::Water => {
                        if !self.water_at(location) {
                            let left = if hand_offs > 0 { self.leave_water_reachable(pawn, &mut location, to, goal, hand_offs - 1) } else { None };
                            break 'reach left.unwrap_or(matches!(moved, WalkMove::HitGoal));
                        }
                        if hurt_by_volume(&self.store, pawn, pawn) {
                            break 'reach false;
                        }
                        match moved {
                            WalkMove::HitGoal => break 'reach true,
                            WalkMove::Moved => {}
                            WalkMove::Stopped | WalkMove::Fell => break 'reach false,
                        }
                    }
                }
            }
            false
        };
        reached || self.in_marked_warp_zone(location, goal)
    }

    fn leave_water_reachable(&mut self, pawn: ObjectId, at: &mut Vector, to: Vector, goal: Option<ObjectId>, hand_offs: u32) -> Option<bool> {
        if self.store.read_or(pawn, classes::Pawn::bCanFly, false) {
            return Some(self.medium_reachable(pawn, *at, to, goal, hand_offs, Medium::Air));
        }
        if !self.store.read_or(pawn, classes::Pawn::bCanWalk, false) || to.z >= at.z + SWIM_EXIT_HEIGHT {
            return None;
        }
        let rise = (self.store.read_or(pawn, classes::Actor::CollisionHeight, 0.0) + MAX_STEP_HEIGHT).max(to.z - at.z);
        let risen = self.test_move(pawn, at, [0.0, 0.0, rise].into());
        (risen.time >= 1.0).then(|| self.medium_reachable(pawn, *at, to, goal, hand_offs, Medium::Air))
    }

    fn fly_move(&mut self, pawn: ObjectId, from: Vector, step: Vector, threshold: f32, goal: Option<ObjectId>, medium: Medium) -> (Vector, WalkMove) {
        let mut at = from;
        let hit = self.test_move(pawn, &mut at, step);
        if hit_goal(hit, goal) {
            return (at, WalkMove::HitGoal);
        }
        if medium == Medium::Water && !self.water_at(at) {
            let own = self.physics_volume_at(at, None).ok().flatten();
            let line = self.find_water_line(own, from, at);
            if line != at {
                let back = line - at;
                self.test_move(pawn, &mut at, back);
            }
            return (at, WalkMove::Stopped);
        }
        if hit.time < 1.0 {
            let rest = step * (1.0 - hit.time);
            self.test_move(pawn, &mut at, [0.0, 0.0, MAX_STEP_HEIGHT].into());
            if hit_goal(self.test_move(pawn, &mut at, rest), goal) {
                return (at, WalkMove::HitGoal);
            }
        }
        let moved = at - from;
        (at, if moved.dot(moved) >= threshold * threshold { WalkMove::Moved } else { WalkMove::Stopped })
    }

    fn in_marked_warp_zone(&self, at: Vector, goal: Option<ObjectId>) -> bool {
        goal.filter(|&goal| self.store.is_a(goal, Kind::WarpZoneMarker))
            .and_then(|goal| self.store.read_or(goal, classes::WarpZoneMarker::markedWarpZone, None))
            .is_some_and(|zone| self.zone_at(at) == Some(zone))
    }

    pub(crate) fn water_at(&mut self, point: Vector) -> bool {
        self.physics_volume_at(point, None).ok().flatten().is_some_and(|volume| self.store.read_or(volume, classes::PhysicsVolume::bWaterVolume, false))
    }

    pub(crate) fn test_move(&mut self, pawn: ObjectId, at: &mut Vector, delta: Vector) -> MoveHit {
        if nearly_zero(delta) {
            return MoveHit::NONE;
        }
        let (moved, hit) = self.adjusted_sweep(pawn, *at, delta, SweepAgainst::WORLD_AND_ACTORS_BUT_PAWNS, None);
        *at += moved;
        hit
    }

    fn walk_reachable(&mut self, pawn: ObjectId, from: Vector, to: Vector, goal: Option<ObjectId>) -> bool {
        let (radius, height) = self.store.collision_size(pawn);
        let can_jump = self.store.read_or(pawn, classes::Pawn::bCanJump, false);
        let mut step_size = radius.max(if can_jump { 128.0 } else { 12.0 });
        let jump_target = goal.map_or(to, |goal| Vector::new(to.x, to.y, to.z - self.store.read_or(goal, classes::Actor::CollisionHeight, 0.0) + height));
        let hurt = hurt_by_volume(&self.store, pawn, pawn);
        let mut location = from;
        let reached = 'walk: {
            for _ in 0..WALK_STEPS {
                let direction = to - location;
                if self.reached_destination(pawn, location, direction, goal) {
                    break 'walk true;
                }
                if hurt {
                    break 'walk false;
                }
                let (step, threshold) = test_step(Vector::new(direction.x, direction.y, 0.0), step_size);
                let ahead = location + step;
                let blocked = self.trace_bsp(location, ahead, [radius * 0.5, radius * 0.5, height * 0.5].into()).is_some()
                    || self.trace_lines(location, ahead).is_some();
                let walked = if blocked {
                    WalkMove::Stopped
                } else {
                    let walked;
                    (location, walked) = self.walk_move(pawn, location, step, threshold, goal);
                    walked
                };
                let mut answer = None;
                let outside = !matches!(walked, WalkMove::Moved) && self.has_zones() && self.zone_number(location) == 0;
                match walked {
                    WalkMove::Moved => {}
                    WalkMove::HitGoal => answer = Some(true),
                    _ if outside => answer = Some(false),
                    _ if self.store.read_or(pawn, classes::Pawn::bCanFly, false) => answer = Some(self.medium_reachable(pawn, location, to, goal, HAND_OFFS, Medium::Air)),
                    WalkMove::Stopped if can_jump => {
                        let jumped;
                        (location, jumped) = self.find_jump_up(pawn, location, step);
                        answer = (!jumped).then_some(false);
                    }
                    WalkMove::Fell if can_jump => {
                        let jumped;
                        (location, jumped) = self.find_best_jump(pawn, location, jump_target);
                        answer = (!jumped).then_some(false);
                    }
                    WalkMove::Fell if step_size > MAX_STEP_HEIGHT => step_size = MAX_STEP_HEIGHT,
                    WalkMove::Fell | WalkMove::Stopped => answer = Some(false),
                }
                let volume = self.physics_volume_at(location, None).ok().flatten();
                if volume.is_some_and(|volume| self.store.read_or(volume, classes::PhysicsVolume::bWaterVolume, false)) {
                    break 'walk if self.store.read_or(pawn, classes::Pawn::bCanSwim, false) { self.medium_reachable(pawn, location, to, goal, HAND_OFFS, Medium::Water) } else { answer.unwrap_or(false) };
                }
                if let Some(ladder) = volume.filter(|&volume| self.store.read_or(pawn, classes::Pawn::bCanClimbLadders, false) && self.store.is_a(volume, LADDER_VOLUME))
                    && let Some(goal) = goal.filter(|&goal| self.store.read_or(goal, classes::Actor::PhysicsVolume, None) == Some(ladder))
                {
                    let reach = height.max(self.store.read_or(goal, classes::Actor::CollisionHeight, 0.0));
                    break 'walk self.store.vector(ladder, classes::LadderVolume::ClimbDir).dot(to - location).abs() < reach;
                }
                if let Some(answer) = answer {
                    break 'walk answer;
                }
            }
            false
        };
        reached || self.in_marked_warp_zone(location, goal)
    }

    pub(crate) fn walk_move(&mut self, pawn: ObjectId, from: Vector, step: Vector, threshold: f32, goal: Option<ObjectId>) -> (Vector, WalkMove) {
        let (radius, height) = self.store.collision_size(pawn);
        let mut at = from;
        let step = Vector::new(step.x, step.y, 0.0);
        let volume = self.physics_volume_at(from, None).ok().flatten();
        let down = crate::physics::gravity_direction(volume.map_or(crate::physics::DEFAULT_GRAVITY, |volume| self.store.vector(volume, classes::PhysicsVolume::Gravity)));
        let hit = self.test_move(pawn, &mut at, step);
        if hit_goal(hit, goal) {
            return (at, WalkMove::HitGoal);
        }
        if hit.time < 1.0 {
            let wall = at;
            let rest = step * (1.0 - hit.time);
            self.test_move(pawn, &mut at, down * -MAX_STEP_HEIGHT);
            if hit_goal(self.test_move(pawn, &mut at, rest), goal) {
                return (at, WalkMove::HitGoal);
            }
            let back = self.test_move(pawn, &mut at, down * MAX_STEP_HEIGHT);
            if back.time < 1.0 && back.normal[2] < MIN_FLOOR_Z {
                return (wall, WalkMove::Stopped);
            }
        }
        let ledge = at;
        let floor = self.test_move(pawn, &mut at, down * FLOOR_DROP);
        let embedded = self.find_floor(pawn, at, radius, height, 0.0).is_some_and(|f| f.distance <= 0.0 && f.normal[2] >= MIN_FLOOR_Z);
        if !embedded && (floor.time >= 1.0 || floor.normal[2] < MIN_FLOOR_Z) {
            return (ledge, WalkMove::Fell);
        }
        if hit_goal(floor, goal) {
            return (at, WalkMove::HitGoal);
        }
        let moved = at - from;
        if moved.dot(moved) < threshold * threshold {
            return (at, WalkMove::Stopped);
        }
        (at, WalkMove::Moved)
    }
}

pub(crate) enum WalkMove {
    Moved,
    Stopped,
    Fell,
    HitGoal,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Medium {
    Air,
    Water,
}

fn hit_goal(hit: MoveHit, goal: Option<ObjectId>) -> bool {
    goal.is_some() && hit.actor == goal
}

fn test_step(direction: Vector, step_size: f32) -> (Vector, f32) {
    if direction.dot(direction) >= step_size * step_size {
        (direction.safe_normal() * step_size, WALK_MIN_MOVE)
    } else {
        (direction, WALK_MIN_LAST_MOVE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_step_cuts_long_moves_and_keeps_the_last_one() {
        let (step, threshold) = test_step(Vector::new(400.0, 0.0, 0.0), FLY_STEP);
        assert_eq!((step.x, step.y, step.z, threshold), (FLY_STEP, 0.0, 0.0, WALK_MIN_MOVE));
        let (step, threshold) = test_step(Vector::new(0.0, 30.0, 40.0), FLY_STEP);
        assert_eq!((step.x, step.y, step.z, threshold), (0.0, 30.0, 40.0, WALK_MIN_LAST_MOVE));
    }

    #[test]
    fn a_goal_takes_the_first_free_slot_once() {
        let (a, b) = (Some(ObjectId(1)), Some(ObjectId(2)));
        let mut goals = [a, None, None, None];
        note_goal(&mut goals, b);
        note_goal(&mut goals, b);
        note_goal(&mut goals, a);
        assert_eq!(goals, [a, b, None, None]);
    }

    #[test]
    fn a_path_seen_before_in_the_same_search_is_not_visited_again() {
        let mut paths = [None; GOAL_LIST];
        assert!(first_visit(&mut paths, Some(ObjectId(5))));
        assert!(first_visit(&mut paths, Some(ObjectId(6))));
        assert!(!first_visit(&mut paths, Some(ObjectId(5))));
        assert_eq!(paths, [Some(ObjectId(5)), Some(ObjectId(6)), None, None]);
        let mut full = [1, 2, 3, 4].map(|i| Some(ObjectId(i)));
        assert!(first_visit(&mut full, Some(ObjectId(9))));
    }

    #[test]
    fn path_searches_clear_unless_script_passes_false() {
        assert_eq!(path_reset(&[], 0), PathReset::Clear);
        assert_eq!(path_reset(&[Value::Bool(true)], 0), PathReset::Clear);
        assert_eq!(path_reset(&[Value::Bool(false)], 0), PathReset::Keep);
    }

    #[test]
    fn anchor_candidates_keep_the_nearest_with_later_nodes_first_on_ties() {
        let mut near: Vec<(i32, usize)> = (0..40).map(|node| (100 - node as i32, node)).collect();
        near.extend([(5, 40), (5, 41)]);
        keep_nearest(&mut near);
        assert_eq!(near.len(), ANCHOR_CANDIDATES);
        assert_eq!(&near[..3], &[(5, 41), (5, 40), (61, 39)]);
        assert_eq!(near[ANCHOR_CANDIDATES - 1], (90, 10));
    }

    #[test]
    fn a_search_leaves_its_sorted_list_and_route_on_the_nodes_until_cleared() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        let nav = package.class("NavigationPoint", Some(actor));
        for name in ["visitedWeight", "cost", "ExtraCost"] {
            package.property(nav, name, PropertyType::Int, 0);
        }
        for name in ["nextOrdered", "prevOrdered", "previousPath"] {
            package.property(nav, name, PropertyType::Object, 0);
        }
        package.property(nav, "bEndPoint", PropertyType::Bool, 0);
        package.class("Pawn", Some(actor));
        let dir = package.write_to_temp("nav-ordered-list").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let nav = vm.find_class("Fixture", "NavigationPoint").unwrap();
        let pawn = vm.find_class("Fixture", "Pawn").unwrap();
        let [a, b, c, d] = [(); 4].map(|()| vm.new_object(nav, None));
        let pawn = vm.new_object(pawn, None);
        let spec = |end: usize, distance: i32| Spec { object: pawn, end, distance, radius: 0, height: 0, flags: 0, max_landing: 0, forced: false };
        let node = |actor: ObjectId, specs: Vec<Spec>| Node { actor, location: Vector::ZERO, radius: 0.0, height: 0.0, specs };
        let graph = Graph {
            nodes: vec![node(a, vec![spec(1, 10), spec(2, 5)]), node(b, vec![spec(3, 1)]), node(c, vec![spec(1, 2)]), node(d, Vec::new())],
            index: [a, b, c, d].into_iter().enumerate().map(|(i, n)| (n, i)).collect(),
            ..Graph::default()
        };
        vm.nav_graph = Some(graph);
        vm.clear_paths();
        vm.store.set(d, classes::NavigationPoint::bEndPoint, Value::Bool(true));
        vm.store.set(a, classes::NavigationPoint::visitedWeight, Value::Int(0));
        let graph = vm.nav_graph.take().unwrap();
        let found = vm.breadth_path_to(&graph, pawn, a, Evaluator::EndPoint).unwrap();
        vm.nav_graph = Some(graph);
        assert_eq!(found, (Some(d), 1.0));
        let links = |vm: &Vm<std::sync::Arc<p2_package::Loader>>, field: crate::native::Field<Option<ObjectId>>| [a, b, c, d].map(|n| vm.store.read_or(n, field, None));
        assert_eq!(links(&vm, classes::NavigationPoint::nextOrdered), [Some(c), Some(d), Some(b), None]);
        assert_eq!(links(&vm, classes::NavigationPoint::prevOrdered), [None, Some(c), Some(a), Some(b)]);
        assert_eq!(links(&vm, classes::NavigationPoint::previousPath), [None, Some(c), Some(a), Some(b)]);
        assert_eq!([a, b, c, d].map(|n| vm.store.read_or(n, classes::NavigationPoint::visitedWeight, 0)), [0, 7, 5, 8]);
        vm.store.set(c, classes::NavigationPoint::nextOrdered, Value::Object(Some(d)));
        let graph = vm.nav_graph.take().unwrap();
        let route = graph.start_route(&mut vm.store, pawn, &FoundRoute { best: 3, start_distance: 0.0, end_distance: 0.0 });
        vm.nav_graph = Some(graph);
        assert_eq!(route, [0, 2, 1, 3]);
        assert_eq!(links(&vm, classes::NavigationPoint::nextOrdered), [Some(c), Some(d), Some(b), None]);
        vm.clear_paths();
        assert_eq!(links(&vm, classes::NavigationPoint::nextOrdered), [None; 4]);
        assert_eq!(links(&vm, classes::NavigationPoint::previousPath), [None; 4]);
        assert_eq!([a, b, c, d].map(|n| vm.store.read_or(n, classes::NavigationPoint::visitedWeight, 0)), [UNVISITED; 4]);
        vm.store.set(a, classes::NavigationPoint::bEndPoint, Value::Bool(true));
        let mut draws = vm.rng.clone();
        let graph = vm.nav_graph.take().unwrap();
        let found = vm.breadth_path_to(&graph, pawn, a, Evaluator::Random).unwrap();
        assert_eq!(found, (Some(a), 1000.0 + draws.frand()));
        assert_eq!(vm.rng.rand(), draws.rand());
    }
}
