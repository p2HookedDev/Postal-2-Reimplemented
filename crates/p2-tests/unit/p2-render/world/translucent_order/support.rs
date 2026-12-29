enum Entry {
    Node(SortedBspNode),
    Actor { distance: f32 },
}

fn insert_at(list: &[Entry], eye: Vec3, center: Vec3, distance: f32) -> usize {
    list.iter()
        .position(|entry| match entry {
            Entry::Actor { distance: other, .. } => *other <= distance,
            Entry::Node(node) => node.side(eye) * node.side(center) <= 0.0,
        })
        .unwrap_or(list.len())
}
