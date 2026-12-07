use super::*;
use bevy::mesh::Mesh;

#[expect(clippy::too_many_arguments, reason = "one call per kind of actor model; the parts differ per caller")]
pub fn spawn_actor_sections(
    commands: &mut Commands,
    parent: Entity,
    sections: Vec<SectionView>,
    transform: Transform,
    (actor, follow): (ObjectId, impl Component + Clone),
    (materials, look): (&mut ActorMaterials, ActorLook),
    lit: Option<ActorLit>,
    extra: impl Bundle + Clone,
) {
    let mut skin: Option<SkinnedMesh> = None;
    for section in sections {
        let mut spawned = commands.spawn((Mesh3d(section.mesh.clone()), transform, follow.clone(), extra.clone(), ChildOf(parent)));
        materials.material(look, &section).insert(&mut spawned);
        let entity = spawned.id();
        if let Some(lit) = &lit {
            commands.entity(entity).insert(lit.clone().with_layers(section.layers.clone()));
        }
        let Some(Skin { inverse_bindposes, bind }) = section.skin.clone() else { continue };
        let skinned = skin.get_or_insert_with(|| {
            let joints = (bind.iter().enumerate())
                .map(|(bone, &at)| commands.spawn((at, SkinJoint { actor, bone }, ChildOf(entity))).id())
                .collect();
            SkinnedMesh { inverse_bindposes, joints }
        });
        commands.entity(entity).insert(skinned.clone());
    }
}

#[derive(Component)]
pub(crate) struct Unmirrored(Handle<Mesh>);

/// Bevy culls by winding alone, so a mirrored skinned section draws a copy with every triangle turned.
pub(crate) fn mirrored_winding(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut sections: Query<(Entity, &GlobalTransform, &mut Mesh3d, Option<&Unmirrored>), (With<SkinnedMesh>, Changed<GlobalTransform>)>,
) {
    for (entity, placed, mut mesh, unmirrored) in &mut sections {
        match (placed.affine().matrix3.determinant() < 0.0, unmirrored) {
            (true, None) => {
                let Some(turned) = meshes.get(&mesh.0).cloned().and_then(|copy| copy.with_inverted_winding().ok()) else { continue };
                let original = std::mem::replace(&mut mesh.0, meshes.add(turned));
                commands.entity(entity).try_insert(Unmirrored(original));
            }
            (false, Some(Unmirrored(original))) => {
                mesh.0 = original.clone();
                commands.entity(entity).try_remove::<Unmirrored>();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::asset::RenderAssetUsages;
    use bevy::mesh::{Indices, PrimitiveTopology};

    #[test]
    fn a_mirrored_skinned_section_draws_its_triangles_turned_until_unmirrored() {
        let mut app = App::new();
        app.insert_resource(Assets::<Mesh>::default()).add_systems(Update, mirrored_winding);
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default());
        mesh.insert_indices(Indices::U16(vec![0, 1, 2]));
        let original = app.world_mut().resource_mut::<Assets<Mesh>>().add(mesh);
        let placed = GlobalTransform::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        let section = app.world_mut().spawn((Mesh3d(original.clone()), SkinnedMesh::default(), placed)).id();
        app.update();
        let drawn = app.world().get::<Mesh3d>(section).map(|mesh| mesh.0.clone());
        let turned = drawn.and_then(|drawn| app.world().resource::<Assets<Mesh>>().get(&drawn)?.indices().map(|indices| indices.iter().collect::<Vec<_>>()));
        assert_eq!(turned, Some(vec![0, 2, 1]));
        app.world_mut().entity_mut(section).insert(GlobalTransform::IDENTITY);
        app.update();
        assert_eq!(app.world().get::<Mesh3d>(section).map(|mesh| mesh.0.clone()), Some(original));
    }
}
