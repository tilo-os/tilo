//! Who founds the group a person's own records seal under in a workspace: the group of the
//! reader set naming them alone ([`collab_types::reader_group`]).
//!
//! One rule decides it, for every path that would found the group: a device taking up the
//! workspace, and a first private write that finds no genesis. The device the workspace was made
//! on founds it, when it is the person's. Where no device of the person made the workspace (a
//! coworker's), the first of their devices to write privately founds it; two that do so at once
//! settle on one genesis, as any group's founders do. Any other device asks to be let in, waits
//! until the workspace certifies it, or takes no part.

use crate::StatePeer;

/// Why a device of the person never founds the group where another of their devices made the
/// workspace.
const JOINS: &str = "a device of the person made the workspace and founded the group their own \
                     records seal under: this device joins it and never founds a second one \
                     beside it";

/// Why a device another root certifies never founds the group.
const OUTSIDE: &str = "the workspace certifies this device under another root than the person's: \
                       it reads none of their own records";

impl StatePeer {
    /// Whether this workspace certifies `device` as one of `person`'s own: `Some(true)` when a
    /// certificate of `device` names the person's root, `Some(false)` when it names another root
    /// only, `None` when the workspace holds no certificate of `device` yet.
    #[must_use]
    pub fn certifies_as(&self, device: [u8; 32], person: [u8; 32]) -> Option<bool> {
        let certificates = self.certificates();
        let mut of_device = certificates
            .iter()
            .filter(|cert| cert.device_public_key == device)
            .peekable();
        of_device.peek()?;
        Some(of_device.any(|cert| cert.user_public_key == person))
    }

    /// Whether the device whose keys are `own` may found the group of `person`'s own reader set
    /// in this workspace. `keeps` says the device keeps the workspace itself rather than a copy
    /// it joined through another device.
    ///
    /// # Errors
    ///
    /// Why it may not: a device of the person made the workspace and founded the group, which
    /// this one joins; the workspace certifies this device, or the one it was made on, under no
    /// root yet; or it certifies this device under another root than the person's.
    pub fn founds_own_group(
        &self,
        own: &[[u8; 32]],
        keeps: bool,
        person: [u8; 32],
    ) -> Result<(), String> {
        let founder = self.governance().founder();
        if keeps
            && let Some(founder) = founder
            && own.contains(&founder)
        {
            // The device that made the workspace founds the group only where it is a device of
            // the person whose workspace it is: a site keeping another person's workspace made
            // it, and founds none of that person's own.
            return match self.certifies_as(founder, person) {
                Some(true) => Ok(()),
                Some(false) => Err(OUTSIDE.into()),
                None => Err("the workspace does not certify this device yet".into()),
            };
        }
        let Some(founder) = founder else {
            return Err("the workspace names no device it was made on yet".into());
        };
        match self.certifies_as(founder, person) {
            Some(true) => return Err(JOINS.into()),
            None => {
                return Err("the workspace does not certify the device it was made on yet".into());
            }
            Some(false) => {}
        }
        match own
            .iter()
            .map(|device| self.certifies_as(*device, person))
            .max()
            .flatten()
        {
            Some(true) => Ok(()),
            Some(false) => Err(OUTSIDE.into()),
            None => Err("the workspace does not certify this device yet".into()),
        }
    }
}
