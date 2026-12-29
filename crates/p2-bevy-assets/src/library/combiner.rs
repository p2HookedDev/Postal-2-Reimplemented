use super::*;
use super::materials::wet_picture;
use p2_assets::StopKind;
use p2_assets::combiner::{CombinerNode, Input, MAX_STAGES, Mask, stage_program};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StagePicture {
    pub texture: (PackageId, usize),
    pub cube: bool,
    pub wet: Option<(PackageId, usize)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StageInput {
    pub picture: StagePicture,
    pub uv: Vec<UvModifier>,
    pub uv_stream: Option<u8>,
    pub env_map: Option<u8>,
}

impl Game {
    pub fn combiner_program(&mut self, combiner: (PackageId, usize)) -> Option<StageProgram<StageInput>> {
        if let Some(program) = self.stage_programs.get(&combiner) {
            return program.clone();
        }
        let program = self.combiner_node(combiner.0, combiner.1, 0, &RenderState::default()).and_then(|node| stage_program(&node).ok());
        Arc::make_mut(&mut self.stage_programs).insert(combiner, program.clone());
        program
    }

    fn combiner_node(&mut self, id: PackageId, export: usize, depth: usize, above: &RenderState) -> Option<CombinerNode<StageInput>> {
        if depth > MAX_STAGES {
            return None;
        }
        let combiner = self.combiner_at(id, export)?;
        let mask = match combiner.mask {
            0 => Mask::None,
            mask if mask == combiner.material1 => Mask::Material1,
            mask if mask == combiner.material2 => Mask::Material2,
            mask => Mask::Other(self.combiner_input(id, mask, depth, above)),
        };
        let (material1, material2) = (self.combiner_input(id, combiner.material1, depth, above), self.combiner_input(id, combiner.material2, depth, above));
        Some(CombinerNode { material1, material2, mask, ops: combiner.ops })
    }

    fn combiner_input(&mut self, id: PackageId, material: i32, depth: usize, above: &RenderState) -> Input<StageInput> {
        if material == 0 {
            return Input::Missing;
        }
        let mut state = RenderState::default();
        let Some(walk) = self.base_texture_export(id, material, &mut state, MaterialWalk::ModifiersOnly) else { return Input::Unsupported };
        if !state.coords_named {
            (state.uv_stream, state.env_map) = (above.uv_stream, above.env_map);
        }
        if !above.uv.is_empty() {
            state.uv = UvModifier::inherited(&above.uv, state.coords_named).copied().chain(state.uv).collect();
        }
        if let Some((package, export, kind)) = walk.stop {
            return match kind {
                StopKind::Combiner => self.combiner_node(package, export, depth + 1, &state).map_or(Input::Unsupported, |node| Input::Combiner(Box::new(node))),
                StopKind::Constant(color) => Input::Constant(color),
                StopKind::VertexColor => Input::VertexColor,
                StopKind::Shader => Input::Unsupported,
            };
        }
        let (texture, cube) = match (walk.cube, walk.texture) {
            (Some(cube), _) => (cube, true),
            (None, Some(texture)) => (texture, false),
            (None, None) => return Input::Unsupported,
        };
        let picture = StagePicture { texture, cube, wet: walk.wet };
        Input::Bitmap(StageInput { picture, uv: state.uv, uv_stream: state.uv_stream, env_map: state.env_map })
    }

    pub fn stage_image(&mut self, picture: StagePicture) -> Option<Picture> {
        if picture.cube {
            let cube = SpecularSource { image: picture.texture, combine: None, cube: true, env_map: None, mask: SpecularMask::None, tint: None };
            return self.specular_image(cube);
        }
        if let Some(wet) = self.wet_source(TextureSource { texture: Some(picture.texture), wet: picture.wet, ..TextureSource::default() }) {
            return wet_picture(wet);
        }
        self.bitmap_picture(picture.texture, TextureDecode::Keep)
    }
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-assets/library/combiner.rs"]
mod tests;
