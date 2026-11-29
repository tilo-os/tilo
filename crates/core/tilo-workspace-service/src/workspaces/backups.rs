//! Workspace backups: a plan of the workspace's owners ([`plans`]) says which workspaces go
//! where, how often and how long, and the devices of the workspace keep it with no window open.
//!
//! A run keeps every record of a workspace with its whole history, the content they name, and
//! the workspace's membership and governance, in the format of [`tilo_workspace_backup`]:
//! chunks sealed on this device, so the place (any storage account the workspace connects) holds
//! only opaque names, and a second run sends only what the place does not hold yet. Device keys
//! and identity secrets never go into one; the keys the workspace sealed its files and its vault
//! under do, sealed with the rest, so a restore reads them back.
//!
//! The backup's own key is sealed to the workspace's owners: under their key group, kept in the
//! plan, so every device of an owner opens it, and to the secret-sync key of each owner who ran
//! it from a device holding their root, kept beside the backup, so an owner who lost every device
//! opens it with their identity alone.
//!
//! Which device runs: each device of an owner reads the plans of the workspaces it holds
//! ([`Runner::tick`]), and the run due is claimed as a turn of work ([`crate::work`]), so an
//! always-on server takes it first and any other device of an owner once the server did not,
//! and two devices never run the same run.

pub mod plans;
#[cfg(feature = "agents")]
mod runner;
#[cfg(test)]
#[cfg(feature = "agents")]
mod tests;

pub use plans::{
    BackupPlans, KeptRun, PLANS, Plan, PlanSettings, RunRow, Shown, ShownItem, WAITING, Waiting,
};
#[cfg(feature = "agents")]
pub use runner::{Place, Places, Ran, Runner, Work};
/// Where a plan keeps its backup, as a [`Places`] opens it.
#[cfg(feature = "agents")]
pub use tilo_workspace_backup::Store;
