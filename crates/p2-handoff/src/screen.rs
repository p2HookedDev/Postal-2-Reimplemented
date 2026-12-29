use crate::ERenderStyle;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ScreenEffects {
    pub effects: Vec<CameraEffect>,
    pub flash: Option<Flash>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Flash {
    pub colour: [f32; 3],
    pub alpha: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CameraEffect {
    MotionBlur(MotionBlur),
    Overlay(Overlay),
    Title(Title),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Overlay {
    pub material: String,
    pub colour: [u8; 4],
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionBlur {
    pub blur_alpha: u8,
    pub alpha: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Title {
    pub material: String,
    pub colour: [u8; 4],
    pub size: f32,
    pub cinematics_ratio: Option<f32>,
    pub at: [f32; 2],
    pub style: Option<ERenderStyle>,
    pub alpha: f32,
}
