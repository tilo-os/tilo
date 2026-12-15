//! Headless renderer for cuts exported by the Video Editor.
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use video_edit::model::Project;
use video_editor_engine::{
    Container, ExportSettings, FrameRate, Resolution, project_from_shot_json,
};
use video_picture::export::{RenderPlan, output_dims, render_to};
use video_picture::render::{AgentFrameSettings, StillRenderer};

const HELP: &str = "Usage: tilo-video-render <shot.json> [options]
  -o, --output FILE       Encode an MP4
  --res 720|1080|2160     Output height, preserving project aspect
  --fps 24|30|60          Output frame rate (default 30)
  --frames START..END     Export only this range at output fps, end exclusive
  --stills DIR            Save individual PNGs
  --sheet FILE            Save a contact sheet (320 pixels per tile)
  --columns N             Contact sheet columns (default 4)
  --at T1,T2,...          Sample absolute times in seconds, in order
  --every N               Sample every N frames of the selected range
Without --at or --every, a sheet or stills sample 12 frames across the cut.";

#[derive(Default)]
struct Options {
    video: Option<PathBuf>,
    stills: Option<PathBuf>,
    sheet: Option<PathBuf>,
    columns: Option<u32>,
    times: Vec<f64>,
    every: Option<u64>,
    frames: Option<(u32, u32)>,
}

fn number(value: &str) -> Result<u32, String> {
    value
        .parse()
        .map_err(|_| format!("expected a frame number, got {value}"))
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<(Options, ExportSettings), String> {
    let mut options = Options::default();
    let mut settings = ExportSettings {
        resolution: Resolution::P1080,
        frame_rate: FrameRate::F30,
        container: Container::Mp4,
    };
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| format!("missing value for {flag}"))?;
        match flag.as_str() {
            "-o" | "--output" => options.video = Some(value.into()),
            "--stills" => options.stills = Some(value.into()),
            "--sheet" => options.sheet = Some(value.into()),
            "--columns" => options.columns = Some(number(&value)?),
            "--every" => options.every = Some(u64::from(number(&value)?)),
            "--at" => {
                for time in value.split(',') {
                    options.times.push(
                        time.trim()
                            .parse()
                            .map_err(|_| format!("invalid time {time}"))?,
                    );
                }
            }
            "--frames" => {
                let (a, b) = value.split_once("..").ok_or("use --frames START..END")?;
                options.frames = Some((number(a)?, number(b)?));
            }
            "--res" => {
                settings.resolution = match value.as_str() {
                    "720" => Resolution::P720,
                    "1080" => Resolution::P1080,
                    "2160" | "4k" => Resolution::P2160,
                    _ => return Err(format!("unknown resolution {value}")),
                }
            }
            "--fps" => {
                settings.frame_rate = match value.as_str() {
                    "24" => FrameRate::F24,
                    "30" => FrameRate::F30,
                    "60" => FrameRate::F60,
                    _ => return Err(format!("unknown frame rate {value}")),
                }
            }
            _ => return Err(format!("unknown argument {flag}")),
        }
    }
    if options.every == Some(0) || options.columns == Some(0) {
        return Err("step and column count must be positive".into());
    }
    if options.every.is_some() && !options.times.is_empty() {
        return Err("choose either --at or --every".into());
    }
    if options.video.is_none() && options.stills.is_none() && options.sheet.is_none() {
        return Err("choose --output, --sheet or --stills".into());
    }
    Ok((options, settings))
}

fn select(
    project: &mut Project,
    fps: f64,
    frames: Option<(u32, u32)>,
) -> Result<RenderPlan, String> {
    if let Some((start, end)) = frames {
        project.clear_marks();
        let total = RenderPlan::new(project, fps).total;
        if start >= end || u64::from(end) > total {
            return Err(format!(
                "range {start}..{end} is outside 0..{total} or empty"
            ));
        }
        project.set_mark_in(f64::from(start) / fps);
        project.set_mark_out(f64::from(end) / fps);
    }
    Ok(RenderPlan::new(project, fps))
}

fn sample(options: &Options, plan: RenderPlan) -> Result<Vec<f64>, String> {
    if !options.times.is_empty() {
        if options
            .times
            .iter()
            .any(|t| !t.is_finite() || *t < plan.start || *t >= plan.time_of(plan.total))
        {
            return Err("still time outside the export range".into());
        }
        return Ok(options.times.clone());
    }
    let step = options
        .every
        .unwrap_or_else(|| plan.total.div_ceil(12))
        .max(1);
    if plan.total.div_ceil(step) > 100_000 {
        return Err("more than 100000 stills requested".into());
    }
    Ok((0..plan.total)
        .step_by(usize::try_from(step).map_err(|e| e.to_string())?)
        .map(|i| plan.time_of(i))
        .collect())
}

fn save(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, data).map_err(|e| format!("{}: {e}", path.display()))?;
    println!("{}", path.display());
    Ok(())
}

fn run(input: &Path, options: &Options, settings: ExportSettings) -> Result<(), String> {
    let data = std::fs::read_to_string(input).map_err(|e| format!("{}: {e}", input.display()))?;
    let mut project = project_from_shot_json(&data)?;
    let plan = select(&mut project, settings.frame_rate.fps(), options.frames)?;
    if options.stills.is_some() || options.sheet.is_some() {
        let times = sample(options, plan)?;
        let mut renderer = StillRenderer::new(&project)?;
        let (width, height) = output_dims(&settings, &project);
        if let Some(path) = &options.sheet {
            let h = 320_u32
                .saturating_mul(height)
                .checked_div(width)
                .unwrap_or(0)
                .max(1);
            let png = renderer.contact_sheet(&times, options.columns.unwrap_or(4), (320, h))?;
            save(path, &png)?;
        }
        if let Some(dir) = &options.stills {
            for (idx, &at) in times.iter().enumerate() {
                let png = renderer.png(&AgentFrameSettings { at, width, height })?;
                save(&dir.join(format!("still-{idx:02}-{at:05.2}s.png")), &png)?;
            }
        }
    }
    if let Some(out) = &options.video {
        render_to(&project, settings, out, Arc::default(), |done, total| {
            if done.is_multiple_of(150) || done == total {
                eprintln!("{done}/{total} frames");
            }
        })?;
        println!("video: {}", out.display());
    }
    Ok(())
}
fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(input) = args.next().filter(|s| s != "-h" && s != "--help") else {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    };
    match parse(args).and_then(|(opts, settings)| run(Path::new(&input), &opts, settings)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn previews_follow_the_range_on_the_original_clock() {
        let mut p = Project::new("review");
        p.set_mark_out(0.1);
        let (opts, settings) = parse(
            "--frames 9..21 --fps 30 --sheet a.png --every 4"
                .split_whitespace()
                .map(String::from),
        )
        .unwrap();
        let fps = settings.frame_rate.fps();
        let plan = select(&mut p, fps, opts.frames).unwrap();
        assert_eq!(plan.total, 12);
        let times = sample(&opts, plan).unwrap();
        assert_eq!(times.len(), 3);
        for (t, i) in times.iter().zip([9, 13, 17]) {
            assert!((t * fps - f64::from(i)).abs() < 1e-8);
        }
        assert!(select(&mut p, fps, Some((20, 20))).is_err());
        assert!(select(&mut p, fps, Some((0, 31))).is_err());
    }
    #[test]
    fn bad_options_do_not_silently_render_the_entire_project() {
        for args in [
            "--fps 0",
            "--every 0",
            "--frames 9",
            "--at 0,wrong",
            "--at 1 --every 2",
            "--res 320",
            "--columns 0",
            "--stills",
        ] {
            assert!(
                parse(
                    ["--sheet", "a.png"]
                        .into_iter()
                        .chain(args.split_whitespace())
                        .map(String::from)
                )
                .is_err()
            );
        }
    }
}
