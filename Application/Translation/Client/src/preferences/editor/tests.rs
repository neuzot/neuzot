use super::*;
use neuzot_llm::parse_agy_models;
use neuzot_translation::document::Phase;

fn provider(id: &str, name: &str) -> Row {
    Row::Provider(Provider {
        id: id.into(),
        name: name.into(),
        installed: true,
    })
}

#[test]
fn provider_rows_are_bound_to_the_setup_and_block_conflicting_edits() {
    let mut state = TranslateState::new(vec![], vec![]);
    state.setup.backend = "agy".into();
    let picker = Picker {
        list: List::Providers,
        setup: state.setup.clone(),
        choices: vec![provider("agy", "AGY"), provider("codex", "Codex")],
        refresh: false,
    };
    assert_eq!(
        picker.labels(UiLanguage::En).collect::<Vec<_>>(),
        ["✓ AGY", "Codex"]
    );
    assert!(picker.selected_provider(0));
    assert!(state.pick(&picker, 0).is_none());
    assert_eq!(
        state.pick(&picker, 1),
        Some(Edit::Backend {
            before: "agy".into(),
            next: "codex".into(),
        })
    );
    state.writes.profile = true;
    assert!(state.pick(&picker, 1).is_none());
    state.writes.profile = false;
    state.writes.backend = true;
    assert!(state.pick(&state.picker(List::Models), 0).is_none());
    state.replace_input("test".into());
    assert!(state.request(None, UiLanguage::En).is_none());
    assert_eq!(state.document.phase(), Phase::Failed);
    state.writes.backend = false;
    state.setup.backend = "claude".into();
    assert!(state.pick(&picker, 1).is_none());
}

#[test]
fn switching_provider_retires_review_and_drains_an_old_catalog_even_after_switching_back() {
    let mut state = TranslateState::new(vec![], vec![]);
    state.setup.backend = "agy".into();
    let original = state.setup.clone();
    let models = parse_agy_models("gemini-neon-low\tNeon (Low)");
    state.catalog = models.clone();
    state.catalog_load = CatalogLoad::Loading;
    let picker = state.picker(List::Models);
    assert!(state.pick(&picker, 1).is_some());
    state.replace_input("test".into());
    let generation = state.request(None, UiLanguage::En).unwrap();
    assert!(state.document.review(generation));
    let next = Setup {
        backend: "codex".into(),
        ..original.clone()
    };
    assert!(state.replace_preferences(next, TranslateMode::Auto));
    assert_eq!(state.document.phase(), Phase::Idle);
    assert_ne!(state.document.generation(), generation);
    assert!(state.pending_draft.is_none());
    assert!(state.pick(&picker, 1).is_none());
    assert!(state.picker(List::Models).refresh);
    assert!(state.replace_preferences(original, TranslateMode::Auto));
    assert!(state.apply_catalog("agy".into(), models.clone()) == CatalogUpdate::Refresh);
    assert!(state.catalog.is_empty());
    state.catalog_load = CatalogLoad::Loading;
    assert!(state.apply_catalog("agy".into(), models) == CatalogUpdate::Ready);
    assert!(!state.picker(List::Models).only_default());
}
