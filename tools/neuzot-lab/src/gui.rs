//! Graphical lab stages that run inside a private Xvfb sandbox.

pub fn list() {
    println!("tools/lab run <stage> [more stages...] --goal <goal>");
    println!("Graphical checks (each runs in a fresh sandbox):");
    println!("quick               Wayland and X11 clients, focus and capture");
    println!("drawer-stress       IPC latency, resource lifetime and idle lock");
}

pub fn graphical(stage: &str) -> bool {
    matches!(stage, "quick" | "drawer-stress")
}
