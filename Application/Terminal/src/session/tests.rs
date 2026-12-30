use super::{PtySize, native_pty_system, pty_sensitive};

#[test]
fn only_canonical_input_without_echo_is_sensitive() {
    let pair = native_pty_system().openpty(PtySize::default()).unwrap();
    let fd = pair.master.as_raw_fd().unwrap();
    // SAFETY: the PTY remains open and settings is a writable termios.
    let mut settings: libc::termios = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { libc::tcgetattr(fd, &mut settings) }, 0);
    for (flags, expected) in [
        (libc::ICANON | libc::ECHO, false),
        (libc::ICANON, true),
        (0, false),
        (libc::ECHO, false),
    ] {
        settings.c_lflag = (settings.c_lflag & !(libc::ICANON | libc::ECHO)) | flags;
        assert_eq!(unsafe { libc::tcsetattr(fd, libc::TCSANOW, &settings) }, 0);
        assert_eq!(pty_sensitive(Some(fd)), expected, "flags: {flags}");
    }
}

#[test]
fn missing_or_invalid_fd_is_sensitive() {
    assert!(pty_sensitive(None));
    assert!(pty_sensitive(Some(-1)));
}
