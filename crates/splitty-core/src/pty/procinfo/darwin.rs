//! Same-user process evidence from libproc. Names are navigation hints only.
use nix::{libc, unistd::geteuid};
use std::{ffi::OsString, mem::MaybeUninit, os::unix::ffi::OsStringExt, path::PathBuf};

// sys/proc_info.h flags not exported by libc.
const PROC_FLAG_INEXIT: u32 = 0x04;
const PROC_FLAG_CONTROLT: u32 = 0x80;

/// One observation of a live process. Compare both PID and start before
/// reusing it, and check the whole ancestry again after a traversal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DarwinProcess {
    pub pid: u32,
    pub parent: u32,
    /// Process birth time in microseconds since the Unix epoch.
    pub start: u64,
    pub name: String,
    pub comm: String,
    pub tty: Option<u32>,
    pub group: u32,
    pub foreground: Option<u32>,
}

impl DarwinProcess {
    pub fn owns_foreground(&self) -> bool {
        self.tty.is_some() && self.group > 0 && self.foreground == Some(self.group)
    }
}

// SAFETY: the caller must pair the libproc flavor with its exact output type.
unsafe fn pid_info<T>(pid: u32, flavor: libc::c_int) -> Option<T> {
    let pid = i32::try_from(pid).ok().filter(|&p| p > 0)?;
    // Reserve zeroes for any unused fields of a returned libproc structure.
    let mut info = MaybeUninit::<T>::zeroed();
    let size = i32::try_from(std::mem::size_of::<T>()).ok()?;
    // SAFETY: the caller supplies the corresponding type for this flavor,
    // and libproc may write at most `size` bytes to this output buffer.
    let bytes = unsafe { libc::proc_pidinfo(pid, flavor, 0, info.as_mut_ptr().cast(), size) };
    if bytes != size {
        return None;
    }
    // SAFETY: the exact sized result initialized the requested structure.
    Some(unsafe { info.assume_init() })
}

fn text(bytes: &[libc::c_char]) -> Option<Vec<u8>> {
    let end = bytes.iter().position(|&b| b == 0)?;
    Some(bytes[..end].iter().map(|b| b.to_ne_bytes()[0]).collect())
}

fn snapshot(pid: u32, info: &libc::proc_bsdinfo) -> Option<DarwinProcess> {
    let uid = geteuid().as_raw();
    if info.pbi_pid != pid
        || info.pbi_uid != uid
        || info.pbi_ruid != uid
        || info.pbi_flags & PROC_FLAG_INEXIT != 0
        || !matches!(info.pbi_status, libc::SRUN | libc::SSLEEP)
        || info.pbi_start_tvsec == 0
        || info.pbi_start_tvusec >= 1_000_000
    {
        return None;
    }
    let start = info
        .pbi_start_tvsec
        .checked_mul(1_000_000)?
        .checked_add(info.pbi_start_tvusec)?;
    // XNU fills e_tdev and e_tpgid only with PROC_FLAG_CONTROLT.
    // NODEV (-1) signals a missing terminal.
    let tty = (info.pbi_flags & PROC_FLAG_CONTROLT != 0 && !matches!(info.e_tdev, 0 | u32::MAX))
        .then_some(info.e_tdev);
    let foreground = tty.and_then(|_| {
        (info.e_tpgid > 0 && i32::try_from(info.e_tpgid).is_ok()).then_some(info.e_tpgid)
    });
    Some(DarwinProcess {
        pid,
        parent: info.pbi_ppid,
        start,
        name: String::from_utf8(text(&info.pbi_name)?).unwrap_or_default(),
        comm: String::from_utf8(text(&info.pbi_comm)?).unwrap_or_default(),
        tty,
        group: info.pbi_pgid,
        foreground,
    })
}

pub fn darwin_process(pid: u32) -> Option<DarwinProcess> {
    // SAFETY: PROC_PIDTBSDINFO fills a proc_bsdinfo.
    let info = unsafe { pid_info(pid, libc::PROC_PIDTBSDINFO)? };
    snapshot(pid, &info)
}

/// A bounded list of candidates. Check each child's current parent and
/// identity before relying on a relationship.
pub fn darwin_children(pid: u32) -> Option<Vec<u32>> {
    let before = darwin_process(pid)?;
    let parent = i32::try_from(pid).ok()?;
    // Include enough siblings for the activity view to detect truncation
    // after 128 descendants. Foreground discovery has a smaller visit budget.
    let mut children: [libc::pid_t; 130] = [0; 130];
    let size = i32::try_from(std::mem::size_of_val(&children)).ok()?;
    // SAFETY: the array holds `size` writable bytes. libproc returns a PID
    // count. A full buffer is still a usable prefix of the children.
    let count = unsafe { libc::proc_listchildpids(parent, children.as_mut_ptr().cast(), size) };
    let count = usize::try_from(count).ok()?;
    if count > children.len() || darwin_process(pid)? != before {
        return None;
    }
    children[..count]
        .iter()
        .map(|&id| u32::try_from(id).ok().filter(|&id| id != 0))
        .collect()
}

/// Read the directory only when needed. A denied lookup leaves identity usable.
pub fn darwin_cwd(pid: u32) -> Option<PathBuf> {
    let before = darwin_process(pid)?;
    // SAFETY: PROC_PIDVNODEPATHINFO fills a proc_vnodepathinfo.
    let info: libc::proc_vnodepathinfo = unsafe { pid_info(pid, libc::PROC_PIDVNODEPATHINFO)? };
    let path = PathBuf::from(OsString::from_vec(text(
        info.pvi_cdir.vip_path.as_flattened(),
    )?));
    (path.is_absolute() && darwin_process(pid)? == before).then_some(path)
}

/// The running executable. A link in the search path is already resolved.
pub fn darwin_path(pid: u32) -> Option<PathBuf> {
    let before = darwin_process(pid)?;
    let mut path = vec![0_u8; usize::try_from(libc::PROC_PIDPATHINFO_MAXSIZE).ok()?];
    let size = u32::try_from(path.len()).ok()?;
    // SAFETY: the buffer holds `size` writable bytes. libproc returns the
    // length of the path or a value below one.
    let length =
        unsafe { libc::proc_pidpath(i32::try_from(pid).ok()?, path.as_mut_ptr().cast(), size) };
    path.truncate(usize::try_from(length).ok()?);
    let path = PathBuf::from(OsString::from_vec(path));
    (path.is_absolute() && darwin_process(pid)? == before).then_some(path)
}

// XNU fill_taskprocinfo reports the totals in Mach absolute time, including
// live threads. Convert to nanoseconds with the host ratio (Apple QA1398).
fn cpu_micros(user: u64, system: u64, numer: u32, denom: u32) -> Option<u64> {
    if numer == 0 || denom == 0 {
        return None;
    }
    let ticks = u128::from(user) + u128::from(system);
    u64::try_from(ticks * u128::from(numer) / (u128::from(denom) * 1000)).ok()
}

/// Resident bytes and cumulative CPU microseconds for this process.
#[expect(
    deprecated,
    reason = "Use libc's existing binding for the stable mach_timebase_info ABI"
)]
pub fn darwin_usage(pid: u32) -> Option<(u64, u64)> {
    // SAFETY: PROC_PIDTASKALLINFO fills a proc_taskallinfo, so the UID and
    // liveness check belongs to the same process as the memory measurement.
    let info: libc::proc_taskallinfo = unsafe { pid_info(pid, libc::PROC_PIDTASKALLINFO)? };
    snapshot(pid, &info.pbsd)?;
    let mut timebase = libc::mach_timebase_info { numer: 0, denom: 0 };
    // SAFETY: the writable value has the exact layout of mach_timebase_info_data_t.
    if unsafe { libc::mach_timebase_info(&mut timebase) } != libc::KERN_SUCCESS {
        return None;
    }
    let cpu = cpu_micros(
        info.ptinfo.pti_total_user,
        info.ptinfo.pti_total_system,
        timebase.numer,
        timebase.denom,
    )?;
    Some((info.ptinfo.pti_resident_size, cpu))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_time_uses_the_mach_scale_and_rejects_an_invalid_ratio() {
        assert_eq!(cpu_micros(1_500, 500, 1, 1), Some(2));
        assert_eq!(cpu_micros(10, 14, 125, 3), Some(1));
        assert_eq!(cpu_micros(1_000, 0, 0, 1), None);
        assert_eq!(cpu_micros(1_000, 0, 1, 0), None);
    }

    #[test]
    fn the_path_names_the_executable_of_a_live_process() {
        let own = std::env::current_exe().unwrap().canonicalize().unwrap();
        assert_eq!(darwin_path(std::process::id()), Some(own));
        assert_eq!(darwin_path(0), None);
    }

    #[test]
    fn identity_and_foreground_require_live_owned_kernel_evidence() {
        let pid = std::process::id();
        // SAFETY: PROC_PIDTBSDINFO fills a proc_bsdinfo for the test process.
        let mut info: libc::proc_bsdinfo =
            unsafe { pid_info(pid, libc::PROC_PIDTBSDINFO) }.unwrap();
        info.pbi_start_tvsec = 42;
        info.pbi_start_tvusec = 123;
        info.pbi_flags = PROC_FLAG_CONTROLT;
        info.pbi_pgid = pid;
        info.e_tpgid = pid;
        info.e_tdev = 12;
        let original = snapshot(pid, &info).unwrap();
        assert_eq!(original.start, 42_000_123);
        assert!(original.owns_foreground());
        info.pbi_start_tvusec += 1;
        assert_ne!(snapshot(pid, &info).unwrap(), original);
        for foreground in [0, u32::MAX, pid + 1] {
            info.e_tpgid = foreground;
            assert!(!snapshot(pid, &info).unwrap().owns_foreground());
        }
        info.e_tpgid = pid;
        info.e_tdev = u32::MAX;
        assert!(!snapshot(pid, &info).unwrap().owns_foreground());
        info.e_tdev = 12;
        info.pbi_flags = 0;
        assert!(!snapshot(pid, &info).unwrap().owns_foreground());
        info.pbi_flags = PROC_FLAG_INEXIT;
        assert!(snapshot(pid, &info).is_none());
        info.pbi_flags = PROC_FLAG_CONTROLT;
        for status in [libc::SSTOP, libc::SZOMB] {
            info.pbi_status = status;
            assert!(snapshot(pid, &info).is_none());
        }
        info.pbi_status = libc::SRUN;
        assert!(snapshot(pid + 1, &info).is_none());
        info.pbi_uid ^= 1;
        assert!(snapshot(pid, &info).is_none());
    }
}
