// Adapted from engine/nvforever/src/mesh_asset_sync.rs, NVForever (GPL-3.0-or-later).
use bevy::app::{App, Plugin, PostUpdate};
use bevy::asset::{AssetApp, AssetEvent, AssetEventSystems, AssetId};
use bevy::ecs::change_detection::DetectChangesMut;
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::ecs::prelude::{Changed, Entity, IntoScheduleConfigs, Local, MessageReader, ParamSet, Query, RemovedComponents};
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::mesh::{Mesh, Mesh3d, mark_2d_meshes_as_changed_if_their_assets_changed, mark_3d_meshes_as_changed_if_their_assets_changed};
use rustc_hash::FxHashMap;

/// Replaces `MeshPlugin`: Bevy re-walks every `Mesh3d` on any mesh change, which particles cause every frame.
pub struct MeshIndexPlugin;

impl Plugin for MeshIndexPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<Mesh>().init_asset::<SkinnedMeshInverseBindposes>().register_asset_reflect::<Mesh>().add_systems(
            PostUpdate,
            (
                mark_2d_meshes_as_changed_if_their_assets_changed,
                mark_users_of_changed_meshes.before(mark_3d_meshes_as_changed_if_their_assets_changed),
                mark_3d_meshes_as_changed_if_their_assets_changed.run_if(|| false),
            )
                .after(AssetEventSystems),
        );
    }
}

#[derive(Default)]
struct MeshIndex {
    mesh_of: EntityHashMap<AssetId<Mesh>>,
    users: FxHashMap<AssetId<Mesh>, EntityHashSet>,
}

impl MeshIndex {
    fn link(&mut self, entity: Entity, mesh: AssetId<Mesh>) {
        let old = self.mesh_of.insert(entity, mesh);
        if old == Some(mesh) {
            return;
        }
        if let Some(old) = old {
            self.drop_user(old, entity);
        }
        self.users.entry(mesh).or_default().insert(entity);
    }

    fn unlink(&mut self, entity: Entity) {
        if let Some(mesh) = self.mesh_of.remove(&entity) {
            self.drop_user(mesh, entity);
        }
    }

    fn drop_user(&mut self, mesh: AssetId<Mesh>, entity: Entity) {
        let Some(users) = self.users.get_mut(&mesh) else { return };
        users.remove(&entity);
        if users.is_empty() {
            self.users.remove(&mesh);
        }
    }
}

fn mark_users_of_changed_meshes(
    mut meshes: ParamSet<(Query<(Entity, &Mesh3d), Changed<Mesh3d>>, Query<&mut Mesh3d>)>,
    mut removed: RemovedComponents<Mesh3d>,
    mut events: MessageReader<AssetEvent<Mesh>>,
    mut index: Local<MeshIndex>,
) {
    for entity in removed.read() {
        index.unlink(entity);
    }
    for (entity, mesh) in &meshes.p0() {
        index.link(entity, mesh.0.id());
    }
    let mut users = meshes.p1();
    for event in events.read() {
        let AssetEvent::Modified { id } = event else { continue };
        let Some(entities) = index.users.get(id) else { continue };
        for &entity in entities.iter() {
            if let Ok(mut mesh) = users.get_mut(entity) {
                mesh.set_changed();
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-render/gpu/mesh_index.rs"]
mod tests;
