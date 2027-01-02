//! Files dragged out of a window, into Explorer and into a program that reads
//! them within its drop.
//!
//! In-process, except that what takes them is in a process of its own, as in
//! life: only that shows which threads of the app it waits for. The system's
//! part with the mouse is played, because a test has no hand on it, and all
//! windows are on a desktop that nobody sees. Other systems have nothing to test
//! here.
#[cfg(windows)]
#[allow(dead_code, unused_imports, reason = "the app uses more of it")]
#[path = "../src"]
mod app {
    pub mod drag_out;
}
#[cfg(windows)]
#[path = "drag_out/cases.rs"]
mod cases;
#[cfg(windows)]
#[path = "drag_out/desktop.rs"]
mod desktop;
#[cfg(windows)]
#[path = "drag_out/other.rs"]
mod other;

fn main() {
    #[cfg(windows)]
    {
        let args: Vec<_> = std::env::args().skip(1).collect();
        match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            [desktop::APP] => cases::run(),
            [other::PROGRAM, kind, folder] => other::run(kind, folder),
            _ => desktop::run_hidden(),
        }
    }
    #[cfg(not(windows))]
    println!("there is nothing to test here");
}
