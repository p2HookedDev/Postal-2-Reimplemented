use p2_math::{Rotator, Vector, units_truncated};
use crate::interp::{float, int, truthy};
use crate::native_id::{Native, NativeGroup, group};
use crate::{Error, LoaderRef, Lookups, NameId, ObjectId, ObjectStore, Value, Vm};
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

mod actor;
mod media;
mod platform;
mod script;

pub const AUDIO_DEFAULT_RADIUS: f32 = 80.0;

pub(crate) fn call<L: LoaderRef>(vm: &mut Vm<L>, name: &str, native: Option<Native>, this: Option<ObjectId>, args: &mut [Value]) -> Result<Option<Value>, Error> {
    let Some(native) = native else { return Err(Error::UnknownNative(name.to_owned())) };
    match native.group() {
        NativeGroup::Scalar(_) | NativeGroup::Spatial(_) | NativeGroup::Assignment(_) | NativeGroup::Increment(_) | NativeGroup::VectorOut(_) | NativeGroup::PureText(_) => {
            crate::operators::operate(native, args).map(Some).ok_or_else(|| Error::UnknownNative(name.to_owned()))
        }
        NativeGroup::Iterator(_) => Err(Error::UnknownNative(name.to_owned())),
        NativeGroup::Text(native) => Ok(Some(text_native(native, args))),
        NativeGroup::Random(native) => Ok(Some(random_native(vm, native, args))),
        NativeGroup::Reflect(native) => reflect_native(vm, native, this, args),
        NativeGroup::State(native) => state_native(vm, native, this, args),
        NativeGroup::Lifetime(native) => lifetime_native(vm, native, this, args),
        NativeGroup::Placement(native) => placement_native(vm, native, this, args),
        NativeGroup::Sound(native) => sound_native(vm, native, this, args),
        NativeGroup::Platform(native) => platform_native(vm, native, this, args),
        NativeGroup::Sense(native) => sense_native(vm, native, this, args),
        NativeGroup::Mesh(native) => Ok(mesh_native(vm, native, this, args)),
        NativeGroup::Presentation(native) => presentation_native(vm, native, this, args),
        NativeGroup::Canvas(native) => vm.canvas_native(native, this, args),
        NativeGroup::Trace(native) => vm.trace_native(native, this, args),
        NativeGroup::Game(native) => vm.game_native(native, this, args),
        NativeGroup::Util(native) => vm.util_native(native, this, args),
        NativeGroup::Ai(native) => this.map_or(Ok(Some(Value::Bool(false))), |this| vm.ai_native(native, this, args)),
        NativeGroup::Move(native) => this.map_or(Ok(None), |this| vm.move_native(native, this, args)),
        NativeGroup::Nav(native) => this.map_or(Ok(None), |this| vm.nav_native(native, this, args)),
        NativeGroup::Karma(native) => this.map_or(Ok(None), |this| vm.karma_native(native, this, args)),
        NativeGroup::HurtRadius(native) => this.map_or(Ok(None), |this| vm.hurt_radius_native(native, this, args)),
        NativeGroup::Anim(native) => this.map_or(Ok(None), |this| vm.anim_native(native, this, args)),
        NativeGroup::Actor(native) => this.map_or(Ok(None), |this| vm.actor_native(native, this, args)),
        NativeGroup::Bone(native) => Ok(this.and_then(|this| vm.bone_native(native, this, args))),
        NativeGroup::Lod(native) => Ok(this.and_then(|this| vm.lod_native(native, this, args))),
        NativeGroup::KarmaState(native) => Ok(this.and_then(|this| vm.karma_state_native(native, this, args))),
        NativeGroup::Movie(native) => this.map_or(Ok(None), |this| vm.movie_native(native, this, args)),
    }
}

pub(crate) fn iterator_outs(native: Option<Native>) -> &'static [usize] {
    match native {
        Some(Native::TraceActors) => &[2, 3],
        _ => &[],
    }
}

pub(crate) fn walks_actor_list(native: group::Iterator) -> bool {
    use group::Iterator::{AllActors, BasedActors, ChildActors, DynamicActors, RadiusActors, VisibleActors, ZoneActors};
    matches!(native, AllActors | DynamicActors | ChildActors | BasedActors | RadiusActors | VisibleActors | ZoneActors)
}

pub(crate) fn iterate<L: LoaderRef>(vm: &mut Vm<L>, native: group::Iterator, this: Option<ObjectId>, args: &[Value]) -> Vec<Value> {
    let class = object_arg(args, 0).map_or(vm.script.lookups.class_names.object, |class| vm.store.object(class).name);
    let all_objects = native == group::Iterator::AllObjects;
    let of_class = |store: &ObjectStore, lookups: &mut Lookups, candidates: &mut dyn Iterator<Item = ObjectId>, keep: &dyn Fn(ObjectId) -> bool| -> Vec<Value> {
        let tested = lookups.class_tests.entry(class).or_default();
        candidates
            .filter(|&object| {
                let of_class = store.object(object).class.is_some_and(|c| *tested.entry(c).or_insert_with(|| store.class_has_name(c, class)));
                of_class && !store.is_deleted(object) && keep(object)
            })
            .map(|object| Value::Object(Some(object)))
            .collect()
    };
    let objects = |store: &ObjectStore, lookups: &mut Lookups, keep: &dyn Fn(ObjectId) -> bool| -> Vec<Value> {
        if all_objects {
            of_class(store, lookups, &mut (0..store.objects.len() as u32).map(ObjectId), keep)
        } else {
            of_class(store, lookups, &mut store.actor_ids.iter().copied(), keep)
        }
    };
    let radius = float_arg(args, 1);
    let centre = |vm: &Vm<L>| vector_arg(args, 2).unwrap_or_else(|| this.map_or(Vector::ZERO, |this| vm.store.vector(this, classes::Actor::Location)));
    let within = |store: &ObjectStore, centre: Vector, object: ObjectId, radius: f32| (store.vector(object, classes::Actor::Location) - centre).size_squared() < radius * radius;
    match native {
        group::Iterator::AllActors | group::Iterator::DynamicActors | group::Iterator::AllObjects => {
            let tag = Some(name_arg(args, 1)).filter(|&tag| tag != NameId::NONE);
            let dynamic = (native == group::Iterator::DynamicActors).then(|| vm.dynamic_actors());
            let keep = |object: ObjectId| tag.is_none_or(|tag| vm.store.read_or(object, classes::Actor::Tag, NameId::NONE) == tag);
            match dynamic {
                Some(dynamic) => of_class(&vm.store, &mut vm.script.lookups, &mut dynamic.into_iter(), &keep),
                None => objects(&vm.store, &mut vm.script.lookups, &keep),
            }
        }
        group::Iterator::TouchingActors => {
            this.map_or_else(Vec::new, |this| vm.store.objects_of(this, classes::Actor::Touching).flatten().filter(|&o| vm.store.is_a(o, class)).map(|o| Value::Object(Some(o))).collect())
        }
        group::Iterator::ChildActors => objects(&vm.store, &mut vm.script.lookups, &|object| this.is_some() && vm.store.get(object, classes::Actor::Owner) == Some(Value::Object(this))),
        group::Iterator::BasedActors => objects(&vm.store, &mut vm.script.lookups, &|object| this.is_some() && vm.store.get(object, classes::Actor::Base) == Some(Value::Object(this))),
        group::Iterator::RadiusActors => {
            let centre = centre(vm);
            objects(&vm.store, &mut vm.script.lookups, &|object| within(&vm.store, centre, object, radius + vm.store.read_or(object, classes::Actor::CollisionRadius, 0.0)))
        }
        group::Iterator::CollidingActors | group::Iterator::VisibleCollidingActors => {
            let at = centre(vm);
            let near = vm.colliders_near([at[0], at[1]], [at[0], at[1]], radius);
            let visible = native == group::Iterator::VisibleCollidingActors;
            let ignore_hidden = visible && bool_arg(args, 3);
            let mut items = of_class(&vm.store, &mut vm.script.lookups, &mut near.into_iter().map(|e| e.actor), &|object| {
                vm.store.read_or(object, classes::Actor::bCollideActors, false) && !(ignore_hidden && vm.store.read_or(object, classes::Actor::bHidden, false)) && within(&vm.store, at, object, radius)
            });
            if visible {
                vm.keep_line_of_sight(this, at, &mut items);
            }
            items
        }
        group::Iterator::VisibleActors => {
            let at = centre(vm);
            let mut items = objects(&vm.store, &mut vm.script.lookups, &|object| {
                let offset = vm.store.vector(object, classes::Actor::Location) - at;
                !vm.store.read_or(object, classes::Actor::bHidden, false) && (radius == 0.0 || offset.dot(offset) < radius * radius)
            });
            vm.keep_line_of_sight(this, at, &mut items);
            items
        }
        group::Iterator::TraceActors => vm.trace_actors_items(this, args),
        // An actor whose zone is the level itself counts as in every zone.
        group::Iterator::ZoneActors => objects(&vm.store, &mut vm.script.lookups, &|object| {
            let zone = match vm.store.members::<3>(object, classes::Actor::Region) {
                Some([Value::Object(zone), ..]) => zone,
                _ => None,
            };
            zone == vm.store.read_or(object, classes::Actor::Level, None) || zone == this
        }),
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

pub fn orthogonal_rotation(x: Vector, y: Vector, z: Vector) -> Rotator {
    let (pitch, yaw) = (units_truncated(x[2].atan2((x[0] * x[0] + x[1] * x[1]).sqrt())), units_truncated(x[1].atan2(x[0])));
    let unrolled = Rotator::new(pitch, yaw, 0).axes();
    let roll = units_truncated(z.dot(unrolled[1]).atan2(y.dot(unrolled[1])));
    [pitch, yaw, roll].into()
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

    use std::panic::{AssertUnwindSafe, catch_unwind};

    use p2_package::Loader;

    use super::*;

    const UNROUTED: &[&str] = &["AtEqual_StrStr", "ConcatEqual_StrStr", "Initialize"];

    #[test]
    fn every_native_keeps_its_route() {
        let empty = std::env::temp_dir();
        let loader = Loader::new(&empty, &[]).unwrap();
        let mut unrouted = Vec::new();
        for &native in Native::ALL.iter().filter(|native| !matches!(native.group(), NativeGroup::Iterator(_))) {
            let name = format!("{native:?}");
            let mut vm = Vm::new(&loader);
            let mut args = vec![Value::Int(0); 8];
            let result = catch_unwind(AssertUnwindSafe(|| call(&mut vm, &name, Some(native), None, &mut args)));
            if matches!(result, Ok(Err(Error::UnknownNative(_)))) {
                unrouted.push(name);
            }
        }
        unrouted.sort();
        assert_eq!(unrouted, UNROUTED);
    }
}
