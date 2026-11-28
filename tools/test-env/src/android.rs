//! A phone's files, as Android lays out an app's: its files and cache under a home of the test's
//! own, and the environment its daemon reads its places from. The daemon reads them once, so a
//! test that starts one owns this for its process.

use std::io;

use crate::ScopedEnv;

/// The places an Android app is given, set in the process's environment as its launch sets them:
/// its files and cache below `HOME`, the `XDG_*` directories the daemon resolves under them, its
/// identity in its own files, and none of the variables a desktop's session hands its daemon.
pub struct AndroidHome {
    _dir: tempfile::TempDir,
    env: ScopedEnv,
}

impl AndroidHome {
    /// A home of its own, laid out as Android lays out an app's files.
    pub fn new() -> io::Result<Self> {
        let dir = tempfile::Builder::new().prefix("phone").tempdir()?;
        let root = dir.path();
        let files = root.join("files");
        let cache = root.join("cache");
        let set = [
            ("HOME", root.to_path_buf()),
            ("XDG_DATA_HOME", files.join("data")),
            ("XDG_CONFIG_HOME", files.join("config")),
            ("XDG_STATE_HOME", files.join("state")),
            ("XDG_CACHE_HOME", cache.clone()),
            ("XDG_RUNTIME_DIR", cache.join("run")),
            ("TILO_IDENTITY_ROOT", files.join("data/tilo")),
        ];
        for (_, path) in &set {
            std::fs::create_dir_all(path)?;
        }
        let mut env = ScopedEnv::new();
        for (name, path) in set {
            env.set(name, path);
        }
        // A phone keeps its identity's secrets in its own files: it has no keyring.
        env.set("TILO_IDENTITY_FILE_SECRETS", "1");
        for inherited in [
            "TILO_RUNTIME_PROFILE",
            "TILO_APPS_DATA_DIR",
            "TILO_APPS_SYSTEM_DIR",
            "TILO_AGENT_SOCKET",
            "TILO_API_KEY",
            "TILO_API_URL",
            "CREDENTIALS_DIRECTORY",
        ] {
            env.remove(inherited);
        }
        Ok(Self { _dir: dir, env })
    }

    /// The variables the places were set in, put back when the home goes.
    pub fn env(&mut self) -> &mut ScopedEnv {
        &mut self.env
    }
}
