//! `tilo-layout-check`'s command line (`tools/layout-check`): its options read into [`Options`], the check run, its
//! report written, and the exit it ends with. A program that adds to what layouts stand on (sample
//! data of an outside service, registered with `tilolang_tilo::origin::register_sample`) runs the
//! same command through [`run`].

use std::path::PathBuf;
use std::process::ExitCode;

use super::{Dump, Layout, Options, SIZES, Size, check, merge_reports, render};

/// What the layout check takes and does, as `--help` prints it.
pub const USAGE: &str = "\
  tilo-layout-check [DIR]... [--search DIR]... [--allow FILE] [--strict] [--json] [--report-json FILE] [--root NAME] [--scenario NAME] [--scenario-file FILE] [--no-opens] [--merge DIR] [--state NAME=VALUE]... [--key KEY]... [--hover X,Y]... [--press LABEL]... [--preview] [--dump|--dump-findings WxH [--shots DIR] {--theme NAME}... [--bar-at-rest] [--shot-height H]]... [--locale TAG]
      lay out every view of each app headlessly, staged from each of its scenarios, at window
      sizes from 320x568 to 3440x1440, display scales 1 and 2 and text scales 1 and 1.5, and
      report overflow, clipped text, overlapping siblings, hit targets below the minimum and
      pages that scroll sideways, each at its view's node in the source. Exits 1 on a finding
      the allow-list (one finding id per line) does not name; --strict exits 1 on an allow-list
      line whose finding no longer shows and on a view no layout showed, too; --json prints the
      report as JSON; --report-json writes it there as JSON too, which a run that merges the
      scenarios' reports reads;
      --preview reads just one requested window size at the capture scales. It accepts
      custom sizes and treats windows up to tablet width as touch screens.
      --dump prints each layout at that window size as the check reads it (boxes, clips and
      semantics of every widget) to stderr, for a run narrowed to the views it reads;
      --dump-findings prints only the layouts a finding was read from, which is what a check over
      every app asks for, and --shots writes the window at that size (display
      and text scale 1) as each stage leaves it, light and dark, to PNGs in DIR. Both may be
      given once per size, and every window is still laid out once: --shots then takes one
      directory per size, in the order the sizes are given, and the presses, the keys and the
      pointer rest reach the window at the first size given. --theme takes
      them in that shipped theme (default, glass, block, ...) instead of the stock pair, light and
      dark each. --bar-at-rest takes them as a maximized window stands at rest, its bar hidden
      until the person reaches for the top edge, instead of under the bar. --shot-height takes
      them in a window H tall at that width, so the lower part of a long page shows; the check
      itself still reads the window at its size. --root lays out the
      layer a package with more than one root names (the shell's `Shell`, the one with the bar
      and the dock), instead of the package's first root.
      --scenario lays out one scenario of each app alone, the view states, presses, keys and
      pointer rest reaching only the windows it stages (a scenario's name as its app writes it,
      such as the overview); a name no
      scenario has is refused.
      --scenario-file lays out the one scenario the named file declares, and reads none of its
      package's other scenario files: the check of one scenario, whose inputs are that scenario
      and the code it stands on. Its verdict is its own finding, never the whole app's: what no
      scenario reaches and what the allow-list no longer names are the merged report's to say.
      --no-opens lays out no view a scenario did not show: a check of one scenario leaves the
      views no scenario reaches to the run that merges the scenarios' reports.
      --merge DIR reads the reports the runs of the scenarios wrote under DIR (one
      `<app>/<scenario>/report.json` each), lays out the views no scenario showed once, and
      reports the whole app as one run over every scenario would: their findings together, the
      allow-list lines no longer named and the views no scenario reaches. The app directories
      name the packages the reports' apps are read from.
      --state stages a view state at a value the app's own code names (`place=Task.today`, a
      filter; `side=Side.right`, a case of its enum) before any window opens: the place a
      window stands on when nobody has picked one, as a scenario that laid it out would.
      --key sends a key press (`Tab`, `Down`, `Space`) to each window before it is read, in the
      order given, at the `--dump` size, so a shot and a dump show the layout a person reaches
      by keyboard. --hover rests the pointer at X,Y (logical pixels of the window) once the keys
      are sent, so a shot shows what pointing there shows. --locale lays every window out for a
      person reading in that language (`en-US`, `de-DE`; default en-US), whatever locale this
      machine runs in.\n";

/// Run the layout check with `args` (`--help` prints [`USAGE`]): 0 when the layouts
/// hold, 1 when a finding is new (or, with `--strict`, an allowed one no longer shows or a view
/// is reached by no scenario), 2 when the check could not run.
#[must_use]
pub fn run(args: &[String]) -> ExitCode {
    let (mut options, json, strict) = match parse(args) {
        Err(error) if error.is_empty() => {
            print!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("tilo-layout-check: {error}");
            return ExitCode::from(2);
        }
        Ok(parsed) => parsed,
    };
    if options.dirs.is_empty() {
        options.dirs.push(PathBuf::from("."));
    }
    let report = match if options.merge.is_some() {
        merge_reports(&options)
    } else {
        check(&options)
    } {
        Ok(report) => report,
        Err(error) => {
            eprintln!("tilo-layout-check: {error}");
            return ExitCode::from(2);
        }
    };
    if let Some(path) = options.report_json.as_deref() {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => {
                if let Err(error) = std::fs::write(path, text + "\n") {
                    eprintln!("tilo-layout-check: {}: {error}", path.display());
                    return ExitCode::from(2);
                }
            }
            Err(error) => {
                eprintln!("tilo-layout-check: {error}");
                return ExitCode::from(2);
            }
        }
    }
    if json {
        match serde_json::to_string_pretty(&report) {
            Ok(text) => println!("{text}"),
            Err(error) => {
                eprintln!("tilo-layout-check: {error}");
                return ExitCode::from(2);
            }
        }
    } else {
        print!("{}", render(&report));
    }
    if report.new_findings().next().is_some()
        || (strict && !(report.stale.is_empty() && report.unreached.is_empty()))
    {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// What `args` name: the options, whether the report is JSON, and whether the verdict is strict.
/// The empty error is `--help`.
fn parse(args: &[String]) -> Result<(Options, bool, bool), String> {
    let mut options = Options::default();
    let mut json = false;
    let mut preview = false;
    let mut strict = false;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Err(String::new()),
            "--search" | "--path" => options.search.push(value(&mut iter, arg)?.into()),
            "--allow" => options.allow = Some(value(&mut iter, arg)?.into()),
            "--json" => json = true,
            "--strict" => strict = true,
            "--preview" => preview = true,
            "--shots" => options.shots.push(value(&mut iter, arg)?.into()),
            "--bar-at-rest" => options.bar_at_rest = true,
            "--shot-height" => {
                let height = value(&mut iter, arg)?;
                options.shot_height = Some(height.parse().map_err(|_| {
                    format!("--shot-height takes a height in logical pixels, not {height}")
                })?);
            }
            "--theme" => options.themes.push(value(&mut iter, arg)?),
            "--root" => options.root = Some(value(&mut iter, arg)?),
            "--scenario" => options.scenario = Some(value(&mut iter, arg)?),
            "--scenario-file" => {
                options.scenario_file = Some(value(&mut iter, arg)?.into());
                options.no_opens = true;
            }
            "--no-opens" => options.no_opens = true,
            "--merge" => options.merge = Some(value(&mut iter, arg)?.into()),
            "--report-json" => options.report_json = Some(value(&mut iter, arg)?.into()),
            "--state" => options.states.push(value(&mut iter, arg)?),
            "--key" => options.keys.push(value(&mut iter, arg)?),
            "--hover" => options.hovers.push(value(&mut iter, arg)?),
            "--press" => options.presses.push(value(&mut iter, arg)?),
            "--locale" => options.locale = value(&mut iter, arg)?,
            "--text-scale" => {
                let scale = value(&mut iter, arg)?;
                options.shot_text_scale = scale
                    .parse()
                    .map_err(|_| format!("--text-scale takes a factor such as 1.5, not {scale}"))?;
            }
            "--display-scale" => {
                let scale = value(&mut iter, arg)?;
                options.shot_display_scale = scale.parse().map_err(|_| {
                    format!("--display-scale takes a factor such as 2, not {scale}")
                })?;
            }
            "--targets" => options.targets = true,
            "--expect" => options.expects.push(value(&mut iter, arg)?),
            "--restage" => options.restage = Some(value(&mut iter, arg)?),
            "--motion" => {
                let at = value(&mut iter, arg)?;
                options.motion = Some(
                    at.parse()
                        .map_err(|_| format!("--motion takes a share such as 0.5, not {at}"))?,
                );
            }
            "--dump" | "--dump-findings" => {
                let size = value(&mut iter, arg)?;
                let size = size
                    .split_once('x')
                    .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                    .ok_or_else(|| format!("{arg} {size}: a window size such as 390x844"))?;
                if options.dumps.iter().any(|dump| dump.size() == size) {
                    return Err(format!(
                        "{arg} {}x{}: a size the run already reports",
                        size.0, size.1
                    ));
                }
                options.dumps.push(if arg == "--dump" {
                    Dump::Every(size)
                } else {
                    Dump::Findings(size)
                });
            }
            flag if flag.starts_with('-') => {
                return Err(format!(
                    "unknown option {flag}; `tilo-layout-check --help` lists the options"
                ));
            }
            dir => options.dirs.push(dir.into()),
        }
    }
    if preview {
        options.preview = Some(preview_layout(&options)?);
        options.no_opens = true;
    }
    if !options.shots.is_empty() && options.shots.len() != options.dumps.len() {
        return Err(format!(
            "--shots given {} times for {} sizes: give one per --dump or --dump-findings, in the order the sizes are reported",
            options.shots.len(),
            options.dumps.len()
        ));
    }
    Ok((options, json, strict))
}

/// Resolve a single screenshot with the same bounds and input mode as interactive previews.
///
/// # Errors
/// Returns an error for missing or multiple viewports, invalid dimensions or invalid scales.
pub fn preview_layout(options: &Options) -> Result<Layout, String> {
    let [dump] = options.dumps.as_slice() else {
        return Err("--preview needs exactly one --dump or --dump-findings size".into());
    };
    let (width, height) = dump.size();
    if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
        return Err("preview width and height must each be between 1 and 8192".into());
    }
    if !options.shot_text_scale.is_finite()
        || options.shot_text_scale <= 0.0
        || !options.shot_display_scale.is_finite()
        || options.shot_display_scale <= 0.0
    {
        return Err("preview scales must be finite and positive".into());
    }
    Ok(Layout {
        size: Size {
            width,
            height,
            touch: SIZES.iter().any(|s| s.touch && width <= s.width),
        },
        text_scale: options.shot_text_scale,
        display_scale: options.shot_display_scale,
    })
}

fn value(args: &mut std::slice::Iter<'_, String>, flag: &str) -> Result<String, String> {
    args.next()
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn a_capture_takes_the_scales_targets_a_transition_and_what_it_expects() {
        let (options, _, _) = parse(&[
            "apps/tl/lock".to_owned(),
            "--dump".to_owned(),
            "320x568".to_owned(),
            "--shots".to_owned(),
            "shots".to_owned(),
            "--text-scale".to_owned(),
            "1.5".to_owned(),
            "--display-scale".to_owned(),
            "2".to_owned(),
            "--targets".to_owned(),
            "--restage".to_owned(),
            "unlocking".to_owned(),
            "--motion".to_owned(),
            "0.5".to_owned(),
            "--expect".to_owned(),
            "text:Caps Lock is on".to_owned(),
        ])
        .expect("a capture's flags parse");
        assert!((options.shot_text_scale - 1.5).abs() < f32::EPSILON);
        assert!((options.shot_display_scale - 2.0).abs() < f64::EPSILON);
        assert!(options.targets, "the shot outlines every target");
        assert_eq!(options.restage.as_deref(), Some("unlocking"));
        assert_eq!(options.motion, Some(0.5));
        assert_eq!(options.expects, ["text:Caps Lock is on"]);
    }

    #[test]
    fn a_scenario_narrows_the_run_to_the_windows_it_stages() {
        let (options, json, strict) = parse(&[
            "apps/tl/shell".to_owned(),
            "--scenario".to_owned(),
            "an afternoon of work".to_owned(),
        ])
        .expect("a scenario parses");
        assert!(!json && !strict);
        assert_eq!(options.scenario.as_deref(), Some("an afternoon of work"));
        assert!(
            parse(&["--scenario".to_owned()]).is_err(),
            "a name is needed"
        );
    }

    #[test]
    fn a_scenario_file_is_one_check_of_a_scenario() {
        let (options, json, strict) = parse(&[
            "apps/tl/tasks".to_owned(),
            "--scenario-file".to_owned(),
            "apps/tl/tasks/0001-a-busy-week.scenario.tl".to_owned(),
            "--report-json".to_owned(),
            "report.json".to_owned(),
        ])
        .expect("a scenario's file parses");
        assert!(!json && !strict);
        assert_eq!(
            options.scenario_file.as_deref(),
            Some(std::path::Path::new(
                "apps/tl/tasks/0001-a-busy-week.scenario.tl"
            ))
        );
        assert!(
            options.no_opens,
            "one scenario opens no view it did not show"
        );
        assert_eq!(
            options.report_json.as_deref(),
            Some(std::path::Path::new("report.json"))
        );
    }

    #[test]
    fn merging_names_the_directory_of_reports() {
        let (options, _, _) = parse(&[
            "apps/tl".to_owned(),
            "--merge".to_owned(),
            "target/layout-check".to_owned(),
        ])
        .expect("a merge parses");
        assert_eq!(
            options.merge.as_deref(),
            Some(std::path::Path::new("target/layout-check"))
        );
        assert!(
            parse(&["--merge".to_owned()]).is_err(),
            "a directory is needed"
        );
    }
}
