use super::*;
use p2_render::world::scene::{SkyPlace, WarpLink};
use p2_unreal::classes;

impl SceneReads {
    pub(super) fn new(vm: &Vm<Arc<Loader>>) -> Self {
        Self {
            zone_fogs_sent: Vec::new(),
            warps: vm.actors().filter(|&actor| vm.store.is_a(actor, Kind::WarpZoneInfo) && !vm.store.is_deleted(actor)).collect(),
            warp_links_sent: Vec::new(),
            sky_fallback: vm.actors().find(|&actor| vm.store.is_a(actor, Kind::SkyZoneInfo) && !vm.store.is_deleted(actor)),
            sky_sent: None,
            switches: vm
                .object_ids()
                .filter(|&object| vm.store.is_a(object, Kind::MaterialSwitch))
                .map(|object| (object, vm.store.object(object).class.map(|_| vm.store.read_or(object, classes::Modifier::Material, None))))
                .collect(),
        }
    }

    /// Retail reads the warp links and each zone's sky every frame, so a script may relink them at any time.
    pub(super) fn read_scene_links(&mut self, vm: &Vm<Arc<Loader>>, view: Option<p2_unreal::PlayerView>, frame: &mut VmFrame) {
        if let Some(links) = changed(&mut self.warp_links_sent, warp_links(vm, &self.warps)) {
            frame.scene.warp_links = Some(links);
        }
        if let Some(place) = self.sky_place(vm, view).and_then(|place| changed(&mut self.sky_sent, Some(place))).flatten() {
            frame.scene.sky_place = Some(place);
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

    pub(super) fn pass_switches(&mut self, vm: &Vm<Arc<Loader>>, new: &[ObjectId], frame: &mut VmFrame) {
        self.switches.extend(new.iter().filter(|&&object| vm.store.is_a(object, Kind::MaterialSwitch)).map(|&object| (object, None)));
        for (switch, last) in &mut self.switches {
            if vm.store.object(*switch).class.is_none() {
                continue;
            }
            let now = vm.store.read_or(*switch, classes::Modifier::Material, None);
            if *last != Some(now) {
                *last = Some(now);
                frame.scene.material_switches.push((vm.store.object(*switch).path.clone(), now.map(|material| vm.store.object(material).path.clone())));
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
mod tests {
    use super::*;

    #[test]
    fn a_value_goes_out_again_only_once_it_changes() {
        let mut sent = None;
        assert_eq!(changed(&mut sent, Some(3)), Some(Some(3)));
        assert_eq!(changed(&mut sent, Some(3)), None);
        assert_eq!(changed(&mut sent, Some(5)), Some(Some(5)));
        let mut links = Vec::new();
        assert_eq!(changed(&mut links, vec![1u8]), Some(vec![1]));
        assert_eq!(changed(&mut links, vec![1u8]), None);
        assert_eq!(changed(&mut links, Vec::new()), Some(Vec::new()));
    }
}
