//! WebKitGTK startup workaround for local video on the proprietary NVIDIA driver.
//!
//! WebKitGTK imports `<video>` frames through its DMA-BUF renderer. That import
//! fails with NVIDIA's proprietary driver, and WebKit then fills the video layer
//! with solid green. `WEBKIT_DISABLE_DMABUF_RENDERER` must be set before WebKit
//! starts. An existing value is left alone so the variable can still be overridden
//! from the environment.

/// Disable the DMA-BUF renderer only when the user has not already chosen, and
/// the proprietary NVIDIA driver is what will paint the webview.
pub(crate) fn should_disable_dmabuf_renderer(
    env_already_set: bool,
    nvidia_proprietary: bool,
) -> bool {
    !env_already_set && nvidia_proprietary
}

#[cfg(target_os = "linux")]
pub(crate) fn prepare_webkit_video() {
    let already_set = std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_some();
    let nvidia = std::path::Path::new("/proc/driver/nvidia/version").is_file();
    if !should_disable_dmabuf_renderer(already_set, nvidia) {
        return;
    }
    // SAFETY: invoked once on the main thread, before any other thread exists
    // and before WebKit reads the variable.
    unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
}

#[cfg(test)]
mod tests {
    use super::should_disable_dmabuf_renderer;

    #[test]
    fn disables_dmabuf_only_for_nvidia_when_unset() {
        assert!(should_disable_dmabuf_renderer(false, true));
        assert!(!should_disable_dmabuf_renderer(false, false));
        assert!(!should_disable_dmabuf_renderer(true, true));
        assert!(!should_disable_dmabuf_renderer(true, false));
    }
}
