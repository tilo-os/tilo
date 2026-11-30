//! Offscreen render of the **profiling HUD** overlaid on a real app scene, so
//! the HUD can be inspected without opening a window.
//! Run:  `cargo run -p ui-examples --example ui-shots -- perf_hud_shot`

use std::collections::HashMap;
use std::path::PathBuf;

use taffy::{AvailableSpace, NodeId, Size, TaffyTree};
use vello::Scene;
use vello::kurbo::{Affine, Point};

use tilo_ui_app::profiling::{FrameProfiler, Pass};
use tilo_ui_base::offscreen::OffscreenRenderer;
use tilo_ui_base::presence::PresenceCtx;
use tilo_ui_base::text_render::TextRenderer;
use tilo_ui_base::theme::Theme;
use tilo_ui_base::widget::Widget;
use tilo_ui_base::widget::solve_built_layout;
use tilo_ui_model::state::State;

use super::dashboard_scene;
use tilo_ui_base::widget::DrawChild;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;

pub fn run(_args: &[String]) {
    tilo_ui_base::i18n::I18nManager::init("en-US");

    let out = std::env::var("PERF_HUD_OUT").unwrap_or_else(|_| "/tmp/perf_hud/hud.png".to_string());
    let out = PathBuf::from(out);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).ok();
    }
    let frames: usize = std::env::var("PERF_HUD_FRAMES")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(90);

    let theme = Theme::dark();
    let state = State::new();
    let mut root = dashboard_scene::build();

    let mut tr = TextRenderer::new();
    let presence = PresenceCtx::empty();
    let mut prof = FrameProfiler::for_capture();
    let mut scene = Scene::new();

    // Roll a window of real frames so the HUD's graph and per-pass readout are
    // built from genuine measurements, not synthetic numbers. Each iteration is
    // one full frame: the same sync → build_layout → apply_layout → draw the
    // live app runs, timed into the profiler exactly as `App` times it.
    for _ in 0..frames {
        let t = tilo_process_services::time::now();
        root.sync(&state.doc, &state.root);
        prof.record(Pass::Sync, t.elapsed());

        // build_layout = widget-tree build + the taffy solve (one pass, as in
        // `App`'s RedrawRequested handler).
        let t = tilo_process_services::time::now();
        let mut taffy = TaffyTree::<()>::new();
        let mut node_map: HashMap<NodeId, *mut dyn Widget> = HashMap::new();
        let node = root.build_layout(&mut taffy, &theme, &mut node_map);
        #[allow(
            clippy::cast_precision_loss,
            reason = "WIDTH/HEIGHT are small fixed pixel constants, exact in f32"
        )]
        let viewport = Size {
            width: AvailableSpace::Definite(WIDTH as f32),
            height: AvailableSpace::Definite(HEIGHT as f32),
        };
        // SAFETY: the tree, its node map and the text renderer above stay exclusively borrowed.
        let layout_result = unsafe {
            solve_built_layout(
                root.as_ref(),
                &mut taffy,
                node,
                &node_map,
                &mut tr,
                viewport,
            )
        };
        if let Err(e) = layout_result {
            eprintln!("layout failed: {e}");
            return;
        }
        prof.record(Pass::BuildLayout, t.elapsed());

        let t = tilo_process_services::time::now();
        root.apply_layout(&taffy, node, Point::ZERO);
        prof.record(Pass::ApplyLayout, t.elapsed());

        let t = tilo_process_services::time::now();
        scene.reset();
        root.draw_child(
            &mut scene,
            Affine::IDENTITY,
            &mut tr,
            &theme,
            &presence.draw_env(),
        );
        prof.record(Pass::Draw, t.elapsed());

        prof.commit_frame_summed();
    }

    // Overlay the production HUD on the final frame's scene, then rasterise it.
    prof.draw_hud(
        &mut scene,
        Affine::IDENTITY,
        &mut tr,
        &theme,
        (f64::from(WIDTH), f64::from(HEIGHT)),
    );
    let mut r = OffscreenRenderer::new(WIDTH, HEIGHT);
    r.render_png(&scene, theme.tokens.colors.surfaces.content, &out);
    println!(
        "wrote {} ({WIDTH}x{HEIGHT} px, {frames} frames)",
        out.display()
    );
}
