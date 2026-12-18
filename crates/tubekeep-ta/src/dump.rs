//! The TubeArchivist dump: one `<index>.ndjson.zst` per Elasticsearch index, one `{"_id", "_source"}` per
//! line. [`export`] writes it from a running TA (reads only); [`Dump::read`] loads it, except the comments,
//! which are streamed ([`Dump::each_comment_doc`]): TA's comment index is the biggest by far.

use crate::TaError;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The indices an import reads, in TA's names. `ta_subtitle` is left out: it is a search index of the
/// subtitle files, which are copied themselves.
pub const INDICES: [&str; 6] = ["ta_config", "ta_channel", "ta_video", "ta_playlist", "ta_download", "ta_comment"];

/// Documents per scroll page. Comment documents hold a whole video's comments each, so they come in
/// smaller pages.
fn page_size(index: &str) -> u32 {
    if index == "ta_comment" { 50 } else { 500 }
}

fn file(dir: &Path, index: &str) -> PathBuf {
    dir.join(format!("{index}.ndjson.zst"))
}

/// Where TA's Elasticsearch is and how to sign in. The password is never printed.
pub struct Es {
    pub url: String,
    pub user: String,
    pub password: String,
}

impl Es {
    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(300))).http_status_as_error(false).build().into()
    }

    fn auth(&self) -> String {
        format!("Basic {}", base64(format!("{}:{}", self.user, self.password).as_bytes()))
    }

    /// A read-only request: `_search` with a scroll, `_search/scroll`, and clearing the scroll at the end.
    fn post(&self, path: &str, body: &Value) -> Result<Value, TaError> {
        let url = format!("{}/{path}", self.url.trim_end_matches('/'));
        let mut r = Self::agent()
            .post(&url)
            .header("Authorization", &self.auth())
            .send_json(body)
            .map_err(|e| TaError::Es(format!("{path}: {e}")))?;
        let status = r.status().as_u16();
        let v: Value = r
            .body_mut()
            .with_config()
            .limit(1 << 31)
            .read_json()
            .map_err(|e| TaError::Es(format!("{path}: HTTP {status}, unreadable answer: {e}")))?;
        if status != 200 {
            let reason = v.pointer("/error/reason").and_then(Value::as_str).unwrap_or("");
            return Err(TaError::Es(format!("{path}: HTTP {status} {reason}")));
        }
        Ok(v)
    }

    fn clear(&self, scroll_id: &str) {
        let url = format!("{}/_search/scroll", self.url.trim_end_matches('/'));
        let _ =
            Self::agent().delete(&url).header("Authorization", &self.auth()).force_send_body().send_json(json!({"scroll_id": scroll_id}));
    }
}

/// Copies every index in [`INDICES`] into `out` (created if needed). Reads only. `progress` gets
/// `(index, documents so far)` after each page. Returns the document count per index.
pub fn export(es: &Es, out: &Path, progress: &mut dyn FnMut(&str, u64)) -> Result<Vec<(String, u64)>, TaError> {
    fs::create_dir_all(out).map_err(|e| TaError::Io(out.to_owned(), e))?;
    let mut counts = Vec::new();
    for index in INDICES {
        let path = file(out, index);
        let tmp = path.with_extension("partial");
        let f = fs::File::create(&tmp).map_err(|e| TaError::Io(tmp.clone(), e))?;
        let mut z = zstd::Encoder::new(f, 9).map_err(|e| TaError::Io(tmp.clone(), e))?;
        let mut n = 0u64;
        let mut page = es.post(&format!("{index}/_search?scroll=5m"), &json!({"size": page_size(index), "sort": ["_doc"]}))?;
        loop {
            let scroll_id = page.get("_scroll_id").and_then(Value::as_str).map(str::to_owned);
            let hits = page.pointer("/hits/hits").and_then(Value::as_array).cloned().unwrap_or_default();
            if hits.is_empty() {
                if let Some(id) = &scroll_id {
                    es.clear(id);
                }
                break;
            }
            for h in &hits {
                let line = json!({"_id": h.get("_id"), "_source": h.get("_source")});
                serde_json::to_writer(&mut z, &line).map_err(|e| TaError::Io(tmp.clone(), e.into()))?;
                z.write_all(b"\n").map_err(|e| TaError::Io(tmp.clone(), e))?;
                n += 1;
            }
            progress(index, n);
            let Some(id) = scroll_id else { break };
            page = es.post("_search/scroll", &json!({"scroll": "5m", "scroll_id": id}))?;
        }
        z.finish().map_err(|e| TaError::Io(tmp.clone(), e))?;
        fs::rename(&tmp, &path).map_err(|e| TaError::Io(path.clone(), e))?;
        counts.push((index.to_owned(), n));
    }
    Ok(counts)
}

/// Every document of one index file, in order: `(_id, _source)`. A missing file is an error (the dump is
/// incomplete), a malformed line too.
fn each(dir: &Path, index: &str, f: &mut dyn FnMut(String, Value) -> Result<(), TaError>) -> Result<(), TaError> {
    let path = file(dir, index);
    let fh = fs::File::open(&path).map_err(|e| TaError::Io(path.clone(), e))?;
    let z = zstd::Decoder::new(fh).map_err(|e| TaError::Io(path.clone(), e))?;
    for (i, line) in BufReader::new(z).lines().enumerate() {
        let line = line.map_err(|e| TaError::Io(path.clone(), e))?;
        if line.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(&line).map_err(|e| TaError::Dump(format!("{}:{}: {e}", path.display(), i + 1)))?;
        let id = v.get("_id").and_then(Value::as_str).unwrap_or("").to_owned();
        f(id, v.get("_source").cloned().unwrap_or(Value::Null))?;
    }
    Ok(())
}

/// Everything but the comments, in memory (a few tens of MB for thousands of videos).
pub struct Dump {
    pub dir: PathBuf,
    /// `appsettings` and the per-user `user_<n>` documents, by id.
    pub config: HashMap<String, Value>,
    pub channels: Vec<Value>,
    pub videos: Vec<Value>,
    pub playlists: Vec<Value>,
    pub downloads: Vec<Value>,
}

impl Dump {
    pub fn read(dir: &Path) -> Result<Dump, TaError> {
        let mut d = Dump {
            dir: dir.to_owned(),
            config: HashMap::new(),
            channels: Vec::new(),
            videos: Vec::new(),
            playlists: Vec::new(),
            downloads: Vec::new(),
        };
        each(dir, "ta_config", &mut |id, v| {
            d.config.insert(id, v);
            Ok(())
        })?;
        for (index, into) in [
            ("ta_channel", &mut d.channels),
            ("ta_video", &mut d.videos),
            ("ta_playlist", &mut d.playlists),
            ("ta_download", &mut d.downloads),
        ] {
            each(dir, index, &mut |_, v| {
                into.push(v);
                Ok(())
            })?;
        }
        Ok(d)
    }

    pub fn appsettings(&self) -> Option<&Value> {
        self.config.get("appsettings").map(|v| v.get("config").unwrap_or(v))
    }

    /// Streams the comment documents (one per video).
    pub fn each_comment_doc(&self, f: &mut dyn FnMut(Value) -> Result<(), TaError>) -> Result<(), TaError> {
        each(&self.dir, "ta_comment", &mut |_, v| f(v))
    }

    /// The dump's files, for keeping a copy with the library.
    pub fn files(dir: &Path) -> Vec<PathBuf> {
        INDICES.iter().map(|i| file(dir, i)).filter(|p| p.exists()).collect()
    }

    /// Writes a dump from documents (tests, and hand-made fixtures).
    pub fn write(dir: &Path, index: &str, docs: &[(String, Value)]) -> Result<(), TaError> {
        fs::create_dir_all(dir).map_err(|e| TaError::Io(dir.to_owned(), e))?;
        let path = file(dir, index);
        let mut text = String::new();
        for (id, v) in docs {
            text.push_str(&json!({"_id": id, "_source": v}).to_string());
            text.push('\n');
        }
        let packed = zstd::encode_all(text.as_bytes(), 3).map_err(|e| TaError::Io(path.clone(), e))?;
        fs::write(&path, packed).map_err(|e| TaError::Io(path, e))
    }
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_matches_the_rfc() {
        assert_eq!(super::base64(b"elastic:pw"), "ZWxhc3RpYzpwdw==");
        assert_eq!(super::base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(super::base64(b"fo"), "Zm8=");
    }
}
