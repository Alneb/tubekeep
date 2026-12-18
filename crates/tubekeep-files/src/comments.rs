//! Comments kept over time. The download keeps a first, light pass; a later, deeper pass is **merged** into
//! it, never written over it: a comment YouTube no longer shows (deleted, held, or simply not reached this
//! time) stays, and an edited comment keeps its earlier text. Each comment carries tubekeep's own marks:
//!
//! - `_first_seen` / `_last_seen`: unix seconds of the passes that saw it (absent `_first_seen`: since the
//!   download). A comment whose `_last_seen` is older than the latest pass was not seen by it — which is *not*
//!   proof it was deleted, because a capped pass does not reach every comment.
//! - `_edits`: `[{text, until}]`, earlier texts of an edited comment.
//!
//! The file stays yt-dlp's flat list, so anything that reads yt-dlp's comments still reads it.

use crate::player::read_zst;
use crate::{Entry, FilesError, Library, write_zst};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

/// What a merge did, for the log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Merged {
    /// Comments kept before.
    pub before: usize,
    /// Comments this pass brought.
    pub fetched: usize,
    /// New to the library.
    pub added: usize,
    /// Kept from before but not seen by this pass.
    pub unseen: usize,
    /// Seen again with a different text.
    pub edited: usize,
}

/// Merges `fresh` (one pass, yt-dlp's list) into `old` at `now`. The pass's order comes first (YouTube's
/// ranking today), then what it did not see, in its earlier order.
pub fn merge(old: Vec<Value>, fresh: Vec<Value>, now: i64) -> (Vec<Value>, Merged) {
    let id = |c: &Value| c.get("id").and_then(Value::as_str).map(str::to_owned);
    let mut stats = Merged { before: old.len(), fetched: fresh.len(), ..Merged::default() };
    let mut old_by_id: HashMap<String, Value> = HashMap::new();
    let mut old_order = Vec::new();
    for c in old {
        if let Some(k) = id(&c) {
            old_order.push(k.clone());
            old_by_id.insert(k, c);
        }
    }
    let mut out = Vec::with_capacity(old_by_id.len() + fresh.len());
    let mut seen = HashSet::new();
    for mut c in fresh {
        let Some(k) = id(&c) else { continue };
        if !seen.insert(k.clone()) {
            continue;
        }
        let obj = c.as_object_mut().expect("a comment with an id is an object");
        match old_by_id.remove(&k) {
            Some(prev) => {
                let p = prev.as_object().cloned().unwrap_or_default();
                // Carry tubekeep's marks over; record an edit.
                for key in ["_first_seen", "_edits"] {
                    if let Some(v) = p.get(key) {
                        obj.insert(key.into(), v.clone());
                    }
                }
                let (was, now_text) = (p.get("text").and_then(Value::as_str), obj.get("text").and_then(Value::as_str));
                if let (Some(was), Some(t)) = (was, now_text)
                    && was != t
                {
                    stats.edited += 1;
                    let edits = obj.entry("_edits").or_insert_with(|| json!([]));
                    if let Some(a) = edits.as_array_mut() {
                        a.push(json!({ "text": was, "until": now }));
                    }
                }
            }
            None => {
                stats.added += 1;
                obj.insert("_first_seen".into(), json!(now));
            }
        }
        obj.insert("_last_seen".into(), json!(now));
        out.push(c);
    }
    for k in old_order {
        if let Some(c) = old_by_id.remove(&k) {
            stats.unseen += 1;
            out.push(c);
        }
    }
    (out, stats)
}

impl Library {
    /// Merges a comment pass into `<stem>.comments.json.zst` and notes the deep pass in `.tubekeep.json`
    /// (`at`: RFC 3339). Returns the updated entry and what the merge did.
    pub fn merge_comments(&self, entry: &Entry, fresh: Vec<Value>, now: i64, at: &str) -> Result<(Entry, Merged), FilesError> {
        let dir = self.video_dir(entry);
        let path = dir.join(format!("{}.comments.json.zst", entry.stem));
        let old = match read_zst(&path)? {
            Some(b) => match serde_json::from_slice::<Value>(&b).map_err(|source| FilesError::Json { path: path.clone(), source })? {
                Value::Array(a) => a,
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        let (all, stats) = merge(old, fresh, now);
        let mut next = entry.clone();
        if !all.is_empty() {
            write_zst(&path, &serde_json::to_vec(&all).map_err(|source| FilesError::Json { path: path.clone(), source })?)?;
            next.has_comments = true;
        }
        next.state.comments_deep_at = Some(at.to_owned());
        let state_path = dir.join(format!("{}.tubekeep.json", entry.stem));
        let bytes = serde_json::to_vec_pretty(&next.state).map_err(|source| FilesError::Json { path: state_path.clone(), source })?;
        crate::write_atomic(&state_path, &bytes)?;
        Ok((next, stats))
    }
}

/// Keeps only objects: yt-dlp's `comments` value, or nothing.
pub fn from_info(v: Option<Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) => a.into_iter().filter(Value::is_object).collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(id: &str, text: &str) -> Value {
        json!({ "id": id, "parent": "root", "text": text })
    }

    #[test]
    fn a_deeper_pass_adds_and_never_drops() {
        let old = vec![c("a", "first"), c("b", "kept, then deleted on YouTube")];
        let (all, m) = merge(old, vec![c("a", "first (edited)"), c("z", "new")], 1000);
        let ids: Vec<&str> = all.iter().filter_map(|x| x["id"].as_str()).collect();
        assert_eq!(ids, ["a", "z", "b"], "this pass's order, then what it did not see");
        assert_eq!(m, Merged { before: 2, fetched: 2, added: 1, unseen: 1, edited: 1 });
        assert_eq!(all[0]["_edits"], json!([{ "text": "first", "until": 1000 }]));
        assert_eq!((all[0]["_last_seen"].clone(), all[0].get("_first_seen")), (json!(1000), None), "from the download: no first-seen mark");
        assert_eq!(all[1]["_first_seen"], json!(1000));
        assert_eq!(all[2].get("_last_seen"), None, "not seen by this pass: kept as it was");

        // A second pass later keeps the earlier edit and first-seen marks.
        let (again, m2) = merge(all, vec![c("z", "new"), c("a", "first (edited)")], 2000);
        assert_eq!(m2.added + m2.edited, 0);
        let z = again.iter().find(|x| x["id"] == "z").expect("z");
        assert_eq!((z["_first_seen"].clone(), z["_last_seen"].clone()), (json!(1000), json!(2000)));
        assert_eq!(again.iter().find(|x| x["id"] == "a").expect("a")["_edits"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn duplicates_and_junk_in_a_pass_are_ignored() {
        let (all, m) = merge(Vec::new(), vec![c("a", "x"), c("a", "x"), json!({"text": "no id"})], 5);
        assert_eq!((all.len(), m.added), (1, 1));
        assert!(from_info(Some(json!([1, {"id": "q"}]))).len() == 1);
        assert!(from_info(None).is_empty());
    }
}
