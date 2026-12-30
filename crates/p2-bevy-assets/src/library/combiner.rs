use super::*;
use p2_assets::{AlphaOperation, ColorOperation, MaterialClass, StopKind};
use p2_assets::combiner::{Combine, CombinerNode, Input, MAX_STAGES, Mask, Source as Argument, StageOp, stage_program};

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

struct Branch<'a> {
    combiner: MaterialId,
    depth: usize,
    switched: bool,
    parent: Option<&'a Self>,
}

impl Branch<'_> {
    const fn root(combiner: MaterialId) -> Self {
        Self { combiner, depth: 0, switched: false, parent: None }
    }
}

impl TextureSource {
    pub fn coverage_program(self) -> Option<StageProgram<StageInput>> {
        let specular = self.specular.filter(|_| self.base_picture == BasePicture::Coverage)?;
        let SpecularMask::Texture(mask) = specular.mask else { return None };
        let [base, mask] = [self.texture?, mask].map(|texture| {
            StageInput { picture: StagePicture { texture, cube: false, wet: None }, uv: Vec::new(), uv_stream: None, env_map: None }
        });
        StageProgram::bitmap(base).with_opacity(Input::Bitmap(mask)).ok()
    }
}

impl Game {
    pub fn combiner_program(&mut self, drawn: (PackageId, usize)) -> Option<StageProgram<StageInput>> {
        if let Some(program) = self.stage_programs.get(&drawn) {
            return program.clone();
        }
        let visits = self.switches.visits;
        let (id, export) = drawn;
        let program = match self.material_class(drawn) {
            Some(MaterialClass::Shader) => self.masked_program(id, export),
            Some(MaterialClass::Cubemap) => {
                let picture = StagePicture { texture: drawn, cube: true, wet: None };
                Some(StageProgram::bitmap(StageInput { picture, uv: Vec::new(), uv_stream: None, env_map: None }))
            }
            _ => self.combiner_node(&Branch::root(drawn), &RenderState::default()).and_then(|node| stage_program(&node).ok()),
        };
        if self.switches.visits == visits {
            Arc::make_mut(&mut self.stage_programs).insert(drawn, program.clone());
        }
        program
    }

    fn masked_program(&mut self, id: PackageId, shader: usize) -> Option<StageProgram<StageInput>> {
        let mut state = RenderState::default();
        let walk = self.base_texture_export(id, export_reference(shader), &mut state, MaterialWalk::Through, None)?;
        let layer = state.opacity?;
        let opacity = self.export_of(id, layer.material)?;
        if walk.combiner.is_some() {
            let above = RenderState::default();
            let Input::Combiner(color) = self.combiner_input(id, layer.color_input, None, &above) else { return None };
            let mask = if self.material_class(opacity) == Some(MaterialClass::ConstantColor) {
                self.combiner_input(id, layer.material, None, &above)
            } else {
                Input::Bitmap(self.plain_input(id, layer.material)?)
            };
            return stage_program(&color).ok()?.with_opacity(mask).ok();
        }
        let diffuse = self.plain_input(id, layer.color_input)?;
        let mask = if self.material_class(opacity) == Some(MaterialClass::VertexColor) {
            Input::VertexColor
        } else {
            let mask = self.plain_input(id, layer.material)?;
            let same_uv = (&diffuse.uv, diffuse.uv_stream) == (&mask.uv, mask.uv_stream);
            if same_uv && diffuse.picture.wet.is_none() && mask.picture.wet.is_none() && self.can_share_alpha(diffuse.picture.texture, mask.picture.texture) {
                return None;
            }
            Input::Bitmap(mask)
        };
        let ops = CombineOps { color: ColorOperation::Material1, alpha: AlphaOperation::Mask, invert_mask: false, modulate: 1 };
        stage_program(&CombinerNode { material1: Input::Bitmap(diffuse), material2: Input::Missing, mask: Mask::Other(mask), ops }).ok()
    }

    fn plain_input(&mut self, id: PackageId, material: i32) -> Option<StageInput> {
        let mut state = RenderState::default();
        let walk = self.base_texture_export(id, material, &mut state, MaterialWalk::ModifiersOnly, None)?;
        let plain = !self.untracked_switch(&walk) && state.opacity_override.is_none() && state.plain_coords();
        let texture = walk.texture.filter(|_| plain)?;
        if walk.wet.is_some() {
            let parsed = self.texture_at(texture.0, texture.1)?;
            if parsed.texture.format != TextureFormat::P8 || parsed.palette.is_none() {
                return None;
            }
        }
        let picture = StagePicture { texture, cube: false, wet: walk.wet };
        Some(StageInput { picture, uv: state.uv, uv_stream: state.uv_stream, env_map: None })
    }

    /// The cube's alpha is not the specularity mask.
    pub(super) fn tinted_input(&mut self, id: PackageId, export: usize) -> Option<(StageInput, [u16; 3])> {
        let combiner = self.combiner_at(id, export)?;
        if combiner.ops.color != ColorOperation::Multiply {
            return None;
        }
        let root = Branch::root((id, export));
        let inputs = [combiner.material1, combiner.material2].map(|side| self.combiner_input(id, side, Some(&root), &RenderState::default()));
        match inputs {
            [Input::Bitmap(input), Input::Constant([r, g, b, _])] | [Input::Constant([r, g, b, _]), Input::Bitmap(input)] => {
                Some((input, [r, g, b].map(|c| u16::from(c) * u16::from(combiner.ops.modulate))))
            }
            _ => None,
        }
    }

    pub(super) fn mixed_reflection(&mut self, combiner: (PackageId, usize)) -> Option<StageInput> {
        let program = self.combiner_program(combiner)?;
        let vertex = |combine: Combine| combine.op == StageOp::BlendDiffuseAlpha
            || [combine.arg1, combine.arg2].iter().any(|arg| arg.source == Argument::Diffuse);
        let mut cube = None;
        for stage in &program.stages {
            if vertex(stage.color) || vertex(stage.alpha) {
                return None;
            }
            let Some(input) = &stage.texture else { continue };
            if input.uv_stream.is_some_and(|stream| stream != 0) {
                return None;
            }
            if input.picture.cube && *cube.get_or_insert(input.picture) != input.picture {
                return None;
            }
        }
        cube?;
        if self.switches.reads.is_none() && self.has_switched_input(combiner, 0) {
            return None;
        }
        colour_textures(&program).find(|input| !input.picture.cube).cloned()
    }

    fn has_switched_input(&mut self, (id, export): (PackageId, usize), depth: usize) -> bool {
        if depth > MAX_STAGES {
            return true;
        }
        let Some(combiner) = self.combiner_at(id, export) else { return false };
        [combiner.material1, combiner.material2, combiner.mask].into_iter().any(|input| {
            let Some(walk) = self.base_texture_export(id, input, &mut RenderState::default(), MaterialWalk::ModifiersOnly, None) else { return false };
            walk.switch.is_some() || matches!(walk.stop, Some((id, export, StopKind::Combiner)) if self.has_switched_input((id, export), depth + 1))
        })
    }

    fn combiner_node(&mut self, branch: &Branch<'_>, above: &RenderState) -> Option<CombinerNode<StageInput>> {
        if branch.depth > MAX_STAGES {
            return None;
        }
        let (id, export) = branch.combiner;
        let combiner = self.combiner_at(id, export)?;
        let mask = MaskInput::of([combiner.material1, combiner.material2], (combiner.mask != 0).then_some(combiner.mask))
            .try_map(|&reference| Some(self.combiner_input(id, reference, Some(branch), above)))?;
        let [material1, material2] = [combiner.material1, combiner.material2].map(|side| self.combiner_input(id, side, Some(branch), above));
        Some(CombinerNode { material1, material2, mask, ops: combiner.ops })
    }

    fn combiner_input(&mut self, id: PackageId, material: i32, parent: Option<&Branch<'_>>, above: &RenderState) -> Input<StageInput> {
        if material == 0 {
            return Input::Missing;
        }
        let mut state = RenderState::default();
        let Some(walk) = self.base_texture_export(id, material, &mut state, MaterialWalk::ModifiersOnly, None) else { return Input::Unsupported };
        if !state.coords_named {
            (state.uv_stream, state.env_map) = (above.uv_stream, above.env_map);
        }
        if !above.uv.is_empty() {
            state.uv = UvModifier::inherited(&above.uv, state.coords_named).copied().chain(state.uv).collect();
        }
        if let Some((package, export, kind)) = walk.stop {
            return match kind {
                StopKind::Combiner => {
                    let (combiner, switched) = ((package, export), walk.switch.is_some());
                    // Only a loop that passes a switch can open again.
                    let mut live = switched;
                    for passed in std::iter::successors(parent, |branch| branch.parent) {
                        if passed.combiner == combiner {
                            if live && let Some(reads) = &mut self.switches.reads {
                                reads.cycle = true;
                            }
                            return Input::Unsupported;
                        }
                        live |= passed.switched;
                    }
                    let branch = Branch { combiner, depth: parent.map_or(1, |parent| parent.depth + 1), switched, parent };
                    self.combiner_node(&branch, &state).map_or(Input::Unsupported, |node| Input::Combiner(Box::new(node)))
                }
                StopKind::Constant(color) => Input::Constant(color),
                StopKind::VertexColor => Input::VertexColor,
                StopKind::Shader | StopKind::Switch => Input::Unsupported,
            };
        }
        let Some(picture) = walk.stage_picture() else { return Input::Unsupported };
        Input::Bitmap(StageInput { picture, uv: state.uv, uv_stream: state.uv_stream, env_map: state.env_map })
    }

    pub fn stage_image(&mut self, picture: StagePicture) -> Option<Picture> {
        if picture.cube {
            return self.cube_picture(picture.texture, None, TextureDecode::Keep).map(Picture::still);
        }
        picture.wet.and_then(|wet| self.wet_picture(wet, picture.texture)).or_else(|| self.bitmap_picture(picture.texture, TextureDecode::Keep))
    }
}

pub(super) fn colour_textures<T>(program: &StageProgram<T>) -> impl Iterator<Item = &T> + Clone {
    let mut previous = true;
    program.stages.iter().rev().filter_map(move |stage| {
        if !previous {
            return None;
        }
        let color = stage.color;
        let reads = |arg| {
            (color.op != StageOp::SelectArg2 && color.arg1.source == arg)
                || (color.op != StageOp::SelectArg1 && color.arg2.source == arg)
        };
        previous = reads(Argument::Current);
        stage.texture.as_ref().filter(|_| reads(Argument::Texture))
    })
}

#[cfg(test)]
#[path = "../../../p2-tests/unit/p2-bevy-assets/library/combiner.rs"]
mod tests;
