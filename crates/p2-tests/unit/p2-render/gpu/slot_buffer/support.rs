impl<T> SlotBuffer<T> {
    pub(crate) fn records(&self) -> &[T] {
        &self.records
    }
}
