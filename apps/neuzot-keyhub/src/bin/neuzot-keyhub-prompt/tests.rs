use std::{
    io::{Read, Write},
    os::{
        fd::AsFd,
        unix::net::{UnixDatagram, UnixStream},
    },
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

use eframe::egui::{self, Event, FullOutput, ImeEvent, Key, Modifiers, OutputCommand, RawInput};
use neuzot_ui::UiLanguage;
use zeroize::Zeroizing;

use super::{
    ipc::{PeerSession, read_request_line, verify_peer_socket, write_response_line},
    protocol::{
        ItemKind, MAX_ACCOUNT_CHARS, MAX_NAME_CHARS, MAX_REQUEST_BYTES, MAX_SECRET_BYTES,
        MAX_SITE_CHARS, Op, PromptSpec, ProtocolError, Request, Response, ValidationError,
        parse_keep_days, parse_request, validate_add_fields, validate_api_key,
        validate_create_passphrase, validate_paste, validate_personal_secret,
    },
    state::{FocusField, Outcome, PromptForm, PromptState},
    theme::PromptPalette,
    ui::render_prompt_ui,
};

struct Harness {
    ctx: egui::Context,
    state: PromptState,
    palette: PromptPalette,
    lang: UiLanguage,
    paste_requests: Vec<(egui::Id, u64)>,
}

impl Harness {
    fn new(req_json: &str, lang: UiLanguage, is_light: bool) -> Self {
        let mut line = req_json.as_bytes().to_vec();
        if !line.ends_with(b"\n") {
            line.push(b'\n');
        }
        let req = parse_request(&line).expect("valid fixture request");
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let palette = PromptPalette::from_mode(is_light);
        palette.apply(&ctx);
        Self {
            ctx,
            state: PromptState::new(req),
            palette,
            lang,
            paste_requests: Vec::new(),
        }
    }

    fn step(&mut self, events: Vec<Event>) -> FullOutput {
        let mut raw = RawInput {
            focused: self.state.focused,
            events,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(480.0, 480.0),
            )),
            ..Default::default()
        };
        let focused_widget = self.ctx.memory(|m| m.focused());
        let paste_requests = &mut self.paste_requests;
        self.state
            .filter_raw_input(&mut raw, focused_widget, |id, epoch| {
                paste_requests.push((id, epoch));
            });
        let mut out = self.ctx.run_ui(raw, |ui| {
            render_prompt_ui(ui, &mut self.state, &self.palette, self.lang);
        });
        out.textures_delta.clear();
        out
    }

    fn step_with_raw(&mut self, mut raw: RawInput) -> FullOutput {
        if raw.screen_rect.is_none() {
            raw.screen_rect = Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(480.0, 480.0),
            ));
        }
        let focused_widget = self.ctx.memory(|m| m.focused());
        let paste_requests = &mut self.paste_requests;
        self.state
            .filter_raw_input(&mut raw, focused_widget, |id, epoch| {
                paste_requests.push((id, epoch));
            });
        let mut out = self.ctx.run_ui(raw, |ui| {
            render_prompt_ui(ui, &mut self.state, &self.palette, self.lang);
        });
        out.textures_delta.clear();
        out
    }

    fn focused_id(&self) -> Option<egui::Id> {
        self.ctx.memory(|m| m.focused())
    }
}

fn key_event(key: Key, pressed: bool, repeat: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat,
        modifiers,
    }
}

fn assert_no_clipboard_output(out: &FullOutput) {
    for cmd in &out.platform_output.commands {
        assert!(
            !matches!(
                cmd,
                OutputCommand::CopyText(_)
                    | OutputCommand::TextSelectionSettled(_)
                    | OutputCommand::CopyImage(_)
                    | OutputCommand::OpenUrl(_)
            ),
            "unexpected clipboard or external output command emitted"
        );
    }
}

fn assert_accesskit_clean(out: &FullOutput, forbidden_secret: &str) {
    let update = out
        .platform_output
        .accesskit_update
        .as_ref()
        .expect("accesskit update must be produced");
    let mut interactive_count = 0usize;
    for (_id, node) in &update.nodes {
        for field in [
            node.label(),
            node.value(),
            node.description(),
            node.placeholder(),
        ]
        .into_iter()
        .flatten()
        {
            assert!(
                !field.contains(forbidden_secret),
                "secret value leaked into AccessKit node"
            );
        }
        if matches!(
            node.role(),
            egui::accesskit::Role::Button
                | egui::accesskit::Role::TextInput
                | egui::accesskit::Role::PasswordInput
        ) {
            interactive_count += 1;
            let has_name = node.label().is_some_and(|s| !s.trim().is_empty())
                || !node.labelled_by().is_empty();
            assert!(
                has_name,
                "interactive AccessKit node {:?} is missing an accessible name",
                node.role()
            );
        }
    }
    assert!(
        interactive_count > 0,
        "expected interactive AccessKit nodes"
    );
}

#[test]
fn protocol_parses_all_ops_and_rejects_invalid_envelopes() {
    assert_eq!(parse_request(b"").unwrap_err(), ProtocolError::Empty);
    assert_eq!(
        parse_request(br#"{"op":"password","title":"Unlock"}"#).unwrap_err(),
        ProtocolError::MissingNewline
    );
    assert_eq!(
        parse_request(br#"{"op":"unknown","title":"Unlock"}"#.iter().chain(b"\n").copied().collect::<Vec<_>>().as_slice())
            .unwrap_err(),
        ProtocolError::InvalidJson
    );
    // Reject extra unknown field.
    assert_eq!(
        parse_request(b"{\"op\":\"password\",\"title\":\"Unlock\",\"extra\":1}\n").unwrap_err(),
        ProtocolError::InvalidJson
    );
    // Reject value on non-reveal ops.
    assert_eq!(
        parse_request(b"{\"op\":\"password\",\"title\":\"Unlock\",\"value\":\"abc\"}\n")
            .unwrap_err(),
        ProtocolError::InvalidField
    );
    // Reject reveal without value.
    assert_eq!(
        parse_request(b"{\"op\":\"reveal\",\"title\":\"Show\"}\n").unwrap_err(),
        ProtocolError::InvalidField
    );
    // Reject non-empty existing on non-add ops.
    assert_eq!(
        parse_request(b"{\"op\":\"edit\",\"title\":\"Edit\",\"existing\":[[\"a\",\"b\",\"c\"]]}\n")
            .unwrap_err(),
        ProtocolError::InvalidField
    );
    // Reject BiDi/control characters in title.
    assert_eq!(
        parse_request("{\"op\":\"password\",\"title\":\"bad\\u202etitle\"}\n".as_bytes())
            .unwrap_err(),
        ProtocolError::InvalidField
    );
    // Reject > 65536 bytes.
    let mut huge = vec![b' '; MAX_REQUEST_BYTES];
    huge.push(b'\n');
    assert_eq!(parse_request(&huge).unwrap_err(), ProtocolError::TooLarge);

    // Explicit JSON nulls for optional fields are accepted cleanly.
    let req_nulls = parse_request(
        b"{\"op\":\"password\",\"title\":\"Unlock\",\"kind\":null,\"name\":null,\"account\":null,\"site\":null,\"existing\":null,\"value\":null}\n",
    )
    .unwrap();
    assert_eq!(req_nulls.op(), Op::Password);

    // Typed op contract checks.
    let req_pw = parse_request(b"{\"op\":\"password\",\"title\":\"Unlock\"}\n").unwrap();
    assert_eq!(req_pw.op(), Op::Password);
    assert!(matches!(req_pw.spec, PromptSpec::Password));

    let req_edit_pw = parse_request(
        b"{\"op\":\"edit\",\"title\":\"Update\",\"kind\":\"password\",\"name\":\"Mail\",\"site\":\"mail.example\"}\n",
    )
    .unwrap();
    assert!(matches!(req_edit_pw.spec, PromptSpec::EditPassword { .. }));

    let req_edit_tok = parse_request(
        b"{\"op\":\"edit\",\"title\":\"Update\",\"kind\":\"token\",\"name\":\"CI\"}\n",
    )
    .unwrap();
    assert!(matches!(req_edit_tok.spec, PromptSpec::Edit { .. }));

    let req_edit_none =
        parse_request(b"{\"op\":\"edit\",\"title\":\"Update\",\"name\":\"Generic\"}\n").unwrap();
    assert!(matches!(req_edit_none.spec, PromptSpec::Edit { .. }));

    let req_reveal = parse_request(
        b"{\"op\":\"reveal\",\"title\":\"Reveal\",\"kind\":\"password\",\"name\":\"Mail\",\"value\":\" a b \"}\n",
    )
    .unwrap();
    match req_reveal.spec {
        PromptSpec::Reveal { value, .. } => assert_eq!(value.as_str(), " a b "),
        _ => panic!("expected Reveal spec"),
    }
}

#[test]
fn validation_rules_cover_bounds_duplicates_and_keep_days_without_truncation() {
    // Personal secret allows spaces & UTF-8 up to 4096 bytes, rejects NUL/CR/LF.
    assert!(validate_personal_secret(" a b 한글 ").is_ok());
    assert!(validate_personal_secret(&"x".repeat(MAX_SECRET_BYTES)).is_ok());
    assert_eq!(
        validate_personal_secret(&"x".repeat(MAX_SECRET_BYTES + 1)),
        Err(ValidationError::SecretTooLong {
            max: MAX_SECRET_BYTES,
            actual: MAX_SECRET_BYTES + 1,
        })
    );
    assert_eq!(
        validate_personal_secret("a\nb"),
        Err(ValidationError::SecretControlChars)
    );
    assert_eq!(
        validate_personal_secret("a\rb"),
        Err(ValidationError::SecretControlChars)
    );
    assert_eq!(
        validate_personal_secret("a\0b"),
        Err(ValidationError::SecretControlChars)
    );

    assert!(validate_create_passphrase("x", "x").is_ok());
    assert!(validate_create_passphrase("é!", "é!").is_ok());
    assert!(validate_create_passphrase("", "").is_err());
    for value in ["한글네자", "ㄱ", "한", " a", "a b", "a ", "a\tb", "a　b"] {
        assert_eq!(
            validate_create_passphrase(value, value),
            Err(ValidationError::PassphraseCharacters)
        );
    }
    let limit = "a".repeat(MAX_SECRET_BYTES);
    assert!(validate_create_passphrase(&limit, &limit).is_ok());
    let over = limit + "a";
    assert!(validate_create_passphrase(&over, &over).is_err());
    assert_eq!(
        validate_create_passphrase("twelve-bytes", "twelve-byteX"),
        Err(ValidationError::SecretMismatch)
    );

    // API key: 1..=4096 printable ASCII without spaces.
    assert!(validate_api_key("sk-test_1234567890!~").is_ok());
    assert_eq!(
        validate_api_key(" sk-test"),
        Err(ValidationError::ApiKeySpaces)
    );
    assert_eq!(
        validate_api_key("sk-한글"),
        Err(ValidationError::ApiKeyNonPrintableAscii)
    );
    assert_eq!(
        validate_api_key(&"a".repeat(MAX_SECRET_BYTES + 1)),
        Err(ValidationError::SecretTooLong {
            max: MAX_SECRET_BYTES,
            actual: MAX_SECRET_BYTES + 1,
        })
    );

    // Add: 3-tuple duplicate check + exact char limits + untrimmed secret preserved.
    let existing = vec![["GitHub".into(), "han".into(), "github.com".into()]];
    assert_eq!(
        validate_add_fields(" GitHub ", " han ", " github.com ", "pw", &existing),
        Err(ValidationError::DuplicateEntry)
    );
    // Changing only account or only site is NOT a duplicate.
    assert!(validate_add_fields("GitHub", "work", "github.com", "pw", &existing).is_ok());
    assert!(validate_add_fields("GitHub", "han", "ghe.local", "pw", &existing).is_ok());
    assert_eq!(
        validate_add_fields(&"가".repeat(MAX_NAME_CHARS + 1), "", "", "pw", &existing),
        Err(ValidationError::NameTooLong(MAX_NAME_CHARS + 1))
    );
    assert_eq!(
        validate_add_fields(
            "ok",
            &"a".repeat(MAX_ACCOUNT_CHARS + 1),
            "",
            "pw",
            &existing
        ),
        Err(ValidationError::AccountTooLong(MAX_ACCOUNT_CHARS + 1))
    );
    assert_eq!(
        validate_add_fields("ok", "", &"s".repeat(MAX_SITE_CHARS + 1), "pw", &existing),
        Err(ValidationError::SiteTooLong(MAX_SITE_CHARS + 1))
    );

    // Keep-days bounds: 0 (immediate removal) and 1..=365 whole days only.
    assert_eq!(parse_keep_days("0"), Ok(0));
    assert_eq!(parse_keep_days(" 7 "), Ok(7));
    assert_eq!(parse_keep_days("1"), Ok(1));
    assert_eq!(parse_keep_days("365"), Ok(365));
    assert_eq!(parse_keep_days(""), Err(ValidationError::KeepDaysEmpty));
    assert_eq!(parse_keep_days("   "), Err(ValidationError::KeepDaysEmpty));
    assert_eq!(
        parse_keep_days("-1"),
        Err(ValidationError::KeepDaysInvalidFormat)
    );
    assert_eq!(
        parse_keep_days("7.5"),
        Err(ValidationError::KeepDaysInvalidFormat)
    );
    assert_eq!(
        parse_keep_days("7d"),
        Err(ValidationError::KeepDaysInvalidFormat)
    );
    assert_eq!(
        parse_keep_days("366"),
        Err(ValidationError::KeepDaysOutOfRange)
    );
    assert_eq!(
        parse_keep_days("999999"),
        Err(ValidationError::KeepDaysOutOfRange)
    );

    // Paste rejects CR/LF/NUL rather than silently mangling into spaces.
    assert_eq!(
        validate_paste("abc\ndef"),
        Err(ValidationError::PasteControlChars)
    );
    assert_eq!(
        validate_paste("abc\rdef"),
        Err(ValidationError::PasteControlChars)
    );
    assert_eq!(
        validate_paste("abc\0def"),
        Err(ValidationError::PasteControlChars)
    );
}

#[test]
fn wire_responses_and_redacted_debug_match_contract() {
    let secret = "SUPER-SECRET-42";
    let r_val = Response::Value(Zeroizing::new(secret.into()));
    assert_eq!(
        &*r_val.serialize_line().unwrap(),
        b"{\"value\":\"SUPER-SECRET-42\"}\n"
    );
    assert!(!format!("{r_val:?}").contains(secret));

    let r_edit_pw = Response::EditPassword {
        value: Zeroizing::new(secret.into()),
        keep_days: 7,
    };
    assert_eq!(
        &*r_edit_pw.serialize_line().unwrap(),
        b"{\"value\":\"SUPER-SECRET-42\",\"keep_days\":7}\n"
    );
    assert!(!format!("{r_edit_pw:?}").contains(secret));

    let r_edit_pw_zero = Response::EditPassword {
        value: Zeroizing::new(secret.into()),
        keep_days: 0,
    };
    assert_eq!(
        &*r_edit_pw_zero.serialize_line().unwrap(),
        b"{\"value\":\"SUPER-SECRET-42\",\"keep_days\":0}\n"
    );

    let r_add = Response::Add {
        name: "메일".into(),
        account: "han".into(),
        site: "mail.example".into(),
        value: Zeroizing::new(" a b ".into()),
    };
    let add_line = r_add.serialize_line().unwrap();
    assert!(add_line.ends_with(b"\n"));
    let parsed: serde_json::Value = serde_json::from_slice(&add_line).unwrap();
    assert_eq!(
        parsed,
        serde_json::json!({
            "name": "메일",
            "account": "han",
            "site": "mail.example",
            "value": " a b "
        })
    );
    assert!(!format!("{r_add:?}").contains("a b"));

    assert_eq!(
        &*Response::Confirm.serialize_line().unwrap(),
        b"{\"confirmed\":true}\n"
    );
    assert_eq!(&*Response::Reveal.serialize_line().unwrap(), b"{}\n");

    // Request debug redacts value even for Reveal.
    let req: Request = parse_request(
        format!("{{\"op\":\"reveal\",\"title\":\"Show\",\"value\":\"{secret}\"}}\n").as_bytes(),
    )
    .unwrap();
    assert!(!format!("{req:?}").contains(secret));
}

#[test]
fn ipc_reads_without_waiting_for_eof_verifies_peer_and_detects_hangup() {
    // 1. read_request_line returns immediately on LF while peer keeps socket open.
    let (mut parent, mut child) = UnixStream::pair().unwrap();
    parent
        .write_all(b"{\"op\":\"password\",\"title\":\"Unlock\"}\n")
        .unwrap();
    parent.flush().unwrap();
    let line = read_request_line(&mut child).unwrap();
    assert_eq!(&*line, b"{\"op\":\"password\",\"title\":\"Unlock\"}\n");

    // Write response back on the SAME socket while parent stays connected.
    write_response_line(&mut child, b"{\"value\":\"ok\"}\n").unwrap();
    let mut reply = String::new();
    parent.read_to_string(&mut reply).unwrap();
    assert_eq!(reply, "{\"value\":\"ok\"}\n");

    // 2. Rejects oversized line > 65536 bytes without LF.
    let (mut parent2, mut child2) = UnixStream::pair().unwrap();
    let oversized = vec![b'a'; MAX_REQUEST_BYTES + 16];
    let writer = std::thread::spawn(move || {
        let _ = parent2.write_all(&oversized);
    });
    assert!(read_request_line(&mut child2).is_err());
    drop(child2);
    let _ = writer.join();

    // 3. Peer verification: accepts matching AF_UNIX SOCK_STREAM, rejects pipe,
    // datagram socket, and mismatched sibling executable.
    let (_p, c) = UnixStream::pair().unwrap();
    assert!(verify_peer_socket(c.as_fd(), |_| Ok(true)).is_ok());
    assert!(verify_peer_socket(c.as_fd(), |_| Ok(false)).is_err());

    let (dgram_a, _dgram_b) = UnixDatagram::pair().unwrap();
    assert!(verify_peer_socket(dgram_a.as_fd(), |_| Ok(true)).is_err());

    let (pipe_r, _pipe_w) = rustix::pipe::pipe().unwrap();
    assert!(verify_peer_socket(pipe_r.as_fd(), |_| Ok(true)).is_err());

    // Real sibling check rejects a non-neuzot-keyhub peer (no fallback).
    assert!(
        verify_peer_socket(c.as_fd(), |pid| {
            neuzot_shell_common::keyhub::credentials::peer_matches(pid, "neuzot-keyhub")
        })
        .is_err()
    );

    // 4. Parent closing socket triggers HangupWatcher promptly.
    let (parent3, child3) = UnixStream::pair().unwrap();
    let mut session = PeerSession::from_stream(child3);
    let (tx, rx) = mpsc::channel();
    let notified = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&notified);
    session
        .start_watching(move || {
            flag.store(true, Ordering::SeqCst);
            let _ = tx.send(());
        })
        .unwrap();
    drop(parent3);
    rx.recv_timeout(Duration::from_secs(2))
        .expect("hangup watcher must notify promptly on peer close");
    assert!(notified.load(Ordering::SeqCst));
    assert!(session.is_peer_closed());
    assert!(session.send_response(b"{}\n").is_err());
}

#[test]
fn confirm_defaults_to_cancel_and_blocks_enter_and_space_repeats() {
    // Counterexample 1: Immediate Enter on open cancels instead of deleting.
    let mut h = Harness::new(
        r#"{"op":"confirm","title":"항목 삭제","kind":"password","name":"Mail"}"#,
        UiLanguage::Ko,
        false,
    );
    let out = h.step(vec![]);
    assert_no_clipboard_output(&out);
    assert_accesskit_clean(&out, "unused-secret");
    assert!(h.state.outcome.is_none());

    h.step(vec![key_event(Key::Enter, true, false, Modifiers::NONE)]);
    assert!(matches!(h.state.outcome, Some(Outcome::Cancelled)));

    // Counterexample 2: Tab to Delete, then repeated Enter (both repeat:true and
    // held-key consecutive press) MUST NOT confirm.
    let mut h = Harness::new(
        r#"{"op":"confirm","title":"Delete item","name":"Mail"}"#,
        UiLanguage::En,
        true,
    );
    h.step(vec![]); // Focuses Cancel
    h.step(vec![key_event(Key::Tab, true, false, Modifiers::NONE)]);
    h.step(vec![key_event(Key::Tab, false, false, Modifiers::NONE)]);

    // Repeat Enter directly flagged repeat=true -> blocked.
    h.step(vec![key_event(Key::Enter, true, true, Modifiers::NONE)]);
    assert!(
        h.state.outcome.is_none(),
        "repeated Enter must never confirm deletion"
    );

    // Repeat Space directly flagged repeat=true -> blocked.
    h.step(vec![key_event(Key::Space, true, true, Modifiers::NONE)]);
    assert!(
        h.state.outcome.is_none(),
        "repeated Space must never confirm deletion"
    );

    // Held-key repeat simulation (egui-winit sets repeat=false on OS repeats):
    // Enter held down (pressed=true without release) -> second pressed=true on
    // Delete must be caught as repeat and blocked!
    let mut h2 = Harness::new(
        r#"{"op":"confirm","title":"Delete item","name":"Mail"}"#,
        UiLanguage::En,
        false,
    );
    h2.step(vec![]); // Cancel focused
    // Clear focus first, press Enter (sets held_action_keys[Enter] = true),
    // then move focus to Delete and emit a second pressed=true with repeat=false.
    h2.ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    h2.step(vec![key_event(Key::Enter, true, false, Modifiers::NONE)]);
    assert!(h2.state.outcome.is_none());
    // Tab focuses Delete (first focusable widget when nothing is focused).
    h2.step(vec![key_event(Key::Tab, true, false, Modifiers::NONE)]);
    h2.step(vec![key_event(Key::Tab, false, false, Modifiers::NONE)]);
    // Consecutive Enter pressed=true without release -> blocked as held repeat!
    h2.step(vec![key_event(Key::Enter, true, false, Modifiers::NONE)]);
    assert!(
        h2.state.outcome.is_none(),
        "held-key Enter repeat (repeat=false from winit) must not confirm deletion"
    );
    // Same check for Space held down across focus move onto Delete.
    h2.step(vec![key_event(Key::Enter, false, false, Modifiers::NONE)]);
    h2.ctx.memory_mut(|m| {
        if let Some(id) = m.focused() {
            m.surrender_focus(id);
        }
    });
    h2.step(vec![key_event(Key::Space, true, false, Modifiers::NONE)]);
    h2.step(vec![key_event(Key::Tab, true, false, Modifiers::NONE)]);
    h2.step(vec![key_event(Key::Tab, false, false, Modifiers::NONE)]);
    h2.step(vec![key_event(Key::Space, true, false, Modifiers::NONE)]);
    assert!(
        h2.state.outcome.is_none(),
        "held-key Space repeat (repeat=false from winit) must not confirm deletion"
    );

    // Explicit non-repeat Enter after Tab to Delete confirms deletion.
    let mut h3 = Harness::new(
        r#"{"op":"confirm","title":"Delete item","name":"Mail"}"#,
        UiLanguage::En,
        false,
    );
    h3.step(vec![]); // Cancel focused
    h3.step(vec![key_event(Key::Tab, true, false, Modifiers::NONE)]);
    h3.step(vec![key_event(Key::Tab, false, false, Modifiers::NONE)]);
    h3.step(vec![key_event(Key::Enter, true, false, Modifiers::NONE)]);
    match &h3.state.outcome {
        Some(Outcome::Submitted(Response::Confirm)) => {}
        other => panic!("expected explicit Confirm submission, got {other:?}"),
    }
}

#[test]
fn focus_loss_remasks_secrets_without_losing_drafts_or_leaking_accesskit() {
    let secret = "TOP-SECRET-VALUE-9999";
    let mut h = Harness::new(
        r#"{"op":"add","title":"항목 추가","kind":"password","existing":[["Old","a","s"]]}"#,
        UiLanguage::Ko,
        false,
    );
    h.step(vec![]);
    if let PromptForm::Add {
        name,
        account,
        site,
        secret: sec,
        show_secret,
        ..
    } = &mut h.state.form
    {
        *name = "회사 메일".into();
        *account = "han@company.kr".into();
        *site = "mail.company.kr".into();
        sec.as_mut_string().push_str(secret);
        *show_secret = true;
    }

    // Even while show_secret is true and Copy/Cut events fire, neither AccessKit
    // nor clipboard output may contain the secret.
    let out = h.step(vec![
        Event::Copy,
        Event::Cut,
        key_event(Key::C, true, false, Modifiers::CTRL),
        key_event(Key::X, true, false, Modifiers::CTRL),
    ]);
    assert_no_clipboard_output(&out);
    assert_accesskit_clean(&out, secret);
    assert!(h.state.form.is_secret_visible());

    // Losing focus remasks immediately while preserving every draft field.
    h.step(vec![Event::WindowFocused(false)]);
    assert!(!h.state.form.is_secret_visible());
    if let PromptForm::Add {
        name,
        account,
        site,
        secret: sec,
        ..
    } = &h.state.form
    {
        assert_eq!(name, "회사 메일");
        assert_eq!(account, "han@company.kr");
        assert_eq!(site, "mail.company.kr");
        assert_eq!(sec.as_str(), secret);
    } else {
        panic!("expected Add form");
    }

    // Regaining focus keeps secret masked.
    h.step(vec![Event::WindowFocused(true)]);
    assert!(!h.state.form.is_secret_visible());

    // Reveal op: starts hidden, never leaks to AccessKit even when shown, and
    // hides immediately on focus loss.
    let mut hr = Harness::new(
        &format!(
            "{{\"op\":\"reveal\",\"title\":\"비밀값 보기\",\"kind\":\"password\",\"name\":\"Mail\",\"value\":\"{secret}\"}}"
        ),
        UiLanguage::Ko,
        true,
    );
    let out_hidden = hr.step(vec![]);
    assert!(!hr.state.form.is_secret_visible());
    assert_accesskit_clean(&out_hidden, secret);
    assert_no_clipboard_output(&out_hidden);

    if let PromptForm::Reveal { revealed, .. } = &mut hr.state.form {
        *revealed = true;
    }
    let out_shown = hr.step(vec![Event::Copy]);
    assert_accesskit_clean(&out_shown, secret);
    assert_no_clipboard_output(&out_shown);

    hr.step(vec![Event::WindowFocused(false)]);
    assert!(!hr.state.form.is_secret_visible());
}

#[test]
fn korean_ime_tab_shift_tab_and_long_paste_without_truncation() {
    // 1. Korean IME on metadata field + Esc ignored during active preedit.
    let mut h = Harness::new(
        r#"{"op":"add","title":"비밀번호 추가","kind":"password","existing":[]}"#,
        UiLanguage::Ko,
        false,
    );
    h.step(vec![]); // focuses Name
    assert_eq!(h.focused_id(), Some(FocusField::Name.egui_id()));

    let out_ime = h.step(vec![
        Event::Ime(ImeEvent::Preedit {
            text: "ㅎ".into(),
            active_range_chars: None,
        }),
        key_event(Key::Escape, true, false, Modifiers::NONE),
    ]);
    assert!(h.state.ime_composing);
    assert!(
        h.state.outcome.is_none(),
        "Esc during active IME preedit must not cancel the dialog"
    );
    assert_eq!(
        out_ime.platform_output.ime.map(|i| i.purpose),
        Some(egui::IMEPurpose::Normal)
    );

    h.step(vec![Event::Ime(ImeEvent::Commit("한글 이름".into()))]);
    assert!(!h.state.ime_composing);
    if let PromptForm::Add { name, .. } = &h.state.form {
        assert_eq!(name, "한글 이름");
    }

    // Tab forward through Account -> Site -> Secret, then Shift-Tab back to Site.
    h.step(vec![key_event(Key::Tab, true, false, Modifiers::NONE)]);
    assert_eq!(h.focused_id(), Some(FocusField::Account.egui_id()));
    h.step(vec![key_event(Key::Tab, true, false, Modifiers::NONE)]);
    assert_eq!(h.focused_id(), Some(FocusField::Site.egui_id()));
    h.step(vec![key_event(Key::Tab, true, false, Modifiers::NONE)]);
    assert_eq!(h.focused_id(), Some(FocusField::Secret.egui_id()));

    let out_secret = h.step(vec![]);
    assert_eq!(
        out_secret.platform_output.ime.map(|i| i.purpose),
        Some(egui::IMEPurpose::Password)
    );

    // Shift+Tab applies via `id_next_frame` in egui, settling on the next frame.
    h.step(vec![key_event(Key::Tab, true, false, Modifiers::SHIFT)]);
    h.step(vec![key_event(Key::Tab, false, false, Modifiers::SHIFT)]);
    assert_eq!(h.focused_id(), Some(FocusField::Site.egui_id()));
    h.step(vec![key_event(Key::Tab, true, false, Modifiers::SHIFT)]);
    h.step(vec![key_event(Key::Tab, false, false, Modifiers::SHIFT)]);
    assert_eq!(h.focused_id(), Some(FocusField::Account.egui_id()));

    // 2. Long Ctrl+V paste (4096 bytes OK, 4097 bytes NOT silently truncated,
    // newline paste rejected instead of turned into spaces).
    let mut ha = Harness::new(
        r#"{"op":"api","title":"Codex API 키"}"#,
        UiLanguage::Ko,
        false,
    );
    ha.step(vec![]); // focuses PrimaryInput
    ha.step(vec![key_event(Key::V, true, false, Modifiers::CTRL)]);
    assert_eq!(ha.paste_requests.len(), 1);

    // Reject newline paste cleanly without modifying field.
    ha.step(vec![Event::Paste("sk-line1\nsk-line2".into())]);
    assert_eq!(ha.state.error, Some(ValidationError::PasteControlChars));
    if let PromptForm::Api { secret, .. } = &ha.state.form {
        assert!(secret.as_str().is_empty());
    }

    // Paste 4097 bytes -> must NOT truncate to 4096; submit reports exact length error.
    let too_long = "k".repeat(MAX_SECRET_BYTES + 1);
    ha.step(vec![Event::Paste(too_long.clone())]);
    if let PromptForm::Api { secret, .. } = &ha.state.form {
        assert_eq!(secret.as_str().len(), MAX_SECRET_BYTES + 1);
    }
    assert!(!ha.state.submit());
    assert_eq!(
        ha.state.error,
        Some(ValidationError::SecretTooLong {
            max: MAX_SECRET_BYTES,
            actual: MAX_SECRET_BYTES + 1,
        })
    );

    // Paste exact 4096 bytes -> succeeds.
    let mut ha2 = Harness::new(
        r#"{"op":"api","title":"Codex API Key"}"#,
        UiLanguage::En,
        true,
    );
    ha2.step(vec![]);
    let exact = "k".repeat(MAX_SECRET_BYTES);
    ha2.step(vec![Event::Paste(exact.clone())]);
    assert!(ha2.state.submit());
    match &ha2.state.outcome {
        Some(Outcome::Submitted(Response::Value(v))) => assert_eq!(v.as_str(), exact),
        other => panic!("expected 4096-byte API key submission, got {other:?}"),
    }
}

#[test]
fn change_passphrase_keeps_legacy_input_separate_from_new_policy() {
    let request = r#"{"op":"change","title":"Change vault passphrase"}"#;
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        let mut prompt = Harness::new(request, lang, false);
        prompt.step(vec![]);
        assert_eq!(prompt.focused_id(), Some(FocusField::Secret.egui_id()));
        assert!(!prompt.state.submit());
        let PromptForm::Create {
            current: Some(old),
            first,
            confirm,
            ..
        } = &mut prompt.state.form
        else {
            panic!()
        };
        old.as_mut_string().push_str("기존 암호");
        first.as_mut_string().push_str("new");
        confirm.as_mut_string().push_str("no");
        assert!(!prompt.state.submit());
        assert_eq!(prompt.state.error, Some(ValidationError::SecretMismatch));
        let PromptForm::Create { confirm, .. } = &mut prompt.state.form else {
            panic!()
        };
        *confirm.as_mut_string() = "new".into();
        assert!(prompt.state.submit());
        let Some(Outcome::Submitted(response)) = &prompt.state.outcome else {
            panic!()
        };
        assert_eq!(
            &**response.serialize_line().unwrap(),
            "{\"current\":\"기존 암호\",\"value\":\"new\"}\n".as_bytes()
        );
        assert_eq!(format!("{response:?}"), "Response::Change([redacted])");
        let mut cancelled = Harness::new(request, lang, false);
        cancelled.step(vec![]);
        cancelled.step(vec![key_event(Key::Escape, true, false, Modifiers::NONE)]);
        assert!(matches!(cancelled.state.outcome, Some(Outcome::Cancelled)));
    }
}

#[test]
fn password_edit_actions_fit_at_default_and_minimum_sizes() {
    let request = serde_json::json!({
        "op": "edit", "title": "Edit password", "kind": "password",
        "name": "mail".repeat(30), "account": "user".repeat(45), "site": "example.org/".repeat(40)
    })
    .to_string();
    for lang in [UiLanguage::Ko, UiLanguage::En] {
        for (json, save) in [
            (request.as_str(), lang.pick("저장", "Save")),
            (
                r#"{"op":"change","title":"Change vault passphrase"}"#,
                lang.pick("암호 변경", "Change passphrase"),
            ),
        ] {
            let mut prompt = Harness::new(json, lang, false);
            for [w, h] in [prompt.state.form.initial_window_size(), [380.0, 220.0]] {
                let raw = RawInput {
                    focused: true,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(w, h),
                    )),
                    ..Default::default()
                };
                let out = prompt.step_with_raw(raw);
                let tree = out.platform_output.accesskit_update.unwrap();
                for label in [save, lang.pick("취소", "Cancel")] {
                    let (_, button) = tree
                        .nodes
                        .iter()
                        .find(|(_, node)| {
                            node.role() == egui::accesskit::Role::Button
                                && node.label() == Some(label)
                        })
                        .unwrap();
                    let bounds = button.bounds().unwrap();
                    assert!(
                        bounds.y0 >= 0. && bounds.y1 <= f64::from(h) && bounds.x1 <= f64::from(w),
                        "{label}: {bounds:?} in {w}x{h}"
                    );
                }
            }
        }
    }
}

#[test]
fn edit_password_retention_flow_and_token_exclusion() {
    // 1. edit + kind=password defaults to keep_days=7, supports Tab -> KeepDays,
    // custom values (30 and 0), and rejects invalid bounds without truncation.
    let mut hp = Harness::new(
        r#"{"op":"edit","title":"비밀번호 변경","kind":"password","name":"GitHub","account":"han","site":"github.com"}"#,
        UiLanguage::Ko,
        false,
    );
    let out = hp.step(vec![]);
    assert_accesskit_clean(&out, "unused");
    assert_eq!(hp.focused_id(), Some(FocusField::PrimaryInput.egui_id()));
    if let PromptForm::EditPassword {
        keep_days_input, ..
    } = &hp.state.form
    {
        assert_eq!(keep_days_input, "7");
    } else {
        panic!("expected EditPassword form");
    }

    // Paste new password, Tab to KeepDays, enter invalid 366 -> rejected, no truncation, focuses KeepDays.
    hp.step(vec![Event::Paste("new-pass 123".into())]);
    hp.step(vec![key_event(Key::Tab, true, false, Modifiers::NONE)]);
    assert_eq!(hp.focused_id(), Some(FocusField::KeepDays.egui_id()));
    if let PromptForm::EditPassword {
        keep_days_input, ..
    } = &mut hp.state.form
    {
        *keep_days_input = "366".into();
    }
    assert!(!hp.state.submit());
    assert_eq!(hp.state.error, Some(ValidationError::KeepDaysOutOfRange));
    assert_eq!(hp.state.requested_focus, Some(FocusField::KeepDays));
    if let PromptForm::EditPassword {
        secret,
        keep_days_input,
        ..
    } = &hp.state.form
    {
        assert_eq!(secret.as_str(), "new-pass 123");
        assert_eq!(keep_days_input, "366");
    }

    // Set 0 (immediate removal) and submit -> {"value":"new-pass 123","keep_days":0}
    if let PromptForm::EditPassword {
        keep_days_input, ..
    } = &mut hp.state.form
    {
        *keep_days_input = "0".into();
    }
    assert!(hp.state.submit());
    match &hp.state.outcome {
        Some(Outcome::Submitted(resp @ Response::EditPassword { keep_days: 0, .. })) => {
            assert_eq!(
                &*resp.serialize_line().unwrap(),
                b"{\"value\":\"new-pass 123\",\"keep_days\":0}\n"
            );
        }
        other => panic!("expected EditPassword keep_days=0, got {other:?}"),
    }

    // 2. edit + kind=token has NO retention field and omits keep_days from JSON.
    let mut ht = Harness::new(
        r#"{"op":"edit","title":"토큰 변경","kind":"token","name":"CI"}"#,
        UiLanguage::Ko,
        false,
    );
    ht.step(vec![]);
    assert!(matches!(ht.state.form, PromptForm::Edit { .. }));
    ht.step(vec![Event::Paste("tok-xyz".into())]);
    assert!(ht.state.submit());
    match &ht.state.outcome {
        Some(Outcome::Submitted(resp)) => {
            let line = resp.serialize_line().unwrap();
            assert_eq!(&*line, b"{\"value\":\"tok-xyz\"}\n");
        }
        other => panic!("expected Value response without keep_days, got {other:?}"),
    }
}

#[test]
fn esc_window_close_and_stale_paste_handling() {
    // Esc cancels cleanly.
    let mut h = Harness::new(
        r#"{"op":"password","title":"Unlock"}"#,
        UiLanguage::En,
        false,
    );
    h.step(vec![]);
    h.step(vec![key_event(Key::Escape, true, false, Modifiers::NONE)]);
    assert!(matches!(h.state.outcome, Some(Outcome::Cancelled)));

    // Viewport close request cancels cleanly.
    let mut h2 = Harness::new(
        r#"{"op":"password","title":"Unlock"}"#,
        UiLanguage::En,
        false,
    );
    h2.step(vec![]);
    let mut raw = RawInput::default();
    raw.viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .events
        .push(egui::ViewportEvent::Close);
    h2.step_with_raw(raw);
    assert!(matches!(h2.state.outcome, Some(Outcome::Cancelled)));

    // Stale async paste after focus loss is discarded.
    let mut h3 = Harness::new(
        r#"{"op":"password","title":"Unlock"}"#,
        UiLanguage::En,
        false,
    );
    h3.step(vec![]);
    let target = FocusField::PrimaryInput.egui_id();
    let epoch = h3.state.paste_epoch;
    h3.step(vec![Event::WindowFocused(false)]);
    let mut raw = RawInput::default();
    h3.state.inject_validated_paste(
        &mut raw,
        Some(target),
        target,
        epoch,
        Zeroizing::new("late-paste".into()),
    );
    assert!(raw.events.is_empty());

    // Localization check: every ValidationError has non-empty Ko and En messages.
    let all_errors = [
        ValidationError::NameEmpty,
        ValidationError::NameTooLong(129),
        ValidationError::NameInvalidChars,
        ValidationError::AccountTooLong(257),
        ValidationError::AccountInvalidChars,
        ValidationError::SiteTooLong(513),
        ValidationError::SiteInvalidChars,
        ValidationError::DuplicateEntry,
        ValidationError::SecretEmpty,
        ValidationError::PassphraseCharacters,
        ValidationError::SecretTooLong {
            max: 4096,
            actual: 5000,
        },
        ValidationError::SecretControlChars,
        ValidationError::SecretMismatch,
        ValidationError::ApiKeySpaces,
        ValidationError::ApiKeyNonPrintableAscii,
        ValidationError::KeepDaysEmpty,
        ValidationError::KeepDaysInvalidFormat,
        ValidationError::KeepDaysOutOfRange,
        ValidationError::PasteControlChars,
        ValidationError::PasteTooLarge,
        ValidationError::PasteInvalidUtf8,
    ];
    for err in all_errors {
        let ko = err.message(UiLanguage::Ko);
        let en = err.message(UiLanguage::En);
        assert!(!ko.is_empty() && !en.is_empty() && ko != en);
    }

    // ItemKind localization.
    assert_ne!(
        ItemKind::Password.label(UiLanguage::Ko),
        ItemKind::Password.label(UiLanguage::En)
    );
    assert_ne!(
        ItemKind::Token.label(UiLanguage::Ko),
        ItemKind::Token.label(UiLanguage::En)
    );
}
