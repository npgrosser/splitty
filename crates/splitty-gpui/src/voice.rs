//! Speech as all windows share it: its settings, the user's key for the
//! service, and which window has the microphone. The key is in the credential
//! store of the system and nowhere else.
use crate::workspace::Workspace;
use gpui_kit::base::input::InputState;
use gpui_kit::{App, AsyncApp, Entity, Focusable as _, Global, WeakEntity, Window};
use splitty_voice::service::{Key, Service};
use splitty_voice::settings::{VoiceFile, VoiceSettings};

/// Under this address the credential store keeps the key. The store is shared
/// with other applications of the same toolkit, so it is not that of the
/// service, where theirs would be.
const ADDRESS: &str = "splitty://api.openai.com";
const USER: &str = "Splitty";

/// The languages that the user has chosen in the system.
fn system_languages() -> Vec<String> {
    // The one that Windows itself speaks may be another.
    #[cfg(target_os = "windows")]
    if let Ok(chosen) = windows::System::UserProfile::GlobalizationPreferences::Languages() {
        return chosen.into_iter().map(|it| it.to_string()).collect();
    }
    sys_locale::get_locales().collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stored {
    /// Nobody has looked yet. A look can make the system ask the user to
    /// unlock its store, so it waits until speech is used.
    #[default]
    Unknown,
    Missing,
    Kept(Key),
    /// The system keeps no secrets, so this one lasts until the app ends.
    Unkept(Key),
}

/// The text fields of one line. The toolkit knows which one has the keyboard
/// only of those that it draws with a frame of its own.
#[derive(Default)]
struct Fields(Vec<WeakEntity<InputState>>);
impl Global for Fields {}

impl Fields {
    /// Counts those that open from now on.
    fn watch(cx: &mut App) {
        if cx.has_global::<Self>() {
            return;
        }
        cx.set_global(Self::default());
        cx.observe_new(|_: &mut InputState, _, cx| {
            let field = cx.weak_entity();
            let Self(fields) = cx.global_mut();
            fields.retain(|field| field.upgrade().is_some());
            fields.push(field);
        })
        .detach();
    }
}

pub(crate) struct Voice {
    file: VoiceFile,
    key: Stored,
    service: Service,
    /// The window whose recording is the last one that began.
    recorder: Option<WeakEntity<Workspace>>,
}
impl Global for Voice {}

impl Voice {
    pub(crate) fn init(cx: &mut App) {
        Fields::watch(cx);
    }

    /// The text field of one line that has the keyboard in this window.
    pub(crate) fn focused_field(window: &Window, cx: &App) -> Option<Entity<InputState>> {
        let Fields(fields) = cx.try_global()?;
        let mut fields = fields.iter().filter_map(WeakEntity::upgrade);
        fields.find(|field| field.focus_handle(cx).is_focused(window))
    }

    fn open() -> Self {
        Self {
            file: VoiceFile::open(VoiceFile::default_path()),
            key: Stored::Unknown,
            service: Service::openai(),
            recorder: None,
        }
    }

    fn get(cx: &mut App) -> &mut Self {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::open());
        }
        cx.global_mut::<Self>()
    }

    pub(crate) fn settings(cx: &mut App) -> VoiceSettings {
        Self::get(cx).file.settings().clone()
    }

    /// Why the file with the settings does not count.
    pub(crate) fn problem(cx: &mut App) -> Option<String> {
        Self::get(cx).file.problem().map(str::to_owned)
    }

    /// Every window shows the change.
    pub(crate) fn save(settings: VoiceSettings, cx: &mut App) -> std::io::Result<()> {
        Self::get(cx).file.save(settings)?;
        cx.refresh_windows();
        Ok(())
    }

    pub(crate) fn service(cx: &mut App) -> Service {
        Self::get(cx).service.clone()
    }

    /// The languages to expect, by their codes.
    pub(crate) fn languages(cx: &mut App) -> Vec<String> {
        let settings = Self::get(cx).file.settings();
        settings.expected_languages(system_languages())
    }

    pub(crate) fn stored(cx: &mut App) -> Stored {
        Self::get(cx).key.clone()
    }

    /// The key as far as it is known without asking the system.
    pub(crate) fn key(cx: &mut App) -> Option<Key> {
        match &Self::get(cx).key {
            Stored::Kept(key) | Stored::Unkept(key) => Some(key.clone()),
            Stored::Unknown | Stored::Missing => None,
        }
    }

    /// Ask the system for the key, once.
    pub(crate) async fn find_key(cx: &mut AsyncApp) -> Option<Key> {
        let reading = cx.update(|cx| {
            let unknown = Self::get(cx).key == Stored::Unknown;
            unknown.then(|| cx.read_credentials(ADDRESS))
        });
        if let Some(reading) = reading {
            let found = reading.await.ok().flatten();
            let found = found.filter(|(user, _)| user == USER);
            let found = found.and_then(|(_, secret)| Key::new(&String::from_utf8(secret).ok()?));
            cx.update(|cx| {
                let voice = Self::get(cx);
                if voice.key == Stored::Unknown {
                    voice.key = found.map_or(Stored::Missing, Stored::Kept);
                }
            });
        }
        cx.update(Self::key)
    }

    /// Keep this key, in the store of the system where it has one.
    pub(crate) async fn keep_key(key: Key, cx: &mut AsyncApp) {
        let writing = cx.update(|cx| cx.write_credentials(ADDRESS, USER, key.expose().as_bytes()));
        let is_kept = writing.await.is_ok();
        cx.update(|cx| {
            Self::get(cx).key = if is_kept {
                Stored::Kept(key)
            } else {
                Stored::Unkept(key)
            };
            cx.refresh_windows();
        });
    }

    /// The error says that the system still has the key.
    pub(crate) async fn remove_key(cx: &mut AsyncApp) -> Result<(), String> {
        let removing = cx.update(|cx| cx.delete_credentials(ADDRESS));
        let removed = removing.await;
        cx.update(|cx| {
            let voice = Self::get(cx);
            let was_kept = matches!(voice.key, Stored::Kept(_));
            voice.key = Stored::Missing;
            cx.refresh_windows();
            match removed {
                Err(error) if was_kept => {
                    Err(format!("The system did not remove the key: {error}"))
                }
                _ => Ok(()),
            }
        })
    }

    /// This window records from now on. The answer is the one that did so
    /// before, which has to stop.
    pub(crate) fn take_microphone(
        window: WeakEntity<Workspace>,
        cx: &mut App,
    ) -> Option<WeakEntity<Workspace>> {
        let before = Self::get(cx).recorder.replace(window.clone());
        before.filter(|before| *before != window)
    }

    /// Speech goes to this service, with settings in this file.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn fixture(service: Service, key: Stored, file: VoiceFile, cx: &mut App) {
        Self::init(cx);
        cx.set_global(Self {
            file,
            key,
            service,
            recorder: None,
        });
    }
}
