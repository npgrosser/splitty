//! The program that a drag ends in.
use std::{
    fs::{self, File},
    io::{BufRead as _, BufReader, Read as _, Write as _},
    mem::size_of,
    path::Path,
    process::{Child, Command, Stdio},
};
use windows::{
    core::{implement, w, IUnknown, Interface, Ref, Result, HSTRING, PCWSTR},
    Win32::{
        Foundation::{HGLOBAL, POINTL, S_OK},
        Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY,
        System::{
            Com::{
                IDataObject, IStream,
                Marshal::{CoMarshalInterface, CoUnmarshalInterface},
                StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream},
                DVASPECT_CONTENT, FORMATETC, MSHCTX_LOCAL, MSHLFLAGS_NORMAL, STREAM_SEEK_SET,
                TYMED, TYMED_HGLOBAL, TYMED_ISTREAM,
            },
            DataExchange::RegisterClipboardFormatW,
            Memory::{GlobalLock, GlobalSize},
            Ole::{
                IDropTarget, IDropTarget_Impl, OleInitialize, ReleaseStgMedium, DROPEFFECT,
                DROPEFFECT_COPY,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::{
            Shell::{BHID_SFUIObject, IShellItem, SHCreateItemFromParsingName, FILEDESCRIPTORW},
            WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG},
        },
    },
};

/// The argument of the process that has this part.
pub const PROGRAM: &str = "as another program";

/// Explorer with a folder.
pub const EXPLORER: &str = "explorer";
/// A program that has read everything when its drop returns.
pub const READER: &str = "reader";

/// The process, as the app sees it.
pub struct Other {
    process: Child,
    target: String,
}

impl Other {
    pub fn start(kind: &str, folder: &Path) -> Self {
        let mut process = Command::new(std::env::current_exe().unwrap())
            .args([PROGRAM, kind])
            .arg(folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut target = String::new();
        let output = process.stdout.take().unwrap();
        BufReader::new(output).read_line(&mut target).unwrap();
        Self { process, target }
    }

    /// What it has for a drag. Can be asked once.
    pub fn target(&self) -> IDropTarget {
        let text = self.target.trim();
        let bytes = (0..text.len()).step_by(2);
        let bytes: Vec<u8> = bytes
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
            .collect();
        // SAFETY: the other process has written it for this.
        unsafe {
            let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).unwrap();
            let count = bytes.len() as u32;
            stream.Write(bytes.as_ptr().cast(), count, None).unwrap();
            stream.Seek(0, STREAM_SEEK_SET, None).unwrap();
            CoUnmarshalInterface(&stream).unwrap()
        }
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// Has a target for drags, which it writes to its output, until it is ended.
pub fn run(kind: &str, folder: &str) {
    std::thread::spawn(|| {
        // That ends with the app, also where a failed case ended it.
        let _ = std::io::stdin().read(&mut [0]);
        std::process::exit(0);
    });
    // SAFETY: what is asked of each object is what it has by its documentation.
    unsafe {
        OleInitialize(None).unwrap();
        let target: IDropTarget = if kind == EXPLORER {
            let folder: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(folder), None).unwrap();
            folder.BindToHandler(None, &BHID_SFUIObject).unwrap()
        } else {
            let folder = folder.to_owned();
            Reader { folder }.into()
        };
        println!("{}", as_text(&target));
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            DispatchMessageW(&message);
        }
    }
}

/// For another process, which can use it once.
fn as_text(target: &IDropTarget) -> String {
    // SAFETY: the memory is that of the stream, which is there until the end.
    unsafe {
        let stream = CreateStreamOnHGlobal(HGLOBAL::default(), true).unwrap();
        let target: IUnknown = target.cast().unwrap();
        let (context, kind) = (MSHCTX_LOCAL.0 as u32, MSHLFLAGS_NORMAL.0 as u32);
        CoMarshalInterface(&stream, &IDropTarget::IID, &target, context, None, kind).unwrap();
        let memory = GetHGlobalFromStream(&stream).unwrap();
        let bytes = GlobalLock(memory).cast::<u8>();
        let bytes = std::slice::from_raw_parts(bytes, GlobalSize(memory));
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

#[implement(IDropTarget)]
struct Reader {
    folder: String,
}

impl Reader {
    fn read(&self, data: &IDataObject) -> Result<()> {
        // SAFETY: the formats are those of the system, and so is their content.
        unsafe {
            let names = format(w!("FileGroupDescriptorW"), TYMED_HGLOBAL, -1);
            let mut names = data.GetData(&names)?;
            let group = GlobalLock(names.u.hGlobal).cast::<u8>();
            let count = group.cast::<u32>().read_unaligned();
            for number in 0..count as usize {
                let entry = group.add(4 + number * size_of::<FILEDESCRIPTORW>());
                let entry = entry.cast::<FILEDESCRIPTORW>().read_unaligned();
                let name = entry.cFileName;
                let end = name.iter().position(|unit| *unit == 0).unwrap();
                let path = Path::new(&self.folder).join(String::from_utf16_lossy(&name[..end]));
                if entry.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
                    fs::create_dir(path)?;
                    continue;
                }
                let contents = format(w!("FileContents"), TYMED_ISTREAM, number as i32);
                let mut contents = data.GetData(&contents)?;
                let stream = (*contents.u.pstm).clone().unwrap();
                ReleaseStgMedium(&mut contents);
                receive(&stream, &path)?;
            }
            ReleaseStgMedium(&mut names);
        }
        Ok(())
    }
}

/// Writes a file under another name until it is complete. What is not complete
/// does not stay.
fn receive(from: &IStream, to: &Path) -> Result<()> {
    let staged = to.with_file_name("incomplete.part");
    let complete = copy(from, &staged);
    if complete.is_ok() {
        fs::rename(staged, to)?;
    } else {
        fs::remove_file(staged)?;
    }
    complete
}

fn copy(from: &IStream, to: &Path) -> Result<()> {
    let mut file = File::create_new(to)?;
    let mut part = [0; 70_001];
    loop {
        let mut count = 0;
        let size = part.len() as u32;
        // SAFETY: the buffer is as large as it is said to be.
        let end = unsafe { from.Read(part.as_mut_ptr().cast(), size, Some(&mut count)) };
        end.ok()?;
        file.write_all(&part[..count as usize])?;
        if end != S_OK {
            return Ok(());
        }
    }
}

fn format(name: PCWSTR, medium: TYMED, number: i32) -> FORMATETC {
    FORMATETC {
        // SAFETY: all names here are constants.
        cfFormat: unsafe { RegisterClipboardFormatW(name) } as u16,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: number,
        tymed: medium.0 as u32,
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Reader_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        // Like some programs, it takes only what it can name.
        // SAFETY: the format is one of the system, and the effect the caller's.
        unsafe {
            let names = format(w!("FileGroupDescriptorW"), TYMED_HGLOBAL, -1);
            let mut names = data.ok()?.GetData(&names)?;
            ReleaseStgMedium(&mut names);
            *effect = DROPEFFECT_COPY;
        }
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        // SAFETY: the effect is the caller's.
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        Ok(())
    }

    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.read(data.ok()?)?;
        // SAFETY: the effect is the caller's.
        unsafe { *effect = DROPEFFECT_COPY };
        Ok(())
    }
}
