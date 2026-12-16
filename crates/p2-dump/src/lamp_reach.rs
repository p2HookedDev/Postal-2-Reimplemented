use std::collections::HashMap;
use std::io::Write;

use p2_assets::{LightBitmap, LightMap, Model, ModelPolygon, StaticMesh, poly_flags, read_static_mesh};
use p2_collision::{MeshCollision, MeshSet, TriangleTree};
use p2_math::{Bounds, Rotator, Vector};
use p2_package::{Loader, Package, PackageId};
use p2_render_cpu::{LightEffect, LightType, MeshLight};
use p2_script::{ObjectProperties, Objects, Source};

const DRAW_STATIC_MESH: u8 = 8;
const RAY_REACH: f32 = 20_000.0;
const LIFT: f32 = 2.0;
const END_SLACK: f32 = 0.5;
const ON_PLANE: f32 = 1.0;
const NEAR_LINE: f32 = 160.0;
const MOST_NEAR: usize = 8;
const UNNAMED_CLASSES: [&str; 2] = ["PathNode", "PlayerStart"];

struct MeshActor {
    name: String,
    mesh: String,
    fixed: bool,
    shadow_cast: bool,
}

struct Placed {
    class: String,
    name: String,
    at: Vector,
}

struct Lamp {
    reference: i32,
    light: MeshLight,
    zones: Vec<u8>,
    lamp: bool,
}

enum Blocker {
    Polygon(usize),
    Mesh(usize),
}

enum Seen {
    Lit,
    OutOfReach,
    FacesAway,
    ZoneCut,
    Cast(f32, Blocker),
}

/// `meshes` holds the fixed actors first: `fixed_set` indexes those alone, `set` every one.
struct World<'a> {
    model: &'a Model,
    names: &'a Package,
    polygons: Vec<ModelPolygon>,
    solid: Vec<usize>,
    solid_tree: TriangleTree,
    meshes: Vec<MeshCollision>,
    actors: Vec<MeshActor>,
    set: MeshSet,
    fixed_set: MeshSet,
    placed: Vec<Placed>,
}

struct Surface<'a> {
    map: &'a LightMap,
    index: usize,
    polygons: Vec<&'a ModelPolygon>,
    normal: Vector,
}

#[derive(Default, Clone, Copy)]
struct Tally {
    both: u32,
    ours_only: u32,
    retail_only: u32,
    neither: u32,
    ours_only_span: Option<([i32; 2], [i32; 2])>,
}

fn export_name(names: &Package, index: usize) -> String {
    names.exports.get(index).map_or_else(|| "-".to_owned(), |export| names.name(export.object_name).to_owned())
}

fn placed_rotation(object: &ObjectProperties<'_>) -> Rotator {
    let [pitch, yaw, roll] = object.rotator("Rotation");
    Rotator { pitch, yaw, roll }
}

fn light_of(object: &ObjectProperties<'_>) -> MeshLight {
    MeshLight {
        location: Vector::from(object.vector("Location")),
        rotation: placed_rotation(object),
        light_type: LightType::from_byte(object.byte("LightType")),
        effect: LightEffect::from_byte(object.byte("LightEffect")),
        brightness: object.float("LightBrightness"),
        hue: object.byte("LightHue"),
        saturation: object.byte("LightSaturation"),
        radius: object.float("LightRadius"),
        cone: object.byte("LightCone"),
        dynamic: object.bool("bDynamicLight"),
        special_lit: object.bool("bSpecialLit"),
        ..MeshLight::default()
    }
}

fn placed_mesh(loader: &Loader, cache: &mut HashMap<(PackageId, usize), Option<(String, StaticMesh)>>, object: &ObjectProperties<'_>) -> Option<(String, MeshCollision)> {
    let (package, reference) = object.object("StaticMesh")?;
    let found = loader.resolve_loaded(loader.id_of(package)?, reference)?;
    let export = found.export?;
    let (name, mesh) = cache
        .entry((found.package, export))
        .or_insert_with(|| {
            let loaded = loader.package(found.package);
            let mesh = read_static_mesh(&loaded.package, &loaded.data, &loaded.package.exports[export]).ok()?;
            let materials = p2_assets::read_static_mesh_materials(&loaded.package, &loaded.data, &loaded.package.exports[export]).unwrap_or_default();
            let named: Vec<String> = materials
                .iter()
                .map(|&material| {
                    let found = loader.resolve_loaded(found.package, material).and_then(|material| Some((loader.package(material.package), material.export?)));
                    found.map_or_else(
                        || "-".to_owned(),
                        |(loaded, at)| {
                            let flags = Objects::new(loader).read(Source { package: &loaded.package, data: &loaded.data }, at).ok().map(|material| (material.bool("bMasked"), material.bool("bAlphaTexture")));
                            format!("{} {} masked/alpha {flags:?}", p2_script::class_name(&loaded.package, &loaded.package.exports[at]), export_name(&loaded.package, at))
                        },
                    )
                })
                .collect();
            Some((format!("{} [{}]", export_name(&loaded.package, export), named.join(", ")), mesh))
        })
        .as_ref()?;
    let scale = Vector::from(object.vector("DrawScale3D")) * object.float("DrawScale");
    let placed = MeshCollision::new(mesh, Vector::from(object.vector("Location")), placed_rotation(object), scale, Vector::from(object.vector("PrePivot")));
    Some((name.clone(), placed))
}

fn holds(polygon: &ModelPolygon, at: Vector) -> bool {
    let normal = Vector::from(polygon.normal);
    let corners = || polygon.positions.iter().copied().map(Vector::from);
    let (mut left, mut right) = (false, false);
    for (from, to) in corners().zip(corners().cycle().skip(1)) {
        let turn = (to - from).cross(at - from).dot(normal);
        left |= turn > 0.0;
        right |= turn < 0.0;
    }
    !(left && right)
}

fn crossing(polygon: &ModelPolygon, start: Vector, end: Vector) -> Option<f32> {
    let normal = Vector::from(polygon.normal);
    let first = Vector::from(*polygon.positions.first()?);
    let (a, b) = (normal.dot(start - first), normal.dot(end - first));
    if a * b >= 0.0 {
        return None;
    }
    let time = a / (a - b);
    holds(polygon, start.lerp(end, time)).then_some(time)
}

fn near_segment(point: Vector, start: Vector, end: Vector) -> f32 {
    let along = end - start;
    let time = ((point - start).dot(along) / along.dot(along).max(1e-6)).clamp(0.0, 1.0);
    (start + along * time - point).size()
}

impl World<'_> {
    fn first_polygon(&self, start: Vector, end: Vector) -> Option<(f32, usize)> {
        let length = (end - start).size().max(1.0);
        let mut best: Option<(f32, usize)> = None;
        self.solid_tree.along(start, end, 1.0, |slot| {
            let index = self.solid[slot];
            if let Some(time) = crossing(&self.polygons[index], start, end)
                && time * length > END_SLACK
                && (1.0 - time) * length > END_SLACK
                && best.is_none_or(|(first, _)| time < first)
            {
                best = Some((time, index));
            }
            best.map_or(1.0, |(time, _)| time)
        });
        best
    }

    fn first_fixed_mesh(&self, start: Vector, end: Vector) -> Option<(f32, usize)> {
        let length = (end - start).size().max(1.0);
        let (hit, mesh, _) = self.fixed_set.line_check_at(&self.meshes, start, end)?;
        ((1.0 - hit.time) * length > END_SLACK).then_some((hit.time, mesh))
    }

    fn seen(&self, lamp: &Lamp, point: Vector, normal: Vector) -> Seen {
        if (lamp.light.location - point).size() >= lamp.light.world_radius() {
            return Seen::OutOfReach;
        }
        if normal.dot(lamp.light.location - point) <= 0.0 {
            return Seen::FacesAway;
        }
        let zone = p2_collision::point_zone(self.model, point);
        if !(lamp.zones.is_empty() || zone == 0 || lamp.zones.contains(&zone)) {
            return Seen::ZoneCut;
        }
        let polygon = self.first_polygon(lamp.light.location, point).map(|(time, index)| (time, Blocker::Polygon(index)));
        let mesh = self.first_fixed_mesh(lamp.light.location, point).map(|(time, index)| (time, Blocker::Mesh(index)));
        match [polygon, mesh].into_iter().flatten().min_by(|a, b| a.0.total_cmp(&b.0)) {
            Some((time, blocker)) => Seen::Cast(time * (lamp.light.location - point).size(), blocker),
            None => Seen::Lit,
        }
    }

    fn polygon_text(&self, polygon: &ModelPolygon) -> String {
        format!("bsp node {} {} flags {:#x}", polygon.node, self.names.object_name(polygon.material).unwrap_or("-"), polygon.poly_flags)
    }

    fn mesh_text(&self, mesh: usize) -> String {
        let actor = &self.actors[mesh];
        format!("{} ({}){}{}", actor.name, actor.mesh, if actor.fixed { "" } else { " movable" }, if actor.shadow_cast { "" } else { " no-shadow-cast" })
    }

    fn seen_text(&self, seen: &Seen) -> String {
        match seen {
            Seen::Lit => "lit".to_owned(),
            Seen::OutOfReach => "out of reach".to_owned(),
            Seen::FacesAway => "faces away".to_owned(),
            Seen::ZoneCut => "zone cut".to_owned(),
            Seen::Cast(distance, Blocker::Polygon(index)) => format!("cast by {} at {distance:.0}", self.polygon_text(&self.polygons[*index])),
            Seen::Cast(distance, Blocker::Mesh(index)) => format!("cast by {} at {distance:.0}", self.mesh_text(*index)),
        }
    }

    fn crossed(&self, start: Vector, end: Vector) -> String {
        let length = (end - start).size();
        let polygons = self.polygons.iter().filter_map(|polygon| crossing(polygon, start, end).map(|time| (time, self.polygon_text(polygon))));
        let meshes = (0..self.meshes.len()).filter_map(|index| {
            let (hit, ..) = p2_collision::mesh_line_check_at(std::iter::once(&self.meshes[index]), start, end)?;
            Some((hit.time, self.mesh_text(index)))
        });
        let mut all: Vec<(f32, String)> = polygons.chain(meshes).filter(|(time, _)| (1.0 - time) * length > END_SLACK).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        let named: Vec<String> = all.iter().map(|(time, text)| format!("{text} at {:.0}", time * length)).collect();
        named.join(", ")
    }

    fn near_line(&self, start: Vector, end: Vector) -> String {
        let mut near: Vec<(f32, &Placed)> = self.placed.iter().map(|placed| (near_segment(placed.at, start, end), placed)).filter(|&(distance, _)| distance < NEAR_LINE).collect();
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let named: Vec<String> = near.iter().take(MOST_NEAR).map(|(distance, placed)| format!("{} {} ({distance:.0})", placed.class, placed.name)).collect();
        named.join(", ")
    }

    fn surface_hit(&self, start: Vector, end: Vector) -> Option<(Vector, Vector, Result<usize, usize>)> {
        let bsp = p2_collision::line_check_node(self.model, start, end);
        let mesh = self.set.line_check_at(&self.meshes, start, end);
        match (bsp, mesh) {
            (Some((hit, node)), mesh) if mesh.as_ref().is_none_or(|(mesh, ..)| hit.time <= mesh.time) => {
                let node = node.and_then(|node| p2_collision::coplanar_node_at(self.model, node, hit.location).or(Some(node)))?;
                Some((hit.location, hit.normal, Ok(node)))
            }
            (_, Some((hit, mesh, _))) => Some((hit.location, hit.normal, Err(mesh))),
            _ => None,
        }
    }

    fn surface(&self, node: usize, normal: Vector) -> Option<Surface<'_>> {
        let index = self.model.nodes.get(node)?.light_map?;
        let map = self.model.light_maps.get(index)?;
        let polygons = self.polygons.iter().filter(|polygon| self.model.nodes[polygon.node].light_map == Some(index)).collect();
        Some(Surface { map, index, polygons, normal })
    }
}

impl Surface<'_> {
    fn centre(&self, [x, y]: [i32; 2]) -> Vector {
        Vector::from(self.map.base) + Vector::from(self.map.axis_x) * (x as f32 + 0.5) + Vector::from(self.map.axis_y) * (y as f32 + 0.5)
    }

    fn inside(&self, at: [i32; 2]) -> Option<Vector> {
        let centre = self.centre(at);
        let on = |polygon: &&&ModelPolygon| Vector::from(polygon.normal).dot(centre - Vector::from(polygon.positions[0])).abs() < ON_PLANE && holds(polygon, centre);
        self.polygons.iter().find(on).map(|_| centre + self.normal * LIFT)
    }

    fn lumel(&self, point: Vector) -> [i32; 2] {
        let (axis_x, axis_y, offset) = (Vector::from(self.map.axis_x), Vector::from(self.map.axis_y), point - Vector::from(self.map.base));
        let (xx, xy, yy) = (axis_x.dot(axis_x), axis_x.dot(axis_y), axis_y.dot(axis_y));
        let (bx, by) = (offset.dot(axis_x), offset.dot(axis_y));
        let det = xx * yy - xy * xy;
        [((bx * yy - by * xy) / det).floor() as i32, ((xx * by - xy * bx) / det).floor() as i32]
    }

    fn bitmap(&self, reference: i32) -> Option<&LightBitmap> {
        self.map.bitmaps.iter().find(|bitmap| bitmap.light == reference)
    }

    fn lumels(&self) -> impl Iterator<Item = [i32; 2]> + '_ {
        (0..self.map.size[1]).flat_map(move |y| (0..self.map.size[0]).map(move |x| [x, y]))
    }

    fn pattern(&self, at: [i32; 2], lit: impl Fn([i32; 2], Vector) -> bool) -> String {
        let rows: Vec<String> = [-1, 0, 1]
            .iter()
            .map(|dy| {
                [-1, 0, 1]
                    .iter()
                    .map(|dx| {
                        let near = [at[0] + dx, at[1] + dy];
                        self.inside(near).map_or('.', |centre| if lit(near, centre) { '1' } else { '0' })
                    })
                    .collect()
            })
            .collect();
        format!("[{}]", rows.join("/"))
    }

    fn tally(&self, world: &World<'_>, lamp: &Lamp) -> Tally {
        let retail = self.bitmap(lamp.reference);
        let mut tally = Tally::default();
        for at in self.lumels() {
            let Some(centre) = self.inside(at) else { continue };
            let ours = matches!(world.seen(lamp, centre, self.normal), Seen::Lit);
            match (ours, retail.and_then(|bitmap| lumel_bit(bitmap, at)) == Some(true)) {
                (true, true) => tally.both += 1,
                (true, false) => {
                    tally.ours_only += 1;
                    let (low, high) = tally.ours_only_span.get_or_insert((at, at));
                    *low = [low[0].min(at[0]), low[1].min(at[1])];
                    *high = [high[0].max(at[0]), high[1].max(at[1])];
                }
                (false, true) => tally.retail_only += 1,
                (false, false) => tally.neither += 1,
            }
        }
        tally
    }
}

fn lumel_bit(bitmap: &LightBitmap, [x, y]: [i32; 2]) -> Option<bool> {
    if x < bitmap.min[0] || x > bitmap.max[0] || y < bitmap.min[1] || y > bitmap.max[1] {
        return None;
    }
    let (x, y) = ((x - bitmap.min[0]) as usize, (y - bitmap.min[1]) as usize);
    let stride = usize::try_from(bitmap.stride).ok()?;
    bitmap.bits.get(y * stride + x / 8).map(|byte| byte >> (x % 8) & 1 == 1)
}

fn light_text(light: &MeshLight) -> String {
    format!(
        "{:?}/{:?} r{:.0}={:.0} br{:.0} hs{}/{} cone{}{}{}",
        light.light_type,
        light.effect,
        light.radius,
        light.world_radius(),
        light.brightness,
        light.hue,
        light.saturation,
        light.cone,
        if light.dynamic { " dynamic" } else { "" },
        if light.special_lit { " special-lit" } else { "" }
    )
}

fn falloff(light: &MeshLight, point: Vector) -> f32 {
    let to = point - light.location;
    let x = (to.size() / light.world_radius()).min(1.0);
    let radial = 1.0 - x * x * (3.0 - 2.0 * x);
    let cone = if matches!(light.effect, LightEffect::StaticSpot | LightEffect::Spotlight) {
        let cos = light.cone_sine();
        let share = ((light.rotation.vector().dot(to.safe_normal()) - cos) / (1.0 - cos).max(1e-4)).clamp(0.0, 1.0);
        share * share
    } else {
        1.0
    };
    radial * cone * light.color(1.0).iter().sum::<f32>()
}

fn verdict(listed: bool, tally: Tally) -> &'static str {
    let inside = tally.both + tally.ours_only + tally.retail_only + tally.neither;
    let many = |count: u32| count > 4.max(inside / 20);
    match (listed, tally) {
        (false, Tally { ours_only: 1.., .. }) => "  UNLISTED",
        (true, Tally { ours_only, .. }) if many(ours_only) => "  LEAK",
        (true, Tally { retail_only, .. }) if many(retail_only) => "  MISS",
        _ => "",
    }
}

fn lamp_rows(world: &World<'_>, lamp: &Lamp, point: Vector, normal: Vector, surface: Option<(&Surface<'_>, Tally)>, out: &mut impl Write) -> std::io::Result<()> {
    let light = &lamp.light;
    let distance = (light.location - point).size();
    let seen = world.seen(lamp, point, normal);
    let bsp = p2_collision::line_check(world.model, light.location, point).filter(|hit| (1.0 - hit.time) * distance > END_SLACK);
    write!(
        out,
        "  #{} {} d{distance:.0} zone {} {} fall {:.2} | point: ours {} | bsp solid {}",
        lamp.reference,
        light_text(light),
        p2_collision::point_zone(world.model, light.location),
        if lamp.lamp { "lamp" } else { "not a lamp" },
        falloff(light, point),
        world.seen_text(&seen),
        bsp.map_or_else(|| "clear".to_owned(), |hit| format!("at {:.0}", hit.time * distance)),
    )?;
    let Some((surface, tally)) = surface else { return writeln!(out) };
    let at = surface.lumel(point - normal * LIFT);
    let retail = surface.bitmap(lamp.reference);
    let ours = surface.pattern(at, |_, centre| matches!(world.seen(lamp, centre, normal), Seen::Lit));
    let theirs = retail.map_or_else(|| "unlisted".to_owned(), |bitmap| surface.pattern(at, |near, _| lumel_bit(bitmap, near) == Some(true)));
    let verdict = verdict(retail.is_some(), tally);
    writeln!(
        out,
        " | lumels ours {ours} retail {theirs} | surface: both lit {}, ours only {}, retail only {}, both dark {}{verdict}",
        tally.both, tally.ours_only, tally.retail_only, tally.neither
    )?;
    if let Some((low, high)) = tally.ours_only_span.filter(|_| !verdict.is_empty()) {
        let (a, b) = (surface.centre(low), surface.centre(high));
        writeln!(out, "    ours only within lumels {low:?}..{high:?}, {:.0} {:.0} {:.0} .. {:.0} {:.0} {:.0}", a.x, a.y, a.z, b.x, b.y, b.z)?;
    }
    if !verdict.is_empty() && matches!(seen, Seen::Lit) {
        writeln!(out, "    near its line: {}", world.near_line(light.location, point))?;
        writeln!(out, "    its line crosses: {}", world.crossed(light.location, point))?;
    }
    Ok(())
}

fn ray_end(numbers: &[f32]) -> Option<(Vector, Vector)> {
    let &[ex, ey, ez, fx, fy, fz, fov, width, height, px, py] = numbers.get(..11)? else { return None };
    let (eye, forward) = (Vector::new(ex, ey, ez), Vector::new(fx, fy, fz).safe_normal());
    let right = Vector::new(-forward.y, forward.x, 0.0).safe_normal();
    let up = right.cross(forward) * -1.0;
    let half = (fov.to_radians() / 2.0).tan();
    let across = |pixel: f32, size: f32| (pixel + 0.5 - size / 2.0) / (width / 2.0) * half;
    let direction = (forward + right * across(px, width) - up * across(py, height)).safe_normal();
    Some((eye, eye + direction * RAY_REACH))
}

fn read_world<'a>(loader: &'a Loader, pkg: &'a Package, data: &'a [u8], model: &'a Model) -> anyhow::Result<(World<'a>, Vec<Lamp>)> {
    let mut objects = Objects::new(loader);
    let src = Source { package: pkg, data };
    let (mut lights, mut meshes, mut placed, mut cache) = (Vec::new(), Vec::new(), Vec::new(), HashMap::new());
    for (index, export) in pkg.exports.iter().enumerate() {
        let Ok(object) = objects.read(src, index) else { continue };
        if object.byte("LightType") != 0 {
            let light = light_of(&object);
            let lamp = !light.dynamic && !light.special_lit && light.effect != LightEffect::Sunlight && light.color(1.0).iter().sum::<f32>() > 0.0;
            let zones = p2_collision::light_zones(model, light.location, light.world_radius());
            lights.push(Lamp { reference: i32::try_from(index + 1)?, light, zones, lamp });
            continue;
        }
        let class = p2_script::class_name(pkg, export);
        if object.get("Location", 0).is_some() && !UNNAMED_CLASSES.contains(&class) {
            placed.push(Placed { class: class.to_owned(), name: export_name(pkg, index), at: Vector::from(object.vector("Location")) });
        }
        if object.byte("DrawType") == DRAW_STATIC_MESH
            && !(object.bool("bHidden") && object.bool("bStatic"))
            && let Some((mesh, collision)) = placed_mesh(loader, &mut cache, &object)
        {
            meshes.push((collision, MeshActor { name: export_name(pkg, index), mesh, fixed: object.bool("bStatic"), shadow_cast: object.bool("bShadowCast") }));
        }
    }
    meshes.sort_by_key(|(_, actor)| !actor.fixed);
    let fixed = meshes.iter().filter(|(_, actor)| actor.fixed).count();
    let (meshes, actors): (Vec<_>, Vec<_>) = meshes.into_iter().unzip();
    let polygons = model.polygons();
    let solid: Vec<usize> = (0..polygons.len()).filter(|&index| polygons[index].poly_flags & poly_flags::OPEN == 0).collect();
    let boxes: Vec<[[f32; 3]; 2]> = solid
        .iter()
        .map(|&index| {
            let Bounds { min, max } = Bounds::from_points(polygons[index].positions.iter().copied().map(Vector::from));
            [min.into(), max.into()]
        })
        .collect();
    let (set, fixed_set) = (MeshSet::new(&meshes), MeshSet::new(&meshes[..fixed]));
    let world = World { model, names: pkg, polygons, solid, solid_tree: TriangleTree::new(&boxes), meshes, actors, set, fixed_set, placed };
    Ok((world, lights))
}

pub(crate) fn lamps_at(loader: &Loader, map: PackageId, lines: impl Iterator<Item = std::io::Result<Vec<f32>>>, out: &mut impl Write) -> anyhow::Result<()> {
    let loaded = loader.package(map);
    let (pkg, data) = (&loaded.package, &loaded.data[..]);
    let model = crate::level_model(pkg, data)?;
    let (world, lamps) = read_world(loader, pkg, data, &model)?;
    let fixed = world.actors.iter().filter(|actor| actor.fixed);
    let (fixed_count, casting) = (fixed.clone().count(), fixed.filter(|actor| actor.shadow_cast).count());
    writeln!(out, "{} lights, {} static mesh actors ({fixed_count} fixed, {casting} of them bShadowCast), {} BSP polygons ({} cast)", lamps.len(), world.actors.len(), world.polygons.len(), world.solid.len())?;
    let permeated = model.leaves.iter().filter(|leaf| leaf.permeating >= 0).count();
    writeln!(out, "model lights list {} entries; {} of {} leaves name a permeating list", model.lights.len(), permeated, model.leaves.len())?;
    let mut tallies: HashMap<(usize, i32), Tally> = HashMap::new();
    for numbers in lines {
        let numbers = numbers?;
        let Some((start, end)) = ray_end(&numbers) else { continue };
        let Some((hit, normal, on)) = world.surface_hit(start, end) else {
            writeln!(out, "\npixel {numbers:?}: the ray hits nothing")?;
            continue;
        };
        let normal = if normal.dot(end - start) > 0.0 { normal * -1.0 } else { normal };
        let point = hit + normal * LIFT;
        let surface = on.ok().and_then(|node| world.surface(node, normal));
        let on_text = match on {
            Err(mesh) => world.mesh_text(mesh),
            Ok(node) => world.polygons.iter().find(|polygon| polygon.node == node).map_or_else(|| format!("bsp node {node}"), |polygon| world.polygon_text(polygon)),
        };
        let zone = p2_collision::point_zone(world.model, point);
        if numbers.len() > 11 {
            let seen: Vec<String> = (lamps.iter().filter(|lamp| lamp.lamp && falloff(&lamp.light, point) > 0.0))
                .filter_map(|lamp| match world.seen(lamp, point, normal) {
                    Seen::Lit => Some(format!("#{} {:.2}", lamp.reference, falloff(&lamp.light, point))),
                    Seen::Cast(distance, Blocker::Mesh(mesh)) => Some(format!("(#{} cast by {} at {distance:.0})", lamp.reference, world.actors[mesh].name)),
                    Seen::Cast(distance, Blocker::Polygon(index)) => (distance < 400.0).then(|| format!("(#{} cast by bsp node {} at {distance:.0})", lamp.reference, world.polygons[index].node)),
                    _ => None,
                })
                .collect();
            writeln!(out, "pixel {} {}: {:.0} {:.0} {:.0} on {on_text}: {}", numbers[9], numbers[10], point.x, point.y, point.z, seen.join(" "))?;
            if numbers.len() > 12 {
                writeln!(out, "  the eye's ray crosses: {}", world.crossed(start, start + (end - start).safe_normal() * numbers[12]))?;
            }
            continue;
        }
        writeln!(out, "\npixel {} {}: point {:.1} {:.1} {:.1} zone {zone} normal {:.2} {:.2} {:.2} on {on_text}", numbers[9], numbers[10], point.x, point.y, point.z, normal.x, normal.y, normal.z)?;
        if let Some(leaf) = p2_collision::point_leaf(world.model, point).and_then(|leaf| world.model.leaves.get(leaf).map(|found| (leaf, found))) {
            let list = |first: i32| -> Vec<String> {
                let from = usize::try_from(first).unwrap_or(usize::MAX);
                world.model.lights.iter().skip(from).take_while(|&&light| light > 0).map(|light| format!("#{light}")).collect()
            };
            writeln!(out, "  leaf {} zone {}: permeating {} [{}], volumetric {} [{}]", leaf.0, leaf.1.zone, leaf.1.permeating, list(leaf.1.permeating).join(" "), leaf.1.volumetric, list(leaf.1.volumetric).join(" "))?;
        }
        if let Some(surface) = &surface {
            let listed: Vec<String> = surface.map.bitmaps.iter().map(|bitmap| format!("#{}", bitmap.light)).collect();
            let inside = surface.lumels().filter(|&at| surface.inside(at).is_some()).count();
            writeln!(
                out,
                "  light map {}: lumel {:?} of {:?} ({inside} on the surface), {:.1} units a lumel, retail lists {}",
                surface.index,
                surface.lumel(hit),
                surface.map.size,
                Vector::from(surface.map.axis_x).size(),
                listed.join(" ")
            )?;
        }
        let mut near: Vec<&Lamp> = lamps.iter().filter(|lamp| (lamp.light.location - point).size() < lamp.light.world_radius()).collect();
        near.sort_by(|a, b| (a.light.location - point).size().total_cmp(&(b.light.location - point).size()));
        for lamp in &near {
            let surface = surface.as_ref().filter(|_| lamp.lamp).map(|surface| (surface, *tallies.entry((surface.index, lamp.reference)).or_insert_with(|| surface.tally(&world, lamp))));
            lamp_rows(&world, lamp, point, normal, surface, out)?;
        }
        for bitmap in surface.as_ref().map_or(&[][..], |surface| &surface.map.bitmaps[..]).iter().filter(|bitmap| near.iter().all(|lamp| lamp.reference != bitmap.light)) {
            writeln!(out, "  retail lists #{} out of our reach", bitmap.light)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_falls_in_the_lumel_whose_centre_the_map_puts_nearest() {
        let map = LightMap { texture: 0, surface: 0, zone: 0, offset: [0, 0], size: [4, 4], world_to_light_map: [0.0; 16], base: [0.0; 3], axis_x: [0.0, 32.0, 0.0], axis_y: [0.0, 0.0, -32.0], bitmaps: Vec::new() };
        let surface = Surface { map: &map, index: 0, polygons: Vec::new(), normal: Vector::new(-1.0, 0.0, 0.0) };
        assert_eq!(surface.lumel(surface.centre([2, 1])), [2, 1]);
        assert_eq!(surface.lumel(Vector::new(0.0, 95.0, -33.0)), [2, 1]);
    }

    #[test]
    fn a_bit_is_read_low_first_inside_the_lights_region_and_none_outside() {
        let bitmap = LightBitmap { light: 1, bits: vec![0b10, 0b01], rows: 2, stride: 1, min: [1, 1], max: [3, 2] };
        assert_eq!(lumel_bit(&bitmap, [2, 1]), Some(true));
        assert_eq!(lumel_bit(&bitmap, [1, 1]), Some(false));
        assert_eq!(lumel_bit(&bitmap, [1, 2]), Some(true));
        assert_eq!(lumel_bit(&bitmap, [0, 1]), None);
    }
}
