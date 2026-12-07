#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoMode {
    pub width: u32,
    pub height: u32,
    pub refresh_rate: u32,
    pub bit_depth: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowRequest {
    pub size: Option<[u32; 2]>,
    pub fullscreen: bool,
    pub borderless: bool,
}
