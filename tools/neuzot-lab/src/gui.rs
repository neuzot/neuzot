//! Graphical lab stages that run inside a private Xvfb sandbox.

pub fn list() {
    println!("tools/lab run <stage> [more stages...] --goal <goal>");
    println!("Graphical checks (each runs in a fresh sandbox):");
    println!("quick               Wayland and X11 clients, focus and capture");
    println!("extractor-gui       AT-SPI selection, pointer targeting and translation popup");
    println!("session-recovery    Desktop launch and placement across logout and compositor crash");
    println!("desktop-state       Shared desktop snapshots, idle IPC and Store recovery");
    println!("drawer-stress       IPC latency, resource lifetime and idle lock");
    println!("notify-osd          Notification overlay, focus, drawer IPC and recovery");
    println!("native-ime          Private Wayland GTK3 editor and real Fcitx text-input-v3");
    println!("memo-formats        Standalone formats, syntax, formatting and diagram previews");
    println!("memo-markdown       Drawer Markdown editor, preview, images and Hangul input");
    println!("keyhub-gui          Native vault prompt, focus switching and Esc in KO/EN");
}

pub fn graphical(stage: &str) -> bool {
    matches!(
        stage,
        "quick"
            | "extractor-gui"
            | "desktop-state"
            | "native-ime"
            | "memo-markdown"
            | "memo-formats"
            | "drawer-stress"
            | "keyhub-gui"
            | "notify-osd"
            | "session-recovery"
    )
}
