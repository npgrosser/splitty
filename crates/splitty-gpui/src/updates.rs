//! The check for a newer release, as all windows share it. Only the packages of
//! a release have one: a build of one's own or from a package collection is
//! updated another way.
use gpui_kit::{App, Global, Task};
use splitty_client_core::releases::{self, UpdateFile};
use std::time::Duration;

/// `SPLITTY_OFFICIAL_RELEASE`, set by the workflows that build a release.
const IS_RELEASE: bool = is_release(option_env!("SPLITTY_OFFICIAL_RELEASE"));
pub(crate) const APP: &str = env!("CARGO_PKG_VERSION");
const PAUSE: Duration = Duration::from_secs(24 * 60 * 60);
/// After a failure, such as that of a laptop that is not online yet.
const RETRY: Duration = Duration::from_secs(60 * 60);

const fn is_release(value: Option<&str>) -> bool {
    matches!(value, Some(value) if matches!(value.as_bytes(), b"1"))
}

pub(crate) struct Updates {
    file: UpdateFile,
    latest: Option<String>,
    /// The release that the user wants to hear of after the next start.
    later: Option<String>,
    /// Runs while the user wants the check.
    checks: Option<Task<()>>,
}
impl Global for Updates {}

impl Updates {
    pub(crate) fn init(cx: &mut App) {
        if IS_RELEASE {
            cx.set_global(Self::with(UpdateFile::open(UpdateFile::default_path())));
            Self::follow(cx);
        }
    }

    fn with(file: UpdateFile) -> Self {
        Self {
            file,
            latest: None,
            later: None,
            checks: None,
        }
    }

    /// Start or end the check, as the setting says.
    fn follow(cx: &mut App) {
        let updates = cx.global::<Self>();
        let wanted = updates.file.settings().check;
        if wanted == updates.checks.is_some() {
            return;
        }
        let checks = wanted.then(|| {
            cx.spawn(async move |cx| loop {
                let answer = splitty_voice::web::get(releases::LATEST).await;
                let latest = answer.and_then(|answer| releases::version_in(&answer));
                let pause = if latest.is_some() { PAUSE } else { RETRY };
                if let Some(latest) = latest {
                    cx.update(|cx| Self::found(latest, cx));
                }
                cx.background_executor().timer(pause).await;
            })
        });
        let updates = cx.global_mut::<Self>();
        updates.checks = checks;
        if !wanted {
            updates.latest = None;
        }
    }

    fn found(latest: String, cx: &mut App) {
        cx.global_mut::<Self>().latest = Some(latest);
        cx.refresh_windows();
    }

    /// The release to tell the user of.
    pub(crate) fn news(cx: &App) -> Option<&str> {
        let updates = cx.try_global::<Self>()?;
        let latest = updates.latest.as_deref()?;
        let is_news = updates.file.settings().is_news(APP, latest);
        (is_news && updates.later.as_deref() != Some(latest)).then_some(latest)
    }

    /// Whether the app checks. None where it has no check.
    pub(crate) fn checks(cx: &App) -> Option<bool> {
        let updates = cx.try_global::<Self>()?;
        Some(updates.file.settings().check)
    }

    pub(crate) fn set_checks(check: bool, cx: &mut App) -> std::io::Result<()> {
        let updates = cx.global_mut::<Self>();
        updates.file.change(|settings| settings.check = check)?;
        Self::follow(cx);
        cx.refresh_windows();
        Ok(())
    }

    pub(crate) fn skip(version: String, cx: &mut App) -> std::io::Result<()> {
        let updates = cx.global_mut::<Self>();
        let skipped = Some(version);
        updates.file.change(|settings| settings.skipped = skipped)?;
        // The file may say by now that the user has turned the check off.
        Self::follow(cx);
        cx.refresh_windows();
        Ok(())
    }

    pub(crate) fn later(version: String, cx: &mut App) {
        cx.global_mut::<Self>().later = Some(version);
        cx.refresh_windows();
    }

    /// An app that has checked and found this, without a connection.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn ui_test_found(path: std::path::PathBuf, latest: &str, cx: &mut App) {
        let mut updates = Self::with(UpdateFile::open(path));
        updates.checks = Some(Task::ready(()));
        cx.set_global(updates);
        Self::found(latest.into(), cx);
    }

    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn ui_test_path(cx: &App) -> std::path::PathBuf {
        cx.global::<Self>().file.path().to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::is_release;

    #[test]
    fn only_a_build_that_was_told_so_is_a_release() {
        assert!(is_release(Some("1")));
        for value in [None, Some(""), Some("0"), Some("true")] {
            assert!(!is_release(value), "{value:?}");
        }
    }
}
