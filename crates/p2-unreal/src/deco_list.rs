use p2_math::{Rotator, Vector};
use crate::{Encroachment, Error, LoaderRef, ObjectId, Value, Vm};
use crate::classes;

const FLOOR_TRACE: f32 = 524_288.0;

impl<L: LoaderRef> Vm<L> {
    pub(crate) fn spawn_deco_list(&mut self, volume: ObjectId) -> Result<(), Error> {
        let Some(list) = self.store.read_or(volume, classes::Volume::DecoList, None) else { return Ok(()) };
        let Some(([x0, y0, z0, x1, y1, z1], _)) = self.store.read_or(volume, classes::Actor::Brush, None).and_then(|brush| self.saved_bounds(brush, crate::bones::MODEL)) else {
            return Ok(());
        };
        let placement = self.placement(volume);
        let axes = placement.rotation.axes();
        let to_world = move |p: Vector| {
            let local = [0, 1, 2].map(|k| (p[k] - placement.pre_pivot[k]) * placement.scale[k]);
            placement.location + axes[0] * local[0] + axes[1] * local[1] + axes[2] * local[2]
        };
        let extent = (to_world(Vector::new(x1, y1, z1)) - to_world(Vector::new(x0, y0, z0))) * 0.5;
        let class = self.find_class("Engine", "DecoVolumeObject")?;
        for index in 0.. {
            let Some(Value::Struct(entry)) = self.store.element_of(list, classes::DecorationList::Decorations, index) else { break };
            let [Value::Object(mesh), count, draw_scale, align, pitch, yaw, roll] = entry.as_slice() else { continue };
            let count = in_range(self.rng.frand(), range(count));
            for _ in 0..count as i32 {
                let z = in_range(self.rng.frand(), [-extent.z, extent.z]);
                let y = in_range(self.rng.frand(), [-extent.y, extent.y]);
                let x = in_range(self.rng.frand(), [-extent.x, extent.x]);
                let placed = [Some(Value::Vector(to_world(Vector::new(x, y, z)))), Some(Value::Rotator(Rotator::default()))];
                let Some(actor) = self.spawn_actor(class, None, None, placed)? else { continue };
                self.store.set(actor, classes::Actor::StaticMesh, Value::Object(*mesh));
                if !self.drop_to_floor(actor, set(align))? {
                    self.destroy(actor)?;
                    continue;
                }
                let mut rotation = self.store.rotator_of(actor, classes::Actor::Rotation);
                for (flag, axis) in [(pitch, &mut rotation.pitch), (yaw, &mut rotation.yaw), (roll, &mut rotation.roll)] {
                    if set(flag) {
                        *axis = axis.wrapping_add(self.rng.rand());
                    }
                }
                self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
                let scale = range(draw_scale);
                if scale != [0.0, 0.0] {
                    let scale = in_range(self.rng.frand(), scale);
                    self.store.set(actor, classes::Actor::DrawScale, Value::Float(scale));
                    self.relocate(actor);
                }
            }
        }
        Ok(())
    }

    fn drop_to_floor(&mut self, actor: ObjectId, align: bool) -> Result<bool, Error> {
        let (radius, height) = self.store.collision_size(actor);
        let mut extent = Vector::new(radius, radius, height);
        if extent == Vector::ZERO
            && let Some(mesh) = self.store.read_or(actor, classes::Actor::StaticMesh, None)
            && let Some((bounds, sphere)) = self.saved_bounds(mesh, crate::bones::STATIC_MESH)
        {
            extent = Vector::new(sphere[3], sphere[3], (bounds[5] - bounds[2]) * 0.5);
        }
        let start = self.store.vector(actor, classes::Actor::Location);
        let end = start - Vector::new(0.0, 0.0, FLOOR_TRACE);
        let Some((floor, hit)) = self.first_hit(start, end, extent, Some(actor), crate::world::trace::WORLD) else { return Ok(false) };
        if floor.is_some() && floor == self.level && self.bsp_encroached(hit.location, extent) {
            return Ok(false);
        }
        self.far_move_actor(actor, hit.location, Encroachment::Checked, crate::actors::FarMove::Detach)?;
        if align {
            let mut rotation = hit.normal.rotation();
            rotation.pitch -= 16384;
            self.store.set(actor, classes::Actor::Rotation, Value::Rotator(rotation));
        }
        Ok(true)
    }

    fn saved_bounds(&self, primitive: ObjectId, class: &str) -> Option<([f32; 6], [f32; 4])> {
        let (package, export) = self.loader.loaded_export_by_path_of_class(&self.store.object(primitive).path, class)?;
        let loaded = self.loader.package(package);
        let mut r = loaded.package.native_reader(&loaded.data, &loaded.package.exports[export]).ok()?;
        let mut bounds = [0.0f32; 6];
        for value in &mut bounds {
            *value = r.f32().ok()?;
        }
        r.bytes(1).ok()?;
        let mut sphere = [0.0f32; 4];
        for value in &mut sphere {
            *value = r.f32().ok()?;
        }
        Some((bounds, sphere))
    }
}

fn range(value: &Value) -> [f32; 2] {
    match value {
        Value::Struct(members) => match members.as_slice() {
            [Value::Float(min), Value::Float(max)] => [*min, *max],
            _ => [0.0, 0.0],
        },
        _ => [0.0, 0.0],
    }
}

fn in_range(frand: f32, [min, max]: [f32; 2]) -> f32 {
    frand * (min - max) + max
}

fn set(flag: &Value) -> bool {
    matches!(flag, Value::Int(value) if *value != 0)
}
