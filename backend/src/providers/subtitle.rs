use async_trait::async_trait;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::domain::SubtitleSettings;
use crate::engine::ass_cleaner::DialogueCue;
use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SubtitleSource {
    Embedded,
    External,
    Llm,
    Missing,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SubtitleCandidate {
    pub id: String,
    pub provider: String,
    pub language: String,
    pub filename: String,
    pub download_url: String,
    pub score: i32,
}

#[derive(Debug, Clone)]
pub struct SubtitleSearchQuery {
    pub tmdb_id: Option<i64>,
    pub title: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub languages: Vec<String>,
}

/// Built-in subtitle provider interface (replaces external Bazarr).
#[async_trait]
pub trait SubtitleProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>>;
    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>>;
}

// ---------------------------------------------------------------------------
// Assrt (射手网伪) Provider — Chinese movies, TV & anime
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct AssrtProvider {
    http: Client,
    token: String,
}

#[derive(Debug, Deserialize)]
struct AssrtSearchResponse {
    status: i32,
    sub: Option<AssrtSubWrapper>,
}

#[derive(Debug, Deserialize)]
struct AssrtSubWrapper {
    #[serde(default)]
    subs: Vec<AssrtSubItem>,
}

#[derive(Debug, Deserialize)]
struct AssrtSubItem {
    id: i64,
    native_name: Option<String>,
    videoname: Option<String>,
    subtype: Option<String>,
    vote_score: Option<i32>,
    lang: Option<AssrtLang>,
}

#[derive(Debug, Deserialize)]
struct AssrtLang {
    desc: Option<String>,
}

impl AssrtProvider {
    pub fn new(http: Client, token: String) -> Self {
        Self { http, token }
    }
}

#[async_trait]
impl SubtitleProvider for AssrtProvider {
    fn name(&self) -> &'static str {
        "assrt"
    }

    async fn search(&self, query: &SubtitleSearchQuery) -> AppResult<Vec<SubtitleCandidate>> {
        if self.token.trim().is_empty() {
            return Ok(vec![]);
        }

        let mut q = query.title.clone();
        if let (Some(s), Some(e)) = (query.season, query.episode) {
            q.push_str(&format!(" S{s:02}E{e:02}"));
        }

        let resp = self
            .http
            .get("https://api.assrt.net/v1/sub/search")
            .query(&[("token", self.token.as_str()), ("q", q.as_str()), ("cnt", "15")])
            .send()
            .await?;

        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Assrt search returned HTTP {}",
                resp.status()
            )));
        }

        let body: AssrtSearchResponse = resp.json().await?;
        if body.status != 0 {
            return Ok(vec![]);
        }

        let subs = body.sub.map(|w| w.subs).unwrap_or_default();
        Ok(subs
            .into_iter()
            .map(|item| {
                let name = item
                    .native_name
                    .or(item.videoname)
                    .unwrap_or_else(|| format!("assrt-{}", item.id));
                let ext = item.subtype.unwrap_or_else(|| "ass".into()).to_lowercase();
                SubtitleCandidate {
                    id: item.id.to_string(),
                    provider: "assrt".to_string(),
                    language: item
                        .lang
                        .and_then(|l| l.desc)
                        .unwrap_or_else(|| "zh-Hans".into()),
                    filename: format!("{name}.{ext}"),
                    download_url: format!(
                        "https://api.assrt.net/v1/sub/detail?token={}&id={}",
                        self.token, item.id
                    ),
                    score: item.vote_score.unwrap_or(50),
                }
            })
            .collect())
    }

    async fn download(&self, candidate: &SubtitleCandidate) -> AppResult<Vec<u8>> {
        let resp = self.http.get(&candidate.download_url).send().await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "Assrt download failed with HTTP {}",
                resp.status()
            )));
        }
        Ok(resp.bytes().await?.to_vec())
    }
}

// ---------------------------------------------------------------------------
// OpenAI-Compatible / Ollama Context-Aware Subtitle Translator
// Inspired by finalpi/bazarr: batch translation + optional top cultural notes
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct OpenAiSubtitleTranslator {
    http: Client,
    settings: SubtitleSettings,
}

#[derive(Debug, Deserialize)]
struct ChatCompletionResponse {
    choices: Vec<ChatChoice>,
}

#[derive(Debug, Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Debug, Deserialize)]
struct ChatMessage {
    content: String,
}

#[derive(Debug, Deserialize)]
struct TranslatedBatchItem {
    index: usize,
    text: String,
    #[serde(default)]
    note: Option<String>,
}

impl OpenAiSubtitleTranslator {
    pub fn new(http: Client, settings: SubtitleSettings) -> Self {
        Self { http, settings }
    }

    pub async fn test_connection(&self) -> AppResult<String> {
        let base = self.settings.llm_base_url.trim().trim_end_matches('/');
        if base.is_empty() {
            return Err(AppError::BadRequest(
                "LLM base URL is not configured".to_string(),
            ));
        }

        let mut req = self.http.get(format!("{base}/models"));
        if !self.settings.llm_api_key.trim().is_empty() {
            req = req.bearer_auth(self.settings.llm_api_key.trim());
        }

        let resp = req.send().await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "LLM endpoint returned HTTP {}",
                resp.status()
            )));
        }
        Ok(format!(
            "Connected to LLM endpoint ({})",
            self.settings.llm_model
        ))
    }

    /// Translates a batch of cleaned dialogue cues into Simplified Chinese with optional cultural notes.
    pub async fn translate_batch(
        &self,
        media_title: &str,
        cues: &mut [DialogueCue],
    ) -> AppResult<()> {
        if cues.is_empty() {
            return Ok(());
        }

        let base = self.settings.llm_base_url.trim().trim_end_matches('/');
        let notes_instruction = if self.settings.llm_cultural_notes {
            "If a cue contains an untranslatable pun, slang, or cultural reference, include a concise Chinese `note` (<=25 chars) for top-of-screen display; otherwise set `note` to null."
        } else {
            "Always set `note` to null."
        };

        let system_prompt = format!(
            "You are a professional fansub translator translating subtitles for '{media_title}' into natural Simplified Chinese. \
             Preserve tone and context across consecutive lines. Avoid trailing periods on single-sentence dialogue. \
             {notes_instruction} \
             Return ONLY a valid JSON array of objects: [{{\"index\": 1, \"text\": \"...\", \"note\": null}}]."
        );

        let user_items: Vec<_> = cues
            .iter()
            .map(|c| json!({ "index": c.index, "text": c.original_text }))
            .collect();

        let body = json!({
            "model": self.settings.llm_model,
            "temperature": 0.2,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": serde_json::to_string(&user_items)? }
            ]
        });

        let mut req = self.http.post(format!("{base}/chat/completions")).json(&body);
        if !self.settings.llm_api_key.trim().is_empty() {
            req = req.bearer_auth(self.settings.llm_api_key.trim());
        }

        let resp = req.send().await?;
        if !resp.status().is_success() {
            return Err(AppError::Upstream(format!(
                "LLM translation request failed with HTTP {}",
                resp.status()
            )));
        }

        let parsed: ChatCompletionResponse = resp.json().await?;
        let raw_content = parsed
            .choices
            .first()
            .map(|c| c.message.content.trim())
            .ok_or_else(|| AppError::Upstream("LLM returned empty choices".into()))?;

        // Extract JSON array even if wrapped in markdown code fences
        let json_slice = raw_content
            .find('[')
            .and_then(|start| raw_content.rfind(']').map(|end| &raw_content[start..=end]))
            .unwrap_or(raw_content);

        let items: Vec<TranslatedBatchItem> = serde_json::from_str(json_slice)?;
        for item in items {
            if let Some(cue) = cues.iter_mut().find(|c| c.index == item.index) {
                cue.translated_text = Some(item.text);
                cue.cultural_note = item.note.filter(|n| !n.trim().is_empty());
            }
        }

        Ok(())
    }
}
