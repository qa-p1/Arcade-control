//! Quit (polite) and Force quit (SPEC §4.3). Locked processes are refused by
//! the caller before anything reaches here.

/// Asks the processes' app to close: Hyprland `closewindow` for windows it
/// knows, `SIGTERM` otherwise (Linux); `WM_CLOSE` to their windows, then
/// `taskkill` without /f (Windows); AppleScript `quit` for bundles, `SIGTERM`
/// otherwise (macOS).
pub fn quit(pids: &[u32], bundle_id: Option<&str>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    if let Some(b) = bundle_id.filter(|b| b.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_')) {
        let script = format!("tell application id \"{b}\" to quit");
        let o = arcade_link::process::command("osascript").args(["-e", &script]).output().map_err(|e| e.to_string())?;
        if o.status.success() {
            return Ok(());
        }
    }
    let _ = bundle_id;
    #[cfg(unix)]
    {
        #[cfg(target_os = "linux")]
        if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
            let windows = crate::sample::window_pids();
            for pid in pids.iter().filter(|p| windows.contains(p)) {
                let _ = arcade_link::process::command("hyprctl").args(["dispatch", "closewindow", &format!("pid:{pid}")]).output();
            }
            if pids.iter().any(|p| windows.contains(p)) {
                return Ok(());
            }
        }
        signal(pids, libc::SIGTERM)
    }
    #[cfg(windows)]
    {
        let n = win::close_windows(pids);
        if n == 0 {
            // No window: ask the console/background process the way Task Manager's "End task" first does.
            for pid in pids {
                let _ = arcade_link::process::command("taskkill").args(["/pid", &pid.to_string()]).output();
            }
        }
        Ok(())
    }
}

pub fn force_quit(pids: &[u32]) -> Result<(), String> {
    #[cfg(unix)]
    {
        signal(pids, libc::SIGKILL)
    }
    #[cfg(windows)]
    {
        win::terminate(pids)
    }
}

pub fn alive(pid: u32) -> bool {
    // Exited but not yet reaped by its parent (a zombie) is gone: nothing is left to quit.
    #[cfg(target_os = "linux")]
    if std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| zombie(&s)) {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: signal 0 only checks for existence and permission.
        unsafe { libc::kill(pid as i32, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
    }
    #[cfg(windows)]
    {
        win::alive(pid)
    }
}

/// `/proc/<pid>/stat`'s state field (after the parenthesised name, which may hold spaces) is Z or X.
#[cfg(any(target_os = "linux", test))]
fn zombie(stat: &str) -> bool {
    stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().next()).is_some_and(|st| st == "Z" || st == "X")
}

#[cfg(unix)]
fn signal(pids: &[u32], sig: i32) -> Result<(), String> {
    let mut errs = Vec::new();
    for pid in pids {
        if *pid <= 1 {
            continue;
        }
        // SAFETY: kill(2) with a positive pid only signals that process.
        if unsafe { libc::kill(*pid as i32, sig) } != 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() != Some(libc::ESRCH) {
                errs.push(format!("{pid}: {e}"));
            }
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join("; "))
    }
}

#[cfg(windows)]
pub mod win {
    use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, GW_OWNER, WM_CLOSE};

    unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> i32 {
        // SAFETY: lp is the &mut Vec passed by top_level_windows for the duration of EnumWindows.
        let v = unsafe { &mut *(lp as *mut Vec<(usize, u32)>) };
        unsafe {
            if IsWindowVisible(hwnd) != 0 && GetWindow(hwnd, GW_OWNER).is_null() {
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, &mut pid);
                v.push((hwnd as usize, pid));
            }
        }
        1
    }

    /// Visible, unowned top-level windows and their processes.
    pub fn top_level_windows() -> Vec<(usize, u32)> {
        let mut v: Vec<(usize, u32)> = Vec::new();
        // SAFETY: the callback only runs during this call and only touches `v`.
        unsafe { EnumWindows(Some(collect), &mut v as *mut _ as LPARAM) };
        v
    }

    pub fn close_windows(pids: &[u32]) -> usize {
        let mut n = 0;
        for (h, pid) in top_level_windows() {
            if pids.contains(&pid) {
                // SAFETY: posting WM_CLOSE to a window handle from EnumWindows.
                unsafe { PostMessageW(h as HWND, WM_CLOSE, 0, 0) };
                n += 1;
            }
        }
        n
    }

    pub fn terminate(pids: &[u32]) -> Result<(), String> {
        let mut errs = Vec::new();
        for pid in pids {
            // SAFETY: handle is checked and closed.
            unsafe {
                let h = OpenProcess(PROCESS_TERMINATE, 0, *pid);
                if h.is_null() || TerminateProcess(h, 1) == 0 {
                    errs.push(format!("{pid}: {}", std::io::Error::last_os_error()));
                }
                if !h.is_null() {
                    CloseHandle(h);
                }
            }
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs.join("; "))
        }
    }

    pub fn alive(pid: u32) -> bool {
        // SAFETY: handle is checked and closed.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return false;
            }
            let mut code = 0u32;
            let ok = GetExitCodeProcess(h, &mut code) != 0 && code == STILL_ACTIVE as u32;
            CloseHandle(h);
            ok
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn quit_then_force() {
        let mut child = arcade_link::process::command("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        assert!(alive(pid));
        force_quit(&[pid]).unwrap();
        child.wait().unwrap();
        assert!(!alive(pid));
        let mut child = arcade_link::process::command("sleep").arg("30").spawn().unwrap();
        quit(&[child.id()], None).unwrap();
        assert!(!child.wait().unwrap().success());
    }
}

#[cfg(test)]
mod zombie_tests {
    #[test]
    fn zombies_are_gone() {
        assert!(super::zombie("4242 (arcade live) Z 1 4242 4242 0 -1 4194560"));
        assert!(super::zombie("7 (a) b) X 1"));
        assert!(!super::zombie("4242 (sleep) S 1 4242 4242 0 -1 4194560"));
        assert!(!super::zombie("4242 (Z) R 1"));
    }
}
