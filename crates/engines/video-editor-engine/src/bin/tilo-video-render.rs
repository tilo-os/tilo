//! Headless renderer for `so.tilo.video-editor` cuts (`Shot` JSON exported by the Video Editor).
//!
//! Usage:
//!   tilo-video-render <shot.json> [-o <out.mp4>] [--res 1080|720|2160] [--fps 24|30|60]
//!                     [--stills <dir> --at 1.0,4.5,8.0]

use std::path::PathBuf;
use std::process::ExitCode;

use video_editor_engine::{
    Container, ExportSettings, FrameRate, Resolution, render_shot_still_png, render_shot_to_file,
};

fn render_stills(
    shot_json: &str,
    dir: &PathBuf,
    at_times: &[f64],
    res: Resolution,
) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("failed to create {}: {e}", dir.display()))?;
    let (w, h) = match res {
        Resolution::P720 => (1280, 720),
        Resolution::P1080 => (1920, 1080),
        Resolution::P2160 => (3840, 2160),
        Resolution::Vertical1080 => (1080, 1920),
        Resolution::Square1080 => (1080, 1080),
    };
    for (idx, t) in at_times.iter().enumerate() {
        let png = render_shot_still_png(shot_json, *t, w, h)
            .map_err(|e| format!("still at {t}s failed: {e}"))?;
        let path = dir.join(format!("still-{idx:02}-{t:05.2}s.png"));
        std::fs::write(&path, &png)
            .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        println!("still: {}", path.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        eprintln!(
            "Usage: tilo-video-render <shot.json> [-o <out.mp4>] [--res 1080|720|2160] [--fps 24|30|60] [--stills <dir> --at t1,t2,...]"
        );
        return ExitCode::SUCCESS;
    }

    let Some(first_arg) = args.first() else {
        return ExitCode::SUCCESS;
    };
    let input = PathBuf::from(first_arg);
    let mut out_mp4: Option<PathBuf> = None;
    let mut stills_dir: Option<PathBuf> = None;
    let mut at_times: Vec<f64> = Vec::new();
    let mut res = Resolution::P1080;
    let mut fps = FrameRate::F30;

    let mut i: usize = 1;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "-o" | "--output" => {
                i = i.saturating_add(1);
                if let Some(p) = args.get(i) {
                    out_mp4 = Some(PathBuf::from(p));
                }
            }
            "--stills" => {
                i = i.saturating_add(1);
                if let Some(p) = args.get(i) {
                    stills_dir = Some(PathBuf::from(p));
                }
            }
            "--at" => {
                i = i.saturating_add(1);
                if let Some(list) = args.get(i) {
                    for part in list.split(',') {
                        if let Ok(t) = part.trim().parse::<f64>() {
                            at_times.push(t);
                        }
                    }
                }
            }
            "--res" => {
                i = i.saturating_add(1);
                res = match args.get(i).map(String::as_str) {
                    Some("720") => Resolution::P720,
                    Some("2160" | "4k") => Resolution::P2160,
                    _ => Resolution::P1080,
                };
            }
            "--fps" => {
                i = i.saturating_add(1);
                fps = match args.get(i).map(String::as_str) {
                    Some("24") => FrameRate::F24,
                    Some("60") => FrameRate::F60,
                    _ => FrameRate::F30,
                };
            }
            other => {
                eprintln!("unknown argument: {other}");
                return ExitCode::FAILURE;
            }
        }
        i = i.saturating_add(1);
    }

    let shot_json = match std::fs::read_to_string(&input) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("failed to read {}: {e}", input.display());
            return ExitCode::FAILURE;
        }
    };

    if let Some(dir) = stills_dir
        && let Err(e) = render_stills(&shot_json, &dir, &at_times, res)
    {
        eprintln!("{e}");
        return ExitCode::FAILURE;
    }

    if let Some(out) = out_mp4 {
        if let Some(parent) = out.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            eprintln!("failed to create {}: {e}", parent.display());
            return ExitCode::FAILURE;
        }
        let settings = ExportSettings {
            resolution: res,
            container: Container::Mp4,
            frame_rate: fps,
        };
        if let Err(e) = render_shot_to_file(&shot_json, &out, settings) {
            eprintln!("render failed: {e}");
            return ExitCode::FAILURE;
        }
        println!("video: {}", out.display());
    }

    ExitCode::SUCCESS
}
