use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyModifiers};
use crossterm::execute;
use crossterm::style::{Attribute, Color, Print, ResetColor, SetAttribute, SetForegroundColor};
use crossterm::terminal::{
    self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen,
};

#[derive(Debug, Clone)]
pub struct PromptCliArgs {
    pub action: String,
    pub message: String,
    pub user: String,
    pub prompt: String,
    pub echo_on: bool,
    pub notice: String,
    pub out_file: PathBuf,
}

impl PromptCliArgs {
    pub fn prompt_label(&self, lang: neuzot_ui::UiLanguage) -> &str {
        if self.prompt.is_empty() {
            lang.pick("비밀번호", "Password:")
        } else {
            &self.prompt
        }
    }

    pub fn message_label(&self, lang: neuzot_ui::UiLanguage) -> &str {
        if self.message.is_empty() {
            lang.pick(
                "이 작업에는 관리자 권한이 필요합니다.",
                "Administrator privileges are required to perform this action.",
            )
        } else {
            &self.message
        }
    }
}

pub fn parse_prompt_args(args: &[String]) -> Result<PromptCliArgs, String> {
    let mut action = String::new();
    let mut message = String::new();
    let mut user = String::new();
    let mut prompt = String::new();
    let mut echo_on = false;
    let mut notice = String::new();
    let mut out_file: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--action" => {
                i += 1;
                action = args.get(i).ok_or("--action requires value")?.clone();
            }
            "--message" => {
                i += 1;
                message = args.get(i).ok_or("--message requires value")?.clone();
            }
            "--user" => {
                i += 1;
                user = args.get(i).ok_or("--user requires value")?.clone();
            }
            "--prompt" => {
                i += 1;
                prompt = args.get(i).ok_or("--prompt requires value")?.clone();
            }
            "--echo" => echo_on = true,
            "--notice" => {
                i += 1;
                notice = args.get(i).ok_or("--notice requires value")?.clone();
            }
            "--out" => {
                i += 1;
                out_file = Some(PathBuf::from(args.get(i).ok_or("--out requires value")?));
            }
            other => return Err(format!("unknown prompt arg: {other}")),
        }
        i += 1;
    }

    let out_file = out_file.ok_or("--out is required")?;
    Ok(PromptCliArgs {
        action,
        message,
        user,
        prompt,
        echo_on,
        notice,
        out_file,
    })
}

pub fn run_prompt(args: PromptCliArgs) -> io::Result<bool> {
    let mut stdout = io::stdout();
    terminal::enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen, Hide)?;

    let result = prompt_loop(&mut stdout, &args);

    execute!(stdout, Show, LeaveAlternateScreen)?;
    terminal::disable_raw_mode()?;

    match result? {
        Some(secret) => {
            fs::write(&args.out_file, format!("{secret}\n"))?;
            Ok(true)
        }
        None => Ok(false),
    }
}

fn prompt_loop(stdout: &mut io::Stdout, args: &PromptCliArgs) -> io::Result<Option<String>> {
    let mut input = String::new();
    let ice = Color::Rgb { r: 120, g: 190, b: 255 };
    let muted = Color::Rgb { r: 135, g: 150, b: 170 };
    let warn = Color::Rgb { r: 255, g: 130, b: 130 };

    loop {
        let lang = neuzot_ui::UiLanguage::current();
        execute!(stdout, MoveTo(0, 0), Clear(ClearType::All))?;
        execute!(
            stdout,
            MoveTo(2, 1),
            SetForegroundColor(ice),
            SetAttribute(Attribute::Bold),
            Print(lang.pick("[느좃 인증]", "[NEUZOT 0S AUTHENTICATION]")),
            SetAttribute(Attribute::Reset),
            ResetColor,
            MoveTo(2, 3),
            Print(args.message_label(lang)),
            MoveTo(2, 5),
            SetForegroundColor(muted),
            Print(format!("{} {}", lang.pick("사용자", "User   :"), args.user)),
            MoveTo(2, 6),
            Print(format!("{} {}", lang.pick("작업", "Action :"), args.action)),
            ResetColor
        )?;

        let mut y = 8u16;
        if !args.notice.is_empty() {
            execute!(
                stdout,
                MoveTo(2, y),
                SetForegroundColor(warn),
                Print(format!("{} {}", lang.pick("안내", "Notice :"), args.notice)),
                ResetColor
            )?;
            y += 2;
        }

        let display_val = if args.echo_on {
            input.clone()
        } else {
            "•".repeat(input.chars().count())
        };
        execute!(
            stdout,
            MoveTo(2, y),
            SetForegroundColor(ice),
            Print(format!("{} {display_val}_", args.prompt_label(lang))),
            ResetColor,
            MoveTo(2, y + 2),
            SetForegroundColor(muted),
            Print(lang.pick("Enter 인증 | Esc / Ctrl+C 취소", "Enter: authenticate | Esc / Ctrl+C: cancel")),
            ResetColor
        )?;
        stdout.flush()?;

        if let Event::Key(key) = event::read()? {
            let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
            match key.code {
                KeyCode::Esc => return Ok(None),
                KeyCode::Char('c') if ctrl => return Ok(None),
                KeyCode::Enter => return Ok(Some(input)),
                KeyCode::Backspace => {
                    input.pop();
                }
                KeyCode::Char('u') if ctrl => {
                    input.clear();
                }
                KeyCode::Char(c) if !ctrl => {
                    input.push(c);
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use neuzot_ui::UiLanguage;

    #[test]
    fn default_labels_follow_language_and_external_prompts_are_preserved() {
        let mut args = parse_prompt_args(&["--out".into(), "unused".into()]).unwrap();
        assert_eq!(args.prompt_label(UiLanguage::Ko), "비밀번호");
        assert_eq!(args.prompt_label(UiLanguage::En), "Password:");
        assert_ne!(args.message_label(UiLanguage::Ko), args.message_label(UiLanguage::En));
        args.message = "Project · 설정".into();
        args.prompt = "PIN".into();
        for lang in [UiLanguage::Ko, UiLanguage::En] {
            assert_eq!(args.prompt_label(lang), "PIN");
            assert_eq!(args.message_label(lang), args.message);
        }
    }
}
