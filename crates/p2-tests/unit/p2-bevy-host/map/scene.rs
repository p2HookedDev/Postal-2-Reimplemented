use std::path::PathBuf;

use p2_assets::{Blending, MeshActor, mip_rgba, read_mesh_actor, read_model, read_static_mesh_instance, read_texture};
use p2_script::{Objects, Source};
use p2_render_cpu::{MeshLight, instance_fits};
use p2_bevy_assets::TextureDecode;

use super::*;
use p2_render::effects::decal_tag::{ALPHA_TEST, PROJECTOR, TAGGED};
use p2_render::lighting::actor_light::mesh_sphere;

#[test]
fn the_scene_and_vm_share_packages_added_while_starting_the_level() {
    use p2_test_package::{PackageBuilder, TestDir};
    use p2_unreal::Value;
    let dir = TestDir::new("start-packages");
    let mut assets = PackageBuilder::new("Late");
    assets.class("Floor", None);
    std::fs::write(dir.join("Late.u"), assets.bytes()).unwrap();
    std::fs::write(dir.join("Building.u"), PackageBuilder::new("Building").bytes()).unwrap();
    let mut loader = Loader::new(&dir, &["*.u".into()]).unwrap();
    let id = loader.load("Building").unwrap();
    let loader = Arc::new(loader);
    let mut vm = Vm::new(Arc::clone(&loader));
    let class = vm.stub("Core.Class", "Class");
    let mut args = [Value::Str("Late.Floor".into()), Value::Object(Some(class))];
    vm.call_native("DynamicLoadObject", None, &mut args).unwrap();
    assert!(loader.loaded_id("Late").is_none());
    let late = vm.loader().loaded_id("Late").unwrap();
    let started = StartedVm { vm, id, player: None, entry_failure: None, script_errors: 0 };
    let (vm, scene, _) = read_map_actors(started, loader.package(id)).played;
    assert_eq!(scene.loaded_id("Late"), Some(late));
    assert!(scene.shares_packages(vm.loader()));
}

fn mesh_placement(loader: &Loader, actor: &MeshActor) -> ((PackageId, i32), MeshPlacement) {
    let mesh = (loader.id_of(actor.mesh_package).unwrap(), actor.static_mesh);
    (mesh, MeshPlacement { location: actor.location, rotation: actor.rotation, scale: actor.scale, pre_pivot: actor.pre_pivot })
}

#[test]
fn splat_surface_lies_inside_the_decal_box() {
    let local = projector_box([100.0, 200.0, 50.0].into(), [-16384, 0, 0].into(), 64.0, (-2.0, 32.0)).to_matrix().inverse();
    let surface = local.transform_point3(Vec3::new(100.0, 50.0, 200.0));
    assert!(surface.z.abs() < 0.5 - 1.0 / 34.0 + 1e-4, "surface at local z {}", surface.z);
    assert!((local.transform_point3(Vec3::new(100.0, 50.0 - 32.0, 200.0)).z + 0.5).abs() < 1e-4);
    assert!((local.transform_point3(Vec3::new(132.0, 50.0, 200.0)).y.abs() - 0.5).abs() < 1e-4);
}

#[test]
#[ignore = "survey: prints only"]
fn splat_textures_survey() {
    let Some(root) = std::env::var_os("P2_GAME_DIR").map(PathBuf::from) else { return };
    let mut library = Library::new(p2_host::game_dir::user_data());
    let map = Path::new("Maps").join("Suburbs-3.fuk").display().to_string();
    let (game, _) = library.open(&root, &map).unwrap();
    for (path, blending) in [
        ("nathans.Skins.bloodsplatblend1", 1),
        ("nathans.Skins.bloodsplatblend5", 1),
        ("nathans.Skins.blooddripblend1", 1),
        ("nathans.skins.pistolhitblend", 2),
        ("nathans.skins.shotgunhitblend1", 2),
    ] {
        let Some((package, export)) = game.export_by_path(path) else {
            eprintln!("{path}: not found");
            continue;
        };
        let texture = game.material_texture(package, export_reference(export), TextureDecode::Rgba).expect("texture");
        let data = texture.picture.image().data.clone().unwrap_or_default();
        let size = texture.picture.image().texture_descriptor.size;
        let texels = (size.width * size.height) as usize;
        let mean = |data: &[u8], filter: &dyn Fn(&[u8]) -> bool| {
            let picked: Vec<&[u8]> = data[..texels * 4].chunks(4).filter(|t| filter(t)).collect();
            let n = picked.len().max(1) as f32;
            let m = [0, 1, 2, 3].map(|c| picked.iter().map(|t| f32::from(t[c])).sum::<f32>() / n);
            (picked.len(), m.map(|v| v.round()))
        };
        eprintln!(
            "{path}: {:?} {}x{}, state {:?}; texels alpha < 128 {:?}, alpha >= 128 {:?}; all {:?}; projector blending {blending}",
            texture.picture.image().texture_descriptor.format,
            size.width,
            size.height,
            texture.state.blending,
            mean(&data, &|t| t[3] < 128),
            mean(&data, &|t| t[3] >= 128),
            mean(&data, &|_| true),
        );
    }
}

fn saved_light<'a>(objects: &mut Objects<'a, Loader>, src: Source<'a>, reference: i32) -> Option<MeshLight> {
    let index = usize::try_from(reference - 1).ok()?;
    let export = src.package.exports.get(index)?;
    if src.package.object_name(export.class_index) != Some("Light") {
        return None;
    }
    let object = objects.read(src, index).ok()?;
    Some(MeshLight {
        location: object.vector("Location").into(),
        rotation: object.rotator("Rotation").into(),
        light_type: p2_render_cpu::LightType::from_byte(object.byte("LightType")),
        period: object.byte("LightPeriod"),
        phase: object.byte("LightPhase"),
        effect: p2_render_cpu::LightEffect::from_byte(object.byte("LightEffect")),
        brightness: object.float("LightBrightness"),
        hue: object.byte("LightHue"),
        saturation: object.byte("LightSaturation"),
        radius: object.float("LightRadius"),
        cone: object.byte("LightCone"),
        dynamic: object.bool("bDynamicLight"),
        ..MeshLight::default()
    })
}

fn saved_ambient<'a>(objects: &mut Objects<'a, Loader>, src: Source<'a>, zone_actor: i32, info: usize) -> [f32; 3] {
    let export = usize::try_from(zone_actor - 1).ok().filter(|&index| index < src.package.exports.len()).unwrap_or(info);
    let object = objects.read(src, export).unwrap();
    p2_render_cpu::hsv_color(object.byte("AmbientHue"), object.byte("AmbientSaturation"), object.byte("AmbientBrightness"))
}

fn saved_environment(loader: &Loader, src: Source<'_>, model: &Model) -> LightEnvironment {
    let mut objects = Objects::new(loader);
    let info = src.package.exports.iter().position(|e| src.package.object_name(e.class_index) == Some("LevelInfo")).unwrap();
    let zone_ambients = model.zones.iter().map(|zone| saved_ambient(&mut objects, src, zone.actor, info)).collect();
    let lights = (1..=src.package.exports.len() as i32).filter_map(|r| saved_light(&mut objects, src, r).map(|l| (r, l))).collect();
    LightEnvironment::new(lights, zone_ambients, 1.0)
}

#[test]
fn suburbs3_static_meshes_not_black() {
    let Some(dir) = std::env::var_os("P2_GAME_DIR").map(PathBuf::from) else { return };
    let mut loader = Loader::open(&dir.join("System")).unwrap();
    loader.load_scripts().unwrap();
    let map = loader.load("Suburbs-3").unwrap();
    let (environment, model) = {
        let LoadedPackage { package: pkg, data, .. } = loader.package(map);
        let level = pkg.exports.iter().find(|e| pkg.object_name(e.class_index) == Some("Level")).unwrap();
        let level = read_level(pkg, data, level).unwrap();
        let model = read_model(pkg, data, &pkg.exports[level.model as usize - 1]).unwrap();
        (saved_environment(&loader, Source { package: pkg, data }, &model), model)
    };
    let (mut lit, mut relit, mut black_before, mut black_after, mut dark_zone) = (0, 0, 0, 0, 0);
    let mean = |colors: &[[u8; 4]], scale: f32| {
        colors.iter().map(|c| c[..3].iter().map(|&b| f32::from(b) * scale).sum::<f32>() / 3.0).sum::<f32>() / colors.len().max(1) as f32
    };
    let exports = loader.package(map).package.exports.len();
    for index in 0..exports {
        let (mesh, placement, instance) = {
            let LoadedPackage { package: pkg, data, .. } = loader.package(map);
            let export = &pkg.exports[index];
            if export.serial_size == 0 || pkg.object_name(export.class_index) == Some("SoundThing") {
                continue;
            }
            let Ok(Some(actor)) = read_mesh_actor(&mut Objects::new(&loader), Source { package: pkg, data }, index) else { continue };
            if actor.instance <= 0 || actor.unlit {
                continue;
            }
            let instance = read_static_mesh_instance(pkg, data, &pkg.exports[actor.instance as usize - 1]).unwrap();
            let (mesh, placement) = mesh_placement(&loader, &actor);
            (mesh, placement, instance)
        };
        let Some(resolved) = loader.resolve(mesh.0, mesh.1).ok().flatten() else { continue };
        let LoadedPackage { package: pkg, data, .. } = loader.package(resolved.package);
        let mesh = read_static_mesh(pkg, data, &pkg.exports[resolved.export.unwrap()]).unwrap();
        let lighting = MeshLighting { placement, zone: p2_collision::point_zone(&model, placement.location), glow: 0, special_lit: false, baked: false };
        if instance.colors.len() != mesh.positions.len() {
            continue;
        }
        let colors = environment.mesh_colors(&model, &mesh, mesh_sphere(&mesh), Some(&instance), &lighting, 0.0);
        lit += 1;
        let lights: Vec<_> = instance.lights.iter().map(|l| environment.lights.get(&l.actor).copied()).collect();
        relit += usize::from(p2_render_cpu::needs_relight(&instance, &lights));
        black_before += usize::from(mean(&instance.colors, 1.0) < 32.0);
        if mean(&colors, 2.0) < 32.0 {
            black_after += 1;
            let zone = environment.zone_ambients.get(usize::from(lighting.zone)).copied().unwrap_or_default();
            dark_zone += usize::from(zone.iter().all(|&c| c * 255.0 < 1.0));
        }
    }
    eprintln!(
        "{lit} lit actors, {relit} relit; near black: {black_before} before, {black_after} after ({dark_zone} in zones without ambient)"
    );
    assert!(lit > 1000 && relit > 50, "{lit} {relit}");
    assert!(black_after * 5 < black_before, "{black_after} of {black_before}");
    assert_eq!(dark_zone, black_after, "near-black actors in a zone with ambient light");
}

#[test]
fn suburbs3_brightness_balance() {
    let Some(dir) = std::env::var_os("P2_GAME_DIR").map(PathBuf::from) else { return };
    let mut loader = Loader::open(&dir.join("System")).unwrap();
    loader.load_scripts().unwrap();
    let map = loader.load("Suburbs-3").unwrap();
    let shown = |c: &[u8]| c[..3].iter().map(|&b| (2.0 * f64::from(b)).min(255.0)).sum::<f64>() / 3.0;
    let mean_shown = |colors: &[[u8; 4]]| colors.iter().map(|c| shown(c)).sum::<f64>() / colors.len().max(1) as f64;
    let (model, environment, exports, bsp, terrain) = {
        let LoadedPackage { package: pkg, data, .. } = loader.package(map);
        let level = pkg.exports.iter().find(|e| pkg.object_name(e.class_index) == Some("Level")).unwrap();
        let level = read_level(pkg, data, level).unwrap();
        let model = read_model(pkg, data, &pkg.exports[level.model as usize - 1]).unwrap();
        let atlases: Vec<_> = model.light_map_textures.iter().map(|a| a.texture().and_then(|t| mip_rgba(&t, 0, None))).collect();
        let mut texels = Vec::new();
        for polygon in model.polygons() {
            let Some((atlas, uvs)) = model.light_map_uvs(&polygon) else { continue };
            let Some(Some((w, h, atlas))) = atlases.get(atlas) else { continue };
            let (w, h) = (*w as usize, *h as usize);
            texels.extend(uvs.iter().map(|&[u, v]| atlas[((v * h as f32) as usize).min(h - 1) * w + ((u * w as f32) as usize).min(w - 1)]));
        }
        let mut layouts = p2_script::Layouts::new(&loader);
        let terrain: Vec<[u8; 4]> = (pkg.exports.iter().enumerate())
            .filter(|(_, export)| pkg.object_name(export.class_index) == Some("TerrainInfo"))
            .flat_map(|(index, export)| {
                let layout = layouts.class_layout(Source { package: pkg, data }, index).unwrap();
                read_terrain(pkg, data, export, &layout).unwrap().vertex_colors
            })
            .collect();
        let environment = saved_environment(&loader, Source { package: pkg, data }, &model);
        (model, environment, pkg.exports.len(), mean_shown(&texels), mean_shown(&terrain))
    };
    let (mut lit, mut lit_sum, mut ambient_only, mut ambient_sum) = (0, 0.0, 0, 0.0);
    for index in 0..exports {
        let (mesh, placement, instance) = {
            let LoadedPackage { package: pkg, data, .. } = loader.package(map);
            let export = &pkg.exports[index];
            if export.serial_size == 0 || pkg.object_name(export.class_index) == Some("SoundThing") {
                continue;
            }
            let Ok(Some(actor)) = read_mesh_actor(&mut Objects::new(&loader), Source { package: pkg, data }, index) else { continue };
            if actor.unlit {
                continue;
            }
            let instance = (actor.instance > 0)
                .then(|| read_static_mesh_instance(pkg, data, &pkg.exports[actor.instance as usize - 1]).unwrap());
            let (mesh, placement) = mesh_placement(&loader, &actor);
            (mesh, placement, instance)
        };
        let Some(resolved) = loader.resolve(mesh.0, mesh.1).ok().flatten() else { continue };
        let LoadedPackage { package: pkg, data, .. } = loader.package(resolved.package);
        let mesh = read_static_mesh(pkg, data, &pkg.exports[resolved.export.unwrap()]).unwrap();
        let lighting = MeshLighting { placement, zone: p2_collision::point_zone(&model, placement.location), glow: 0, special_lit: false, baked: false };
        let drawn = mean_shown(&environment.mesh_colors(&model, &mesh, mesh_sphere(&mesh), instance.as_ref(), &lighting, 0.0));
        if instance.is_some_and(|i| i.colors.len() == mesh.positions.len()) {
            (lit, lit_sum) = (lit + 1, lit_sum + drawn);
        } else {
            (ambient_only, ambient_sum) = (ambient_only + 1, ambient_sum + drawn);
        }
    }
    let (statics, ambient) = (lit_sum / f64::from(lit), ambient_sum / f64::from(ambient_only));
    eprintln!(
        "shown at 2x: BSP {bsp:.1}, terrain {terrain:.1}, {lit} lit static meshes {statics:.1}, {ambient_only} with ambient only {ambient:.1}"
    );
    assert!(lit > 1000 && ambient_only > 100, "{lit} {ambient_only}");
    assert!(bsp < statics && statics < terrain, "BSP {bsp}, static meshes {statics}, terrain {terrain}");
}

#[test]
fn props_without_baked_light_not_black() {
    let Some(dir) = std::env::var_os("P2_GAME_DIR").map(PathBuf::from) else { return };
    let mut loader = Loader::open(&dir.join("System")).unwrap();
    loader.load_scripts().unwrap();
    for map_name in ["Suburbs-3", "Church"] {
        let map = loader.load(map_name).unwrap();
        let (environment, model) = {
            let LoadedPackage { package: pkg, data, .. } = loader.package(map);
            let level = pkg.exports.iter().find(|e| pkg.object_name(e.class_index) == Some("Level")).unwrap();
            let level = read_level(pkg, data, level).unwrap();
            let model = read_model(pkg, data, &pkg.exports[level.model as usize - 1]).unwrap();
            (saved_environment(&loader, Source { package: pkg, data }, &model), model)
        };
        let shown = |colors: &[[u8; 4]]| {
            colors.iter().map(|c| c[..3].iter().map(|&b| (2.0 * f32::from(b)).min(255.0)).sum::<f32>() / 3.0).sum::<f32>()
                / colors.len().max(1) as f32
        };
        let exports = loader.package(map).package.exports.len();
        let (mut statics, mut props) = (Vec::new(), Vec::new());
        for index in 0..exports {
            let (mesh, placement, instance, class) = {
                let LoadedPackage { package: pkg, data, .. } = loader.package(map);
                let export = &pkg.exports[index];
                if export.serial_size == 0 || pkg.object_name(export.class_index) == Some("SoundThing") {
                    continue;
                }
                let Ok(Some(actor)) = read_mesh_actor(&mut Objects::new(&loader), Source { package: pkg, data }, index) else { continue };
                if actor.unlit {
                    continue;
                }
                let instance = (actor.instance > 0).then(|| read_static_mesh_instance(pkg, data, &pkg.exports[actor.instance as usize - 1]).unwrap());
                let (mesh, placement) = mesh_placement(&loader, &actor);
                (mesh, placement, instance, pkg.object_name(export.class_index).unwrap_or("?").to_owned())
            };
            let Some(resolved) = loader.resolve(mesh.0, mesh.1).ok().flatten() else { continue };
            let LoadedPackage { package: pkg, data, .. } = loader.package(resolved.package);
            let mesh = read_static_mesh(pkg, data, &pkg.exports[resolved.export.unwrap()]).unwrap();
            let lighting = MeshLighting { placement, zone: p2_collision::point_zone(&model, placement.location), glow: 0, special_lit: false, baked: false };
            let after = shown(&environment.mesh_colors(&model, &mesh, mesh_sphere(&mesh), instance.as_ref(), &lighting, 0.0));
            if instance.as_ref().is_some_and(|instance| instance_fits(&mesh, instance)) {
                statics.push((placement.location, after));
                continue;
            }
            let ambient = environment.ambient(lighting.zone, 0.0).map(|c| (c * 255.0).floor().min(255.0));
            let before = ambient.iter().map(|&c| (2.0 * c).min(255.0)).sum::<f32>() / 3.0;
            props.push((class, placement.location, before, after));
        }
        let near = |at: [f32; 3]| {
            let around: Vec<f32> = statics
                .iter()
                .filter(|(p, _)| (0..3).map(|i| (p[i] - at[i]).powi(2)).sum::<f32>() < 1000.0f32.powi(2))
                .map(|&(_, b)| b)
                .collect();
            (!around.is_empty()).then(|| around.iter().sum::<f32>() / around.len() as f32)
        };
        let black_before = props.iter().filter(|p| p.2 < 32.0).count();
        let black_after = props.iter().filter(|p| p.3 < 32.0).count();
        let dark: Vec<_> = props.iter().filter(|p| p.3 < 32.0 && near(p.1.into()).is_some_and(|b| b >= 64.0)).collect();
        if !dark.is_empty() {
            eprintln!("  dark among lit: {dark:?}");
        }
        let dark_among_lit = dark.len();
        let (mut prop_sum, mut static_sum, mut paired) = (0.0, 0.0, 0);
        for p in &props {
            if let Some(b) = near(p.1.into()) {
                (prop_sum, static_sum, paired) = (prop_sum + p.3, static_sum + b, paired + 1);
            }
        }
        let mut classes: HashMap<&str, usize> = HashMap::new();
        for p in &props {
            *classes.entry(p.0.as_str()).or_default() += 1;
        }
        let mean = |f: &dyn Fn(&(String, Vector, f32, f32)) -> f32| props.iter().map(f).sum::<f32>() / props.len().max(1) as f32;
        eprintln!(
            "{map_name}: {} props without baked light ({classes:?}); mean shown {:.1} before, {:.1} after; near black {black_before} before, {black_after} after, {dark_among_lit} among lit static meshes; {paired} with static meshes within 1000: props {:.1}, static meshes {:.1}",
            props.len(),
            mean(&|p| p.2),
            mean(&|p| p.3),
            prop_sum / paired.max(1) as f32,
            static_sum / paired.max(1) as f32,
        );
        assert!(!props.is_empty());
        assert!(black_after <= black_before, "{black_after} > {black_before}");
        assert!(dark_among_lit * 100 <= props.len(), "{dark_among_lit} props near black among lit static meshes");
    }
}

#[test]
fn window_alpha_from_opacity_mask() {
    let Some(root) = std::env::var_os("P2_GAME_DIR").map(PathBuf::from) else { return };
    let mut library = Library::new(p2_host::game_dir::user_data());
    let map = Path::new("Maps").join("Suburbs-3.fuk").display().to_string();
    let (game, _) = library.open(&root, &map).unwrap();
    let (package, export) = game.export_by_path("P2R_Tex_D.window_house_innertrans").expect("window shader");
    let drawn = game.material_texture(package, export_reference(export), TextureDecode::Keep).expect("window texture");
    assert_eq!(drawn.state.blending, Some(Blending::Alpha));
    let decoded = |game: &mut Game, path: &str| {
        let (package, export) = game.export_by_path(path).unwrap();
        let (package, data) = game.data(package);
        let source = Source { package, data };
        mip_rgba(&read_texture(&mut game.objects(), source, export).unwrap(), 0, None).unwrap()
    };
    let (width, height, diffuse) = decoded(game, "STV-3.window-house");
    let (_, _, mask) = decoded(game, "P2R_Tex_D.window_house_innermask");
    assert_eq!(drawn.picture.image().texture_descriptor.size.width, width);
    let data = drawn.picture.image().data.as_ref().unwrap();
    let texels = (width * height) as usize;
    let drawn: Vec<&[u8]> = data[..texels * 4].chunks(4).collect();
    let differs = diffuse.iter().zip(&mask).filter(|(d, m)| d[3] != m[3]).count();
    eprintln!("{differs} of {texels} texels: the diffuse's own alpha differs from the mask's");
    assert!(drawn.iter().zip(&mask).all(|(d, m)| d[3] == m[3]));
    assert!(drawn.iter().zip(&diffuse).all(|(d, c)| d[..3] == c[..3]));
}
#[test]
fn a_projector_gradient_spans_the_inner_rows_over_the_trace() {
    let column: Vec<[u8; 4]> = (0..64u8).map(|row| [127, 127, 127, 255 - row * 4]).collect();
    let fade = projectors::gradient_fade(&column, 1000, (-2.0, 1000.0));
    assert!(fade.windows(2).all(|pair| pair[0][3] >= pair[1][3]));
    let (near, far) = (fade[0][3], fade[fade.len() - 1][3]);
    assert!((251..=253).contains(&near) && (4..=7).contains(&far), "{near} {far}");
    assert!(fade.iter().all(|texel| texel[..3] == [127; 3]));
}

#[test]
fn projector_tag_takes_the_innermost_final_blend() {
    let projector = |material_blending| ProjectorActor {
        texture: String::new(),
        location: Vector::default(),
        rotation: Rotator::default(),
        draw_scale: 1.0,
        max_trace: 100,
        fov: 0,
        blending: ProjectorBlending::Add,
        material_blending,
        targets: crate::actors::ProjectTargets(0),
        tagged: false,
        follows: None,
        life: 0.0,
        gradient: None,
        bsp_clip: p2_unreal::projector::BspClip::Frustum,
        particles: None,
    };
    let splat =Some(FinalBlend { blending: FrameBufferBlending::AlphaBlend, alpha_ref: Some(10) });
    assert_eq!(projector_tag(&projector(ProjectorBlending::None), splat), PROJECTOR | ALPHA_TEST | 10 << 22 | 2);
    assert_eq!(projector_tag(&projector(ProjectorBlending::Modulate), splat), PROJECTOR | 1 << 8 | 4);
    assert_eq!(projector_tag(&projector(ProjectorBlending::None), None), PROJECTOR | 4);
    assert_eq!(projector_tag(&ProjectorActor { tagged: true, ..projector(ProjectorBlending::None) }, None), PROJECTOR | TAGGED | 4);
}

#[test]
fn an_unclipped_projection_runs_on_along_its_bsp_polygons_alone() {
    use crate::actors::{PROJECT_BSP, PROJECT_ON_UNLIT, PROJECT_STATIC_MESH};
    use p2_render::effects::decal_tag::TARGETS_SHIFT;
    let wall = [[-50.0, 0.0, -10.0], [300.0, 0.0, -10.0], [300.0, 0.0, 10.0], [-50.0, 0.0, 10.0]];
    let surface = p2_assets::BspSurface { material: 0, poly_flags: 0, base: 0, normal: 0, texture_u: 0, texture_v: 0, brush_poly: None, actor: 0, plane: [0.0; 4], light_map_scale: 1.0 };
    let node = p2_assets::BspNode {
        plane: [0.0; 4],
        node_flags: 0,
        vert_pool: 0,
        surface: 0,
        back: None,
        front: None,
        coplanar: None,
        collision_bound: None,
        render_bound: None,
        zones: [0; 2],
        num_vertices: 4,
        leaves: [0; 2],
        section: None,
        first_vertex: 0,
        light_map: None,
    };
    let model = Model {
        points: wall.to_vec(),
        verts: (0..4).map(|point| p2_assets::Vert { point, side: None }).collect(),
        surfaces: vec![surface],
        nodes: vec![node],
        ..Default::default()
    };
    let projector = |bsp_clip| ProjectorActor {
        texture: String::new(),
        location: Vector::default(),
        rotation: Rotator::default(),
        draw_scale: 1.0,
        max_trace: 100,
        fov: 0,
        blending: ProjectorBlending::Modulate,
        material_blending: ProjectorBlending::None,
        targets: crate::actors::ProjectTargets(PROJECT_BSP | PROJECT_STATIC_MESH),
        tagged: false,
        follows: None,
        life: 0.0,
        gradient: None,
        bsp_clip,
        particles: None,
    };
    let spans = |bsp_clip| projector_spans(&projector(bsp_clip), Vec2::splat(64.0), Some(&model));
    let whole = spans(p2_unreal::projector::BspClip::WholePolygon);
    let near = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    assert!((whole.side - 64.0).abs() < 1e-3 && near(whole.frustum, (-2.0, 100.0)), "{whole:?}");
    assert!(whole.bsp_only.len() == 2 && near(whole.bsp_only[0], (-50.0, -2.0)) && near(whole.bsp_only[1], (100.0, 300.0)), "{whole:?}");
    assert!(spans(p2_unreal::projector::BspClip::Frustum).bsp_only.is_empty());
    let tag = PROJECTOR | u32::from(PROJECT_BSP | PROJECT_STATIC_MESH | PROJECT_ON_UNLIT) << TARGETS_SHIFT;
    assert_eq!(bsp_only(tag), PROJECTOR | u32::from(PROJECT_BSP | PROJECT_ON_UNLIT) << TARGETS_SHIFT);
}

#[test]
fn textureless_invisible_shader_hides_its_section() {
    let Some(root) = std::env::var_os("P2_GAME_DIR").map(PathBuf::from) else { return };
    let mut library = Library::new(p2_host::game_dir::user_data());
    let map = Path::new("Maps").join("Suburbs-3.fuk").display().to_string();
    let (game, _) = library.open(&root, &map).unwrap();
    let (package, export) = game.export_by_path("P2R_Tex_D.Weapons.fake").expect("protest sign's invisible shader");
    let drawn = game.material_texture(package, export_reference(export), TextureDecode::Keep).expect("invisible section");
    assert_eq!(drawn.state.blending, Some(Blending::Invisible));
}

#[test]
fn the_mesh_default_wins_when_two_sets_share_every_bone() {
    use p2_assets::{AnalogTrack, AnimSequence, NamedBone};
    use p2_test_package::PackageBuilder;

    let mut p = PackageBuilder::new("Preview");
    let class = p.class("MeshAnimation", None);
    let preferred = p.object(class, "DefaultSet");
    let later = p.object(class, "AnotherSet");
    let root = p.name("Root");
    let tip = p.name("Tip");
    let idle = p.name("Idle");
    let other = p.name("Other");
    let pkg = Package::parse(&p.bytes()).unwrap();
    let mut mesh = AnimatedMesh::two_bones().mesh;
    let body = Arc::get_mut(&mut mesh).unwrap();
    body.default_animation = preferred;
    body.bones[0].name = root;
    body.bones[1].name = tip;
    let set = |name| Arc::new(MeshAnimation {
        version: 1,
        bones: vec![NamedBone { name: root, flags: 0, parent: 0 }, NamedBone { name: tip, flags: 0, parent: 0 }],
        sequences: vec![AnimSequence {
            name, groups: Vec::new(), start_frame: 0, num_frames: 2, rate: 1.0, notifies: Vec::new(), root_speed: Vector::ZERO,
            track_time: 2.0, start_bone: 0, flags: 0, bone_indices: Vec::new(), tracks: Vec::new(), root_track: AnalogTrack::default(),
        }],
    });
    let sets = [(preferred, set(idle)), (later, set(other))];
    let item = mesh_sections::bind_mesh(&pkg, &sets, Vec::new(), &mesh, &["idle"]);
    assert!(Arc::ptr_eq(&item.animation, &sets[0].1));
    assert_eq!(item.bone_pose(0.0).len(), 2);

    let mut mesh = Arc::clone(&item.mesh);
    Arc::make_mut(&mut mesh).default_animation = 0;
    let fallback = mesh_sections::bind_mesh(&pkg, &sets[1..], Vec::new(), &mesh, &["idle"]);
    assert!(Arc::ptr_eq(&fallback.animation, &sets[1].1));
    let unlinked = mesh_sections::bind_mesh(&pkg, &[], Vec::new(), &mesh, &["idle"]);
    assert!(unlinked.animation.sequences.is_empty());
    assert_eq!(unlinked.bone_pose(0.0), item.bone_pose(0.0));
}
