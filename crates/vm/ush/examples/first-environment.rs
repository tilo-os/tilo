//! Start a fresh offline environment from the system store in a disposable VM.
//! Only the workspace's document endpoint is supplied by the test.
use std::process::Command;

use anyhow::{Context as _, ensure};
use tilo_environment::{DEFAULT_RECORD, PackageId, host_arch};
use ush::records::{Records, testing};
use ush::store::{STORE_ENV, Store};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let supervisor = args.next().context("missing tilo-ush path")?;
    let expected: PackageId = args
        .next()
        .context("missing runtime package ID")?
        .to_str()
        .context("invalid runtime package ID")?
        .parse()?;
    let dir = tempfile::tempdir()?;
    let store = Store::at(dir.path());
    testing::keep_serving(store.records_root());

    let status = Command::new(supervisor)
        .env(STORE_ENV, store.root())
        .args(["run", "--", "/usr/bin/bash", "--noprofile", "--norc", "-ec"])
        .arg(r#"test "$HOSTTYPE" = "$1" && /bin/sh -ec 'ls -d /usr/bin/bash /usr/bin/dnf5'"#)
        .args(["bash", std::env::consts::ARCH])
        .status()?;
    ensure!(status.success(), "first offline shell exited with {status}");

    let environment = Records::at(store.records_root())
        .load(DEFAULT_RECORD)?
        .context("the first shell created no default environment")?;
    let runtime = environment
        .runtime_image(host_arch())
        .map_err(anyhow::Error::msg)?;
    ensure!(
        runtime == expected,
        "first environment chose {runtime}, expected {expected}"
    );
    Ok(())
}
