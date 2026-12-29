use super::*;

#[test]
fn test_step_cuts_long_moves_and_keeps_the_last_one() {
    let (step, threshold) = test_step(Vector::new(400.0, 0.0, 0.0), FLY_STEP);
    assert_eq!((step.x, step.y, step.z, threshold), (FLY_STEP, 0.0, 0.0, WALK_MIN_MOVE));
    let (step, threshold) = test_step(Vector::new(0.0, 30.0, 40.0), FLY_STEP);
    assert_eq!((step.x, step.y, step.z, threshold), (0.0, 30.0, 40.0, WALK_MIN_LAST_MOVE));
}

#[test]
fn a_goal_takes_the_first_free_slot_once() {
    let (a, b) = (Some(ObjectId(1)), Some(ObjectId(2)));
    let mut goals = [a, None, None, None];
    note_goal(&mut goals, b);
    note_goal(&mut goals, b);
    note_goal(&mut goals, a);
    assert_eq!(goals, [a, b, None, None]);
}

#[test]
fn a_path_seen_before_in_the_same_search_is_not_visited_again() {
    let mut paths = [None; GOAL_LIST];
    assert!(first_visit(&mut paths, Some(ObjectId(5))));
    assert!(first_visit(&mut paths, Some(ObjectId(6))));
    assert!(!first_visit(&mut paths, Some(ObjectId(5))));
    assert_eq!(paths, [Some(ObjectId(5)), Some(ObjectId(6)), None, None]);
    let mut full = [1, 2, 3, 4].map(|i| Some(ObjectId(i)));
    assert!(first_visit(&mut full, Some(ObjectId(9))));
}

#[test]
fn path_searches_clear_unless_script_passes_false() {
    assert_eq!(path_reset(&[], 0), PathReset::Clear);
    assert_eq!(path_reset(&[Value::Bool(true)], 0), PathReset::Clear);
    assert_eq!(path_reset(&[Value::Bool(false)], 0), PathReset::Keep);
}

#[test]
fn anchor_candidates_keep_the_nearest_with_later_nodes_first_on_ties() {
    let mut near: Vec<(i32, usize)> = (0..40).map(|node| (100 - node as i32, node)).collect();
    near.extend([(5, 40), (5, 41)]);
    keep_nearest(&mut near);
    assert_eq!(near.len(), ANCHOR_CANDIDATES);
    assert_eq!(&near[..3], &[(5, 41), (5, 40), (61, 39)]);
    assert_eq!(near[ANCHOR_CANDIDATES - 1], (90, 10));
}

#[test]
fn a_search_leaves_its_sorted_list_and_route_on_the_nodes_until_cleared() {
    use p2_test_package::{PackageBuilder, PropertyType};
    let mut package = PackageBuilder::new("Fixture");
    let actor = package.class("Actor", None);
    let nav = package.class("NavigationPoint", Some(actor));
    for name in ["visitedWeight", "cost", "ExtraCost"] {
        package.property(nav, name, PropertyType::Int, 0);
    }
    for name in ["nextOrdered", "prevOrdered", "previousPath"] {
        package.property(nav, name, PropertyType::Object, 0);
    }
    package.property(nav, "bEndPoint", PropertyType::Bool, 0);
    package.class("Pawn", Some(actor));
    let dir = package.write_to_temp("nav-ordered-list").unwrap();
    let mut loader = p2_package::Loader::new(&dir, &["*.u".into()]).unwrap();
    loader.load_scripts().unwrap();
    let mut vm = Vm::new(std::sync::Arc::new(loader));
    let nav = vm.find_class("Fixture", "NavigationPoint").unwrap();
    let pawn = vm.find_class("Fixture", "Pawn").unwrap();
    let [a, b, c, d] = [(); 4].map(|()| vm.new_object(nav, None));
    let pawn = vm.new_object(pawn, None);
    let spec = |end: usize, distance: i32| Spec { object: pawn, end, distance, radius: 0, height: 0, flags: 0, max_landing: 0, forced: false };
    let node = |actor: ObjectId, specs: Vec<Spec>| Node { actor, location: Vector::ZERO, radius: 0.0, height: 0.0, specs };
    let graph = Graph {
        nodes: vec![node(a, vec![spec(1, 10), spec(2, 5)]), node(b, vec![spec(3, 1)]), node(c, vec![spec(1, 2)]), node(d, Vec::new())],
        index: [a, b, c, d].into_iter().enumerate().map(|(i, n)| (n, i)).collect(),
        ..Graph::default()
    };
    vm.nav_graph = Some(graph);
    vm.clear_paths();
    vm.store.set(d, classes::NavigationPoint::bEndPoint, Value::Bool(true));
    vm.store.set(a, classes::NavigationPoint::visitedWeight, Value::Int(0));
    let graph = vm.nav_graph.take().unwrap();
    let found = vm.breadth_path_to(&graph, pawn, a, Evaluator::EndPoint).unwrap();
    vm.nav_graph = Some(graph);
    assert_eq!(found, (Some(d), 1.0));
    let links = |vm: &Vm<std::sync::Arc<p2_package::Loader>>, field: crate::native::Field<Option<ObjectId>>| [a, b, c, d].map(|n| vm.store.read_or(n, field, None));
    assert_eq!(links(&vm, classes::NavigationPoint::nextOrdered), [Some(c), Some(d), Some(b), None]);
    assert_eq!(links(&vm, classes::NavigationPoint::prevOrdered), [None, Some(c), Some(a), Some(b)]);
    assert_eq!(links(&vm, classes::NavigationPoint::previousPath), [None, Some(c), Some(a), Some(b)]);
    assert_eq!([a, b, c, d].map(|n| vm.store.read_or(n, classes::NavigationPoint::visitedWeight, 0)), [0, 7, 5, 8]);
    vm.store.set(c, classes::NavigationPoint::nextOrdered, Value::Object(Some(d)));
    let graph = vm.nav_graph.take().unwrap();
    let route = graph.start_route(&mut vm.store, pawn, &FoundRoute { best: 3, start_distance: 0.0, end_distance: 0.0 });
    vm.nav_graph = Some(graph);
    assert_eq!(route, [0, 2, 1, 3]);
    assert_eq!(links(&vm, classes::NavigationPoint::nextOrdered), [Some(c), Some(d), Some(b), None]);
    vm.clear_paths();
    assert_eq!(links(&vm, classes::NavigationPoint::nextOrdered), [None; 4]);
    assert_eq!(links(&vm, classes::NavigationPoint::previousPath), [None; 4]);
    assert_eq!([a, b, c, d].map(|n| vm.store.read_or(n, classes::NavigationPoint::visitedWeight, 0)), [UNVISITED; 4]);
    vm.store.set(a, classes::NavigationPoint::bEndPoint, Value::Bool(true));
    let mut draws = vm.rng.clone();
    let graph = vm.nav_graph.take().unwrap();
    let found = vm.breadth_path_to(&graph, pawn, a, Evaluator::Random).unwrap();
    assert_eq!(found, (Some(a), 1000.0 + draws.frand()));
    assert_eq!(vm.rng.rand(), draws.rand());
}
