//! Unified cross-platform Tilo app builder (`tilo package build`).
//!
//! One command to build any Tilo app for Desktop (`linux`, `macos`, `windows`,
//! `tilo-os`) or Android (`arm64-v8a`, `armeabi-v7a`, `x86_64`, `universal`)
//! without ad-hoc shell scripts.
//!
//! Runtime modes:
//! - `standalone` (default): embeds full Tilo device identity, enrollment, and
//!   Iroh `DirectSync` so the app operates as a full Tilo device on its own.
//! - `companion`: thin build intended to delegate identity, resources, and sync
//!   to an installed Tilo Core service app.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, ValueEnum};

use crate::TargetPlatform;

/// How the built app connects to Tilo identity and resources.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum RuntimeMode {
    /// Self-contained Tilo device: embeds identity, pairing, and peer sync.
    #[default]
    Standalone,
    /// Thin app build delegating identity & sync to a shared Tilo Core app.
    Companion,
}

/// Target chipset / ABI for the build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum BuildArch {
    /// 64-bit ARM (modern Android phones/tablets, Apple Silicon, ARM64 Linux).
    #[default]
    #[value(name = "arm64-v8a", alias = "aarch64", alias = "arm64")]
    Arm64,
    /// 32-bit `ARMv7` (E-Ink readers such as Tolino Vision 6).
    #[value(name = "armeabi-v7a", alias = "armv7")]
    Armv7,
    /// 64-bit `x86_64` (desktops and Android emulators).
    #[value(name = "x86_64", alias = "amd64")]
    X86_64,
    /// Universal Android APK bundling both `arm64-v8a` and `armeabi-v7a`.
    Universal,
}

#[derive(Args)]
pub(crate) struct BuildArgs {
    /// Tilo app name under `apps/` (e.g. `ebook`).
    #[arg(long)]
    pub app: String,
    /// Target platform (`android`, `linux`, `macos`, `windows`, `tilo-os`).
    #[arg(long, value_enum)]
    pub target: TargetPlatform,
    /// Target chipset / ABI (`arm64-v8a`, `armeabi-v7a`, `x86_64`, `universal`).
    #[arg(long, value_enum, default_value_t = BuildArch::Arm64)]
    pub arch: BuildArch,
    /// Runtime packaging mode (`standalone` embeds full Tilo device identity & sync;
    /// `companion` targets a shared Tilo Core service app).
    #[arg(long, value_enum, default_value_t = RuntimeMode::Standalone)]
    pub mode: RuntimeMode,
    /// Optional output path for the built artifact (e.g. `.apk`).
    #[arg(short = 'o', long)]
    pub output: Option<PathBuf>,
    /// Workspace root (auto-detected from current directory when omitted).
    #[arg(long)]
    pub workspace: Option<PathBuf>,
}

pub(crate) fn run(args: &BuildArgs) -> Result<()> {
    let root = match &args.workspace {
        Some(p) => p.clone(),
        None => find_workspace_root()?,
    };
    match args.target {
        TargetPlatform::Android => build_android(&root, args),
        TargetPlatform::Linux
        | TargetPlatform::Macos
        | TargetPlatform::Windows
        | TargetPlatform::TiloOs => build_desktop(&root, args),
    }
}

fn find_workspace_root() -> Result<PathBuf> {
    let mut cur = std::env::current_dir().context("read current_dir")?;
    loop {
        if cur.join("Cargo.toml").is_file() && cur.join("apps").is_dir() {
            return Ok(cur);
        }
        if !cur.pop() {
            bail!("could not locate Tilo workspace root (pass --workspace <path>)");
        }
    }
}

fn cargo_bin() -> PathBuf {
    if let Ok(c) = std::env::var("CARGO")
        && !c.is_empty()
    {
        return PathBuf::from(c);
    }
    if let Ok(home) = std::env::var("HOME") {
        let rustup_cargo = PathBuf::from(home).join(".cargo/bin/cargo");
        if rustup_cargo.is_file() {
            return rustup_cargo;
        }
    }
    PathBuf::from("cargo")
}

fn run_checked(cmd: &mut Command, step: &str) -> Result<()> {
    let status = cmd
        .status()
        .with_context(|| format!("failed to spawn {step}"))?;
    if !status.success() {
        bail!("{step} failed with status {status}");
    }
    Ok(())
}

fn build_desktop(root: &Path, args: &BuildArgs) -> Result<()> {
    let mut cmd = Command::new(cargo_bin());
    cmd.current_dir(root)
        .args(["build", "-p", &args.app, "--release"]);
    if args.mode == RuntimeMode::Companion {
        cmd.args(["--features", "thin"]);
    }
    eprintln!(
        "==> Building Tilo app `{}` for {:?} ({:?}, {:?})...",
        args.app, args.target, args.arch, args.mode
    );
    run_checked(&mut cmd, "cargo build")?;
    let bin = root.join("target/release").join(&args.app);
    if let Some(out) = &args.output {
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(&bin, out)
            .with_context(|| format!("copy {} -> {}", bin.display(), out.display()))?;
        println!("{}", out.display());
    } else {
        println!("{}", bin.display());
    }
    Ok(())
}

fn build_android(root: &Path, args: &BuildArgs) -> Result<()> {
    if args.mode == RuntimeMode::Companion {
        bail!(
            "companion Android builds (delegating identity & sync to a Tilo Core service app) \
             are not yet wired; use --mode standalone for self-contained device builds"
        );
    }

    let android_crate = format!("{}-android", args.app);
    let app_dir = root.join("apps").join(&android_crate);
    let android_dir = app_dir.join("android");
    if !android_dir.is_dir() {
        bail!(
            "Android target directory not found at {} (expected apps/{}-android/android)",
            android_dir.display(),
            args.app
        );
    }

    let sdk = android_sdk_dir()?;
    let build_tools = newest_subdir(&sdk.join("build-tools"))
        .context("locate Android SDK build-tools (set ANDROID_HOME)")?;
    let platform_jar = newest_subdir(&sdk.join("platforms"))
        .context("locate Android SDK platforms (set ANDROID_HOME)")?
        .join("android.jar");
    let ndk = newest_subdir(&sdk.join("ndk")).context("locate Android NDK (set ANDROID_HOME)")?;

    let out_dir = app_dir.join("build-apk");
    let stage_dir = out_dir.join("apk_stage");
    let classes_dir = out_dir.join("classes");
    let dex_dir = out_dir.join("dex");
    for d in [&stage_dir, &classes_dir, &dex_dir] {
        if d.exists() {
            fs::remove_dir_all(d)?;
        }
        fs::create_dir_all(d)?;
    }

    compile_android_rust_abis(root, &ndk, &android_crate, args.arch, &stage_dir)?;
    let paths = ApkStagePaths {
        android_dir: &android_dir,
        build_tools: &build_tools,
        platform_jar: &platform_jar,
        out_dir: &out_dir,
        stage_dir: &stage_dir,
        classes_dir: &classes_dir,
        dex_dir: &dex_dir,
    };
    let final_apk = package_android_apk(&paths, args)?;
    println!("{}", final_apk.display());
    Ok(())
}

struct ApkStagePaths<'a> {
    android_dir: &'a Path,
    build_tools: &'a Path,
    platform_jar: &'a Path,
    out_dir: &'a Path,
    stage_dir: &'a Path,
    classes_dir: &'a Path,
    dex_dir: &'a Path,
}

fn compile_android_rust_abis(
    root: &Path,
    ndk: &Path,
    android_crate: &str,
    arch: BuildArch,
    stage_dir: &Path,
) -> Result<()> {
    let abis: &[(&str, &str, &str)] = match arch {
        BuildArch::Arm64 => &[(
            "arm64-v8a",
            "aarch64-linux-android",
            "aarch64-linux-android27-clang",
        )],
        BuildArch::Armv7 => &[(
            "armeabi-v7a",
            "armv7-linux-androideabi",
            "armv7a-linux-androideabi27-clang",
        )],
        BuildArch::X86_64 => &[(
            "x86_64",
            "x86_64-linux-android",
            "x86_64-linux-android27-clang",
        )],
        BuildArch::Universal => &[
            (
                "arm64-v8a",
                "aarch64-linux-android",
                "aarch64-linux-android27-clang",
            ),
            (
                "armeabi-v7a",
                "armv7-linux-androideabi",
                "armv7a-linux-androideabi27-clang",
            ),
        ],
    };

    let lib_name = format!("lib{}.so", android_crate.replace('-', "_"));
    for (abi, rust_target, clang_bin) in abis {
        let linker = ndk
            .join("toolchains/llvm/prebuilt/linux-x86_64/bin")
            .join(clang_bin);
        if !linker.is_file() {
            bail!("Android NDK linker not found at {}", linker.display());
        }
        let cc_env = format!("CC_{}", rust_target.replace('-', "_"));
        let linker_env = format!(
            "CARGO_TARGET_{}_LINKER",
            rust_target.to_ascii_uppercase().replace('-', "_")
        );
        eprintln!("==> Compiling Rust core for {abi} ({rust_target})...");
        let mut cmd = Command::new(cargo_bin());
        cmd.current_dir(root)
            .env(&cc_env, &linker)
            .env(&linker_env, &linker)
            .args([
                "build",
                "-p",
                android_crate,
                "--lib",
                "--target",
                rust_target,
                "--release",
            ]);
        run_checked(&mut cmd, &format!("cargo build ({rust_target})"))?;

        let so_path = root
            .join("target")
            .join(rust_target)
            .join("release")
            .join(&lib_name);
        let dst_dir = stage_dir.join("lib").join(abi);
        fs::create_dir_all(&dst_dir)?;
        fs::copy(&so_path, dst_dir.join(&lib_name))
            .with_context(|| format!("copy {}", so_path.display()))?;
    }
    Ok(())
}

fn package_android_apk(paths: &ApkStagePaths<'_>, args: &BuildArgs) -> Result<PathBuf> {
    eprintln!("==> Compiling Java frontend...");
    let mut java_files = Vec::new();
    collect_files_with_ext(&paths.android_dir.join("src"), "java", &mut java_files)?;
    let mut javac = Command::new("javac");
    javac
        .args(["-source", "11", "-target", "11", "-classpath"])
        .arg(paths.platform_jar)
        .arg("-d")
        .arg(paths.classes_dir)
        .args(&java_files);
    run_checked(&mut javac, "javac")?;

    eprintln!("==> Dexing with d8...");
    let mut class_files = Vec::new();
    collect_files_with_ext(paths.classes_dir, "class", &mut class_files)?;
    let mut d8 = Command::new(paths.build_tools.join("d8"));
    d8.args(["--min-api", "27", "--lib"])
        .arg(paths.platform_jar)
        .arg("--output")
        .arg(paths.dex_dir)
        .args(&class_files);
    run_checked(&mut d8, "d8")?;

    eprintln!("==> Packaging resources & assets with aapt2...");
    let base_apk = paths.out_dir.join("base.apk");
    let mut aapt2 = Command::new(paths.build_tools.join("aapt2"));
    aapt2
        .arg("link")
        .arg("-o")
        .arg(&base_apk)
        .arg("-I")
        .arg(paths.platform_jar)
        .arg("--manifest")
        .arg(paths.android_dir.join("AndroidManifest.xml"))
        .arg("-A")
        .arg(paths.android_dir.join("assets"))
        .args([
            "--min-sdk-version",
            "27",
            "--target-sdk-version",
            "34",
            "--version-code",
            "1",
            "--version-name",
            "0.1.0",
        ]);
    run_checked(&mut aapt2, "aapt2 link")?;

    let unsigned_apk = paths.out_dir.join("unsigned.apk");
    fs::copy(
        paths.dex_dir.join("classes.dex"),
        paths.stage_dir.join("classes.dex"),
    )?;
    fs::copy(&base_apk, &unsigned_apk)?;
    let mut zip = Command::new("zip");
    zip.current_dir(paths.stage_dir)
        .args(["-q", "-r"])
        .arg(&unsigned_apk)
        .args(["classes.dex", "lib"]);
    run_checked(&mut zip, "zip merge")?;

    let aligned_apk = paths.out_dir.join("aligned.apk");
    let mut zipalign = Command::new(paths.build_tools.join("zipalign"));
    zipalign
        .args(["-f", "-p", "4"])
        .arg(&unsigned_apk)
        .arg(&aligned_apk);
    run_checked(&mut zipalign, "zipalign")?;

    let keystore = ensure_debug_keystore()?;
    let abi_tag = match args.arch {
        BuildArch::Arm64 => "arm64-v8a",
        BuildArch::Armv7 => "armeabi-v7a",
        BuildArch::X86_64 => "x86_64",
        BuildArch::Universal => "universal",
    };
    let final_apk = args.output.clone().unwrap_or_else(|| {
        paths
            .out_dir
            .join(format!("tilo-{}-{abi_tag}.apk", args.app))
    });
    if let Some(parent) = final_apk.parent() {
        fs::create_dir_all(parent)?;
    }

    eprintln!("==> Signing APK...");
    let mut apksigner = Command::new(paths.build_tools.join("apksigner"));
    apksigner
        .args(["sign", "--ks"])
        .arg(&keystore)
        .args([
            "--ks-pass",
            "pass:android",
            "--ks-key-alias",
            "androiddebugkey",
            "--key-pass",
            "pass:android",
            "--out",
        ])
        .arg(&final_apk)
        .arg(&aligned_apk);
    run_checked(&mut apksigner, "apksigner")?;
    Ok(final_apk)
}

fn android_sdk_dir() -> Result<PathBuf> {
    if let Ok(p) = std::env::var("ANDROID_HOME")
        && !p.is_empty()
    {
        return Ok(PathBuf::from(p));
    }
    let home = std::env::var("HOME").context("HOME not set")?;
    let sdk = PathBuf::from(home).join("Android/Sdk");
    if sdk.is_dir() {
        return Ok(sdk);
    }
    Err(anyhow!("Android SDK not found; set ANDROID_HOME"))
}

fn newest_subdir(dir: &Path) -> Result<PathBuf> {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("read {}", dir.display()))?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    entries.sort();
    entries
        .pop()
        .ok_or_else(|| anyhow!("no subdirectories in {}", dir.display()))
}

fn collect_files_with_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir).with_context(|| format!("read {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            collect_files_with_ext(&path, ext, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(path);
        }
    }
    Ok(())
}

fn ensure_debug_keystore() -> Result<PathBuf> {
    let home = std::env::var("HOME").context("HOME not set")?;
    let ks = PathBuf::from(home).join(".android/debug.keystore");
    if ks.is_file() {
        return Ok(ks);
    }
    if let Some(parent) = ks.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut kt = Command::new("keytool");
    kt.args(["-genkey", "-v", "-keystore"]).arg(&ks).args([
        "-storepass",
        "android",
        "-alias",
        "androiddebugkey",
        "-keypass",
        "android",
        "-keyalg",
        "RSA",
        "-keysize",
        "2048",
        "-validity",
        "10000",
        "-dname",
        "CN=Android Debug,O=Android,C=US",
    ]);
    run_checked(&mut kt, "keytool")?;
    Ok(ks)
}
