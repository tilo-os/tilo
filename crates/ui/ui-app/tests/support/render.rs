//! What the render tests do with a painted frame: write it out when a run asks for the
//! pictures.

/// Write the frame as `$TILO_UI_SCREENSHOT_DIR/<name>.png`, when the run asked for the pictures.
pub fn write_png(name: &str, w: u32, h: u32, rgba: &[u8]) {
    let Ok(dir) = tilo_process_services::env::var("TILO_UI_SCREENSHOT_DIR") else {
        return;
    };
    let path = std::path::Path::new(&dir).join(format!("{name}.png"));
    std::fs::create_dir_all(&dir).ok();
    tilo_ui_app::png::write_rgba8(&path, w, h, rgba).expect("write screenshot png");
    eprintln!("wrote {} to {}", name, path.display());
}
