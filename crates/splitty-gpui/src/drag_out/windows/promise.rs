//! What the system reads of promised files.
//!
//! What takes them is another process. Its calls arrive in the apartment that an
//! object was made in, and for one made on the window's thread that thread would
//! have to answer. A read waits for a host. So these objects live in the
//! multithreaded apartment, where the system brings threads of its own, and the
//! window's thread has only a proxy of them.
use super::super::{End, Entry, Promised, PART};
use ::windows::{
    core::{implement, AgileReference, Error, Ref, Result, HRESULT, PCWSTR},
    Win32::{
        Foundation::{
            DV_E_FORMATETC, DV_E_LINDEX, ERROR_READ_FAULT, E_FAIL, E_INVALIDARG, E_NOTIMPL,
            E_POINTER, S_FALSE, S_OK,
        },
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
        System::{
            Com::{
                CoIncrementMTAUsage, IDataObject, ISequentialStream_Impl, IStream, IStream_Impl,
                FORMATETC, LOCKTYPE, STATFLAG, STATSTG, STGC, STGMEDIUM, STGMEDIUM_0, STGM_READ,
                STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, STREAM_SEEK_SET,
                TYMED, TYMED_HGLOBAL, TYMED_ISTREAM,
            },
            DataExchange::RegisterClipboardFormatW,
        },
        UI::Shell::{
            CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, FD_ATTRIBUTES, FD_FILESIZE, FD_PROGRESSUI,
            FD_UNICODE, FILEDESCRIPTORW,
        },
    },
};
use gpui_platform_windows::{drag_data, memory_medium, DragContent};
use std::{
    collections::BTreeMap,
    ffi::c_void,
    mem::{size_of, ManuallyDrop},
    ptr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, LazyLock, Mutex, MutexGuard, OnceLock, PoisonError,
    },
};

/// The names of the promised files.
static NAMES: LazyLock<u16> = LazyLock::new(|| format_of(CFSTR_FILEDESCRIPTORW));
/// What is in one of them, by its place in the names.
static CONTENTS: LazyLock<u16> = LazyLock::new(|| format_of(CFSTR_FILECONTENTS));

fn format_of(name: PCWSTR) -> u16 {
    // SAFETY: the name is a constant. The system gives numbers of 16 bits.
    unsafe { RegisterClipboardFormatW(name) as u16 }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The answer for what does not come. Explorer stops with an error then.
fn unreadable() -> Error {
    ERROR_READ_FAULT.to_hresult().into()
}

/// What the objects of one drag share.
pub(super) struct Drag {
    promised: Arc<Promised>,
    /// Before the user lets go of it, nothing is asked of the promise. Explorer
    /// wants the names as soon as the pointer is over it, and waits for them.
    is_let_go: AtomicBool,
    progress: Mutex<Progress>,
}

#[derive(Default)]
struct Progress {
    /// Why files did not come, by their place in the entries.
    failures: BTreeMap<usize, String>,
    /// Something copies, and will say when it is done.
    is_copying: bool,
}

impl Drag {
    pub(super) fn new(promised: Arc<Promised>) -> Self {
        Self {
            promised,
            is_let_go: AtomicBool::new(false),
            progress: Mutex::default(),
        }
    }

    /// The user lets go of it, and what is under the pointer may take it.
    pub(super) fn let_go(&self) {
        self.is_let_go.store(true, Ordering::Release);
    }

    /// The system no longer carries it. What has taken it can still copy.
    pub(super) fn carried(&self, was_taken: bool) {
        if !locked(&self.progress).is_copying {
            // Some programs say that they took what they never asked for.
            self.end(was_taken && self.promised.entries.get().is_some());
        }
    }

    fn end(&self, was_taken: bool) {
        let failure = match self.promised.entries.get() {
            Some(Err(why)) => Some(why.clone()),
            _ => locked(&self.progress).failures.values().next().cloned(),
        };
        self.promised.end(match failure {
            Some(why) => End::Failed(why),
            None if was_taken => End::Taken,
            None => End::Cancelled,
        });
    }

    /// Everything, with its sizes.
    fn entries(&self) -> Result<&[Entry]> {
        if !self.is_let_go.load(Ordering::Acquire) {
            return Err(DV_E_FORMATETC.into());
        }
        self.promised.entries().map_err(|_| unreadable())
    }

    /// The names of it. Some programs look at them while the pointer is over
    /// them, to see whether they take it. They get those of files, which are
    /// known without the promise. Their sizes can have changed since.
    fn names(&self) -> Result<Vec<u8>> {
        let items = &self.promised.items;
        let is_let_go = self.is_let_go.load(Ordering::Acquire);
        if is_let_go || items.iter().any(|item| item.is_folder) {
            Ok(group(self.entries()?, true))
        } else {
            Ok(group(items, false))
        }
    }

    /// The place of a file by the number that others know it by.
    fn place(&self, number: i32) -> Result<usize> {
        let entries = self.entries()?;
        // The only one is also asked for with -1.
        let place = if number == -1 && entries.len() == 1 {
            Some(0)
        } else {
            usize::try_from(number).ok()
        };
        let is_file = |place: &usize| entries.get(*place).is_some_and(|entry| !entry.is_folder);
        Ok(place.filter(is_file).ok_or(DV_E_LINDEX)?)
    }
}

/// Makes the data object and returns what the window's thread has of it.
pub(super) fn data_object(drag: Arc<Drag>) -> Result<IDataObject> {
    // The apartment goes with its last thread, and its objects with it.
    static APARTMENT: OnceLock<Result<()>> = OnceLock::new();
    APARTMENT
        // SAFETY: this has no requirements. It is never taken back.
        .get_or_init(|| unsafe { CoIncrementMTAUsage() }.map(|_| ()))
        .clone()?;
    // A thread that enters none is in that one.
    let maker = std::thread::spawn(move || AgileReference::new(&drag_data(Content(drag))));
    maker.join().map_err(|_| Error::from(E_FAIL))??.resolve()
}

/// What the data object offers of the drag.
struct Content(Arc<Drag>);

impl Drop for Content {
    fn drop(&mut self) {
        // Nobody can take it any more.
        self.0.end(false);
    }
}

impl DragContent for Content {
    fn formats(&self) -> Vec<(u16, TYMED)> {
        vec![(*NAMES, TYMED_HGLOBAL), (*CONTENTS, TYMED_ISTREAM)]
    }

    fn get(&self, asked: &FORMATETC) -> Result<STGMEDIUM> {
        if asked.cfFormat == *NAMES {
            return memory_medium(&self.0.names()?);
        }
        let contents: IStream = Contents {
            place: self.0.place(asked.lindex)?,
            drag: self.0.clone(),
            reading: Mutex::default(),
        }
        .into();
        Ok(STGMEDIUM {
            tymed: TYMED_ISTREAM.0 as u32,
            u: STGMEDIUM_0 {
                pstm: ManuallyDrop::new(Some(contents)),
            },
            pUnkForRelease: ManuallyDrop::new(None),
        })
    }

    fn copy_begins(&self) {
        locked(&self.0.progress).is_copying = true;
    }

    fn copy_ends(&self, was_taken: bool) {
        locked(&self.0.progress).is_copying = false;
        self.0.end(was_taken);
    }
}

/// A `FILEGROUPDESCRIPTORW`: the number of entries, then one after the other.
fn group(entries: &[Entry], with_sizes: bool) -> Vec<u8> {
    let mut group = Vec::with_capacity(4 + entries.len() * size_of::<FILEDESCRIPTORW>());
    group.extend((entries.len() as u32).to_le_bytes());
    for entry in entries {
        let descriptor = descriptor(entry, with_sizes);
        // SAFETY: it is plain data, packed to single bytes.
        group.extend(unsafe {
            std::slice::from_raw_parts(
                (&raw const descriptor).cast::<u8>(),
                size_of::<FILEDESCRIPTORW>(),
            )
        });
    }
    group
}

fn descriptor(entry: &Entry, with_size: bool) -> FILEDESCRIPTORW {
    let (flags, attributes, size) = match entry {
        Entry {
            is_folder: true, ..
        } => (FD_ATTRIBUTES.0, FILE_ATTRIBUTE_DIRECTORY.0, 0),
        Entry { size, .. } if with_size => (FD_FILESIZE.0, 0, *size),
        _ => (0, 0, 0),
    };
    let mut name = [0; 260];
    // The path was checked to leave room for the zero at its end.
    let path = entry.path.replace('/', "\\");
    for (to, unit) in name.iter_mut().zip(path.encode_utf16()) {
        *to = unit;
    }
    FILEDESCRIPTORW {
        dwFlags: (FD_UNICODE.0 | FD_PROGRESSUI.0 | flags) as u32,
        dwFileAttributes: attributes,
        nFileSizeHigh: (size >> 32) as u32,
        nFileSizeLow: size as u32,
        cFileName: name,
        ..Default::default()
    }
}

/// What is in a promised file.
#[implement(IStream, Agile = false)]
struct Contents {
    drag: Arc<Drag>,
    place: usize,
    reading: Mutex<Reading>,
}

#[derive(Default)]
struct Reading {
    position: u64,
    /// What was read last, and where in the file it is.
    part: Vec<u8>,
    part_at: u64,
    /// The file ended where it should.
    has_ended: bool,
    has_failed: bool,
}

impl Reading {
    /// What is at hand from the position on.
    fn ahead(&self) -> &[u8] {
        let skipped = self.position.checked_sub(self.part_at);
        skipped
            .and_then(|skipped| self.part.get(usize::try_from(skipped).ok()?..))
            .unwrap_or_default()
    }
}

impl Contents {
    fn size(&self) -> u64 {
        let entries = self.drag.promised.entries().unwrap_or_default();
        entries.get(self.place).map_or(0, |entry| entry.size)
    }

    /// Copies the next `wanted` bytes to `to`, fewer only where the file ends.
    ///
    /// # Safety
    ///
    /// There has to be room for them. What is there before can be anything, also
    /// memory that nobody has written to.
    unsafe fn fill(&self, to: *mut u8, wanted: usize) -> Result<usize> {
        let size = self.size();
        let mut reading = locked(&self.reading);
        let mut filled = 0;
        while filled < wanted && !(reading.has_ended && reading.position >= size) {
            if reading.ahead().is_empty() {
                self.read_on(&mut reading)?;
            }
            let ahead = reading.ahead();
            let count = ahead.len().min(wanted - filled);
            // SAFETY: this stays within `wanted`, and the part is our own.
            unsafe { ptr::copy_nonoverlapping(ahead.as_ptr(), to.add(filled), count) };
            filled += count;
            reading.position += count as u64;
        }
        Ok(filled)
    }

    /// Reads the part at the position. What has failed once is not skipped by
    /// reading on.
    fn read_on(&self, reading: &mut Reading) -> Result<()> {
        if reading.has_failed {
            return Err(unreadable());
        }
        let part = self.drag.promised.part(self.place, reading.position);
        let failures = &mut locked(&self.drag.progress).failures;
        match part {
            Ok(part) => {
                if part.is_last {
                    reading.has_ended = true;
                    // Perhaps with another try.
                    failures.remove(&self.place);
                }
                (reading.part, reading.part_at) = (part.bytes, reading.position);
                Ok(())
            }
            Err(why) => {
                reading.has_failed = true;
                failures.insert(self.place, why);
                Err(unreadable())
            }
        }
    }
}

impl ISequentialStream_Impl for Contents_Impl {
    fn Read(&self, to: *mut c_void, count: u32, read: *mut u32) -> HRESULT {
        if to.is_null() {
            return E_POINTER;
        }
        let count = count as usize;
        // SAFETY: the caller has room for as much as it asks for.
        let (result, filled) = match unsafe { self.fill(to.cast(), count) } {
            Ok(filled) if filled == count => (S_OK, filled),
            Ok(filled) => (S_FALSE, filled),
            Err(error) => (error.code(), 0),
        };
        if !read.is_null() {
            // SAFETY: the caller has room for it.
            unsafe { read.write(filled as u32) };
        }
        result
    }

    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for Contents_Impl {
    fn Seek(&self, by: i64, from: STREAM_SEEK, now: *mut u64) -> Result<()> {
        let mut reading = locked(&self.reading);
        let from = match from {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => reading.position,
            STREAM_SEEK_END => self.size(),
            _ => return Err(E_INVALIDARG.into()),
        };
        reading.position = from.checked_add_signed(by).ok_or(E_INVALIDARG)?;
        if !now.is_null() {
            // SAFETY: the caller has room for it.
            unsafe { now.write(reading.position) };
        }
        Ok(())
    }

    fn CopyTo(&self, to: Ref<IStream>, count: u64, read: *mut u64, wrote: *mut u64) -> Result<()> {
        let to = to.ok()?;
        let mut part = vec![0; PART];
        let mut copied = 0;
        while copied < count {
            let wanted = usize::try_from(count - copied).map_or(PART, |left| left.min(PART));
            // SAFETY: that is at most the size of the buffer.
            let filled = unsafe { self.fill(part.as_mut_ptr(), wanted) }?;
            let mut left = &part[..filled];
            while !left.is_empty() {
                let mut took = 0;
                // SAFETY: it reads what is there.
                unsafe { to.Write(left.as_ptr().cast(), left.len() as u32, Some(&mut took)) }
                    .ok()?;
                let rest = left.get(took as usize..).filter(|_| took > 0);
                left = rest.ok_or(E_FAIL)?;
            }
            copied += filled as u64;
            if filled < wanted {
                break;
            }
        }
        for count in [read, wrote] {
            if !count.is_null() {
                // SAFETY: the caller has room for it.
                unsafe { count.write(copied) };
            }
        }
        Ok(())
    }

    fn Stat(&self, to: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        if to.is_null() {
            return Err(E_POINTER.into());
        }
        let about = STATSTG {
            r#type: STGTY_STREAM.0 as u32,
            cbSize: self.size(),
            grfMode: STGM_READ,
            ..Default::default()
        };
        // SAFETY: the caller has room for it.
        unsafe { to.write(about) };
        Ok(())
    }

    fn SetSize(&self, _: u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }

    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}
