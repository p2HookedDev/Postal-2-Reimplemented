use super::*;
use p2_package::Ini;

#[test]
fn display_from_the_viewport_manager_and_render_device() {
    let ini = Ini::parse(
        "[Engine.Engine]\nViewportManager=WinDrv.WindowsClient\nRenderDevice=D3DDrv.D3DRenderDevice\n\
             [WinDrv.WindowsClient]\nStartupFullscreen=True\nFullscreenViewportX=1920\nFullscreenViewportY=1080\n\
             WindowedViewportX=800\nWindowedViewportY=600\n[D3DDrv.D3DRenderDevice]\nUseVSync=True\nDisplayNumber=1\n",
    );
    let display = Display::read(|section, key| ini.get(section, key).map(str::to_owned));
    assert_eq!(display, Display { window: WindowRequest { size: Some([1920, 1080]), fullscreen: true, borderless: false }, vsync: true, triple_buffering: false, display: 1 });
    let mut window = Window::default();
    apply_window(&mut window, &WindowRequest { size: Some([800, 600]), fullscreen: false, borderless: false }, None, 0);
    assert_eq!((window.mode, window.resolution.physical_width()), (WindowMode::Windowed, 800));
    assert_eq!((present_mode(true, true), present_mode(true, false), present_mode(false, true)), (PresentMode::Mailbox, PresentMode::AutoVsync, PresentMode::AutoNoVsync));
}
