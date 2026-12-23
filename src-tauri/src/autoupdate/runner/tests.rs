use super::*;
use crate::deployment::InstallResult;
use std::cell::{Cell, RefCell};

fn check() -> UpdateCheck {
    UpdateCheck {
        installed: true,
        installed_version: Some("1.0".into()),
        latest_version: Some("2.0".into()),
        source: Some("openai"),
        source_label: Some("OpenAI CDN"),
        degraded_source: None,
        degraded_reason: None,
        remote_confirmed: true,
        has_update: true,
        note: String::new(),
    }
}

fn error(code: &str) -> AppError {
    AppError::new(code, "", "")
}

struct Host {
    probe: Result<UpdateCheck, AppError>,
    fresh: Option<UpdateCheck>,
    sleep: Cell<u8>,
    interrupt_after: u8,
    busy: Option<bool>,
    pending: bool,
    snapshot: Option<PendingSnapshot>,
    preflight_error: Option<&'static str>,
    transfer_errors: Vec<&'static str>,
    transfers: Cell<usize>,
    after_download: Option<&'static str>,
    deployed: Option<&'static str>,
    calls: RefCell<Vec<&'static str>>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            probe: Ok(check()),
            fresh: None,
            sleep: Cell::default(),
            interrupt_after: u8::MAX,
            busy: Some(false),
            pending: false,
            snapshot: None,
            preflight_error: None,
            transfer_errors: vec![],
            transfers: Cell::default(),
            after_download: None,
            deployed: None,
            calls: RefCell::default(),
        }
    }
}

impl Host {
    fn after(&self, action: &str) -> bool {
        self.transfers.get() > 0 && self.after_download == Some(action)
    }
}

impl Scheduler for Host {
    fn check(&self, fresh: bool) -> Result<UpdateCheck, AppError> {
        self.calls
            .borrow_mut()
            .push(if fresh { "fresh" } else { "check" });
        if fresh {
            if let Some(new) = &self.fresh {
                return Ok(new.clone());
            }
        }
        self.probe.clone()
    }

    fn interrupted(&self, _: &str) -> bool {
        self.after("user") || self.sleep.get() >= self.interrupt_after
    }

    fn sleep_one_second(&self) {
        self.sleep.set(self.sleep.get() + 1);
    }

    fn pending(&self) -> bool {
        self.pending
            || self.after("pending")
            || self.snapshot.as_ref().is_some_and(|snapshot| {
                let now = snapshot.started + 30 * self.transfers.get() as u64;
                snapshot
                    .original
                    .as_ref()
                    .is_some_and(|job| snapshot.blocks(job, now))
            })
    }

    fn running(&self) -> Option<bool> {
        if self.after("busy") {
            Some(true)
        } else {
            self.busy
        }
    }

    fn preflight(&self) -> Result<(), AppError> {
        self.calls.borrow_mut().push("preflight");
        self.preflight_error.map_or(Ok(()), |code| Err(error(code)))
    }

    fn download(&self, expected: &str) -> Result<(), AppError> {
        assert_eq!(expected, "2.0");
        self.calls.borrow_mut().push("download");
        let i = self.transfers.get();
        self.transfers.set(i + 1);
        self.transfer_errors
            .get(i)
            .map_or(Ok(()), |code| Err(error(code)))
    }

    fn install(&self, version: &str) -> Result<InstallResult, AppError> {
        self.calls.borrow_mut().push("install");
        assert_eq!(version, "2.0");
        match self.deployed {
            None | Some("current") | Some("unexpected") => Ok(InstallResult {
                version: if self.deployed == Some("unexpected") {
                    "3.0"
                } else {
                    "2.0.0"
                }
                .into(),
                already_current: self.deployed == Some("current"),
            }),
            Some(code) => Err(error(code)),
        }
    }
}

#[test]
fn scheduled_checks_never_install_an_absent_app_or_unproven_upgrade() {
    for (probe, expected) in [
        (
            Ok(UpdateCheck {
                installed: false,
                remote_confirmed: false,
                ..check()
            }),
            Outcome::Absent,
        ),
        (
            Ok(UpdateCheck {
                has_update: false,
                ..check()
            }),
            Outcome::Current,
        ),
        (
            Ok(UpdateCheck {
                latest_version: None,
                ..check()
            }),
            Outcome::Available,
        ),
        (
            Err(error("REGISTRATION_UNKNOWN")),
            Outcome::Failed("REGISTRATION_UNKNOWN".into()),
        ),
    ] {
        let host = Host {
            probe,
            ..Host::default()
        };
        assert_eq!(execute(&host, "auto").0, expected);
        assert_eq!(*host.calls.borrow(), ["check"]);
    }
    for version in ["0.9", "1.0.0", "?", ""] {
        let host = Host {
            probe: Ok(UpdateCheck {
                latest_version: Some(version.into()),
                ..check()
            }),
            ..Host::default()
        };
        assert_eq!(execute(&host, "auto").0, Outcome::Unknown);
        assert_eq!(*host.calls.borrow(), ["check"]);
    }
}

#[test]
fn disabled_and_notify_modes_never_download() {
    let host = Host::default();
    for mode in ["off", "invalid"] {
        assert_eq!(execute(&host, mode).0, Outcome::Deferred("INTERRUPTED"));
        assert!(host.calls.borrow().is_empty());
    }
    assert_eq!(execute(&host, "notify").0, Outcome::Available);
    assert_eq!(*host.calls.borrow(), ["check"]);
}

#[test]
fn offline_probe_retries_only_once_and_uses_the_new_result() {
    for restored in [true, false] {
        let host = Host {
            probe: Ok(UpdateCheck {
                remote_confirmed: false,
                ..check()
            }),
            fresh: restored.then(check),
            ..Host::default()
        };
        let (result, version) = execute(&host, "auto");
        assert_eq!(host.sleep.get(), 5);
        if restored {
            assert_eq!(result, Outcome::Installed);
            assert_eq!(version.as_deref(), Some("2.0"));
            assert_eq!(
                *host.calls.borrow(),
                ["check", "fresh", "preflight", "download", "install"]
            );
        } else {
            assert_eq!(result.history(), ("unknown", Some("UNCONFIRMED")));
            assert!(version.is_none());
            assert!(!result.show_window());
            assert_eq!(*host.calls.borrow(), ["check", "fresh"]);
        }
    }
}

#[test]
fn user_actions_can_cancel_even_during_the_final_second_of_a_wait() {
    for delay in [5, 30] {
        let host = Host {
            probe: Ok(UpdateCheck {
                remote_confirmed: delay == 30,
                ..check()
            }),
            transfer_errors: vec!["NETWORK_ERROR"],
            interrupt_after: delay,
            ..Host::default()
        };
        assert_eq!(execute(&host, "auto").0, Outcome::Deferred("INTERRUPTED"));
        assert_eq!(host.sleep.get(), delay);
        assert_eq!(host.transfers.get(), usize::from(delay == 30));
        assert!(!host.calls.borrow().contains(&"fresh"));
    }
}

#[test]
fn only_transient_downloads_get_one_retry_with_new_preflight() {
    for (transfer_errors, expected, attempts) in [
        (vec!["NETWORK_ERROR"], Outcome::Installed, 2),
        (
            vec!["PACKAGE_VERSION_CHANGED"],
            Outcome::Deferred("PACKAGE_VERSION_CHANGED"),
            1,
        ),
        (
            vec!["NETWORK_ERROR", "NETWORK_ERROR"],
            Outcome::Failed("NETWORK_ERROR".into()),
            2,
        ),
        (vec!["IO_ERROR"], Outcome::Failed("IO_ERROR".into()), 1),
    ] {
        let host = Host {
            transfer_errors,
            ..Host::default()
        };
        let outcome = execute(&host, "auto").0;
        assert_eq!(outcome, expected);
        assert_eq!(host.sleep.get(), if attempts == 2 { 30 } else { 0 });
        assert_eq!(host.transfers.get(), attempts);
        assert_eq!(
            host.calls
                .borrow()
                .iter()
                .filter(|&&name| name == "preflight")
                .count(),
            attempts
        );
        assert_eq!(
            host.calls.borrow().contains(&"install"),
            outcome == Outcome::Installed
        );
    }
}

#[test]
fn pending_jobs_unknown_processes_and_preflight_errors_block_downloads() {
    for (host, result, reveal) in [
        (
            Host {
                pending: true,
                ..Host::default()
            },
            Outcome::Deferred("PENDING_TASK"),
            false,
        ),
        (
            Host {
                busy: None,
                ..Host::default()
            },
            Outcome::Deferred("PROCESS_UNKNOWN"),
            true,
        ),
        (
            Host {
                busy: Some(true),
                ..Host::default()
            },
            Outcome::Deferred("CHATGPT_RUNNING"),
            true,
        ),
        (
            Host {
                preflight_error: Some("DISK_SPACE"),
                ..Host::default()
            },
            Outcome::Deferred("DISK_SPACE"),
            true,
        ),
        (
            Host {
                preflight_error: Some("POLICY_BLOCKED"),
                ..Host::default()
            },
            Outcome::Failed("POLICY_BLOCKED".into()),
            true,
        ),
    ] {
        let outcome = execute(&host, "auto").0;
        assert_eq!(outcome, result);
        assert_eq!(outcome.show_window(), reveal);
        assert_eq!(host.transfers.get(), 0);
    }
}

#[test]
fn a_successful_download_does_not_grant_permission_to_install() {
    for (action, code) in [
        ("busy", "CHATGPT_RUNNING"),
        ("user", "INTERRUPTED"),
        ("pending", "PENDING_TASK"),
    ] {
        let host = Host {
            after_download: Some(action),
            ..Host::default()
        };
        let outcome = execute(&host, "auto").0;
        assert_eq!(outcome.history(), ("deferred", Some(code)));
        assert_eq!(*host.calls.borrow(), ["check", "preflight", "download"]);
    }
}

#[test]
fn deployment_never_retries_and_only_confirmed_new_installs_count_as_success() {
    for (result, expected) in [
        ("current", Outcome::Current),
        ("INTERRUPTED", Outcome::Deferred("INTERRUPTED")),
        ("unexpected", Outcome::Failed("INSTALL_UNCONFIRMED".into())),
        ("NEED_ELEVATION", Outcome::Failed("NEED_ELEVATION".into())),
        ("NETWORK_ERROR", Outcome::Failed("NETWORK_ERROR".into())),
        ("0x80073D06", Outcome::Deferred("REGISTRATION_CHANGED")),
        (
            "REGISTRATION_CHANGED",
            Outcome::Deferred("REGISTRATION_CHANGED"),
        ),
        ("CHATGPT_RUNNING", Outcome::Deferred("CHATGPT_RUNNING")),
        (
            "PACKAGE_VERSION_CHANGED",
            Outcome::Deferred("PACKAGE_VERSION_CHANGED"),
        ),
    ] {
        let host = Host {
            deployed: Some(result),
            ..Host::default()
        };
        assert_eq!(execute(&host, "auto").0, expected);
        assert_eq!(
            *host.calls.borrow(),
            ["check", "preflight", "download", "install"]
        );
    }
}

#[test]
fn scheduled_install_clears_only_the_expired_job_it_observed() {
    use crate::maintenance::{architecture, Pending};
    use serde_json::json;
    let now = 100_000;
    for time in [now - 3600, now - 25 * 3600, now + 1] {
        let original = Pending {
            time,
            arch: architecture(None).unwrap().into(),
            mode: "guided".into(),
            phase: "download".into(),
            directory: "cache".into(),
        };
        let mut settings = json!({"pending":original});
        let host = Host {
            snapshot: Some(PendingSnapshot {
                original: Some(original.clone()),
                started: now,
            }),
            ..Host::default()
        };
        let outcome = execute(&host, "auto").0;
        let snapshot = host.snapshot.as_ref().unwrap();
        let cleanup = snapshot.expired_after(&outcome, now + 30);
        if time == now - 3600 {
            assert_eq!(outcome, Outcome::Deferred("PENDING_TASK"));
            assert_eq!(host.transfers.get(), 0);
            assert!(cleanup.is_none());
            continue;
        }
        assert_eq!(outcome, Outcome::Installed);
        assert_eq!(host.transfers.get(), 1);
        assert!(host.calls.borrow().contains(&"install"));
        let job = cleanup.unwrap();
        let mut replacement = settings.clone();
        replacement["pending"]["time"] = json!(now);
        job.clear_if_matches(&mut replacement);
        assert_eq!(replacement["pending"]["time"], now);
        job.clear_if_matches(&mut settings);
        assert!(settings["pending"].is_null());
        assert!(snapshot
            .expired_after(&Outcome::Failed("IO_ERROR".into()), now + 30)
            .is_none());
        let replacement = Pending {
            time: now + 10,
            ..original
        };
        assert!(snapshot.blocks(&replacement, now + 30));
    }
}
