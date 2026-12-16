#![forbid(unsafe_code)]

mod lamp_reach;
mod retail_layout;
mod script_writes;

use std::collections::{BTreeMap, HashMap};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::Context;
use p2_assets::pose::{Frame, LocalBone, bone_frames};
use p2_assets::{Model, ModelPolygon, poly_flags};
use p2_math::{Bounds, Vector};
use p2_package::{Export, Loader, MAP_EXTENSION, Package, TagValue};
use p2_render_cpu::{Plane, VisibleZones, ZonePortals};
use p2_script::{
    NativeName, ObjectProperties, Objects, ScriptObject, Source, StoredValue, decode_script, disassemble, native_names, read_export,
};

const SYSTEM_FOLDER: &str = "System";

const SKY_ZONE_INFO: &str = "SkyZoneInfo";
const LOCATION: &str = "Location";

const GEN_NATIVE: &str = "--gen-native";
const GEN_NATIVE_FUNCTIONS: &str = "--gen-native-functions";
const SCRIPT_READS: &str = "--script-reads";
const SCRIPT_WRITES: &str = "--script-writes";
const DEFAULT_INI: &str = "Default.ini";
const EDITOR_SECTION: &str = "Editor.EditorEngine";
const EDIT_PACKAGES: &str = "EditPackages";
const USAGE: &str = "usage: p2-dump --native-reads | p2-dump <package> [--props | --code | --reach | --zones | --terrain | --surfaces | --light-maps | --texture <name> | --walk | --above | --lamps-at | --rig <.ka file> <mesh>] | p2-dump <folder> --shaders | --combiners | p2-dump <install folder> --gen-native | --gen-native-functions | --retail-layout <out file> | p2-dump <install folder> --script-reads | --script-writes";

const MATERIAL: &str = "Material";
const TERRAIN_ZONE: &str = "bTerrainZone";
const COMBINER: &str = "Combiner";
const MODIFIER_CLASSES: [&str; 13] = [
    "FinalBlend", "ColorModifier", "OpacityModifier", "MaterialSwitch", "MatTypeModifier", "TexCoordSource", "TexMatrix",
    "TexModifier", "TexPanner", "TexRotator", "TexOscillator", "TexScaler", "TexEnvMap",
];
const UV_MODIFIERS_FROM: usize = 6;
const BITMAP_CLASSES: [&str; 5] = ["Texture", "Cubemap", "MovieTexture", "WetTexture", "ScriptedTexture"];
const COLOR_CLASSES: [&str; 2] = ["ConstantColor", "VertexColor"];
const COMBINER_INPUTS: [&str; 3] = ["M1", "M2", "mask"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum MaskIs {
    None,
    Material1,
    Material2,
    Other,
}

impl MaskIs {
    fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Material1 => COMBINER_INPUTS[0],
            Self::Material2 => COMBINER_INPUTS[1],
            Self::Other => "other",
        }
    }
}


fn level_model(pkg: &Package, data: &[u8]) -> anyhow::Result<Model> {
    pkg.exports
        .iter()
        .filter(|export| p2_script::class_name(pkg, export) == "Model")
        .filter_map(|export| p2_assets::read_model(pkg, data, export).ok())
        .max_by_key(|model| model.nodes.len())
        .context("no BSP model in the package")
}

fn zone_actor<'a>(pkg: &'a Package, model: &Model, zone: usize) -> Option<&'a Export> {
    let actor = usize::try_from(model.zones.get(zone)?.actor).ok()?;
    pkg.exports.get(actor.checked_sub(1)?)
}

fn sky_zone_infos(pkg: &Package, model: &Model) -> Vec<u8> {
    (0..=u8::MAX)
        .filter(|&zone| zone_actor(pkg, model, usize::from(zone)).is_some_and(|export| p2_script::class_name(pkg, export) == SKY_ZONE_INFO))
        .collect()
}

fn centre(polygon: &ModelPolygon) -> Vector {
    polygon.positions.iter().fold(Vector::ZERO, |sum, &p| sum + Vector::from(p)) / polygon.positions.len().max(1) as f32
}

fn stdin_numbers() -> impl Iterator<Item = std::io::Result<Vec<f32>>> {
    std::io::stdin().lines().map(|line| Ok(line?.split_whitespace().filter_map(|part| part.parse().ok()).collect()))
}

fn ray_hits<'a>(polygons: &[&'a ModelPolygon], origin: Vector, direction: Vector) -> Vec<(f32, &'a ModelPolygon)> {
    let mut hits: Vec<_> = polygons
        .iter()
        .filter_map(|&polygon| {
            let normal = Vector::from(polygon.normal);
            let facing = normal.dot(direction);
            if facing == 0.0 || (facing > 0.0 && polygon.poly_flags & poly_flags::TWO_SIDED == 0) {
                return None;
            }
            let distance = normal.dot(Vector::from(*polygon.positions.first()?) - origin) / facing;
            if distance <= 1.0 {
                return None;
            }
            let at = origin + direction * distance;
            let corners = || polygon.positions.iter().map(|&p| Vector::from(p));
            let (mut left, mut right) = (false, false);
            for (a, b) in corners().zip(corners().cycle().skip(1)) {
                let turn = (b - a).cross(at - a).dot(normal);
                left |= turn > 0.0;
                right |= turn < 0.0;
            }
            (!(left && right)).then_some((distance, polygon))
        })
        .collect();
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    hits
}

const SURVEY_RAYS: usize = 4000;

fn zone_survey(pkg: &Package, data: &[u8], out: &mut impl Write) -> anyhow::Result<()> {
    let model = level_model(pkg, data)?;
    let polygons = model.polygons();
    let front_zone = |polygon: &ModelPolygon| model.nodes[polygon.node].zones[1];
    let actor = |zone: usize| zone_actor(pkg, &model, zone).map_or("-", |export| pkg.name(export.object_name));
    writeln!(out, "zone actor polygons backdrop portals min max")?;
    for zone in 0..=u8::MAX {
        let own: Vec<&ModelPolygon> = polygons.iter().filter(|polygon| front_zone(polygon) == zone).collect();
        if own.is_empty() {
            continue;
        }
        let count = |flag: u32| own.iter().filter(|polygon| polygon.poly_flags & flag != 0).count();
        let bounds = Bounds::from_points(own.iter().flat_map(|polygon| &polygon.positions).map(|&p| Vector::from(p)));
        let (min, max) = (<[f32; 3]>::from(bounds.min), <[f32; 3]>::from(bounds.max));
        writeln!(
            out,
            "{zone} {} {} {} {} {:.0?} {:.0?}",
            actor(usize::from(zone)),
            own.len(),
            count(poly_flags::FAKE_BACKDROP),
            count(poly_flags::PORTAL),
            min,
            max
        )?;
    }
    writeln!(out, "portals: zones, centre")?;
    for polygon in polygons.iter().filter(|polygon| polygon.poly_flags & poly_flags::PORTAL != 0) {
        let centre = centre(polygon);
        writeln!(out, "  {:?} {:.0} {:.0} {:.0}", model.nodes[polygon.node].zones, centre.x, centre.y, centre.z)?;
    }

    let solid: Vec<&ModelPolygon> =
        polygons.iter().filter(|polygon| polygon.poly_flags & (poly_flags::INVISIBLE | poly_flags::PORTAL | poly_flags::TRANSLUCENT) == 0).collect();
    let level: Vec<&ModelPolygon> = solid.iter().copied().filter(|polygon| polygon.poly_flags & poly_flags::FAKE_BACKDROP == 0).collect();
    let mut behind: BTreeMap<(u8, Option<u8>), (usize, f32)> = BTreeMap::new();
    for backdrop in solid.iter().filter(|polygon| polygon.poly_flags & poly_flags::FAKE_BACKDROP != 0) {
        let hit = ray_hits(&level, centre(backdrop),-Vector::from(backdrop.normal)).first().map(|&(distance, polygon)| (distance, front_zone(polygon)));
        let entry = behind.entry((front_zone(backdrop), hit.map(|(_, zone)| zone))).or_insert((0, f32::MAX));
        entry.0 += 1;
        entry.1 = entry.1.min(hit.map_or(f32::MAX, |(distance, _)| distance));
    }
    writeln!(out, "straight behind each backdrop polygon, (its zone, the zone of the level polygon behind): (polygons, nearest)")?;
    for (key, (count, nearest)) in behind {
        writeln!(out, "  {key:?}: {count} {nearest:.0}")?;
    }

    for numbers in stdin_numbers() {
        let [x, y, z] = numbers?[..] else { continue };
        let eye = Vector::new(x, y, z);
        let leaf = p2_collision::point_leaf(&model, eye).and_then(|leaf| model.leaves.get(leaf));
        writeln!(out, "eye {x} {y} {z}: zone {}, leaf's visible zones {:#018x}", p2_collision::point_zone(&model, eye), leaf.map_or(0, |leaf| leaf.visible_zones))?;
        let mut first: BTreeMap<u8, usize> = BTreeMap::new();
        let mut leaks: BTreeMap<(u8, u8), (usize, f32, f32, f32)> = BTreeMap::new();
        let mut sky = 0;
        for i in 0..SURVEY_RAYS {
            let up = 1.0 - (i as f32 + 0.5) / SURVEY_RAYS as f32 * 2.0;
            let (flat, turn) = ((1.0 - up * up).sqrt(), i as f32 * 2.399_963);
            let direction = Vector::new(flat * turn.cos(), flat * turn.sin(), up);
            let hits = ray_hits(&solid, eye, direction);
            let Some(&(_, nearest)) = hits.first() else { continue };
            *first.entry(front_zone(nearest)).or_default() += 1;
            if nearest.poly_flags & poly_flags::FAKE_BACKDROP == 0 {
                continue;
            }
            sky += 1;
            if let Some(&(distance, polygon)) = hits.iter().find(|(_, polygon)| polygon.poly_flags & poly_flags::FAKE_BACKDROP == 0) {
                let height = (eye + direction * distance).z;
                let entry = leaks.entry((front_zone(nearest), front_zone(polygon))).or_insert((0, f32::MAX, f32::MAX, f32::MIN));
                *entry = (entry.0 + 1, entry.1.min(distance), entry.2.min(height), entry.3.max(height));
            }
        }
        writeln!(out, "  rays by the zone of the first polygon met: {first:?}")?;
        writeln!(out, "  {sky} rays meet a backdrop first; behind it, (backdrop's zone, zone of the level polygon): (rays, nearest, lowest z, highest z)")?;
        for (key, (count, nearest, low, high)) in leaks {
            writeln!(out, "    {key:?}: {count} {nearest:.0} {low:.0} {high:.0}")?;
        }
    }
    Ok(())
}

fn texture_texels(pkg: &Package, data: &[u8], loader: &Loader, name: &str, out: &mut impl Write) -> anyhow::Result<()> {
    let index = pkg.exports.iter().position(|export| pkg.name(export.object_name) == name).context("no export of that name")?;
    let mut objects = Objects::new(loader);
    let texture = p2_assets::read_texture(&mut objects, Source { package: pkg, data }, index)?;
    let palette = match texture.palette {
        Some(palette) => Some(p2_assets::read_palette(pkg, data, pkg.exports.get(usize::try_from(palette - 1)?).context("palette is not an export")?)?),
        None => None,
    };
    let (width, height, texels) = p2_assets::mip_rgba(&texture, 0, palette.as_deref()).context("mip 0 does not decode")?;
    writeln!(out, "{name}: {:?} {width} x {height}, masked {}, clamp {:?}", texture.format, texture.masked, texture.clamp)?;
    for y in 0..height {
        let row = &texels[(y * width) as usize..((y + 1) * width) as usize];
        writeln!(out, "row {y}: {}", row.iter().map(|[r, g, b, a]| format!("{r},{g},{b},{a}")).collect::<Vec<_>>().join(" "))?;
    }
    Ok(())
}

const PAN_FLAGS: u32 = 0x0000_0600;
const SAMPLE_MATERIALS: usize = 4;

fn surface_census(pkg: &Package, data: &[u8], loader: &Loader, out: &mut impl Write) -> anyhow::Result<()> {
    let model = level_model(pkg, data)?;
    let sky_zones = sky_zone_infos(pkg, &model);
    let mut zone_of: BTreeMap<usize, u8> = BTreeMap::new();
    for node in model.nodes.iter().filter(|node| node.num_vertices > 0) {
        zone_of.entry(node.surface).or_insert(node.zones[1]);
    }
    let in_sky = |surface: usize| sky_zones.contains(&zone_of[&surface]);
    let sky = zone_of.keys().filter(|&&surface| in_sky(surface)).count();
    writeln!(out, "surfaces {} level {} sky {sky}", zone_of.len(), zone_of.len() - sky)?;
    for bit in (0..32).map(|shift| 1u32 << shift) {
        let with: Vec<usize> = zone_of.keys().copied().filter(|&surface| model.surfaces[surface].poly_flags & bit != 0).collect();
        if with.is_empty() {
            continue;
        }
        let on_sky = with.iter().filter(|&&surface| in_sky(surface)).count();
        let hidden = poly_flags::INVISIBLE | poly_flags::PORTAL | poly_flags::FAKE_BACKDROP;
        let shown = with.iter().filter(|&&surface| !in_sky(surface) && model.surfaces[surface].poly_flags & hidden == 0).count();
        let mut materials: Vec<&str> = Vec::new();
        for name in with.iter().map(|&surface| pkg.object_name(model.surfaces[surface].material).unwrap_or("-")) {
            if materials.len() < SAMPLE_MATERIALS && !materials.contains(&name) {
                materials.push(name);
            }
        }
        writeln!(out, "flag {bit:#010x} level {} shown {shown} sky {on_sky} materials {}", with.len() - on_sky, materials.join(","))?;
    }
    let drawn_portals = zone_of.keys().filter(|&&surface| model.surfaces[surface].poly_flags & (poly_flags::PORTAL | poly_flags::INVISIBLE) == poly_flags::PORTAL).count();
    writeln!(out, "portals drawn {drawn_portals}")?;
    let mut pan_zones: BTreeMap<u8, usize> = BTreeMap::new();
    for (&surface, &zone) in &zone_of {
        if model.surfaces[surface].poly_flags & PAN_FLAGS != 0 {
            *pan_zones.entry(zone).or_default() += 1;
        }
    }
    let mut objects = Objects::new(loader);
    let src = Source { package: pkg, data };
    for (zone, surfaces) in pan_zones {
        let actor = usize::try_from(model.zones.get(usize::from(zone)).map_or(0, |zone| zone.actor)).ok().and_then(|actor| actor.checked_sub(1));
        let Some(index) = actor else {
            writeln!(out, "pan zone {zone} no actor surfaces {surfaces}")?;
            continue;
        };
        let object = objects.read(src, index)?;
        let class = p2_script::class_name(pkg, &pkg.exports[index]);
        writeln!(out, "pan zone {zone} {class} u {} v {} surfaces {surfaces}", object.float("TexUPanSpeed"), object.float("TexVPanSpeed"))?;
    }
    Ok(())
}

fn turn_between(a: &Frame, b: &Frame) -> f32 {
    let unit = |frame: &Frame| frame.axes.map(|axis| Vector::from(axis).safe_normal());
    let (a, b) = (unit(a), unit(b));
    let trace: f32 = (0..3).map(|i| a[i].dot(b[i])).sum();
    ((trace - 1.0) / 2.0).clamp(-1.0, 1.0).acos().to_degrees()
}

fn rig_check(pkg: &Package, data: &[u8], asset_path: &Path, mesh_name: &str, out: &mut impl Write) -> anyhow::Result<()> {
    let text = std::fs::read_to_string(asset_path).with_context(|| format!("reading {}", asset_path.display()))?;
    let export = pkg
        .exports
        .iter()
        .find(|export| p2_script::class_name(pkg, export) == p2_assets::SKELETAL_MESH_CLASS && pkg.name(export.object_name).eq_ignore_ascii_case(mesh_name))
        .with_context(|| format!("no skeletal mesh {mesh_name}"))?;
    let mesh = p2_assets::read_skeletal_mesh(pkg, data, export)?;
    let parents: Vec<usize> = mesh.bones.iter().map(|bone| bone.parent).collect();
    let bind: Vec<LocalBone> = mesh.bones.iter().map(|bone| (bone.orientation, bone.position)).collect();
    let frames = bone_frames(&parents, &bind, |_| 1.0, &[]);
    let bone = |name: &str| mesh.bones.iter().position(|bone| pkg.name(bone.name).eq_ignore_ascii_case(name));
    writeln!(out, "mesh {mesh_name}: {} bones, scale {:?}, origin {:?}, rot origin {:?}", mesh.bones.len(), mesh.scale, mesh.origin, mesh.rot_origin)?;
    for asset in p2_assets::read_karma_assets(&text)? {
        let units = if asset.scale > 0.0 { 1.0 / asset.scale } else { 1.0 };
        let part = |name: &str| {
            let part = asset.parts.iter().find(|part| part.id.eq_ignore_ascii_case(name))?;
            let row = |at: usize| [part.tm[at], part.tm[at + 1], part.tm[at + 2]];
            Some(Frame { axes: [row(0), row(4), row(8)], origin: row(12).map(|c| c * units) })
        };
        let unmatched: Vec<&str> = asset.parts.iter().map(|part| part.id.as_str()).filter(|name| bone(name).is_none()).collect();
        writeln!(out, "asset {}: {} parts, {} joints; parts with no bone of that name: {unmatched:?}", asset.id, asset.parts.len(), asset.joints.len())?;
        writeln!(out, "joint: child in its parent, asset against mesh: turn apart (degrees), place apart (units), bone length asset / mesh")?;
        for joint in &asset.joints {
            let [child, parent] = &joint.parts;
            let (Some(asset_child), Some(asset_parent)) = (part(child), part(parent)) else { continue };
            let (Some(mesh_child), Some(mesh_parent)) = (bone(child), bone(parent)) else {
                writeln!(out, "  {child} on {parent}: no such bones")?;
                continue;
            };
            let (Some(in_asset), Some(in_mesh)) =
                (asset_parent.inverse().map(|inverse| inverse.then(&asset_child)), frames[mesh_parent].inverse().map(|inverse| inverse.then(&frames[mesh_child])))
            else {
                continue;
            };
            let apart = (Vector::from(in_asset.origin) - Vector::from(in_mesh.origin)).size();
            writeln!(
                out,
                "  {child} on {parent}: {:.1} {apart:.1} {:.1} / {:.1}",
                turn_between(&in_asset, &in_mesh),
                Vector::from(in_asset.origin).size(),
                Vector::from(in_mesh.origin).size()
            )?;
        }
    }
    Ok(())
}

const WALK_EYES: usize = 80;
const WALK_RAYS: i32 = 8;
const EYE_HEIGHT: f32 = 40.0;
const WALL_GAPS: [f32; 2] = [30.0, 4.0];

fn node_locations(pkg: &Package, data: &[u8], loader: &Loader) -> Vec<Vector> {
    let mut objects = Objects::new(loader);
    (pkg.exports.iter().enumerate())
        .filter(|(_, export)| matches!(p2_script::class_name(pkg, export), "PathNode" | "PlayerStart"))
        .filter_map(|(index, _)| location_of(&objects.read(Source { package: pkg, data }, index).ok()?))
        .collect()
}

fn view_sides(eye: Vector, forward: Vector, right: Vector, up: Vector) -> Vec<Plane> {
    [right, -right, up, -up]
        .into_iter()
        .map(|side| {
            let normal = (forward - side).safe_normal();
            Plane { normal, d: normal.dot(eye) }
        })
        .collect()
}

#[derive(Default)]
struct WalkTally {
    eyes: usize,
    outside: usize,
    rays: usize,
    capped: usize,
    capped_example: Option<String>,
    unreached: usize,
    outside_volume: usize,
    examples: BTreeMap<(u8, u8), (usize, String)>,
    outside_examples: Vec<String>,
    reached_triangles: usize,
    volume_triangles: usize,
}

const OUTSIDE_EXAMPLES: usize = 4;

fn volume_margins(seen: &VisibleZones, zone: u8, point: Vector) -> Vec<(f32, usize)> {
    let Some((planes, volumes, _)) = seen.zone_sets() else { return Vec::new() };
    let volumes = volumes.get(usize::from(zone)).map_or(&[][..], Vec::as_slice);
    volumes.iter().map(|volume| (planes[volume.clone()].iter().map(|plane| plane.distance(point)).fold(f32::INFINITY, f32::min), volume.len())).collect()
}

fn walk_check(pkg: &Package, data: &[u8], loader: &Loader, out: &mut impl Write) -> anyhow::Result<()> {
    let model = level_model(pkg, data)?;
    let portals = ZonePortals::new(&model, Vec::new());
    let polygons = model.polygons();
    let sky_zones = sky_zone_infos(pkg, &model);
    let drawn: Vec<&ModelPolygon> = polygons
        .iter()
        .filter(|polygon| polygon.poly_flags & (poly_flags::INVISIBLE | poly_flags::PORTAL) == 0)
        .filter(|polygon| !sky_zones.contains(&model.nodes[polygon.node].zones[1]))
        .collect();
    let nodes = node_locations(pkg, data, loader);
    let step = nodes.len().div_ceil(WALK_EYES).max(1);
    let level = Vector::new(0.0, 0.0, 1.0);
    let headings = [Vector::new(1.0, 0.0, 0.0), Vector::new(0.0, 1.0, 0.0), Vector::new(-1.0, 0.0, 0.0), Vector::new(0.0, -1.0, 0.0)];
    let mut seen = VisibleZones::default();
    let mut tallies = [WalkTally::default(), WalkTally::default(), WalkTally::default()];
    for node in nodes.iter().step_by(step) {
        let base = *node + level * EYE_HEIGHT;
        let mut eyes = vec![(0, base)];
        for heading in headings {
            let Some(hit) = p2_collision::line_check(&model, base, base + heading * 4000.0) else { continue };
            let reach = hit.time * 4000.0;
            eyes.extend(WALL_GAPS.iter().enumerate().filter(|&(_, &gap)| reach > gap).map(|(kind, &gap)| (kind + 1, base + heading * (reach - gap))));
        }
        for (kind, eye) in eyes {
            let tally = &mut tallies[kind];
            tally.eyes += 1;
            let zone = p2_collision::point_zone(&model, eye);
            if zone == 0 {
                tally.outside += 1;
                continue;
            }
            for forward in headings {
                let right = forward.cross(level);
                let sides = view_sides(eye, forward, right, level);
                portals.visible(eye, zone, &sides, &mut seen);
                if kind == 0 {
                    for polygon in &drawn {
                        let node = &model.nodes[polygon.node];
                        let zones = if polygon.poly_flags & poly_flags::TWO_SIDED == 0 { [node.zones[1]; 2] } else { node.zones };
                        let points = polygon.positions.iter().map(|&p| Vector::from(p));
                        let Bounds { min, max } = Bounds::from_points(points);
                        let triangles = polygon.positions.len().saturating_sub(2);
                        let framed = sides.iter().all(|plane| plane.distance([0, 1, 2].map(|k| if plane.normal[k] >= 0.0 { max[k] } else { min[k] }).into()) >= 0.0);
                        if framed && zones.iter().any(|&z| seen.reached(z)) {
                            tally.reached_triangles += triangles;
                            let slack = Vector::new(1.0, 1.0, 1.0);
                            if zones.iter().any(|&z| seen.sees(z, min - slack, max + slack)) {
                                tally.volume_triangles += triangles;
                            }
                        }
                    }
                }
                if seen.capped() {
                    tally.capped += 1;
                    tally.capped_example.get_or_insert_with(|| format!("eye {:.0} {:.0} {:.0} in zone {zone} looking {:.0} {:.0}", eye.x, eye.y, eye.z, forward.x, forward.y));
                }
                for (i, j) in (0..WALK_RAYS).flat_map(|i| (0..WALK_RAYS).map(move |j| (i, j))) {
                    let across = |k: i32| (k as f32 + 0.5) / WALK_RAYS as f32 * 1.9 - 0.95;
                    let direction = (forward + right * across(i) + level * across(j)).safe_normal();
                    tally.rays += 1;
                    for (distance, polygon) in ray_hits(&drawn, eye, direction) {
                        let node = &model.nodes[polygon.node];
                        let zones = if polygon.poly_flags & poly_flags::TWO_SIDED == 0 { [node.zones[1]; 2] } else { node.zones };
                        let at = eye + direction * distance;
                        let clear = p2_collision::line_check(&model, eye, eye + direction * (distance - 1.0)).is_none();
                        if clear && !zones.contains(&0) {
                            if !zones.iter().any(|&z| seen.reached(z)) {
                                tally.unreached += 1;
                                let example = format!("eye {:.0} {:.0} {:.0} looking {:.2} {:.2} {:.2}, {distance:.0} away", eye.x, eye.y, eye.z, direction.x, direction.y, direction.z);
                                tally.examples.entry((zone, zones[0])).or_insert((0, example)).0 += 1;
                            } else if !zones.iter().any(|&z| seen.sees(z, at, at)) {
                                tally.outside_volume += 1;
                                if tally.outside_examples.len() < OUTSIDE_EXAMPLES {
                                    tally.outside_examples.push(format!(
                                        "eye {:.1} {:.1} {:.1} in zone {zone} looking {:.3} {:.3} {:.3} (view {:.0} {:.0}), polygon zones {zones:?} flags {:#x} at {distance:.1}, margins by volume {:?}",
                                        eye.x, eye.y, eye.z, direction.x, direction.y, direction.z, forward.x, forward.y, polygon.poly_flags,
                                        volume_margins(&seen, zones[0], at)
                                    ));
                                }
                            }
                        }
                        if polygon.poly_flags & (poly_flags::MASKED | poly_flags::TRANSLUCENT) == 0 {
                            break;
                        }
                    }
                }
            }
        }
    }
    writeln!(out, "{} path nodes, every {step}. of them an eye; the walk runs without antiportal actors", nodes.len())?;
    for (name, tally) in ["at the node", "30 from a wall", "4 from a wall"].iter().zip(&tallies) {
        writeln!(
            out,
            "{name}: {} eyes ({} in zone 0, all seen), {} rays; walks past the cap (all seen): {}; a polygon in sight of a zone the walk did not reach: {}; reached but outside its volumes: {}",
            tally.eyes, tally.outside, tally.rays, tally.capped, tally.unreached, tally.outside_volume
        )?;
        if tally.reached_triangles > 0 {
            writeln!(
                out,
                "  BSP triangles a view draws, summed: {} in the frustum and a reached zone, {} also in a view volume ({:.1}%)",
                tally.reached_triangles,
                tally.volume_triangles,
                100.0 * tally.volume_triangles as f64 / tally.reached_triangles as f64
            )?;
        }
        if let Some(example) = &tally.capped_example {
            writeln!(out, "  first capped walk: {example}")?;
        }
        for example in &tally.outside_examples {
            writeln!(out, "  outside its volumes: {example}")?;
        }
        for ((from, to), (count, example)) in &tally.examples {
            writeln!(out, "  eye zone {from}, polygon zone {to}: {count}, first: {example}")?;
        }
    }
    Ok(())
}

fn terrain_zones(pkg: &Package, data: &[u8], loader: &Loader, out: &mut impl Write) -> anyhow::Result<()> {
    let model = level_model(pkg, data)?;
    let mut objects = Objects::new(loader);
    let src = Source { package: pkg, data };
    let level_info = pkg.exports.iter().position(|export| p2_script::class_name(pkg, export) == "LevelInfo");
    let level_flag = terrain_flag(&mut objects, src, level_info);
    writeln!(out, "terrain location zone zone_actor bTerrainZone (LevelInfo bTerrainZone {level_flag:?})")?;
    for (index, export) in pkg.exports.iter().enumerate().filter(|(_, export)| p2_script::class_name(pkg, export) == "TerrainInfo") {
        let location = objects.read(src, index).ok().and_then(|object| location_of(&object)).unwrap_or(Vector::ZERO);
        let zone = p2_collision::point_zone(&model, location);
        let actor = usize::try_from(model.zones.get(usize::from(zone)).map_or(0, |zone| zone.actor)).ok().and_then(|actor| actor.checked_sub(1));
        let actor_name = actor.and_then(|actor| pkg.exports.get(actor)).map_or("LevelInfo", |export| pkg.name(export.object_name));
        let flag = if actor.is_some() { terrain_flag(&mut objects, src, actor) } else { level_flag };
        writeln!(out, "{} {:.0} {:.0} {:.0} {zone} {actor_name} {flag:?}", pkg.name(export.object_name), location.x, location.y, location.z)?;
    }
    Ok(())
}

fn terrain_flag<'a>(objects: &mut Objects<'a, Loader>, src: Source<'a>, index: Option<usize>) -> Option<bool> {
    index.and_then(|index| objects.read(src, index).ok()).map(|object| object.bool(TERRAIN_ZONE))
}

fn light_map_census(pkg: &Package, data: &[u8], out: &mut impl Write) -> anyhow::Result<()> {
    let model = level_model(pkg, data)?;
    let lumel = |map: &p2_assets::LightMap| (1.0 / Vector::new(map.world_to_light_map[0], map.world_to_light_map[4], map.world_to_light_map[8]).size()).round() as u32;
    let mut by_lumel: BTreeMap<u32, (usize, u64)> = BTreeMap::new();
    let mut by_count: BTreeMap<usize, usize> = BTreeMap::new();
    let (mut bitmap_lumels, mut lights) = (0u64, std::collections::BTreeSet::new());
    for map in &model.light_maps {
        let area = u64::try_from(map.size[0].max(0) * map.size[1].max(0)).unwrap_or(0);
        let entry = by_lumel.entry(lumel(map)).or_default();
        *entry = (entry.0 + 1, entry.1 + area);
        *by_count.entry(map.bitmaps.len()).or_default() += 1;
        for bitmap in &map.bitmaps {
            lights.insert(bitmap.light);
            bitmap_lumels += u64::try_from((bitmap.max[0] - bitmap.min[0] + 1).max(0) * (bitmap.max[1] - bitmap.min[1] + 1).max(0)).unwrap_or(0);
        }
    }
    let corner_error = model.light_maps.iter().fold(0.0f32, |worst, map| {
        let (base, x, y) = (Vector::from(map.base), Vector::from(map.axis_x), Vector::from(map.axis_y));
        let off = |point: Vector, want: [f32; 2]| {
            let [u, v] = map.lumel(point.into(), 1.0);
            (u - want[0]).abs().max((v - want[1]).abs())
        };
        worst.max(off(base, [0.0, 0.0])).max(off(base + x, [1.0, 0.0])).max(off(base + y, [0.0, 1.0]))
    });
    writeln!(out, "base and axes against the lumel transform: worst {corner_error} lumels")?;
    let atlases: Vec<String> = model.light_map_textures.iter().map(|atlas| format!("{:?}", atlas.size())).collect();
    writeln!(out, "light maps {}, atlases {} {}, lights with bitmaps {}, bitmap lumels {bitmap_lumels}", model.light_maps.len(), atlases.len(), atlases.first().map_or("-", String::as_str), lights.len())?;
    for (size, (maps, area)) in by_lumel {
        writeln!(out, "lumel {size} units: {maps} light maps, {area} lumels")?;
    }
    for (count, maps) in by_count {
        writeln!(out, "{count} bitmaps: {maps} light maps")?;
    }
    Ok(())
}

fn light_reaches(pkg: &Package, data: &[u8], out: &mut impl Write) -> anyhow::Result<()> {
    let model = level_model(pkg, data)?;
    for numbers in stdin_numbers() {
        let [x, y, z, radius] = numbers?[..] else { continue };
        let zones: Vec<String> = p2_collision::light_zones(&model, Vector::new(x, y, z), radius).iter().map(u8::to_string).collect();
        writeln!(out, "{x} {y} {z} {radius} {radius} {}", zones.join(","))?;
    }
    Ok(())
}

const ABOVE_MESH_REACH: f32 = 1024.0;
const ABOVE_MESH_PROPS: [&str; 12] = [
    "StaticMesh",
    "CullDistance",
    "bAcceptsProjectors",
    "Tag",
    "bUnlit",
    "bStatic",
    "bMovable",
    "bHidden",
    "DrawScale",
    "DrawScale3D",
    "ForcedVisibilityZoneTag",
    "bShadowCast",
];

fn location_of(object: &ObjectProperties<'_>) -> Option<Vector> {
    object.get(LOCATION, 0).is_some().then(|| Vector::from(object.vector(LOCATION)))
}

fn above_probe(pkg: &Package, data: &[u8], loader: &Loader, out: &mut impl Write) -> anyhow::Result<()> {
    let model = level_model(pkg, data)?;
    let polygons = model.polygons();
    let sky_zones = sky_zone_infos(pkg, &model);
    let mut objects = Objects::new(loader);
    let src = Source { package: pkg, data };
    let sky_location = (pkg.exports.iter().enumerate())
        .filter(|(_, export)| p2_script::class_name(pkg, export) == SKY_ZONE_INFO)
        .find_map(|(index, _)| location_of(&objects.read(src, index).ok()?));
    let sky_zone = sky_location.map(|location| p2_collision::point_zone(&model, location));
    writeln!(out, "{} zones; SkyZoneInfo zones {sky_zones:?}; SkyZoneInfo at {sky_location:?} lies in zone {sky_zone:?}", model.zones.len())?;
    let meshes: Vec<(&Export, ObjectProperties<'_>, Vector)> = (pkg.exports.iter().enumerate())
        .filter_map(|(index, export)| {
            let object = objects.read(src, index).ok()?;
            object.saved.properties.values.iter().any(|property| &*property.name == "StaticMesh").then_some(())?;
            let location = location_of(&object)?;
            Some((export, object, location))
        })
        .collect();
    for numbers in stdin_numbers() {
        let [x, y, z] = numbers?[..] else { continue };
        let eye = Vector::new(x, y, z);
        writeln!(out, "\npoint {x} {y} {z}: zone {}", p2_collision::point_zone(&model, eye))?;
        writeln!(out, "  BSP polygons over the point, lowest first: z range, normal z, flags, node zones, in sky, material")?;
        let (up, top) = (Vector::new(0.0, 0.0, 1.0), Vector::new(x, y, 200_000.0));
        let mut over: Vec<(f32, f32, &ModelPolygon)> = polygons
            .iter()
            .filter(|polygon| !ray_hits(&[polygon], eye, up).is_empty() || ray_hits(&[polygon], top, -up).first().is_some_and(|&(distance, _)| top.z - distance > z))
            .map(|polygon| {
                let heights = polygon.positions.iter().map(|p| p[2]);
                (heights.clone().fold(f32::MAX, f32::min), heights.fold(f32::MIN, f32::max), polygon)
            })
            .collect();
        over.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (low, high, polygon) in over {
            let zones = model.nodes[polygon.node].zones;
            writeln!(
                out,
                "    {low:.0}..{high:.0} {:.2} {:#010x} {zones:?} {} {}",
                polygon.normal[2],
                polygon.poly_flags,
                sky_zone == Some(zones[1]),
                pkg.object_name(polygon.material).unwrap_or("-")
            )?;
        }
        writeln!(out, "  actors with a StaticMesh within {ABOVE_MESH_REACH} in xy and above z - 64:")?;
        for (export, object, location) in &meshes {
            let apart = ((location.x - x).powi(2) + (location.y - y).powi(2)).sqrt();
            if apart > ABOVE_MESH_REACH || location.z < z - 64.0 {
                continue;
            }
            write!(out, "    {} {} at {:.0} {:.0} {:.0}:", p2_script::class_name(pkg, export), pkg.name(export.object_name), location.x, location.y, location.z)?;
            for property in object.saved.properties.values.iter().filter(|property| ABOVE_MESH_PROPS.contains(&&*property.name)) {
                let value = match &property.value {
                    StoredValue::Object(index) => pkg.object_name(*index).unwrap_or("-").to_string(),
                    StoredValue::Name(name) => pkg.name(*name).to_string(),
                    StoredValue::Struct(members) => {
                        let floats = members.values.iter().filter_map(|member| match member.value {
                            StoredValue::Float(value) => Some(value),
                            _ => None,
                        });
                        format!("{:?}", floats.collect::<Vec<_>>())
                    }
                    other => format!("{other:?}"),
                };
                write!(out, " {}={value}", property.name)?;
            }
            writeln!(out)?;
        }
    }
    Ok(())
}

const NATIVE_READS_FLAG: &str = "--native-reads";

fn native_reads(out: &mut impl Write) -> anyhow::Result<()> {
    for &(field, read) in p2_unreal::ROWS {
        let reader = if let p2_unreal::NativeRead::Gap(reader) = read { reader } else { "" };
        writeln!(out, "{}\t{}\t{}\t{reader}", field.class().name, field.declared().name, read.label())?;
    }
    Ok(())
}

fn script_reads(install: &Path, out: &mut impl Write) -> anyhow::Result<()> {
    let system = system_near(install).with_context(|| format!("no System folder with Core.u near {}", install.display()))?;
    let ini = p2_package::Ini::read(system.join(DEFAULT_INI)).context(DEFAULT_INI)?;
    let mut named = std::collections::HashSet::new();
    for package in ini.get_all(EDITOR_SECTION, EDIT_PACKAGES) {
        let path = system.join(package).with_extension("u");
        let data = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let pkg = Package::parse(&data).with_context(|| format!("parsing {}", path.display()))?;
        p2_unreal::script_properties(&pkg, &data, &mut named);
    }
    for &(field, read) in p2_unreal::ROWS {
        let key = (field.class().name.to_ascii_lowercase(), field.declared().name.to_ascii_lowercase());
        let scripts = if named.contains(&key) { "script" } else { "-" };
        writeln!(out, "{}\t{}\t{}\t{scripts}", field.class().name, field.declared().name, read.label())?;
    }
    Ok(())
}

fn dump_script_writes(install: &Path, out: &mut impl Write) -> anyhow::Result<()> {
    let system = match install.join(DEFAULT_INI).is_file() {
        true => install.to_path_buf(),
        false => system_near(install).with_context(|| format!("no System folder with Core.u near {}", install.display()))?,
    };
    let ini = p2_package::Ini::read(system.join(DEFAULT_INI)).context(DEFAULT_INI)?;
    let packages = ini.get_all(EDITOR_SECTION, EDIT_PACKAGES).map(|package| system.join(package).with_extension("u")).filter(|path| path.is_file());
    let maps = package_files(&system.join("..").join("Maps")).unwrap_or_default().into_iter().filter(|path| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(MAP_EXTENSION)));
    let mut writers: BTreeMap<(String, String), std::collections::BTreeSet<String>> = BTreeMap::new();
    for path in packages.chain(maps) {
        let data = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let pkg = Package::parse(&data).with_context(|| format!("parsing {}", path.display()))?;
        let mut found = Vec::new();
        script_writes::script_writes(&pkg, &data, &mut found);
        for (class, field, writer) in found {
            writers.entry((class, field)).or_default().insert(writer);
        }
    }
    for &(field, read) in p2_unreal::ROWS {
        let key = (field.class().name.to_ascii_lowercase(), field.declared().name.to_ascii_lowercase());
        if let Some(found) = writers.get(&key) {
            let listed: Vec<&str> = found.iter().map(String::as_str).collect();
            writeln!(out, "{}	{}	{}	{}	{}", field.class().name, field.declared().name, read.label(), listed.len(), listed.join(" "))?;
        }
    }
    Ok(())
}

fn native_layouts(install: &Path, mode: &str, out: &Path) -> anyhow::Result<()> {
    let mut vm = p2_unreal::Vm::new(std::sync::Arc::new(script_loader(install)?));
    vm.options.native_layout = p2_unreal::native::NativeLayout::Unchecked;
    let text = match mode {
        GEN_NATIVE => vm.native_header()?,
        GEN_NATIVE_FUNCTIONS => vm.native_functions_header()?,
        _ => retail_layout::retail_layout(&mut vm)?,
    };
    std::fs::write(out, text).with_context(|| format!("writing {}", out.display()))
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().context(USAGE)?;
    let mode = args.next();
    let mode = mode.as_ref().and_then(|m| m.to_str());
    let mut out = BufWriter::new(std::io::stdout().lock());
    if path == NATIVE_READS_FLAG {
        return native_reads(&mut out);
    }
    match mode {
        Some("--shaders") => return shader_census(Path::new(&path), &script_loader(Path::new(&path))?, &mut out),
        Some("--combiners") => return combiner_census(Path::new(&path), &script_loader(Path::new(&path))?, &mut out),
        Some(SCRIPT_READS) => return script_reads(Path::new(&path), &mut out),
        Some(SCRIPT_WRITES) => return dump_script_writes(Path::new(&path), &mut out),
        Some(mode @ (GEN_NATIVE | GEN_NATIVE_FUNCTIONS | "--retail-layout")) => return native_layouts(Path::new(&path), mode, Path::new(&args.next().context(USAGE)?)),
        _ => {}
    }
    let data = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
    let pkg = Package::parse(&data).with_context(|| format!("parsing {}", path.display()))?;
    let folder_loader = || script_loader(Path::new(&path).parent().unwrap_or(Path::new(".")));
    match mode {
        None => dump(&pkg, &mut out)?,
        Some("--props") => dump_properties(&pkg, &data, &mut out)?,
        Some("--reach") => light_reaches(&pkg, &data, &mut out)?,
        Some("--zones") => zone_survey(&pkg, &data, &mut out)?,
        Some("--terrain") => terrain_zones(&pkg, &data, &folder_loader()?, &mut out)?,
        Some("--surfaces") => surface_census(&pkg, &data, &folder_loader()?, &mut out)?,
        Some("--light-maps") => light_map_census(&pkg, &data, &mut out)?,
        Some("--texture") => texture_texels(&pkg, &data, &folder_loader()?, &args.next().context(USAGE)?.to_string_lossy(), &mut out)?,
        Some("--walk") => walk_check(&pkg, &data, &folder_loader()?, &mut out)?,
        Some("--above") => above_probe(&pkg, &data, &folder_loader()?, &mut out)?,
        Some("--lamps-at") => {
            let mut loader = folder_loader()?;
            let map = loader.load(&file_stem(Path::new(&path)))?;
            loader.load_imports(map)?;
            lamp_reach::lamps_at(&loader, map, stdin_numbers(), &mut out)?;
        }
        Some("--rig") => {
            let (asset, mesh) = (args.next().context(USAGE)?, args.next().context(USAGE)?);
            rig_check(&pkg, &data, Path::new(&asset), &mesh.to_string_lossy(), &mut out)?;
        }
        Some("--code") => dump_code(&pkg, &data, &natives_near(Path::new(&path)), &mut out)?,
        Some(_) => anyhow::bail!(USAGE),
    }
    Ok(())
}

fn system_near(dir: &Path) -> Option<PathBuf> {
    [dir.to_path_buf(), dir.join("..").join(SYSTEM_FOLDER), dir.join(SYSTEM_FOLDER)].into_iter().find(|d| d.join("Core.u").is_file())
}

fn script_loader(dir: &Path) -> anyhow::Result<Loader> {
    let system = system_near(dir).with_context(|| format!("no System folder with Core.u near {}", dir.display()))?;
    let mut loader = Loader::open(&system)?;
    loader.load_scripts()?;
    Ok(loader)
}

fn natives_near(path: &Path) -> HashMap<u16, NativeName> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let system = system_near(dir);
    let mut natives = HashMap::new();
    let Some(entries) = system.and_then(|system| std::fs::read_dir(system).ok()) else { return natives };
    for path in entries.flatten().map(|e| e.path()) {
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("u")) {
            continue;
        }
        let Ok(data) = std::fs::read(&path) else { continue };
        match Package::parse(&data) {
            Ok(pkg) => natives.extend(native_names(&pkg, &data)),
            Err(e) => eprintln!("native names: {}: {e}", path.display()),
        }
    }
    natives
}

fn dump_code(pkg: &Package, data: &[u8], natives: &HashMap<u16, NativeName>, out: &mut impl Write) -> std::io::Result<()> {
    for index in 0..pkg.exports.len() {
        let object = match read_export(pkg, data, index) {
            Ok(Some(object)) => object,
            Ok(None) => continue,
            Err(e) => {
                writeln!(out, "\nexport {} ERROR {e}", index + 1)?;
                continue;
            }
        };
        let Some(base) = object.as_struct().filter(|s| s.script_size > 0) else { continue };
        let kind = match object {
            ScriptObject::Class(_) => "class",
            ScriptObject::State(_) => "state",
            ScriptObject::Function(_) => "function",
            _ => "struct",
        };
        let export = &pkg.exports[index];
        writeln!(out, "\n{kind} {}.{}", object_name(pkg, export.package_index), pkg.name(export.object_name))?;
        match decode_script(pkg, &base.script, base.script_size) {
            Ok(statements) => write!(out, "{}", disassemble(pkg, &statements, natives))?,
            Err(e) => writeln!(out, "ERROR {e}")?,
        }
    }
    out.flush()
}

fn dump_properties(pkg: &Package, data: &[u8], out: &mut impl Write) -> std::io::Result<()> {
    for (i, exp) in pkg.exports.iter().enumerate().filter(|(_, e)| e.serial_size > 0) {
        write!(out, "{:6} {} {}", i + 1, p2_script::class_name(pkg, exp), pkg.name(exp.object_name))?;
        let object = match pkg.read_object(data, exp) {
            Ok(object) => object,
            Err(e) => {
                writeln!(out, " ERROR {e}")?;
                continue;
            }
        };
        let end = exp.serial_offset + exp.serial_size;
        let Some(native) = end.checked_sub(object.native_offset) else {
            writeln!(out, " ERROR properties end at {:#x}, past the export's end {end:#x}", object.native_offset)?;
            continue;
        };
        writeln!(out, " native {native:#x} bytes")?;
        for p in &object.properties {
            write!(out, "         {}[{}] = ", pkg.name(p.name), p.array_index)?;
            match &p.value {
                TagValue::Object(index) => writeln!(out, "Object {}", object_name(pkg, *index))?,
                TagValue::Name(name) => writeln!(out, "Name {}", pkg.name(*name))?,
                TagValue::Struct { name, data } => writeln!(out, "Struct {} {data:02x?}", pkg.name(*name))?,
                value => writeln!(out, "{value:?}")?,
            }
        }
    }
    out.flush()
}

fn shader_census(dir: &Path, loader: &Loader, out: &mut impl Write) -> anyhow::Result<()> {
    let mut forms: HashMap<String, usize> = HashMap::new();
    let mut multi_pass = Vec::new();
    let (mut skipped_packages, mut skipped_shaders) = (0usize, 0usize);
    for path in package_files(dir)? {
        let data = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
        let Ok(pkg) = Package::parse(&data) else {
            skipped_packages += 1;
            continue;
        };
        let mut objects = Objects::new(loader);
        for (index, exp) in pkg.exports.iter().enumerate().filter(|(_, e)| e.serial_size > 0 && object_name(&pkg, e.class_index) == "Shader") {
            let Some((form, several_passes)) = shader_form(&mut objects, Source { package: &pkg, data: &data }, index) else {
                skipped_shaders += 1;
                continue;
            };
            if several_passes {
                let file = path.file_name().map(|f| f.to_string_lossy()).unwrap_or_default();
                multi_pass.push(format!("{file} {}: {form}", pkg.name(exp.object_name)));
            }
            *forms.entry(form).or_default() += 1;
        }
    }
    let mut forms: Vec<_> = forms.into_iter().collect();
    forms.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    writeln!(out, "forms ({} shaders)", forms.iter().map(|(_, n)| n).sum::<usize>())?;
    for (form, count) in forms {
        writeln!(out, "{count:5} {form}")?;
    }
    multi_pass.sort();
    writeln!(out, "\nmulti-pass ({})", multi_pass.len())?;
    for line in multi_pass {
        writeln!(out, "{line}")?;
    }
    writeln!(out, "\nskipped: {skipped_packages} packages and {skipped_shaders} shaders that could not be read")?;
    out.flush()?;
    Ok(())
}

fn shader_form<'a>(objects: &mut Objects<'a, Loader>, src: Source<'a>, index: usize) -> Option<(String, bool)> {
    let object = objects.read(src, index).ok()?;
    let (diffuse, opacity) = (object.reference_in("Diffuse", src.package), object.reference_in("Opacity", src.package));
    let (glow, glow_mask) = (object.reference_in("SelfIllumination", src.package), object.reference_in("SelfIlluminationMask", src.package));
    let (specular, mask) = (object.reference_in("Specular", src.package), object.reference_in("SpecularityMask", src.package));
    let opacity_form = match opacity {
        0 => "none".to_owned(),
        _ if opacity == diffuse => "diffuse".to_owned(),
        _ => material_chain(objects, src, opacity),
    };
    let glow_form = match (glow, glow_mask) {
        (0, _) => "none".to_owned(),
        (_, 0) => "unlit".to_owned(),
        _ if glow_mask == glow => "own-alpha".to_owned(),
        _ => format!("masked:{}", material_chain(objects, src, glow_mask)),
    };
    let mask_form = match mask {
        0 => "none".to_owned(),
        _ if mask == diffuse => "diffuse".to_owned(),
        _ => material_chain(objects, src, mask),
    };
    let blending = object.byte("OutputBlending");
    let form = format!(
        "opacity={opacity_form} glow={glow_form} specular={} mask={mask_form} blend={blending}",
        material_chain(objects, src, specular)
    );
    let several_passes = opacity != 0 && opacity != diffuse && ((glow != 0 && glow_mask != 0) || specular != 0);
    Some((form, several_passes))
}

fn material_chain<'a>(objects: &mut Objects<'a, Loader>, src: Source<'a>, mut index: i32) -> String {
    let pkg = src.package;
    let mut classes = Vec::new();
    for _ in 0..8 {
        if index == 0 {
            break;
        }
        let Ok(slot) = usize::try_from(index) else {
            let import = usize::try_from(!index).ok().and_then(|i| pkg.imports.get(i));
            classes.push(format!("import:{}", import.map_or("?", |import| pkg.name(import.class_name))));
            break;
        };
        let Some(exp) = pkg.exports.get(slot - 1) else { break };
        classes.push(object_name(pkg, exp.class_index).to_owned());
        match objects.read(src, slot - 1).ok().and_then(|object| object.object_in(MATERIAL, pkg)) {
            Some(next) => index = next,
            None => break,
        }
    }
    if classes.is_empty() { "-".to_owned() } else { classes.join(">") }
}

fn package_files(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut dirs = vec![dir.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for path in std::fs::read_dir(&dir).with_context(|| format!("reading {}", dir.display()))?.flatten().map(|e| e.path()) {
            let extension = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
            if path.is_dir() {
                dirs.push(path);
            } else if matches!(extension.as_deref(), Some("utx" | "usx" | "u" | MAP_EXTENSION)) {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

fn file_stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn import_root(pkg: &Package, mut index: usize) -> Option<&str> {
    for _ in 0..16 {
        let import = pkg.imports.get(index)?;
        match usize::try_from(!import.package_index) {
            Ok(outer) if import.package_index < 0 => index = outer,
            _ => return Some(pkg.name(import.object_name)),
        }
    }
    None
}

struct Packages {
    paths: HashMap<String, Vec<PathBuf>>,
    loaded: HashMap<PathBuf, Option<(Vec<u8>, Package)>>,
}

impl Packages {
    fn new(files: &[PathBuf]) -> Self {
        let mut paths: HashMap<String, Vec<PathBuf>> = HashMap::new();
        for path in files {
            paths.entry(file_stem(path)).or_default().push(path.clone());
        }
        Self { paths, loaded: HashMap::new() }
    }

    fn load(&mut self, path: &Path) -> Option<&(Vec<u8>, Package)> {
        self.loaded
            .entry(path.to_path_buf())
            .or_insert_with(|| std::fs::read(path).ok().and_then(|data| Package::parse(&data).ok().map(|pkg| (data, pkg))))
            .as_ref()
    }

    fn find_export(&mut self, stem: &str, name: &str) -> Option<(PathBuf, i32)> {
        for path in self.paths.get(stem).cloned().unwrap_or_default() {
            let Some((_, pkg)) = self.load(&path) else { continue };
            let found = pkg.exports.iter().position(|e| e.serial_size > 0 && pkg.name(e.object_name).eq_ignore_ascii_case(name));
            if let Some(index) = found {
                return Some((path, i32::try_from(index + 1).ok()?));
            }
        }
        None
    }

    fn chain(&mut self, loader: &Loader, mut path: PathBuf, mut index: i32) -> String {
        let mut classes = Vec::new();
        for _ in 0..16 {
            if index == 0 {
                break;
            }
            let Some((data, pkg)) = self.load(&path) else { break };
            let Ok(slot) = usize::try_from(index) else {
                let import = usize::try_from(!index).ok().and_then(|i| pkg.imports.get(i).map(|import| (i, import)));
                let Some((slot, import)) = import else { break };
                let (class, name) = (pkg.name(import.class_name).to_owned(), pkg.name(import.object_name).to_owned());
                let root = import_root(pkg, slot).map(str::to_ascii_lowercase).unwrap_or_default();
                match self.find_export(&root, &name) {
                    Some((found, export)) => (path, index) = (found, export),
                    None => {
                        classes.push(format!("missing:{class}"));
                        break;
                    }
                }
                continue;
            };
            let Some(exp) = pkg.exports.get(slot - 1) else { break };
            let object = Objects::new(loader).read(Source { package: pkg, data }, slot - 1).ok();
            let flag = |name| object.as_ref().is_some_and(|object| object.bool(name));
            let blend = if flag("bAlphaTexture") { "(alpha)" } else if flag("bMasked") { "(masked)" } else { "" };
            classes.push(format!("{}{blend}", object_name(pkg, exp.class_index)));
            match object.and_then(|object| object.object_in(MATERIAL, pkg)) {
                Some(next) => index = next,
                None => break,
            }
        }
        if classes.is_empty() { "-".to_owned() } else { classes.join(">") }
    }
}

fn combiner_retail(chains: [&str; 3], mask_is: MaskIs, color: u8, alpha: u8) -> String {
    let classes = |chain: &str| chain.split('>').map(|c| c.split('(').next().unwrap_or_default().to_owned()).collect::<Vec<_>>();
    let end = |chain: &str| classes(chain).last().cloned().unwrap_or_default();
    let through_modifiers = |chain: &str| {
        let classes = classes(chain);
        classes.split_last().is_some_and(|(_, rest)| rest.iter().all(|c| MODIFIER_CLASSES.contains(&c.as_str())))
    };
    let bitmap = |chain: &str| through_modifiers(chain) && BITMAP_CLASSES.contains(&end(chain).as_str());
    let [m1, m2, mask] = chains;
    let mut notes = Vec::new();
    if m1 == "-" {
        return "ERROR no Material1".to_owned();
    }
    if !bitmap(m1) && !bitmap(m2) {
        return "ERROR neither input a bitmap".to_owned();
    }
    let other = if bitmap(m2) { m1 } else { m2 };
    let color_class = |chain: &str| through_modifiers(chain) && COLOR_CLASSES.contains(&end(chain).as_str());
    if !bitmap(other) && !color_class(other) && !(through_modifiers(other) && end(other) == COMBINER) {
        notes.push(format!("other input {} not drawable", end(other)));
    }
    if mask_is == MaskIs::Other {
        if alpha != 0 {
            return "ERROR mask must be M1, M2 or none for this alpha op".to_owned();
        }
        if !bitmap(mask) && !color_class(mask) {
            return format!("ERROR mask {} not allowed", end(mask));
        }
    }
    if color == 7 {
        notes.push("op 7 leaves the stage disabled".to_owned());
    }
    if alpha == 0 && mask_is == MaskIs::None {
        notes.push("alpha op unset (no mask)".to_owned());
    }
    if notes.is_empty() { "ok".to_owned() } else { notes.join("; ") }
}

fn combiner_census(dir: &Path, loader: &Loader, out: &mut impl Write) -> anyhow::Result<()> {
    struct Found {
        file: String,
        line: String,
        users: Vec<String>,
        used_by: Vec<String>,
    }
    let files = package_files(dir)?;
    let mut packages = Packages::new(&files);
    let mut found: Vec<Found> = Vec::new();
    let mut wanted: HashMap<(String, String), usize> = HashMap::new();
    for path in &files {
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let Ok(pkg) = Package::parse(&data) else { continue };
        let is_combiner = |e: &Export| e.serial_size > 0 && object_name(&pkg, e.class_index) == COMBINER;
        if !pkg.exports.iter().any(is_combiner) {
            continue;
        }
        let src = Source { package: &pkg, data: &data };
        let mut objects = Objects::new(loader);
        let mut references: Vec<(usize, String, i32)> = Vec::new();
        for (index, _) in pkg.exports.iter().enumerate().filter(|(_, e)| e.serial_size > 0) {
            let Ok(object) = objects.read(src, index) else { continue };
            for p in &object.saved.properties.values {
                if let StoredValue::Object(target) = p.value
                    && target > 0
                {
                    references.push((index, p.name.to_string(), target));
                }
            }
        }
        let stem = file_stem(path);
        for (index, exp) in pkg.exports.iter().enumerate().filter(|(_, e)| is_combiner(e)) {
            let Ok(object) = objects.read(src, index) else { continue };
            let (m1, m2, mask) = (object.reference_in("Material1", &pkg), object.reference_in("Material2", &pkg), object.reference_in("Mask", &pkg));
            let (color, alpha) = (object.byte("CombineOperation"), object.byte("AlphaOperation"));
            let mask_is = match mask {
                0 => MaskIs::None,
                _ if mask == m1 => MaskIs::Material1,
                _ if mask == m2 => MaskIs::Material2,
                _ => MaskIs::Other,
            };
            let chains = [m1, m2, mask].map(|reference| packages.chain(loader, path.clone(), reference));
            let uv = |chain: &str| chain.split('>').any(|c| MODIFIER_CLASSES[UV_MODIFIERS_FROM..].contains(&c));
            let animated: Vec<&str> = COMBINER_INPUTS.into_iter().zip(&chains).filter(|(_, c)| uv(c)).map(|(n, _)| n).collect();
            let retail = combiner_retail([&chains[0], &chains[1], &chains[2]], mask_is, color, alpha);
            let name = pkg.name(exp.object_name).to_owned();
            let line = format!(
                "{stem}.{name}\top={color} alpha={alpha} invert={} mod={}\tM1={} {}\tM2={} {}\tmask={} {} {}\tuv=[{}]\tretail: {retail}",
                u8::from(object.bool("InvertMask")),
                if object.bool("Modulate4X") { 4 } else if object.bool("Modulate2X") { 2 } else { 1 },
                chains[0], object_name(&pkg, m1), chains[1], object_name(&pkg, m2), mask_is.label(), chains[2], object_name(&pkg, mask),
                animated.join(","),
            );
            let id = found.len();
            let mut users = Vec::new();
            let mut frontier = vec![i32::try_from(index + 1)?];
            for _ in 0..4 {
                let mut next = Vec::new();
                for &(user, ref prop, target) in &references {
                    if frontier.contains(&target) {
                        let exp = &pkg.exports[user];
                        users.push(format!("{}.{prop}:{}", object_name(&pkg, exp.class_index), pkg.name(exp.object_name)));
                        wanted.insert((stem.clone(), pkg.name(exp.object_name).to_ascii_lowercase()), id);
                        next.push(i32::try_from(user + 1)?);
                    }
                }
                frontier = next;
            }
            wanted.insert((stem.clone(), name.to_ascii_lowercase()), id);
            found.push(Found { file: stem.clone(), line, users, used_by: Vec::new() });
        }
    }
    for path in &files {
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        let Ok(pkg) = Package::parse(&data) else { continue };
        let stem = file_stem(path);
        for (index, import) in pkg.imports.iter().enumerate() {
            let Some(root) = import_root(&pkg, index) else { continue };
            let key = (root.to_ascii_lowercase(), pkg.name(import.object_name).to_ascii_lowercase());
            if let Some(&id) = wanted.get(&key)
                && found[id].file != stem
                && !found[id].used_by.contains(&stem)
            {
                found[id].used_by.push(stem.clone());
            }
        }
    }
    writeln!(out, "combiners: {}", found.len())?;
    for f in &found {
        writeln!(out, "{}\n\tusers: {}\n\tused by: {}", f.line, f.users.join(" "), f.used_by.join(" "))?;
    }
    out.flush()?;
    Ok(())
}

fn object_name(pkg: &Package, index: i32) -> &str {
    match index {
        0 => "None",
        _ => pkg.object_name(index).unwrap_or("<invalid>"),
    }
}

fn dump(pkg: &Package, out: &mut impl Write) -> std::io::Result<()> {
    let s = &pkg.summary;
    writeln!(out, "version {} licensee {} flags {:#010x}", s.version, s.licensee, s.package_flags)?;
    let guid: String = s.guid.iter().map(|b| format!("{b:02x}")).collect();
    writeln!(out, "guid {guid}")?;
    for (i, g) in s.generations.iter().enumerate() {
        writeln!(out, "generation {i}: exports {} names {}", g.export_count, g.name_count)?;
    }

    writeln!(out, "\nnames ({}) at {:#x}", pkg.names.len(), s.name_offset)?;
    for (i, n) in pkg.names.iter().enumerate() {
        writeln!(out, "{i:6} {:#010x} {}", n.flags, n.text)?;
    }

    writeln!(out, "\nimports ({}) at {:#x}", pkg.imports.len(), s.import_offset)?;
    for (i, imp) in pkg.imports.iter().enumerate() {
        writeln!(
            out,
            "{:6} {}.{} {} outer {}",
            -(i as i64) - 1,
            pkg.name(imp.class_package),
            pkg.name(imp.class_name),
            pkg.name(imp.object_name),
            object_name(pkg, imp.package_index),
        )?;
    }

    writeln!(out, "\nexports ({}) at {:#x}", pkg.exports.len(), s.export_offset)?;
    for (i, exp) in pkg.exports.iter().enumerate() {
        writeln!(
            out,
            "{:6} {} {} super {} outer {} flags {:#010x} data {:#x}+{:#x}",
            i + 1,
            p2_script::class_name(pkg, exp),
            pkg.name(exp.object_name),
            object_name(pkg, exp.super_index),
            object_name(pkg, exp.package_index),
            exp.object_flags,
            exp.serial_offset,
            exp.serial_size,
        )?;
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dump_core_u() {
        let Some(dir) = std::env::var_os("P2_GAME_DIR") else {
            eprintln!("P2_GAME_DIR unset, skipping");
            return;
        };
        let data = std::fs::read(Path::new(&dir).join("System/Core.u")).unwrap();
        let pkg = Package::parse(&data).unwrap();
        let mut out = Vec::new();
        dump(&pkg, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("version 118 licensee 2"));
        assert!(!text.contains("<invalid>"));
    }
}
