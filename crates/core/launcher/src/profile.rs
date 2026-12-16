//! The system read profile — the only host paths a sandboxed app can see without a
//! user's consent.
//!
//! The set is fixed and independent of the manifest because these paths are a property
//! of running a GUI app, not of an individual package.

use std::path::{Path, PathBuf};

/// Read-only host paths every sandboxed app gets.
pub const SYSTEM_READ_PATHS: &[&str] = &[
    // Dynamic loader + C library: an app whose ELF can't find its interpreter doesn't start — the
    // floor below which nothing runs.
    "/usr/lib",
    "/usr/lib64",
    "/lib",
    "/lib64",
    "/usr/lib/locale",
    "/etc/ld.so.cache",
    "/etc/ld.so.conf",
    "/etc/ld.so.conf.d",
    // Text rendering: the toolkit renders every string through cosmic-text; without fonts an app draws
    // empty boxes.
    "/usr/share/fonts",
    "/usr/share/fontconfig",
    "/etc/fonts",
    // Spelling dictionaries: every toolkit text field checks spelling in-process against the system
    // Hunspell dictionaries (the `spellcheck` crate's `DICTIONARY_DIRS`).
    "/usr/share/hunspell",
    "/usr/share/myspell",
    // Keyboard layout data: `xkb_context_new` returns NULL without its default include path, and winit
    // unwraps that into a panic — every sandboxed Wayland app dies before painting.
    "/usr/share/X11/xkb",
    "/usr/share/X11/locale",
    // Language packs: every app's and the toolkit's catalogues in each language other than English,
    // which the packages leave out (`ui::i18n::language_pack_roots`); without them an app speaks only
    // English.
    SANDBOX_LANGUAGE_PACKS,
    "/usr/share/tilo/language-packs",
    // GPU loader manifests + driver data (vendor-neutral); which device is narrowed separately by
    // `push_gpu_selection`.
    "/usr/share/vulkan",
    "/usr/share/glvnd",
    "/usr/share/drirc.d",
    "/usr/share/libdrm",
    "/usr/share/nvidia",
    "/etc/vulkan",
    // Mesa and the Vulkan loader enumerate PCI devices and read driver attributes out of sysfs.
    "/sys",
    // Locale + machine facts: `/etc/machine-id` is read by graphics/D-Bus client libraries at startup
    // — identifies the machine, not the person.
    "/etc/machine-id",
    "/etc/os-release",
    "/usr/share/zoneinfo",
    "/etc/localtime",
];

/// What a sandboxed process may reach of the network: whether it holds a network grant at all,
/// and whether that grant is the host's own network (which is the only one the resolver files
/// serve; a proxied launch resolves no name itself).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NetworkGrant {
    pub granted: bool,
    pub shares_host_network: bool,
}

impl NetworkGrant {
    /// No grant: the process reaches nothing and reads no public trust store.
    pub const NONE: Self = Self {
        granted: false,
        shares_host_network: false,
    };

    /// The host's own network, through `--share-net`.
    pub const HOST: Self = Self {
        granted: true,
        shares_host_network: true,
    };

    /// The network a proxy carries: reachable, and no name resolved in the process itself.
    pub const PROXIED: Self = Self {
        granted: true,
        shares_host_network: false,
    };

    /// The grant a launch's egress decision amounts to.
    #[cfg(any(unix, windows))]
    #[must_use]
    pub fn of(decision: &crate::egress_proxy::EgressDecision) -> Self {
        match decision {
            crate::egress_proxy::EgressDecision::Blocked => Self::NONE,
            crate::egress_proxy::EgressDecision::Unrestricted => Self::HOST,
            crate::egress_proxy::EgressDecision::Filtered(_) => Self::PROXIED,
        }
    }
}

/// The public trust store a sandboxed process with a network grant reads to check a server's
/// identity. Only these; the private keys a `/etc/pki` bind would carry (`/etc/pki/tls/private`)
/// are never named here. A process without a grant reads none of it.
pub const TLS_TRUST_PATHS: &[&str] = &[
    // Tilo OS's trust store: `ca-certificates`' extracted PEM bundle, the file the Rust TLS stack
    // opens, and the anchors it extracts from.
    "/etc/pki/ca-trust/extracted",
    // Fedora's conventional certificate directory: `ca-bundle.crt` and `cert.pem` are links into
    // the extracted bundle above, and the directory is where programs are told roots live.
    "/etc/pki/tls/certs",
    // The Debian and openSUSE spelling of the same store (`ca-certificates.crt` and its hashed
    // links), which Tilo's loader reads where it is the bundle that exists.
    "/etc/ssl/certs",
    // Fedora's crypto policy: the back-end files OpenSSL, GnuTLS and NSS read for their trust and
    // cipher defaults.
    "/etc/crypto-policies/back-ends",
    // The PKCS#11 root module the NSS stacks behind Firefox and Chromium open their roots through.
    "/etc/alternatives/libnssckbi.so",
    "/etc/alternatives/libnssckbi.so.x86_64",
    "/etc/alternatives/libnssckbi.so.aarch64",
];

/// Read-only paths added **only** when the launch shares the host network namespace.
pub const NETWORK_READ_PATHS: &[&str] = &["/etc/resolv.conf", "/etc/hosts"];

/// GPU device nodes, bound with `--dev-bind-try` for an app granted the `gpu` capability
/// ([`crate::gpu::granted`]) and for no other.
pub const GPU_DEVICE_PATHS: &[&str] = &[
    "/dev/dri",
    "/dev/nvidia0",
    "/dev/nvidiactl",
    "/dev/nvidia-modeset",
    "/dev/nvidia-uvm",
    "/dev/nvidia-uvm-tools",
    "/dev/nvidia-caps",
];

/// Paths below the profile's binds that an app must not see, each covered by an empty read-only tmpfs.
pub const HIDDEN_PATHS: &[&str] = &["/sys/fs/cgroup"];

/// Where an app sees the language packs the person installed (`tilo_paths::language_packs_dir`), bound
/// read-only: the same path as `ui::i18n::SANDBOX_LANGUAGE_PACKS`.
pub const SANDBOX_LANGUAGE_PACKS: &str = "/var/lib/tilo/language-packs";

/// What is bound at `path` of the profile: the person's installed language packs at
/// [`SANDBOX_LANGUAGE_PACKS`] when they have any, else the path itself.
fn bind_source(path: &str) -> String {
    if path == SANDBOX_LANGUAGE_PACKS
        && let Some(installed) = tilo_paths::language_packs_dir().filter(|dir| dir.is_dir())
        && let Some(installed) = installed.to_str()
    {
        return installed.to_owned();
    }
    path.to_owned()
}

/// Push the profile's binds onto a bwrap argv: the fixed read profile every sandbox gets, the
/// public trust store only a process with a network grant gets, and the resolver files only a
/// launch that shares the host's network gets.
pub fn push_system_profile(argv: &mut Vec<String>, network: NetworkGrant) {
    for path in SYSTEM_READ_PATHS {
        push(argv, "--ro-bind-try", &bind_source(path), path);
    }
    if network.granted {
        push_tls_trust(argv);
    }
    for path in HIDDEN_PATHS {
        argv.extend(["--tmpfs", path, "--remount-ro", path].map(str::to_string));
    }
    if network.shares_host_network {
        for path in NETWORK_READ_PATHS {
            push(argv, "--ro-bind-try", path, path);
        }
    }
}

/// Bind the GPU device nodes, for an app granted `gpu` only.
pub fn push_gpu_devices(argv: &mut Vec<String>) {
    for path in GPU_DEVICE_PATHS {
        push(argv, "--dev-bind-try", path, path);
    }
}

/// No device node of a GPU in the sandbox: an empty `/dev/dri` over the ones [`push_gpu_devices`]
/// bound, for an app that renders in software on a machine whose render nodes drive no GPU.
pub fn hide_gpu_devices(argv: &mut Vec<String>) {
    argv.push("--tmpfs".to_owned());
    argv.push("/dev/dri".to_owned());
}

/// The profile as Landlock read-only rules.
pub fn landlock_ro_paths(network: NetworkGrant) -> Vec<PathBuf> {
    let trust = if network.granted {
        TLS_TRUST_PATHS
    } else {
        &[]
    };
    let resolver = if network.shares_host_network {
        NETWORK_READ_PATHS
    } else {
        &[]
    };
    SYSTEM_READ_PATHS
        .iter()
        .chain(trust.iter())
        .chain(resolver.iter())
        .map(PathBuf::from)
        .collect()
}

/// Bind the public trust store read-only, for a process that holds a network grant: the one
/// place the store enters a sandbox ([`landlock_ro_paths`] names the same list to Landlock).
pub fn push_tls_trust(argv: &mut Vec<String>) {
    for path in TLS_TRUST_PATHS {
        push(argv, "--ro-bind-try", path, path);
    }
}

/// The GPU device nodes as Landlock read-write rules, for an app granted `gpu`.
pub fn landlock_rw_device_paths() -> Vec<PathBuf> {
    GPU_DEVICE_PATHS.iter().map(PathBuf::from).collect()
}

/// Landlock read-write rules for an engine that builds its own sandbox inside ours, keyed on the
/// seccomp profile the launch was granted.
pub fn landlock_rw_nested_sandbox_paths(profile: crate::seccomp::SeccompProfile) -> Vec<PathBuf> {
    if profile.allows_nested_sandbox() {
        vec![PathBuf::from("/proc")]
    } else {
        Vec::new()
    }
}

/// Whether `path` is covered by the read profile — used to explain a refusal ("this is already yours")
/// rather than to grant anything.
pub fn covers(path: &Path) -> bool {
    SYSTEM_READ_PATHS
        .iter()
        .chain(NETWORK_READ_PATHS.iter())
        .any(|p| path == Path::new(p) || path.starts_with(p))
}

fn push(argv: &mut Vec<String>, kind: &str, src: &str, dst: &str) {
    argv.push(kind.to_string());
    argv.push(src.to_string());
    argv.push(dst.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn the_system_profile_binds_read_only_and_names_no_user_path;

        phase the_system_profile_names_no_user_path_and_not_the_root;
        {
            {
                for p in SYSTEM_READ_PATHS
                    .iter()
                    .chain(TLS_TRUST_PATHS.iter())
                    .chain(NETWORK_READ_PATHS.iter())
                    .chain(GPU_DEVICE_PATHS.iter())
                {
                    assert!(
                        p.starts_with('/'),
                        "{p} is not absolute; a relative entry resolves against \
                     whatever cwd the launcher inherited"
                    );
                    assert!(
                        !p.contains('~') && !p.contains('$'),
                        "{p} contains a placeholder; the profile is expanded by \
                     nobody and must be literal"
                    );
                    assert!(
                        !p.starts_with("/home") && !p.starts_with("/root"),
                        "{p} is a home directory: the profile must carry no user content"
                    );
                    assert!(
                        !p.contains(".."),
                        "{p} contains `..`; profile entries are literal paths"
                    );
                }
            }
            {
                for p in SYSTEM_READ_PATHS
                    .iter()
                    .chain(TLS_TRUST_PATHS.iter())
                    .chain(NETWORK_READ_PATHS.iter())
                    .chain(GPU_DEVICE_PATHS.iter())
                {
                    assert_ne!(*p, "/", "the root filesystem is not a profile entry");
                    assert!(
                        Path::new(p).components().count() >= 2,
                        "{p} is a top-level directory; the profile names specific \
                     subtrees, not whole filesystems"
                    );
                }
            }
        }

        phase the_persons_language_packs_are_bound_where_apps_read_them;
        // The language packs a person installed are theirs, in their data directory; every app they run
        // reads them where the toolkit looks in a sandbox, read-only.
        {
            let data = tempfile::tempdir().unwrap();
            let mut env = tilo_test_env::ScopedEnv::new();
            env.set("XDG_DATA_HOME", data.path());
            assert_eq!(bind_source(SANDBOX_LANGUAGE_PACKS), SANDBOX_LANGUAGE_PACKS);
            let installed = data.path().join("tilo/language-packs");
            std::fs::create_dir_all(installed.join("de-DE")).unwrap();
            let mut argv = Vec::new();
            push_system_profile(&mut argv, NetworkGrant::NONE);
            assert!(
                argv.windows(3).any(|w| w[0] == "--ro-bind-try"
                    && w[1] == installed.to_str().unwrap()
                    && w[2] == SANDBOX_LANGUAGE_PACKS),
                "{argv:?}"
            );
            assert!(landlock_ro_paths(NetworkGrant::NONE).contains(&PathBuf::from(SANDBOX_LANGUAGE_PACKS)));
        }

        phase the_profile_binds_read_only_and_devices_as_devices;
        {
            {
                let mut argv = Vec::new();
                push_system_profile(&mut argv, NetworkGrant::NONE);
                assert!(
                    argv.windows(3).any(|w| w[0] == "--ro-bind-try"
                        && w[1] == "/usr/share/fonts"
                        && w[2] == "/usr/share/fonts"),
                    "fonts must be read-only: {argv:?}"
                );
                // Without it every sandboxed Wayland app panics on `XKBNotFound` before it paints.
                assert!(
                    argv.windows(3).any(|w| w[0] == "--ro-bind-try"
                        && w[1] == "/usr/share/X11/xkb"
                        && w[2] == "/usr/share/X11/xkb"),
                    "the xkb keymap data must be read-only in the sandbox: {argv:?}"
                );
                // Every text field checks spelling in-process; without the dictionaries (bound and
                // Landlock-readable) non-English checking silently finds nothing.
                for dictionaries in ["/usr/share/hunspell", "/usr/share/myspell"] {
                    assert!(
                        argv.windows(3).any(|w| w[0] == "--ro-bind-try"
                            && w[1] == dictionaries
                            && w[2] == dictionaries),
                        "{dictionaries} must be read-only in the sandbox: {argv:?}"
                    );
                    assert!(
                        landlock_ro_paths(NetworkGrant::NONE).contains(&PathBuf::from(dictionaries)),
                        "{dictionaries} must be readable under Landlock"
                    );
                }
                // The GPU is not part of what every app gets: an app draws through its workspace's render
                // service unless it declares `gpu`.
                assert!(
                    !argv
                        .iter()
                        .any(|a| a.starts_with("/dev/dri") || a.starts_with("/dev/nvidia")),
                    "no GPU node in the default profile: {argv:?}"
                );
                let mut gpu = Vec::new();
                push_gpu_devices(&mut gpu);
                assert!(
                    gpu.windows(3)
                        .any(|w| w[0] == "--dev-bind-try" && w[1] == "/dev/dri"),
                    "a `gpu` app's GPU node needs a device bind: {gpu:?}"
                );
                // The cgroup hierarchy is covered, after `/sys` is bound, by an empty tree no app can
                // write either.
                let sys = argv
                    .windows(3)
                    .position(|w| w[0] == "--ro-bind-try" && w[1] == "/sys")
                    .expect("/sys is bound");
                let hidden = argv
                    .windows(4)
                    .position(|w| {
                        w == [
                            "--tmpfs",
                            "/sys/fs/cgroup",
                            "--remount-ro",
                            "/sys/fs/cgroup",
                        ]
                    })
                    .expect("/sys/fs/cgroup is covered and read-only");
                assert!(sys < hidden, "the cover must come after the bind: {argv:?}");
                // Nothing in the profile may be writable.
                assert!(
                    !argv.iter().any(|a| a == "--bind" || a == "--bind-try"),
                    "no profile entry may be read-write: {argv:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod nested_sandbox_tests {
    use super::*;
    use crate::seccomp::SeccompProfile;

    #[test]
    fn only_the_web_engine_profile_may_write_proc() {
        for profile in [SeccompProfile::TiloDefault, SeccompProfile::TiloJit] {
            assert!(
                landlock_rw_nested_sandbox_paths(profile).is_empty(),
                "{} must not reach /proc",
                profile.as_str()
            );
        }
        assert_eq!(
            landlock_rw_nested_sandbox_paths(SeccompProfile::TiloWebEngine),
            vec![PathBuf::from("/proc")]
        );
    }
}

#[cfg(test)]
mod network_profile_tests {
    use super::*;

    /// The public trust store is a network grant's to read, and only that: a process that reaches
    /// the network reads exactly these paths, read-only and Landlock-granted; a process without a
    /// grant reads none; and no private key directory is ever named.
    #[test]
    fn a_network_grant_reads_the_public_trust_store_and_no_private_key() {
        for network in [NetworkGrant::PROXIED, NetworkGrant::HOST] {
            let mut argv = Vec::new();
            push_system_profile(&mut argv, network);
            let rules = landlock_ro_paths(network);
            for path in TLS_TRUST_PATHS {
                assert!(
                    argv.windows(3)
                        .any(|w| w[0] == "--ro-bind-try" && w[1] == *path && w[2] == *path),
                    "{path} is bound read-only for a network grant ({network:?}): {argv:?}"
                );
                assert!(
                    rules.contains(&PathBuf::from(path)),
                    "{path} is readable under Landlock for a network grant ({network:?})"
                );
            }
            assert!(
                !argv
                    .iter()
                    .any(|arg| arg.starts_with("/etc/pki/tls/private")),
                "a private key directory is never bound ({network:?}): {argv:?}"
            );
            assert!(
                !rules.contains(&PathBuf::from("/etc/pki/tls/private")),
                "a private key directory is never granted ({network:?})"
            );
        }
        let mut none = Vec::new();
        push_system_profile(&mut none, NetworkGrant::NONE);
        let rules = landlock_ro_paths(NetworkGrant::NONE);
        for path in TLS_TRUST_PATHS {
            assert!(
                !none.windows(3).any(|w| w[1] == *path),
                "{path} is bound to a process with no network grant: {none:?}"
            );
            assert!(
                !rules.contains(&PathBuf::from(path)),
                "{path} is granted to a process with no network grant"
            );
        }
        assert!(
            !TLS_TRUST_PATHS.contains(&"/etc/pki")
                && !TLS_TRUST_PATHS.contains(&"/etc/pki/tls/private"),
            "the trust store names no whole PKI tree and no private keys: {TLS_TRUST_PATHS:?}"
        );
    }

    #[test]
    fn network_profile_resolver_files_and_landlock_rules_match_the_binds() {
        {
            let mut without = Vec::new();
            push_system_profile(&mut without, NetworkGrant::NONE);
            for path in NETWORK_READ_PATHS {
                assert!(
                    !without.iter().any(|a| a == path),
                    "{path} must not be bound for a launch with no host network: {without:?}"
                );
            }

            let mut with = Vec::new();
            push_system_profile(&mut with, NetworkGrant::HOST);
            for path in NETWORK_READ_PATHS {
                assert!(
                    with.windows(3)
                        .any(|w| w[0] == "--ro-bind-try" && w[1] == *path && w[2] == *path),
                    "{path} must be bound for a launch that shares the host network: {with:?}"
                );
            }
        }
        {
            for network in [
                NetworkGrant::NONE,
                NetworkGrant::PROXIED,
                NetworkGrant::HOST,
            ] {
                let mut argv = Vec::new();
                push_system_profile(&mut argv, network);
                for rule in landlock_ro_paths(network) {
                    let s = rule.display().to_string();
                    assert!(
                        argv.contains(&s),
                        "landlock names {s} but nothing binds it ({network:?})"
                    );
                }
            }
        }
    }
}
