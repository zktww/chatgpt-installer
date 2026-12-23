//! One scheduled check. Only the network stages are retryable, never deployment.
use crate::cmds::UpdateCheck;
use crate::download::cmp_versions;
use crate::errors::AppError;
use crate::maintenance::Pending;

#[derive(Debug, PartialEq)]
pub(super) enum Outcome {
    Absent,
    Unknown,
    Current,
    Available,
    Deferred(&'static str),
    Failed(String),
    Installed,
}

// Remember which job was present when the check started. If its timestamp
// was in the future, the clock catching up cannot revive it mid-transfer.
pub(super) struct PendingSnapshot {
    pub(super) original: Option<Pending>,
    pub(super) started: u64,
}

impl PendingSnapshot {
    pub(super) fn blocks(&self, current: &Pending, now: u64) -> bool {
        current.is_native()
            && current.is_recent(now)
            && (self.original.as_ref() != Some(current) || current.is_recent(self.started))
    }

    pub(super) fn expired_after(&self, outcome: &Outcome, now: u64) -> Option<&Pending> {
        self.original.as_ref().filter(|job| {
            *outcome == Outcome::Installed && job.is_native() && !self.blocks(job, now)
        })
    }
}

impl Outcome {
    pub(super) fn history(&self) -> (&'static str, Option<&str>) {
        match self {
            Self::Absent => ("absent", None),
            Self::Unknown => ("unknown", Some("UNCONFIRMED")),
            Self::Current => ("current", None),
            Self::Available => ("available", None),
            Self::Deferred(code) => ("deferred", Some(code)),
            Self::Failed(code) => ("failed", Some(code)),
            Self::Installed => ("installed", None),
        }
    }

    pub(super) fn show_window(&self) -> bool {
        match self {
            Self::Available => true,
            Self::Deferred(code) => {
                matches!(*code, "CHATGPT_RUNNING" | "PROCESS_UNKNOWN" | "DISK_SPACE")
            }
            Self::Failed(code) => {
                !matches!(code.as_str(), "NETWORK_ERROR" | "REGISTRATION_UNKNOWN")
            }
            _ => false,
        }
    }
}

pub(super) trait Scheduler {
    fn check(&self, fresh: bool) -> Result<UpdateCheck, AppError>;
    fn interrupted(&self, mode: &str) -> bool;
    fn sleep_one_second(&self);
    fn pending(&self) -> bool;
    fn running(&self) -> Option<bool>;
    fn preflight(&self) -> Result<(), AppError>;
    fn download(&self, expected: &str) -> Result<(), AppError>;
    fn install(&self, version: &str) -> Result<crate::deployment::InstallResult, AppError>;
}

fn wait(s: &impl Scheduler, mode: &str, seconds: u8) -> bool {
    for _ in 0..seconds {
        if s.interrupted(mode) {
            return false;
        }
        s.sleep_one_second();
    }
    !s.interrupted(mode)
}

// Recheck just before each transfer and before installation. ChatGPT can be
// launched during a download, or the user may have opened the installer.
fn blocker(s: &impl Scheduler) -> Option<Outcome> {
    if s.interrupted("auto") {
        return Some(Outcome::Deferred("INTERRUPTED"));
    }
    if s.pending() {
        return Some(Outcome::Deferred("PENDING_TASK"));
    }
    match s.running() {
        Some(true) => Some(Outcome::Deferred("CHATGPT_RUNNING")),
        None => Some(Outcome::Deferred("PROCESS_UNKNOWN")),
        Some(false) => None,
    }
}

fn apply(s: &impl Scheduler, expected: &str) -> Outcome {
    for attempt in 0..=1 {
        if let Some(reason) = blocker(s) {
            return reason;
        }
        if let Err(error) = s.preflight() {
            return match error.code.as_str() {
                "DISK_SPACE" => Outcome::Deferred("DISK_SPACE"),
                _ => Outcome::Failed(error.code),
            };
        }
        match s.download(expected) {
            Ok(()) => break,
            Err(e) if attempt == 0 && e.code == "NETWORK_ERROR" => {
                if !wait(s, "auto", 30) {
                    return Outcome::Deferred("INTERRUPTED");
                }
            }
            Err(e) if e.code == "PACKAGE_VERSION_CHANGED" => {
                return Outcome::Deferred("PACKAGE_VERSION_CHANGED")
            }
            Err(e) => return Outcome::Failed(e.code),
        }
    }

    if let Some(reason) = blocker(s) {
        return reason;
    }
    match s.install(expected) {
        Ok(actual) if cmp_versions(&actual.version, expected).is_some_and(|v| v.is_eq()) => {
            if actual.already_current {
                Outcome::Current
            } else {
                Outcome::Installed
            }
        }
        Ok(_) => Outcome::Failed("INSTALL_UNCONFIRMED".into()),
        Err(e) => match e.code.as_str() {
            "INTERRUPTED" => Outcome::Deferred("INTERRUPTED"),
            "CHATGPT_RUNNING" => Outcome::Deferred("CHATGPT_RUNNING"),
            "REGISTRATION_CHANGED" | "0x80073D06" => Outcome::Deferred("REGISTRATION_CHANGED"),
            "PACKAGE_VERSION_CHANGED" => Outcome::Deferred("PACKAGE_VERSION_CHANGED"),
            _ => Outcome::Failed(e.code),
        },
    }
}

pub(super) fn execute(s: &impl Scheduler, mode: &str) -> (Outcome, Option<String>) {
    if !matches!(mode, "notify" | "auto") || s.interrupted(mode) {
        return (Outcome::Deferred("INTERRUPTED"), None);
    }
    let mut probe = s.check(false);
    if probe
        .as_ref()
        .is_ok_and(|c| c.installed && !c.remote_confirmed)
    {
        if !wait(s, mode, 5) {
            return (Outcome::Deferred("INTERRUPTED"), None);
        }
        probe = s.check(true);
    }
    let check = match probe {
        Ok(c) => c,
        Err(e) => return (Outcome::Failed(e.code), None),
    };
    if !check.installed {
        return (Outcome::Absent, None);
    }
    if !check.remote_confirmed {
        return (Outcome::Unknown, None);
    }
    if !check.has_update {
        return (Outcome::Current, check.installed_version);
    }
    let target = check.latest_version;
    let outcome = if s.interrupted(mode) {
        Outcome::Deferred("INTERRUPTED")
    } else if mode == "notify" {
        Outcome::Available
    } else if let (Some(local), Some(version)) =
        (check.installed_version.as_deref(), target.as_deref())
    {
        if cmp_versions(version, local).is_some_and(|v| v.is_gt()) {
            apply(s, version)
        } else {
            Outcome::Unknown
        }
    } else {
        // A changed ETag is useful for manual checks, but cannot prove a
        // strictly newer release. Never deploy it unattended.
        Outcome::Available
    };
    (outcome, target)
}

#[cfg(test)]
mod tests;
