use super::*;

type AnimationSet = (i32, Arc<MeshAnimation>);
pub(in crate::map) type AnimationPackages = HashMap<PackageId, Arc<[AnimationSet]>>;

#[derive(Default)]
pub(in crate::map) struct AnimationReads {
    pub(in crate::map) shared: Arc<AnimationPackages>,
    pub(in crate::map) new: AnimationPackages,
}

#[derive(Clone, Default)]
pub(crate) struct VmAnimations(Option<(Arc<Loader>, p2_unreal::MeshAnimations)>);

fn package_animations(pkg: &Package, data: &[u8], vm: Option<(PackageId, &p2_unreal::MeshAnimations)>) -> Arc<[AnimationSet]> {
    MeshAnimation::exports(pkg)
        .filter_map(|(export, entry)| {
            let animation = match vm.and_then(|(id, read)| read.get(id, export)) {
                Some(read) => read?,
                None => Arc::new(read_mesh_animation(pkg, data, entry).ok()?),
            };
            Some((export_reference(export), animation))
        })
        .collect()
}

impl VmAnimations {
    pub(super) fn of(vm: &Vm<Arc<Loader>>, loader: &Arc<Loader>) -> Self {
        Self(Some((Arc::clone(loader), vm.mesh_animations())))
    }

    pub(crate) fn animate(
        &self,
        cache: &mut AnimationReads,
        game: &Game,
        mesh_id: PackageId,
        handles: Vec<Handle<Mesh>>,
        mesh: &Arc<SkeletalMesh>,
        prefer: &[&str],
    ) -> AnimatedMesh {
        let (pkg, data) = game.data(mesh_id);
        let animations = cache.shared.get(&mesh_id).unwrap_or_else(|| {
            cache.new.entry(mesh_id).or_insert_with(|| {
                let vm = self.0.as_ref().and_then(|(loader, read)| Some((loader.loaded_id(game.package_name(mesh_id))?, read)));
                package_animations(pkg, data, vm)
            })
        });
        bind_mesh(pkg, animations, handles, mesh, prefer)
    }
}

pub fn preview_mesh(
    pkg: &Package,
    data: &[u8],
    handles: Vec<Handle<Mesh>>,
    mesh: &Arc<SkeletalMesh>,
    prefer: &[&str],
) -> Option<(AnimatedMesh, String)> {
    let item = bind_mesh(pkg, &package_animations(pkg, data, None), handles, mesh, prefer);
    let name = pkg.name(item.animation.sequences.get(item.sequence)?.name).to_owned();
    Some((item, name))
}

pub(super) fn bind_mesh(
    pkg: &Package,
    animations: &[AnimationSet],
    handles: Vec<Handle<Mesh>>,
    mesh: &Arc<SkeletalMesh>,
    prefer: &[&str],
) -> AnimatedMesh {
    let usable = animations.iter().filter(|(_, a)| !a.sequences.is_empty());
    let selected = usable.clone().find(|(reference, _)| *reference == mesh.default_animation).or_else(|| {
        let bone_names: HashSet<String> = mesh.bones.iter().map(|b| pkg.name(b.name).to_ascii_lowercase()).collect();
        usable
            .map(|pair| (pair, pair.1.bones.iter().filter(|b| bone_names.contains(&pkg.name(b.name).to_ascii_lowercase())).count()))
            .max_by_key(|(_, matches)| *matches)
            .filter(|(_, matches)| *matches > 0)
            .map(|(pair, _)| pair)
    });
    // The VM can link an external animation after placement. Keep its joints even without a local clip.
    let animation = match selected {
        Some((_, animation)) => Arc::clone(animation),
        None => Arc::new(MeshAnimation { version: 0, bones: Vec::new(), sequences: Vec::new() }),
    };
    let named = |part: &str| animation.sequences.iter().position(|s| pkg.name(s.name).to_ascii_lowercase().contains(part));
    let sequence = prefer.iter().find_map(|part| named(part)).unwrap_or(0);
    AnimatedMesh::new(
        handles,
        Arc::clone(mesh),
        Arc::clone(&animation),
        sequence,
        |i| pkg.name(mesh.bones[i].name).to_owned(),
        |i| pkg.name(animation.bones[i].name).to_owned(),
    )
    .with_aliases(|n| pkg.name(n).to_owned())
}
