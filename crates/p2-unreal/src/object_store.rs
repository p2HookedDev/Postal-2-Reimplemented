use p2_math::{Rotator, Vector};
use p2_package::PackageId;
use p2_script::Type;
use rustc_hash::FxHashMap;

use std::sync::atomic::{AtomicBool, Ordering};

use crate::enums::EPhysics;
use crate::object::{Span, Stamp};
use crate::native::DRAWN;
use crate::{Class, ClassId, ClassName, NameId, Object, ObjectId, PropertyName, Value, actors, lower_lookup, lowercase_index, memory, profiling};
use crate::classes;

#[derive(Default)]
pub struct ObjectStore {
    pub(crate) names: Vec<String>,
    pub(crate) name_ids: FxHashMap<String, NameId>,
    pub(crate) objects: Vec<Object>,
    pub(crate) object_ids: FxHashMap<String, ObjectId>,
    pub(crate) actor_ids: std::collections::BTreeSet<ObjectId>,
    pub(crate) dynamic_ids: actors::DynamicActors,
    pub(crate) classes: Vec<Class>,
    pub(crate) class_ids: FxHashMap<(PackageId, usize), ClassId>,
    pub(crate) class_by_name: FxHashMap<NameId, ClassId>,
    pub(crate) class_exports: FxHashMap<PackageId, FxHashMap<String, usize>>,
    pub(crate) name_counters: FxHashMap<ClassId, u32>,
    pub(crate) memory: memory::MemLayouts,
    pub(crate) work: profiling::Counters,
    pub(crate) count_work: bool,
    pub(crate) stamp: u64,
    drawn_reads: AtomicBool,
    written_log: Option<Vec<ObjectId>>,
}

#[inline]
fn note_write(log: &mut Option<Vec<ObjectId>>, slot: &Object, object: ObjectId, stamp: u64) {
    if slot.written() != stamp
        && let Some(log) = log
    {
        log.push(object);
    }
}

impl ObjectStore {
    pub fn log_writes(&mut self) {
        self.written_log.get_or_insert_with(Vec::new);
    }

    pub fn take_written(&mut self, into: &mut Vec<ObjectId>) {
        into.clear();
        if let Some(log) = &mut self.written_log {
            std::mem::swap(log, into);
        }
    }

    pub fn written_since(&self, from: usize) -> &[ObjectId] {
        self.written_log.as_deref().and_then(|log| log.get(from..)).unwrap_or_default()
    }

    /// Every write that moves an object's stamps goes through this or `write_mem`, so the written log sees it.
    pub(crate) fn mem_mut(&mut self, object: ObjectId, kind: Stamp) -> Option<(&memory::MemLayouts, &mut memory::Mem)> {
        let slot = self.objects.get_mut(object.0 as usize)?;
        note_write(&mut self.written_log, slot, object, self.stamp);
        Some((&self.memory, slot.mem_mut(self.stamp, kind)))
    }

    pub(crate) fn write_mem(&mut self, object: ObjectId, kind: Stamp, span: Span, apply: impl FnOnce(&memory::MemLayouts, &mut memory::Mem)) {
        let Some(slot) = self.objects.get_mut(object.0 as usize) else { return };
        note_write(&mut self.written_log, slot, object, self.stamp);
        let memory = &self.memory;
        slot.write(self.stamp, kind, span, |mem| apply(memory, mem));
    }

    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    pub fn next_stamp(&mut self) {
        self.stamp += 1;
    }

    pub fn reading_drawn<T>(&self, read: impl FnOnce() -> T) -> T {
        self.drawn_reads.store(true, Ordering::Relaxed);
        let result = read();
        self.drawn_reads.store(false, Ordering::Relaxed);
        result
    }

    #[inline]
    fn check_drawn_read(&self, property: impl PropertyName) {
        if cfg!(debug_assertions) && self.drawn_reads.load(Ordering::Relaxed) {
            let name = property.script_name();
            assert!(name.is_some_and(|name| DRAWN.iter().any(|drawn| drawn.declared().name.eq_ignore_ascii_case(name))), "the host draws from {name:?}, which is not on the drawn list");
        }
    }

    pub(crate) fn stamp_at(&self, object: ObjectId, span: Span) -> Stamp {
        match self.objects.get(object.0 as usize).and_then(|object| object.class) {
            Some(class) if !self.class(class).resolved.drawn(span) => Stamp::Written,
            _ => Stamp::Drawn,
        }
    }

    fn write_span(&mut self, object: ObjectId, span: Span, most: Stamp, apply: impl FnOnce(&memory::MemLayouts, &mut memory::Mem)) {
        let kind = match most {
            Stamp::Drawn => self.stamp_at(object, span),
            Stamp::Written => Stamp::Written,
        };
        self.write_mem(object, kind, span, apply);
    }

    #[inline]
    pub fn name(&self, id: NameId) -> &str {
        &self.names[id.0 as usize]
    }

    #[inline]
    pub fn object(&self, id: ObjectId) -> &Object {
        &self.objects[id.0 as usize]
    }

    #[inline]
    pub fn class(&self, id: ClassId) -> &Class {
        &self.classes[id.0 as usize]
    }

    pub fn property_index(&self, class: ClassId, name: &str) -> Option<usize> {
        self.count_property(name);
        let class = self.class(class);
        class.index.get(name).copied().or_else(|| {
            self.count(profiling::Work::PropertyScan);
            lower_lookup(class.lower_index.get_or_init(|| lowercase_index(&class.layout)), name)
        })
    }

    pub(crate) fn field(&self, object: ObjectId, property: impl PropertyName) -> Option<memory::Field> {
        self.check_drawn_read(property);
        property.field_in(self, self.object(object).class?)
    }

    pub fn get(&self, object: ObjectId, property: impl PropertyName) -> Option<Value> {
        if property.is_resolved()
            && let Some((word, shape)) = self.word(object, property)
        {
            return Some(memory::scalar(word, shape));
        }
        let field = self.field(object, property)?;
        Some(self.memory.read_field(&field, self.object(object).mem()))
    }

    #[inline]
    pub(crate) fn word(&self, object: ObjectId, property: impl PropertyName) -> Option<(u32, memory::Shape)> {
        self.check_drawn_read(property);
        let object_ref = self.object(object);
        let (word, shape) = property.word_in(self, object_ref.class?)?;
        match shape {
            memory::Shape::Byte | memory::Shape::Int | memory::Shape::Bool | memory::Shape::Float | memory::Shape::Object | memory::Shape::Name => {
                Some((*object_ref.mem().words.get(word as usize)?, shape))
            }
            _ => None,
        }
    }

    #[inline]
    pub(crate) fn member_words<const N: usize>(&self, object: ObjectId, property: impl PropertyName) -> Option<[(u32, memory::Shape); N]> {
        self.check_drawn_read(property);
        let object_ref = self.object(object);
        let (base, memory::Shape::Struct(id)) = property.word_in(self, object_ref.class?)? else { return None };
        Some(self.struct_words(object_ref, base, id))
    }

    pub(crate) fn fixed_members<const N: usize>(&self, object: ObjectId, property: impl PropertyName, index: usize) -> Option<[Value; N]> {
        let field = self.field(object, property)?;
        let memory::Shape::Struct(id) = field.shape else { return None };
        if index >= field.dim as usize {
            return None;
        }
        let base = field.word + index as u32 * field.words;
        Some(self.struct_words(self.object(object), base, id).map(|(word, shape)| memory::scalar(word, shape)))
    }

    fn struct_words<const N: usize>(&self, object: &Object, base: u32, id: memory::LayoutId) -> [(u32, memory::Shape); N] {
        const { assert!(N <= 3, "Only the first three members are in MemLayout::head") };
        let head = &self.memory.get(id).head;
        let words = &object.mem().words;
        std::array::from_fn(|i| match head.get(i) {
            Some(&(word, shape)) if shape != memory::Shape::Map => (words.get((base + word) as usize).copied().unwrap_or(0), shape),
            _ => (0, memory::Shape::Map),
        })
    }

    pub fn color_of(&self, object: ObjectId, property: impl PropertyName) -> Option<[u8; 4]> {
        let field = self.field(object, property)?;
        let (memory::Shape::Struct(id), 1) = (field.shape, field.dim) else { return None };
        let (members, words) = (&self.memory.get(id).fields, &self.object(object).mem().words);
        let byte = |i: usize| members.get(i).and_then(|m| words.get((field.word + m.word) as usize)).map(|&word| word as u8);
        Some([byte(2)?, byte(1)?, byte(0)?, byte(3)?])
    }

    pub(crate) fn members<const N: usize>(&self, object: ObjectId, property: impl PropertyName) -> Option<[Value; N]> {
        Some(self.member_words::<N>(object, property)?.map(|(word, shape)| memory::scalar(word, shape)))
    }

    pub(crate) fn set_members<const N: usize>(&mut self, object: ObjectId, property: impl PropertyName, values: [Value; N]) -> bool {
        let Some(field) = self.field(object, property) else { return false };
        let (memory::Shape::Struct(id), 1) = (field.shape, field.dim) else { return false };
        self.write_span(object, Span::of(&field), Stamp::Drawn, |memory, mem| {
            for (m, value) in memory.get(id).fields.iter().zip(values) {
                memory.write(m.shape, m.dim, mem, (field.word + m.word) as usize, (field.heap + m.heap) as usize, value);
            }
        });
        true
    }

    pub(crate) fn array_words(&self, object: ObjectId, property: impl PropertyName) -> Option<&[u32]> {
        let field = self.field(object, property)?;
        let (memory::Shape::Array(elem), 1) = (field.shape, field.dim) else { return None };
        if self.memory.element_size(elem) != (1, 0) {
            return None;
        }
        match self.object(object).mem().heap.get(field.heap as usize)? {
            memory::Heap::Array(array) => array.mem.words.get(..array.len as usize),
            memory::Heap::Str(_) => None,
        }
    }

    pub(crate) fn edit_words(&mut self, object: ObjectId, property: impl PropertyName, edit: impl FnOnce(&mut Vec<u32>)) -> bool {
        let Some(field) = self.field(object, property) else { return false };
        let (memory::Shape::Array(elem), 1) = (field.shape, field.dim) else { return false };
        if self.memory.element_size(elem) != (1, 0) {
            return false;
        }
        self.write_span(object, Span::of(&field), Stamp::Drawn, |_, mem| {
            if let Some(memory::Heap::Array(array)) = mem.heap.get_mut(field.heap as usize) {
                edit(&mut array.mem.words);
                array.len = array.mem.words.len() as u32;
            }
        });
        true
    }

    pub fn objects_of(&self, object: ObjectId, property: impl PropertyName) -> impl Iterator<Item = Option<ObjectId>> + '_ {
        self.array_words(object, property).unwrap_or_default().iter().map(|&word| memory::object(word))
    }

    pub(crate) fn element_of(&self, object: ObjectId, property: impl PropertyName, index: usize) -> Option<Value> {
        let field = self.field(object, property)?;
        let mem = self.object(object).mem();
        if field.dim > 1 {
            if index >= field.dim as usize {
                return None;
            }
            let (word, heap) = (field.word as usize + index * field.words as usize, field.heap as usize + index * field.heaps as usize);
            return Some(self.memory.read(field.shape, 1, mem, word, heap));
        }
        let memory::Shape::Array(elem) = field.shape else { return None };
        let memory::Heap::Array(array) = mem.heap.get(field.heap as usize)? else { return None };
        if index >= array.len as usize {
            return None;
        }
        let f = self.memory.get(elem).fields[0];
        let (w, h) = self.memory.element_size(elem);
        Some(self.memory.read(f.shape, f.dim, &array.mem, index * w as usize, index * h as usize))
    }

    pub(crate) fn set_element(&mut self, object: ObjectId, property: impl PropertyName, index: usize, value: Value) -> bool {
        let Some(field) = self.field(object, property) else { return false };
        if index >= field.dim as usize {
            return false;
        }
        let (word, heap) = (field.word + index as u32 * field.words, field.heap + index as u32 * field.heaps);
        let span = Span::place(word, heap, (field.words, field.heaps), 1);
        self.write_span(object, span, Stamp::Drawn, |memory, mem| memory.write(field.shape, 1, mem, word as usize, heap as usize, value));
        true
    }

    pub(crate) fn object_list(&self, object: ObjectId, property: impl PropertyName) -> Vec<ObjectId> {
        self.array_words(object, property).map_or_else(Vec::new, |words| words.iter().filter_map(|&w| memory::object(w)).collect())
    }

    pub fn properties(&self, object: ObjectId) -> Vec<Value> {
        let object = self.object(object);
        let Some(class) = object.class else { return Vec::new() };
        self.memory.get(self.class(class).mem).fields.iter().map(|field| self.memory.read_field(field, object.mem())).collect()
    }

    pub fn property_at(&self, object: ObjectId, index: usize) -> Option<Value> {
        let object_ref = self.object(object);
        let field = *self.memory.get(self.class(object_ref.class?).mem).fields.get(index)?;
        Some(self.memory.read_field(&field, object_ref.mem()))
    }

    pub(crate) fn set_property_at(&mut self, object: ObjectId, index: usize, value: Value) -> bool {
        let Some(class) = self.object(object).class else { return false };
        let Some(&field) = self.memory.get(self.class(class).mem).fields.get(index) else { return false };
        self.write_span(object, Span::of(&field), Stamp::Drawn, |memory, mem| memory.write_field(&field, mem, value));
        true
    }

    fn member_place(&self, class: ClassId, first: &str, members: &[&str]) -> Option<(memory::Shape, u32, usize, usize)> {
        let index = self.property_index(class, first)?;
        let field = *self.memory.get(self.class(class).mem).fields.get(index)?;
        let mut ty = &self.class(class).layout.properties[index].ty;
        let (mut shape, mut dim, mut word, mut heap) = (field.shape, field.dim, field.word as usize, field.heap as usize);
        for member in members {
            let (Type::Struct(layout), memory::Shape::Struct(id), 1) = (ty, shape, dim) else { return None };
            let index = layout.properties.iter().position(|p| p.name.eq_ignore_ascii_case(member))?;
            let f = *self.memory.get(id).fields.get(index)?;
            ty = &layout.properties[index].ty;
            (shape, dim, word, heap) = (f.shape, f.dim, word + f.word as usize, heap + f.heap as usize);
        }
        Some((shape, dim, word, heap))
    }

    pub fn get_path(&self, object: ObjectId, path: &[&str]) -> Option<Value> {
        let (first, members) = path.split_first()?;
        let (shape, dim, word, heap) = self.member_place(self.object(object).class?, first, members)?;
        Some(self.memory.read(shape, dim, self.object(object).mem(), word, heap))
    }

    pub fn set_path(&mut self, object: ObjectId, path: &[&str], value: Value) -> bool {
        let Some((first, members)) = path.split_first() else { return false };
        let Some(class) = self.object(object).class else { return false };
        let Some((shape, dim, word, heap)) = self.member_place(class, first, members) else { return false };
        let span = Span::place(word as u32, heap as u32, self.memory.size(shape), dim);
        self.write_span(object, span, Stamp::Drawn, |memory, mem| memory.write(shape, dim, mem, word, heap, value));
        true
    }

    pub(crate) fn set_unstamped(&mut self, object: ObjectId, property: impl PropertyName, value: Value) -> bool {
        let Some(field) = self.field(object, property) else { return false };
        self.memory.write_field(&field, self.objects[object.0 as usize].mem_mut_unstamped(), value);
        true
    }

    pub fn set(&mut self, object: ObjectId, property: impl PropertyName, value: Value) -> bool {
        let Some(field) = self.field(object, property) else { return false };
        self.write_span(object, Span::of(&field), Stamp::Drawn, |memory, mem| memory.write_field(&field, mem, value));
        true
    }

    pub(crate) fn set_undrawn(&mut self, object: ObjectId, property: impl PropertyName, value: Value) -> bool {
        let Some(field) = self.field(object, property) else { return false };
        self.write_span(object, Span::of(&field), Stamp::Written, |memory, mem| memory.write_field(&field, mem, value));
        true
    }

    pub fn default_value(&self, class: ClassId, property: impl PropertyName) -> Option<Value> {
        let field = property.field_in(self, class)?;
        Some(self.memory.read_field(&field, &self.class(class).defaults))
    }

    pub fn default_flag(&self, class: ClassId, property: impl PropertyName) -> bool {
        matches!(self.default_value(class, property), Some(Value::Bool(true)))
    }

    pub fn read_or<T: Word>(&self, object: ObjectId, property: impl PropertyName, default: T) -> T {
        self.word(object, property).and_then(|(word, shape)| T::from_word(word, shape)).unwrap_or(default)
    }

    pub fn collision_size(&self, object: ObjectId) -> (f32, f32) {
        (self.read_or(object, classes::Actor::CollisionRadius, 0.0), self.read_or(object, classes::Actor::CollisionHeight, 0.0))
    }

    pub fn rotator_of(&self, object: ObjectId, property: impl PropertyName) -> Rotator {
        self.member_words::<3>(object, property).map_or(Rotator::ZERO, |members| {
            members.map(|m| match m {
                (word, memory::Shape::Int) => word as i32,
                _ => 0,
            }).into()
        })
    }

    pub(crate) fn set_vector(&mut self, object: ObjectId, property: impl PropertyName, value: Vector) {
        self.set_members(object, property, <[f32; 3]>::from(value).map(Value::Float));
    }

    pub fn vector(&self, object: ObjectId, property: impl PropertyName) -> Vector {
        self.member_words::<3>(object, property).map_or(Vector::ZERO, |members| {
            members.map(|m| match m {
                (word, memory::Shape::Float) => f32::from_bits(word),
                _ => 0.0,
            }).into()
        })
    }

    #[inline]
    pub fn location(&self, actor: ObjectId) -> Vector {
        self.vector(actor, classes::Actor::Location)
    }

    #[inline]
    pub fn rotation(&self, actor: ObjectId) -> Rotator {
        self.rotator_of(actor, classes::Actor::Rotation)
    }

    pub fn loaded_classes(&self) -> impl Iterator<Item = ClassId> {
        (0..self.classes.len() as u32).map(ClassId)
    }

    pub fn is_a(&self, object: ObjectId, class_name: impl ClassName) -> bool {
        self.object(object).class.is_some_and(|class| class_name.is_base_of(self, class))
    }

    pub(crate) fn ancestors(&self, class: ClassId) -> impl Iterator<Item = ClassId> {
        std::iter::successors(Some(class), move |&class| self.class(class).super_class)
    }

    pub(crate) fn class_has_name(&self, class: ClassId, name: NameId) -> bool {
        self.ancestors(class).any(|class| {
            self.count(profiling::Work::ClassTestStep);
            self.class(class).name == name
        })
    }

    pub(crate) fn class_is_named(&self, class: ClassId, class_name: &str) -> bool {
        self.count(profiling::Work::ClassTestByName);
        if class_name.eq_ignore_ascii_case("Actor") {
            return self.class(class).is_actor();
        }
        self.ancestors(class).any(|class| {
            self.count(profiling::Work::ClassTestStep);
            self.name(self.class(class).name).eq_ignore_ascii_case(class_name)
        })
    }

    #[inline]
    pub(crate) fn physics_of(&self, actor: ObjectId) -> Option<EPhysics> {
        EPhysics::from_byte(self.read_or(actor, classes::Actor::Physics, 0u8))
    }

    #[inline]
    pub fn is_deleted(&self, actor: ObjectId) -> bool {
        self.read(actor, classes::Actor::bDeleteMe)
    }
}

pub trait Word: Sized {
    fn from_word(word: u32, shape: memory::Shape) -> Option<Self>;
}

impl Word for f32 {
    fn from_word(word: u32, shape: memory::Shape) -> Option<Self> {
        match shape {
            memory::Shape::Float => Some(Self::from_bits(word)),
            memory::Shape::Int => Some(word as i32 as Self),
            memory::Shape::Byte | memory::Shape::Bool => Some(word as Self),
            _ => None,
        }
    }
}

impl Word for i32 {
    fn from_word(word: u32, shape: memory::Shape) -> Option<Self> {
        match shape {
            memory::Shape::Int => Some(word as Self),
            memory::Shape::Byte => Some(Self::from(word as u8)),
            memory::Shape::Bool => Some(Self::from(word != 0)),
            memory::Shape::Float => Some(f32::from_bits(word) as Self),
            _ => None,
        }
    }
}

impl Word for u8 {
    fn from_word(word: u32, shape: memory::Shape) -> Option<Self> {
        match shape {
            memory::Shape::Byte | memory::Shape::Bool | memory::Shape::Int => Some(word as Self),
            memory::Shape::Float => Some(f32::from_bits(word) as i32 as Self),
            _ => None,
        }
    }
}

impl Word for bool {
    fn from_word(word: u32, shape: memory::Shape) -> Option<Self> {
        (shape == memory::Shape::Bool).then_some(word != 0)
    }
}

impl Word for Option<ObjectId> {
    fn from_word(word: u32, shape: memory::Shape) -> Option<Self> {
        (shape == memory::Shape::Object).then(|| memory::object(word))
    }
}

impl Word for NameId {
    fn from_word(word: u32, shape: memory::Shape) -> Option<Self> {
        (shape == memory::Shape::Name).then_some(Self(word))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;

    use p2_package::Loader;
    use p2_test_package::{PackageBuilder, PropertyType};

    use crate::{ObjectId, Value, Vm, classes};

    pub(crate) fn actor_vm(dir: &str) -> (Vm<Arc<Loader>>, ObjectId) {
        let mut package = PackageBuilder::new("Fixture");
        let vector = package.struct_type("Vector");
        for member in ["X", "Y", "Z"] {
            package.property(vector, member, PropertyType::Float, 0);
        }
        let actor = package.class("Actor", None);
        for name in ["Location", "Acceleration"] {
            package.property(actor, name, PropertyType::Struct(vector), 0);
        }
        for name in ["TimerCounter", "MoveTimer", "OldZ", "LastRenderTime", "TimeSeconds"] {
            package.property(actor, name, PropertyType::Float, 0);
        }
        package.array_property(actor, "Skins", PropertyType::Object, 0);
        let dir = package.write_to_temp(dir).unwrap();
        let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
        loader.load_scripts().unwrap();
        let mut vm = Vm::new(Arc::new(loader));
        let class = vm.find_class("Fixture", "Actor").unwrap();
        let object = vm.new_object(class, None);
        vm.store.next_stamp();
        (vm, object)
    }

    fn stamps(vm: &Vm<Arc<Loader>>, object: ObjectId) -> (u64, u64) {
        let object = vm.store.object(object);
        (object.written(), object.drawn())
    }

    #[test]
    fn render_feedback_is_readable_without_invalidating_actor_caches() {
        let (mut vm, actor) = actor_vm("render-feedback-stamp");
        let level = vm.new_object(vm.store.object(actor).class.unwrap(), None);
        vm.level = Some(level);
        assert!(vm.store.set(level, classes::LevelInfo::TimeSeconds, Value::Float(3.25)));
        vm.store.next_stamp();
        let before = stamps(&vm, actor);
        vm.mark_rendered(actor).unwrap();
        assert_eq!(vm.store.read_or(actor, classes::Actor::LastRenderTime, 0.0), 3.25);
        assert_eq!(stamps(&vm, actor), before);
        assert!(vm.store.set(actor, classes::Actor::LastRenderTime, Value::Float(0.0)));
        assert!(stamps(&vm, actor).0 > before.0);
    }

    #[test]
    fn only_a_changed_drawn_property_moves_drawn() {
        let (mut vm, actor) = actor_vm("drawn-stamp-store");
        for name in [classes::Actor::TimerCounter, classes::Controller::MoveTimer, classes::Pawn::OldZ] {
            assert!(vm.store.set(actor, name, Value::Float(2.0)));
        }
        vm.store.set_vector(actor, classes::Actor::Acceleration, [1.0, 2.0, 3.0].into());
        vm.store.set_vector(actor, classes::Actor::Location, [0.0; 3].into());
        assert_eq!(stamps(&vm, actor), (1, 0));
        vm.store.next_stamp();
        vm.store.set_vector(actor, classes::Actor::Location, [0.0, 5.0, 0.0].into());
        assert_eq!(stamps(&vm, actor), (2, 2));
        vm.store.next_stamp();
        assert!(vm.store.set_path(actor, &["Location", "Z"], Value::Float(1.0)));
        assert_eq!(stamps(&vm, actor), (3, 3));
        vm.store.next_stamp();
        assert!(vm.store.set_undrawn(actor, classes::Actor::Location, Value::Vector([7.0; 3].into())));
        assert_eq!(stamps(&vm, actor), (4, 3));
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "not on the drawn list")]
    fn a_host_read_off_the_drawn_list_fails_in_debug_builds() {
        let (vm, actor) = actor_vm("drawn-stamp-guard");
        vm.store.reading_drawn(|| vm.store.vector(actor, classes::Actor::Location));
        vm.store.reading_drawn(|| vm.store.read_or(actor, classes::Actor::TimerCounter, 0.0));
    }
}
