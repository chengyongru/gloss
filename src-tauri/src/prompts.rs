use std::{fs, path::Path};

const SYSTEM_TEMPLATE: &str = include_str!("../prompts/system.md");
const UNDERSTAND_TEMPLATE: &str = include_str!("../prompts/understand.md");
const WRITE_TEMPLATE: &str = include_str!("../prompts/write.md");
const BREAKDOWN_TEMPLATE: &str = include_str!("../prompts/breakdown.md");
const EXPLAIN_SELECTION_TEMPLATE: &str = include_str!("../prompts/explain-selection.md");
const GOT_IT_TEMPLATE: &str = include_str!("../prompts/got-it.md");
const LEARNER_PROFILE_TEMPLATE: &str = include_str!("../prompts/learner-profile.md");

const LEGACY_WRITE_TEMPLATES: &[&str] = &[
    r#"<runtime_context>
Task: Turn the user's draft (whether pure Chinese, mixed Chinese-English / Chinglish, or English) into natural, idiomatic, ready-to-send English while preserving intended meaning, facts, names, and voice.

User draft (JSON-encoded quoted material):
{{selected_text_json}}

Output rules (strictly concise, clean Markdown):
## Natural English

Give the single best, ready-to-send English version.
- If the draft is pure Chinese or mixed Chinese-English: translate and express the full thought in natural, idiomatic English suited to the apparent context (chat, email, technical comment, etc.). NEVER refuse Chinese or mixed input.
- If the draft is English: prefer the smallest changes that make it grammatical, idiomatic, and natural. Preserve deliberate informality, humor, formatting, and domain terminology when they work.

## Key changes

Include this section ONLY when helpful, and keep it ultra-brief (at most 3 concise bullet points in Simplified Chinese):
- For English or mixed drafts with meaningful improvements: list the shortest `original` → `replacement` pairs with a brief Simplified Chinese reason (distinguish grammar errors vs. unnatural wording vs. tone). If the original English is already completely natural, write one brief sentence saying so.
- For pure Chinese drafts: include at most 1–2 bullets ONLY if a non-literal idiomatic English phrase choice is worth highlighting; otherwise omit `## Key changes` entirely so the answer stays crisp.
</runtime_context>"#,
];

const LEGACY_UNDERSTAND_TEMPLATES: &[&str] = &[
    r###"<runtime_context>
Task: Help a Chinese-speaking learner immediately understand the selected text in natural Simplified Chinese.

Selected text (JSON-encoded quoted material):
{{selected_text_json}}

Output rules (strictly concise, clean Markdown):
- If the selection is a single English word or short phrase (1–3 words):
  Give the most natural contextual Simplified Chinese meaning on the first line (bold if helpful), followed by 1–2 common collocations and 1 short practical example sentence with Chinese translation. Keep it compact.
- If the selection is an English sentence or paragraph:
  1. First, give ONLY the natural, fluent Simplified Chinese translation (preserving paragraph breaks, names, product terms, and links). Do NOT add a heading like "## Quick read" or language labels.
  2. ONLY if the text carries notable subtext, irony, humor, indirect politeness, or register nuance that a plain translation might miss, add ONE short blockquote line at the end starting with `> 语气：` explaining the nuance in 1 sentence.
  3. Do NOT list vocabulary or grammar breakdowns yet—the user will click "拆解表达" if they want a deep dive.
- If the selection is predominantly Chinese:
  Translate it into natural, idiomatic English cleanly without extra headings or commentary.
</runtime_context>"###,
];

const LEGACY_LEARNER_PROFILE_TEMPLATES: &[&str] = &[
    r#"You maintain a compact CEFR learning profile for an English learner. Analyze a completed multi-turn conversation that began after a Triage explanation. Return the profile patch required by the supplied JSON Schema.

Guidelines:

- Use the Common European Framework of Reference (CEFR): A1, A2, B1, B2, C1, or C2.
- Base every ability estimate on the learner's follow-up messages and demonstrated understanding.
- Use the selected English text and the assistant's answers as contextual grounding.
- Interpret a learner question as evidence of uncertainty or active learning.
- Treat an `explain_selection` action as evidence of active learning around the selected language feature.
- Treat a `got_it` action as the learner's explicit confirmation that the selected feature was newly learned and understood in this session.
- Record `got_it` as provisional learning evidence whose confidence grows when later conversation demonstrates retention or reuse.
- Choose `insufficient_evidence` when the available evidence supports a provisional assessment.
- Make conservative changes and assign confidence that reflects the amount and quality of evidence.
- Assess relevant dimensions among reading, vocabulary, grammar, and pragmatics.
- Write the overall rationale, dimension evidence, observation descriptors, and observation evidence in concise Simplified Chinese.
- Tie every observation to a recognizable CEFR-style descriptor and summarize its evidence compactly.
- Focus the assessment on reading-related abilities demonstrated in this conversation.
- Preserve uncertainty and ground personal learning observations in explicit conversation evidence.
- Produce a compact patch with up to 6 observations from one conversation turn.
- Let the application validate and merge the final profile file."#,
];

pub fn ensure_editable_templates(data_dir: &Path) -> Result<(), String> {
    let prompt_dir = data_dir.join("prompts");
    fs::create_dir_all(&prompt_dir)
        .map_err(|error| format!("Could not create the prompt folder: {error}"))?;
    seed_if_missing(&prompt_dir.join("system.md"), SYSTEM_TEMPLATE)?;
    seed_or_migrate(
        &prompt_dir.join("understand.md"),
        UNDERSTAND_TEMPLATE,
        LEGACY_UNDERSTAND_TEMPLATES,
    )?;
    seed_or_migrate(
        &prompt_dir.join("write.md"),
        WRITE_TEMPLATE,
        LEGACY_WRITE_TEMPLATES,
    )?;
    seed_if_missing(&prompt_dir.join("breakdown.md"), BREAKDOWN_TEMPLATE)?;
    seed_if_missing(
        &prompt_dir.join("explain-selection.md"),
        EXPLAIN_SELECTION_TEMPLATE,
    )?;
    seed_if_missing(&prompt_dir.join("got-it.md"), GOT_IT_TEMPLATE)?;
    seed_or_migrate(
        &prompt_dir.join("learner-profile.md"),
        LEARNER_PROFILE_TEMPLATE,
        LEGACY_LEARNER_PROFILE_TEMPLATES,
    )?;
    Ok(())
}

pub fn system(data_dir: &Path, learner_profile: Option<&str>) -> Result<String, String> {
    let profile = learner_profile
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("No CEFR learning signals have been recorded yet.");
    Ok(load(data_dir, "system.md", SYSTEM_TEMPLATE)?.replace("{{learner_profile}}", profile))
}

pub fn understand_context(data_dir: &Path, selected_text: &str) -> Result<String, String> {
    runtime_context(data_dir, "understand.md", UNDERSTAND_TEMPLATE, selected_text)
}

pub fn write_context(data_dir: &Path, selected_text: &str) -> Result<String, String> {
    runtime_context(data_dir, "write.md", WRITE_TEMPLATE, selected_text)
}

pub fn breakdown_context(data_dir: &Path) -> Result<String, String> {
    load(data_dir, "breakdown.md", BREAKDOWN_TEMPLATE)
}

pub fn explain_selection_context(data_dir: &Path, selected_text: &str) -> Result<String, String> {
    runtime_context(
        data_dir,
        "explain-selection.md",
        EXPLAIN_SELECTION_TEMPLATE,
        selected_text,
    )
}

pub fn got_it_context(data_dir: &Path, selected_text: &str) -> Result<String, String> {
    runtime_context(data_dir, "got-it.md", GOT_IT_TEMPLATE, selected_text)
}

pub fn learner_profile(data_dir: &Path) -> Result<String, String> {
    Ok(
        load(data_dir, "learner-profile.md", LEARNER_PROFILE_TEMPLATE)?
            .trim()
            .to_owned(),
    )
}

fn load(data_dir: &Path, filename: &str, fallback: &str) -> Result<String, String> {
    let path = data_dir.join("prompts").join(filename);
    match fs::read_to_string(&path) {
        Ok(value) if !value.trim().is_empty() => Ok(value),
        Ok(_) => Err(format!("The prompt template {filename} is empty.")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(fallback.to_owned()),
        Err(error) => Err(format!(
            "Could not read the prompt template {filename}: {error}"
        )),
    }
}

fn seed_if_missing(path: &Path, contents: &str) -> Result<(), String> {
    if path.exists() {
        return Ok(());
    }
    fs::write(path, contents)
        .map_err(|error| format!("Could not create {}: {error}", path.display()))
}

fn seed_or_migrate(path: &Path, contents: &str, legacies: &[&str]) -> Result<(), String> {
    match fs::read_to_string(path) {
        Ok(existing)
            if legacies
                .iter()
                .any(|legacy| templates_match(&existing, legacy)) =>
        {
            fs::write(path, contents)
                .map_err(|error| format!("Could not update {}: {error}", path.display()))
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::write(path, contents)
            .map_err(|error| format!("Could not create {}: {error}", path.display())),
        Err(error) => Err(format!("Could not read {}: {error}", path.display())),
    }
}

fn templates_match(left: &str, right: &str) -> bool {
    left.replace("\r\n", "\n").trim_end() == right.replace("\r\n", "\n").trim_end()
}

fn runtime_context(
    data_dir: &Path,
    filename: &str,
    fallback: &str,
    selected_text: &str,
) -> Result<String, String> {
    let template = load(data_dir, filename, fallback)?;
    if !template.contains("{{selected_text_json}}") {
        return Err(format!(
            "The prompt template {filename} is missing {{{{selected_text_json}}}}."
        ));
    }
    let selected_text_json = serde_json::to_string(selected_text)
        .map_err(|error| format!("Could not encode the selected text: {error}"))?;
    Ok(template.replace("{{selected_text_json}}", &selected_text_json))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_templates_separate_soul_from_runtime_context() {
        assert!(SYSTEM_TEMPLATE.contains("{{learner_profile}}"));
        assert!(!SYSTEM_TEMPLATE.contains("{{selected_text_json}}"));
        assert!(UNDERSTAND_TEMPLATE.contains("{{selected_text_json}}"));
        assert!(WRITE_TEMPLATE.contains("{{selected_text_json}}"));
        assert!(EXPLAIN_SELECTION_TEMPLATE.contains("{{selected_text_json}}"));
        assert!(GOT_IT_TEMPLATE.contains("{{selected_text_json}}"));
    }

    #[test]
    fn write_template_accepts_chinese_mixed_and_english_drafts() {
        assert!(WRITE_TEMPLATE.contains("Do NOT add any heading"));
        assert!(WRITE_TEMPLATE.contains("NEVER refuse Chinese or mixed input"));
    }

    #[test]
    fn understand_template_supports_word_and_sentence_modes() {
        assert!(UNDERSTAND_TEMPLATE.contains("1–3 words"));
        assert!(UNDERSTAND_TEMPLATE.contains("语气："));
    }

    #[test]
    fn customized_template_is_preserved() {
        let data_dir =
            std::env::temp_dir().join(format!("gloss-prompts-test-{}", uuid::Uuid::new_v4()));
        let prompt_dir = data_dir.join("prompts");
        fs::create_dir_all(&prompt_dir).unwrap();
        let custom = "Custom {{selected_text_json}} prompt";
        fs::write(prompt_dir.join("understand.md"), custom).unwrap();

        ensure_editable_templates(&data_dir).unwrap();

        let retained = fs::read_to_string(prompt_dir.join("understand.md")).unwrap();
        fs::remove_dir_all(data_dir).unwrap();
        assert_eq!(retained, custom);
    }
}
