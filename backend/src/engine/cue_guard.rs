use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use ort::session::{Session, SessionInputValue};
use ort::value::Tensor;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokenizers::{EncodeOptions, Tokenizer};
use utoipa::ToSchema;

use crate::engine::translation_quality::atomic_write_bytes;
use crate::error::{AppError, AppResult};

const HF_REVISION: &str = "e8f8c211226b894fcb81acc59f3b34ba3efd5f42";
const HF_REPO: &str = "sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2";
const MODEL_REMOTE_PATH: &str = "onnx/model_quint8_avx2.onnx";
const MODEL_SHA256: &str = "98a01d88b7de996cdea58c32ca71208c09968d143798814b2ea09d3439dc334f";
const TOKENIZER_REMOTE_PATH: &str = "tokenizer.json";
const TOKENIZER_SHA256: &str = "2c3387be76557bd40970cec13153b3bbf80407865484b209e655e5e4729076b8";

const PAD_TOKEN_ID: i64 = 1;
const MAX_SEQ_LEN: usize = 100;
const ENCODE_BATCH_SIZE: usize = 64;
const EMBEDDING_CACHE_CAP: usize = 4096;

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CueGuardStatus {
    pub enabled: bool,
    pub mode: String, // "disabled" | "embedded" | "external"
    pub model_ready: bool,
    pub model_dir: String,
    pub model_size_bytes: u64,
    pub loaded_in_memory: bool,
    pub external_url: String,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CueGuardPrepareResponse {
    pub ok: bool,
    pub mode: String,
    pub model_ready: bool,
    pub selftest_passed: bool,
    pub message: String,
}

struct EmbeddedCueGuard {
    model_dir: PathBuf,
    tokenizer: Tokenizer,
    session: Session,
    input_names: Vec<String>,
    cache: HashMap<String, Vec<f32>>,
    cache_order: VecDeque<String>,
}

static EMBEDDED_GUARD: OnceLock<Mutex<Option<EmbeddedCueGuard>>> = OnceLock::new();

pub fn cue_guard_model_dir(cache_dir: &Path) -> PathBuf {
    cache_dir.join("cue-guard")
}

pub fn is_model_ready(cache_dir: &Path) -> bool {
    let dir = cue_guard_model_dir(cache_dir);
    dir.join("model.onnx").is_file() && dir.join("tokenizer.json").is_file()
}

pub fn model_total_bytes(cache_dir: &Path) -> u64 {
    let dir = cue_guard_model_dir(cache_dir);
    let m = std::fs::metadata(dir.join("model.onnx")).map(|x| x.len()).unwrap_or(0);
    let t = std::fs::metadata(dir.join("tokenizer.json")).map(|x| x.len()).unwrap_or(0);
    m.saturating_add(t)
}

pub fn is_session_loaded() -> bool {
    EMBEDDED_GUARD
        .get()
        .and_then(|m| m.lock().ok())
        .map(|g| g.is_some())
        .unwrap_or(false)
}

/// Drops any loaded in-memory ONNX session immediately (reclaims ~150MB RAM when toggled off).
pub fn unload_embedded_session() {
    if let Some(lock) = EMBEDDED_GUARD.get() {
        if let Ok(mut guard) = lock.lock() {
            if guard.take().is_some() {
                tracing::info!("Unloaded embedded Cue-Guard ONNX session");
            }
        }
    }
}

pub fn get_status(enabled: bool, external_url: &str, cache_dir: &Path) -> CueGuardStatus {
    let ext = external_url.trim().to_string();
    let mode = if !enabled {
        "disabled".to_string()
    } else if !ext.is_empty() {
        "external".to_string()
    } else {
        "embedded".to_string()
    };
    CueGuardStatus {
        enabled,
        mode,
        model_ready: is_model_ready(cache_dir),
        model_dir: cue_guard_model_dir(cache_dir).display().to_string(),
        model_size_bytes: model_total_bytes(cache_dir),
        loaded_in_memory: is_session_loaded(),
        external_url: ext,
    }
}

fn sha256_file_hex(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

async fn download_verified_asset(
    client: &reqwest::Client,
    dest: &Path,
    remote_path: &str,
    expected_sha256: &str,
) -> AppResult<()> {
    if dest.is_file() {
        let p = dest.to_path_buf();
        let existing_sha = tokio::task::spawn_blocking(move || sha256_file_hex(&p))
            .await
            .map_err(|e| AppError::Internal(format!("checksum task failed: {e}")))?
            .unwrap_or_default();
        if existing_sha.eq_ignore_ascii_case(expected_sha256) {
            return Ok(());
        }
        tracing::warn!(path = %dest.display(), "Cue-Guard model checksum mismatch; re-downloading");
    }

    let mirrors = [
        format!("https://huggingface.co/{HF_REPO}/resolve/{HF_REVISION}/{remote_path}"),
        format!("https://hf-mirror.com/{HF_REPO}/resolve/{HF_REVISION}/{remote_path}"),
    ];

    let mut last_err = String::new();
    for url in &mirrors {
        tracing::info!(url = %url, dest = %dest.display(), "Downloading Cue-Guard asset");
        let resp = match client.get(url).timeout(Duration::from_secs(300)).send().await {
            Ok(r) => r,
            Err(e) => {
                last_err = format!("{url}: {e}");
                continue;
            }
        };
        if !resp.status().is_success() {
            last_err = format!("{url}: HTTP {}", resp.status());
            continue;
        }
        let bytes = match resp.bytes().await {
            Ok(b) => b,
            Err(e) => {
                last_err = format!("{url}: read body failed: {e}");
                continue;
            }
        };
        let mut hasher = Sha256::new();
        hasher.update(&bytes);
        let actual_hex = hasher
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if !actual_hex.eq_ignore_ascii_case(expected_sha256) {
            last_err = format!(
                "{url}: SHA-256 mismatch (expected {expected_sha256}, got {actual_hex})"
            );
            continue;
        }
        let dest_buf = dest.to_path_buf();
        let raw = bytes.to_vec();
        tokio::task::spawn_blocking(move || atomic_write_bytes(&dest_buf, &raw))
            .await
            .map_err(|e| AppError::Internal(format!("write task failed: {e}")))?
            .map_err(|e| AppError::Internal(format!("写入模型文件失败: {e}")))?;
        return Ok(());
    }

    Err(AppError::Upstream(format!(
        "下载 Cue-Guard 模型失败（已尝试 HuggingFace 与 hf-mirror）：{last_err}"
    )))
}

pub async fn ensure_model_files(cache_dir: &Path) -> AppResult<PathBuf> {
    let dir = cue_guard_model_dir(cache_dir);
    std::fs::create_dir_all(&dir)?;

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .user_agent("Jellint-CueGuard/1.0")
        .build()?;

    download_verified_asset(
        &client,
        &dir.join("tokenizer.json"),
        TOKENIZER_REMOTE_PATH,
        TOKENIZER_SHA256,
    )
    .await?;
    download_verified_asset(
        &client,
        &dir.join("model.onnx"),
        MODEL_REMOTE_PATH,
        MODEL_SHA256,
    )
    .await?;

    Ok(dir)
}

impl EmbeddedCueGuard {
    fn load(model_dir: &Path) -> AppResult<Self> {
        let tokenizer = tokenizers::from_file(model_dir.join("tokenizer.json"))
            .map_err(|e| AppError::Internal(format!("加载 Cue-Guard tokenizer 失败: {e}")))?;
        let intra = std::thread::available_parallelism()
            .map(|n| n.get().clamp(1, 4))
            .unwrap_or(2);
        let session = Session::builder()
            .map_err(|e| AppError::Internal(format!("创建 ONNX SessionBuilder 失败: {e}")))?
            .with_intra_threads(intra)
            .map_err(|e| AppError::Internal(format!("设置 ONNX intra_threads 失败: {e}")))?
            .with_inter_threads(1)
            .map_err(|e| AppError::Internal(format!("设置 ONNX inter_threads 失败: {e}")))?
            .commit_from_file(model_dir.join("model.onnx"))
            .map_err(|e| AppError::Internal(format!("加载 Cue-Guard model.onnx 失败: {e}")))?;

        let input_names = session
            .inputs
            .iter()
            .map(|outlet| outlet.name.clone())
            .collect();

        Ok(Self {
            model_dir: model_dir.to_path_buf(),
            tokenizer,
            session,
            input_names,
            cache: HashMap::new(),
            cache_order: VecDeque::new(),
        })
    }

    fn encode_texts(&mut self, texts: &[String]) -> AppResult<Vec<Vec<f32>>> {
        let mut pending: Vec<String> = Vec::new();
        let mut seen_pending: HashSet<&str> = HashSet::new();
        for text in texts {
            if !self.cache.contains_key(text) && seen_pending.insert(text.as_str()) {
                pending.push(text.clone());
            }
        }

        let opts = EncodeOptions::default();
        for chunk in pending.chunks(ENCODE_BATCH_SIZE) {
            let chunk_refs: Vec<&str> = chunk.iter().map(|s| s.as_str()).collect();
            let encodings = self
                .tokenizer
                .encode(chunk_refs, &opts)
                .wait()
                .map_err(|e| AppError::Internal(format!("Cue-Guard tokenize 失败: {e}")))?;

            let batch = encodings.len();
            if batch == 0 {
                continue;
            }
            let seq_len = encodings
                .iter()
                .map(|enc| enc.ids().len().min(MAX_SEQ_LEN))
                .max()
                .unwrap_or(1)
                .max(1);

            let mut input_ids = vec![PAD_TOKEN_ID; batch * seq_len];
            let mut attention_mask = vec![0i64; batch * seq_len];
            let mut token_type_ids = vec![0i64; batch * seq_len];

            for (row, enc) in encodings.iter().enumerate() {
                let ids = enc.ids();
                let take = ids.len().min(seq_len);
                let type_ids = enc.type_ids();
                let attn = enc.attention_mask();
                for col in 0..take {
                    let pos = row * seq_len + col;
                    input_ids[pos] = ids[col] as i64;
                    attention_mask[pos] = attn.and_then(|a| a.get(col).copied()).unwrap_or(1) as i64;
                    token_type_ids[pos] = type_ids.and_then(|t| t.get(col).copied()).unwrap_or(0) as i64;
                }
            }

            let mask_copy = attention_mask.clone();
            let mut feed: Vec<(String, SessionInputValue<'static>)> = Vec::new();
            for name in &self.input_names {
                match name.as_str() {
                    "input_ids" => {
                        let tensor = Tensor::from_array(([batch, seq_len], input_ids.clone()))
                            .map_err(|e| AppError::Internal(format!("构建 input_ids 张量失败: {e}")))?;
                        feed.push((name.clone(), tensor.into()));
                    }
                    "attention_mask" => {
                        let tensor = Tensor::from_array(([batch, seq_len], attention_mask.clone()))
                            .map_err(|e| AppError::Internal(format!("构建 attention_mask 张量失败: {e}")))?;
                        feed.push((name.clone(), tensor.into()));
                    }
                    "token_type_ids" => {
                        let tensor = Tensor::from_array(([batch, seq_len], token_type_ids.clone()))
                            .map_err(|e| AppError::Internal(format!("构建 token_type_ids 张量失败: {e}")))?;
                        feed.push((name.clone(), tensor.into()));
                    }
                    _ => {}
                }
            }

            let outputs = self
                .session
                .run(feed)
                .map_err(|e| AppError::Internal(format!("ONNX 推理执行失败: {e}")))?;

            let (shape, data) = outputs[0]
                .try_extract_tensor::<f32>()
                .map_err(|e| AppError::Internal(format!("提取 ONNX 输出张量失败: {e}")))?;

            if shape.len() != 3 {
                return Err(AppError::Internal(format!(
                    "Cue-Guard 输出维度异常: {:?}",
                    shape
                )));
            }
            let out_batch = shape[0] as usize;
            let out_seq = shape[1] as usize;
            let hidden = shape[2] as usize;
            if out_batch != batch || out_seq != seq_len || hidden == 0 {
                return Err(AppError::Internal(format!(
                    "Cue-Guard 输出形状不匹配: {:?} vs [{batch}, {seq_len}, *]",
                    shape
                )));
            }

            for (row, text) in chunk.iter().enumerate() {
                let mut pooled = vec![0.0f32; hidden];
                let mut mask_sum = 0.0f32;
                for col in 0..seq_len {
                    let m = mask_copy[row * seq_len + col] as f32;
                    if m <= 0.0 {
                        continue;
                    }
                    mask_sum += m;
                    let base = (row * seq_len + col) * hidden;
                    for h in 0..hidden {
                        pooled[h] += data[base + h] * m;
                    }
                }
                let denom = mask_sum.max(1e-9);
                let mut norm_sq = 0.0f32;
                for v in &mut pooled {
                    *v /= denom;
                    norm_sq += *v * *v;
                }
                let norm = norm_sq.sqrt().max(1e-9);
                for v in &mut pooled {
                    *v /= norm;
                }

                if self.cache.len() >= EMBEDDING_CACHE_CAP {
                    if let Some(oldest) = self.cache_order.pop_front() {
                        self.cache.remove(&oldest);
                    }
                }
                self.cache.insert(text.clone(), pooled);
                self.cache_order.push_back(text.clone());
            }
        }

        let mut results = Vec::with_capacity(texts.len());
        for text in texts {
            let emb = self
                .cache
                .get(text)
                .cloned()
                .ok_or_else(|| AppError::Internal("missing cached embedding".into()))?;
            results.push(emb);
        }
        Ok(results)
    }

    fn check(&mut self, sources: &[(usize, String)], translations: &[(usize, String)]) -> AppResult<Vec<usize>> {
        let src_ids: Vec<usize> = sources.iter().map(|(id, _)| *id).collect();
        let src_texts: Vec<String> = sources.iter().map(|(_, t)| t.trim().to_string()).collect();
        let tgt_ids: Vec<usize> = translations.iter().map(|(id, _)| *id).collect();
        let tgt_texts: Vec<String> = translations.iter().map(|(_, t)| t.trim().to_string()).collect();

        let src_embs = self.encode_texts(&src_texts)?;
        let tgt_embs = self.encode_texts(&tgt_texts)?;

        let mut scores = Vec::with_capacity(tgt_embs.len());
        for t_emb in &tgt_embs {
            let mut row = Vec::with_capacity(src_embs.len());
            for s_emb in &src_embs {
                let dot: f32 = t_emb.iter().zip(s_emb.iter()).map(|(a, b)| a * b).sum();
                row.push(dot);
            }
            scores.push(row);
        }

        Ok(displaced_cues(&src_ids, &tgt_ids, &scores))
    }
}

/// Exact port of `bazarr/docker/cue-guard/service.py::displaced_cues`.
/// Detects translations whose semantic similarity matches an adjacent source cue (`±4`)
/// much more strongly than their assigned cue.
pub fn displaced_cues(source_ids: &[usize], target_ids: &[usize], scores: &[Vec<f32>]) -> Vec<usize> {
    let positions: HashMap<usize, usize> = source_ids
        .iter()
        .enumerate()
        .map(|(idx, &cue)| (cue, idx))
        .collect();

    let mut strong: HashSet<usize> = HashSet::new();
    let mut hints: HashMap<usize, isize> = HashMap::new();

    for (row, &cue) in target_ids.iter().enumerate() {
        let Some(&own_col) = positions.get(&cue) else {
            continue;
        };
        let Some(score_row) = scores.get(row) else {
            continue;
        };
        let own = score_row.get(own_col).copied().unwrap_or(0.0);

        let mut best_other: Option<(usize, f32)> = None;
        for &other in source_ids {
            let diff = cue.abs_diff(other);
            if diff == 0 || diff > 4 {
                continue;
            }
            if let Some(&col) = positions.get(&other) {
                let val = score_row.get(col).copied().unwrap_or(0.0);
                if best_other.map(|(_, b)| val > b).unwrap_or(true) {
                    best_other = Some((other, val));
                }
            }
        }

        let Some((other, neighbor)) = best_other else {
            continue;
        };

        if neighbor >= 0.64 && own <= 0.40 && (neighbor - own) >= 0.30 {
            strong.insert(cue);
        }
        if neighbor >= 0.53 && own <= 0.58 && (neighbor - own) >= 0.18 {
            hints.insert(cue, other as isize - cue as isize);
        }
    }

    let mut result: HashSet<usize> = strong;
    for (&cue, &offset) in &hints {
        let has_peer = [-2isize, -1, 1, 2].iter().any(|&delta| {
            let peer = cue as isize + delta;
            peer >= 0 && hints.get(&(peer as usize)).copied() == Some(offset)
        });
        if has_peer {
            result.insert(cue);
        }
    }

    let mut sorted: Vec<usize> = result.into_iter().collect();
    sorted.sort_unstable();
    sorted
}

/// Runs in-process ONNX Cue-Guard displacement detection (downloads verified model lazily if needed).
/// Gracefully returns `Ok(Vec::new())` if download or inference fails so translation never hard-crashes.
pub async fn check_displaced_cues_embedded(
    cache_dir: &Path,
    sources: &[(usize, String)],
    translations: &[(usize, String)],
) -> Vec<usize> {
    if sources.len() < 2 || translations.is_empty() {
        return Vec::new();
    }
    let model_dir = match ensure_model_files(cache_dir).await {
        Ok(dir) => dir,
        Err(err) => {
            tracing::warn!(error = %err, "Embedded Cue-Guard model unavailable; degrading gracefully");
            return Vec::new();
        }
    };

    let src_owned = sources.to_vec();
    let tgt_owned = translations.to_vec();
    match tokio::task::spawn_blocking(move || -> AppResult<Vec<usize>> {
        let lock = EMBEDDED_GUARD.get_or_init(|| Mutex::new(None));
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let needs_reload = guard
            .as_ref()
            .map(|g| g.model_dir != model_dir)
            .unwrap_or(true);
        if needs_reload {
            *guard = Some(EmbeddedCueGuard::load(&model_dir)?);
        }
        let engine = guard.as_mut().expect("loaded cue guard");
        engine.check(&src_owned, &tgt_owned)
    })
    .await
    {
        Ok(Ok(suspects)) => suspects,
        Ok(Err(err)) => {
            tracing::warn!(error = %err, "Embedded Cue-Guard inference error; degrading gracefully");
            Vec::new()
        }
        Err(err) => {
            tracing::warn!(error = %err, "Embedded Cue-Guard task join error");
            Vec::new()
        }
    }
}

/// Downloads/verifies the pinned ONNX model, loads it into memory, and runs a 2-cue live self-test.
pub async fn prepare_and_selftest_embedded(cache_dir: &Path) -> AppResult<CueGuardPrepareResponse> {
    let model_dir = ensure_model_files(cache_dir).await?;
    let (normal_suspects, swapped_suspects) = tokio::task::spawn_blocking(move || -> AppResult<(Vec<usize>, Vec<usize>)> {
        let lock = EMBEDDED_GUARD.get_or_init(|| Mutex::new(None));
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(EmbeddedCueGuard::load(&model_dir)?);
        let engine = guard.as_mut().expect("loaded cue guard");

        let sources = vec![
            (1, "Where is the nearest train station?".to_string()),
            (2, "My favorite dessert is chocolate ice cream.".to_string()),
        ];
        let aligned = vec![
            (1, "最近的火车站在哪里？".to_string()),
            (2, "我最喜欢的甜点是巧克力冰淇淋。".to_string()),
        ];
        let swapped = vec![
            (1, "我最喜欢的甜点是巧克力冰淇淋。".to_string()),
            (2, "最近的火车站在哪里？".to_string()),
        ];

        let normal_s = engine.check(&sources, &aligned)?;
        let swapped_s = engine.check(&sources, &swapped)?;
        Ok((normal_s, swapped_s))
    })
    .await
    .map_err(|e| AppError::Internal(format!("Cue-Guard 自检线程异常: {e}")))??;

    let passed = normal_suspects.is_empty() && swapped_suspects == vec![1, 2];
    Ok(CueGuardPrepareResponse {
        ok: passed,
        mode: "embedded".to_string(),
        model_ready: true,
        selftest_passed: passed,
        message: if passed {
            "内置 Cue-Guard ONNX 引擎已就绪并通过错行检出自检（正常行 0 误报，互换错行 2/2 精准检出）"
                .to_string()
        } else {
            format!(
                "模型已加载但自检异常：normal={normal_suspects:?}, swapped={swapped_suspects:?}"
            )
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_strong_single_cue_and_consistent_adjacent_displacement() {
        let src_ids = vec![1, 2, 3, 4];
        let tgt_ids = vec![1, 2, 3, 4];
        // Cue 1 matches cue 2 strongly (0.82 vs 0.20) -> strong
        // Cue 3 & 4 both mildly shift by -1 (0.56 vs 0.35) -> adjacent consistent offset
        let scores = vec![
            vec![0.20, 0.82, 0.10, 0.05],
            vec![0.15, 0.85, 0.12, 0.08],
            vec![0.10, 0.56, 0.35, 0.10],
            vec![0.05, 0.10, 0.58, 0.36],
        ];
        let flagged = displaced_cues(&src_ids, &tgt_ids, &scores);
        assert_eq!(flagged, vec![1, 3, 4]);
    }

    #[test]
    fn ignores_aligned_batch_and_isolated_mild_hint() {
        let src_ids = vec![1, 2, 3];
        let tgt_ids = vec![1, 2, 3];
        let scores = vec![
            vec![0.88, 0.20, 0.10],
            vec![0.55, 0.36, 0.10], // isolated mild hint only (no neighbor with same offset)
            vec![0.10, 0.15, 0.90],
        ];
        let flagged = displaced_cues(&src_ids, &tgt_ids, &scores);
        assert!(flagged.is_empty());
    }
}
