//! Ends the `ssh` of a forward with this process, however that ends.
//!
//! The system does not end a child with its parent, and `ssh -N` reads nothing
//! that would tell it. So it joins the process group of a shell that waits for
//! the end of its standard input and then kills the group. The system closes
//! that input when this process is gone, also after a crash.
//!
//! `PR_SET_PDEATHSIG` would do it on Linux only, and already when the thread
//! ends that started the `ssh`.

use std::{
    io,
    os::unix::process::CommandExt,
    process::{Child, Command, Stdio},
    sync::{Mutex, PoisonError},
};

/// The one of this process, from its first forward on.
static GUARD: Mutex<Option<Child>> = Mutex::new(None);

/// The process group for a child that must not outlive this process.
pub(super) fn group() -> io::Result<i32> {
    group_of(&mut GUARD.lock().unwrap_or_else(PoisonError::into_inner))
}

/// That of `guard`, which is started if there is none or it is gone.
fn group_of(guard: &mut Option<Child>) -> io::Result<i32> {
    let runs = |guard: &mut Child| matches!(guard.try_wait(), Ok(None));
    if !guard.as_mut().is_some_and(runs) {
        *guard = Some(start()?);
    }
    let id = guard.as_ref().expect("a guard that runs").id();
    i32::try_from(id).map_err(io::Error::other)
}

fn start() -> io::Result<Child> {
    Command::new("/bin/sh")
        // The last argument only names it in a list of processes.
        .args(["-c", "read -r _; kill -s KILL 0", "splitty-forwards"])
        // `TMOUT` would end the wait of some shells, and `SHELLOPTS` the shell.
        .env_clear()
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;

    #[test]
    fn the_group_ends_with_the_input_of_its_guard() {
        let mut guard = None;
        let group = group_of(&mut guard).unwrap();
        let mut member = Command::new("sleep");
        let mut member = member.arg("30").process_group(group).spawn().unwrap();
        assert_eq!(group_of(&mut guard).unwrap(), group, "one for all");
        assert!(member.try_wait().unwrap().is_none());
        drop(guard.as_mut().unwrap().stdin.take());
        let killed = Some(nix::libc::SIGKILL);
        assert_eq!(member.wait().unwrap().signal(), killed);
        assert_eq!(guard.as_mut().unwrap().wait().unwrap().signal(), killed);
        // Another one takes the place of one that is gone.
        assert_ne!(group_of(&mut guard).unwrap(), group);
        drop(guard.as_mut().unwrap().stdin.take());
        guard.unwrap().wait().unwrap();
    }
}
