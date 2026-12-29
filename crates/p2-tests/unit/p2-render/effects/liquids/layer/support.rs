impl PlaneKey {
    fn flat(self, at: Vector) -> Vector {
        Vector::new(at.dot(self.along()), at.dot(self.across()), 0.0)
    }
}
