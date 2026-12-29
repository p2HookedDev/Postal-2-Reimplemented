use bevy::image::Image;
use p2_assets::{read_actor_location, read_actor_rotation, read_level, read_model};
use p2_math::Vector;
use p2_package::PackageId;
use p2_script::Source;

use p2_bevy_assets::library::Game;
use p2_render::hud::canvas::ProgressBar;

const BAR_MATERIAL: &str = "ProgressBarFinal";

pub(crate) fn read_progress_bar(game: &mut Game, entry: PackageId) -> Option<(ProgressBar, Image)> {
    let (view, rotation, polygon) = {
        let (pkg, data) = game.data(entry);
        let class = |i: usize| pkg.object_name(pkg.exports[i].class_index);
        let view = (0..pkg.exports.len()).find(|&i| class(i) == Some("LevelLoadingView"))?;
        let level = (0..pkg.exports.len()).find(|&i| class(i) == Some("Level"))?;
        let (source, mut objects) = (Source { package: pkg, data }, game.objects());
        let location = read_actor_location(&mut objects, source, view).ok()?;
        let rotation = read_actor_rotation(&mut objects, source, view).ok()?;
        let level = read_level(pkg, data, &pkg.exports[level]).ok()?;
        let model = pkg.exports.get(usize::try_from(level.model - 1).ok()?)?;
        let model = read_model(pkg, data, model).ok()?;
        let polygon = model.polygons().into_iter().find(|p| pkg.object_name(p.material) == Some(BAR_MATERIAL))?;
        (location, rotation, polygon)
    };
    let (image, state) = game.ui_texture(entry, polygon.material)?;
    let size = image.size().as_vec2();
    let size = [size.x.max(1.0), size.y.max(1.0)];
    let [forward, right, up] = rotation.axes();
    let corners = polygon
        .positions
        .iter()
        .map(|p| {
            let d = Vector::from(*p) - view;
            [d.dot(right), d.dot(up), d.dot(forward)]
        })
        .collect();
    let uvs = polygon.uvs.iter().map(|uv| [uv[0] / size[0], uv[1] / size[1]]).collect();
    Some((ProgressBar { corners, uvs, uv: state.uv, size }, image))
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-bevy-host/map/hud/loading.rs"]
mod tests;
