use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::path::PathBuf;
use std::sync::{Arc, atomic::AtomicU32};

use crate::services::ai_backend::AiEvent;
use crate::services::process::{CommandSpec, ProviderEnv, kill_pid, spawn_streaming_command};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranslateRequest {
    pub source_text: String,
    pub mode: String,
    pub target_lang: String,
    pub tone: String,
    pub alt_mode: bool,
    pub wiki_mode: bool,
    pub wiki_context: String,
    pub glossary: Vec<(String, String)>,
    pub cli_backend: String,
}

pub fn detect_target_lang(text: &str) -> &'static str {
    let mut ko_count = 0usize;
    let mut alpha_num_count = 0usize;
    for ch in text.chars() {
        let code = ch as u32;
        if (0xAC00..=0xD7A3).contains(&code) || (0x3130..=0x318F).contains(&code) {
            ko_count += 1;
            alpha_num_count += 1;
        } else if ch.is_ascii_alphanumeric() {
            alpha_num_count += 1;
        }
    }
    if alpha_num_count > 0 && (ko_count as f32 / alpha_num_count as f32) >= 0.25 {
        "en"
    } else {
        "ko"
    }
}

pub fn should_use_deep_translate(text: &str) -> bool {
    let line_count = text.lines().count();
    line_count > 8 || text.contains("```") || text.len() > 600
}

pub fn build_deep_translate_prompt(req: &TranslateRequest) -> String {
    let glossary_block = if req.glossary.is_empty() {
        String::new()
    } else {
        let pairs: Vec<String> = req
            .glossary
            .iter()
            .map(|(src, dst)| format!("- {src} => {dst}"))
            .collect();
        format!(
            "\n\nGlossary (use these exact translations when the terms appear):\n{}",
            pairs.join("\n")
        )
    };

    if req.wiki_mode {
        let tone_hint = match req.tone.as_str() {
            "formal" => "격식 있고 명확한 백과사전 문체로 설명하라.",
            "tech" => "시스템·소프트웨어 공학 관점의 정확한 기술 용어와 아키텍처 맥락을 강조하라.",
            "casual" => "쉽고 직관적인 구어체를 섞어 빠르게 이해되도록 설명하라.",
            _ => "핵심만 간결하고 명료한 한국어로 설명하라.",
        };
        let extra = if req.alt_mode {
            "\n- 마지막 줄에 관련 개념/연관 키워드 3가지를 `연관: A · B · C` 형식으로 덧붙여라."
        } else {
            ""
        };
        let ctx_block = if req.wiki_context.trim().is_empty() {
            String::new()
        } else {
            format!(
                "\n- [중점 문맥·분야: {}] 반드시 이 분야와 문맥 관점에 맞춰 풀이와 예시를 제공하라.",
                req.wiki_context.trim()
            )
        };
        let wiki_instruction = format!(
            "너는 데스크톱 미니 팝업에 결과를 표시하는 초고속 한국어 지식 백과(Wiki) 어시스턴트다. {tone_hint}\n\
            아래 입력을 단순 직역하지 말고 유형에 맞게 즉석 해설 카드로 정리하라:\n\
            1) 약어·축약어·CLI 명령어·플래그: 원래 풀네임(Full Name)과 어원, 설계 의도 및 실전 용도를 설명하라.\n\
            2) 전문 용어·개념·프로토콜·심볼: 한 줄 핵심 정의 → 동작 원리/배경 → 실무 쓰임새 순서로 정리하라.\n\
            3) 일반 외국어 문장/구절: 자연스러운 한국어 뜻풀이와 핵심 어휘·뉘앙스 포인트를 덧붙여라.\n\
            출력 규칙:\n\
            - 인사말·서론·마크다운 헤더(###)나 굵은 기호(**) 없이 깔끔한 평문 한국어로 2~5줄 이내로 요약하라.\n\
            - 항목 구분이 필요하면 `• ` 기호만 간결하게 사용하라.{ctx_block}{extra}"
        );
        return format!(
            "{wiki_instruction}{glossary_block}\n\n입력:\n{}",
            req.source_text
        );
    }

    let tone_hint_en = match req.tone.as_str() {
        "formal" => "Use a polite, formal business tone.",
        "tech" => "Use precise software engineering and technical terminology.",
        "casual" => "Keep it concise and conversational.",
        _ => "Use clear, natural phrasing.",
    };
    let tone_hint_ko = match req.tone.as_str() {
        "formal" => "정중하고 격식 있는 비즈니스 문체로 작성하라.",
        "tech" => "소프트웨어 공학 및 기술 문서에 맞는 정확한 용어를 사용하라.",
        "casual" => "간결하고 자연스러운 구어체로 작성하라.",
        _ => "명확하고 자연스러운 한국어로 작성하라.",
    };
    let alt_suffix_en = if req.alt_mode {
        " Provide 3 distinct alternative translations (1: natural, 2: formal, 3: concise), formatted strictly as:\n1. ...\n2. ...\n3. ..."
    } else {
        " Output only the translation."
    };
    let alt_suffix_ko = if req.alt_mode {
        " 서로 다른 뉘앙스의 대안 번역 3가지(1: 자연스러운 표현, 2: 격식체, 3: 간결한 표현)를 아래 형식으로만 출력하라:\n1. ...\n2. ...\n3. ..."
    } else {
        " 번역 결과만 출력하라."
    };
    let instruction = match req.target_lang.as_str() {
        "en" => format!(
            "Translate the following text into English. {tone_hint_en} Preserve all code blocks, identifiers, and formatting.{alt_suffix_en}"
        ),
        "ja" => format!(
            "Translate the following text into natural Japanese. {tone_hint_en} Preserve all code blocks, identifiers, and formatting.{alt_suffix_en}"
        ),
        _ => format!(
            "다음 텍스트를 한국어로 번역하라. {tone_hint_ko} 코드 블록, 변수명, 에러 심볼은 원형을 유지하라.{alt_suffix_ko}"
        ),
    };
    format!("{instruction}{glossary_block}\n\n{}", req.source_text)
}

/// Strategy trait for pluggable translation providers.
pub trait TranslateProvider: Send + Sync {
    fn id(&self) -> &'static str;
    fn build_command(
        &self,
        req: &TranslateRequest,
        env: &ProviderEnv,
    ) -> Result<CommandSpec, String>;
}

pub struct GoogleTranslateProvider;

impl TranslateProvider for GoogleTranslateProvider {
    fn id(&self) -> &'static str {
        "google"
    }

    fn build_command(
        &self,
        req: &TranslateRequest,
        _env: &ProviderEnv,
    ) -> Result<CommandSpec, String> {
        Ok(CommandSpec {
            program: PathBuf::from("stdbuf"),
            args: vec![
                "-oL".into(),
                "-eL".into(),
                "trans".into(),
                "-b".into(),
                format!(":{}", req.target_lang),
                req.source_text.clone(),
            ],
            cwd: None,
            env: Vec::new(),
        })
    }
}

pub struct PapagoTranslateProvider;

impl TranslateProvider for PapagoTranslateProvider {
    fn id(&self) -> &'static str {
        "papago"
    }

    fn build_command(
        &self,
        req: &TranslateRequest,
        env: &ProviderEnv,
    ) -> Result<CommandSpec, String> {
        let Some(ref node_bin) = env.node_bin else {
            return Err("node binary not found".to_string());
        };
        let honorific_flag = if req.tone == "formal" { "1" } else { "0" };
        Ok(CommandSpec {
            program: node_bin.clone(),
            args: vec![
                "./translate.js".into(),
                req.target_lang.clone(),
                honorific_flag.into(),
                req.source_text.clone(),
            ],
            cwd: Some(env.papago_dir.clone()),
            env: Vec::new(),
        })
    }
}

pub struct AgyTranslateProvider;

impl TranslateProvider for AgyTranslateProvider {
    fn id(&self) -> &'static str {
        "agy"
    }

    fn build_command(
        &self,
        req: &TranslateRequest,
        env: &ProviderEnv,
    ) -> Result<CommandSpec, String> {
        let deep_prompt = build_deep_translate_prompt(req);
        crate::services::ai_backend::AiBackendRegistry::default_registry()
            .resolve(self.id())
            .build_chat_command(&deep_prompt, None, env)
    }
}

pub struct GeminiTranslateProvider;

impl TranslateProvider for GeminiTranslateProvider {
    fn id(&self) -> &'static str {
        "gemini"
    }

    fn build_command(
        &self,
        req: &TranslateRequest,
        env: &ProviderEnv,
    ) -> Result<CommandSpec, String> {
        let deep_prompt = build_deep_translate_prompt(req);
        crate::services::ai_backend::AiBackendRegistry::default_registry()
            .resolve(self.id())
            .build_chat_command(&deep_prompt, None, env)
    }
}

pub struct TranslateProviderRegistry {
    providers: Vec<Box<dyn TranslateProvider>>,
}

impl TranslateProviderRegistry {
    pub fn default_registry() -> Self {
        Self {
            providers: vec![
                Box::new(GoogleTranslateProvider),
                Box::new(PapagoTranslateProvider),
                Box::new(AgyTranslateProvider),
                Box::new(GeminiTranslateProvider),
            ],
        }
    }

    pub fn resolve(
        &self,
        mode: &str,
        cli_backend: &str,
        has_trans: bool,
    ) -> &dyn TranslateProvider {
        let target_id = match mode {
            "papago" => "papago",
            "fast" if has_trans => "google",
            _ if cli_backend == "agy" => "agy",
            _ => "gemini",
        };
        self.providers
            .iter()
            .find(|p| p.id() == target_id)
            .unwrap_or(&self.providers[self.providers.len() - 1])
            .as_ref()
    }
}

pub fn spawn_translate(
    gen_id: u64,
    req: TranslateRequest,
    pid_slot: Arc<AtomicU32>,
    tx: Sender<AiEvent>,
) {
    kill_pid(&pid_slot);

    let env = ProviderEnv::from_system();
    let registry = TranslateProviderRegistry::default_registry();
    let provider = registry.resolve(&req.mode, &req.cli_backend, env.has_trans);

    let spec = match provider.build_command(&req, &env) {
        Ok(s) => s,
        Err(e) => {
            let _ = tx.send(AiEvent::TranslateDone {
                gen_id,
                ok: false,
                err: Some(e),
            });
            return;
        }
    };

    let tx_chunk = tx.clone();
    spawn_streaming_command(
        spec,
        env.secrets_path,
        "Translate",
        pid_slot,
        move |text| {
            let _ = tx_chunk.send(AiEvent::TranslateChunk { gen_id, text });
        },
        move |ok, err| {
            let _ = tx.send(AiEvent::TranslateDone { gen_id, ok, err });
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_env(has_trans: bool, node_bin: Option<PathBuf>) -> ProviderEnv {
        ProviderEnv {
            secrets_path: None,
            agy_home: PathBuf::from("/tmp/agy-home"),
            agy_model: "m1".into(),
            papago_dir: PathBuf::from("/tmp/papago"),
            node_bin,
            has_trans,
        }
    }

    #[test]
    fn provider_registry_routes_and_handles_missing_node() {
        let reg = TranslateProviderRegistry::default_registry();
        assert_eq!(reg.resolve("fast", "gemini", true).id(), "google");
        assert_eq!(reg.resolve("fast", "agy", false).id(), "agy");
        assert_eq!(reg.resolve("papago", "gemini", true).id(), "papago");
        assert_eq!(reg.resolve("deep", "gemini", true).id(), "gemini");

        let req = TranslateRequest {
            source_text: "hello".into(),
            mode: "papago".into(),
            target_lang: "ko".into(),
            tone: "formal".into(),
            alt_mode: false,
            wiki_mode: false,
            wiki_context: String::new(),
            glossary: vec![],
            cli_backend: "gemini".into(),
        };
        let p = reg.resolve("papago", "gemini", true);
        assert!(p.build_command(&req, &test_env(true, None)).is_err());
        let ok_spec = p
            .build_command(&req, &test_env(true, Some(PathBuf::from("/usr/bin/node"))))
            .unwrap();
        assert_eq!(ok_spec.args, vec!["./translate.js", "ko", "1", "hello"]);
        assert_eq!(ok_spec.cwd, Some(PathBuf::from("/tmp/papago")));
    }

    #[test]
    fn deep_prompt_includes_glossary_and_alt_instructions() {
        let req = TranslateRequest {
            source_text: "Open drawer".into(),
            mode: "deep".into(),
            target_lang: "ko".into(),
            tone: "tech".into(),
            alt_mode: true,
            wiki_mode: false,
            wiki_context: String::new(),
            glossary: vec![("drawer".into(), "드로어".into())],
            cli_backend: "gemini".into(),
        };
        let prompt = build_deep_translate_prompt(&req);
        assert!(prompt.contains("기술 문서"));
        assert!(prompt.contains("대안 번역 3가지"));
        assert!(prompt.contains("- drawer => 드로어"));
        assert!(prompt.ends_with("Open drawer"));
    }

    #[test]
    fn popup_wiki_prompt_explains_acronyms_and_concepts() {
        let req = TranslateRequest {
            source_text: "DMA-BUF".into(),
            mode: "deep".into(),
            target_lang: "ko".into(),
            tone: "tech".into(),
            alt_mode: true,
            wiki_mode: true,
            wiki_context: "Wayland, Linux 커널".into(),
            glossary: vec![],
            cli_backend: "agy".into(),
        };
        let prompt = build_deep_translate_prompt(&req);
        assert!(prompt.contains("지식 백과(Wiki)"));
        assert!(prompt.contains("풀네임(Full Name)"));
        assert!(prompt.contains("[중점 문맥·분야: Wayland, Linux 커널]"));
        assert!(prompt.contains("연관: A · B · C"));
        assert!(prompt.ends_with("DMA-BUF"));
    }

    #[test]
    fn detect_target_lang_switches_ko_and_en() {
        assert_eq!(detect_target_lang("안녕하세요 테스트"), "en");
        assert_eq!(detect_target_lang("Hello world"), "ko");
    }
}
