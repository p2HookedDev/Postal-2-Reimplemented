use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::{Field, FieldValue, LIVE, LIVE_BY_CLASS};
use crate::{ObjectId, ObjectStore};

#[derive(Clone, Debug, PartialEq)]
pub struct NativeWords {
    natives: Arc<[u16]>,
    words: Arc<[u32]>,
}

impl ObjectStore {
    pub fn native_words(&self, object: ObjectId, sent: Option<&NativeWords>) -> Option<NativeWords> {
        let found = self.object(object);
        let class = self.class(found.class?);
        let words = found.mem().words.get(..class.native_words as usize).filter(|words| !words.is_empty())?;
        let live_kept = |copy: &NativeWords| {
            let (fields, properties) = (&self.memory.get(class.mem).fields, class.layout.properties.len());
            class.natives.iter().flat_map(|&native| &*LIVE_BY_CLASS[usize::from(native)]).all(|field| {
                field.slot_among(&class.natives, properties).and_then(|slot| fields.get(slot)).is_some_and(|laid| {
                    let span = laid.word as usize..(laid.word + laid.words * laid.dim) as usize;
                    copy.words.get(span.clone()) == words.get(span)
                })
            })
        };
        if sent.is_some_and(|copy| *copy.words == *words || live_kept(copy)) {
            return None;
        }
        Some(NativeWords { natives: Arc::clone(&class.natives), words: words.into() })
    }
}

#[derive(Default)]
pub struct Mirror(FxHashMap<ObjectId, NativeWords>);

impl Mirror {
    pub fn insert(&mut self, object: ObjectId, words: NativeWords) {
        self.0.insert(object, words);
    }

    pub fn put_word<T>(&mut self, object: ObjectId, field: Field<T>, word: u32) {
        let copy = self.0.entry(object).or_insert_with(|| NativeWords { natives: Arc::from([]), words: Arc::from([]) });
        let mut words = copy.words.to_vec();
        words.resize(words.len().max(field.word as usize + 1), 0);
        words[field.word as usize] = word;
        copy.words = words.into();
        if !copy.natives.contains(&field.class) {
            copy.natives = copy.natives.iter().copied().chain([field.class]).collect();
        }
    }

    pub fn read<T: FieldValue>(&self, object: ObjectId, field: Field<T>) -> T {
        T::from_words(self.words(object, field).unwrap_or_default())
    }

    pub fn copied<T: FieldValue>(&self, object: ObjectId, field: Field<T>) -> Option<T> {
        self.words(object, field).map(T::from_words)
    }

    fn words<T>(&self, object: ObjectId, field: Field<T>) -> Option<&[u32]> {
        debug_assert!(LIVE.contains(&field.id()), "the host reads {field:?} from its mirror, but its row is not re-read when written");
        self.0.get(&object).filter(|copy| copy.natives.contains(&field.class)).and_then(|copy| copy.words.get(field.word as usize..))
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-unreal/native/mirror.rs"]
mod tests;
