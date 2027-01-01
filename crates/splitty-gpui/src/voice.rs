//! Speech as all windows share it: its settings, the user's key for the
//! service, which window has the microphone, and the ear that is open for a
//! conversation. The key is in the credential store of the system and nowhere
//! else.
use crate::workspace::Workspace;
use gpui_kit::base::input::InputState;
use gpui_kit::{
    AnyWindowHandle, App, AsyncApp, Entity, Focusable as _, Global, Subscription, Task, WeakEntity,
    Window,
};
use splitty_voice::costs::{CostFile, Item, Usage};
use splitty_voice::ear::{Ear, Event};
use splitty_voice::plan::Provider;
use splitty_voice::service::{Key, Service};
use splitty_voice::settings::{Asks, Place, VoiceFile, VoiceSettings};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

mod plan;
pub(crate) use plan::Membership;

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

/// The microphone of a conversation with one window.
struct Open {
    _ear: Ear,
    /// The one that was chosen.
    microphone: Option<String>,
    /// There is sound.
    hears: bool,
    _events: Task<()>,
    /// Ends it with the window, which says nothing when it goes.
    _closes: Subscription,
}

type Speaker = (AnyWindowHandle, WeakEntity<Workspace>);

/// The date of the user, such as `2027-01-31`.
pub(crate) fn today() -> String {
    let now = time::OffsetDateTime::now_local();
    let now = now.unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    now.date().to_string()
}

pub(crate) struct Voice {
    file: VoiceFile,
    key: Stored,
    membership: Membership,
    provider: Provider,
    service: Service,
    /// The window whose recording is the last one that began.
    recorder: Option<WeakEntity<Workspace>>,
    open: Option<Open>,
    /// The window that the user speaks with.
    speaker: Option<Speaker>,
    costs: CostFile,
    /// Every connection tells this what it uses.
    meter: Option<(UnboundedSender<Usage>, Task<()>)>,
}
impl Global for Voice {}

impl Voice {
    /// The settings are read before the first window shows what depends on
    /// them.
    pub(crate) fn init(cx: &mut App) {
        Fields::watch(cx);
        Self::get(cx);
        Self::free_keys(cx);
    }

    /// The text field of one line that has the keyboard in this window.
    pub(crate) fn focused_field(window: &Window, cx: &App) -> Option<Entity<InputState>> {
        let Fields(fields) = cx.try_global()?;
        let mut fields = fields.iter().filter_map(WeakEntity::upgrade);
        fields.find(|field| field.focus_handle(cx).is_focused(window))
    }

    fn open() -> Self {
        let file = VoiceFile::open(VoiceFile::default_path());
        Self {
            costs: CostFile::beside(file.path()),
            meter: None,
            file,
            key: Stored::Unknown,
            membership: Membership::Unknown,
            provider: Provider::openai(),
            service: Service::openai(),
            recorder: None,
            open: None,
            speaker: None,
        }
    }

    fn get(cx: &mut App) -> &mut Self {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::open());
        }
        cx.global_mut::<Self>()
    }

    /// The key of the assistant works only while the user has turned it on.
    fn free_keys(cx: &mut App) {
        crate::keys::set_assistant(Self::has_assistant(cx), cx);
        crate::web_view::reserve_command_keys(cx);
    }

    /// Whether the user has turned the assistant on.
    pub(crate) fn has_assistant(cx: &App) -> bool {
        let voice = cx.try_global::<Self>();
        voice.is_some_and(|voice| voice.file.settings().assistant)
    }

    /// What the assistant asks about before it does it.
    pub(crate) fn asks(cx: &App) -> Asks {
        let voice = cx.try_global::<Self>();
        voice.map_or(Asks::Auto, |voice| voice.file.settings().asks)
    }

    pub(crate) fn settings(cx: &mut App) -> VoiceSettings {
        Self::get(cx).file.settings().clone()
    }

    /// Why the file with the settings does not count.
    pub(crate) fn problem(cx: &mut App) -> Option<String> {
        Self::get(cx).file.problem().map(str::to_owned)
    }

    /// Where the assistant stands.
    pub(crate) fn place(cx: &App) -> Place {
        let voice = cx.try_global::<Self>();
        voice.map_or_else(Place::default, |voice| voice.file.settings().place)
    }

    /// Whether the island lists what the assistant works on.
    pub(crate) fn lists_tasks(cx: &App) -> bool {
        let voice = cx.try_global::<Self>();
        voice.is_none_or(|voice| voice.file.settings().tasks)
    }

    /// Every window shows the change.
    pub(crate) fn change(
        change: impl FnOnce(&mut VoiceSettings),
        cx: &mut App,
    ) -> std::io::Result<()> {
        Self::get(cx).file.change(change)?;
        Self::free_keys(cx);
        Self::listen(cx);
        cx.refresh_windows();
        Ok(())
    }

    /// Whether the microphone of a conversation gives sound.
    pub(crate) fn hears(cx: &mut App) -> bool {
        Self::get(cx).open.as_ref().is_some_and(|open| open.hears)
    }

    /// The same, and none while the microphone is closed.
    #[cfg(all(test, feature = "ui-test-support"))]
    pub(crate) fn hearing(cx: &mut App) -> Option<bool> {
        Self::get(cx).open.as_ref().map(|open| open.hears)
    }

    /// Open or close the microphone, as the conversation wants.
    fn listen(cx: &mut App) {
        let voice = Self::get(cx);
        let microphone = voice.file.settings().microphone.clone();
        let Some(speaker) = voice.speaker.as_ref().map(|(window, _)| window.window_id()) else {
            voice.open = None;
            return;
        };
        let open = voice.open.as_ref();
        if open.is_some_and(|open| open.microphone == microphone) {
            return;
        }
        let (ear, mut events) = Ear::start(microphone.clone());
        let _events = cx.spawn(async move |cx| {
            while let Some(event) = events.next().await {
                cx.update(|cx| Self::hear(event, cx));
            }
        });
        let _closes = cx.on_window_closed(move |cx, closed| {
            if closed == speaker {
                Self::get(cx).speaker = None;
                Self::listen(cx);
            }
        });
        Self::get(cx).open = Some(Open {
            _ear: ear,
            microphone,
            hears: false,
            _events,
            _closes,
        });
    }

    /// Everything that is said is for this window from now on. The answer is
    /// the window that it was for before, and whether there is sound already.
    pub(crate) fn converse(
        window: AnyWindowHandle,
        workspace: WeakEntity<Workspace>,
        cx: &mut App,
    ) -> (Option<WeakEntity<Workspace>>, bool) {
        let voice = Self::get(cx);
        let before = voice.speaker.replace((window, workspace.clone()));
        let before = before.map(|(_, before)| before);
        let other = before.filter(|before| *before != workspace);
        if other.is_some() {
            // What it has heard so far was said to that one.
            voice.open = None;
        }
        Self::listen(cx);
        (other, Self::hears(cx))
    }

    /// The conversation with this window is over.
    pub(crate) fn rest(workspace: &WeakEntity<Workspace>, cx: &mut App) {
        let voice = Self::get(cx);
        let is_speaker = |speaker: &mut Speaker| speaker.1 == *workspace;
        if voice.speaker.take_if(is_speaker).is_some() {
            Self::listen(cx);
        }
    }

    fn hear(event: Event, cx: &mut App) {
        let voice = Self::get(cx);
        let speaker = voice.speaker.clone();
        match &event {
            Event::Listens => {
                if let Some(open) = &mut voice.open {
                    open.hears = true;
                }
                cx.refresh_windows();
            }
            Event::Ended(_) => {
                // Whoever speaks sees it and tries again themselves.
                (voice.open, voice.speaker) = (None, None);
                cx.refresh_windows();
            }
            _ => {}
        }
        let Some((window, workspace)) = speaker else {
            return;
        };
        let _ = window.update(cx, |_, _, cx| {
            workspace.update(cx, |workspace, cx| workspace.assistant_hears(event, cx))
        });
    }

    /// The service for this. What it uses is added up, if the user wants that.
    pub(crate) fn service(item: Item, cx: &mut App) -> Service {
        if Self::get(cx).meter.is_none() {
            let (meter, mut used) = unbounded_channel();
            let counts = cx.spawn(async move |cx| {
                while let Some(usage) = used.recv().await {
                    cx.update(|cx| Self::uses(&usage, cx));
                }
            });
            Self::get(cx).meter = Some((meter, counts));
        }
        let voice = Self::get(cx);
        let service = voice.service.clone();
        match &voice.meter {
            Some((meter, _)) => service.metered(item, meter.clone()),
            None => service,
        }
    }

    fn uses(usage: &Usage, cx: &mut App) {
        let voice = Self::get(cx);
        if voice.file.settings().costs {
            voice.costs.add(&today(), usage);
            cx.refresh_windows();
        }
    }

    pub(crate) fn costs(cx: &mut App) -> &mut CostFile {
        &mut Self::get(cx).costs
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
        Fields::watch(cx);
        cx.set_global(Self {
            costs: CostFile::beside(file.path()),
            meter: None,
            file,
            key,
            membership: Membership::Out(None),
            provider: Provider::local(9),
            service,
            recorder: None,
            open: None,
            speaker: None,
        });
        Self::free_keys(cx);
    }
}
