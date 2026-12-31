//! A picture leaves the app: into a file on this computer, or the clipboard.
use futures::future::Shared;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::{App, AppContext as _, ClipboardItem, Image, ImageFormat, Task};
use std::{
    cell::Cell,
    io::Write as _,
    path::{Path, PathBuf},
    sync::Arc,
};

/// The file of a picture, which can still be on its way from another host.
pub(in crate::workspace) type File = Shared<Task<Option<Arc<Vec<u8>>>>>;

#[derive(Clone, Copy, PartialEq)]
pub(in crate::workspace) enum Take {
    Save,
    Copy,
}
impl Take {
    /// GPUI puts only text on the clipboard of a Linux desktop.
    pub fn works(self) -> bool {
        self == Take::Save || cfg!(any(target_os = "macos", windows, test))
    }
}

pub(in crate::workspace) enum Taken {
    Saved(PathBuf),
    Copied,
    Failed(String),
}
impl Taken {
    pub fn unreachable() -> Self {
        Taken::Failed("The host does not send this picture now".into())
    }

    pub fn note(&self) -> &'static str {
        match self {
            Taken::Saved(_) => "Saved",
            Taken::Copied => "Copied",
            Taken::Failed(_) => "Failed",
        }
    }
}

/// The two actions for a picture that is not open.
pub(in crate::workspace) fn take_menu(
    menu: PopupMenu,
    act: impl Fn(Take, &mut App) + Clone + 'static,
) -> PopupMenu {
    let actions = [(Take::Save, "Save Picture…"), (Take::Copy, "Copy Picture")];
    let actions = actions.into_iter().filter(|(what, _)| what.works());
    actions.fold(menu, |menu, (what, label)| {
        let act = act.clone();
        menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| act(what, cx)))
    })
}

/// Gives `name` the extension of the format, unless it has one already.
fn file_name(name: &str, bytes: &[u8]) -> String {
    if Path::new(name).extension().is_some() {
        return name.to_owned();
    }
    let format = image::guess_format(bytes).ok();
    let extension = format.and_then(|format| format.extensions_str().first());
    format!("{name}.{}", extension.unwrap_or(&"png"))
}

/// Programs that take a picture from the clipboard all know PNG.
fn as_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if reader.format()? == image::ImageFormat::Png {
        return Some(bytes.to_vec());
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    let mut png = std::io::Cursor::new(Vec::new());
    let picture = reader.decode().ok()?;
    picture.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(png.into_inner())
}

/// A file that is there already stays as it is until the new one is complete.
fn write(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let part = target.with_file_name(format!(".{}.splitty-part", uuid::Uuid::new_v4().simple()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    let before = std::fs::metadata(target).ok();
    #[cfg(unix)]
    if before.is_some() {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options.open(&part)?;
    let mut fill = || {
        // Whoever could not read the old one cannot read the new one.
        #[cfg(unix)]
        if let Some(before) = &before {
            file.set_permissions(before.permissions())?;
        }
        file.write_all(bytes)?;
        file.sync_all()
    };
    let filled = fill();
    drop(file);
    let written = filled.and_then(|()| std::fs::rename(&part, target));
    if written.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    written
}

/// The place of a copy among all that the user has asked for. One that takes
/// long does not replace a newer one.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub(in crate::workspace) struct Turn(u64);

thread_local! {
    /// The last copy that was asked for, and the last one in the clipboard.
    static COPIES: Cell<(Turn, Turn)> = const { Cell::new((Turn(0), Turn(0))) };
}

impl Turn {
    pub fn next() -> Self {
        let (Turn(asked), copied) = COPIES.get();
        COPIES.set((Turn(asked + 1), copied));
        Turn(asked + 1)
    }
}

/// False where the clipboard does not take it.
fn put(item: ClipboardItem, cx: &mut App) -> bool {
    #[cfg(test)]
    if cx.has_global::<tests::Busy>() {
        return false;
    }
    #[cfg(all(windows, not(test)))]
    {
        let _ = cx;
        gpui_platform_windows::try_write_to_clipboard(&item).is_ok()
    }
    #[cfg(not(all(windows, not(test))))]
    {
        cx.write_to_clipboard(item);
        true
    }
}

/// Nothing comes back when the user leaves the dialog, or when a newer picture
/// is in the clipboard already.
pub(in crate::workspace) fn take(
    name: String,
    file: File,
    what: Take,
    cx: &mut App,
) -> Task<Option<Taken>> {
    take_in(Turn::next(), name, file, what, cx)
}

/// The same for a picture that was asked for before it was there.
pub(in crate::workspace) fn take_in(
    turn: Turn,
    name: String,
    file: File,
    what: Take,
    cx: &mut App,
) -> Task<Option<Taken>> {
    cx.spawn(async move |cx| {
        let failed = |reason: &str| Some(Taken::Failed(reason.to_owned()));
        let Some(bytes) = file.await else {
            return failed("The picture did not arrive from its host");
        };
        if what == Take::Copy {
            let png = cx.background_spawn(async move { as_png(&bytes) }).await;
            let Some(png) = png else {
                return failed("This kind of picture can only be saved");
            };
            let image = Image::from_bytes(ImageFormat::Png, png);
            let (asked, copied) = COPIES.get();
            if turn < copied {
                return None;
            }
            if !cx.update(|cx| put(ClipboardItem::new_image(&image), cx)) {
                return failed("Another program keeps the clipboard busy. Try it again.");
            }
            COPIES.set((asked, turn));
            return Some(Taken::Copied);
        }
        let folder = splitty_client_core::native_workspace::download_dir();
        let folder = folder.unwrap_or_default();
        let name = file_name(&name, &bytes);
        let choice = cx.update(|cx| cx.prompt_for_new_path(&folder, Some(&name)));
        let path = match choice.await {
            Ok(Ok(Some(path))) => path,
            Ok(Err(error)) => return Some(Taken::Failed(error.to_string())),
            Ok(Ok(None)) | Err(_) => return None,
        };
        let target = path.clone();
        let written = cx.background_spawn(async move { write(&target, &bytes) });
        Some(match written.await {
            Ok(()) => Taken::Saved(path),
            Err(error) => Taken::Failed(error.to_string()),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Another program keeps the clipboard open.
    pub struct Busy;
    impl gpui_kit::Global for Busy {}

    #[test]
    fn a_picture_gets_the_extension_of_its_format_and_is_copied_as_png() {
        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(2, 2)
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let jpeg = jpeg.into_inner();
        assert_eq!(file_name("picture-1", &jpeg), "picture-1.jpg");
        assert_eq!(file_name("plot.jpeg", &jpeg), "plot.jpeg");
        let png = as_png(&jpeg).unwrap();
        assert_eq!(file_name("picture-1", &png), "picture-1.png");
        assert!(as_png(b"<svg/>").is_none());
    }

    #[cfg(feature = "ui-test-support")]
    #[test]
    fn the_newest_copy_stays_and_a_failed_one_is_told() {
        use futures::{channel::oneshot, FutureExt as _};
        let app = gpui_kit::TestAppContext::single();
        let png = |side: u32| {
            let mut png = std::io::Cursor::new(Vec::new());
            let picture = image::RgbImage::new(side, side);
            picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
            Arc::new(png.into_inner())
        };
        let copy = |file: File| {
            let name = "picture".to_owned();
            app.update(|cx| take(name, file, Take::Copy, cx))
        };
        // The older of two is longer on its way.
        let (arrives, slow) = oneshot::channel();
        let slow = app.update(|cx| cx.background_spawn(async move { slow.await.ok() }));
        let older = copy(slow.shared());
        let newer = copy(Task::ready(Some(png(2))).shared());
        app.run_until_parked();
        arrives.send(png(1)).unwrap();
        app.run_until_parked();
        assert!(matches!(newer.now_or_never(), Some(Some(Taken::Copied))));
        assert!(matches!(older.now_or_never(), Some(None)));
        let item = app.read_from_clipboard().unwrap();
        let [gpui_kit::ClipboardEntry::Image(image)] = item.entries() else {
            panic!("a picture")
        };
        assert_eq!(*image.bytes(), *png(2));

        app.update(|cx| cx.set_global(Busy));
        let failed = copy(Task::ready(Some(png(2))).shared());
        app.run_until_parked();
        assert!(matches!(
            failed.now_or_never(),
            Some(Some(Taken::Failed(_)))
        ));
    }

    #[test]
    fn a_picture_replaces_a_file_only_as_a_whole() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("own.png");
        std::fs::write(&target, "before").unwrap();
        #[cfg(unix)]
        let private = {
            use std::os::unix::fs::PermissionsExt as _;
            let private = std::fs::Permissions::from_mode(0o600);
            std::fs::set_permissions(&target, private.clone()).unwrap();
            private.mode()
        };
        write(&target, b"after").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&target).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, private);
        }
        assert_eq!(std::fs::read(&target).unwrap(), b"after");
        // A folder in its place cannot be replaced, and nothing is left behind.
        let taken = folder.path().join("taken");
        std::fs::create_dir(&taken).unwrap();
        assert!(write(&taken, b"after").is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 2);
    }
}
