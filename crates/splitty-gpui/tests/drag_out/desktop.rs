//! A desktop that nobody sees, and what the test does to windows.
use std::{mem::size_of, process, time::Duration};
use windows::{
    core::{w, Interface, BOOL, HSTRING, PWSTR},
    Win32::{
        Foundation::{
            SetHandleInformation, GENERIC_ALL, HANDLE_FLAG_INHERIT, HWND, LPARAM, WAIT_OBJECT_0,
            WPARAM,
        },
        System::{
            Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
            Ole::IDropTarget,
            StationsAndDesktops::{CreateDesktopW, DESKTOP_CONTROL_FLAGS},
            Threading::{
                CreateProcessW, GetExitCodeProcess, TerminateProcess, WaitForSingleObject,
                PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTF_USESTDHANDLES, STARTUPINFOW,
            },
        },
        UI::WindowsAndMessaging::{
            EnumChildWindows, EnumWindows, GetPropW, GetWindowTextW, IsWindowVisible, PostMessageW,
            BM_CLICK,
        },
    },
};

/// The argument of the process that has the app's part.
pub const APP: &str = "as the app";

/// Runs the test in this program once more, where its windows disturb nobody.
pub fn run_hidden() {
    let name = HSTRING::from(format!("splitty-drag-out-{}", process::id()));
    let program = std::env::current_exe().unwrap();
    let mut line = wide(&format!("\"{}\" \"{APP}\"", program.display()));
    let mut place = wide(&name.to_string());
    let mut app = PROCESS_INFORMATION::default();
    let mut code = 1;
    // SAFETY: the texts end with a zero and outlive the calls.
    unsafe {
        let _desktop = CreateDesktopW(
            &name,
            None,
            None,
            DESKTOP_CONTROL_FLAGS(0),
            GENERIC_ALL.0,
            None,
        )
        .unwrap();
        let inherited = |which| {
            let handle = GetStdHandle(which).unwrap_or_default();
            let _ = SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT);
            handle
        };
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            lpDesktop: PWSTR(place.as_mut_ptr()),
            dwFlags: STARTF_USESTDHANDLES,
            hStdInput: inherited(STD_INPUT_HANDLE),
            hStdOutput: inherited(STD_OUTPUT_HANDLE),
            hStdError: inherited(STD_ERROR_HANDLE),
            ..Default::default()
        };
        CreateProcessW(
            None,
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            true,
            PROCESS_CREATION_FLAGS(0),
            None,
            None,
            &startup,
            &mut app,
        )
        .unwrap();
        let limit = Duration::from_secs(200).as_millis() as u32;
        if WaitForSingleObject(app.hProcess, limit) == WAIT_OBJECT_0 {
            GetExitCodeProcess(app.hProcess, &mut code).unwrap();
        } else {
            eprintln!("the drags did not finish");
            let _ = TerminateProcess(app.hProcess, 1);
        }
    }
    process::exit((code != 0).into());
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// What a window of this process has registered for drags over it.
pub fn drop_target(window: HWND) -> IDropTarget {
    // SAFETY: this is where the system keeps it, as long as the window is there.
    unsafe {
        let target = GetPropW(window, w!("OleDropTargetInterface"));
        let target = IDropTarget::from_raw_borrowed(&target.0);
        target.expect("the window takes no drags").clone()
    }
}

/// Closes what Explorer shows when it cannot go on.
pub fn press_ok() {
    unsafe extern "system" fn look_at(window: HWND, _: LPARAM) -> BOOL {
        // SAFETY: a window that is gone by now only makes these fail.
        unsafe {
            if IsWindowVisible(window).as_bool() {
                let _ = EnumChildWindows(Some(window), Some(look_into), LPARAM(0));
            }
        }
        true.into()
    }
    unsafe extern "system" fn look_into(window: HWND, _: LPARAM) -> BOOL {
        let mut text = [0; 8];
        // SAFETY: the same.
        unsafe {
            let length = GetWindowTextW(window, &mut text);
            if String::from_utf16_lossy(&text[..length as usize]) == "OK" {
                let _ = PostMessageW(Some(window), BM_CLICK, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    // SAFETY: the function fits.
    let _ = unsafe { EnumWindows(Some(look_at), LPARAM(0)) };
}
