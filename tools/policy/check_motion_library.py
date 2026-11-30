#!/usr/bin/env python3
"""Every animation is composed from the motion library.

Tilo's standard motions live in ``crates/ui/ui-base/src/motion/`` (``ui::motion``):
appear, drill, disclose, panel slide, cross-fade, list change, snap, zoom,
window motion, feedback, attention. A call site names the motion; how it moves
is decided there, once. This check fails on the ways an animation gets hand
rolled instead, anywhere else in the toolkit, the shell and the apps:

* easing math: a ``Curve::…`` value, a call to or a definition of an
  ``ease_*`` / ``smoothstep`` helper, a cubic ease written out
  (``1.0 - (1.0 - t).powi(3)``) (a smoothstep written out is as often a
  shape as a motion, so it is caught where it matters, by its time ratio);
* an ad-hoc spring: ``Spring::new(…)`` or a ``SpringParams { … }`` literal,
  or a ``SpringSpec`` built by hand (``SpringSpec::critical(…)``,
  ``SpringSpec::from_params(…)``, ``SpringSpec { … }``): a spring is a named
  motion's pace, so a new one is a ``MotionSpec`` in the library;
* lerp over time: an elapsed time divided by a duration
  (``elapsed().as_secs_f32() / …``, ``duration_since(…).as_secs_f64() / …``),
  or any span divided by a duration constant (``remain.as_secs_f32() /
  FADE.as_secs_f32()``): a literal duration timing a fade;
* time-bounded interpolation: a span of time as a fraction in any unit,
  divided by an upper-case constant (``now.duration_since(t).as_millis() as
  f32 / FADE_MS as f32``, ``(now - start).as_secs_f64() / SLIDE_SECS``): a
  motion whose length the call site chose. Interpolating between two
  samples (a finger path's reports) or a rate over a span (bytes per
  second) divides by a span or a literal, and whole units divided whole
  (``age.as_secs() / DAY``) are a bucket: none of them is a motion;
* a wall-clock tween built by hand: ``Animated::new`` / ``Animated::starting_at``;
* a literal timing instead of a named motion's pace: a spring timed by a
  duration of the call site's choosing (``SpringSpec::settling_within(…)``),
  a duration constant named for a motion (``const SNAP_ANIM_MS: u32 = 200``,
  ``const OSD_FADE: Duration = Duration::from_millis(210)``), or a literal
  duration handed to a motion helper (``motion.context(source,
  Duration::from_millis(200))``, ``IdleFade::new(hold,
  Duration::from_millis(320))``). The tokens and the named motions decide how
  long a motion takes; a fixed life that is the content's own (a reaction's
  rise, a peer's typing trace) is a named motion in the library too.

Only production code counts (tests, benches, examples, ``#[cfg(test)]`` items
and comments are exempt). The motion library itself and the legacy primitives it
replaces (``src/motion/``, ``src/animation/``, the motion tokens) are where this
math belongs.

``EXEMPT`` names the few places whose curves are not UI motion at all but the
content's own (a video's keyframes, paint physics), each with its reason. There
is no allowance beyond it: a new motion goes into the library.
"""

from __future__ import annotations

import re
import sys
from dataclasses import dataclass
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from crate_paths import crate, group  # noqa: E402
from rust_source import is_test_file, line_number, production_source  # noqa: E402


ROOT = Path(__file__).resolve().parents[2]
# The toolkit, the session (shell, desktop) and the apps: everything that draws UI.
SCANNED = (group("sdk"), group("desktop"), Path("apps"))
# Crates of the same kind that live in other groups.
SCANNED += (
    crate("tilo-media-controls"),
)
# Crates of the same kind that live in other groups.
SCANNED += (
    group("desktop"),
    crate("tilo-audio-service"),
    crate("tilo-bluetooth-agent"),
    crate("tilo-session-client"),
    crate("tilo-connectivity-service"),
    crate("tilo-crash-reports"),
    crate("tilo-network-secret-agent"),
    crate("tilo-polkit-agent"),
    crate("tilo-session-power"),
    crate("tilo-session-actions"),
    crate("tilo-system-service"),
    crate("tilo-vision-service"),
    crate("tilo-workspace-directory"),
)
# Crates of the same kind that live in other groups.
SCANNED += (
    crate("tilo-resource"),
    crate("tilo-resource-macros"),
)
# Crates of the same kind that live in other groups.
SCANNED += (
    crate("tilo-font-catalog"),
    crate("tilo-theme-painter-wasm"),
    crate("tilo-theme-sdk"),
    group("ui") / "themes",
    crate("tilo-component-scan"),
    crate("tilo-cpu-raster"),
    crate("tilo-formats"),
    crate("tilo-rich-edit"),
    crate("tilo-ui-base"),
    crate("tilo-ui-assistant"),
    crate("tilo-ui-charts"),
    crate("tilo-ui-choosers"),
    crate("tilo-ui-drawing"),
    crate("tilo-ui-input-widgets"),
    crate("tilo-ui-media-widgets"),
    crate("tilo-ui-window-widgets"),
    crate("tilo-ui-webview"),
    crate("tilo-ui-conversation"),
    crate("tilo-ui-keypad"),
    crate("tilo-ui-timeline"),
    crate("tilo-ui-capture"),
    crate("tilo-ui-video"),
    crate("tilo-ui-secret"),
    crate("tilo-ui-search"),
    crate("tilo-ui-file-picker"),
    crate("tilo-ui-nav"),
    crate("tilo-ui-map"),
    crate("tilo-ui-model"),
    crate("tilo-ui-controls"),
    crate("tilo-ui-chrome"),
    crate("tilo-ui"),
    crate("tilo-ui-render"),
    crate("tilo-ui-math"),
    crate("tilo-ui-kms"),
    crate("tilo-ui-macros"),
    crate("tilo-ui-paint"),
    crate("tilo-winit-x11"),
)
# Crates of the same kind that live in other groups.
SCANNED += (
    crate("tilo-search"),
    crate("tilo-recurrence"),
    crate("tilo-webview"),
)
# Crates of the same kind that live in other groups.
SCANNED += (
    crate("console-control"),
    crate("greetd-client"),
    crate("greeter"),
    crate("install-plan"),
    crate("install-profile-model"),
    crate("tilo-messaging-service"),
)

# Where motion math belongs.
LIBRARY = (
    crate("tilo-ui-base").as_posix() + "/src/motion/",
    crate("tilo-ui-base").as_posix() + "/src/animation/",
    crate("tilo-ui-base").as_posix() + "/src/tokens/motion.rs",
)

# Curves that belong to the content, not to UI motion. Keep this short; every
# entry says why.
EXEMPT = {
    crate("tilo-ocr").as_posix() + "/": "paint, brush and media physics simulate the medium, not UI motion",
    crate("tilo-segment").as_posix() + "/": "paint, brush and media physics simulate the medium, not UI motion",
    crate("tilo-thumbnail").as_posix() + "/": "paint, brush and media physics simulate the medium, not UI motion",
    crate("tilo-wet-media").as_posix() + "/": "paint, brush and media physics simulate the medium, not UI motion",
    crate("tilo-video-edit").as_posix() + "/": "a clip's tone curve and transitions are the cut's own content, not UI motion",
    crate("tilo-ui-base").as_posix() + "/src/theme.rs": "blends two themes' tokens, spring presets included",
    crate("tilo-compositor").as_posix() + "/src/a11y.rs": "the visual alert is the compositor's own overlay, faded in its render pass from the frame clock no UI runs on",
    "vendor/": "vendored upstream code",
}

# A word in a constant's name that says it times a motion. ``ANIMATION``
# alone is left out: it names frame diagnostics as often as a motion.
MOTION_WORD = r"(?:ANIM|FADE|FADES|FADING|EASE|EASING|SLIDE|MORPH|TWEEN|TRANSITION)"

PATTERNS = (
    ("easing curve", re.compile(r"\bCurve::(?:Linear|EaseOut|EaseInOut|Spring)\b")),
    (
        "easing helper",
        re.compile(r"\b(?:ease_(?:in_out|out|in)\w*|smoothstep)\s*\("),
    ),
    ("hand-rolled easing helper", re.compile(r"\bfn\s+(?:ease|smoothstep)\w*\s*[<(]")),
    ("cubic ease written out", re.compile(r"1\.0\s*-\s*\(\s*1\.0\s*-\s*\w+\s*\)\.powi\(\s*3\s*\)")),
    ("ad-hoc spring", re.compile(r"\bSpring::new\s*\(|\bSpringParams\s*\{")),
    (
        "lerp over time",
        re.compile(
            r"(?:\belapsed\(\)|\b(?:elapsed|age|remaining|left)\b|\b(?:saturating_)?duration_since\([^()]*(?:\([^()]*\))?[^()]*\))"
            r"\s*\.as_secs_f(?:32|64)\(\)\s*/"
        ),
    ),
    (
        "fade timed by a literal duration",
        re.compile(r"\.as_secs_f(?:32|64)\(\)\s*/\s*[A-Z][A-Z0-9_]*\.as_secs_f(?:32|64)\(\)"),
    ),
    (
        "time-bounded interpolation",
        re.compile(
            # A span of time as a fraction: an elapsed time or a
            # `duration_since` cast from whole units (in seconds, "lerp over
            # time" has it), or two instants subtracted. Whole units divided
            # whole are buckets (a day, an hour), not a motion's progress…
            r"(?:(?:\belapsed\(\)|\b(?:elapsed|age|remaining|left)\b"
            r"|\b(?:saturating_|checked_)?duration_since\([^()]*(?:\([^()]*\))?[^()]*\)"
            r"|\([^()]*\s-\s[^()]*\))"
            r"\s*\.as_(?:millis|micros|nanos|secs)\(\)\s*as\s+f(?:32|64)"
            r"|\([^()]*\s-\s[^()]*\)\s*\.as_secs_f(?:32|64)\(\))"
            r"\s*\)?"
            # …divided by a constant: the motion's length, chosen here.
            r"\s*/\s*\(?\s*(?:f(?:32|64)::from\(\s*)?[A-Z][A-Z0-9_]*\b(?!\s*\.as_secs_f)"
        ),
    ),
    (
        "spring built outside the library",
        re.compile(r"\bSpringSpec\s*(?:::\s*(?:critical|from_params)\s*\(|\{)"),
    ),
    ("hand-built tween", re.compile(r"\bAnimated::(?:new|starting_at)\s*\(")),
    (
        "hand-rolled time ratio",
        re.compile(r"\b(?:duration_fraction|elapsed_ms_f32)\s*\("),
    ),
    ("spring timed by a literal duration", re.compile(r"\bsettling_within\s*\(")),
    (
        "literal motion duration",
        re.compile(
            # A `Duration` built from a literal…
            rf"\bconst\s+(?:[A-Z0-9]+_)*{MOTION_WORD}(?:_[A-Z0-9]+)*\s*:\s*"
            r"[\w:]*Duration\s*=\s*[\w:]*Duration::from_(?:millis|micros|secs|secs_f32|secs_f64)\(\s*\d"
            # …or a number of time units.
            rf"|\bconst\s+(?:[A-Z0-9]+_)*{MOTION_WORD}(?:_[A-Z0-9]+)*_(?:MS|US|SECS|MILLIS)\s*:\s*"
            r"(?:u16|u32|u64|u128|f32|f64)\s*=\s*\d"
        ),
    ),
    (
        "literal duration given to a motion",
        re.compile(
            r"(?:\.(?:context|result|movement|fade)|\bIdleFade::new)\s*\("
            r"[^;{}]*?Duration::from_(?:millis|micros|secs|secs_f32|secs_f64)\(\s*\d"
        ),
    ),
)


@dataclass(frozen=True)
class Finding:
    path: str
    line: int
    what: str

    def __str__(self) -> str:
        return f"{self.path}:{self.line}: {self.what}; use a named motion from ui::motion"


def in_scope(relative: str) -> bool:
    if any(relative.startswith(prefix) for prefix in LIBRARY):
        return False
    return not any(relative.startswith(prefix) for prefix in EXEMPT)


def scan_file(root: Path, path: Path) -> list[Finding]:
    relative = path.relative_to(root).as_posix()
    if not in_scope(relative):
        return []
    parts = Path(relative).parts
    if is_test_file(Path(relative)) or "examples" in parts:
        return []
    text = production_source(path.read_text(encoding="utf-8", errors="replace"))
    findings = []
    for what, pattern in PATTERNS:
        for match in pattern.finditer(text):
            findings.append(Finding(relative, line_number(text, match.start()), what))
    return sorted(findings, key=lambda f: (f.line, f.what))


def scan(root: Path) -> list[Finding]:
    findings: list[Finding] = []
    for top in SCANNED:
        base = root / top
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*.rs")):
            if "target" in path.relative_to(root).parts:
                continue
            findings.extend(scan_file(root, path))
    return findings


def main(argv: list[str]) -> int:
    findings = scan(ROOT)
    if "--list" in argv or not findings:
        for finding in findings:
            print(finding)
        return 0
    print(
        "Animations are composed from ui::motion (crates/ui/ui-base/src/motion/):",
        file=sys.stderr,
    )
    for finding in findings:
        print(finding)
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
