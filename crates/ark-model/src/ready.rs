//! The chat models ready to use now, and finding one by the words a person wrote
//! ("opencode deepseek v4" for `opencode:deepseek/deepseek-v4`).

use std::collections::BTreeSet;

use crate::catalog::{is_chat_model, Backend};

/// A chat model that is ready: its spec (`claude:opus`) and the name a person reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadyModel {
    pub id: String,
    pub name: String,
}

/// What [`match_ready`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum ReadyMatch<'a> {
    One(&'a ReadyModel),
    None,
    Several(Vec<&'a ReadyModel>),
}

/// Every ready chat model of `backends`, in catalog order, without repeats.
pub fn ready_chat_models(backends: &[Backend]) -> Vec<ReadyModel> {
    let mut out: Vec<ReadyModel> = Vec::new();
    for backend in backends.iter().filter(|b| b.ready) {
        let named = backend
            .model_options
            .iter()
            .filter(|o| o.chat)
            .map(|o| (o.id.as_str(), o.label.as_str()));
        let bare = backend
            .models
            .iter()
            .filter(|m| is_chat_model(m) && !backend.model_options.iter().any(|o| &o.id == *m))
            .map(|m| (m.as_str(), m.as_str()));
        for (model, label) in named.chain(bare) {
            let id = format!("{}:{model}", backend.provider);
            if !out.iter().any(|r| r.id == id) {
                out.push(ReadyModel {
                    id,
                    name: label.to_string(),
                });
            }
        }
    }
    out
}

/// The words of `text`: lower case, letters and digits, each once, in no order.
pub fn words(text: &str) -> BTreeSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect()
}

/// The ready model `written` names, read the way a person writes it: case, spaces,
/// punctuation and word order do not matter, and the provider word is optional
/// (`deepseek v4`, `OpenCode DeepSeek-V4`). A model whose words are exactly the written ones
/// wins; else the one model that holds all of them. Two candidates are never guessed between.
pub fn match_ready<'a>(written: &str, ready: &'a [ReadyModel]) -> ReadyMatch<'a> {
    let wanted = words(written);
    if wanted.is_empty() {
        return ReadyMatch::None;
    }
    let forms = |m: &ReadyModel| {
        let (provider, model) = m.id.split_once(':').unwrap_or(("", m.id.as_str()));
        let last = model.rsplit('/').next().unwrap_or(model);
        let provider = words(provider);
        // A word that names where the model is served, not the model: `claude`, `openai` in
        // `opencode:openai/gpt-5.1`.
        let mut served = provider.clone();
        if let Some((via, _)) = model.rsplit_once('/') {
            served.extend(words(via).difference(&words(last)).cloned());
        }
        let mut same = Vec::new();
        let mut all = provider.clone();
        for part in [words(model), words(last), words(&m.name)] {
            same.push(part.union(&provider).cloned().collect::<BTreeSet<_>>());
            all.extend(part.iter().cloned());
            same.push(part);
        }
        (same, all, wanted.difference(&served).next().is_some())
    };
    let seen: Vec<_> = ready
        .iter()
        .map(|m| (m, forms(m)))
        .filter(|(_, (_, _, names_a_model))| *names_a_model)
        .collect();
    let exact: Vec<&ReadyModel> = seen
        .iter()
        .filter(|(_, (same, _, _))| same.contains(&wanted))
        .map(|(m, _)| *m)
        .collect();
    let found = if exact.is_empty() {
        seen.iter()
            .filter(|(_, (_, all, _))| wanted.is_subset(all))
            .map(|(m, _)| *m)
            .collect()
    } else {
        exact
    };
    match found.as_slice() {
        [] => ReadyMatch::None,
        [one] => ReadyMatch::One(one),
        _ => ReadyMatch::Several(found),
    }
}

/// A ready model the person's `said` text names with more words than `chosen`: "DeepSeek V4
/// Flash" names `deepseek-v4-flash`, so a choice of `deepseek-v4` is not what they asked for.
pub fn more_specific_named<'a>(
    said: &str,
    chosen: &ReadyModel,
    ready: &'a [ReadyModel],
) -> Option<&'a ReadyModel> {
    let said = words(said);
    let own = |m: &ReadyModel| words(m.id.split_once(':').map_or(m.id.as_str(), |(_, m)| m));
    let chosen = own(chosen);
    ready.iter().find(|m| {
        let named = own(m);
        named.is_subset(&said) && named.is_superset(&chosen) && named != chosen
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Vec<ReadyModel> {
        [
            ("claude:opus", "Claude Opus"),
            ("claude:sonnet", "Claude Sonnet"),
            ("codex:gpt-5.1", "GPT-5.1"),
            ("codex:gpt-5.1-mini", "GPT-5.1 Mini"),
            ("opencode:deepseek/deepseek-v4", "deepseek/deepseek-v4"),
            (
                "opencode:deepseek/deepseek-v4-flash",
                "deepseek/deepseek-v4-flash",
            ),
            ("opencode:openai/gpt-5.1", "openai/gpt-5.1"),
        ]
        .into_iter()
        .map(|(id, name)| ReadyModel {
            id: id.into(),
            name: name.into(),
        })
        .collect()
    }

    fn one(written: &str) -> Option<String> {
        let ready = ready();
        match match_ready(written, &ready) {
            ReadyMatch::One(m) => Some(m.id.clone()),
            _ => None,
        }
    }

    #[test]
    fn a_model_is_found_as_written_in_any_case_order_and_punctuation() {
        for written in [
            "opencode deepseek v4",
            "OpenCode DeepSeek-V4",
            "v4 deepseek opencode",
            "deepseek/deepseek-v4",
            "opencode:deepseek/deepseek-v4",
            "  OPENCODE,  deepseek   V4. ",
        ] {
            assert_eq!(
                one(written).as_deref(),
                Some("opencode:deepseek/deepseek-v4"),
                "{written}"
            );
        }
        assert_eq!(one("claude opus").as_deref(), Some("claude:opus"));
        assert_eq!(one("Opus").as_deref(), Some("claude:opus"));
        assert_eq!(one("claude:sonnet").as_deref(), Some("claude:sonnet"));
    }

    #[test]
    fn an_exact_name_wins_over_a_longer_one_that_holds_it() {
        assert_eq!(one("gpt 5.1 mini").as_deref(), Some("codex:gpt-5.1-mini"));
        assert_eq!(one("codex gpt 5.1").as_deref(), Some("codex:gpt-5.1"));
        assert_eq!(
            one("deepseek v4 flash").as_deref(),
            Some("opencode:deepseek/deepseek-v4-flash")
        );
    }

    #[test]
    fn two_candidates_are_never_guessed_between() {
        let ready = ready();
        for (written, count) in [("gpt 5.1", 2), ("deepseek", 2)] {
            match match_ready(written, &ready) {
                ReadyMatch::Several(many) => assert_eq!(many.len(), count, "{written}"),
                other => panic!("{written}: {other:?}"),
            }
        }
        assert_eq!(match_ready("sonnet opus", &ready), ReadyMatch::None);
    }

    #[test]
    fn a_provider_word_alone_names_no_model() {
        let ready = ready();
        for written in ["openai", "claude", "codex", "opencode openai", "OpenCode"] {
            assert!(
                !matches!(match_ready(written, &ready), ReadyMatch::One(_)),
                "{written}"
            );
        }
        assert_eq!(match_ready("openai", &ready), ReadyMatch::None);
        assert_eq!(
            one("openai gpt 5.1").as_deref(),
            Some("opencode:openai/gpt-5.1")
        );
    }

    #[test]
    fn a_longer_name_in_the_persons_words_beats_the_shorter_choice() {
        let ready = ready();
        let v4 = &ready[4];
        let flash = &ready[5];
        let said = "Build it with OpenCode DeepSeek V4 Flash please";
        assert_eq!(more_specific_named(said, v4, &ready), Some(flash));
        assert_eq!(more_specific_named(said, flash, &ready), None);
        assert_eq!(
            more_specific_named("Build it with DeepSeek V4", v4, &ready),
            None
        );
    }

    #[test]
    fn an_unknown_or_empty_name_matches_nothing() {
        let ready = ready();
        assert_eq!(match_ready("gemini pro", &ready), ReadyMatch::None);
        assert_eq!(match_ready(" ,. ", &ready), ReadyMatch::None);
        assert_eq!(match_ready("opus", &[]), ReadyMatch::None);
    }

    #[test]
    fn only_ready_chat_models_are_listed() {
        let backend = |provider: &str, ready: bool, models: &[&str]| Backend {
            provider: provider.into(),
            label: provider.into(),
            identity: None,
            kind: crate::BackendKind::Local,
            ready,
            detail: String::new(),
            fix: None,
            models: models.iter().map(|m| m.to_string()).collect(),
            model_options: vec![],
            step: None,
            per_use: vec![],
        };
        let listed = ready_chat_models(&[
            backend("ollama", true, &["qwen3:4b", "nomic-embed-text"]),
            backend("codex", false, &["gpt-5"]),
        ]);
        assert_eq!(
            listed,
            vec![ReadyModel {
                id: "ollama:qwen3:4b".into(),
                name: "qwen3:4b".into()
            }]
        );
    }
}
