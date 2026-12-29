use bevy_egui::egui;
use p2_assets::{UvModifier, uv_matrix};

const FOV: f32 = 85.0;

const MAX_PROGRESS: f32 = 0.99;

pub struct ProgressBar {
    pub corners: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub uv: Vec<UvModifier>,
    pub size: [f32; 2],
}

impl ProgressBar {
    pub fn mesh(&self, rect: egui::Rect, progress: f32, texture: egui::TextureId) -> egui::Mesh {
        let scale = rect.height() * 4.0 / 3.0 / 2.0 / (FOV.to_radians() / 2.0).tan();
        let m = uv_matrix(&self.uv, f64::from(progress.min(MAX_PROGRESS)), self.size);
        let mut mesh = egui::Mesh::with_texture(texture);
        for (corner, uv) in self.corners.iter().zip(&self.uvs) {
            let z = corner[2].max(1.0);
            let pos = rect.center() + egui::vec2(corner[0] / z * scale, -corner[1] / z * scale);
            let u = m[0][0] * uv[0] + m[0][1] * uv[1] + m[0][2];
            let v = m[1][0] * uv[0] + m[1][1] * uv[1] + m[1][2];
            mesh.vertices.push(egui::epaint::Vertex { pos, uv: egui::pos2(u, v), color: egui::Color32::WHITE });
        }
        for i in 1..self.corners.len().saturating_sub(1) as u32 {
            mesh.indices.extend([0, i, i + 1]);
        }
        mesh
    }
}

#[cfg(test)]
#[path = "../../../../p2-tests/unit/p2-render/hud/canvas/progress.rs"]
mod tests;
