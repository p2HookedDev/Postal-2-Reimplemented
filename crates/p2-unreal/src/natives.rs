pub use p2_handoff::orthogonal_rotation;
use p2_math::{Rotator, Vector};
use crate::interp::{float, int, truthy};
use crate::native_id::{Native, NativeGroup, group};
use crate::{ClassId, Error, LoaderRef, NameId, ObjectId, ObjectStore, Value, Vm};
use crate::natives::actor::mesh_native;
use crate::natives::actor::placement_native;
use crate::natives::actor::sense_native;
use crate::natives::media::presentation_native;
use crate::natives::media::sound_native;
use crate::natives::platform::platform_native;
use crate::natives::script::lifetime_native;
use crate::natives::script::random_native;
use crate::natives::script::reflect_native;
use crate::natives::script::state_native;
use crate::natives::script::text_native;
use crate::classes;
pub(crate) use crate::natives::script::pure_text;
pub(crate) use crate::natives::script::{before_nul, built_text};

mod actor;
mod media;
mod platform;
mod script;

pub(crate) const AUDIO_DEFAULT_RADIUS: f32 = 80.0;

pub fn sound_radius(radius: f32) -> f32 {
    if radius == 0.0 { AUDIO_DEFAULT_RADIUS } else { radius }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutputPair {
    Distinct,
    Shared,
}

impl OutputPair {
    pub(crate) fn set_distance(self, args: &mut [Value], distance: f32) {
        set_out(args, 1, Value::Float(distance));
        if self == Self::Shared {
            set_out(args, 0, Value::Float(distance));
        }
    }
}

pub(crate) enum Source<'a> {
    Declared(&'a crate::interp::Function, crate::interp::NativeOutputs<'a>),
    Named(&'a str),
    Known(Native),
}

impl<'a> Source<'a> {
    fn outputs(self) -> crate::interp::NativeOutputs<'a> {
        match self {
            Self::Declared(_, outputs) => outputs,
            _ => crate::interp::NativeOutputs::default(),
        }
    }
}

pub(crate) fn call<L: LoaderRef>(vm: &mut Vm<L>, source: Source<'_>, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
    let unknown = || Error::UnknownNative(match &source {
        Source::Declared(f, _) => f.object_name.clone(),
        Source::Named(name) => (*name).to_owned(),
        Source::Known(id) => format!("{id:?}"),
    });
    let native = match &source {
        Source::Declared(f, _) => f.native_id.ok_or_else(unknown)?,
        Source::Named(name) => Native::from_name(name).ok_or_else(unknown)?,
        Source::Known(id) => *id,
    };
    match native.group() {
        NativeGroup::Scalar(_) | NativeGroup::Spatial(_) | NativeGroup::Assignment(_) | NativeGroup::Increment(_) | NativeGroup::VectorOut(_) | NativeGroup::PureText(_) => {
            vm.operate(native, args).map(Some).ok_or_else(unknown)
        }
        NativeGroup::Iterator(_) => Err(unknown()),
        NativeGroup::Text(native) => Ok(Some(text_native(native, args))),
        NativeGroup::Random(native) => Ok(Some(random_native(vm, native, args))),
        NativeGroup::Reflect(native) => reflect_native(vm, native, this, args),
        NativeGroup::State(native) => state_native(vm, native, this, args, source.outputs().initial_state),
        NativeGroup::Lifetime(native) => lifetime_native(vm, native, this, args),
        NativeGroup::Placement(native) => placement_native(vm, native, this, args, source.outputs().pair()),
        NativeGroup::Sound(native) => sound_native(vm, native, this, args),
        NativeGroup::Platform(native) => platform_native(vm, native, source, this, args),
        NativeGroup::Sense(native) => sense_native(vm, native, this, args, source.outputs()),
        NativeGroup::Mesh(native) => Ok(mesh_native(vm, native, this, args)),
        NativeGroup::Presentation(native) => presentation_native(vm, native, this, args),
        NativeGroup::Canvas(native) => vm.canvas_native(native, this, args, source.outputs().projection_player),
        NativeGroup::Trace(native) => vm.trace_native(native, this, args),
        NativeGroup::Game(native) => vm.game_native(native, this, args),
        NativeGroup::Util(native) => vm.util_native(native, this, args),
        NativeGroup::Ai(native) => this.map_or(Ok(Some(Value::Bool(false))), |this| vm.ai_native(native, this, args, source.outputs())),
        NativeGroup::Move(native) => this.map_or(Ok(None), |this| vm.move_native(native, this, args)),
        NativeGroup::Nav(native) => this.map_or(Ok(None), |this| vm.nav_native(native, this, args, source.outputs())),
        NativeGroup::Karma(native) => this.map_or(Ok(None), |this| vm.karma_native(native, this, args, source.outputs())),
        NativeGroup::HurtRadius(native) => this.map_or(Ok(None), |this| vm.hurt_radius_native(native, this, args, source.outputs())),
        NativeGroup::Anim(native) => this.map_or(Ok(None), |this| vm.anim_native(native, this, args)),
        NativeGroup::Actor(native) => this.map_or(Ok(None), |this| vm.actor_native(native, this, args, source.outputs())),
        NativeGroup::Bone(native) => Ok(this.and_then(|this| vm.bone_native(native, this, args))),
        NativeGroup::Lod(native) => Ok(this.and_then(|this| vm.lod_native(native, this, args))),
        NativeGroup::KarmaState(native) => Ok(this.and_then(|this| vm.karma_state_native(native, this, args))),
        NativeGroup::Movie(native) => this.map_or(Ok(None), |this| vm.movie_native(native, this, args)),
        NativeGroup::Internet(native) => this.map_or(Ok(None), |this| vm.internet_native(native, this, args)),
        NativeGroup::Link(native) => Ok(this.map(|this| vm.link_native(native, this, args))),
        NativeGroup::Web(native) => this.map_or(Ok(None), |this| vm.web_native(native, this, args)),
    }
}

pub(crate) fn iterator_outs(native: Option<Native>) -> &'static [usize] {
    match native {
        Some(Native::TraceActors) => &[1, 2, 3],
        _ => &[1],
    }
}

pub(crate) fn walks_actor_list(native: group::Iterator) -> bool {
    use group::Iterator::{AllActors, BasedActors, ChildActors, DynamicActors, RadiusActors, VisibleActors, ZoneActors};
    matches!(native, AllActors | DynamicActors | ChildActors | BasedActors | RadiusActors | VisibleActors | ZoneActors)
}

struct ClassFilter {
    class: Option<ClassId>,
    tested: Vec<u8>,
}

impl ClassFilter {
    fn admits(&mut self, store: &ObjectStore, object: ObjectId) -> bool {
        let Some(class) = self.class else { return true };
        let Some(of) = store.object(object).class else { return false };
        let at = of.0 as usize;
        if self.tested.len() <= at {
            self.tested.resize(at + 1, 0);
        }
        if self.tested[at] == 0 {
            self.tested[at] = 1 + u8::from(store.ancestors(of).any(|c| c == class));
        }
        self.tested[at] == 2
    }

    fn live(&mut self, store: &ObjectStore, candidates: impl Iterator<Item = ObjectId>) -> Vec<Value> {
        candidates.filter(|&object| self.admits(store, object) && !store.is_deleted(object)).map(|object| Value::Object(Some(object))).collect()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ItemSight {
    source: Option<ObjectId>,
    centre: Vector,
    ignore_hidden: bool,
}

impl ItemSight {
    pub(crate) fn of<L: LoaderRef>(vm: &Vm<L>, native: Option<Native>, this: Option<ObjectId>, args: &[Value]) -> Option<Self> {
        matches!(native, Some(Native::VisibleCollidingActors)).then(|| Self {
            source: this,
            centre: vector_arg(args, 2).unwrap_or_else(|| this.map_or(Vector::ZERO, |this| vm.store.vector(this, classes::Actor::Location))),
            ignore_hidden: bool_arg(args, 3),
        })
    }

    pub(crate) fn sees<L: LoaderRef>(self, vm: &mut Vm<L>, item: ObjectId) -> bool {
        if self.ignore_hidden && vm.store.read_or(item, classes::Actor::bHidden, false) {
            return false;
        }
        let to = vm.store.vector(item, classes::Actor::Location);
        vm.first_hit(self.centre, to, Vector::ZERO, self.source, crate::world::trace::WORLD).is_none_or(|(actor, _)| actor == Some(item))
    }
}

pub(crate) struct TouchingWalk {
    source: ObjectId,
    filter: ClassFilter,
}

impl TouchingWalk {
    pub(crate) fn of<L: LoaderRef>(vm: &mut Vm<L>, native: Option<Native>, this: Option<ObjectId>, args: &[Value]) -> Option<Self> {
        let (Some(Native::TouchingActors), Some(source)) = (native, this) else { return None };
        let class = filter_class(vm, args)?;
        Some(Self { source, filter: ClassFilter { class, tested: Vec::new() } })
    }

    pub(crate) fn next(&mut self, store: &ObjectStore, index: &mut usize) -> Option<ObjectId> {
        let words = store.array_words(self.source, classes::Actor::Touching).unwrap_or_default();
        while let Some(&word) = words.get(*index) {
            *index += 1;
            if let Some(object) = crate::memory::object(word)
                && !store.is_deleted(object)
                && self.filter.admits(store, object)
            {
                return Some(object);
            }
        }
        None
    }
}

fn filter_class<L: LoaderRef>(vm: &mut Vm<L>, args: &[Value]) -> Option<Option<ClassId>> {
    match object_arg(args, 0).map(|class| vm.class_of_object(class)) {
        None => Some(None),
        Some(Ok(Some(class))) => Some(Some(class)),
        Some(_) => None,
    }
}

fn centre_arg<L: LoaderRef>(vm: &Vm<L>, this: Option<ObjectId>, args: &[Value]) -> Vector {
    vector_arg(args, 2).unwrap_or_else(|| this.map_or(Vector::ZERO, |this| vm.store.vector(this, classes::Actor::Location)))
}

fn within(store: &ObjectStore, centre: Vector, object: ObjectId, radius: f32) -> bool {
    (store.vector(object, classes::Actor::Location) - centre).size_squared() < radius * radius
}

pub(crate) fn iterate<L: LoaderRef>(vm: &mut Vm<L>, native: group::Iterator, this: Option<ObjectId>, args: &[Value], from: ObjectId) -> Vec<Value> {
    let Some(class) = filter_class(vm, args) else { return Vec::new() };
    let tested = class.and_then(|class| vm.script.lookups.class_tests.remove(&class)).unwrap_or_default();
    let mut filter = ClassFilter { class, tested };
    let items = match native {
        group::Iterator::DynamicActors => {
            let dynamic = vm.dynamic_actors();
            let start = dynamic.partition_point(|&actor| actor < from);
            filter.live(&vm.store, dynamic[start..].iter().copied())
        }
        group::Iterator::AllActors | group::Iterator::ChildActors | group::Iterator::BasedActors | group::Iterator::RadiusActors | group::Iterator::VisibleActors | group::Iterator::ZoneActors => {
            filter.live(&vm.store, vm.store.actor_ids.range(from..).copied())
        }
        group::Iterator::TouchingActors => Vec::new(),
        group::Iterator::CollidingActors | group::Iterator::VisibleCollidingActors => {
            let (at, radius) = (centre_arg(vm, this, args), float_arg(args, 1));
            vm.radius_actors(at, radius, |store, actor| filter.admits(store, actor).then_some(Value::Object(Some(actor))))
        }
        group::Iterator::TraceActors => vm.trace_actors_items(this, args),
    };
    if let Some(class) = class {
        vm.script.lookups.class_tests.insert(class, filter.tested);
    }
    items
}

pub(crate) fn walk_admits<L: LoaderRef>(vm: &mut Vm<L>, native: group::Iterator, this: Option<ObjectId>, args: &[Value], object: ObjectId) -> bool {
    let radius = float_arg(args, 1);
    match native {
        group::Iterator::AllActors | group::Iterator::DynamicActors => {
            let tag = name_arg(args, 1);
            tag == NameId::NONE || vm.store.read_or(object, classes::Actor::Tag, NameId::NONE) == tag
        }
        group::Iterator::ChildActors => this.is_some_and(|this| vm.is_owned_by(object, this)),
        group::Iterator::BasedActors => this.is_some() && vm.store.read_or(object, classes::Actor::Base, None) == this,
        group::Iterator::RadiusActors => within(&vm.store, centre_arg(vm, this, args), object, radius + vm.store.read_or(object, classes::Actor::CollisionRadius, 0.0)),
        group::Iterator::VisibleActors => {
            let at = centre_arg(vm, this, args);
            !vm.store.read_or(object, classes::Actor::bHidden, false) && (radius == 0.0 || within(&vm.store, at, object, radius)) && vm.first_found_is(this, at, object)
        }
        group::Iterator::ZoneActors => {
            let zone = match vm.store.members::<3>(object, classes::Actor::Region) {
                Some([Value::Object(zone), ..]) => zone,
                _ => None,
            };
            zone == vm.store.read_or(object, classes::Actor::Level, None) || zone == this
        }
        group::Iterator::TouchingActors | group::Iterator::CollidingActors | group::Iterator::VisibleCollidingActors | group::Iterator::TraceActors => true,
    }
}

pub(crate) fn is_struct_value(value: &Value) -> bool {
    matches!(value, Value::Struct(_) | Value::Vector(_) | Value::Rotator(_))
}

pub(crate) fn vec3(value: Option<impl std::borrow::Borrow<Value>>) -> Vector {
    match value.as_ref().map(std::borrow::Borrow::borrow) {
        Some(&Value::Vector(v)) => v,
        Some(&Value::Rotator(r)) => Vector::new(r.pitch as f32, r.yaw as f32, r.roll as f32),
        Some(Value::Struct(members)) => [0, 1, 2].map(|i| members.get(i).map_or(0.0, float)).into(),
        _ => Vector::ZERO,
    }
}

pub(crate) fn object_arg(args: &[Value], n: usize) -> Option<ObjectId> {
    match args.get(n) {
        Some(&Value::Object(object)) => object,
        _ => None,
    }
}

pub(crate) fn set_out(args: &mut [Value], n: usize, value: Value) {
    if let Some(out) = args.get_mut(n) {
        *out = value;
    }
}

pub(crate) fn given(args: &[Value], n: usize) -> bool {
    !matches!(args.get(n), None | Some(Value::Map))
}

pub(crate) fn optional_float(args: &[Value], n: usize, default: f32) -> f32 {
    if given(args, n) { float_arg(args, n) } else { default }
}

pub(crate) fn optional_bool(args: &[Value], n: usize) -> Option<bool> {
    given(args, n).then(|| bool_arg(args, n))
}

pub(crate) fn bool_arg(args: &[Value], n: usize) -> bool {
    args.get(n).is_some_and(truthy)
}

pub(crate) fn int_arg(args: &[Value], n: usize) -> i32 {
    args.get(n).map_or(0, int)
}

pub(crate) fn float_arg(args: &[Value], n: usize) -> f32 {
    args.get(n).map_or(0.0, float)
}

pub(crate) fn str_arg(args: &[Value], n: usize) -> &str {
    match args.get(n) {
        Some(Value::Str(text)) => text,
        _ => "",
    }
}

pub(crate) fn name_arg(args: &[Value], n: usize) -> NameId {
    match args.get(n) {
        Some(&Value::Name(name)) => name,
        _ => NameId::NONE,
    }
}

pub(crate) fn text_arg(args: &[Value], n: usize) -> String {
    match args.get(n) {
        Some(Value::Str(text)) => text.to_string(),
        _ => String::new(),
    }
}

pub(crate) fn vector_arg(args: &[Value], n: usize) -> Option<Vector> {
    match args.get(n) {
        Some(value @ (Value::Struct(_) | Value::Vector(_) | Value::Rotator(_))) => Some(vec3(Some(value))),
        _ => None,
    }
}

pub(crate) fn rot3(value: Option<impl std::borrow::Borrow<Value>>) -> Rotator {
    match value.as_ref().map(std::borrow::Borrow::borrow) {
        Some(&Value::Rotator(r)) => r,
        other => {
            let v = vec3(other);
            Rotator::new(v.x as i32, v.y as i32, v.z as i32)
        }
    }
}

pub(crate) fn system_time() -> [i32; 8] {
    use chrono::{Datelike, Timelike};
    let now = chrono::Local::now();
    let small = |value: u32| value as i32;
    [
        now.year(),
        small(now.month()),
        small(now.weekday().num_days_from_sunday()),
        small(now.day()),
        small(now.hour()),
        small(now.minute()),
        small(now.second()),
        small((now.nanosecond() / 1_000_000).min(999)),
    ]
}

pub(crate) fn update_time<L: LoaderRef>(vm: &mut Vm<L>, level: ObjectId) {
    let properties = [classes::LevelInfo::Year, classes::LevelInfo::Month, classes::LevelInfo::DayOfWeek, classes::LevelInfo::Day, classes::LevelInfo::Hour, classes::LevelInfo::Minute, classes::LevelInfo::Second, classes::LevelInfo::Millisecond];
    for (property, value) in properties.into_iter().zip(system_time()) {
        vm.store.set(level, property, Value::Int(value));
    }
}

fn milliseconds_since_2000<L: LoaderRef>(vm: &mut Vm<L>, level: Option<ObjectId>) -> [f32; 3] {
    if let Some(level) = level {
        update_time(vm, level);
    }
    since_2000(system_time())
}

fn since_2000([year, month, _, day, hour, minute, second, millisecond]: [i32; 8]) -> [f32; 3] {
    const DAY: f64 = 86_400.0;
    let years = year - 2000;
    let mut total = f64::from(day - 1) * DAY + f64::from(hour) * 3600.0 + f64::from(minute) * 60.0 + f64::from(second) + f64::from(millisecond) / 1000.0;
    for m in 1..month {
        total += DAY * match m {
            4 | 6 | 9 | 11 => 30.0,
            2 if years % 4 == 0 => 29.0,
            2 => 28.0,
            _ => 31.0,
        };
    }
    for y in 0..years {
        total += DAY * if y % 4 == 0 { 366.0 } else { 365.0 };
    }
    let whole_days = (total / DAY) as i32;
    let rest = total - f64::from(whole_days) * DAY;
    let seconds = rest as i32;
    [whole_days as f32, seconds as f32, ((rest - f64::from(seconds)) * 1000.0) as i32 as f32]
}

#[cfg(test)]
mod route_tests {
    #[test]
    fn the_clock_since_2000_moves_one_day_across_a_month_end() {
        let at = |year, month, day| since_2000([year, month, 0, day, 12, 0, 0, 0])[0];
        assert_eq!(at(2000, 1, 1), 0.0);
        assert_eq!(at(2024, 2, 1) - at(2024, 1, 31), 1.0);
        assert_eq!(at(2024, 3, 1) - at(2024, 2, 29), 1.0);
        assert_eq!(at(2025, 1, 1) - at(2024, 12, 31), 1.0);
    }

    use p2_package::Loader;

    use super::*;

    #[test]
    fn every_native_keeps_its_route() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut unrouted = Vec::new();
        for &native in Native::ALL.iter().filter(|native| !matches!(native.group(), NativeGroup::Iterator(_))) {
            let name = format!("{native:?}");
            let mut vm = Vm::new(&loader);
            let mut args = vec![Value::Int(0); 8];
            if matches!(native, Native::AtEqual_StrStr | Native::ConcatEqual_StrStr) {
                args[..2].fill(Value::Str("x".into()));
            }
            if matches!(call(&mut vm, Source::Known(native), None, &mut args), Err(Error::UnknownNative(_))) {
                unrouted.push(name);
            }
        }
        assert_eq!(unrouted, ["Initialize"]);
    }

    #[test]
    fn iterators_match_the_class_itself_and_child_actors_follow_the_owner_chain() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let dirs = ["Alpha", "Beta"].map(|name| {
            let mut package = PackageBuilder::new(name);
            let actor = package.class("Actor", None);
            package.property(actor, "Owner", PropertyType::Object, 0);
            package.class("Checkpoint", Some(actor));
            package.write_to_temp("iterator-class-identity").unwrap()
        });
        let mut loader = Loader::new(&dirs[0], &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let [actor, ours, theirs] = [("Alpha", "Actor"), ("Alpha", "Checkpoint"), ("Beta", "Checkpoint")].map(|(package, name)| vm.find_class(package, name).unwrap());
        let [pawn, weapon, ammo, stranger] = [(); 4].map(|()| vm.new_object(actor, None));
        let [checkpoint, other] = [ours, theirs].map(|class| vm.new_object(class, None));
        for (item, owner) in [(weapon, pawn), (ammo, weapon), (checkpoint, pawn), (other, pawn)] {
            vm.store.set(item, classes::Actor::Owner, Value::Object(Some(owner)));
        }
        let found = |vm: &mut Vm<std::sync::Arc<Loader>>, native: group::Iterator, this: Option<ObjectId>, class: ClassId| {
            let args = [Value::Object(Some(vm.class_object(class))), Value::Name(NameId::NONE)];
            let items = iterate(vm, native, this, &args, ObjectId(0));
            items.into_iter().filter(|item| matches!(item, &Value::Object(Some(object)) if walk_admits(vm, native, this, &args, object))).collect::<Vec<_>>()
        };
        assert_eq!(found(&mut vm, group::Iterator::AllActors, None, ours), [Value::Object(Some(checkpoint))]);
        let children = [pawn, weapon, ammo, checkpoint].map(|object| Value::Object(Some(object)));
        assert_eq!(found(&mut vm, group::Iterator::ChildActors, Some(pawn), actor), children);
        let every_actor = [Value::Object(Some(vm.class_object(actor)))];
        assert!(iterate(&mut vm, group::Iterator::ChildActors, Some(pawn), &every_actor, ObjectId(0)).contains(&Value::Object(Some(stranger))));
    }

    #[test]
    fn a_walk_from_an_id_yields_the_tail_of_the_whole_walk() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
        package.property(actor, "bStatic", PropertyType::Bool, 0);
        let dir = package.write_to_temp("walk-from-id").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let actors = [(); 6].map(|()| vm.new_object(class, None));
        vm.store.set(actors[4], classes::Actor::bDeleteMe, Value::Bool(true));
        vm.store.set(actors[2], classes::Actor::bStatic, Value::Bool(true));
        let args = [Value::Object(Some(vm.class_object(class)))];
        for native in [group::Iterator::AllActors, group::Iterator::DynamicActors] {
            let whole = iterate(&mut vm, native, None, &args, ObjectId(0));
            let include_static = native == group::Iterator::AllActors;
            assert_eq!(whole.len(), if include_static { 5 } else { 4 });
            assert_eq!(whole.contains(&Value::Object(Some(actors[2]))), include_static);
            for from in actors {
                let tail: Vec<Value> = whole.iter().filter(|item| matches!(item, &&Value::Object(Some(object)) if object >= from)).cloned().collect();
                assert_eq!(iterate(&mut vm, native, None, &args, from), tail);
            }
        }
    }

    #[test]
    fn a_list_walk_tests_the_tag_when_it_reaches_each_actor() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.property(actor, "Tag", PropertyType::Name, 0);
        let dir = package.write_to_temp("list-walk-per-step").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let [first, second] = [(); 2].map(|()| vm.new_object(class, None));
        let wanted = vm.intern("Wanted");
        vm.store.set(first, classes::Actor::Tag, Value::Name(wanted));
        let args = [Value::Object(None), Value::Name(wanted)];
        let items = iterate(&mut vm, group::Iterator::AllActors, None, &args, ObjectId(0));
        assert!([first, second].iter().all(|&object| items.contains(&Value::Object(Some(object)))));
        assert!(!walk_admits(&mut vm, group::Iterator::AllActors, None, &args, second));
        vm.store.set(second, classes::Actor::Tag, Value::Name(wanted));
        assert!(walk_admits(&mut vm, group::Iterator::AllActors, None, &args, second));
    }

    #[test]
    fn touching_actors_reads_the_live_list_at_each_step() {
        use p2_test_package::{PackageBuilder, PropertyType};
        let mut package = PackageBuilder::new("Fixture");
        let actor = package.class("Actor", None);
        package.array_property(actor, "Touching", PropertyType::Object, 0);
        package.property(actor, "bDeleteMe", PropertyType::Bool, 0);
        let dir = package.write_to_temp("touching-live-walk").unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(std::sync::Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let [trigger, a, b, c, d, e] = [(); 6].map(|()| vm.new_object(class, None));
        let touching = [Some(a), Some(b), None, Some(c), Some(d)].map(Value::Object);
        vm.store.set(trigger, classes::Actor::Touching, Value::Array(touching.into()));
        vm.store.set(c, classes::Actor::bDeleteMe, Value::Bool(true));
        let mut walk = TouchingWalk::of(&mut vm, Some(Native::TouchingActors), Some(trigger), &[Value::Object(None)]).unwrap();
        let mut index = 0;
        assert_eq!(walk.next(&vm.store, &mut index), Some(a));
        vm.store.edit_words(trigger, classes::Actor::Touching, |words| {
            words.remove(0);
        });
        assert_eq!(walk.next(&vm.store, &mut index), Some(d));
        vm.store.edit_words(trigger, classes::Actor::Touching, |words| words.push(crate::memory::object_word(Some(e))));
        assert_eq!(walk.next(&vm.store, &mut index), Some(e));
        assert_eq!(walk.next(&vm.store, &mut index), None);
    }
}
