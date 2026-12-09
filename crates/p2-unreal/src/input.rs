use std::sync::Arc;

use p2_package::Ini;
use rustc_hash::FxHashMap;
use p2_script::Type;
use p2_script::flags::{CPF_INPUT, CPF_OPTIONAL_PARM, FUNC_EXEC};

use p2_assets::pose::mesh_to_world;
use p2_assets::{SKELETAL_MESH_CLASS, VERT_MESH_CLASS};
pub use p2_handoff::DEFAULT_FOV;
use p2_math::{Rotator, Vector};
use crate::bones::{MODEL, STATIC_MESH};
use crate::collision::Placement;
use crate::enums::EDrawType;
use crate::object::Stamp;
use crate::Prop;
use crate::{Error, LoaderRef, ObjectId, Value, Vm, zero_slot};
use crate::classes;

const PLAYER_CALC_VIEW: &str = "PlayerCalcView";

/// Retail builds a mirror's, warp's or sky's scene with no view actor, so there the owner rule sees no owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewScene {
    Main,
    Child,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerView {
    pub actor: Option<ObjectId>,
    pub location: Vector,
    pub rotation: Rotator,
    pub behind: bool,
    pub interpolating: bool,
    pub cutscene: bool,
    pub bob_time: f32,
}

const AXIS_RATE: f32 = 20.0;
const ANALOG_SCALE: f32 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Press,
    Hold,
    Release,
    Axis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyChange {
    Press,
    Release,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ByteKind {
    Button,
    Pulse,
    Toggle,
    Count,
}

impl ByteKind {
    const ALL: [Self; 4] = [Self::Button, Self::Pulse, Self::Toggle, Self::Count];

    fn label(self) -> &'static str {
        match self {
            Self::Button => "BUTTON",
            Self::Pulse => "PULSE",
            Self::Toggle => "TOGGLE",
            Self::Count => "COUNT",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum InputCommand {
    Byte { kind: ByteKind, name: Box<str> },
    Axis { name: Box<str>, speed: f32, invert: f32, joystick: bool },
    Word(Box<str>),
}

impl InputCommand {
    fn parse(command: &str) -> Self {
        let (word, rest) = split_word(command);
        let (name, _) = split_word(rest);
        if let Some(kind) = ByteKind::ALL.into_iter().find(|kind| word.eq_ignore_ascii_case(kind.label())) {
            return Self::Byte { kind, name: name.into() };
        }
        if word.eq_ignore_ascii_case("AXIS") {
            return Self::Axis {
                name: name.into(),
                speed: parse_option(rest, "SPEED=").unwrap_or(1.0),
                invert: parse_option(rest, "INVERT=").map_or(1.0, f32::trunc),
                joystick: parse_option(rest, "SPEEDBASE=").unwrap_or(0.0) > 0.0,
            };
        }
        Self::Word(word.into())
    }
}

#[derive(Debug, PartialEq)]
struct BoundCommand {
    text: Box<str>,
    on_release: Option<Box<str>>,
    input: InputCommand,
}

#[derive(Debug, PartialEq)]
struct BoundCommands {
    text: Box<str>,
    commands: Vec<BoundCommand>,
}

impl BoundCommands {
    fn parse(text: &str) -> Self {
        let commands = text.split('|').map(str::trim).filter(|c| !c.is_empty());
        let commands = commands.map(|command| BoundCommand { text: command.into(), on_release: parse_command(command, "OnRelease").map(Into::into), input: InputCommand::parse(command) });
        Self { text: text.into(), commands: commands.collect() }
    }
}

pub(crate) const INPUT_CLASS: &str = "Input";
pub(crate) const INPUT_SECTION: &str = "Engine.Input";
pub(crate) const ALIASES: &str = "Aliases";

#[derive(Debug, Default)]
pub(crate) struct Input {
    keys: FxHashMap<String, Arc<BoundCommands>>,
    aliases: std::collections::BTreeMap<usize, (String, Arc<BoundCommands>)>,
    player: Option<ObjectId>,
    held: Vec<Arc<str>>,
    taken: Vec<Arc<str>>,
    in_alias: bool,
    cull_tags: Vec<crate::NameId>,
}

impl Input {
    pub(crate) fn forget_player(&mut self) {
        self.player = None;
    }

    pub(crate) fn bind(&mut self, layers: &[&Ini], sections: &[String]) {
        self.keys.clear();
        self.aliases.clear();
        for (key, value) in sections.iter().flat_map(|section| layers.iter().flat_map(move |ini| ini.section(section))) {
            self.bind_key(key, value);
        }
    }

    pub(crate) fn bind_key(&mut self, key: &str, value: &str) {
        if let Some(slot) = alias_slot(key) {
            let (mut command, mut alias) = (String::new(), String::new());
            for (name, text) in crate::config::tuple_fields(value) {
                match name.to_ascii_lowercase().as_str() {
                    "command" => text.clone_into(&mut command),
                    "alias" => text.clone_into(&mut alias),
                    _ => {}
                }
            }
            if !command.is_empty() && !alias.is_empty() && !alias.eq_ignore_ascii_case(crate::config::NONE_TEXT) {
                self.aliases.insert(slot, (alias, Arc::new(BoundCommands::parse(&command))));
            } else {
                self.aliases.remove(&slot);
            }
        } else if value.is_empty() {
            self.keys.remove(&key.to_ascii_lowercase());
        } else {
            self.keys.insert(key.to_ascii_lowercase(), Arc::new(BoundCommands::parse(value)));
        }
    }
}

fn alias_slot(key: &str) -> Option<usize> {
    let (name, rest) = key.split_once('[')?;
    name.eq_ignore_ascii_case(ALIASES).then(|| rest.strip_suffix(']')?.trim().parse().ok()).flatten()
}

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn key_binding(&self, key: &str) -> Option<&str> {
        self.host.input.keys.get(key).map(|commands| &*commands.text)
    }

    pub fn player(&self) -> Option<ObjectId> {
        self.host.input.player
    }

    pub fn player_view(&mut self) -> Result<Option<PlayerView>, Error> {
        let Some(player) = self.host.input.player else { return Ok(None) };
        let Some((actor, location, rotation)) = self.calc_view(player, (None, Vector::ZERO, [0; 3].into()))? else { return Ok(None) };
        let interpolating = [Some(player), self.store.read_or(player, classes::Controller::Pawn, None)].into_iter().flatten().any(|actor| self.store.read_or(actor, classes::Actor::bInterpolating, false));
        let cutscene = self.store.read_or(player, classes::Actor::bInterpolating, false)
            && self.scene_manager(|store, scene| !store.is_deleted(scene) && store.read_or(scene, classes::SceneManager::Viewer, None) == Some(player)).is_some();
        let bob_time = self.store.read_or(player, classes::Controller::Pawn, None).map_or(0.0, |pawn| self.store.read_or(pawn, Prop::BobTime, 0.0));
        Ok(Some(PlayerView { actor, location, rotation, behind: self.store.read_or(player, classes::PlayerController::bBehindView, false), interpolating, cutscene, bob_time }))
    }

    pub(crate) fn calc_view(&mut self, player: ObjectId, start: (Option<ObjectId>, Vector, Rotator)) -> Result<Option<(Option<ObjectId>, Vector, Rotator)>, Error> {
        let Some(function) = self.find_object_function(player, PLAYER_CALC_VIEW)? else { return Ok(None) };
        let Some(class) = self.store.object(player).class else { return Ok(None) };
        let (_, out) = self.run(&function, Some(player), class, vec![Value::Object(start.0), Value::Vector(start.1), Value::Rotator(start.2)])?;
        let actor = match out.first() {
            Some(&Value::Object(actor)) => actor,
            _ => None,
        };
        Ok(Some((actor, crate::natives::vec3(out.get(1)), crate::natives::rot3(out.get(2)))))
    }

    pub fn player_fov(&self) -> Option<f32> {
        let fov = self.store.read_or(self.player()?, classes::Controller::FovAngle, 0.0);
        (fov > 0.0).then_some(fov)
    }

    pub fn filtered_from_view(&self, actor: ObjectId, view: Option<&PlayerView>, scene: ViewScene, hud_drawn: &[ObjectId]) -> bool {
        let mut at = actor;
        for _ in 0..8 {
            if self.filtered_alone(at, view, scene) {
                return true;
            }
            match self.bone_base(at) {
                Some(base) if hud_drawn.contains(&base) => return false,
                Some(base) => at = base,
                None => return false,
            }
        }
        false
    }

    pub fn view_chain(&self, actor: ObjectId) -> impl Iterator<Item = ObjectId> {
        std::iter::successors(Some(actor), |&at| self.bone_attachment(at).map(|(base, _)| base)).take(9).flat_map(|at| self.owner_chain(at)).skip(1)
    }

    fn bone_base(&self, actor: ObjectId) -> Option<ObjectId> {
        self.bone_attachment(actor).map(|(base, _)| base).filter(|&base| self.skeletal_mesh(base).is_some())
    }

    fn filtered_alone(&self, actor: ObjectId, view: Option<&PlayerView>, scene: ViewScene) -> bool {
        if self.store.read_or(actor, classes::Actor::bCorona, false) {
            return false;
        }
        if self.store.read_or(actor, classes::Actor::bHidden, false) {
            return true;
        }
        let viewer = view.and_then(|view| view.actor);
        let owner = match scene {
            ViewScene::Main => viewer,
            ViewScene::Child => None,
        };
        let owner_filtered = if owner.is_some_and(|owner| self.is_owned_by(actor, owner)) {
            self.store.read_or(actor, classes::Actor::bOwnerNoSee, false) && !view.is_some_and(|view| view.behind)
        } else {
            self.store.read_or(actor, classes::Actor::bOnlyOwnerSee, false)
        };
        owner_filtered || matches!(self.store.get(actor, classes::Actor::Tag), Some(Value::Name(tag)) if self.host.input.cull_tags.contains(&tag)) || self.beyond_cull_distance(actor, viewer)
    }

    pub fn drawn_attachments(&mut self, base: ObjectId, view: Option<&PlayerView>) -> Vec<ObjectId> {
        if self.draw_type_of(base) != Some(EDrawType::Mesh) || self.skeletal_mesh(base).is_none() {
            return Vec::new();
        }
        let mut attached = self.store.object_list(base, classes::Actor::Attached);
        attached.retain(|&actor| {
            let bone = self.store.read_or(actor, classes::Actor::AttachmentBone, crate::NameId::NONE);
            bone != crate::NameId::NONE && !self.store.is_deleted(actor) && !self.filtered_alone(actor, view, ViewScene::Main) && self.mesh_has_bone(base, bone)
        });
        attached
    }

    /// A sphere bound from mesh, static mesh, brush or cylinder, whatever the draw type: looser than retail's box.
    pub fn render_box(&mut self, actor: ObjectId) -> [Vector; 2] {
        let Placement { location, rotation, scale, pre_pivot } = self.drawn_placement(actor);
        let actor_frame = mesh_to_world(location, rotation, scale, pre_pivot, [1.0; 3].into(), [0.0; 3].into(), [0; 3].into());
        let primitives = [classes::Actor::Mesh, classes::Actor::StaticMesh, classes::Actor::Brush].map(|property| self.store.read_or(actor, property, None::<ObjectId>));
        let primitive = match primitives {
            [Some(mesh), ..] => match self.skeletal_mesh(actor).and_then(|skeletal| self.posed_mesh(skeletal)) {
                Some(posed) => Some((mesh, SKELETAL_MESH_CLASS, self.mesh_to_world(actor, &posed))),
                None => Some((mesh, VERT_MESH_CLASS, actor_frame)),
            },
            [None, Some(mesh), _] => Some((mesh, STATIC_MESH, actor_frame)),
            [None, None, Some(brush)] => Some((brush, MODEL, actor_frame)),
            [None, None, None] => None,
        };
        let sphere = primitive.and_then(|(object, class, frame)| Some((self.media.bone_data.saved_sphere(&self.store, &self.loader, object, class)?, frame)));
        let Some(([x, y, z, radius], frame)) = sphere else {
            let (radius, height) = self.store.collision_size(actor);
            let reach = Vector::new(radius, radius, height);
            return [location - reach, location + reach];
        };
        let center = Vector::from(frame.transform_point([x, y, z]));
        let reach = frame.axes.iter().map(|axis| axis.iter().map(|v| v * v).sum::<f32>()).fold(0.0, f32::max).sqrt() * radius;
        let reach = Vector::new(reach, reach, reach);
        [center - reach, center + reach]
    }

    pub fn beyond_cull_distance(&self, actor: ObjectId, view_target: Option<ObjectId>) -> bool {
        let limit = self.store.read_or(actor, classes::Actor::CullDistance, 0.0);
        view_target.filter(|_| limit != 0.0).is_some_and(|target| cut_by_distance(limit, (self.store.vector(actor, classes::Actor::Location) - self.store.vector(target, classes::Actor::Location)).size()))
    }

    pub fn set_cull_view(&mut self, view_target: Option<ObjectId>) -> Option<ObjectId> {
        let volume = view_target.and_then(|target| self.store.read_or(target, classes::Actor::PhysicsVolume, None));
        let tags = volume.and_then(|volume| self.store.array_words(volume, classes::PhysicsVolume::CullTag)).unwrap_or_default();
        self.host.input.cull_tags.clear();
        self.host.input.cull_tags.extend(tags.iter().map(|&word| crate::NameId(word)));
        volume.filter(|_| !self.host.input.cull_tags.is_empty())
    }

    pub fn cull_tags_of(&self, volume: ObjectId) -> Vec<Value> {
        match self.store.get(volume, classes::PhysicsVolume::CullTag) {
            Some(Value::Array(tags)) => tags,
            _ => Vec::new(),
        }
    }

    pub(crate) fn set_player(&mut self, controller: ObjectId) -> Result<(), Error> {
        self.host.input.player = Some(controller);
        if let Some(viewport) = self.viewport() {
            self.store.set(controller, classes::PlayerController::Player, Value::Object(Some(viewport)));
            self.store.set(viewport, classes::Player::Actor, Value::Object(Some(controller)));
        }
        self.host.input.held.clear();
        self.host.input.taken.clear();
        self.event(controller, crate::states::Event::InitInputSystem, Vec::new())
    }

    pub(crate) fn key_down(&self, key: &str) -> bool {
        self.host.input.held.iter().any(|held| held.eq_ignore_ascii_case(key))
    }

    pub fn player_input(&mut self, held_keys: &[&str], mouse: [f32; 2]) -> Result<(), Error> {
        let released: Vec<Arc<str>> = self.host.input.held.iter().filter(|k| !held_keys.iter().any(|held| held.eq_ignore_ascii_case(k))).cloned().collect();
        let pressed: Vec<Arc<str>> = held_keys
            .iter()
            .enumerate()
            .filter(|&(i, key)| (i == 0 || !held_keys[i - 1].eq_ignore_ascii_case(key)) && !self.key_down(key))
            .map(|(_, key)| Arc::from(key.to_ascii_lowercase()))
            .collect();
        for key in released {
            self.key_event(&key, KeyChange::Release)?;
        }
        for key in pressed {
            self.key_event(&key, KeyChange::Press)?;
        }
        for (axis, value) in [("mousex", mouse[0]), ("mousey", mouse[1])] {
            if value != 0.0 {
                self.input_event(axis, Action::Axis, value)?;
            }
        }
        Ok(())
    }

    pub fn key_event(&mut self, key: &str, change: KeyChange) -> Result<(), Error> {
        let key: Arc<str> = Arc::from(key.to_ascii_lowercase());
        match (change, self.key_down(&key)) {
            (KeyChange::Press, false) => {
                self.host.input.held.push(Arc::clone(&key));
                if self.input_event(&key, Action::Press, 0.0)? {
                    self.host.input.taken.push(key);
                }
                Ok(())
            }
            (KeyChange::Release, true) => {
                self.host.input.held.retain(|k| *k != key);
                self.host.input.taken.retain(|k| *k != key);
                self.input_event(&key, Action::Release, 0.0).map(drop)
            }
            _ => Ok(()),
        }
    }

    fn input_event(&mut self, key: &str, action: Action, delta: f32) -> Result<bool, Error> {
        let code = match action {
            Action::Press => crate::enums::EInputAction::Press,
            Action::Release => crate::enums::EInputAction::Release,
            _ => crate::enums::EInputAction::Axis,
        };
        if self.interactions_key_event(key, code, delta)? {
            return Ok(true);
        }
        if action == Action::Axis && self.shows_mouse() {
            return Ok(false);
        }
        if let Some(player) = self.host.input.player {
            self.process(player, key, action, delta)?;
        }
        Ok(false)
    }

    pub(crate) fn player_tick(&mut self, controller: ObjectId, delta: f32) -> Result<(), Error> {
        let has_input = |vm: &Self| vm.store.read_or(controller, classes::PlayerController::PlayerInput, None).is_some();
        if !has_input(self) {
            self.event(controller, crate::states::Event::InitInputSystem, Vec::new())?;
            if !has_input(self) {
                return Ok(());
            }
        }
        self.read_input(controller, Some(delta))?;
        let result = self.event(controller, crate::states::Event::PlayerTick, [Value::Float(delta)]);
        self.read_input(controller, None)?;
        result
    }

    /// A paused level skips its player's tick, but retail still reads its input into `PlayerInput` and clears it.
    pub(crate) fn paused_input(&mut self, delta: f32) -> Result<(), Error> {
        let Some(controller) = self.host.input.player else { return Ok(()) };
        self.read_input(controller, Some(delta))?;
        let result = match self.store.read_or(controller, classes::PlayerController::PlayerInput, None) {
            Some(input) => self.event(input, crate::states::Event::PlayerInput, [Value::Float(delta)]),
            None => Ok(()),
        };
        self.read_input(controller, None)?;
        result
    }

    fn read_input(&mut self, controller: ObjectId, delta: Option<f32>) -> Result<(), Error> {
        if let Some(delta) = delta {
            let mut next = 0;
            while let Some(key) = self.host.input.held.get(next).map(Arc::clone) {
                next += 1;
                if !self.host.input.taken.contains(&key) {
                    self.process(controller, &key, Action::Hold, delta)?;
                }
            }
        }
        let scale = match delta {
            Some(delta) if delta > 0.0 => AXIS_RATE / delta,
            _ => 0.0,
        };
        let Some(class) = self.store.object(controller).class else { return Ok(()) };
        let (layout, mem_layout) = (Arc::clone(&self.store.class(class).layout), self.store.class(class).mem);
        let Some((memory, mem)) = self.store.mem_mut(controller, Stamp::Drawn) else { return Ok(()) };
        let (fields, words) = (&memory.get(mem_layout).fields, &mut mem.words);
        for (property, field) in layout.properties.iter().zip(fields) {
            if property.flags & CPF_INPUT != 0
                && field.shape == crate::memory::Shape::Float
                && let Some(word) = words.get_mut(field.word as usize)
            {
                *word = (f32::from_bits(*word) * scale).to_bits();
            }
        }
        Ok(())
    }

    fn process(&mut self, controller: ObjectId, key: &str, action: Action, delta: f32) -> Result<(), Error> {
        let Some(commands) = self.host.input.keys.get(key).cloned() else { return Ok(()) };
        self.exec_input_commands(controller, &commands, action, delta)
    }

    fn exec_input_commands(&mut self, controller: ObjectId, commands: &BoundCommands, action: Action, delta: f32) -> Result<(), Error> {
        if self.host.client.menu_exclusive != 0
            && matches!(action, Action::Press)
            && let Some(button) = exclusive_menu_button(&commands.text)
        {
            self.viewport_exec(controller, button, action, delta)?;
            return Ok(());
        }
        for command in &commands.commands {
            match (action, &command.on_release) {
                (Action::Press, _) => {
                    self.viewport_exec(controller, &command.text, action, delta)?;
                }
                (Action::Release, Some(rest)) => {
                    self.viewport_exec(controller, rest, action, delta)?;
                }
                _ => {
                    self.run_input_command(controller, &command.text, &command.input, action, delta)?;
                }
            }
        }
        Ok(())
    }

    fn viewport_exec(&mut self, controller: ObjectId, command: &str, action: Action, delta: f32) -> Result<bool, Error> {
        if self.run_input_command(controller, command, &InputCommand::parse(command), action, delta)? {
            return Ok(true);
        }
        let object = |vm: &Self, of: Option<ObjectId>, name: crate::native::Field<Option<ObjectId>>| of.and_then(|o| vm.store.read_or(o, name, None));
        let pawn = object(self, Some(controller), classes::Controller::Pawn);
        let targets = [
            object(self, self.level, classes::LevelInfo::Game),
            object(self, Some(controller), classes::PlayerController::myHUD),
            object(self, Some(controller), classes::PlayerController::CheatManager),
            object(self, Some(controller), classes::PlayerController::AdminManager),
            Some(controller),
            object(self, Some(controller), classes::PlayerController::PlayerInput),
            pawn,
            object(self, pawn, classes::Pawn::Weapon),
            object(self, pawn, classes::Pawn::SelectedItem),
        ];
        for target in targets.into_iter().flatten() {
            if self.script_console_exec(target, command)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn player_console_exec(&mut self, command: &str) -> Result<bool, Error> {
        let Some(player) = self.host.input.player else { return Ok(false) };
        self.viewport_exec(player, command, Action::Press, 0.0)
    }

    fn run_input_command(&mut self, controller: ObjectId, command: &str, input: &InputCommand, action: Action, delta: f32) -> Result<bool, Error> {
        match *input {
            InputCommand::Byte { kind, ref name } => {
                let pawn = self.store.read_or(controller, classes::Controller::Pawn, None).filter(|_| matches!(kind, ByteKind::Button | ByteKind::Pulse));
                let found = [Some(controller), pawn].into_iter().flatten().find_map(|o| self.input_slot(o, name, &Type::Byte).map(|i| (o, i)));
                let Some((object, index)) = found else {
                    self.diagnostics.log.push(format!("{command} Bad {} command", kind.label()));
                    return Ok(true);
                };
                let Some(Value::Byte(value)) = self.store.property_at(object, index) else { return Ok(true) };
                let new = match (kind, action) {
                    (ByteKind::Button | ByteKind::Pulse, Action::Press) => Some(1),
                    (ByteKind::Button, Action::Release) if value != 0 => Some(0),
                    (ByteKind::Toggle, Action::Press) => Some(value ^ 0x80),
                    (ByteKind::Count, _) => Some(value.wrapping_add(1)),
                    _ => None,
                };
                if let Some(new) = new {
                    self.store.set_property_at(object, index, Value::Byte(new));
                }
                Ok(true)
            }
            InputCommand::Axis { ref name, speed, invert, joystick } => {
                let Some(index) = self.input_slot(controller, name, &Type::Float) else {
                    self.diagnostics.log.push(format!("{command} Bad Axis command"));
                    return Ok(true);
                };
                let added = match action {
                    _ if joystick => 0.0,
                    Action::Axis => delta * ANALOG_SCALE * speed * invert,
                    Action::Hold => delta * speed * invert,
                    Action::Press | Action::Release => 0.0,
                };
                if let Some(Value::Float(value)) = self.store.property_at(controller, index) {
                    self.store.set_property_at(controller, index, Value::Float(value + added));
                }
                Ok(true)
            }
            InputCommand::Word(ref word) if !self.host.input.in_alias => {
                let Some((_, commands)) = self.host.input.aliases.values().find(|(alias, _)| alias.eq_ignore_ascii_case(word)) else {
                    return Ok(false);
                };
                let commands = Arc::clone(commands);
                self.host.input.in_alias = true;
                let result = self.exec_input_commands(controller, &commands, action, delta);
                self.host.input.in_alias = false;
                result.map(|()| true)
            }
            InputCommand::Word(_) => Ok(false),
        }
    }

    fn input_slot(&self, object: ObjectId, name: &str, ty: &Type) -> Option<usize> {
        let class = self.store.class(self.store.object(object).class?);
        let properties = &class.layout.properties;
        let inputs = class.input_slots.get_or_init(|| (0..properties.len() as u32).filter(|&i| properties[i as usize].flags & CPF_INPUT != 0).collect());
        inputs.iter().map(|&i| i as usize).find(|&i| properties[i].name.eq_ignore_ascii_case(name) && std::mem::discriminant(&properties[i].ty) == std::mem::discriminant(ty))
    }

    fn script_console_exec(&mut self, object: ObjectId, command: &str) -> Result<bool, Error> {
        let Some(class) = self.store.object(object).class else { return Ok(false) };
        let (name, mut rest) = split_word(command);
        let Some(function) = self.find_object_function(object, name)? else { return Ok(false) };
        if function.flags & FUNC_EXEC == 0 {
            return Ok(false);
        }
        let mut args = Vec::with_capacity(function.params.len());
        for (position, &param) in function.params.iter().enumerate() {
            let field = &function.layout.properties[param];
            let text = if position + 1 == function.params.len() && matches!(field.ty, Type::Str | Type::String) {
                std::mem::take(&mut rest).trim()
            } else {
                let (word, after) = split_word(rest.trim_start_matches([' ', ',']));
                rest = after;
                word
            };
            let value = if text.is_empty() { None } else { self.import(&field.ty, text) };
            // Retail int and float import never fails (unverified): empty is 0, so the bare `Fire` binding runs.
            let numeric = text.is_empty() && matches!(field.ty, Type::Int | Type::Float);
            match value {
                Some(value) => args.push(value),
                None if numeric || field.flags & CPF_OPTIONAL_PARM != 0 => args.push(zero_slot(&field.ty, field.array_dim)),
                None => {
                    self.diagnostics.log.push(format!("{command}: bad or missing parameter {}", field.name));
                    return Ok(true);
                }
            }
        }
        self.call(&function, Some(object), class, args)?;
        Ok(true)
    }
}

fn cut_by_distance(limit: f32, distance: f32) -> bool {
    if limit > 0.0 { distance > limit } else { limit < 0.0 && distance < -limit }
}

fn parse_command<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let text = text.trim_start();
    let head = text.get(..word.len())?;
    let rest = &text[word.len()..];
    (head.eq_ignore_ascii_case(word) && !rest.starts_with(|c: char| c.is_ascii_alphanumeric())).then(|| rest.trim_start())
}

fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    (&text[..end], &text[end..])
}

fn parse_option(text: &str, key: &str) -> Option<f32> {
    let at = text.as_bytes().windows(key.len()).position(|window| window.eq_ignore_ascii_case(key.as_bytes()))? + key.len();
    let value = &text[at..];
    let end = value.find(|c: char| !(c.is_ascii_digit() || matches!(c, '+' | '-' | '.'))).unwrap_or(value.len());
    value[..end].parse().ok()
}

fn exclusive_menu_button(commands: &str) -> Option<&'static str> {
    ["MenuRightButton", "MenuLeftButton", "MenuDownButton", "MenuUpButton"].into_iter().find(|button| commands.contains(*button))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_chain_is_the_owners_and_the_bone_bases_with_theirs() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Actor", None);
        for name in ["Owner", "Base"] {
            package.property(class, name, PropertyType::Object, 0);
        }
        package.property(class, "AttachmentBone", PropertyType::Name, 0);
        let dir = package.write_to_temp("view-chain").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let [hat, wearer, head, body, player] = [(); 5].map(|()| vm.new_object(class, None));
        let bone = vm.intern("Bip01 Head");
        for (actor, name, other) in [(hat, classes::Actor::Owner, wearer), (hat, classes::Actor::Base, head), (head, classes::Actor::Base, body), (body, classes::Actor::Owner, player)] {
            vm.store.set(actor, name, Value::Object(Some(other)));
        }
        vm.store.set(hat, classes::Actor::AttachmentBone, Value::Name(bone));
        assert_eq!(vm.view_chain(hat).collect::<Vec<_>>(), [wearer, head]);
        vm.store.set(head, classes::Actor::AttachmentBone, Value::Name(bone));
        assert_eq!(vm.view_chain(hat).collect::<Vec<_>>(), [wearer, head, body, player]);
        assert_eq!(vm.view_chain(player).count(), 0);
    }

    #[test]
    fn a_child_scene_has_no_viewer_so_it_draws_the_players_pawn_and_not_its_owner_only_things() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Actor", None);
        package.property(class, "Owner", PropertyType::Object, 0);
        for name in ["bHidden", "bOwnerNoSee", "bOnlyOwnerSee"] {
            package.property(class, name, PropertyType::Bool, 0);
        }
        let dir = package.write_to_temp("child-scene-owner").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let [controller, pawn, weapon, hidden] = [(); 4].map(|()| vm.new_object(class, None));
        for (actor, owner) in [(pawn, controller), (weapon, pawn)] {
            vm.store.set(actor, classes::Actor::Owner, Value::Object(Some(owner)));
        }
        vm.store.set(pawn, classes::Actor::bOwnerNoSee, Value::Bool(true));
        vm.store.set(weapon, classes::Actor::bOnlyOwnerSee, Value::Bool(true));
        vm.store.set(hidden, classes::Actor::bHidden, Value::Bool(true));
        let view = PlayerView { actor: Some(controller), location: Vector::default(), rotation: Rotator::default(), behind: false, interpolating: false, cutscene: false, bob_time: 0.0 };
        let filtered = |scene| [pawn, weapon, hidden].map(|actor| vm.filtered_from_view(actor, Some(&view), scene, &[]));
        assert_eq!(filtered(ViewScene::Main), [true, false, true]);
        assert_eq!(filtered(ViewScene::Child), [false, true, true]);
    }

    #[test]
    fn a_corona_actor_passes_the_filter_before_its_hidden_and_owner_flags_are_read() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let class = package.class("Actor", None);
        for name in ["bCorona", "bHidden", "bOnlyOwnerSee"] {
            package.property(class, name, PropertyType::Bool, 0);
        }
        let dir = package.write_to_temp("corona-filter").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let [lamp, sign] = [(); 2].map(|()| vm.new_object(class, None));
        for actor in [lamp, sign] {
            vm.store.set(actor, classes::Actor::bHidden, Value::Bool(true));
            vm.store.set(actor, classes::Actor::bOnlyOwnerSee, Value::Bool(true));
        }
        vm.store.set(lamp, classes::Actor::bCorona, Value::Bool(true));
        for scene in [ViewScene::Main, ViewScene::Child] {
            assert_eq!([lamp, sign].map(|actor| vm.filtered_from_view(actor, None, scene, &[])), [false, true]);
        }
    }

    #[test]
    fn without_a_primitive_the_render_box_is_the_collision_cylinders() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let class = package.class("Actor", None);
        package.property(class, "Location", PropertyType::Struct(vector), 0);
        for name in ["CollisionRadius", "CollisionHeight"] {
            package.property(class, name, PropertyType::Float, 0);
        }
        let dir = package.write_to_temp("render-box-cylinder").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let spawner = vm.new_object(class, None);
        vm.store.set(spawner, classes::Actor::Location, Value::Vector([10.0, 20.0, 30.0].into()));
        vm.store.set(spawner, classes::Actor::CollisionRadius, Value::Float(150.0));
        vm.store.set(spawner, classes::Actor::CollisionHeight, Value::Float(22.0));
        assert_eq!(vm.render_box(spawner), [Vector::new(-140.0, -130.0, 8.0), Vector::new(160.0, 170.0, 52.0)]);
    }

    #[test]
    fn the_cull_distance_cuts_farther_things_and_a_negative_one_nearer_things() {
        assert!(!cut_by_distance(0.0, 1.0e9));
        assert!(cut_by_distance(4000.0, 4000.5) && !cut_by_distance(4000.0, 4000.0));
        assert!(cut_by_distance(-500.0, 499.0) && !cut_by_distance(-500.0, 500.0));
    }

    #[test]
    fn parses_commands_and_options() {
        assert_eq!(parse_command("OnRelease HideScoreboard", "onrelease"), Some("HideScoreboard"));
        assert_eq!(parse_command("OnReleased X", "OnRelease"), None);
        assert_eq!(split_word("  Axis aBaseY  Speed=+1200.0"), ("Axis", " aBaseY  Speed=+1200.0"));
        assert_eq!(parse_option(" aBaseY  Speed=+1200.0", "SPEED="), Some(1200.0));
        assert_eq!(parse_option(" aStrafe SPEEDBASE=4.00 DEADZONE=0.10", "SPEED="), None);
        assert_eq!(parse_option(" aStrafe SPEEDBASE=4.00 DEADZONE=0.10", "SPEEDBASE="), Some(4.0));
        assert_eq!(parse_option(" aBaseY  speed=+1200.0", "SPEED="), Some(1200.0));
        assert_eq!(InputCommand::parse("Axis aBaseY  Speed=+1200.0 Invert=-1"), InputCommand::Axis { name: "aBaseY".into(), speed: 1200.0, invert: -1.0, joystick: false });
        assert_eq!(InputCommand::parse("button bFire"), InputCommand::Byte { kind: ByteKind::Button, name: "bFire".into() });
        assert_eq!(InputCommand::parse("MoveForward"), InputCommand::Word("MoveForward".into()));
    }

    #[test]
    fn binds_keys_and_aliases() {
        let ini = Ini::parse(
            "[Engine.Input]\nAliases[2]=(Command=\"Axis aBaseY  Speed=+1200.0\",alias=\"MoveForward\")\n\
             Aliases[32]=(Command=\"\",Alias=\"None\")\nW=MoveForward\nX=\n",
        );
        let mut input = Input::default();
        let native = [INPUT_SECTION.to_owned()];
        input.bind(&[&ini], &native);
        assert_eq!(input.keys.get("w").map(|commands| &*commands.text), Some("MoveForward"));
        assert!(!input.keys.contains_key("x"));
        let rebound = Ini::parse("[Engine.Input]
W=
X=Jump
");
        input.bind(&[&ini, &rebound], &native);
        assert!(!input.keys.contains_key("w"));
        assert_eq!(input.keys.get("x").map(|commands| &*commands.text), Some("Jump"));
        assert_eq!(input.aliases, [(2, ("MoveForward".to_owned(), Arc::new(BoundCommands::parse("Axis aBaseY  Speed=+1200.0"))))].into());
        let sub = Ini::parse("[Engine.Input]\nAliases[1]=(Command=\"Fire\",Alias=\"Shoot\")\nAliases[2]=(Command=\"Jump\",Alias=\"Hop\")\nW=Fire\n\
                              [Mine.MyInput]\nAliases[2]=(Command=\"Duck\",Alias=\"Hop\")\nAliases[1]=(Command=\"\",Alias=\"None\")\nX=Duck\n");
        input.bind(&[&sub], &[INPUT_SECTION.to_owned(), "Mine.MyInput".to_owned()]);
        assert_eq!(["w", "x"].map(|key| input.keys.get(key).map(|commands| commands.text.to_string())), [Some("Fire".to_owned()), Some("Duck".to_owned())]);
        assert_eq!(input.aliases, [(2, ("Hop".to_owned(), Arc::new(BoundCommands::parse("Duck"))))].into());
        input.bind_key("Aliases[2]", "(Command=\"\",Alias=\"None\")");
        input.bind_key("W", "");
        assert!(input.aliases.is_empty() && !input.keys.contains_key("w"));
    }

    #[test]
    fn a_paused_level_still_hands_the_players_input_to_its_input_object_and_clears_it() {
        use p2_test_package::token::Token;
        use p2_test_package::{PackageBuilder, PropertyType, Script};
        let mut package = PackageBuilder::new("Fixture");
        let controller = package.class("PlayerController", None);
        package.property(controller, "PlayerInput", PropertyType::Object, 0);
        package.property(controller, "aForward", PropertyType::Float, CPF_INPUT);
        let input = package.class("PlayerInput", None);
        let seen = package.property(input, "Seen", PropertyType::Float, 0);
        let event = package.function(input, "PlayerInput", 0);
        let delta = package.property(event, "DeltaTime", PropertyType::Float, p2_script::flags::CPF_PARM);
        package.script(event, Script::new().token(Token::Let).token(Token::InstanceVariable).object(seen).token(Token::LocalVariable).object(delta).token(Token::Return).token(Token::Nothing));
        let dir = package.write_to_temp("paused-input").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let (controller, input) = (vm.find_class("Fixture", "PlayerController").unwrap(), vm.find_class("Fixture", "PlayerInput").unwrap());
        let (player, input) = (vm.new_object(controller, None), vm.new_object(input, None));
        vm.store.set(player, classes::PlayerController::PlayerInput, Value::Object(Some(input)));
        vm.store.set(player, classes::PlayerController::aForward, Value::Float(3.0));
        vm.set_player(player).unwrap();
        vm.paused_input(0.25).unwrap();
        assert_eq!(vm.store.get(input, "Seen"), Some(Value::Float(0.25)));
        assert_eq!(vm.store.read_or(player, classes::PlayerController::aForward, -1.0_f32), 0.0);
    }

    #[test]
    fn an_input_slot_is_the_first_input_property_of_that_name_and_type_in_layout_order() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let controller = package.class("PlayerController", None);
        package.property(controller, "aTurn", PropertyType::Float, 0);
        package.property(controller, "bFire", PropertyType::Float, CPF_INPUT);
        package.property(controller, "bfire", PropertyType::Byte, CPF_INPUT);
        package.property(controller, "ATURN", PropertyType::Float, CPF_INPUT);
        package.property(controller, "aturn", PropertyType::Float, CPF_INPUT);
        let dir = package.write_to_temp("input-slots").unwrap();
        let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "PlayerController").unwrap();
        let player = vm.new_object(class, None);
        let properties = &vm.store.class(class).layout.properties;
        let scan = |name: &str, ty: &Type| properties.iter().position(|f| f.flags & CPF_INPUT != 0 && f.name.eq_ignore_ascii_case(name) && std::mem::discriminant(&f.ty) == std::mem::discriminant(ty));
        assert!(scan("aturn", &Type::Float).is_some() && scan("BFIRE", &Type::Byte).is_some());
        for (name, ty) in [("aturn", Type::Float), ("BFIRE", Type::Byte), ("bFire", Type::Float), ("aTurn", Type::Byte), ("aLookUp", Type::Float)] {
            assert_eq!(vm.input_slot(player, name, &ty), scan(name, &ty));
        }
    }

    #[test]
    fn exclusive_menu_button_takes_the_table_order() {
        assert_eq!(exclusive_menu_button("InventoryNext | MenuRightButton"), Some("MenuRightButton"));
        assert_eq!(exclusive_menu_button("MenuUpButton | MenuLeftButton"), Some("MenuLeftButton"));
        assert_eq!(exclusive_menu_button("Fire"), None);
    }
}
