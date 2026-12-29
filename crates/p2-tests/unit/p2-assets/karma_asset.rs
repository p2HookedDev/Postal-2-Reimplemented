use super::*;

const SAMPLE: &str = r#"<?xml version="1.0"?>
<KARMA ka_file_version="1.0">
	<ASSET id="Test_Skel" graphic="Test.PSK" scale="0.02" mass_scale="1" length_scale="1">
		<GEOMETRY id="bone a">
			<PRIMITIVE id="bone a_1" type="sphyl">
				<RADIUS>0.1</RADIUS>
				<HEIGHT>0.5</HEIGHT>
				<TM>0,0,-1,0,0,1,0,0,1,0,0,0,0.25,0,0,1</TM>
			</PRIMITIVE>
		</GEOMETRY>
		<MODEL id="bone a" type="dynamics_and_geometry" geometry="bone a">
			<DYNAMICS>
				<MASS>0.07</MASS>
				<DENSITY>1</DENSITY>
				<MASS_OFFSET>0.25,0,0</MASS_OFFSET>
				<INERTIA>1,0,0,2,0,3</INERTIA>
				<LIN_DAMP>0</LIN_DAMP>
				<ANG_DAMP>0.5</ANG_DAMP>
			</DYNAMICS>
		</MODEL>
		<PART id="bone a" model="bone a" parent="root">
			<TM>1,0,0,0,0,1,0,0,0,0,1,0,0,1,0,1</TM>
		</PART>
		<NO_COLLISION part1="root" part2="bone a"></NO_COLLISION>
		<JOINT id="bone a" part1="bone a" part2="root" type="hinge">
			<HIGH_LIMIT>1.7</HIGH_LIMIT>
			<LOW_LIMIT>-0.1</LOW_LIMIT>
			<HIGH_STIFFNESS>100</HIGH_STIFFNESS>
			<LOW_STIFFNESS>1100</LOW_STIFFNESS>
			<LIMITED>1</LIMITED>
			<POS1>0,0,0</POS1>
			<POS2>0.7,0,0</POS2>
			<PRIMARY_AXIS1>0,0,1</PRIMARY_AXIS1>
			<PRIMARY_AXIS2>0,0,1</PRIMARY_AXIS2>
			<ORTHOGONAL_AXIS1>0,1,0</ORTHOGONAL_AXIS1>
			<ORTHOGONAL_AXIS2>0,1,0</ORTHOGONAL_AXIS2>
		</JOINT>
	</ASSET>
</KARMA>"#;

#[test]
fn reads_every_element() {
    let assets = read_karma_assets(SAMPLE).unwrap();
    let [asset] = assets.as_slice() else { panic!("{assets:?}") };
    assert_eq!((asset.id.as_str(), asset.scale), ("Test_Skel", 0.02));
    assert_eq!(asset.geometries[0].primitives[0].shape, KaShape::Sphyl { radius: 0.1, height: 0.5 });
    assert_eq!(asset.geometries[0].primitives[0].tm[12], 0.25);
    let model = &asset.models[0];
    assert!(model.dynamic && model.collides && model.geometry.as_deref() == Some("bone a"));
    assert_eq!((model.mass, model.inertia[3], model.angular_damping), (0.07, 2.0, 0.5));
    assert_eq!(asset.parts[0].parent.as_deref(), Some("root"));
    assert_eq!(asset.no_collision, vec![["root".to_owned(), "bone a".to_owned()]]);
    let joint = &asset.joints[0];
    assert_eq!(joint.parts, ["bone a".to_owned(), "root".to_owned()]);
    assert_eq!(joint.positions[1], [0.7, 0.0, 0.0]);
    assert!(matches!(joint.kind, KaJointKind::Hinge { low, high, limited: true, .. } if low == -0.1 && high == 1.7));
}

#[test]
fn bad_nesting_is_an_error() {
    assert!(read_karma_assets("<KARMA><ASSET id=\"a\"></KARMA>").is_err());
}
