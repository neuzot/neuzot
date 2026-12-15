//! Launch the actual vault CLI inside the lab's private Wayland desktop.
//! No prompt protocol simulation, user profile, real input device or live bus.
use super::{Process, ipc, output, resize_host, wait, window};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{BufReader, ErrorKind},
    path::Path,
    process::{Command, Stdio},
};

const CLI: &str = "/target/debug/neuzot-keyhub";
const PROMPT: &str = "/target/debug/neuzot-keyhub-prompt";
const WIDTH: u32 = 1280;
const HEIGHT: u32 = 800;
pub(super) const PASS: &str = "PASS keyhub-gui native vault creation cancelled in KO and EN";

#[derive(Clone, Copy)]
enum Locale {
    Ko,
    En,
}

impl Locale {
    fn tag(self) -> &'static str {
        match self {
            Self::Ko => "ko",
            Self::En => "en",
        }
    }

    // The CLI passes the localized vault title to the native toplevel. A
    // blinking caret alone could give two captures different pixel hashes.
    fn matches_title(self, title: &str) -> bool {
        let korean = title.contains("금고");
        let english = title.to_ascii_lowercase().contains("vault");
        match self {
            Self::Ko => korean && !english,
            Self::En => english && !korean,
        }
    }
}

fn focus(id: u64) -> Result<()> {
    wait("client keyboard focus", || {
        let state = ipc(&["status"])?;
        Ok((state["focused_id"] == id && state["client_keyboard_focus"] == true).then_some(()))
    })
}

// Use compositor hit testing, not an app ID or localized title, to identify
// the process under the pointer. A blocking overlay must fail this check.
fn point_at(host: &str, id: u64) -> Result<u64> {
    let expected = id.to_string();
    wait("pointer on mapped client", || {
        let clients = ipc(&["clients"])?;
        let client = clients["clients"]
            .as_array()
            .and_then(|all| all.iter().find(|c| c["id"] == id))
            .context("client disappeared during focus switch")?;
        let coord = |field: &str| client[field].as_i64().context("missing client geometry");
        let (w, h) = (coord("width")?, coord("height")?);
        if w <= 0 || h <= 0 || client["is_visible"] != true {
            return Ok(None);
        }
        let x = coord("x")? + w / 2;
        let y = coord("y")? + h / 3;
        output(Command::new("xdotool").args([
            "mousemove",
            "--window",
            host,
            &x.to_string(),
            &y.to_string(),
        ]))?;
        let target = ipc(&["text-target", "pointer"])?;
        let identity = &target["identity"];
        Ok(identity["pid"]
            .as_u64()
            .filter(|_| identity["window_id"] == expected))
    })
}

fn verify_child(pid: u64, parent: u32) -> Result<()> {
    let proc = Path::new("/proc").join(pid.to_string());
    ensure!(
        fs::read_link(proc.join("exe"))? == Path::new(PROMPT),
        "vault create did not open the sibling native prompt"
    );
    let status = fs::read_to_string(proc.join("status"))?;
    let ppid = status.lines().find_map(|s| s.strip_prefix("PPid:"));
    ensure!(
        ppid.and_then(|s| s.trim().parse::<u32>().ok()) == Some(parent),
        "prompt is not a child of the tested CLI"
    );
    Ok(())
}

fn no_vault(data: &Path) -> Result<()> {
    ensure!(
        data.join("neuzot/keyhub-personal/vault")
            .symlink_metadata()
            .is_err_and(|e| e.kind() == ErrorKind::NotFound),
        "unexpected personal vault in the isolated profile"
    );
    Ok(())
}

fn exercise(socket: &str, host: &str, other: u64, locale: Locale) -> Result<()> {
    let language = locale.tag();
    let home = tempfile::tempdir()?;
    let config = home.path().join(".config");
    let data = home.path().join(".local/share");
    fs::create_dir_all(config.join("rice-shell"))?;
    fs::write(
        config.join("rice-shell/ui.json"),
        serde_json::to_vec(&serde_json::json!({"language": language}))?,
    )?;
    no_vault(&data)?;
    let mut cli = Process(
        Command::new(CLI)
            .args(["vault", "create"])
            .env("HOME", home.path())
            .env("XDG_CONFIG_HOME", &config)
            .env("XDG_DATA_HOME", &data)
            .env("WAYLAND_DISPLAY", socket)
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let prompt = wait("vault create toplevel", || {
        ensure!(
            cli.0.try_wait()?.is_none(),
            "vault create exited before mapping"
        );
        let list = ipc(&["clients"])?;
        let all = list["clients"].as_array().context("missing client list")?;
        ensure!(
            all.len() <= 2,
            "unexpected extra window during vault create"
        );
        Ok(all
            .iter()
            .find(|c| c["id"] != other && c["is_fullscreen"] == false)
            .and_then(|c| c["id"].as_u64()))
    })?;
    focus(prompt)?;
    let pid = point_at(host, prompt)?;
    verify_child(pid, cli.0.id())?;

    // Test the same keyboard seat the user would use. Do not force focus
    // with compositor IPC, which could hide a broken click or an input grab.
    output(Command::new("xdotool").args(["type", "labdummy"]))?;
    point_at(host, other)?;
    output(Command::new("xdotool").args(["click", "1"]))?;
    focus(other)?;
    ensure!(
        point_at(host, prompt)? == pid,
        "prompt was replaced on focus loss"
    );
    output(Command::new("xdotool").args(["click", "1"]))?;
    focus(prompt)?;
    let active = ipc(&["focused"])?;
    ensure!(
        active["id"] == prompt
            && active["title"]
                .as_str()
                .is_some_and(|title| locale.matches_title(title)),
        "expected a localized {language} vault title after focus returned"
    );
    let image = Path::new(&env::var("NEUZOT_SMOKE_DIR")?).join(format!("keyhub-{language}.png"));
    output(
        Command::new("timeout")
            .args(["8", "grim", "-s", "1"])
            .env("WAYLAND_DISPLAY", socket)
            .arg(&image),
    )?;
    ensure!(
        cli.0.try_wait()?.is_none(),
        "vault create exited before Esc"
    );
    output(Command::new("xdotool").args(["key", "Escape"]))?;
    let exit = wait("vault cancellation", || Ok(cli.0.try_wait()?))?;
    ensure!(
        exit.code() == Some(2),
        "unexpected vault cancellation status: {exit}"
    );
    wait("native prompt dismissal", || {
        let list = ipc(&["clients"])?;
        Ok((list["clients"]
            .as_array()
            .is_some_and(|all| all.len() == 1 && all[0]["id"] == other)
            && !Path::new("/proc").join(pid.to_string()).try_exists()?)
        .then_some(()))
    })?;
    focus(other)?;
    no_vault(&data)?;
    println!("{}", marker(language, &frame_hash(&image)?));
    Ok(())
}

pub(super) fn run(socket: &str) -> Result<()> {
    let host = resize_host(WIDTH, HEIGHT)?;
    ipc(&["layout", "tile"])?;
    // Reuse quick's ordinary Wayland reference window only as a focus target.
    let (_peer, other) = window("Lab reference", socket, None)?;
    focus(other)?;
    for locale in [Locale::Ko, Locale::En] {
        exercise(socket, &host, other, locale)
            .with_context(|| format!("keyhub-gui {}", locale.tag()))?;
    }
    Ok(())
}

fn marker(language: &str, hash: &str) -> String {
    format!(
        "PASS keyhub-gui {language} native localized-title focus-switch Esc vault-absent pixels={hash}"
    )
}

fn frame_hash(path: &Path) -> Result<String> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "expected a screenshot file"
    );
    let mut reader = png::Decoder::new(BufReader::new(fs::File::open(path)?)).read_info()?;
    let info = reader.info();
    ensure!(
        (info.width, info.height) == (WIDTH, HEIGHT),
        "wrong screenshot dimensions"
    );
    ensure!(
        matches!(info.color_type, png::ColorType::Rgb | png::ColorType::Rgba)
            && info.bit_depth == png::BitDepth::Eight,
        "unexpected screenshot format"
    );
    let mut pixels = vec![0; reader.output_buffer_size().context("invalid PNG size")?];
    let frame = reader.next_frame(&mut pixels)?;
    reader.finish()?;
    let stride = frame.color_type.samples();
    ensure!(
        pixels.chunks_exact(stride).any(|p| p[..3] != pixels[..3]),
        "blank screenshot"
    );
    Ok(format!("{:x}", Sha256::digest(pixels)))
}

pub(crate) fn evidence(dir: &Path, log: &str) -> bool {
    let Ok(inner) = fs::read_to_string(dir.join("run.log")) else {
        return false;
    };
    let verified = |line: &str| [log, &inner].iter().all(|s| s.lines().any(|l| l == line));
    if !verified(PASS) {
        return false;
    }
    let check = |locale: Locale| {
        let language = locale.tag();
        let hash = frame_hash(&dir.join(format!("keyhub-{language}.png"))).ok()?;
        verified(&marker(language, &hash)).then_some(hash)
    };
    matches!((check(Locale::Ko), check(Locale::En)), (Some(ko), Some(en)) if ko != en)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_title_cannot_pass_for_both_languages() {
        let ko = "개인 금고 암호 만들기";
        let en = "Create vault passphrase";
        assert!(Locale::Ko.matches_title(ko));
        assert!(Locale::En.matches_title(en));
        assert!(!Locale::Ko.matches_title(en));
        assert!(!Locale::En.matches_title(ko));
        for title in ["", "KeyHub", "금고 / Vault"] {
            assert!(!Locale::Ko.matches_title(title));
            assert!(!Locale::En.matches_title(title));
        }
    }

    #[test]
    fn cancellation_requires_absence_of_the_vault_file() -> Result<()> {
        let data = tempfile::tempdir()?;
        let parent = data.path().join("neuzot/keyhub-personal");
        no_vault(data.path())?;
        fs::create_dir_all(&parent)?;
        no_vault(data.path())?;
        fs::write(parent.join("vault"), [])?;
        assert!(no_vault(data.path()).is_err());
        Ok(())
    }

    fn screenshot(path: &Path, color: u8) -> Result<String> {
        let mut pixels = vec![0; (WIDTH * HEIGHT * 3) as usize];
        let half = pixels.len() / 2;
        pixels[half..].fill(color);
        let mut encoder = png::Encoder::new(fs::File::create(path)?, WIDTH, HEIGHT);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_compression(png::Compression::Fastest);
        encoder.write_header()?.write_image_data(&pixels)?;
        Ok(format!("{:x}", Sha256::digest(pixels)))
    }

    #[test]
    fn keyhub_evidence_binds_both_languages_to_their_own_frames() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path().join("neuzot-gui-1");
        fs::create_dir(&dir)?;
        fs::write(dir.join("exit-code"), "0")?;
        let ko = dir.join("keyhub-ko.png");
        let en = dir.join("keyhub-en.png");
        let korean = screenshot(&ko, 64)?;
        let english = screenshot(&en, 192)?;
        let log = |en_hash: &str| {
            format!(
                "{}\n{}\n{PASS}\n",
                marker("ko", &korean),
                marker("en", en_hash)
            )
        };
        let valid = log(&english);
        let accepts = |text: &str| crate::evidence("keyhub-gui", tmp.path(), text);
        assert!(!accepts(&valid)); // missing inner log
        fs::write(dir.join("run.log"), &valid)?;
        assert!(accepts(&valid));
        assert!(!accepts("PASS quick Wayland"));
        assert!(!accepts(&valid.replace(PASS, &format!("not {PASS}"))));
        assert!(!accepts(&valid.replace(" en ", " ko ")));
        fs::remove_file(&en)?;
        assert!(!accepts(&valid));
        fs::write(&en, b"\x89PNG\r\n\x1a\n")?;
        assert!(!accepts(&valid));
        screenshot(&en, 0)?;
        assert!(frame_hash(&en).is_err());
        fs::copy(&ko, &en)?;
        assert!(!accepts(&valid));
        let duplicated = log(&korean);
        fs::write(dir.join("run.log"), &duplicated)?;
        assert!(!accepts(&duplicated));
        Ok(())
    }
}
