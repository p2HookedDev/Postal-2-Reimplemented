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
