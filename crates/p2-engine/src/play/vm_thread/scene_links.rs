use super::*;
use p2_render::world::scene::{SkyPlace, WarpLink};
use p2_vm::classes;

impl Simulation {
    /// Retail's renderer reads the warp links and each zone's sky every frame, so a script may relink them at any time.
    pub(super) fn read_scene_links(&mut self, frame: &mut VmFrame) {
        if let Some(links) = changed(&mut self.warp_links_sent, warp_links(&self.vm, &self.warps)) {
            frame.kept.warp_links = Some(links);
        }
        if let Some(place) = self.sky_place().and_then(|place| changed(&mut self.sky_sent, Some(place))).flatten() {
            frame.kept.sky_place = Some(place);
        }
    }

    fn sky_place(&self) -> Option<SkyPlace> {
        let vm = &self.vm;
        let zone = usize::from(vm.zone_number(self.view?.location));
        let sky_of = |zone: Option<ObjectId>| zone.and_then(|zone| vm.store.read_or(zone, classes::ZoneInfo::SkyZone, None));
        let sky = sky_of(self.zone_actors.get(zone).copied().flatten()).or_else(|| sky_of(vm.level())).or(self.sky_fallback)?;
        let (location, rotation) = location_rotation(vm, sky);
        Some(SkyPlace {
            zone: vm.zone_number(location),
            position: Vec3::from(to_bevy(location)),
            rotation: p2_bevy_assets::unreal_to_bevy(p2_bevy_assets::rotator_matrix(rotation)).rotation,
        })
    }
}

fn warp_links(vm: &Vm<Arc<Loader>>, warps: &[ObjectId]) -> Vec<WarpLink> {
    warps
        .iter()
        .filter_map(|&this| {
            let other = vm.store.read_or(this, classes::WarpZoneInfo::OtherSideActor, None)?;
            let far_zone = u8::try_from(vm.store.read_or(other, classes::WarpZoneInfo::iWarpZone, 0)).ok()?;
            Some(WarpLink { zone: vm.zone_number(vm.store.location(this)), this_side: crate::actors::warp_coords(vm, this), other_side: crate::actors::warp_coords(vm, other), far_zone })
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
