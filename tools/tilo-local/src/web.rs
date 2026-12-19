//! `cargo web`: build and serve the web frontend directly on loopback from this checkout —
//! no containers, no Caddy, no `stack.sh`. After binding, the page is read back as a browser
//! starts it (the entry page, every module it imports, and the runtime's WebAssembly).

use std::collections::{BTreeSet, VecDeque};
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::{repo_root, seconds, target_dir};

const HELP: &str = "\
cargo web: build and serve the web frontend directly on loopback.

Builds the web bundle (crates/core/tilo-browser-runtime/scripts/build.sh,
rebuilding only what changed) and serves it with a built-in loopback HTTP
server — no containers, no Caddy, no stack.sh. Pair with `cargo daemon`
(or `cargo run -p tilo-daemon --bin tilo-runtime`) for the backend.

Usage: cargo web [OPTIONS]

Options:
  --port PORT          loopback HTTP port (default: 24190; 0 picks a free port)
  --host-origin URL    optional backend origin to publish in /entry.json and proxy /w/* to
  --peer MODE          peer mode for /entry.json: server or browser
                       (default: server when --host-origin is set, browser otherwise)
  --bundle DIR         serve an already-built web bundle instead of building
  --no-build           reuse the last bundle in target/tilo-local/web-bundle
  --release            build the optimised release bundle instead of quick dev
  --check              build/serve on an ephemeral port, verify every module
                       and WebAssembly file loads, and exit

Examples:
  cargo web
  cargo web --port 24190 --host-origin https://127.0.0.1:24195
  cargo web --no-build
  cargo web --check
";

#[allow(
    clippy::too_many_lines,
    reason = "CLI argument parsing, bundle build, and loopback server startup stay together"
)]
pub fn main(args: &[String]) -> Result<ExitCode, String> {
    let repo = repo_root()?;
    let (mut release, mut no_build, mut check) = (false, false, false);
    let mut port: Option<u16> = None;
    let mut host_origin: Option<String> = None;
    let mut peer_mode: Option<String> = None;
    let mut given = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--bundle" => {
                let dir = args.next().ok_or("--bundle needs a directory")?;
                given = Some(
                    std::env::current_dir()
                        .map_err(|e| e.to_string())?
                        .join(dir),
                );
            }
            "--port" => {
                let raw = args.next().ok_or("--port needs a port number")?;
                port = Some(
                    raw.parse::<u16>()
                        .map_err(|_| format!("invalid --port {raw}"))?,
                );
            }
            "--host-origin" => {
                let origin = args.next().ok_or("--host-origin needs a URL")?;
                host_origin = Some(origin.trim_end_matches('/').to_owned());
            }
            "--peer" => {
                let mode = args.next().ok_or("--peer needs server or browser")?;
                if mode != "server" && mode != "browser" {
                    return Err(format!(
                        "invalid --peer {mode} (expected server or browser)"
                    ));
                }
                peer_mode = Some(mode.clone());
            }
            "--no-build" => no_build = true,
            "--release" => release = true,
            "--check" => check = true,
            "-h" | "--help" | "help" => {
                print!("{HELP}");
                return Ok(ExitCode::SUCCESS);
            }
            other => return Err(format!("unknown option {other} (cargo web --help)")),
        }
    }

    if peer_mode.as_deref() == Some("server") && host_origin.is_none() {
        return Err("--peer server requires --host-origin".into());
    }
    let effective_peer = peer_mode.or_else(|| host_origin.as_ref().map(|_| "server".to_owned()));

    let began = Instant::now();
    let bundle = match given {
        Some(bundle) if bundle.is_dir() => bundle,
        Some(bundle) => {
            return Err(format!("{} is not a directory", bundle.display()));
        }
        None if no_build => {
            let out = target_dir(&repo).join(if release {
                "tilo-local/web-bundle-release"
            } else {
                "tilo-local/web-bundle"
            });
            if !out.join("index.html").is_file() {
                return Err(format!(
                    "no existing bundle in {} (run `cargo web` without --no-build first)",
                    out.display()
                ));
            }
            out
        }
        None => build_bundle(&repo, release)?,
    };
    let built = began.elapsed();

    let bind_port = port.unwrap_or(if check { 0 } else { 24190 });
    let listener = TcpListener::bind(("127.0.0.1", bind_port))
        .map_err(|error| format!("bind 127.0.0.1:{bind_port}: {error}"))?;
    let bound = listener
        .local_addr()
        .map_err(|error| format!("local_addr: {error}"))?;
    let origin = format!("http://127.0.0.1:{}", bound.port());

    let stop = Arc::new(AtomicBool::new(false));
    // A built page and its engine travel together. Older local builds
    // kept a separate source catalogue in the target directory.
    let packaged = bundle.join("tilolang-web");
    let tilolang_web = if !no_build || packaged.join("startup.json").is_file() {
        packaged
    } else {
        target_dir(&repo).join("tilolang-web")
    };
    let server = {
        let bundle = bundle.clone();
        let tilolang_web = tilolang_web.clone();
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            serve_loop(
                &listener,
                &bundle,
                &tilolang_web,
                host_origin.as_deref(),
                effective_peer.as_deref(),
                &stop,
            );
        })
    };

    let loaded = verify(&origin);
    if check {
        stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(bound);
        let _ = server.join();
        let loaded = loaded?;
        println!("ok: {loaded}");
        println!(
            "ok: serving {} at {origin}/ (ready in {})",
            bundle.display(),
            seconds(built)
        );
        println!("ok: cargo web --check passed");
        return Ok(ExitCode::SUCCESS);
    }
    let loaded = loaded?;
    println!("ok: {loaded}");
    println!(
        "ok: serving /tilolang-web/* from {}",
        tilolang_web.display()
    );
    println!(
        "ok: serving {} at {origin}/ (ready in {})",
        bundle.display(),
        seconds(built)
    );
    println!("    press Ctrl-C to stop");
    let _ = server.join();
    Ok(ExitCode::SUCCESS)
}

/// Assemble the same startup packages as the site. Keep the Cargo target
/// cache between builds, but never carry removed app files into a new page.
fn workspace_apps(repo: &Path, release: bool) -> Result<PathBuf, String> {
    if let Some(path) = std::env::var_os("TILO_WEB_APPS").filter(|p| !p.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    let profile = if release { "wasm-release" } else { "wasm-dev" };
    let out = target_dir(repo)
        .join("tilo-local")
        .join(format!("apps-{profile}"));
    if out.exists() {
        std::fs::remove_dir_all(&out).map_err(|error| format!("{}: {error}", out.display()))?;
    }
    let status = crate::bash()
        .env("PROFILE", profile)
        .arg(repo.join("crates/lang/tilolang-web/build-page.sh"))
        .arg(&out)
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err("the workspace apps did not build (above)".into());
    }
    Ok(out)
}

/// Build the web entry's bundle into the target directory: the development profile updated in place
/// (only what changed is redone), or the shipped profile from scratch.
fn build_bundle(repo: &Path, release: bool) -> Result<PathBuf, String> {
    let out = target_dir(repo).join(if release {
        "tilo-local/web-bundle-release"
    } else {
        "tilo-local/web-bundle"
    });
    let mut args: Vec<String> = Vec::new();
    let updating = !release && out.join("build.json").is_file();
    if release {
        let _ = std::fs::remove_dir_all(&out);
    } else {
        args.extend(["--profile".into(), "quick".into()]);
        if updating {
            args.push("--update".into());
        } else {
            let _ = std::fs::remove_dir_all(&out);
        }
    }
    std::fs::create_dir_all(&out).map_err(|error| format!("{}: {error}", out.display()))?;
    eprintln!(
        "==> building the web bundle (build.sh {}{})",
        args.join(" "),
        if updating { ", in place" } else { "" }
    );
    let began = Instant::now();
    let apps = workspace_apps(repo, release)?;
    let status = crate::bash()
        .env("TILO_WEB_APPS", apps)
        .arg(repo.join("crates/core/tilo-browser-runtime/scripts/build.sh"))
        .arg(&out)
        .args(&args)
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err("the web bundle did not build (above)".into());
    }
    if !out.join("build.json").is_file() {
        return Err(format!(
            "build.sh succeeded but left no build.json in {}",
            out.display()
        ));
    }
    eprintln!("==> bundle built in {}", seconds(began.elapsed()));
    Ok(out)
}

/// Accept loopback HTTP/1.1 connections and serve static bundle files, `/tilolang-web/*`, and `/entry.json`.
fn serve_loop(
    listener: &TcpListener,
    root: &Path,
    tilolang_web: &Path,
    host_origin: Option<&str>,
    peer_mode: Option<&str>,
    stop: &AtomicBool,
) {
    for stream in listener.incoming().flatten() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let root = root.to_path_buf();
        let tilolang_web = tilolang_web.to_path_buf();
        let host_origin = host_origin.map(str::to_owned);
        let peer_mode = peer_mode.map(str::to_owned);
        std::thread::spawn(move || {
            let _ = serve_one(
                stream,
                &root,
                &tilolang_web,
                host_origin.as_deref(),
                peer_mode.as_deref(),
            );
        });
    }
}

fn serve_one(
    mut stream: TcpStream,
    root: &Path,
    tilolang_web: &Path,
    host_origin: Option<&str>,
    peer_mode: Option<&str>,
) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");
    // Drain request headers.
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
    }
    if method != "GET" && method != "HEAD" {
        return write_response(
            &mut stream,
            405,
            "text/plain; charset=utf-8",
            b"GET only",
            false,
        );
    }
    let path = raw_target.split('?').next().unwrap_or("/");
    if path == "/entry.json" {
        let body = build_entry_json(host_origin, peer_mode);
        return write_response(
            &mut stream,
            200,
            "application/json; charset=utf-8",
            body.as_bytes(),
            method == "HEAD",
        );
    }
    if path.starts_with("/w/")
        && let Some(origin) = host_origin
    {
        return proxy_server_page(&mut stream, method, raw_target, origin);
    }
    let file = if let Some(rest) = path.strip_prefix("/tilolang-web/") {
        resolve_bundle_file(tilolang_web, rest)
    } else if let Some(rest) = path.strip_prefix("/fonts/") {
        resolve_bundle_file(root, path)
            .or_else(|| resolve_bundle_file(&tilolang_web.join("fonts"), rest))
    } else {
        resolve_bundle_file(root, path)
    };
    let Some(file) = file else {
        if path.starts_with("/fonts/")
            && let Some(origin) = host_origin
        {
            return proxy_server_page(&mut stream, method, raw_target, origin);
        }
        return write_response(
            &mut stream,
            404,
            "text/plain; charset=utf-8",
            b"not found",
            method == "HEAD",
        );
    };
    match std::fs::read(&file) {
        Ok(bytes) => write_response(
            &mut stream,
            200,
            content_type(&file),
            &bytes,
            method == "HEAD",
        ),
        Err(_) => write_response(
            &mut stream,
            404,
            "text/plain; charset=utf-8",
            b"not found",
            method == "HEAD",
        ),
    }
}

fn build_entry_json(host_origin: Option<&str>, peer_mode: Option<&str>) -> String {
    let peer_field = peer_mode
        .map(|mode| format!(r#","peer":"{}""#, escape_json(mode)))
        .unwrap_or_default();
    let Some(origin) = host_origin else {
        return match peer_mode {
            Some(mode) => format!(r#"{{"peer":"{}"}}"#, escape_json(mode)),
            None => "{}".to_owned(),
        };
    };
    let origin = origin.trim_end_matches('/');
    if let Some((workspace, name, entry)) = discover_home_workspace(origin) {
        let admission = format!("{origin}/{}", entry.trim_start_matches('/'));
        return format!(
            r#"{{"home":{{"workspace":"{}","name":"{}","admission":"{}","host":{{"origin":"{}"}}}}{peer_field}}}"#,
            escape_json(&workspace),
            escape_json(&name),
            escape_json(&admission),
            escape_json(origin),
        );
    }
    format!(
        r#"{{"home":{{"name":"Local","host":{{"origin":"{}"}}}}{peer_field}}}"#,
        escape_json(origin)
    )
}

/// Forward `GET`/`HEAD /w/*` to the local `--host-origin` server so server-as-peer pages
/// render on the same origin as the entry page.
fn proxy_server_page(
    client: &mut TcpStream,
    method: &str,
    raw_target: &str,
    origin: &str,
) -> std::io::Result<()> {
    let head_only = method == "HEAD";
    if let Some(host_port) = origin.strip_prefix("http://") {
        let Ok(mut upstream) = TcpStream::connect(host_port) else {
            return write_response(
                client,
                502,
                "text/plain; charset=utf-8",
                b"upstream unreachable",
                head_only,
            );
        };
        let _ = upstream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = upstream.set_write_timeout(Some(Duration::from_secs(10)));
        let req = format!(
            "{method} {raw_target} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n"
        );
        if upstream.write_all(req.as_bytes()).is_err() {
            return write_response(
                client,
                502,
                "text/plain; charset=utf-8",
                b"upstream write failed",
                head_only,
            );
        }
        let mut raw = Vec::new();
        if upstream.read_to_end(&mut raw).is_err() {
            return write_response(
                client,
                502,
                "text/plain; charset=utf-8",
                b"upstream read failed",
                head_only,
            );
        }
        client.write_all(&raw)?;
        return client.flush();
    }
    let url = format!("{}{}", origin.trim_end_matches('/'), raw_target);
    let mut cmd = Command::new("curl");
    cmd.args([
        "-sS",
        "--max-time",
        "10",
        "-w",
        "\n%{http_code}\n%{content_type}",
    ]);
    if head_only {
        cmd.arg("-I");
    }
    cmd.arg(&url);
    let Ok(output) = cmd.output() else {
        return write_response(
            client,
            502,
            "text/plain; charset=utf-8",
            b"upstream proxy failed",
            head_only,
        );
    };
    if !output.status.success() {
        return write_response(
            client,
            502,
            "text/plain; charset=utf-8",
            b"upstream unreachable",
            head_only,
        );
    }
    let raw = output.stdout;
    let Some((rest, ctype_bytes)) = split_last_line(&raw) else {
        return write_response(
            client,
            502,
            "text/plain; charset=utf-8",
            b"bad upstream response",
            head_only,
        );
    };
    let Some((body_bytes, code_bytes)) = split_last_line(rest) else {
        return write_response(
            client,
            502,
            "text/plain; charset=utf-8",
            b"bad upstream response",
            head_only,
        );
    };
    let ctype = String::from_utf8_lossy(ctype_bytes).into_owned();
    let code = std::str::from_utf8(code_bytes)
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(502);
    let body = if head_only { &[][..] } else { body_bytes };
    let kind = if ctype.is_empty() {
        "text/html; charset=utf-8"
    } else {
        &ctype
    };
    write_response(client, code, kind, body, head_only)
}

fn split_last_line(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let pos = bytes.iter().rposition(|&b| b == b'\n')?;
    let head = bytes.get(..pos)?;
    let tail = pos.checked_add(1).and_then(|start| bytes.get(start..))?;
    Some((head, tail))
}

fn escape_json(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Query `POST <origin>/directory` on a plain HTTP loopback host to auto-discover
/// the first open workspace (`workspace`, `name`, `entry`).
fn discover_home_workspace(origin: &str) -> Option<(String, String, String)> {
    let host_port = origin.strip_prefix("http://")?;
    let mut stream = TcpStream::connect(host_port).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let req = format!(
        "POST /directory HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut raw = String::new();
    stream.read_to_string(&mut raw).ok()?;
    let (_, body) = raw.split_once("\r\n\r\n")?;
    let ws_section = body.split("\"workspaces\"").nth(1)?;
    let workspace = extract_json_str(ws_section, "workspace")?;
    let name = extract_json_str(ws_section, "name").unwrap_or_else(|| "Workspace".to_owned());
    let entry =
        extract_json_str(ws_section, "entry").unwrap_or_else(|| format!("directory/{workspace}/"));
    Some((workspace, name, entry))
}

fn extract_json_str(haystack: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let rest = haystack.split(&needle).nth(1)?;
    let mut out = String::new();
    let mut escaped = false;
    for ch in rest.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

fn resolve_bundle_file(root: &Path, request_path: &str) -> Option<PathBuf> {
    let decoded = percent_decode(request_path);
    let trimmed = decoded.trim_start_matches('/');
    let rel = match trimmed {
        "" => PathBuf::from("index.html"),
        "app" | "app/" => PathBuf::from("app/index.html"),
        "sign-in" | "sign-in/" => PathBuf::from("sign-in.html"),
        other => PathBuf::from(other),
    };
    let mut clean = PathBuf::new();
    for comp in rel.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            _ => return None,
        }
    }
    let candidate = root.join(clean);
    if candidate.is_file() {
        Some(candidate)
    } else if candidate.is_dir() && candidate.join("index.html").is_file() {
        Some(candidate.join("index.html"))
    } else {
        None
    }
}

fn percent_decode(input: &str) -> String {
    let mut rest = input.as_bytes();
    let mut out = Vec::with_capacity(rest.len());
    while let Some((&first, tail)) = rest.split_first() {
        if first == b'%'
            && let Some((&hi_byte, after_hi)) = tail.split_first()
            && let Some((&lo_byte, after_lo)) = after_hi.split_first()
            && let (Some(hi), Some(lo)) = (hex_val(hi_byte), hex_val(lo_byte))
        {
            out.push((hi << 4) | lo);
            rest = after_lo;
            continue;
        }
        out.push(first);
        rest = tail;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => b.checked_sub(b'0'),
        b'a'..=b'f' => b.checked_sub(b'a').and_then(|v| v.checked_add(10)),
        b'A'..=b'F' => b.checked_sub(b'A').and_then(|v| v.checked_add(10)),
        _ => None,
    }
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "mjs" | "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "ftl" | "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn write_response(
    stream: &mut TcpStream,
    code: u16,
    kind: &str,
    body: &[u8],
    head_only: bool,
) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        502 => "Bad Gateway",
        _ => "Error",
    };
    write!(
        stream,
        "HTTP/1.1 {code} {reason}\r\n\
         Content-Type: {kind}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        body.len()
    )?;
    if !head_only {
        stream.write_all(body)?;
    }
    stream.flush()
}

/// One file of the site: its status, type and body.
struct Fetched {
    code: u16,
    kind: String,
    body: Vec<u8>,
}

/// `url` as a browser asks for it: the site answers a command-line client at `/` with its
/// installer script, as `curl https://tilo.sh | sh` gets it.
fn fetch(url: &str, accept: &str) -> Result<Fetched, String> {
    let mut curl = Command::new("curl");
    curl.args(["-sS", "--max-time", "30", "--compressed"])
        .args([
            "-A",
            "Mozilla/5.0 (X11; Linux x86_64) tilo-local page check",
        ])
        .args(["-H", &format!("Accept: {accept}")]);
    if let Some(site) = loopback_authority(url) {
        curl.args(["--resolve", &site]);
    }
    let out = curl
        .args(["-w", "\n%{http_code} %{content_type}", url])
        .output()
        .map_err(|error| format!("curl: {error}"))?;
    if !out.status.success() {
        return Err(format!(
            "{url}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let mut body = out.stdout;
    let split = body
        .iter()
        .rposition(|byte| *byte == b'\n')
        .ok_or_else(|| format!("{url}: no status from curl"))?;
    let trailer = body.split_off(split);
    let trailer = String::from_utf8_lossy(trailer.get(1..).unwrap_or_default()).into_owned();
    let (code, kind) = trailer.split_once(' ').unwrap_or((&trailer, ""));
    Ok(Fetched {
        code: code.parse().unwrap_or(0),
        kind: kind.to_owned(),
        body,
    })
}

/// Where a name under `localhost` is (`HOST:PORT:ADDRESS`, curl's `--resolve`), for the stack
/// serves the site as `tilo.localhost` and a resolver on the machine need not know that.
fn loopback_authority(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split('/').next()?;
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse::<u16>().ok()?),
        None => (authority, if scheme == "https" { 443 } else { 80 }),
    };
    let name = host.trim_end_matches('.').to_ascii_lowercase();
    let loopback = !host.starts_with('[') && (name == "localhost" || name.ends_with(".localhost"));
    loopback.then(|| format!("{host}:{port}:127.0.0.1"))
}

/// `reference` resolved against `base` (a URL ending in a file or a `/`).
fn resolve(base: &str, reference: &str) -> String {
    if reference.starts_with("http://") || reference.starts_with("https://") {
        return reference.to_owned();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("https", base));
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let mut parts: Vec<&str> = if reference.starts_with('/') {
        Vec::new()
    } else {
        // The directory `base` is in: its path without the file at the end.
        let mut dir: Vec<&str> = path.split('/').collect();
        dir.pop();
        dir.into_iter().filter(|part| !part.is_empty()).collect()
    };
    for part in reference.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("{scheme}://{host}/{}", parts.join("/"))
}

/// The module and WebAssembly files `text` (a page or a module) loads: what a static or dynamic
/// import, a `new URL(…, import.meta.url)` or a page's `href`/`src` names.
fn named_files(text: &str) -> Vec<String> {
    const LEADS: [&str; 6] = ["from", "import(", "import", "new URL(", "href=", "src="];
    let mut found = Vec::new();
    for lead in LEADS {
        let mut rest = text;
        while let Some((_, after)) = rest.split_once(lead) {
            rest = after;
            let after = after.trim_start();
            let Some(quote) = after.chars().next().filter(|c| "\"'`".contains(*c)) else {
                continue;
            };
            let Some((piece, _)) = after.get(1..).and_then(|inside| inside.split_once(quote))
            else {
                continue;
            };
            if names_a_file(piece) && !found.iter().any(|seen| seen == piece) {
                found.push(piece.to_owned());
            }
        }
    }
    found
}

/// Whether `piece` is a relative path to a module or WebAssembly file.
fn names_a_file(piece: &str) -> bool {
    let wanted = ["mjs", "js", "wasm"]
        .iter()
        .any(|ext| has_extension(piece, ext));
    let plain = !piece.is_empty()
        && piece.len() < 200
        && piece
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "./_-".contains(c));
    let relative = piece.starts_with("./")
        || piece.starts_with("../")
        || piece.starts_with('/')
        || piece.starts_with("pkg/");
    wanted && plain && relative
}

fn has_extension(url: &str, extension: &str) -> bool {
    Path::new(url)
        .extension()
        .is_some_and(|found| found.eq_ignore_ascii_case(extension))
}

/// Load the page as a browser starts it; what loaded, or what did not.
fn verify(origin: &str) -> Result<String, String> {
    let page_url = format!("{origin}/");
    let page = fetch(&page_url, "text/html")?;
    if page.code != 200 || !page.kind.starts_with("text/html") {
        return Err(format!(
            "{page_url} answered {} {} instead of the entry page",
            page.code, page.kind
        ));
    }
    let mut queue: VecDeque<(String, String)> = named_files(&String::from_utf8_lossy(&page.body))
        .into_iter()
        .map(|file| (resolve(&page_url, &file), page_url.clone()))
        .collect();
    // The shell resolves these at runtime, so the static import walk
    // cannot discover them. Check the same URLs the page will use.
    for name in ["tilolang_web.js", "tilolang_web_bg.wasm"] {
        queue.push_back((format!("{origin}/tilolang-web/{name}"), page_url.clone()));
    }
    for name in ["apps-index.json", "startup.json"] {
        let url = format!("{origin}/tilolang-web/{name}");
        let file = fetch(&url, "application/json")?;
        if file.code != 200 || !file.kind.starts_with("application/json") || file.body.is_empty() {
            return Err(format!("could not load {url} (HTTP {})", file.code));
        }
    }
    let mut seen = BTreeSet::new();
    let (mut modules, mut missing, mut runtime_js, mut runtime_wasm) =
        (0_usize, Vec::new(), None, None);
    while let Some((url, from)) = queue.pop_front() {
        if !url.starts_with(origin) || !seen.insert(url.clone()) || seen.len() > 2000 {
            continue;
        }
        let file = fetch(&url, "*/*")?;
        if file.code != 200 {
            if url.ends_with("/pkg/__wasm_split.js") {
                continue;
            }
            missing.push(format!("{url} ({}, named by {from})", file.code));
            continue;
        }
        if has_extension(&url, "wasm") {
            if !file.body.starts_with(b"\0asm") {
                missing.push(format!("{url} is not WebAssembly (named by {from})"));
            } else if url.ends_with("/pkg/tilo_browser_runtime_bg.wasm") {
                runtime_wasm = Some(file.body.len());
            }
            continue;
        }
        if !file.kind.contains("javascript") {
            missing.push(format!(
                "{url} is served as {:?}, not JavaScript",
                file.kind
            ));
            continue;
        }
        modules = modules.saturating_add(1);
        if url.ends_with("/pkg/tilo_browser_runtime.js") {
            runtime_js = Some(url.clone());
            // The glue fetches its module beside itself (`new URL(…, import.meta.url)`).
            queue.push_back((resolve(&url, "tilo_browser_runtime_bg.wasm"), url.clone()));
        }
        for named in named_files(&String::from_utf8_lossy(&file.body)) {
            queue.push_back((resolve(&url, &named), url.clone()));
        }
    }
    if runtime_js.is_none() {
        missing.push("no module names the runtime module pkg/tilo_browser_runtime.js".into());
    }
    if runtime_wasm.is_none() {
        missing.push(
            "the runtime's WebAssembly (pkg/tilo_browser_runtime_bg.wasm) did not load".into(),
        );
    }
    if !missing.is_empty() {
        return Err(format!(
            "the page would not start; missing or broken:\n  {}",
            missing.join("\n  ")
        ));
    }
    Ok(format!(
        "the page loads: {modules} modules, the runtime module and its WebAssembly ({} bytes)",
        runtime_wasm.unwrap_or(0)
    ))
}

#[cfg(test)]
mod tests {
    use super::{loopback_authority, named_files, resolve};

    #[test]
    fn sends_a_name_under_localhost_to_this_machine() {
        assert_eq!(
            loopback_authority("http://tilo.localhost:24320/entry.json").as_deref(),
            Some("tilo.localhost:24320:127.0.0.1")
        );
        assert_eq!(
            loopback_authority("http://localhost/").as_deref(),
            Some("localhost:80:127.0.0.1")
        );
        assert_eq!(loopback_authority("https://tilo.sh/"), None);
        assert_eq!(loopback_authority("http://127.0.0.1:24320/"), None);
    }

    #[test]
    fn resolves_like_a_browser() {
        let page = "https://tilo.localhost:24120/";
        assert_eq!(
            resolve(page, "./v/abc/entry.mjs"),
            "https://tilo.localhost:24120/v/abc/entry.mjs"
        );
        let module = "https://tilo.localhost:24120/v/abc/host.mjs";
        assert_eq!(
            resolve(module, "./pkg/tilo_browser_runtime.js"),
            "https://tilo.localhost:24120/v/abc/pkg/tilo_browser_runtime.js"
        );
        assert_eq!(
            resolve(module, "../x.mjs"),
            "https://tilo.localhost:24120/v/x.mjs"
        );
        assert_eq!(
            resolve(module, "/a.js"),
            "https://tilo.localhost:24120/a.js"
        );
    }

    #[test]
    fn finds_the_modules_a_page_names() {
        let text = r#"<link rel="modulepreload" href="./v/a/entry.mjs"><script type="module" src='./v/a/host.mjs'></script>
            // the page's own words, which a quote in them does not confuse
            import init,* as runtime from './pkg/tilo_browser_runtime.js';
            const split = await import('./pkg/__wasm_split.js'); const words = "not ./a/module.js please";
            const imports = { "./tilo_browser_runtime_bg.js": import0 };
            const url = new URL("compute/worker.mjs", import.meta.url);"#;
        assert_eq!(
            named_files(text),
            [
                "./pkg/tilo_browser_runtime.js",
                "./pkg/__wasm_split.js",
                "./v/a/entry.mjs",
                "./v/a/host.mjs"
            ]
        );
    }
}
