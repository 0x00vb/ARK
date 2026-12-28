use ark_core::ProjectId;
use ark_runtime::learn::{self, Signal, Stored};
use ark_runtime::{memory, Engine};
use ark_tools::Registry;
use serde_json::json;

fn said(text: &str) -> Signal {
    Signal::Said {
        chat: "c1".into(),
        turn: "t-1".into(),
        text: text.into(),
    }
}

fn open() -> (tempfile::TempDir, Engine, ProjectId) {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::open_with(dir.path(), Registry::new()).unwrap();
    let project = engine.create_project("one", "").unwrap().id;
    (dir, engine, project)
}

#[test]
fn a_signal_is_kept_in_the_scope_of_its_agent_and_only_said_carries_text() {
    let (_dir, engine, project) = open();
    let other = engine.create_project("other", "").unwrap().id;
    let all = [
        said("I prefer reports in Spanish."),
        Signal::Stopped { task: "t-1".into() },
        Signal::ModelChanged {
            chat: "c1".into(),
            to: "ollama:a:1b".into(),
        },
        Signal::Denied {
            task: "t-1".into(),
            class: "process.start".into(),
        },
        Signal::Undone {
            path: "notes.md".into(),
        },
    ];
    for signal in all {
        learn::record(&engine.store, &project, signal).unwrap();
    }
    let kept = learn::signals(&engine.store, &project).unwrap();
    assert_eq!(kept.len(), 5);
    assert!(learn::signals(&engine.store, &other).unwrap().is_empty());
    let with_text: Vec<_> = kept
        .iter()
        .filter(|s| {
            serde_json::to_string(&s.signal)
                .unwrap()
                .contains("\"text\"")
        })
        .collect();
    assert_eq!(with_text.len(), 1, "only Said carries text");
    assert!(matches!(with_text[0].signal, Signal::Said { .. }));
    assert!(kept.iter().all(|s| s.reflected.is_none()));
}

#[test]
fn said_text_with_a_secret_is_dropped_and_other_text_is_kept() {
    let (_dir, engine, project) = open();
    for text in [
        "From now on my password is hunter2.",
        "Remember my API key is in the vault.",
        "I prefer to log in with a one-time code.",
        "Remember I set TOKEN=abc123 for the tests.",
        "Remember the db is postgres://user:pw@host/db.",
        "Remember my key is sk-ant-api03-abcdefghijklmnopqrstuvwxyz.",
    ] {
        assert!(
            memory::secret_text(text) || ark_runtime::scrub_text(text) != text,
            "{text}"
        );
        learn::record(&engine.store, &project, said(text)).unwrap();
    }
    assert!(learn::signals(&engine.store, &project).unwrap().is_empty());
    learn::record(
        &engine.store,
        &project,
        said("I prefer reports in Spanish."),
    )
    .unwrap();
    assert_eq!(learn::signals(&engine.store, &project).unwrap().len(), 1);
}

#[test]
fn secret_text_matches_the_words_and_phrases_of_a_secret_only() {
    for text in [
        "my PASSWORD is x",
        "the api key",
        "recovery phrase",
        "Contraseña nueva",
    ] {
        assert!(memory::secret_text(text), "{text}");
    }
    for text in [
        "I prefer reports in Spanish.",
        "Write dates as YYYY-MM-DD",
        "monkey business",
    ] {
        assert!(!memory::secret_text(text), "{text}");
    }
}

#[test]
fn signals_are_pruned_by_age_by_read_and_to_two_hundred() {
    let (_dir, engine, project) = open();
    let day = 86_400_000;
    let now = ark_os::time::now_ms();
    let put = |id: &str, at: u64, reflected: Option<u64>| {
        let stored = Stored {
            id: id.into(),
            signal: Signal::Stopped { task: id.into() },
            at,
            reflected,
        };
        engine
            .store
            .put_record(
                learn::KIND,
                id,
                project.as_str(),
                &serde_json::to_value(stored).unwrap(),
            )
            .unwrap();
    };
    put("older-than-30-days", now - 31 * day, None);
    put("read-15-days-ago", now - 20 * day, Some(now - 15 * day));
    put("read-13-days-ago", now - 20 * day, Some(now - 13 * day));
    put("unread-29-days", now - 29 * day, None);
    learn::record(
        &engine.store,
        &project,
        Signal::Stopped { task: "new".into() },
    )
    .unwrap();
    let ids: Vec<String> = learn::signals(&engine.store, &project)
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(ids.len(), 3, "{ids:?}");
    assert!(ids.contains(&"read-13-days-ago".to_string()));
    assert!(ids.contains(&"unread-29-days".to_string()));

    for n in 0..learn::KEPT + 20 {
        learn::record(
            &engine.store,
            &project,
            Signal::Stopped {
                task: format!("t-{n}"),
            },
        )
        .unwrap();
    }
    let kept = learn::signals(&engine.store, &project).unwrap();
    assert_eq!(kept.len(), learn::KEPT);
    let newest = kept.last().unwrap();
    assert_eq!(
        serde_json::to_value(&newest.signal).unwrap()["task"],
        json!(format!("t-{}", learn::KEPT + 19)),
        "the oldest go first"
    );
}

#[test]
fn a_model_spec_that_holds_a_key_or_is_very_long_is_not_kept() {
    let (_dir, engine, project) = open();
    let changed = |to: &str| Signal::ModelChanged {
        chat: "c1".into(),
        to: to.into(),
    };
    for spec in [
        "custom:sk-ant-api03-abcdefghijklmnop",
        &format!("custom:{}", "m".repeat(300)),
    ] {
        learn::record(&engine.store, &project, changed(spec)).unwrap();
    }
    assert!(learn::signals(&engine.store, &project).unwrap().is_empty());
    learn::record(&engine.store, &project, changed("ollama:a:1b")).unwrap();
    assert_eq!(learn::signals(&engine.store, &project).unwrap().len(), 1);
}
