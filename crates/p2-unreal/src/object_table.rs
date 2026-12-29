use crate::ObjectId;

#[derive(Debug)]
pub(crate) struct ObjectTable<T> {
    slots: Vec<Option<T>>,
}

impl<T> Default for ObjectTable<T> {
    fn default() -> Self {
        Self { slots: Vec::new() }
    }
}

impl<T> ObjectTable<T> {
    pub(crate) fn get(&self, id: ObjectId) -> Option<&T> {
        let slot = self.slots.get(id.0 as usize)?;
        slot.as_ref()
    }

    pub(crate) fn get_mut(&mut self, id: ObjectId) -> Option<&mut T> {
        let slot = self.slots.get_mut(id.0 as usize)?;
        slot.as_mut()
    }

    fn grown_slot(&mut self, id: ObjectId) -> &mut Option<T> {
        let index = id.0 as usize;
        if self.slots.len() <= index {
            self.slots.resize_with(index + 1, || None);
        }
        &mut self.slots[index]
    }

    pub(crate) fn insert(&mut self, id: ObjectId, value: T) -> Option<T> {
        self.grown_slot(id).replace(value)
    }

    pub(crate) fn get_or_insert_with(&mut self, id: ObjectId, make: impl FnOnce() -> T) -> &mut T {
        let slot = self.grown_slot(id);
        slot.get_or_insert_with(make)
    }

    pub(crate) fn remove(&mut self, id: ObjectId) -> Option<T> {
        self.slots.get_mut(id.0 as usize)?.take()
    }

    pub(crate) fn count(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_some()).count()
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(ObjectId) -> bool) {
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.is_some() && !keep(ObjectId(index as u32)) {
                *slot = None;
            }
        }
    }
}

#[cfg(test)]
#[path = "../../p2-tests/unit/p2-unreal/object_table.rs"]
mod tests;
