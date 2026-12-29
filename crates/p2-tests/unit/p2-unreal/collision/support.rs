pub(crate) fn floor_model() -> Model {
    Model {
        points: vec![[-2.0, -2.0, 0.0], [2.0, -2.0, 0.0], [0.0, 2.0, 0.0]],
        verts: (0..3).map(|point| p2_assets::Vert { point, side: None }).collect(),
        nodes: vec![p2_assets::BspNode {
            plane: [0.0, 0.0, 1.0, 0.0], node_flags: 0, vert_pool: 0, surface: 0, back: None, front: None,
            coplanar: None, collision_bound: None, render_bound: None, zones: [0; 2], num_vertices: 3,
            leaves: [-1; 2], section: None, first_vertex: 0, light_map: None,
        }],
        ..Model::default()
    }
}

pub(crate) fn floor_mesh(model: &Model, simple_box: bool, simple_line: bool) -> p2_assets::StaticMesh {
    p2_assets::StaticMesh {
        positions: model.points.clone(), collision_nodes: 1, collision_triangles: vec![[0, 1, 2]], collision_materials: vec![3],
        use_simple_box_collision: simple_box, use_simple_line_collision: simple_line, ..p2_assets::StaticMesh::default()
    }
}

impl Primitives {
    fn floor_at(x: f32) -> [[f32; 3]; 3] {
        [[x - 16.0, -16.0, 0.0], [x + 16.0, -16.0, 0.0], [x, 16.0, 0.0]]
    }

    pub(crate) fn seed_mesh(&mut self, mesh: ObjectId, box_x: f32, line_x: f32, slot: u32) {
        let shape = LocalShape::new(vec![Self::floor_at(box_x)], Some(vec![Self::floor_at(line_x)]), Arc::default(), Arc::from([slot]), [Primitive::StaticMesh; 2]);
        self.local.insert(mesh, Some(Arc::new(shape)));
    }

    pub(crate) fn seed_sections(&mut self, mesh: ObjectId, centers: [f32; 2]) {
        let faces = centers.map(Self::floor_at);
        let shape = LocalShape::new(faces.to_vec(), None, Arc::from([0, 1]), Arc::default(), [Primitive::StaticMesh; 2]);
        self.local.insert(mesh, Some(Arc::new(shape)));
    }

    pub(crate) fn seed_saved_mesh(&mut self, mesh: ObjectId, saved: &p2_assets::StaticMesh, model: Option<&Model>) {
        self.local.insert(mesh, Some(Arc::new(LocalShape::from_mesh(saved, model))));
    }
}
