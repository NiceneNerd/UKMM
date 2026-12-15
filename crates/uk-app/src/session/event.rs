//! Events the session emits. Frontends drain every pending event each frame.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uk_mod::Meta;

use crate::{
    error::AppError,
    host::updates::VersionResponse,
    profile::ProfileName,
    session::{InstallCandidate, JobId, ModId, OptionsPrompt},
};

/// A `(name, version)` pair for a missing master mod.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MasterRef {
    pub name:    String,
    pub version: String,
}

/// Input the session needs from the user, returned as data. The frontend answers with a follow-up
/// [`Command`](crate::session::Command).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Inspection {
    /// The path opened cleanly and can be installed as-is.
    Ready(InstallCandidate),
    /// The mod has option groups; resolve them with [`OptionsPrompt::resolve`].
    NeedsOptions(OptionsPrompt),
    /// A legacy mod without metadata: collect a `Meta` and open the path again.
    NeedsMeta {
        path: PathBuf,
        suggested_name: String,
    },
    /// The mod targets another platform and must not be installed.
    WrongPlatform { mod_is: String, current: String },
    /// Required master mods are missing. This does not block the install.
    MissingMasters(Vec<MasterRef>),
}

/// Everything the session emits.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Event {
    /// The snapshot changed; re-read it.
    Revision(u64),
    /// A command needs user input.
    Inspection(Inspection),
    Installed {
        id: ModId,
    },
    /// A mod was replaced by an update. `from` is the old id, whose hash changed.
    Updated {
        from: ModId,
        to:   ModId,
    },
    Removed {
        ids: Vec<ModId>,
    },
    PendingChanged {
        profile: ProfileName,
        files:   usize,
    },
    ProfilesChanged,
    /// A foreground command started and owns the session's busy state.
    JobStarted(JobId),
    /// A background command started without taking the session's busy state.
    BackgroundJobStarted(JobId),
    Progress {
        job:     JobId,
        message: String,
    },
    JobDone {
        job:    JobId,
        result: Result<(), AppError>,
    },
    Error(AppError),
    /// Settings were reloaded from disk; re-read them from the core.
    SettingsChanged,
    /// Result of [`Command::SaveSettings`](crate::session::Command::SaveSettings).
    SettingsSaved {
        /// Layout, method, or output changed and the old deploy output was wiped.
        output_wiped:  bool,
        /// The deployment pending log was reset after the wipe.
        pending_reset: bool,
    },
    /// Result of [`Command::ParseMeta`](crate::session::Command::ParseMeta).
    PackageMeta(Meta),
    /// A mod was packaged; the packer can reset.
    Packaged,
    /// The current release's changelog on the first run after an update.
    Changelog(String),
    /// A newer release is available.
    UpdateAvailable(VersionResponse),
    /// The self-update finished; the frontend should restart the app.
    Restart,
}
