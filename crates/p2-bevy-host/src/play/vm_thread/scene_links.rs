use super::*;
use p2_assets::EDrawType;
use p2_render::world::scene::{SkyPlace, WarpLink};
use p2_unreal::{ViewScene, classes};

impl SceneReads {
    pub(super) fn new(vm: &Vm<Arc<Loader>>) -> Self {
        Self {
            zone_fogs_sent: Vec::new(),
            warps: vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::WarpZoneInfo) && !vm.store.is_deleted(actor)).collect(),
            warp_links_sent: Vec::new(),
            antiportals: vm.actors().filter(|&actor| vm.draw_type_of(actor) == Some(EDrawType::AntiPortal) && !vm.store.is_deleted(actor)).collect(),
            sky_fallback: vm.actors().find(|&actor| vm.store.is_a(actor, Kind::SkyZoneInfo) && !vm.store.is_deleted(actor)),
            sky_sent: None,
            switches: FxHashMap::default(),
        }
    }

    pub(super) fn read_scene_links(&mut self, vm: &Vm<Arc<Loader>>, view: Option<p2_unreal::PlayerView>, frame: &mut VmFrame) {
        if let Some(links) = changed(&mut self.warp_links_sent, warp_links(vm, &self.warps)) {
            frame.scene.warp_links = Some(links);
        }
        if let Some(place) = self.sky_place(vm, view).and_then(|place| changed(&mut self.sky_sent, Some(place))).flatten() {
            frame.scene.sky_place = Some(place);
        }
        for &actor in &self.antiportals {
            let gone = vm.store.is_deleted(actor) || vm.draw_type_of(actor) != Some(EDrawType::AntiPortal);
            let filtered = |scene| gone || vm.filtered_from_view(actor, view.as_ref(), scene, &[]);
            if filtered(ViewScene::Main) {
                frame.scene.filtered_antiportals.main.push(actor);
            }
            if filtered(ViewScene::Child) {
                frame.scene.filtered_antiportals.child.push(actor);
            }
        }
    }

    fn sky_place(&self, vm: &Vm<Arc<Loader>>, view: Option<p2_unreal::PlayerView>) -> Option<SkyPlace> {
        let zone = vm.zone_at(view?.location);
        let sky_of = |zone: Option<ObjectId>| zone.and_then(|zone| vm.store.read_or(zone, classes::ZoneInfo::SkyZone, None));
        let sky = sky_of(zone).or_else(|| sky_of(vm.level())).or(self.sky_fallback)?;
        let (location, rotation) = location_rotation(vm, sky);
        Some(SkyPlace {
            zone: vm.zone_number_of(sky),
            position: Vec3::from(to_bevy(location)),
            rotation: p2_bevy_assets::unreal_to_bevy(p2_bevy_assets::rotator_matrix(rotation)).rotation,
        })
    }

    pub(super) fn read_zone_fogs(&mut self, vm: &Vm<Arc<Loader>>, frame: &mut VmFrame) {
        let fog_of = |actor: Option<ObjectId>| actor.and_then(|actor| crate::actors::zone_fog(vm, actor));
        if !vm.zone_actors().map(fog_of).eq(self.zone_fogs_sent.iter().copied()) {
            self.zone_fogs_sent = vm.zone_actors().map(fog_of).collect();
            frame.scene.zone_fogs = Some(self.zone_fogs_sent.clone());
        }
    }

    pub(super) fn pass_switches(&mut self, vm: &Vm<Arc<Loader>>, frame: &mut VmFrame) {
        for switch in vm.material_switches() {
            let now = vm.store.read_or(switch, classes::Modifier::Material, None);
            if self.switches.insert(switch, now) != Some(now) {
                frame.scene.material_switches.push((vm.store.object(switch).path.clone(), now.map(|material| vm.store.object(material).path.clone())));
            }
        }
    }
}

fn warp_links(vm: &Vm<Arc<Loader>>, warps: &[ObjectId]) -> Vec<WarpLink> {
    warps
        .iter()
        .filter_map(|&this| {
            let other = vm.store.read_or(this, classes::WarpZoneInfo::OtherSideActor, None)?;
            let far_zone = u8::try_from(vm.store.read_or(other, classes::WarpZoneInfo::iWarpZone, 0)).ok()?;
            Some(WarpLink { zone: vm.zone_number_of(this), this_side: crate::actors::warp_coords(vm, this), other_side: crate::actors::warp_coords(vm, other), far_zone })
        })
        .collect()
}

fn changed<T: PartialEq + Clone>(sent: &mut T, now: T) -> Option<T> {
    (*sent != now).then(|| {
        *sent = now;
        sent.clone()
    })
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/play/vm_thread/scene_links.rs"]
mod tests;
