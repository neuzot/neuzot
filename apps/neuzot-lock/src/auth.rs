//! Authentication helpers for the session lock.

use std::ffi::CStr;
use std::io::{self, Write};
use std::process::{Command, Stdio};

/// Returns the name of the user running this process.
pub fn current_username() -> Option<String> {
    // SAFETY: `getuid` has no preconditions and cannot fail.
    let uid = unsafe { libc::getuid() };

    // SAFETY: `getpwuid` returns either a null pointer or a pointer to a valid
    // passwd structure owned by libc. The data remains valid until the next call
    // to a passwd-related function, and we copy everything we need immediately.
    let passwd = unsafe { libc::getpwuid(uid) };
    if passwd.is_null() {
        return None;
    }

    // SAFETY: `passwd` is non-null and points to a valid passwd structure.
    let name = unsafe { (*passwd).pw_name };
    if name.is_null() {
        return None;
    }

    // SAFETY: `name` points to a NUL-terminated string owned by libc.
    let name = unsafe { CStr::from_ptr(name) };
    let name = name.to_str().ok()?;

    if name.is_empty() {
        None
    } else {
        Some(name.to_owned())
    }
}

/// Verifies a password using the setuid `unix_chkpwd` helper.
///
/// The password is written to the helper's stdin followed by a NUL byte. The
/// helper's output is discarded; only its exit status is relevant.
pub fn verify_password(username: &str, password: &str) -> Result<bool, String> {
    let mut last_error = None;

    for path in ["/usr/sbin/unix_chkpwd", "/sbin/unix_chkpwd"] {
        match run_chkpwd(path, username, password) {
            Ok(success) => return Ok(success),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                last_error = Some(err);
            }
            Err(err) => return Err(format!("failed to run {path}: {err}")),
        }
    }

    Err(match last_error {
        Some(err) => format!("unix_chkpwd not found: {err}"),
        None => "unix_chkpwd not found".to_owned(),
    })
}

fn run_chkpwd(path: &str, username: &str, password: &str) -> io::Result<bool> {
    let mut child = Command::new(path)
        .arg(username)
        .arg("nullok")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    if let Some(mut stdin) = child.stdin.take() {
        let mut payload = Vec::with_capacity(password.len() + 1);
        payload.extend_from_slice(password.as_bytes());
        payload.push(0);

        // A broken pipe usually means the helper already decided the password
        // was wrong and exited; the status below still tells us the result.
        let _ = stdin.write_all(&payload);
        let _ = stdin.flush();
    }

    let status = child.wait()?;
    Ok(status.success())
}

#[cfg(test)]
mod tests {
    use super::current_username;

    #[test]
    fn current_username_is_available() {
        let name = current_username().expect("current user should be resolvable");
        assert!(!name.is_empty(), "current user name should not be empty");
    }
}
