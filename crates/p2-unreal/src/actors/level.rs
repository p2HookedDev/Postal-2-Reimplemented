use crate::enums::{ENetMode, ENetRole, EPhysics};
use crate::states::{EVENT_NAMES, Event};
use crate::travel::{DISCONNECT, PendingLoad, TravelItems, TravelSource, TravelUrl, add_option};
use crate::volumes::{OldZone, ZoneEvents};
use crate::{ClassId, Error, InteractionOrder, Kind, NameId, ObjectId, LoaderRef, Value, Vm};
use super::{MAX_TICK, MIN_TICK, add_time};
use crate::classes;

#[cfg(test)]
mod login;

const INTERACTIONS: &str = "interactions";

#[derive(Debug, Default)]
pub(super) struct PendingTicks(Vec<u64>);

impl PendingTicks {
    fn include(&mut self, actors: &[ObjectId]) {
        for &ObjectId(id) in actors {
            let word = id as usize / 64;
            if word >= self.0.len() {
                self.0.resize(word + 1, 0);
            }
            self.0[word] |= 1u64 << (id % 64);
        }
    }

    fn contains(&self, ObjectId(id): ObjectId) -> bool {
        self.0.get(id as usize / 64).is_some_and(|bits| bits & (1u64 << (id % 64)) != 0)
    }

    fn finish(&mut self, ObjectId(id): ObjectId) {
        self.0[id as usize / 64] &= !(1u64 << (id % 64));
    }
}

impl<L: LoaderRef> Vm<L> {
    pub fn detail_change(&mut self) -> Result<(), (String, &'static str, Error)> {
        const DETAIL_CHANGE: &str = "DetailChange";
        let Some(level) = self.level else { return Ok(()) };
        self.store.set(level, classes::LevelInfo::bHighDetailMode, Value::Bool(crate::HIGH_DETAIL_ACTORS));
        if let Some(game) = self.store.read_or(level, classes::LevelInfo::Game, None) {
            self.event(game, DETAIL_CHANGE, []).map_err(|error| (self.store.object(game).path.clone(), DETAIL_CHANGE, error))?;
        }
        Ok(())
    }

    pub fn login(&mut self, options: &str) -> Result<Option<(ObjectId, Option<ObjectId>)>, Error> {
        let Some(level) = self.level() else { return Ok(None) };
        let Some(game) = self.store.read_or(level, classes::LevelInfo::Game, None) else { return Ok(None) };
        let Some(class) = self.store.object(game).class else { return Ok(None) };
        let Some(login) = self.find_object_function(game, "Login")? else { return Ok(None) };
        let mut request = TravelUrl::parse(options);
        let url = match &self.pending_load {
            Some(PendingLoad::New(url) | PendingLoad::Save(url)) => url,
            Some(PendingLoad::Begun) => &self.level_url,
            None if request.loads_save() => {
                self.add_default_player_options(&mut request);
                &request
            }
            None if request.options.is_empty() && request.portal.is_empty() => &self.level_url,
            None => {
                for option in &self.level_url.options {
                    add_option(&mut request.options, option);
                }
                &request
            }
        };
        let options = Value::Str(url.options_text().into());
        let args = [Value::Str(url.portal.as_str().into()), options.clone(), Value::Str("".into())];
        let Some(Value::Object(Some(player))) = self.call(&login, Some(game), class, args)? else { return Ok(None) };
        self.set_player(player)?;
        self.store.set(player, classes::Actor::Role, Value::Byte(ENetRole::Authority as u8));
        self.store.set(player, classes::Actor::RemoteRole, Value::Byte(ENetRole::SimulatedProxy as u8));
        self.store.set(player, classes::PlayerController::ShowFlags, Value::Int(crate::show::PLAYER_SHOW_FLAGS.cast_signed()));
        self.store.set(player, classes::PlayerController::RendMap, Value::Int(crate::show::PLAYER_REND_MAP));
        if let Some(post_login) = self.find_object_function(game, "PostLogin")? {
            self.call(&post_login, Some(game), class, [Value::Object(Some(player)), options])?;
        }
        let pawn = |vm: &Self| vm.store.read_or(player, classes::Controller::Pawn, None);
        if pawn(self).is_some() {
            self.event(player, Event::TravelPreAccept, [])?;
            if let Some(current) = pawn(self) {
                self.event(current, Event::TravelPreAccept, [])?;
            }
            let accepted = self.arrive(player)?;
            for &actor in accepted.iter().rev() {
                self.event(actor, Event::TravelPreAccept, Vec::new())?;
            }
            if let Some(current_game) = self.store.read_or(level, classes::LevelInfo::Game, None) {
                self.event(current_game, Event::AcceptInventory, [Value::Object(pawn(self))])?;
            }
            for &actor in accepted.iter().rev() {
                self.event(actor, Event::TravelPostAccept, Vec::new())?;
            }
            self.event(player, Event::TravelPostAccept, Vec::new())?;
        }
        if request.has_option(DISCONNECT) {
            self.disconnected()?;
        }
        Ok(Some((player, pawn(self))))
    }

    pub(crate) fn load_level(&mut self, map: p2_package::PackageId) -> Result<Vec<ObjectId>, Error> {
        self.pending_load = None;
        let mut actors = vec![None; self.loader.package(map).package.exports.len()];
        for (export, slot) in actors.iter_mut().enumerate() {
            let object = self.load_object(map, export)?;
            if self.store.is_a(object, Kind::LevelInfo) && self.level.is_none() {
                self.level = Some(object);
            }
            if self.store.is_a(object, Kind::Actor) {
                *slot = Some(object);
                if let Some(loading) = &mut self.options.level_loading {
                    loading.actors += 1;
                    (loading.on_actor)(loading.actors);
                }
            }
            if self.store.is_a(object, Kind::SceneManager) {
                self.construct_scene_manager(object);
            }
        }
        let order = self.build_world(map);
        self.level_url.map = self.loader.package(map).name.clone();
        Ok(level_actor_order(actors, &order))
    }

    pub fn begin_play(
        &mut self,
        map: p2_package::PackageId,
        game_class: ClassId,
        options: &str,
    ) -> Result<Vec<(String, &'static str, Error)>, Error> {
        let loaded = self.load_level(map);
        let loading = self.options.level_loading.take();
        let mut actors = loaded?;
        if let Some(loading) = loading {
            let map_name = self.level_url.map.clone();
            self.set_config_string(crate::config::SYSTEM, crate::config::LEVEL_LOADING_DATA, &map_name, &loading.actors.to_string());
        }
        self.diagnostics.retail_gaps = Some(self.retail_gaps(&actors));
        let level = self.level.ok_or_else(|| Error::Unsupported("map without a LevelInfo".to_owned()))?;
        let mut url = TravelUrl::parse(options);
        url.options.retain(|option| !option.eq_ignore_ascii_case(DISCONNECT));
        if self.viewport().is_none() && !crate::is_entry_map(&self.level_url.map) {
            self.add_default_player_options(&mut url);
        }
        let game_class = self.level_game_class(level, &url).unwrap_or(game_class);
        let own_depth = self.store.read_or(level, classes::LevelInfo::HubStackLevel, 0);
        self.store.set(level, classes::LevelInfo::HubStackLevel, Value::Int(url.hub_stack_level(self.left_hub_stack_level, own_depth)));
        self.level_address = Some(self.parse_level_address(options));
        url.map = std::mem::take(&mut self.level_url.map);
        self.level_url = url.clone();
        crate::natives::update_time(self, level);
        let default_volume = self.default_physics_volume()?;
        if let Some(volume) = default_volume.filter(|volume| !actors.contains(volume)) {
            actors.push(volume);
        }
        for &actor in &actors {
            self.store.set(actor, classes::Actor::LastRenderTime, Value::Float(0.0));
            self.store.set(actor, classes::Actor::Touching, Value::Array(Vec::new()));
            self.store.set(actor, classes::Actor::PhysicsVolume, Value::Object(default_volume));
        }
        let mut errors = Vec::new();
        self.store.set(level, classes::LevelInfo::bHighDetailMode, Value::Bool(crate::HIGH_DETAIL_ACTORS));
        let game = match self.store.read_or(level, classes::LevelInfo::Game, None) {
            Some(game) => Some(game),
            None => self.spawn(game_class, None, [None, None])?,
        };
        self.store.set(level, classes::LevelInfo::Game, Value::Object(game));
        if self.store.read_or(level, classes::LevelInfo::bBegunPlay, false) {
            self.restore_level_time(level);
            self.pending_load = Some(PendingLoad::Begun);
            return Ok(errors);
        }
        if let Some(game) = game.filter(|game| !actors.contains(game)) {
            actors.push(game);
        }
        for clock in [classes::LevelInfo::TimeSeconds, classes::LevelInfo::TimeSecondsAlways] {
            self.store.set(level, clock, Value::Float(0.0));
        }
        self.store.set(level, classes::LevelInfo::bBegunPlay, Value::Bool(true));
        self.store.set(level, classes::LevelInfo::bStartup, Value::Bool(true));
        if let Some(game) = game {
            errors.extend(self.init_game(game, &mut url, &actors));
        }
        let starts = |vm: &Self, actor: ObjectId| !vm.store.is_deleted(actor) && !vm.store.read_or(actor, classes::Actor::bScriptInitialized, false);
        for event in [Event::PreBeginPlay, Event::BeginPlay, Event::PostBeginPlay, Event::PostNetBeginPlay, Event::SetInitialState] {
            let post_begin_play = matches!(event, Event::PostBeginPlay);
            if post_begin_play {
                for &actor in &actors {
                    if starts(self, actor)
                        && let Err(e) = self.set_zone(actor, ZoneEvents::Silent, OldZone::Level)
                    {
                        errors.push((self.store.object(actor).path.clone(), "SetZone", e));
                    }
                }
                self.link_volumes(&actors);
            }
            for &actor in &actors {
                if !starts(self, actor) {
                    continue;
                }
                if let Err(e) = self.event(actor, event, Vec::new()) {
                    errors.push((self.store.object(actor).path.clone(), EVENT_NAMES[event as usize], e));
                }
                if post_begin_play {
                    self.volume_list_may_change(actor);
                }
                if post_begin_play && self.store.is_a(actor, Kind::SceneManager) && !self.store.is_deleted(actor) {
                    self.prepare_path(actor);
                }
                if post_begin_play
                    && self.store.is_a(actor, Kind::Volume)
                    && !self.store.is_deleted(actor)
                    && let Err(e) = self.spawn_deco_list(actor)
                {
                    errors.push((self.store.object(actor).path.clone(), "DecoList", e));
                }
            }
        }
        let live = |vm: &Self, actor: ObjectId, name: crate::native::Field<NameId>| if vm.store.is_deleted(actor) { NameId::NONE } else { vm.store.read_or(actor, name, NameId::NONE) };
        let tags: Vec<_> = actors.iter().map(|&actor| live(self, actor, classes::Actor::Tag)).collect();
        for &actor in &actors {
            if let Some(base) = attach_target(live(self, actor, classes::Actor::AttachTag), &actors, &tags)
                && let Err(e) = self.set_base(actor, Some(base), [0.0, 0.0, 1.0].into())
            {
                errors.push((self.store.object(actor).path.clone(), "AttachTag", e));
            }
        }
        for &actor in &actors {
            let bases_itself = !self.store.is_deleted(actor)
                && self.store.read_or(actor, classes::Actor::AttachTag, NameId::NONE) == NameId::NONE
                && self.store.read_or(actor, classes::Actor::bCollideWorld, false)
                && self.store.read_or(actor, classes::Actor::bShouldBaseAtStartup, false)
                && matches!(EPhysics::from_byte(self.store.read_or(actor, classes::Actor::Physics, 0u8)), Some(EPhysics::None | EPhysics::Rotating));
            if bases_itself && let Err(e) = self.find_base(actor) {
                errors.push((self.store.object(actor).path.clone(), "bShouldBaseAtStartup", e));
            }
        }
        self.store.set(level, classes::LevelInfo::bStartup, Value::Bool(false));
        self.pending_load = Some(PendingLoad::New(url));
        Ok(errors)
    }

    fn init_game(&mut self, game: ObjectId, url: &mut TravelUrl, actors: &[ObjectId]) -> Vec<(String, &'static str, Error)> {
        let mut errors = Vec::new();
        let rewritten = match self.event_outs(game, Event::InitGame, vec![Value::Str(url.options_text().into()), Value::Str(String::new().into())]) {
            Ok(outs) => outs.and_then(|outs| outs.into_iter().next()),
            Err(e) => {
                errors.push((self.store.object(game).path.clone(), EVENT_NAMES[Event::InitGame as usize], e));
                None
            }
        };
        if let Some(Value::Str(rewritten)) = rewritten {
            for option in TravelUrl::parse(&rewritten).options {
                add_option(&mut url.options, &option);
            }
        }
        if self.net_mode() != Some(ENetMode::Standalone) || self.store.read_or(game, classes::GameInfo::bGameHighDetail, true) {
            return errors;
        }
        for &actor in actors {
            if self.store.is_deleted(actor) || !self.store.read_or(actor, classes::Actor::bHighDetail, false) {
                continue;
            }
            self.store.set(actor, classes::Actor::bStatic, Value::Bool(false));
            self.store.set(actor, classes::Actor::bNoDelete, Value::Bool(false));
            if let Err(e) = self.destroy(actor) {
                errors.push((self.store.object(actor).path.clone(), "bHighDetail", e));
            }
        }
        errors
    }

    pub fn paused(&self) -> bool {
        self.level.is_some_and(|level| self.store.read_or(level, classes::LevelInfo::Pauser, None).is_some())
    }

    pub fn tick_level(&mut self, real: f32) -> Vec<(String, Error)> {
        self.store.count_work = self.diagnostics.count_work;
        self.world.frame += 1;
        let (delta, paused) = self.advance_level_time(real);
        let phase = self.profile_start();
        let mut errors = if paused { Vec::new() } else { self.karma_tick(delta) };
        self.profile_phase("karma", phase);
        let actors = self.tick_list(paused);
        self.tick_actor_list(actors, delta, &mut errors);
        if paused && let Err(e) = self.paused_input(delta) {
            errors.push(("paused input".to_owned(), e));
        }
        if let Err(e) = self.subtitle_tick() {
            errors.push(("subtitles".to_owned(), e));
        }
        if !paused && let Err(e) = self.injuries_tick(delta) {
            errors.push(("injuries".to_owned(), e));
        }
        let phase = self.profile_start();
        if let Err(e) = self.process_interactions("Process_Tick", Value::Float(delta), InteractionOrder::GlobalFirst) {
            errors.push((INTERACTIONS.to_owned(), e));
        }
        self.profile_phase(INTERACTIONS, phase);
        errors.extend(self.tick_entry(real));
        errors
    }

    pub(crate) fn render_age(&self, actor: ObjectId) -> f64 {
        self.world.time_seconds - f64::from(self.store.read_or(actor, classes::Actor::LastRenderTime, 0.0_f32))
    }

    pub(crate) fn level_seconds(&self) -> f32 {
        self.level.map_or(0.0, |level| self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0))
    }

    pub(crate) fn restore_level_time(&mut self, level: ObjectId) {
        self.world.time_seconds = f64::from(self.store.read_or(level, classes::LevelInfo::TimeSeconds, 0.0_f32));
        self.world.time_seconds_always = f64::from(self.store.read_or(level, classes::LevelInfo::TimeSecondsAlways, 0.0_f32));
    }

    pub(crate) fn advance_level_time(&mut self, real: f32) -> (f32, bool) {
        let mut delta = real;
        let mut paused = false;
        if let Some(level) = self.level {
            crate::natives::update_time(self, level);
            delta = real * self.store.read_or(level, classes::LevelInfo::TimeDilation, 1.0);
            paused = self.store.read_or(level, classes::LevelInfo::Pauser, None).is_some();
            if !paused {
                self.world.time_seconds += f64::from(delta);
            }
            self.world.time_seconds_always += f64::from(delta);
            self.store.set(level, classes::LevelInfo::TimeSeconds, Value::Float(self.world.time_seconds as f32));
            self.store.set(level, classes::LevelInfo::TimeSecondsAlways, Value::Float(self.world.time_seconds_always as f32));
            if let Some(Value::Str(url)) = self.store.get(level, classes::LevelInfo::NextURL)
                && !url.is_empty()
            {
                let countdown = match self.store.get(level, classes::LevelInfo::NextSwitchCountdown) {
                    Some(Value::Float(countdown)) => countdown - real,
                    _ => 0.0,
                };
                self.store.set(level, classes::LevelInfo::NextSwitchCountdown, Value::Float(countdown));
                if countdown <= 0.0 {
                    let items = TravelItems::from(self.store.read_or(level, classes::LevelInfo::bNextItems, false));
                    self.queue_travel(&url, TravelSource::Server, items);
                    self.store.set(level, classes::LevelInfo::NextURL, Value::Str(String::new().into()));
                }
            }
        }
        (delta.clamp(MIN_TICK, MAX_TICK), paused)
    }

    pub(crate) fn tick_list(&mut self, paused: bool) -> Vec<ObjectId> {
        let phase = self.profile_start();
        let mut actors = self.dynamic_actors();
        if paused {
            let player = self.player();
            actors.retain(|&o| self.store.read_or(o, classes::Actor::bAlwaysTick, false) && Some(o) != player);
        }
        self.profile_phase("actor list", phase);
        actors
    }

    pub(crate) fn tick_actor_list(&mut self, mut actors: Vec<ObjectId>, delta: f32, errors: &mut Vec<(String, Error)>) {
        let paused = self.paused();
        let mut seen = ObjectId::from_index(self.store.objects.len() as u32);
        let mut pending = std::mem::take(&mut self.store.dynamic_ids.pending);
        pending.0.clear();
        pending.include(&actors);
        let mut waiting = Vec::new();
        let mut next = 0;
        while let Some(&actor) = actors.get(next) {
            next += 1;
            self.tick_after_owner(actor, &mut pending, delta, &mut waiting, errors);
            self.join_spawned(&mut seen, paused, &mut actors, &mut pending);
        }
        let mut ticked = true;
        while ticked && !waiting.is_empty() {
            ticked = false;
            for actor in std::mem::take(&mut waiting).into_iter().rev() {
                ticked |= self.tick_after_owner(actor, &mut pending, delta, &mut waiting, errors);
                let joined = actors.len();
                self.join_spawned(&mut seen, paused, &mut actors, &mut pending);
                waiting.extend_from_slice(&actors[joined..]);
            }
        }
        actors.clear();
        self.store.dynamic_ids.spare = actors;
        self.store.dynamic_ids.pending = pending;
    }

    fn join_spawned(&self, seen: &mut ObjectId, paused: bool, actors: &mut Vec<ObjectId>, pending: &mut PendingTicks) {
        let end = ObjectId::from_index(self.store.objects.len() as u32);
        if *seen == end {
            return;
        }
        let ticks = |&actor: &ObjectId| {
            !self.store.is_deleted(actor) && !self.store.read_or(actor, classes::Actor::bStatic, false) && (!paused || self.store.read_or(actor, classes::Actor::bAlwaysTick, false))
        };
        let first = actors.len();
        actors.extend(self.store.actor_ids.range(*seen..end).copied().filter(ticks));
        pending.include(&actors[first..]);
        *seen = end;
    }

    fn tick_after_owner(&mut self, actor: ObjectId, pending: &mut PendingTicks, delta: f32, waiting: &mut Vec<ObjectId>, errors: &mut Vec<(String, Error)>) -> bool {
        if self.store.is_deleted(actor) {
            return false;
        }
        let waits_for = |vm: &Self, property: crate::native::Field<Option<ObjectId>>| vm.store.read_or(actor, property, None).is_some_and(|other| pending.contains(other) && !vm.store.is_deleted(other));
        if waits_for(self, classes::Actor::Owner) || (self.store.is_a(actor, Kind::Pawn) && waits_for(self, classes::Pawn::Controller)) {
            waiting.push(actor);
            return false;
        }
        pending.finish(actor);
        let started = self.profile_start();
        if let Err(e) = self.tick_actor(actor, delta) {
            errors.push((self.store.object(actor).path.clone(), e));
        }
        if let Some(started) = started {
            let class = self.store.names[self.store.object(actor).class_name.0 as usize].as_str();
            add_time(self.diagnostics.tick_profile.get_or_insert_default(), class, started.elapsed());
        }
        true
    }

    pub fn class_of_object(&mut self, object: ObjectId) -> Result<Option<ClassId>, Error> {
        if let Some(&class) = self.script.lookups.class_objects.get(&object) {
            return Ok(class);
        }
        let Some((package, name)) = self.store.object(object).path.split_once('.') else { return Ok(None) };
        let (package, name) = (package.to_owned(), name.to_owned());
        let class = match self.find_class(&package, &name) {
            Ok(class) => Some(class),
            Err(Error::ClassNotFound(_) | Error::PackageNotLoaded(_)) => None,
            Err(e) => return Err(e),
        };
        self.script.lookups.class_objects.insert(object, class);
        Ok(class)
    }
}

fn level_actor_order(mut exports: Vec<Option<ObjectId>>, order: &[i32]) -> Vec<ObjectId> {
    let mut actors = Vec::with_capacity(order.len().min(exports.len()));
    for &reference in order {
        if let Ok(index) = usize::try_from(reference)
            && let Some(index) = index.checked_sub(1)
            && let Some(actor) = exports.get_mut(index).and_then(Option::take)
        {
            actors.push(actor);
        }
    }
    // Keep unlisted actors in export order for maps with incomplete level tables.
    actors.extend(exports.into_iter().flatten());
    actors
}

fn attach_target(wanted: NameId, actors: &[ObjectId], tags: &[NameId]) -> Option<ObjectId> {
    if wanted == NameId::NONE {
        return None;
    }
    tags.iter().position(|&tag| tag == wanted).map(|i| actors[i])
}

#[cfg(test)]
mod tests {
    use super::attach_target;
    use crate::{NameId, ObjectId, TravelUrl};
    use crate::travel::TravelSource;

    #[test]
    fn level_order_skips_empty_and_repeated_slots_and_keeps_unlisted_actors() {
        let [a, b, c, d] = [9, 6, 8, 2].map(ObjectId);
        let exports = vec![Some(a), None, Some(b), Some(c), Some(d)];
        assert_eq!(super::level_actor_order(exports.clone(), &[]), [a, b, c, d]);
        assert_eq!(super::level_actor_order(exports, &[4, 0, -1, 2, 4, 3, 6, i32::MIN]), [c, b, a, d]);
    }

    #[test]
    fn pending_ticks_preserve_finished_owners_when_new_actors_join() {
        let mut pending = super::PendingTicks::default();
        pending.include(&[ObjectId(0), ObjectId(63), ObjectId(64), ObjectId(1024)]);
        pending.finish(ObjectId(63));
        pending.include(&[ObjectId(65), ObjectId(1100)]);
        for id in 0..1200 {
            assert_eq!(pending.contains(ObjectId(id)), matches!(id, 0 | 64 | 65 | 1024 | 1100));
        }
        pending.0.clear();
        pending.include(&[ObjectId(1100)]);
        assert!(!pending.contains(ObjectId(64)));
    }

    #[test]
    fn server_travel_keeps_the_level_url_and_restart_reloads_it() {
        let options = ["Game=GameTypes.GameSinglePlayer", "peer", "Name=Player"].map(String::from).to_vec();
        let current = TravelUrl { map: "suburbs-1".to_owned(), options, portal: String::new() };
        let next = |url| TravelSource::Server.browse(url, &current).unwrap();
        assert_eq!(next("suburbs-2#FromSuburbs1").text(), "suburbs-2?Game=GameTypes.GameSinglePlayer?Name=Player#FromSuburbs1");
        assert_eq!(next("?Game=Extra.Game").text(), "suburbs-1?Game=Extra.Game?Name=Player");
        assert_eq!(next("?Restart"), current);
        assert_eq!(next("suburbs-2?restart"), current);
    }

    #[test]
    fn attach_tag_picks_the_first_tagged_actor() {
        let actors = [ObjectId(10), ObjectId(11), ObjectId(12)];
        let tags = [NameId(5), NameId(7), NameId(7)];
        assert_eq!(attach_target(NameId(7), &actors, &tags), Some(ObjectId(11)));
        assert_eq!(attach_target(NameId(9), &actors, &tags), None);
        assert_eq!(attach_target(NameId::NONE, &actors, &[NameId::NONE; 3]), None);
    }
}
