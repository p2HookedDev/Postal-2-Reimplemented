use std::sync::Arc;
use p2_assets::{SKELETAL_MESH_CLASS, VERT_MESH_CLASS, read_skeletal_mesh, read_vert_mesh};
use p2_package::{Loader, PackageId};
use crate::{LoaderRef, NameId, ObjectId, ObjectStore, Vm};
use crate::bones::MESH_ANIMATION;
use super::{MeshKind, Sequence};
use crate::classes;

impl<L: LoaderRef> Vm<L> {
    pub(super) fn find_sequence_with<T>(&mut self, actor: ObjectId, name: NameId, read: impl Fn(&Sequence) -> T) -> Option<(usize, T)> {
        let instance = self.instance_mut(actor)?;
        let (mesh, unlinked, kind) = (instance.mesh, instance.linked.is_empty(), instance.kind);
        let default = match kind {
            _ if !unlinked => None,
            MeshKind::Vertex => Some(mesh),
            MeshKind::Skeletal => self.default_anim(mesh),
        };
        if let Some(default) = default {
            let instance = self.instance_mut(actor)?;
            instance.linked.push(default);
            instance.rates.clear();
        }
        let count = self.media.anims.instances.get(actor)?.linked.len();
        (0..count).find_map(|index| {
            let animation = *self.media.anims.instances.get(actor)?.linked.get(index)?;
            let sequences = self.sequences(animation)?;
            sequences.iter().find(|s| s.name == name).map(|s| (index, read(s)))
        })
    }

    pub(crate) fn sequence_index(&mut self, animation: ObjectId, name: NameId) -> Option<usize> {
        self.sequences(animation)?.iter().position(|s| s.name == name)
    }

    pub(super) fn sequences(&mut self, animation: ObjectId) -> Option<Arc<[Sequence]>> {
        if let Some(cached) = self.media.anims.sequences.get(&animation) {
            return cached.clone();
        }
        let phase = self.profile_start();
        let (loader, path) = (self.loader.clone(), self.store.object(animation).path.clone());
        let read = loader
            .loaded_export_by_path_of_class(&path, MESH_ANIMATION)
            .and_then(|(id, export)| {
                let loaded = loader.package(id);
                let pkg = &loaded.package;
                let entry = pkg.exports.get(export)?;
                if !pkg.object_name(entry.class_index).is_some_and(|c| c.eq_ignore_ascii_case(MESH_ANIMATION)) {
                    return None;
                }
                let animation = self.mesh_animation_at(id, export)?;
                let sequences: Arc<[Sequence]> = animation
                    .sequences
                    .iter()
                    .map(|s| {
                        let notifies = s.notifies.iter().map(|n| (n.time, n.object));
                        self.sequence_of(id, s.name, &s.groups, (s.num_frames as f32, s.rate), notifies)
                    })
                    .collect();
                Some(sequences)
            })
            .or_else(|| {
                let (id, export) = loader.loaded_export_by_path_of_class(&path, VERT_MESH_CLASS)?;
                let loaded = loader.package(id);
                let mesh = read_vert_mesh(&loaded.package, &loaded.data, loaded.package.exports.get(export)?).ok()?;
                let sequences: Arc<[Sequence]> = mesh
                    .sequences
                    .iter()
                    .map(|s| self.sequence_of(id, s.name, &s.groups, (s.num_frames as f32, s.rate), s.notifies.iter().copied()))
                    .collect();
                Some(sequences)
            });
        self.media.anims.sequences.insert(animation, read.clone());
        self.profile_phase("load: mesh animation sequences", phase);
        read
    }

    fn sequence_of(&mut self, id: PackageId, name: usize, groups: &[usize], (frames, rate): (f32, f32), notifies: impl Iterator<Item = (f32, i32)>) -> Sequence {
        let loader = self.loader.clone();
        let loaded = loader.package(id);
        let pkg = &loaded.package;
        let notifies: Vec<_> = notifies.map(|(time, object)| (time, loader.resolve_loaded(id, object).and_then(|found| Some((found.package, found.export?))))).collect();
        Sequence {
            name: self.intern(pkg.name(name)),
            groups: groups.iter().map(|&g| self.intern(pkg.name(g))).collect(),
            frames,
            rate,
            has_notifies: !notifies.is_empty(),
            notifies,
        }
    }

    pub(super) fn default_anim(&mut self, mesh: ObjectId) -> Option<ObjectId> {
        if let Some(&cached) = self.media.anims.default_anims.get(&mesh) {
            return cached;
        }
        let phase = self.profile_start();
        let (loader, path) = (self.loader.clone(), self.store.object(mesh).path.clone());
        let found = loader.loaded_export_by_path_of_class(&path, SKELETAL_MESH_CLASS).and_then(|(id, export)| {
            let loaded = loader.package(id);
            let entry = loaded.package.exports.get(export)?;
            let skeletal = read_skeletal_mesh(&loaded.package, &loaded.data, entry).ok()?;
            self.object_ref(&loaded.package, id, skeletal.default_animation)
        });
        self.media.anims.default_anims.insert(mesh, found);
        self.profile_phase("load: skeletal mesh default anim", phase);
        found
    }

    pub(crate) fn skeletal_mesh(&self, actor: ObjectId) -> Option<ObjectId> {
        self.animated_mesh(actor).filter(|&(_, kind)| kind == MeshKind::Skeletal).map(|(mesh, _)| mesh)
    }

    pub fn vertex_mesh(&self, actor: ObjectId) -> Option<ObjectId> {
        self.animated_mesh(actor).filter(|&(_, kind)| kind == MeshKind::Vertex).map(|(mesh, _)| mesh)
    }

    pub(crate) fn animated_mesh(&self, actor: ObjectId) -> Option<(ObjectId, MeshKind)> {
        let mesh = self.store.read_or(actor, classes::Actor::Mesh, None)?;
        let kind = self.media.anims.mesh_kinds.get(&mesh).copied().unwrap_or_else(|| mesh_kind(&self.store, &self.loader, mesh));
        Some((mesh, kind?))
    }

    pub(super) fn animated_mesh_kept(&mut self, actor: ObjectId) -> Option<(ObjectId, MeshKind)> {
        let mesh = self.store.read_or(actor, classes::Actor::Mesh, None)?;
        let kind = *self.media.anims.mesh_kinds.entry(mesh).or_insert_with(|| mesh_kind(&self.store, &self.loader, mesh));
        Some((mesh, kind?))
    }

    pub(crate) fn has_animation(&self, actor: ObjectId) -> bool {
        self.media.anims.instances.get(actor).is_some()
    }
}

fn mesh_kind(store: &ObjectStore, loader: &Loader, mesh: ObjectId) -> Option<MeshKind> {
    let object = store.object(mesh);
    let class = store.name(object.class_name);
    let general = ["Mesh", "LodMesh", "Primitive"].iter().any(|c| class.eq_ignore_ascii_case(c));
    [MeshKind::Skeletal, MeshKind::Vertex].into_iter().find(|kind| {
        class.eq_ignore_ascii_case(kind.class()) || (general && loader.loaded_export_by_path_of_class(&object.path, kind.class()).is_some())
    })
}
