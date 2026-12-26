//! Assemble an immutable request before starting a provider. Only an explicit
//! UI action can commit a pending alternative or a transfer of prior material.
use super::SideEffect;
use crate::{
    services::{
        ai_backend::{
            ChatMessage, agy_turns,
            context::{ChatInput, MessageMeta, Reference},
            policy::{self, Selection, Task},
            split_notice,
        },
        ai_materials::Job,
        translate_provider::TranslateRequest,
    },
    state::{
        DomainState, TabId,
        request::{Action, Panel, Purpose},
        translate_state::{TranslateMode, TranslatePolicy, routing},
    },
};

fn gather(d: &mut DomainState, job: Job, effects: &mut Vec<SideEffect>) {
    let lang = d.theme.ui_config.language;
    d.ai.gen_id = d.ai.gen_id.wrapping_add(1);
    let gen_id = d.ai.gen_id;
    d.ai.panel = Some(Panel::new(
        Purpose::Loading(gen_id),
        lang.pick("로컬 자료 확인 중", "Reading local data"),
        "",
        vec![],
    ));
    effects.push(SideEffect::Gather {
        gen_id,
        job: Box::new(job),
    });
}

pub(super) fn chat(d: &mut DomainState, effects: &mut Vec<SideEffect>) {
    let lang = d.theme.ui_config.language;
    d.ai.close_popups();
    d.ai.auth_prompt = None;
    d.ai.error.clear();
    effects.push(SideEffect::Redraw);
    let raw = d.ai.input.text.trim();
    let mut refs = vec![];
    let mut notice = String::new();
    match raw.split_whitespace().next().unwrap_or_default() {
        "/summary" => {
            refs.push(Reference::new(
                lang.pick("작업공간", "Workspace"),
                d.comp.active_workspace.to_string(),
            ));
            let mut add = |label: &str, value: &str| {
                if crate::services::ai_materials::sensitive(value) {
                    notice = lang
                        .pick(
                            "인증 정보로 보이는 항목은 제외했습니다.",
                            "Excluded items that may contain credentials.",
                        )
                        .into();
                } else if !value.trim().is_empty() {
                    refs.push(Reference::new(label, value));
                }
            };
            if let Some(w) = d.comp.windows.iter().find(|w| w.is_focused) {
                add(lang.pick("활성 앱", "Active app"), &w.app_id);
                add(lang.pick("창 제목", "Window title"), &w.title);
            }
            if let Some(item) = &d.ai.selected_item {
                add(lang.pick("선택 항목", "Selected item"), item);
            }
        }
        "/keymap" => {
            let query = raw.trim_start_matches("/keymap").trim().to_owned();
            let rows = crate::cheatsheet::guide_hotkeys(d.kbd.shortcuts.bindings(), lang);
            gather(d, Job::Shortcuts { query, rows }, effects);
            return;
        }
        "/review" if d.ai.attachments.is_empty() => {
            let repos = &d.control.status.git;
            if repos.is_empty() {
                d.ai.error=lang.pick("변경 내용을 검토할 저장소를 찾지 못했습니다. Git diff나 코드를 직접 첨부하세요.","No repository is available. Attach a diff or source file.").into();
            } else {
                let rows = repos
                    .iter()
                    .map(|r| {
                        Reference::new(
                            r.root.display().to_string(),
                            r.branch.clone().unwrap_or_default(),
                        )
                    })
                    .collect();
                d.ai.panel = Some(Panel::new(
                    Purpose::Repos(repos.clone()),
                    lang.pick("검토할 저장소", "Repository to review"),
                    lang.pick(
                        "저장소를 고른 뒤 전송할 변경 사항을 확인하세요.",
                        "Choose a repository, then review the changes to send.",
                    ),
                    rows,
                ));
            }
            return;
        }
        "/improve" => {
            if let Some(component) = d.ai.component.clone() {
                gather(d, Job::Component(component), effects);
                return;
            }
            if d.ai.attachments.is_empty() && raw == "/improve" {
                d.ai.error=lang.pick("Alt+클릭으로 구성 요소를 선택하거나, 코드를 첨부하거나, 개선할 대상을 입력하세요.",
                    "Alt-click a component, attach source or describe what to improve.").into();
                return;
            }
        }
        _ => {}
    }
    prepare_chat(d, refs, notice, None, effects);
}

pub(crate) fn collected(
    d: &mut DomainState,
    gen_id: u64,
    refs: Vec<Reference>,
    notice: String,
    local: Option<String>,
    effects: &mut Vec<SideEffect>,
) {
    if d.drawer.active_tab != TabId::Ai
        || d.ai.gen_id != gen_id
        || !matches!(d.ai.panel.as_ref().map(|p|&p.purpose),Some(Purpose::Loading(id)) if *id==gen_id)
    {
        return;
    }
    d.ai.panel = None;
    effects.push(SideEffect::Redraw);
    if let Some(answer) = local {
        let lang = d.theme.ui_config.language;
        let ai = &mut d.ai;
        let route = Selection::default_for("local", Task::Keymap);
        let label = lang.pick("로컬 단축키", "Local shortcuts").to_string();
        let meta = || {
            Some(Box::new(MessageMeta {
                route: route.clone(),
                files: vec![],
                incomplete: false,
                report: None,
            }))
        };
        ai.messages.push(ChatMessage {
            is_user: true,
            content: ai.input.text.trim().into(),
            model: None,
            meta: meta(),
        });
        ai.messages.push(ChatMessage {
            is_user: false,
            content: answer,
            model: Some(label.clone()),
            meta: meta(),
        });
        ai.conversation_model = Some(label);
        ai.input = rice_input::InputBuffer::new();
        ai.input_scroll = 0.0;
        ai.scroll = 0;
        ai.sync_md_cache();
        if ai.archive_current_session() {
            effects.push(SideEffect::SaveAiSessions);
        }
        effects.push(SideEffect::ResetImeInput);
        return;
    }
    if refs.is_empty() && !notice.is_empty() {
        d.ai.error = notice;
        return;
    }
    prepare_chat(d, refs, notice, None, effects);
}

fn prepare_chat(
    d: &mut DomainState,
    mut refs: Vec<Reference>,
    notice: String,
    history_choice: Option<bool>,
    effects: &mut Vec<SideEffect>,
) {
    let lang = d.theme.ui_config.language;
    let ai = &mut d.ai;
    let raw = ai.input.text.trim();
    let files = ai.attachments.len()
        + match raw.split_whitespace().next() {
            Some("/review") => refs.iter().filter(|r| r.enabled).count(),
            Some("/improve") => refs.iter().skip(1).filter(|r| r.enabled).count(),
            _ => 0,
        };
    let mut task = Task::classify(raw, files);
    if task == Task::Chat
        && ["그럼", "이어서", "그 설계", "follow up", "what about"]
            .iter()
            .any(|q| raw.to_lowercase().starts_with(q))
        && let Some(previous) = ai.messages.last().and_then(|m| m.meta.as_ref())
        && matches!(
            previous.route.task,
            Task::Analysis | Task::Review | Task::Improve
        )
    {
        task = previous.route.task;
    }
    let models = ai.models(&ai.cli_backend);
    let mut reasons = vec![];
    let mut alternative = None;
    let route = match policy::select(&ai.cli_backend, task, &ai.profile, models) {
        Ok(route) => route,
        Err(reason) => {
            let Some(proposal) =
                policy::alternative(&ai.cli_backend, task, &ai.profile, models, reason)
            else {
                ai.error = reason.message(lang).into();
                if ai.cli_backend == "agy" && ai.agy_models.is_empty() {
                    effects.push(SideEffect::LoadAgyModels);
                }
                return;
            };
            reasons.push(reason.message(lang).to_string());
            alternative = Some(proposal.profile);
            proposal.selection
        }
    };
    let input = ChatInput {
        request: raw,
        attachments: &ai.attachments,
        references: &refs,
        history: &ai.messages,
        selection: &route,
        language: lang,
    };
    let prompt = input.compose();
    // Keep excluded history available for preview, but count only the
    // material that would actually be sent.
    let include_history = history_choice.unwrap_or(true);
    let without_history = (!include_history && route.provider == "agy").then(|| {
        ChatInput {
            history: &[],
            ..input
        }
        .compose()
    });
    let turns = without_history
        .as_ref()
        .unwrap_or(&prompt)
        .as_ref()
        .map_or(1, |p| agy_turns(&route.provider, &p.text));
    if turns > 1 {
        reasons.insert(0, split_notice(turns, lang));
    }
    let slash = matches!(
        raw.split_whitespace().next(),
        Some("/summary" | "/review" | "/improve" | "/keymap")
    );
    if history_choice.is_none()
        && !slash
        && turns == 1
        && alternative.is_none()
        && let Ok(p) = &prompt
        && !p.confirm_transfer
        && p.omitted == 0
    {
        dispatch_chat(d, route, p.text.clone(), effects);
        return;
    }
    let references = refs.len();
    let mut history_visible = false;
    if !notice.is_empty() {
        reasons.push(notice.clone());
    }
    match prompt {
        Ok(p) => {
            if include_history && p.confirm_transfer {
                reasons.push(
                    lang.pick(
                        "이전 자료를 다른 제공자나 제조사에 보냅니다. 포함 여부를 확인하세요.",
                        "Check previous material before changing provider or vendor.",
                    )
                    .into(),
                );
            }
            if include_history && p.omitted > 0 {
                reasons.push(format!(
                    "{} {}",
                    lang.pick("예산으로 제외한 문맥", "Omitted to fit budget"),
                    p.omitted
                ));
            }
            if !p.previous.is_empty() {
                history_visible = true;
                let mut prior = Reference::new(
                    format!(
                        "{} · {}",
                        lang.pick(
                            "이전 대화와 첨부 참조",
                            "Prior messages and file references"
                        ),
                        p.previous.len()
                    ),
                    &p.text[p.history_range],
                );
                prior.enabled = include_history;
                refs.push(prior);
            }
        }
        Err(message) if !refs.is_empty() => reasons.push(message.to_string()),
        Err(message) => {
            ai.error = message.into();
            return;
        }
    }
    for f in &ai.attachments {
        refs.push(Reference::new(
            format!("{} · {}", f.label, f.kind.label(lang)),
            f.content.clone(),
        ));
    }
    let to = format!(
        "{} · {} · {}",
        route.provider,
        route.vendor(),
        route.label()
    );
    reasons.insert(0, to);
    ai.panel = Some(Panel::new(
        Purpose::Chat {
            route,
            alternative,
            references,
            history_visible,
            include_history,
            draft: raw.into(),
            notice,
        },
        lang.pick("보낼 자료 확인", "Review before sending"),
        reasons.join("\n"),
        refs,
    ));
}

fn dispatch_chat(
    d: &mut DomainState,
    route: Selection,
    prompt: String,
    effects: &mut Vec<SideEffect>,
) {
    let ai = &mut d.ai;
    ai.close_popups();
    ai.error.clear();
    ai.streaming.clear();
    ai.messages.push(ChatMessage {
        model: None,
        is_user: true,
        content: ai.input.text.trim().into(),
        meta: Some(Box::new(MessageMeta {
            route: route.clone(),
            files: std::mem::take(&mut ai.attachments),
            incomplete: false,
            report: None,
        })),
    });
    ai.input = rice_input::InputBuffer::new();
    ai.input_scroll = 0.0;
    ai.scroll = 0;
    ai.gen_id = ai.gen_id.wrapping_add(1);
    ai.conversation_model = Some(route.label());
    ai.generating = true;
    effects.push(SideEffect::ResetImeInput);
    effects.push(SideEffect::SpawnAiChat {
        gen_id: ai.gen_id,
        prompt,
        selection: route,
        sandbox: ai.sandbox,
    });
}

pub(super) fn translate(
    d: &mut DomainState,
    clean: String,
    override_mode: Option<TranslateMode>,
    effects: &mut Vec<SideEffect>,
) {
    let lang = d.theme.ui_config.language;
    let t = &mut d.translate;
    if t.running {
        effects.push(SideEffect::KillTranslateProcess);
    }
    t.invalidate_request();
    t.error.clear();
    let req = TranslateRequest {
        target_lang: TranslatePolicy::resolve_target(t.force_target, &clean),
        source_text: clean,
        mode: override_mode.unwrap_or(t.force_mode).as_str().into(),
        tone: t.tone.as_str().into(),
        alt_mode: t.alt_mode,
        wiki_mode: false,
        wiki_context: String::new(),
        browser_context: None,
        glossary: t.glossary.clone(),
        cli_backend: t.setup.backend.clone(),
    };
    effects.push(SideEffect::Redraw);
    match routing::prepare(req, &t.setup, d.ai.models(&t.setup.backend)) {
        Ok(plan) if plan.changes.is_empty() => dispatch_translation(d, plan, effects),
        Ok(plan) => {
            let summary = plan.explanation(lang);
            let rows = vec![Reference::new(
                lang.pick("원문", "Source"),
                plan.req.source_text.clone(),
            )];
            d.ai.panel = Some(Panel::new(
                Purpose::Translation(Box::new(plan)),
                lang.pick("번역 설정 확인", "Review translation"),
                summary,
                rows,
            ));
        }
        Err(problem) => {
            t.error = problem.message(lang).into();
            if t.setup.backend == "agy" && d.ai.agy_models.is_empty() {
                effects.push(SideEffect::LoadAgyModels);
            }
        }
    }
}

fn dispatch_translation(d: &mut DomainState, plan: routing::Plan, effects: &mut Vec<SideEffect>) {
    let t = &mut d.translate;
    t.result.clear();
    t.error.clear();
    t.active_mode.clone_from(&plan.req.mode);
    t.target_lang.clone_from(&plan.req.target_lang);
    t.pending_source = Some(plan.req.source_text.clone());
    t.running = true;
    t.selection = Some(plan.selection.clone());
    effects.push(SideEffect::SpawnTranslate {
        gen_id: t.gen_id,
        req: Box::new(plan.req),
        selection: plan.selection,
    });
}

pub(super) fn act(d: &mut DomainState, action: Action, effects: &mut Vec<SideEffect>) {
    let lang = d.theme.ui_config.language;
    effects.push(SideEffect::Redraw);
    let Some(mut panel) = d.ai.panel.take() else {
        match action {
            Action::ChatInfo(i) => {
                if let Some(meta) = d.ai.messages.get(i).and_then(|m| m.meta.as_deref())
                    && let Some(r) = &meta.report
                {
                    d.ai.panel = Some(Panel::new(
                        Purpose::Info,
                        action.label(lang),
                        r.details(&meta.route, lang),
                        vec![],
                    ));
                }
            }
            Action::TranslationInfo => {
                if let Some((route, r)) = &d.translate.last_run {
                    d.ai.panel = Some(Panel::new(
                        Purpose::Info,
                        action.label(lang),
                        r.details(route, lang),
                        vec![],
                    ));
                }
            }
            Action::TranslationModel | Action::TranslationEffort => {
                let setup = &d.translate.setup;
                let models = d.ai.models(&setup.backend);
                if models.is_empty() && setup.backend == "agy" {
                    effects.push(SideEffect::LoadAgyModels);
                }
                let mut rows = vec![];
                let auto = lang.pick("자동", "Auto");
                let prefix = |selected| if selected { "✓ " } else { "" };
                let purpose = if action == Action::TranslationModel {
                    let fixed = setup.profile.model(&setup.backend);
                    rows.push(Reference::new(
                        format!("{}{auto}", prefix(fixed.is_none())),
                        "",
                    ));
                    let mut ids = vec![None];
                    for m in models {
                        rows.push(Reference::new(
                            format!(
                                "{}{}",
                                prefix(fixed.is_some_and(|id| m.contains(id))),
                                m.name
                            ),
                            "",
                        ));
                        ids.push(Some(m.clone()));
                    }
                    Purpose::Model(ids)
                } else {
                    let fixed = setup.profile.effort(&setup.backend);
                    rows.push(Reference::new(
                        format!("{}{auto}", prefix(fixed.is_none())),
                        "",
                    ));
                    let mut levels = vec![None];
                    for (_, e) in d.ai.effort_choices(&setup.backend, &setup.profile) {
                        rows.push(Reference::new(
                            format!("{}{}", prefix(fixed == Some(e)), e.display_name()),
                            "",
                        ));
                        levels.push(Some(e));
                    }
                    Purpose::Effort(levels)
                };
                let description = if !matches!(setup.backend.as_str(), "agy" | "codex") {
                    lang.pick("CLI 기본값을 사용합니다.", "Uses CLI defaults.")
                } else if models.is_empty() {
                    lang.pick(
                        "목록이 비었습니다. 다시 열어 확인하세요.",
                        "No models. Reopen to refresh.",
                    )
                } else {
                    lang.pick("드로어와 팝업에 함께 적용", "Shared by drawer and popup")
                };
                d.ai.panel = Some(Panel::new(
                    purpose,
                    action.label(lang),
                    format!("{} · {description}", setup.recipient()),
                    rows,
                ));
            }
            Action::Retry => {
                if let Some((input, files)) = d.ai.retry.take() {
                    let ai = &mut d.ai;
                    let other = (
                        std::mem::replace(&mut ai.input.text, input),
                        std::mem::replace(&mut ai.attachments, files),
                    );
                    if !other.0.is_empty() || !other.1.is_empty() {
                        ai.retry = Some(other);
                    }
                    ai.input.cursor = ai.input.text.len();
                    ai.input.sel_anchor = None;
                    effects.push(SideEffect::ResetImeInput);
                }
            }
            Action::RetryTranslation => {
                let src = d.translate.input.text.trim().to_owned();
                if !src.is_empty() {
                    // Re-evaluate the current draft and consent. A one-time
                    // exception from a failed run is never a new default.
                    translate(d, src, None, effects);
                }
            }
            _ => {}
        }
        return;
    };
    if matches!(action, Action::Page(_) | Action::Back | Action::View(_)) {
        panel.focus = None;
        panel.visible.clear();
    }
    match action {
        Action::Cancel => return,
        Action::Toggle(i) if panel.can_toggle(i) => {
            if let Some(r) = panel.rows.get_mut(i) {
                r.enabled = !r.enabled;
            }
            if let Purpose::Chat {
                references,
                include_history,
                notice,
                draft,
                route,
                ..
            } = panel.purpose
            {
                if d.ai.input.text.trim() != draft || d.ai.cli_backend != route.provider {
                    return;
                }
                // A large selection may temporarily hide the history row.
                // Only an explicit toggle of that row changes the user's choice.
                let include_history = if i == references {
                    panel.rows[i].enabled
                } else {
                    include_history
                };
                panel.rows.truncate(references);
                prepare_chat(d, panel.rows, notice, Some(include_history), effects);
                if let Some(updated) = &mut d.ai.panel {
                    updated.page = panel.page;
                    updated.focus = panel.focus;
                }
                return;
            }
        }
        Action::View(i) if panel.rows.get(i).is_some() => {
            panel.detail = Some(i);
            panel.offset = 0;
        }
        Action::Back => {
            panel.detail = None;
            panel.offset = 0;
        }
        Action::Page(step) => {
            if panel.detail.is_some() || matches!(panel.purpose, Purpose::Info) {
                panel.offset = panel.offset.saturating_add_signed(step);
            } else {
                panel.page = panel.page.saturating_add_signed(step);
            }
        }
        Action::Pick(i) if panel.can_pick() => {
            match &panel.purpose {
                Purpose::Repos(repos) => {
                    if let Some(repo) = repos.get(i) {
                        gather(d, Job::Review(repo.clone()), effects);
                    }
                }
                Purpose::Model(options) => {
                    if let Some(model) = options.get(i) {
                        let t = &mut d.translate;
                        if model
                            .as_ref()
                            .is_some_and(|m| !d.ai.models(&t.setup.backend).contains(m))
                        {
                            t.error = lang
                                .pick(
                                    "모델 목록이 변경되었습니다. 다시 선택하세요.",
                                    "The model list changed. Choose again.",
                                )
                                .into();
                            return;
                        }
                        t.setup.profile.set_model(&t.setup.backend, model.as_ref());
                        effects.push(SideEffect::SaveTranslationConfig);
                    }
                }
                Purpose::Effort(levels) => {
                    if let Some(effort) = levels.get(i) {
                        let t = &mut d.translate;
                        t.setup.profile.set_effort(&t.setup.backend, *effort);
                        if t.setup.backend == "agy"
                            && let Some(m) =
                                d.ai.agy_models
                                    .iter()
                                    .find(|m| m.contains(&t.setup.profile.agy_id))
                        {
                            t.setup.profile.set_model("agy", Some(m));
                        }
                        effects.push(SideEffect::SaveTranslationConfig);
                    }
                }
                _ => {}
            }
            return;
        }
        Action::Once | Action::Save
            if panel.can_send()
                && panel.detail.is_none()
                && (action == Action::Once || panel.can_save()) =>
        {
            match panel.purpose {
                Purpose::Translation(plan) => {
                    let t = &mut d.translate;
                    if d.drawer.active_tab != TabId::Translate
                        || t.input.text.trim() != plan.req.source_text
                        || t.setup.backend != plan.req.cli_backend
                    {
                        return;
                    }
                    if action == Action::Save {
                        plan.remember(&mut t.setup, &mut t.force_mode);
                        if plan
                            .changes
                            .iter()
                            .any(|change| matches!(change, routing::Change::Auto(_)))
                        {
                            effects.push(SideEffect::SaveConsent);
                        }
                        effects.push(SideEffect::SaveTranslationConfig);
                    }
                    dispatch_translation(d, *plan, effects);
                }
                Purpose::Chat {
                    route,
                    alternative,
                    references,
                    history_visible,
                    include_history,
                    draft,
                    notice,
                } => {
                    let ai = &mut d.ai;
                    if d.drawer.active_tab != TabId::Ai
                        || ai.generating
                        || ai.input.text.trim() != draft
                        || ai.cli_backend != route.provider
                    {
                        return;
                    }
                    let show_past = history_visible && include_history;
                    let files = &panel.rows[references + usize::from(history_visible)..];
                    if files.len() != ai.attachments.len()
                        || files.iter().zip(&ai.attachments).any(|(row, file)| {
                            row.text != file.content
                                || row.label
                                    != format!("{} · {}", file.label, file.kind.label(lang))
                        })
                    {
                        return;
                    }
                    if references > 0
                        && panel.rows[..references].iter().all(|r| !r.enabled)
                        && ai.attachments.is_empty()
                        && matches!(draft.split_whitespace().next(), Some("/review" | "/keymap"))
                    {
                        panel.purpose = Purpose::Chat {
                            route,
                            alternative,
                            references,
                            history_visible,
                            include_history,
                            draft,
                            notice,
                        };
                        panel.summary = lang
                            .pick(
                                "검토할 자료를 하나 이상 선택하세요.",
                                "Select at least one item to review.",
                            )
                            .into();
                        ai.panel = Some(panel);
                        return;
                    }
                    let data = ChatInput {
                        request: &draft,
                        attachments: &ai.attachments,
                        references: &panel.rows[..references],
                        history: if show_past { &ai.messages } else { &[] },
                        selection: &route,
                        language: lang,
                    };
                    let prompt = match data.compose() {
                        Ok(p) => p,
                        Err(e) => {
                            ai.error = e.into();
                            return;
                        }
                    };
                    if show_past && prompt.text[prompt.history_range] != panel.rows[references].text
                    {
                        prepare_chat(
                            d,
                            panel.rows[..references].to_vec(),
                            lang.pick("전송 범위가 바뀌었습니다.", "Context changed.")
                                .into(),
                            Some(true),
                            effects,
                        );
                        return;
                    }
                    if action == Action::Save
                        && let Some(profile) = alternative
                    {
                        ai.profile = profile;
                        effects.push(SideEffect::SaveChatConfig);
                    }
                    dispatch_chat(d, route, prompt.text, effects);
                }
                _ => {}
            }
            return;
        }
        _ => {}
    }
    d.ai.panel = Some(panel);
}

#[cfg(test)]
mod tests;
