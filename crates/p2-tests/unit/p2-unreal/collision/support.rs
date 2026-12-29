impl Primitives {
    fn floor_at(x: f32) -> [[f32; 3]; 3] {
        [[x - 16.0, -16.0, 0.0], [x + 16.0, -16.0, 0.0], [x, 16.0, 0.0]]
    }

    pub(crate) fn seed_mesh(&mut self, mesh: ObjectId, box_x: f32, line_x: f32, slot: u32) {
        let shape = LocalShape::new(vec![Self::floor_at(box_x)], Some(vec![Self::floor_at(line_x)]), Arc::default(), Arc::from([slot]));
        self.local.insert(mesh, Some(Arc::new(shape)));
    }

    pub(crate) fn seed_sections(&mut self, mesh: ObjectId, centers: [f32; 2]) {
        let faces = centers.map(Self::floor_at);
        let shape = LocalShape::new(faces.to_vec(), None, Arc::from([0, 1]), Arc::default());
        self.local.insert(mesh, Some(Arc::new(shape)));
    }
}
