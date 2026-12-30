use std::ops::Range;

use crate::{ClassId, NameId, memory};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stamp {
    Written,
    Drawn,
    ParticleDisabled,
    ParticleCounts,
}

impl Stamp {
    fn marks_drawn(self) -> bool {
        matches!(self, Self::Drawn | Self::ParticleDisabled)
    }
}

const COMPARED_WORDS: usize = 4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Span {
    pub(crate) word: u32,
    pub(crate) heap: u32,
    pub(crate) words: u32,
    pub(crate) heaps: u32,
}

impl Span {
    pub(crate) fn place(word: u32, heap: u32, (words, heaps): (u32, u32), dim: u32) -> Self {
        Self { word, heap, words: words * dim, heaps: heaps * dim }
    }

    pub(crate) fn of(field: &memory::Field) -> Self {
        Self::place(field.word, field.heap, (field.words, field.heaps), field.dim)
    }

    fn compared(self) -> Range<usize> {
        if self.heaps == 0 { self.word as usize..(self.word + self.words) as usize } else { 0..0 }
    }
}

#[derive(Debug, Clone)]
pub struct Object {
    pub name: NameId,
    pub class_name: NameId,
    pub path: String,
    pub class: Option<ClassId>,
    mem: memory::Mem,
    written: u64,
    drawn: u64,
}

impl Object {
    pub(crate) fn new(name: NameId, class_name: NameId, path: String, class: Option<ClassId>, mem: memory::Mem) -> Self {
        Self { name, class_name, path, class, mem, written: 0, drawn: 0 }
    }

    #[inline]
    pub(crate) fn mem(&self) -> &memory::Mem {
        &self.mem
    }

    #[inline]
    pub(crate) fn mem_mut(&mut self, stamp: u64, kind: Stamp) -> &mut memory::Mem {
        self.written = stamp;
        if kind.marks_drawn() {
            self.drawn = stamp;
        }
        &mut self.mem
    }

    pub(crate) fn write(&mut self, stamp: u64, kind: Stamp, span: Span, apply: impl FnOnce(&mut memory::Mem)) {
        let words = span.compared();
        let before = match kind {
            Stamp::Drawn => self.mem.words.get(words.clone()).filter(|w| !w.is_empty() && w.len() <= COMPARED_WORDS).map(|w| {
                let mut copy = [0; COMPARED_WORDS];
                copy[..w.len()].copy_from_slice(w);
                copy
            }),
            Stamp::Written | Stamp::ParticleDisabled | Stamp::ParticleCounts => None,
        };
        apply(self.mem_mut(stamp, Stamp::Written));
        if kind.marks_drawn() && before.is_none_or(|before| self.mem.words.get(words.clone()) != Some(&before[..words.len()])) {
            self.drawn = stamp;
        }
    }

    #[inline]
    pub(crate) fn mem_mut_unstamped(&mut self) -> &mut memory::Mem {
        &mut self.mem
    }

    #[inline]
    pub fn written(&self) -> u64 {
        self.written
    }

    #[inline]
    pub fn drawn(&self) -> u64 {
        self.drawn
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/object.rs"]
mod tests;
