use std::sync::Arc;

use rustc_hash::FxHashMap;

use super::{Field, FieldValue};
use crate::{ObjectId, ObjectStore};

/// The words of an object's native classes as one tick left them; strings and arrays are not among them.
#[derive(Clone, Debug, PartialEq)]
pub struct NativeWords {
    natives: Arc<[u16]>,
    words: Arc<[u32]>,
}

impl ObjectStore {
    /// The object's native words, unless they are still `sent`.
    pub fn native_words(&self, object: ObjectId, sent: Option<&NativeWords>) -> Option<NativeWords> {
        let found = self.object(object);
        let class = self.class(found.class?);
        let words = found.mem().words.get(..class.native_words as usize).filter(|words| !words.is_empty())?;
        if sent.is_some_and(|sent| *sent.words == *words) {
            return None;
        }
        Some(NativeWords { natives: Arc::clone(&class.natives), words: words.into() })
    }
}

/// The host's copy of the native words of the objects it draws, read with the header's fields.
#[derive(Default)]
pub struct Mirror(FxHashMap<ObjectId, NativeWords>);

impl Mirror {
    pub fn insert(&mut self, object: ObjectId, words: NativeWords) {
        self.0.insert(object, words);
    }

    /// The field in the object's last copy; zero for an object without one or of a class without the field.
    pub fn read<T: FieldValue>(&self, object: ObjectId, field: Field<T>) -> T {
        let words = self.0.get(&object).filter(|copy| copy.natives.contains(&field.class)).and_then(|copy| copy.words.get(field.word as usize..));
        T::from_words(words.unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classes::{Actor, Fluid};

    #[test]
    fn a_field_reads_from_its_words_and_only_in_a_class_that_has_it() {
        let mut words = vec![0; 260];
        words[113..116].copy_from_slice(&[1.0f32, 2.0, 3.0].map(f32::to_bits));
        words[253] = 1;
        let mut mirror = Mirror::default();
        let actor = Actor::PrePivot.id().0;
        mirror.insert(ObjectId(7), NativeWords { natives: Arc::from([actor]), words: words.into() });
        assert_eq!(mirror.read(ObjectId(7), Actor::PrePivot), [1.0, 2.0, 3.0].into());
        assert!(!mirror.read(ObjectId(7), Fluid::bOnFire));
        assert_eq!(mirror.read(ObjectId(8), Actor::DrawScale), 0.0);
    }
}
