//! What a lookup of a group's keys found, made without waiting for the device's key service.

use crate::ContentKeys;

/// The answer a lookup of a group's keys gives when it never waits for the key service.
///
/// It is one answer, taken in one look: a write reads a record's keys under its workspace's
/// lock, and the key service reads the workspace's governance in return, so the lookup takes the
/// service's lock only if it is free ([`Busy`](Self::Busy) otherwise). The answer a service in a
/// pass of its own gives therefore says nothing about the keys, and is kept apart from
/// [`Absent`](Self::Absent): a write that counted a pass as the keys' absence would then find
/// them when it waited for them, and could take the same keys answering again as a group founded
/// twice.
#[derive(Clone)]
pub enum KeysNow {
    /// The keys, where this device holds them now.
    Keys(ContentKeys),
    /// This device takes part in the group and holds none of its keys yet: why.
    Absent(String),
    /// The key service was in a pass of its own when the lookup was made, so it says nothing
    /// about whether the keys are here: they may well be.
    Busy,
    /// This device takes no part in the group.
    Uninvolved,
}

impl KeysNow {
    /// The answer as an [`Option`] of the keys, for a caller that only needs to know whether they
    /// are here and reads the record again once they arrive: [`Busy`](Self::Busy) and
    /// [`Uninvolved`](Self::Uninvolved) are not here, [`Absent`](Self::Absent) says why, and
    /// [`Keys`](Self::Keys) answers them.
    #[must_use]
    pub fn into_answer(self) -> Option<Result<ContentKeys, String>> {
        match self {
            Self::Keys(keys) => Some(Ok(keys)),
            Self::Absent(why) => Some(Err(why)),
            Self::Busy | Self::Uninvolved => None,
        }
    }
}

impl std::fmt::Debug for KeysNow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Keys(keys) => write!(f, "Keys(epoch {})", keys.epoch()),
            Self::Absent(why) => write!(f, "Absent({why})"),
            Self::Busy => f.write_str("Busy"),
            Self::Uninvolved => f.write_str("Uninvolved"),
        }
    }
}
