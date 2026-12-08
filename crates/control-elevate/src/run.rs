//! Running one elevation: the platform's prompt, then the validated ops.

use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};

use control_core::ops::Op;

/// What happened, in the kit's wording on failure.
pub type Outcome = Result<(), String>;

/// Streams a child's stdout and stderr lines to `log` and waits for it.
pub fn stream(mut cmd: std::process::Command, log: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Result<i32, String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).stdin(Stdio::null());
    cmd.env("LC_ALL", "C");
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let mut readers = Vec::new();
    if let Some(out) = child.stdout.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(l);
            }
        }));
    }
    if let Some(err) = child.stderr.take() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for l in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx.send(l);
            }
        }));
    }
    drop(tx);
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(l) => log(&l),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if cancel.load(Ordering::SeqCst) {
                    let _ = child.kill();
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    for r in readers {
        let _ = r.join();
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    Ok(status.code().unwrap_or(-1))
}

/// Runs the ops under one prompt.
pub fn elevated(ops: &[Op], log: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Outcome {
    for op in ops {
        op.validate().map_err(|e| format!("Refused: {e}"))?;
    }
    imp::elevated(ops, log, cancel)
}

#[cfg(target_os = "linux")]
mod imp {
    use super::*;

    pub fn elevated(ops: &[Op], log: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Outcome {
        let script = crate::compose_script(ops, &crate::resolve).map_err(|e| e.0)?;
        let sh = crate::system_binary(&["/usr/bin/sh", "/bin/sh"]).map_err(|e| e.0)?;
        // Already root (a container, a root session): the same allow-listed script, without a prompt.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            let mut cmd = arcade_link::process::command(&sh);
            cmd.arg("-c").arg(&script);
            return match stream(cmd, log, cancel)? {
                0 => Ok(()),
                n => Err(format!("exited with {n}")),
            };
        }
        let pkexec = crate::system_binary(&["/usr/bin/pkexec", "/bin/pkexec"]).map_err(|e| e.0)?;
        let mut cmd = arcade_link::process::command(&pkexec);
        cmd.arg(&sh).arg("-c").arg(&script);
        log("Waiting for your password…");
        match stream(cmd, log, cancel)? {
            0 => Ok(()),
            126 => Err("You cancelled the password prompt.".into()),
            127 => Err("The password prompt couldn't be shown (no polkit agent is running).".into()),
            n => Err(format!("exited with {n}")),
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    pub fn elevated(ops: &[Op], log: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Outcome {
        let script = crate::compose_script(ops, &crate::resolve).map_err(|e| e.0)?;
        // Already root (a root shell, a CI runner under sudo): the same allow-listed script, without a prompt.
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            let mut cmd = arcade_link::process::command("/bin/sh");
            cmd.arg("-c").arg(&script);
            return match stream(cmd, log, cancel)? {
                0 => Ok(()),
                n => Err(format!("exited with {n}")),
            };
        }
        let osa = format!("do shell script {} with administrator privileges", crate::applescript_string(&script));
        let mut cmd = arcade_link::process::command("/usr/bin/osascript");
        cmd.arg("-e").arg(osa);
        log("Waiting for your password…");
        match stream(cmd, log, cancel)? {
            0 => Ok(()),
            1 => Err("The administrator prompt was cancelled or the command failed.".into()),
            n => Err(format!("exited with {n}")),
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn elevated(ops: &[Op], log: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Outcome {
        use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
        // Already elevated (an administrator shell with UAC off, a CI runner): run them here, no prompt.
        // SAFETY: IsUserAnAdmin has no preconditions.
        if unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() } != 0 {
            for op in ops {
                if op.os() != "windows" {
                    return Err("Refused: not a Windows operation".into());
                }
            }
            return super::run_windows_ops(ops, log, cancel);
        }
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
        use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;

        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dir = std::env::temp_dir().join(format!("arcade-control-elevated-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let plan = dir.join("plan.json");
        let result = dir.join("result.json");
        let _ = std::fs::remove_file(&result);
        std::fs::write(&plan, serde_json::to_vec(ops).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let params = format!("--elevated \"{}\"", plan.display());
        let verb = wide(std::ffi::OsStr::new("runas"));
        let file = wide(exe.as_os_str());
        let par = wide(std::ffi::OsStr::new(&params));
        let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = par.as_ptr();
        info.nShow = SW_HIDE;
        log("Waiting for your permission (User Account Control)…");
        let ok = unsafe { ShellExecuteExW(&mut info) };
        if ok == 0 {
            let _ = std::fs::remove_dir_all(&dir);
            return Err("You declined the User Account Control prompt.".into());
        }
        let mut code: u32 = 1;
        unsafe {
            if WaitForSingleObject(info.hProcess, INFINITE) == WAIT_OBJECT_0 {
                GetExitCodeProcess(info.hProcess, &mut code);
            }
            CloseHandle(info.hProcess);
        }
        if let Ok(text) = std::fs::read_to_string(&result) {
            if let Ok(lines) = serde_json::from_str::<Vec<String>>(&text) {
                for l in lines {
                    log(&l);
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        if code == 0 {
            Ok(())
        } else {
            Err(format!("exited with {code}"))
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod imp {
    use super::*;
    pub fn elevated(_: &[Op], _: &mut dyn FnMut(&str), _: &AtomicBool) -> Outcome {
        Err("Elevation isn't supported on this system".into())
    }
}

/// The Windows elevated side: `arcade-control.exe --elevated <plan.json>`.
/// Validates every op again, runs it, and writes the log next to the plan.
/// Runs validated Windows operations in this (elevated) process.
#[cfg(windows)]
fn run_windows_ops(ops: &[Op], log: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Outcome {
    for op in ops {
        for argv in crate::windows_argv(op, &registry::uninstall_command).map_err(|e| e.0)? {
            log(&format!("» {}", argv.join(" ")));
            let mut cmd = arcade_link::process::command(&argv[0]);
            cmd.args(&argv[1..]);
            let code = stream(cmd, log, cancel)?;
            if code != 0 {
                return Err(format!("{} exited with {code}", argv[0]));
            }
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn serve_elevated(plan: &std::path::Path) -> i32 {
    let mut lines: Vec<String> = Vec::new();
    let code = (|| -> Result<(), String> {
        let ops: Vec<Op> = serde_json::from_slice(&std::fs::read(plan).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        for op in &ops {
            op.validate().map_err(|e| format!("Refused: {e}"))?;
            if op.os() != "windows" {
                return Err("Refused: not a Windows operation".into());
            }
        }
        let never = AtomicBool::new(false);
        run_windows_ops(&ops, &mut |l| lines.push(l.to_string()), &never)
    })();
    if let Err(e) = &code {
        lines.push(e.clone());
    }
    if let Some(dir) = plan.parent() {
        let _ = std::fs::write(dir.join("result.json"), serde_json::to_vec(&lines).unwrap_or_default());
    }
    if code.is_ok() {
        0
    } else {
        1
    }
}

#[cfg(windows)]
mod registry {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::*;

    fn wide(s: &str) -> Vec<u16> {
        std::ffi::OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    fn read(key: &str, value: &str) -> Option<String> {
        let sub = key.split_once('\\')?.1;
        let mut buf = vec![0u16; 4096];
        let mut len = (buf.len() * 2) as u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                wide(sub).as_ptr(),
                wide(value).as_ptr(),
                RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut len,
            )
        };
        if rc != 0 {
            return None;
        }
        let n = (len as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..n]))
    }

    /// The entry's own command, read in the elevated process.
    pub fn uninstall_command(key: &str, quiet: bool) -> Option<String> {
        if quiet {
            if let Some(q) = read(key, "QuietUninstallString") {
                return Some(q);
            }
        }
        read(key, "UninstallString")
    }
}
