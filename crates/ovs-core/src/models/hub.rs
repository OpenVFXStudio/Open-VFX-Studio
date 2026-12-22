//! Hugging Face, read-only: search models (anonymous), and read one repository's files (with sizes) and current
//! commit (anonymous; with the user's token only for a gated repository, [`repo_with_account`]). No user data goes out (spec: model store).
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

use crate::agent_install::Fetch;

pub const HF: &str = "https://huggingface.co";

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HfModel {
    pub id: String,
    pub pipeline_tag: Option<String>,
    pub library: Option<String>,
    pub gated: bool,
    pub license: Option<String>,
    /// The card's `license_name` (what `license: other` stands for).
    pub license_name: Option<String>,
    pub downloads: u64,
    pub likes: u64,
    pub last_modified: Option<String>,
    /// When the repository was made (Hugging Face's `createdAt`): how new the model is.
    pub created_at: Option<String>,
    /// The repositories this one was made from (`cardData.base_model`, one name or a list).
    pub base_model: Vec<String>,
    pub tags: Vec<String>,
}

/// One repository: its current commit and files with sizes.
#[derive(Debug, Clone, PartialEq)]
pub struct HfRepo {
    pub model: HfModel,
    pub sha: String,
    pub files: Vec<(String, u64)>,
}

fn model_of(v: &Value) -> Option<HfModel> {
    let id = v["id"]
        .as_str()
        .or_else(|| v["modelId"].as_str())?
        .to_string();
    let license = v["cardData"]["license"]
        .as_str()
        .map(str::to_string)
        .or_else(|| {
            v["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .find_map(|t| t.strip_prefix("license:").map(str::to_string))
        });
    Some(HfModel {
        id,
        pipeline_tag: v["pipeline_tag"].as_str().map(str::to_string),
        library: v["library_name"].as_str().map(str::to_string),
        // `false`, or `"auto"` / `"manual"` (an account and approval are needed).
        gated: v["gated"].as_str().is_some() || v["gated"].as_bool() == Some(true),
        license,
        license_name: v["cardData"]["license_name"].as_str().map(str::to_string),
        downloads: v["downloads"].as_u64().unwrap_or(0),
        likes: v["likes"].as_u64().unwrap_or(0),
        last_modified: v["lastModified"].as_str().map(str::to_string),
        created_at: v["createdAt"].as_str().map(str::to_string),
        base_model: match &v["cardData"]["base_model"] {
            Value::String(s) => vec![s.clone()],
            Value::Array(a) => a
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
            _ => vec![],
        },
        tags: v["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
    })
}

/// A JSON file of a repository at a commit (`model_index.json`, `config.json`).
pub async fn file_json(
    fetch: Arc<dyn Fetch>,
    repo: &str,
    sha: &str,
    path: &str,
) -> Result<Value, String> {
    get_json(fetch, file_url(repo, sha, path)).await
}

/// The address of one file of a repository at a commit.
pub(crate) fn file_url(repo: &str, sha: &str, path: &str) -> String {
    let parts: Vec<String> = repo.split('/').map(enc).collect();
    let path: Vec<String> = path.split('/').map(enc).collect();
    format!(
        "{HF}/{}/resolve/{}/{}",
        parts.join("/"),
        enc(sha),
        path.join("/")
    )
}

/// Repositories that say they are a quantized version of `repo`, most downloaded first.
pub async fn quantized_of(fetch: Arc<dyn Fetch>, repo: &str) -> Result<Vec<HfModel>, String> {
    let hits = search(fetch, "", Some(&format!("base_model:quantized:{repo}")), 20).await?;
    Ok(hits
        .into_iter()
        .filter(|m| m.base_model.iter().any(|b| b.eq_ignore_ascii_case(repo)))
        .collect())
}

/// GGUF quantisation names OVS offers as versions (Decision 4's table), lowercase, preferred first within a precision.
pub const GGUF_QUANTS: &[(&str, super::family::Precision)] = {
    use super::family::Precision::*;
    &[
        ("q8_0", Q8),
        ("q6_k", Q6),
        ("q5_k_m", Q5),
        ("q5_k_s", Q5),
        ("q5_0", Q5),
        ("q5_1", Q5),
        ("q4_k_m", Q4),
        ("q4_k_s", Q4),
        ("q4_0", Q4),
        ("q4_1", Q4),
    ]
};

/// The quantisation a GGUF file name stands for ([`GGUF_QUANTS`]), matched case-insensitively as a whole name: after
/// the start or a character that is not a letter or digit (`-`, `.`, `_`), and before the end or a character that is
/// neither a letter, a digit nor `_`. So `Wan2.1_T2V_14B_Q4_K_M.gguf` is `q4_k_m`, while `Q4_K_L`, `Q4_0_4_4`,
/// `IQ4_0` and `Q8_K` are none.
pub fn gguf_quant(file: &str) -> Option<(&'static str, super::family::Precision)> {
    let name = file.rsplit('/').next().unwrap_or(file).to_ascii_lowercase();
    let stem = name.strip_suffix(".gguf")?;
    let b = stem.as_bytes();
    GGUF_QUANTS.iter().copied().find(|(q, _)| {
        stem.match_indices(q).any(|(i, _)| {
            let end = i + q.len();
            let before = i == 0 || !b[i - 1].is_ascii_alphanumeric();
            let after = end == b.len() || !(b[end].is_ascii_alphanumeric() || b[end] == b'_');
            before && after
        })
    })
}

/// The precision a GGUF file name stands for ([`gguf_quant`]): `Q8_0`; `Q6_K`; `Q5_K_M`, `Q5_K_S`, `Q5_0`, `Q5_1`;
/// `Q4_K_M`, `Q4_K_S`, `Q4_0`, `Q4_1`. Anything else (`BF16`, `IQ2_XS`, `Q4_K_L`, `Q8_K`) is not mapped.
pub fn gguf_precision(file: &str) -> Option<super::family::Precision> {
    gguf_quant(file).map(|(_, p)| p)
}

/// How long OVS waits for one Hugging Face answer (search or a repository's files) before giving up on it.
pub const HUB_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

async fn get_json(fetch: Arc<dyn Fetch>, url: String) -> Result<Value, String> {
    get_json_within(fetch, url, HUB_TIMEOUT).await
}

async fn get_json_within(
    fetch: Arc<dyn Fetch>,
    url: String,
    limit: std::time::Duration,
) -> Result<Value, String> {
    // The download fetcher waits up to half an hour; metadata must not hold the store that long.
    let bytes = tokio::time::timeout(limit, tokio::task::spawn_blocking(move || fetch.get(&url)))
        .await
        .map_err(|_| {
            format!(
                "Hugging Face did not answer within {} s.",
                limit.as_secs().max(1)
            )
        })?
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Hugging Face did not answer: {e}"))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| "Hugging Face sent something OVS could not read.".to_string())
}

/// Query and path parts: everything but letters, digits and `-_.` encoded (repo names keep their look).
const PART: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.');

fn enc(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, PART).to_string()
}

/// Models matching `q` (and the pipeline tag when given), most downloaded first.
pub async fn search(
    fetch: Arc<dyn Fetch>,
    q: &str,
    tag: Option<&str>,
    limit: usize,
) -> Result<Vec<HfModel>, String> {
    search_filtered(fetch, q, tag.as_slice(), limit).await
}

/// The order Hugging Face lists models in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    /// Most downloaded first.
    #[default]
    Downloads,
    /// The latest models people noticed: the most liked of the last 30 days, made in the last [`NEWEST_DAYS`] days
    /// with at least [`NEWEST_MIN_LIKES`] likes, newest first (Hugging Face's own newest-first is mostly the hour's
    /// empty uploads).
    Newest,
    /// What people use most right now (Hugging Face's trending).
    Trending,
}

impl Sort {
    /// `newest`, `trending`; anything else (or none) is most downloaded.
    pub fn parse(s: Option<&str>) -> Sort {
        match s {
            Some("newest") => Sort::Newest,
            Some("trending") => Sort::Trending,
            _ => Sort::Downloads,
        }
    }

    fn param(self) -> &'static str {
        match self {
            Sort::Downloads => "downloads",
            Sort::Newest => "likes30d",
            Sort::Trending => "trendingScore",
        }
    }
}

/// How old a model [`Sort::Newest`] still lists, in days.
pub const NEWEST_DAYS: u64 = 90;
/// The likes a model needs to be listed by [`Sort::Newest`].
pub const NEWEST_MIN_LIKES: u64 = 5;

/// [`Sort::Newest`]'s models: made in the last [`NEWEST_DAYS`] days, with at least [`NEWEST_MIN_LIKES`] likes,
/// newest first.
fn newest(mut found: Vec<HfModel>) -> Vec<HfModel> {
    let since = ovs_project::history::iso_of(
        std::time::SystemTime::now() - std::time::Duration::from_secs(NEWEST_DAYS * 86_400),
    );
    // Both are ISO times in UTC (`2026-12-14T09:30:00.000Z`): they sort as text.
    found.retain(|m| {
        m.likes >= NEWEST_MIN_LIKES
            && m.created_at
                .as_deref()
                .is_some_and(|at| at >= since.as_str())
    });
    found.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    found
}

/// [`search`] in another order.
pub async fn search_by(
    fetch: Arc<dyn Fetch>,
    q: &str,
    tag: Option<&str>,
    limit: usize,
    sort: Sort,
) -> Result<Vec<HfModel>, String> {
    search_sorted(fetch, q, tag.as_slice(), limit, sort).await
}

/// Models matching `q` and every one of `filters` (each a `filter=` of the Hub API: a tag such as `controlnet`, or
/// `base_model:adapter:<repo>`), most downloaded first.
pub async fn search_filtered(
    fetch: Arc<dyn Fetch>,
    q: &str,
    filters: &[&str],
    limit: usize,
) -> Result<Vec<HfModel>, String> {
    search_sorted(fetch, q, filters, limit, Sort::Downloads).await
}

async fn search_sorted(
    fetch: Arc<dyn Fetch>,
    q: &str,
    filters: &[&str],
    limit: usize,
    sort: Sort,
) -> Result<Vec<HfModel>, String> {
    let mut url = format!(
        "{HF}/api/models?sort={}&limit={limit}&expand[]=gated&expand[]=library_name&expand[]=downloads&expand[]=likes&expand[]=lastModified&expand[]=createdAt&expand[]=cardData&expand[]=pipeline_tag&expand[]=tags",
        sort.param()
    );
    if !q.trim().is_empty() {
        url.push_str(&format!("&search={}", enc(q.trim())));
    }
    for t in filters {
        // `filter` matches pipeline tags and other tags (e.g. "background-removal").
        url.push_str(&format!("&filter={}", enc(t)));
    }
    let v = get_json(fetch, url).await?;
    let found: Vec<HfModel> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(model_of)
        .collect();
    Ok(if sort == Sort::Newest {
        newest(found)
    } else {
        found
    })
}

/// One repository: metadata, current commit and its files with sizes.
pub async fn repo(fetch: Arc<dyn Fetch>, id: &str) -> Result<HfRepo, String> {
    let v = get_json(fetch, repo_url(id)).await?;
    repo_of(id, &v)
}

fn repo_url(id: &str) -> String {
    // The id goes in the path as `org/name`; each part is encoded on its own.
    let path: Vec<String> = id.split('/').map(enc).collect();
    format!("{HF}/api/models/{}?blobs=true", path.join("/"))
}

fn repo_of(id: &str, v: &Value) -> Result<HfRepo, String> {
    let model = model_of(v).ok_or_else(|| format!("{id} was not found on Hugging Face."))?;
    let files = v["siblings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some((
                f["rfilename"].as_str()?.to_string(),
                f["size"].as_u64().unwrap_or(0),
            ))
        })
        .collect();
    Ok(HfRepo {
        model,
        sha: v["sha"].as_str().unwrap_or_default().to_string(),
        files,
    })
}

/// How Hugging Face names what is in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Named {
    /// A large file's SHA-256.
    Sha256(String),
    /// A small file's name in git ([`super::sha1`]).
    Git(String),
    /// It does not say.
    Nothing,
}

/// The files of a repository at one commit, each with its size and its [`Named`].
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub sha: String,
    pub files: std::collections::BTreeMap<String, (u64, Named)>,
}

/// What `repo` has at `rev` (a commit, or `main`), asked with the user's `token` for a gated one.
pub async fn listed(
    fetch: Arc<dyn Fetch>,
    token: Option<String>,
    repo: &str,
    rev: &str,
) -> Result<Listed, String> {
    let path: Vec<String> = repo.split('/').map(enc).collect();
    let url = format!(
        "{HF}/api/models/{}/revision/{}?blobs=true",
        path.join("/"),
        enc(rev)
    );
    let v = match token {
        None => get_json(fetch, url).await?,
        Some(t) => {
            let got = tokio::task::spawn_blocking(move || fetch.get_bearer(&url, &t));
            let got = tokio::time::timeout(HUB_TIMEOUT, got)
                .await
                .map_err(|_| "Hugging Face did not answer in time.".to_string())?
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("Hugging Face did not answer: {e}"))?;
            serde_json::from_slice(&got)
                .map_err(|_| "Hugging Face sent something OVS could not read.".to_string())?
        }
    };
    let (Some(sha), Some(files)) = (v["sha"].as_str(), v["siblings"].as_array()) else {
        return Err("Hugging Face sent something OVS could not read.".to_string());
    };
    let files = files.iter().filter_map(|f| {
        let named = match (f["lfs"]["sha256"].as_str(), f["blobId"].as_str()) {
            (Some(s), _) => Named::Sha256(s.to_string()),
            // The git name of a large file is that of the note that stands for it there.
            (None, Some(s)) if f["lfs"].is_null() => Named::Git(s.to_string()),
            _ => Named::Nothing,
        };
        let size = f["size"].as_u64()?;
        Some((f["rfilename"].as_str()?.to_string(), (size, named)))
    });
    Ok(Listed {
        sha: sha.to_string(),
        files: files.collect(),
    })
}

/// Why a repository could not be read with the user's account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountRead {
    /// No usable token is stored (not connected, or a sign-in that ended for good).
    NoToken,
    /// Hugging Face does not know the token (401): revoked or expired, so the connection must be made again.
    Invalid,
    /// Hugging Face refused the account (403): the model's terms are not accepted with it.
    Refused,
    /// Hugging Face refused the account (403), and the token was found unable to read gated repositories (a
    /// fine-grained token without that permission, a sign-in without the `gated-repos` scope).
    NoGatedAccess,
    /// Hugging Face could not be reached or sent something unreadable.
    Failed(String),
    /// A due renewal of the sign-in could not be done: `code` is `RenewFailed` or `Keychain`.
    Renew { code: &'static str, message: String },
}

fn refusal(m: &str) -> Option<AccountRead> {
    if m.starts_with("401") {
        Some(AccountRead::Invalid)
    } else if m.starts_with("403") {
        Some(AccountRead::Refused)
    } else {
        None
    }
}

/// The user's Hugging Face token, renewed first when due. Blocking.
fn account_token(
    secrets: &dyn crate::secrets::Secrets,
    fetch: &dyn Fetch,
) -> Result<String, AccountRead> {
    crate::accounts::oauth::fresh_hf_token_result(secrets, fetch)
        .map_err(|e| AccountRead::Renew {
            code: e.code(),
            message: e.message(),
        })?
        .ok_or(AccountRead::NoToken)
}

/// A 403 for the account: a token that cannot read gated repositories at all (accepting the terms would not help),
/// else the terms not accepted.
fn refused(secrets: &dyn crate::secrets::Secrets) -> AccountRead {
    match crate::secrets::read_hf_now(secrets).and_then(|c| c.gated_read) {
        Some(false) => AccountRead::NoGatedAccess,
        _ => AccountRead::Refused,
    }
}

/// JSON from Hugging Face read with `token` (`url` is always on [`HF`]). Blocking.
fn get_json_bearer(
    secrets: &dyn crate::secrets::Secrets,
    fetch: &dyn Fetch,
    url: &str,
    token: &str,
) -> Result<Value, AccountRead> {
    let got = fetch.get_bearer(url, token).map_err(|e| {
        let m = e.to_string();
        match refusal(&m) {
            Some(AccountRead::Refused) => refused(secrets),
            Some(r) => r,
            None => AccountRead::Failed(format!("Hugging Face did not answer: {m}")),
        }
    })?;
    serde_json::from_slice(&got).map_err(|_| {
        AccountRead::Failed("Hugging Face sent something OVS could not read.".to_string())
    })
}

/// A JSON file of a gated repository at a commit, read with the user's token (renewed first when due) as
/// [`repo_with_account`] reads the repository: refusals are told apart the same way. The token goes only to
/// Hugging Face.
pub async fn file_json_with_account(
    fetch: Arc<dyn Fetch>,
    secrets: Arc<dyn crate::secrets::Secrets>,
    repo: &str,
    sha: &str,
    path: &str,
) -> Result<Value, AccountRead> {
    let url = file_url(repo, sha, path);
    tokio::task::spawn_blocking(move || {
        let token = account_token(secrets.as_ref(), fetch.as_ref())?;
        get_json_bearer(secrets.as_ref(), fetch.as_ref(), &url, &token)
    })
    .await
    .map_err(|e| AccountRead::Failed(e.to_string()))?
}

/// One repository read with the user's token (a sign-in that has expired is renewed first). Used only for a gated
/// repository, and the token goes nowhere else from here.
///
/// The repository's metadata answers 200 for a gated repository whether or not the terms were accepted; only its
/// files answer 401/403. So one file is probed with a HEAD request (the first the install takes: the first that
/// matches `allow`, else the first file): 2xx and 3xx (the redirect to the CDN) mean the account may read it.
pub async fn repo_with_account(
    fetch: Arc<dyn Fetch>,
    secrets: Arc<dyn crate::secrets::Secrets>,
    id: &str,
    allow: &[String],
) -> Result<HfRepo, AccountRead> {
    let url = repo_url(id);
    let (id, allow) = (id.to_string(), allow.to_vec());
    // Renewing a token and the keychain block: a thread of their own.
    tokio::task::spawn_blocking(move || {
        let token = account_token(secrets.as_ref(), fetch.as_ref())?;
        let v = get_json_bearer(secrets.as_ref(), fetch.as_ref(), &url, &token)?;
        let repo = repo_of(&id, &v).map_err(AccountRead::Failed)?;
        let file = repo
            .files
            .iter()
            .find(|(p, _)| allow.is_empty() || allow.iter().any(|a| super::agent::glob_match(a, p)))
            .or_else(|| repo.files.first());
        if let Some((path, _)) = file {
            let probe = file_url(&id, &repo.sha, path);
            match fetch.head_bearer(&probe, &token) {
                Ok(s) if s < 400 => {}
                Ok(401) => return Err(AccountRead::Invalid),
                Ok(403) => return Err(refused(secrets.as_ref())),
                Ok(s) => {
                    return Err(AccountRead::Failed(format!(
                        "Hugging Face did not answer: {s}"
                    )));
                }
                Err(e) => {
                    return Err(AccountRead::Failed(format!(
                        "Hugging Face did not answer: {e}"
                    )));
                }
            }
        }
        Ok(repo)
    })
    .await
    .map_err(|e| AccountRead::Failed(e.to_string()))?
}

/// How much of a safetensors file OVS reads at first: its 8-byte length and, for almost every file, its whole header.
const HEADER_FIRST_READ: u64 = 256 * 1024;
/// The largest header OVS reads (the format's own limit is 100 MB; a model's is a few hundred KB).
const HEADER_MAX: u64 = 16 * 1024 * 1024;

/// Bytes each weight of a safetensors file takes as stored (4: float32; 2: bfloat16 or float16; 1: fp8), from its
/// header: the floating-point tensors' bytes over their weights. `None` when it has none.
pub fn bytes_per_weight(header: &Value) -> Option<f64> {
    let (mut bytes, mut weights) = (0u128, 0u128);
    for (name, t) in header.as_object()? {
        if name == "__metadata__" {
            continue;
        }
        let size = match t["dtype"].as_str().unwrap_or_default() {
            "F64" => 8,
            "F32" => 4,
            "F16" | "BF16" => 2,
            "F8_E4M3" | "F8_E5M2" => 1,
            _ => continue,
        };
        let n: u128 = t["shape"]
            .as_array()
            .map(|s| s.iter().map(|d| d.as_u64().unwrap_or(0) as u128).product())
            .unwrap_or(0);
        bytes += n * size;
        weights += n;
    }
    (weights > 0).then(|| bytes as f64 / weights as f64)
}

/// [`bytes_per_weight`] of a safetensors file of a repository at a commit, read from its header only (an 8-byte
/// length, then that much JSON) with HTTP Range requests to Hugging Face, never the weights. `secrets`: the user's
/// account, given only for a gated repository (the token goes to Hugging Face only, as in [`repo_with_account`]).
pub async fn stored_bytes_per_weight(
    fetch: Arc<dyn Fetch>,
    secrets: Option<Arc<dyn crate::secrets::Secrets>>,
    repo: &str,
    sha: &str,
    path: &str,
) -> Result<f64, String> {
    let url = file_url(repo, sha, path);
    let read = tokio::task::spawn_blocking(move || {
        let token = match &secrets {
            Some(s) => {
                Some(account_token(s.as_ref(), fetch.as_ref()).map_err(|e| format!("{e:?}"))?)
            }
            None => None,
        };
        let range = |start: u64, end: u64| {
            fetch
                .get_range(&url, token.as_deref(), start, end)
                .map_err(|e| format!("Hugging Face did not answer: {e}"))
        };
        let first = range(0, HEADER_FIRST_READ - 1)?;
        let len = first
            .get(..8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap_or_default()))
            .ok_or("the file is too short to be safetensors")?;
        if len == 0 || len > HEADER_MAX {
            return Err(format!("its header is {len} bytes, more than OVS reads"));
        }
        let header = if 8 + len <= first.len() as u64 {
            first[8..(8 + len) as usize].to_vec()
        } else {
            range(8, 8 + len - 1)?
        };
        serde_json::from_slice::<Value>(&header).map_err(|_| "its header is not JSON".to_string())
    });
    let header = tokio::time::timeout(HUB_TIMEOUT * 2, read)
        .await
        .map_err(|_| "Hugging Face did not answer in time.".to_string())?
        .map_err(|e| e.to_string())??;
    bytes_per_weight(&header).ok_or_else(|| "it holds no floating-point weights".to_string())
}

/// Whether a licence allows commercial use: `Some(true)` for the common permissive ones, `Some(false)` for
/// non-commercial ones, `None` when OVS cannot tell (`other`, custom, missing). A wrapper over
/// [`crate::licence::label`].
pub fn commercial(license: Option<&str>) -> Option<bool> {
    match crate::licence::label(license, None).use_ {
        crate::licence::Use::Commercial => Some(true),
        crate::licence::Use::NonCommercial => Some(false),
        crate::licence::Use::Check => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io;

    struct Canned(Vec<(&'static str, Result<Value, ()>)>);
    impl Fetch for Canned {
        fn get(&self, url: &str) -> io::Result<Vec<u8>> {
            for (part, v) in &self.0 {
                if url.contains(part) {
                    return match v {
                        Ok(v) => Ok(serde_json::to_vec(v).unwrap()),
                        Err(()) => Err(io::Error::other("503")),
                    };
                }
            }
            Err(io::Error::other("no canned answer"))
        }
    }

    #[tokio::test]
    async fn search_reads_models() {
        let f = Arc::new(Canned(vec![(
            "filter=mask-generation",
            Ok(json!([
                {"id": "facebook/sam2.1-hiera-large", "pipeline_tag": "mask-generation", "library_name": "transformers", "gated": false, "downloads": 446227, "likes": 10, "cardData": {"license": "apache-2.0"}},
                {"id": "facebook/sam3", "pipeline_tag": "mask-generation", "library_name": "transformers", "gated": "manual", "downloads": 1515712, "tags": ["license:other"]}
            ])),
        )]));
        let got = search(f, "sam", Some("mask-generation"), 20).await.unwrap();
        assert_eq!(
            got.iter()
                .map(|m| (m.id.as_str(), m.gated, m.license.as_deref()))
                .collect::<Vec<_>>(),
            vec![
                ("facebook/sam2.1-hiera-large", false, Some("apache-2.0")),
                ("facebook/sam3", true, Some("other")),
            ]
        );
    }

    struct Slow;
    impl Fetch for Slow {
        fn get(&self, _url: &str) -> io::Result<Vec<u8>> {
            std::thread::sleep(std::time::Duration::from_secs(2));
            Ok(b"[]".to_vec())
        }
    }

    #[tokio::test]
    async fn a_slow_answer_gives_up_in_time() {
        let started = std::time::Instant::now();
        let e = get_json_within(
            Arc::new(Slow),
            "https://huggingface.co/api/models".into(),
            std::time::Duration::from_millis(100),
        )
        .await
        .unwrap_err();
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "{:?}",
            started.elapsed()
        );
        assert!(e.contains("Hugging Face did not answer"), "{e}");
        assert_eq!(HUB_TIMEOUT, std::time::Duration::from_secs(10));
        // An account's metadata read waits as long as an anonymous one.
        assert_eq!(crate::agent_install::BEARER_READ_TIMEOUT, HUB_TIMEOUT);
    }

    /// Hugging Face's own newest-first is mostly the hour's empty uploads (of its 1,000 newest image models, 16 had
    /// five likes; the studio showed a page of 0-like repositories, 2026-12-14). Newest asks for the most liked of the
    /// last 30 days, keeps the ones made in the last 90 days with at least five likes, newest first. Trending asks for
    /// Hugging Face's trending order.
    #[tokio::test]
    async fn newest_is_the_latest_models_people_noticed_and_trending_is_hugging_faces() {
        let day = std::time::Duration::from_secs(86_400);
        let ago = |n: u32| ovs_project::history::iso_of(std::time::SystemTime::now() - day * n);
        let five = ago(5); // once: two readings of the clock can differ by a millisecond
        let f = Arc::new(Canned(vec![
            (
                "sort=likes30d",
                Ok(json!([
                    {"id": "a/older-favourite", "likes": 900, "createdAt": ago(200)},
                    {"id": "a/liked-last-month", "likes": 40, "createdAt": ago(30)},
                    {"id": "a/empty-today", "likes": 0, "createdAt": ago(0)},
                    {"id": "a/liked-this-week", "likes": 12, "createdAt": five},
                    {"id": "a/no-date", "likes": 50}
                ])),
            ),
            (
                "sort=trendingScore",
                Ok(json!([{"id": "a/hot", "pipeline_tag": "text-to-image", "downloads": 9}])),
            ),
        ]));
        let got = search_by(f.clone(), "", Some("text-to-image"), 20, Sort::Newest)
            .await
            .unwrap();
        assert_eq!(
            got.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["a/liked-this-week", "a/liked-last-month"]
        );
        assert_eq!(got[0].created_at.as_deref(), Some(five.as_str()));
        let hot = search_by(f, "", Some("text-to-image"), 20, Sort::Trending)
            .await
            .unwrap();
        assert_eq!(hot[0].id, "a/hot");
        assert_eq!(Sort::parse(Some("newest")), Sort::Newest);
        assert_eq!(Sort::parse(Some("trending")), Sort::Trending);
        assert_eq!(Sort::parse(None), Sort::Downloads);
        assert_eq!(Sort::parse(Some("anything")), Sort::Downloads);
    }

    #[tokio::test]
    async fn search_failure_is_reported_not_fatal() {
        let f = Arc::new(Canned(vec![("api/models", Err(()))]));
        let e = search(f, "sam", None, 20).await.unwrap_err();
        assert!(e.contains("Hugging Face did not answer"), "{e}");
    }

    #[tokio::test]
    async fn repo_reads_files_and_commit() {
        let f = Arc::new(Canned(vec![(
            "api/models/ZhengPeng7/BiRefNet",
            Ok(
                json!({"id": "ZhengPeng7/BiRefNet", "sha": "abc123", "pipeline_tag": "image-segmentation", "library_name": "birefnet", "gated": false,
                "cardData": {"license": "mit"}, "siblings": [{"rfilename": "birefnet.py", "size": 1000}, {"rfilename": "model.safetensors", "size": 444000000}]}),
            ),
        )]));
        let r = repo(f, "ZhengPeng7/BiRefNet").await.unwrap();
        assert_eq!(r.sha, "abc123");
        assert_eq!(r.files[1], ("model.safetensors".to_string(), 444000000));
    }

    #[test]
    fn commercial_from_license() {
        assert_eq!(commercial(Some("apache-2.0")), Some(true));
        assert_eq!(commercial(Some("MIT")), Some(true));
        assert_eq!(commercial(Some("cc-by-nc-4.0")), Some(false));
        assert_eq!(commercial(Some("other")), None);
        assert_eq!(commercial(None), None);
    }

    #[test]
    fn reads_base_model_and_tags() {
        let one = model_of(&json!({"id": "a/b", "cardData": {"base_model": "org/base"}, "tags": ["gguf", "license:mit"]})).unwrap();
        assert_eq!(one.base_model, vec!["org/base".to_string()]);
        assert_eq!(
            one.tags,
            vec!["gguf".to_string(), "license:mit".to_string()]
        );
        let many =
            model_of(&json!({"id": "a/b", "cardData": {"base_model": ["x/1", "x/2"]}})).unwrap();
        assert_eq!(many.base_model, vec!["x/1".to_string(), "x/2".to_string()]);
        let none = model_of(&json!({"id": "a/b"})).unwrap();
        assert!(none.base_model.is_empty() && none.tags.is_empty());
    }

    #[test]
    fn gguf_names_map_to_precisions() {
        use super::super::family::Precision::*;
        assert_eq!(gguf_precision("flux1-dev-Q8_0.gguf"), Some(Q8));
        assert_eq!(gguf_precision("x-Q6_K.gguf"), Some(Q6));
        assert_eq!(gguf_precision("x-Q5_K_S.gguf"), Some(Q5));
        assert_eq!(gguf_precision("x-Q4_1.gguf"), Some(Q4));
        assert_eq!(gguf_precision("x-BF16.gguf"), None);
        assert_eq!(gguf_precision("x-IQ2_XS.gguf"), None);
        assert_eq!(gguf_precision("x-q8_0.gguf"), Some(Q8));
        assert_eq!(gguf_precision("X-Q4_K_M.GGUF"), Some(Q4));
        assert_eq!(gguf_precision("x-Q5_K_M.gguf"), Some(Q5));
        assert_eq!(gguf_precision("x.Q5_0.gguf"), Some(Q5));
        for n in [
            "Q4_K_L", "Q6_K_L", "Q5_K_L", "Q4_K_XL", "Q4_0_4_4", "Q8_K", "Q4_K",
        ] {
            assert_eq!(gguf_precision(&format!("x-{n}.gguf")), None, "{n}");
        }
        assert_eq!(gguf_precision("model.safetensors"), None);
        // A quant name after an underscore (city96's Wan files), but not one glued to another name or number.
        assert_eq!(gguf_precision("Wan2.1_T2V_14B_Q4_K_M.gguf"), Some(Q4));
        assert_eq!(gguf_precision("sub/dir/wan_q8_0.gguf"), Some(Q8));
        for n in ["x_Q4_0_4_4", "x-IQ4_0", "xq8_0", "x_Q4_K_Mx", "x-Q4_K_S2"] {
            assert_eq!(gguf_precision(&format!("{n}.gguf")), None, "{n}");
        }
        assert_eq!(gguf_quant("x_Q4_K_S.gguf"), Some(("q4_k_s", Q4)));
    }

    #[tokio::test]
    async fn only_matching_ggufs_become_versions() {
        let f = Arc::new(Canned(vec![(
            "filter=base_model%3Aquantized%3Aorg%2Fbase",
            Ok(json!([
                {"id": "q/ok", "cardData": {"base_model": "org/base"}},
                {"id": "q/other", "cardData": {"base_model": ["org/else"]}}
            ])),
        )]));
        let got = quantized_of(f, "org/base").await.unwrap();
        assert_eq!(
            got.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            vec!["q/ok"]
        );
    }

    #[test]
    fn bytes_per_weight_reads_the_float_tensors() {
        let fp32 = json!({"__metadata__": {"format": "pt"},
            "a.weight": {"dtype": "F32", "shape": [4, 8], "data_offsets": [0, 128]},
            "b.bias": {"dtype": "F32", "shape": [8], "data_offsets": [128, 160]},
            "ids": {"dtype": "I64", "shape": [1000], "data_offsets": [160, 8160]}});
        assert_eq!(bytes_per_weight(&fp32), Some(4.0));
        let bf16 = json!({"x": {"dtype": "BF16", "shape": [10], "data_offsets": [0, 20]}});
        assert_eq!(bytes_per_weight(&bf16), Some(2.0));
        // Mostly bf16 with fp32 norms: in between, weighted by size.
        let mixed = json!({"w": {"dtype": "BF16", "shape": [3, 100]}, "n": {"dtype": "F32", "shape": [100]}});
        assert_eq!(bytes_per_weight(&mixed), Some(2.5));
        assert_eq!(
            bytes_per_weight(&json!({"ids": {"dtype": "I32", "shape": [3]}})),
            None
        );
    }

    /// A safetensors file served by byte ranges; every range asked is kept.
    struct Ranged(Vec<u8>, std::sync::Mutex<Vec<(u64, u64, Option<String>)>>);
    impl Fetch for Ranged {
        fn get(&self, _url: &str) -> io::Result<Vec<u8>> {
            Err(io::Error::other("the whole file must not be read"))
        }
        fn get_range(
            &self,
            url: &str,
            token: Option<&str>,
            start: u64,
            end: u64,
        ) -> io::Result<Vec<u8>> {
            assert!(
                url.starts_with("https://huggingface.co/org/base/resolve/abc/"),
                "{url}"
            );
            self.1
                .lock()
                .unwrap()
                .push((start, end, token.map(str::to_string)));
            let end = (end as usize).min(self.0.len() - 1);
            Ok(self.0[start as usize..=end].to_vec())
        }
    }

    fn safetensors(header: &Value, data: usize) -> Vec<u8> {
        let h = serde_json::to_vec(header).unwrap();
        let mut out = (h.len() as u64).to_le_bytes().to_vec();
        out.extend(h);
        out.extend(std::iter::repeat_n(0u8, data));
        out
    }

    #[tokio::test]
    async fn a_files_dtype_is_read_from_its_header_only() {
        // A small header: one read.
        let small = safetensors(
            &json!({"w": {"dtype": "F32", "shape": [2, 2], "data_offsets": [0, 16]}}),
            16,
        );
        let f = Arc::new(Ranged(small, Default::default()));
        let got = stored_bytes_per_weight(
            f.clone(),
            None,
            "org/base",
            "abc",
            "transformer/x.safetensors",
        )
        .await;
        assert_eq!(got, Ok(4.0));
        assert_eq!(*f.1.lock().unwrap(), vec![(0, HEADER_FIRST_READ - 1, None)]);
        // A header bigger than the first read: the rest is asked for, exactly.
        let mut big = serde_json::Map::new();
        for i in 0..6000 {
            big.insert(
                format!("blocks.{i}.weight"),
                json!({"dtype": "BF16", "shape": [64, 64], "data_offsets": [0, 8192]}),
            );
        }
        let bytes = safetensors(&Value::Object(big), 10);
        let len = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        assert!(len > HEADER_FIRST_READ);
        let f = Arc::new(Ranged(bytes, Default::default()));
        let got =
            stored_bytes_per_weight(f.clone(), None, "org/base", "abc", "unet/y.safetensors").await;
        assert_eq!(got, Ok(2.0));
        assert_eq!(f.1.lock().unwrap()[1], (8, 8 + len - 1, None));
        // Not safetensors, or a fetcher without ranges: an error, never a guess.
        let f = Arc::new(Ranged(vec![255; 64], Default::default()));
        assert!(
            stored_bytes_per_weight(f, None, "org/base", "abc", "a.safetensors")
                .await
                .is_err()
        );
        let f = Arc::new(Canned(vec![]));
        assert!(
            stored_bytes_per_weight(f, None, "org/base", "abc", "a.safetensors")
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn file_json_reads_model_index() {
        let f = Arc::new(Canned(vec![(
            "org/base/resolve/abc/model_index.json",
            Ok(json!({"_class_name": "FluxPipeline"})),
        )]));
        let v = file_json(f, "org/base", "abc", "model_index.json")
            .await
            .unwrap();
        assert_eq!(v["_class_name"], "FluxPipeline");
    }
}
