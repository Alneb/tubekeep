//! API v1 end to end: the real router, a real SQLite index and library folder, a fake YouTube.

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;
use tubekeep_core::{Keep, YtVideoId};
use tubekeep_files::{Entry, SubtitleFile, UserState};
use tubekeep_jobs::Sources;
use tubekeep_net::{NetError, Segment, Votes};
use tubekeep_server::{Auth, Proxy, START_HEADER, ServerConfig, build};
use tubekeep_ytdlp::{CommentPass, DownloadPlan, Probe, Progress, VideoInfo, YtError};

/// YouTube as seen with yt-dlp missing: every call fails with a setup error, except a listing of jawed's
/// channel (what subscribing asks for), which answers with the zoo video (in the library) and a new one.
struct NoYtDlp;

impl Sources for NoYtDlp {
    fn probe(&self, _: &YtVideoId, _: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
        Err(YtError::NotInstalled("yt-dlp".into()))
    }
    fn download(&self, _: &DownloadPlan, _: &Path, _: &dyn Fn() -> bool, _: &mut dyn FnMut(Progress)) -> Result<(), YtError> {
        Err(YtError::NotInstalled("yt-dlp".into()))
    }
    fn sponsorblock(&self, _: &YtVideoId) -> Result<Vec<Segment>, NetError> {
        Ok(Vec::new())
    }
    fn votes(&self, _: &YtVideoId) -> Result<Option<Votes>, NetError> {
        Ok(None)
    }
    fn subtitles(&self, _: &DownloadPlan, _: &std::path::Path) -> Result<(), YtError> {
        Ok(())
    }
    fn metadata(&self, _: &YtVideoId, _: Option<tubekeep_ytdlp::CommentPass<'_>>) -> Result<Probe, YtError> {
        Err(YtError::NotInstalled("yt-dlp".into()))
    }
    fn thumbnail(&self, _: &str) -> Result<Option<Vec<u8>>, NetError> {
        Ok(None)
    }
    fn list(&self, url: &str, _: Option<u32>) -> Result<tubekeep_ytdlp::Listing, YtError> {
        if !url.contains("UC4QobU6STFB0P71PMvOGN5A") && !url.contains("@jawed") {
            return Err(YtError::NotInstalled("yt-dlp".into()));
        }
        let listed =
            |id: &str| tubekeep_ytdlp::Listed { id: id.parse().expect("id"), title: format!("t {id}"), not_yet: false, unavailable: false };
        Ok(tubekeep_ytdlp::Listing {
            title: "jawed - Videos".into(),
            channel_id: Some("UC4QobU6STFB0P71PMvOGN5A".parse().expect("c")),
            channel: Some("jawed".into()),
            handle: Some("jawed".into()),
            entries: vec![listed("jNQXAC9IVRw"), listed("dQw4w9WgXcQ")],
            ..Default::default()
        })
    }
}

const DIR: &str = "jawed [UC4QobU6STFB0P71PMvOGN5A]";
const STEM: &str = "2005-04-24 Me at the zoo [jNQXAC9IVRw]";
/// 1000 bytes the Range tests can check exactly.
fn media_bytes() -> Vec<u8> {
    (0..1000u32).map(|i| (i % 251) as u8).collect()
}

struct World {
    _dir: tempfile::TempDir,
    router: Router,
}

fn world(admins: &[&str]) -> World {
    world_auth(Auth::Proxy(Proxy { admins: admins.iter().map(|s| (*s).to_owned()).collect(), ..Proxy::default() }))
}

/// In login mode the index starts with `root` (administrator) and `sam`, both with password `password-<name>`.
fn world_auth(auth: Auth) -> World {
    let dir = tempfile::tempdir().expect("tempdir");
    let lib = dir.path().join("library");
    std::fs::create_dir_all(lib.join(DIR)).expect("mkdir");
    std::fs::write(lib.join(DIR).join("poster.jpg"), b"avatar").expect("poster");
    std::fs::write(lib.join(DIR).join(format!("{STEM}.mkv")), media_bytes()).expect("media");
    std::fs::write(lib.join(DIR).join(format!("{STEM}-thumb.jpg")), b"jpeg").expect("thumb");
    let cfg = ServerConfig {
        library: lib.clone(),
        db: None,
        listen: "127.0.0.1:0".parse().expect("addr"),
        auth: auth.clone(),
        cookies: None,
        pot: None,
    };
    // The index gets its row the way a download would leave it.
    let store = tubekeep_store::Store::open(&tubekeep_files::Library::new(&lib).index_db()).or_else(|_| {
        std::fs::create_dir_all(lib.join(".tubekeep")).expect("mkdir");
        tubekeep_store::Store::open(&tubekeep_files::Library::new(&lib).index_db())
    });
    let store = store.expect("store");
    let info = VideoInfo::from_json(&json!({
        "id": "jNQXAC9IVRw", "title": "Me at the zoo", "description": "elephants", "channel": "jawed",
        "channel_id": "UC4QobU6STFB0P71PMvOGN5A", "upload_date": "20050424", "duration": 19,
        "availability": "public", "tags": ["zoo"]
    }))
    .expect("info");
    store
        .upsert(&Entry {
            info,
            channel_dir: DIR.into(),
            stem: STEM.into(),
            media_ext: Some("mkv".into()),
            subtitles: vec![SubtitleFile { lang: "en".into(), auto: false, original_ext: "json3".into(), converted: true }],
            has_comments: false,
            has_live_chat: false,
            imported_from: None,
            state: UserState { keep: Keep::Archive, added_at: "2026-12-07T00:00:00Z".into(), comments_deep_at: None },
            history: Vec::new(),
        })
        .expect("upsert");
    if matches!(auth, Auth::Login) {
        for (name, admin) in [("root", true), ("sam", false)] {
            let h = tubekeep_server::login::hash_password(&format!("password-{name}")).expect("hash");
            assert!(store.user_add(name, &h, admin, "2026-12-08T00:00:00Z").expect("user"));
        }
    }
    let (router, _) = build(&cfg, Arc::new(NoYtDlp)).expect("build");
    World { _dir: dir, router }
}

impl World {
    async fn call(
        &self,
        method: &str,
        uri: &str,
        user: Option<&str>,
        body: Option<Value>,
        extra: &[(&str, &str)],
    ) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let mut b = Request::builder().method(method).uri(uri);
        if let Some(u) = user {
            b = b.header("remote-user", u);
        }
        for (k, v) in extra {
            b = b.header(*k, *v);
        }
        let req = match body {
            Some(v) => b.header(header::CONTENT_TYPE, "application/json").body(Body::from(v.to_string())),
            None => b.body(Body::empty()),
        }
        .expect("request");
        let resp = self.router.clone().oneshot(req).await.expect("response");
        let (parts, body) = resp.into_parts();
        (parts.status, parts.headers, body.collect().await.expect("body").to_bytes().to_vec())
    }

    async fn json(&self, method: &str, uri: &str, user: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (s, _, b) = self.call(method, uri, Some(user), body, &[]).await;
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn who_is_asking() {
    let w = world(&["admin"]);
    let (s, h, _) = w.call("GET", "/health", None, None, &[]).await;
    assert_eq!(s, StatusCode::OK, "health needs no user");
    assert!(h.get(START_HEADER).is_some(), "every response carries the start timestamp");

    let (s, _, b) = w.call("GET", "/api/v1/me", None, None, &[]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "no proxy user: refused");
    assert!(String::from_utf8_lossy(&b).contains("\"error\""));
    assert_eq!(w.json("GET", "/api/v1/me", "alex", None).await.1, json!({"name": "alex", "admin": false}));
    assert_eq!(w.json("GET", "/api/v1/me", "admin", None).await.1, json!({"name": "admin", "admin": true}));
    let (s, _) = w.json("POST", "/api/v1/tasks/download", "alex", None).await;
    assert_eq!(s, StatusCode::FORBIDDEN, "only administrators start the runner");
    assert_eq!(w.json("DELETE", "/api/v1/tasks/holdoff", "alex", None).await.0, StatusCode::FORBIDDEN, "nor end YouTube's hold-off");
    assert_eq!(w.json("DELETE", "/api/v1/tasks/holdoff", "admin", None).await, (StatusCode::OK, json!({"lifted": false})), "none in force");
}

#[tokio::test]
async fn library_video_and_progress() {
    let w = world(&[]);
    let (s, list) = w.json("GET", "/api/v1/videos", "alex", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!((list["total"].clone(), list["items"][0]["id"].clone()), (json!(1), json!("jNQXAC9IVRw")));
    assert_eq!(list["items"][0]["media_url"], "/media/jNQXAC9IVRw");
    assert_eq!(list["items"][0]["bytes"], Value::Null, "the file has not been read yet");
    let store = tubekeep_store::Store::open(&tubekeep_files::Library::new(w._dir.path().join("library")).index_db()).expect("store");
    store
        .media_info_put(
            &"jNQXAC9IVRw".parse().expect("id"),
            &tubekeep_store::MediaInfoRow { rel: "x.mkv".into(), size_bytes: 1000, info: "{}".into() },
            &tubekeep_store::MediaSummary { container: "mkv".into(), vcodec: Some("av1".into()), height: Some(1080), acodec: None },
            "2026-12-20T00:00:00Z",
        )
        .expect("put");
    let card = w.json("GET", "/api/v1/videos", "alex", None).await.1["items"][0].clone();
    assert_eq!((card["bytes"].clone(), card["height"].clone(), card["vcodec"].clone()), (json!(1000), json!(1080), json!("av1")));
    assert_eq!(w.json("GET", "/api/v1/videos?kind=short", "alex", None).await.1["total"], 0);
    assert_eq!(w.json("GET", "/api/v1/videos?kind=nope", "alex", None).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(w.json("GET", "/api/v1/videos?gone=true", "alex", None).await.1["total"], 0);

    let (s, v) = w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "alex", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(
        (v["title"].clone(), v["subtitles"][0]["lang"].clone(), v["me"]["position_s"].clone()),
        (json!("Me at the zoo"), json!("en"), json!(0.0))
    );
    assert_eq!(w.json("GET", "/api/v1/videos/aaaaaaaaaaa", "alex", None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.json("GET", "/api/v1/videos/bad", "alex", None).await.0, StatusCode::BAD_REQUEST);

    let (s, p) = w.json("POST", "/api/v1/videos/jNQXAC9IVRw/progress", "alex", Some(json!({"position_s": 8.0}))).await;
    assert_eq!((s, p), (StatusCode::OK, json!({"watched": false})));
    assert_eq!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "alex", None).await.1["me"]["position_s"], 8.0);
    assert_eq!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "sam", None).await.1["me"]["position_s"], 0.0, "progress is per user");
    assert_eq!(w.json("GET", "/api/v1/continue", "alex", None).await.1[0]["id"], "jNQXAC9IVRw");
    let h = w.json("GET", "/api/v1/history?size=10", "alex", None).await.1;
    assert_eq!((h["items"][0]["id"].as_str(), h["total"].as_u64()), (Some("jNQXAC9IVRw"), Some(1)), "history: per user, paged");
    assert_eq!(w.json("GET", "/api/v1/history", "sam", None).await.1["total"], 0);
    w.json("PUT", "/api/v1/videos/jNQXAC9IVRw/watched", "alex", Some(json!({"watched": true}))).await;
    assert_eq!(w.json("GET", "/api/v1/videos?watched=true", "alex", None).await.1["items"][0]["id"], "jNQXAC9IVRw");
    assert_eq!(w.json("GET", "/api/v1/videos?watched=true", "sam", None).await.1["total"], 0, "watched is the asker's");
    assert_eq!(w.json("GET", "/api/v1/videos?sort=title", "sam", None).await.0, StatusCode::OK);
    assert_eq!(w.json("GET", "/api/v1/videos?sort=random", "sam", None).await.0, StatusCode::BAD_REQUEST);
    let sug = w.json("GET", "/api/v1/suggest?q=x", "sam", None).await.1;
    assert_eq!(sug, json!({"channels": [], "videos": []}), "one letter: nothing yet");
    let (s, _) = w.json("PUT", "/api/v1/videos/jNQXAC9IVRw/later", "sam", Some(json!({"later": true}))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(w.json("GET", "/api/v1/later", "sam", None).await.1["items"][0]["id"], "jNQXAC9IVRw");
    assert_eq!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "sam", None).await.1["later"], true);
    assert_eq!(w.json("GET", "/api/v1/later", "alex", None).await.1["total"], 0, "watch later is per user");
    w.json("PUT", "/api/v1/videos/jNQXAC9IVRw/later", "sam", Some(json!({"later": false}))).await;
    assert_eq!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "sam", None).await.1["later"], false);
    let (s, _) = w.json("POST", "/api/v1/videos/jNQXAC9IVRw/progress", "alex", Some(json!({"position_s": -1}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _, _) = w.call("PUT", "/api/v1/videos/jNQXAC9IVRw/watched", Some("alex"), Some(json!({"watched": true})), &[]).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "alex", None).await.1["me"]["watched_at"].is_string());

    let st = w.json("GET", "/api/v1/stats", "alex", None).await.1;
    assert_eq!((st["videos"].clone(), st["channels"].clone(), st["seconds"].clone()), (json!(1), json!(1), json!(19)));
    let ch = w.json("GET", "/api/v1/channels", "alex", None).await.1;
    assert_eq!(ch["items"][0]["videos"], 1);
    assert_eq!(w.json("GET", "/api/v1/channels/UC4QobU6STFB0P71PMvOGN5A", "alex", None).await.1["name"], "jawed");
}

#[tokio::test]
async fn search_speaks_tas_syntax() {
    let w = world(&[]);
    let r = w.json("GET", "/api/v1/search?q=elephants", "alex", None).await.1;
    assert_eq!((r["scope"].clone(), r["videos"]["total"].clone()), (json!("all"), json!(1)));
    let r = w.json("GET", "/api/v1/search?q=elephan", "alex", None).await.1;
    assert_eq!(r["videos"]["total"], 1, "a word finds the longer words it starts");
    let r = w.json("GET", "/api/v1/search?q=channel:jaw", "alex", None).await.1;
    assert_eq!((r["channels"]["total"].clone(), r["videos"].clone()), (json!(1), Value::Null));
    let r = w.json("GET", "/api/v1/search?q=video:%20channel:jawed%20active:no", "alex", None).await.1;
    assert_eq!(r["videos"]["total"], 0, "jawed's video is still public");
    let r = w.json("GET", "/api/v1/search?q=full:%20hello", "alex", None).await.1;
    assert_eq!(r["transcripts"]["total"], 0);
    assert!(r["notes"][0].as_str().unwrap_or_default().contains("still being built (0 of 1"), "{r}");
    // The subtitle file appears and the indexer reads it (the server pokes its thread; here it runs directly).
    let lib = tubekeep_files::Library::new(w._dir.path().join("library"));
    std::fs::write(
        lib.root.join(DIR).join(format!("{STEM}.en.vtt")),
        "WEBVTT\n\n00:00:04.500 --> 00:00:06.000\nthe cool thing about these guys\n",
    )
    .expect("vtt");
    let store = tubekeep_store::Store::open(&lib.index_db()).expect("store");
    assert_eq!(tubekeep_jobs::index_transcripts(&lib, &store, &|| false).expect("index").indexed, 1);
    let r = w.json("GET", "/api/v1/search?q=full:%20cool%20guy%20lang:en", "alex", None).await.1;
    assert_eq!((r["transcripts"]["total"].clone(), r["notes"].clone()), (json!(1), json!([])), "{r}");
    let hit = &r["transcripts"]["items"][0];
    assert_eq!(
        (hit["video"]["id"].clone(), hit["start_s"].clone(), hit["text"].clone()),
        (json!("jNQXAC9IVRw"), json!(4.5), json!("the cool thing about these guys"))
    );
    assert_eq!(
        w.json("GET", "/api/v1/search?q=full:%20cool%20source:auto", "alex", None).await.1["transcripts"]["total"],
        0,
        "a written track"
    );
    let r = w.json("GET", "/api/v1/search?q=channel:%20subscribed:no", "alex", None).await.1;
    assert_eq!(
        (r["channels"]["total"].clone(), r["notes"].clone()),
        (json!(1), json!([])),
        "no subscriptions: jawed is not subscribed; {r}"
    );
    let r = w.json("GET", "/api/v1/search?q=channel:%20subscribed:yes", "alex", None).await.1;
    assert_eq!(r["channels"]["total"], 0);
}

#[tokio::test]
async fn media_streams_with_ranges() {
    let w = world(&[]);
    let (s, h, b) = w.call("GET", "/media/jNQXAC9IVRw", Some("alex"), None, &[]).await;
    assert_eq!((s, b.len()), (StatusCode::OK, 1000));
    assert_eq!(h.get(header::ACCEPT_RANGES).map(|v| v.as_bytes()), Some(&b"bytes"[..]));
    let (s, h, b) = w.call("GET", "/media/jNQXAC9IVRw", Some("alex"), None, &[("range", "bytes=100-199")]).await;
    assert_eq!(s, StatusCode::PARTIAL_CONTENT);
    assert_eq!(b, media_bytes()[100..200].to_vec());
    assert_eq!(h.get(header::CONTENT_RANGE).and_then(|v| v.to_str().ok()), Some("bytes 100-199/1000"));
    let (s, _, _) = w.call("GET", "/media/jNQXAC9IVRw", Some("alex"), None, &[("range", "bytes=5000-")]).await;
    assert_eq!(s, StatusCode::RANGE_NOT_SATISFIABLE);
    let (s, _, b) = w.call("HEAD", "/media/jNQXAC9IVRw", Some("alex"), None, &[]).await;
    assert_eq!((s, b.len()), (StatusCode::OK, 0));
    assert_eq!(w.call("GET", "/media/jNQXAC9IVRw", None, None, &[]).await.0, StatusCode::UNAUTHORIZED, "media needs a user too");
    let (s, _, b) = w.call("GET", "/thumb/jNQXAC9IVRw", Some("alex"), None, &[]).await;
    assert_eq!((s, b), (StatusCode::OK, b"jpeg".to_vec()));
    let (s, _, b) = w.call("GET", "/channel-art/UC4QobU6STFB0P71PMvOGN5A/poster", Some("alex"), None, &[]).await;
    assert_eq!((s, b), (StatusCode::OK, b"avatar".to_vec()));
    assert_eq!(w.call("GET", "/channel-art/UC4QobU6STFB0P71PMvOGN5A/banner", Some("alex"), None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.call("GET", "/channel-art/UC4QobU6STFB0P71PMvOGN5A/..%2f..%2fx", Some("alex"), None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.call("GET", "/media/aaaaaaaaaaa", Some("alex"), None, &[]).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn queue_and_runner() {
    let w = world(&[]);
    let (s, r) = w
        .json("POST", "/api/v1/queue", "alex", Some(json!({"targets": ["https://youtu.be/dQw4w9WgXcQ", "jNQXAC9IVRw", "not a url", "https://www.youtube.com/@jawed"], "keep": "watch-later:3", "audio_only": true})))
        .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(r["queued"], json!(["dQw4w9WgXcQ"]));
    let reasons: Vec<&str> = r["skipped"].as_array().expect("skipped").iter().filter_map(|x| x["reason"].as_str()).collect();
    assert_eq!(reasons.len(), 3, "{r}");
    assert!(reasons.contains(&"already in the library"));
    assert_eq!(
        (r["run_refused"].clone(), r["later"].clone()),
        (Value::Null, json!(true)),
        "the old watch-later choice means the user's list"
    );
    let later = w.json("GET", "/api/v1/later", "alex", None).await.1;
    assert_eq!(
        (later["total"].clone(), later["items"][0]["id"].clone()),
        (json!(1), json!("jNQXAC9IVRw")),
        "the one in the library is on it at once; {later}"
    );

    // The runner picks it up; without yt-dlp the run stops with "needs a fix", the item untouched.
    let mut status = Value::Null;
    for _ in 0..100 {
        status = w.json("GET", "/api/v1/tasks", "alex", None).await.1;
        if status["last_end"]["reason"] == "needs_fix" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(status["last_end"]["reason"], "needs_fix", "{status}");
    let q = w.json("GET", "/api/v1/queue", "alex", None).await.1;
    assert_eq!(
        (q[0]["id"].clone(), q[0]["state"].clone(), q[0]["added_by"].clone(), q[0]["keep"].clone()),
        (json!("dQw4w9WgXcQ"), json!("pending"), json!("alex"), json!("archive")),
        "every download is kept"
    );
    assert_eq!(q[0]["audio_only"], true);

    assert_eq!(w.call("POST", "/api/v1/queue/dQw4w9WgXcQ/retry", Some("alex"), None, &[]).await.0, StatusCode::NO_CONTENT);
    assert_eq!(w.call("POST", "/api/v1/queue/aaaaaaaaaaa/retry", Some("alex"), None, &[]).await.0, StatusCode::NOT_FOUND);
    let (code, now) = w.json("POST", "/api/v1/queue/dQw4w9WgXcQ/now", "alex", None).await;
    assert_eq!(code, StatusCode::OK);
    assert!(now["run_refused"].is_null(), "{now}");
    assert_eq!(w.json("GET", "/api/v1/queue", "alex", None).await.1[0]["state"], "priority", "first in line");
    assert_eq!(w.call("POST", "/api/v1/queue/aaaaaaaaaaa/now", Some("alex"), None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.call("DELETE", "/api/v1/queue/dQw4w9WgXcQ", Some("alex"), None, &[]).await.0, StatusCode::NO_CONTENT);
    assert_eq!(w.json("GET", "/api/v1/queue", "alex", None).await.1, json!([]));
    assert_eq!(w.call("POST", "/api/v1/tasks/refresh", Some("alex"), Some(json!({"ids": ["bad"]})), &[]).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn events_start_with_the_status() {
    let w = world(&[]);
    let req = Request::builder().uri("/api/v1/events").header("remote-user", "alex").body(Body::empty()).expect("req");
    let resp = w.router.clone().oneshot(req).await.expect("resp");
    assert_eq!(resp.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()), Some("text/event-stream"));
    let mut body = resp.into_body();
    let frame = tokio::time::timeout(Duration::from_secs(2), body.frame()).await.expect("in time").expect("a frame").expect("ok");
    let text = String::from_utf8(frame.into_data().expect("data").to_vec()).expect("utf8");
    assert!(text.starts_with("event: status\ndata: {"), "{text}");
}

impl World {
    /// Signs in; returns the cookie pair to send back.
    async fn sign_in(&self, name: &str, password: &str) -> Result<String, StatusCode> {
        let (s, h, _) = self.call("POST", "/api/v1/login", None, Some(json!({"name": name, "password": password})), &[]).await;
        if s != StatusCode::OK {
            return Err(s);
        }
        let set = h.get(header::SET_COOKIE).and_then(|v| v.to_str().ok()).expect("set-cookie").to_owned();
        assert!(set.contains("HttpOnly") && set.contains("SameSite=Lax"), "{set}");
        Ok(set.split(';').next().expect("pair").to_owned())
    }

    async fn as_cookie(&self, method: &str, uri: &str, cookie: &str, body: Option<Value>) -> (StatusCode, Value) {
        let (s, _, b) = self.call(method, uri, None, body, &[("cookie", cookie)]).await;
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn built_in_login() {
    let w = world_auth(Auth::Login);
    let (_, _, b) = w.call("GET", "/api/v1/auth", None, None, &[]).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).expect("json"), json!({"mode": "login"}));
    assert_eq!(
        w.call("GET", "/api/v1/me", Some("root"), None, &[]).await.0,
        StatusCode::UNAUTHORIZED,
        "Remote-User is ignored in login mode"
    );

    assert_eq!(w.sign_in("root", "wrong-password").await, Err(StatusCode::UNAUTHORIZED));
    assert_eq!(w.sign_in("nobody", "password-nobody").await, Err(StatusCode::UNAUTHORIZED));
    let root = w.sign_in("root", "password-root").await.expect("root signs in");
    assert_eq!(w.as_cookie("GET", "/api/v1/me", &root, None).await.1, json!({"name": "root", "admin": true}));
    assert_eq!(w.as_cookie("GET", "/api/v1/videos", &root, None).await.0, StatusCode::OK);
    assert_eq!(w.as_cookie("GET", "/api/v1/me", "tubekeep_session=forged", None).await.0, StatusCode::UNAUTHORIZED);
    let (_, _, b) = w.call("GET", "/media/jNQXAC9IVRw", None, None, &[("cookie", &root), ("range", "bytes=0-9")]).await;
    assert_eq!(b.len(), 10, "the cookie opens media too (the player's <video> sends it)");

    // Accounts: administrators manage them; everyone may change their own password.
    let (s, _) = w.as_cookie("POST", "/api/v1/users", &root, Some(json!({"name": "kim", "password": "password-kim"}))).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, _) = w.as_cookie("POST", "/api/v1/users", &root, Some(json!({"name": "kim", "password": "password-kim"}))).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, _) = w.as_cookie("POST", "/api/v1/users", &root, Some(json!({"name": "lee", "password": "short"}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "8 characters at least");
    let users = w.as_cookie("GET", "/api/v1/users", &root, None).await.1;
    assert_eq!(users.as_array().map(Vec::len), Some(3));
    let sam = w.sign_in("sam", "password-sam").await.expect("sam");
    assert_eq!(w.as_cookie("GET", "/api/v1/users", &sam, None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        w.as_cookie("PUT", "/api/v1/users/root/password", &sam, Some(json!({"password": "hijacked!!"}))).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        w.as_cookie("PUT", "/api/v1/users/sam/password", &sam, Some(json!({"password": "new-password-sam"}))).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(w.as_cookie("GET", "/api/v1/me", &sam, None).await.0, StatusCode::UNAUTHORIZED, "a new password ends the sessions");
    assert!(w.sign_in("sam", "new-password-sam").await.is_ok());
    assert_eq!(w.as_cookie("DELETE", "/api/v1/users/root", &root, None).await.0, StatusCode::CONFLICT, "not yourself");
    assert_eq!(w.as_cookie("DELETE", "/api/v1/users/kim", &root, None).await.0, StatusCode::NO_CONTENT);

    // Sign-out ends the session server-side and clears the cookie.
    let (s, h, _) = w.call("POST", "/api/v1/logout", None, None, &[("cookie", &root)]).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(h.get(header::SET_COOKIE).and_then(|v| v.to_str().ok()).is_some_and(|c| c.contains("Max-Age=0")));
    assert_eq!(w.as_cookie("GET", "/api/v1/me", &root, None).await.0, StatusCode::UNAUTHORIZED);

    // Guessing: the fifth wrong password locks the name.
    for _ in 0..5 {
        assert_eq!(w.sign_in("root", "guess-guess").await, Err(StatusCode::UNAUTHORIZED));
    }
    assert_eq!(w.sign_in("root", "password-root").await, Err(StatusCode::TOO_MANY_REQUESTS), "locked even with the right password");
}

#[tokio::test]
async fn proxy_mode_has_no_login() {
    let w = world(&[]);
    let (_, _, b) = w.call("GET", "/api/v1/auth", None, None, &[]).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).expect("json"), json!({"mode": "proxy"}));
    assert_eq!(w.sign_in("root", "password-root").await, Err(StatusCode::CONFLICT));
}

impl World {
    async fn as_bearer(&self, method: &str, uri: &str, token: &str, body: Option<Value>) -> (StatusCode, Value) {
        let auth = format!("Bearer {token}");
        let (s, _, b) = self.call(method, uri, None, body, &[("authorization", &auth)]).await;
        (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn api_tokens() {
    let w = world_auth(Auth::Login);
    let root = w.sign_in("root", "password-root").await.expect("root");
    let sam = w.sign_in("sam", "password-sam").await.expect("sam");
    let (s, made) = w.as_cookie("POST", "/api/v1/tokens", &sam, Some(json!({"label": "firefox"}))).await;
    assert_eq!(s, StatusCode::CREATED);
    let token = made["token"].as_str().expect("secret shown once").to_owned();
    assert!(token.starts_with("tk_"));

    assert_eq!(w.as_bearer("GET", "/api/v1/me", &token, None).await.1, json!({"name": "sam", "admin": false}));
    let (_, _, b) =
        w.call("GET", "/media/jNQXAC9IVRw", None, None, &[("authorization", &format!("Token {token}")), ("range", "bytes=0-9")]).await;
    assert_eq!(b.len(), 10, "TubeArchivist's `Token` scheme works too");
    assert_eq!(w.as_bearer("DELETE", "/api/v1/videos/jNQXAC9IVRw", &token, None).await.0, StatusCode::FORBIDDEN, "the owner's rights");
    assert_eq!(
        w.as_bearer("POST", "/api/v1/tokens", &token, Some(json!({"label": "more"}))).await.0,
        StatusCode::FORBIDDEN,
        "tokens make no tokens"
    );
    let wrong = format!("{token}0");
    assert_eq!(w.as_bearer("GET", "/api/v1/me", &wrong, None).await.0, StatusCode::UNAUTHORIZED);
    let (s, _, _) = w.call("GET", "/api/v1/me", None, None, &[("authorization", &format!("Bearer {wrong}")), ("cookie", &sam)]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "a bad token is not rescued by a good cookie");
    let (s, _, _) = w.call("GET", "/api/v1/me", None, None, &[("authorization", "Bearer eyJ-not-ours"), ("cookie", &sam)]).await;
    assert_eq!(s, StatusCode::OK, "another Authorization (a proxy's OpenID token) is not ours: the cookie decides");

    let listed = w.as_cookie("GET", "/api/v1/tokens", &sam, None).await.1;
    assert_eq!(listed[0]["label"], "firefox");
    assert!(listed[0].get("token").is_none() && listed[0]["last_used_at"].is_string(), "{listed}");
    assert_eq!(w.as_cookie("GET", "/api/v1/tokens?all=true", &sam, None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(w.as_cookie("GET", "/api/v1/tokens?all=true", &root, None).await.1.as_array().map(Vec::len), Some(1));

    assert_eq!(
        w.as_bearer("PUT", "/api/v1/users/sam/password", &token, Some(json!({"password": "taken-over!!"}))).await.0,
        StatusCode::FORBIDDEN,
        "a token changes no password"
    );
    // A new password keeps tokens; revoking is one by one.
    assert_eq!(
        w.as_cookie("PUT", "/api/v1/users/sam/password", &sam, Some(json!({"password": "new-password-sam"}))).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(w.as_bearer("GET", "/api/v1/me", &token, None).await.0, StatusCode::OK, "a new password keeps tokens");
    let id = listed[0]["id"].as_i64().expect("id");
    assert_eq!(
        w.as_cookie("DELETE", &format!("/api/v1/tokens/{id}"), &root, None).await.0,
        StatusCode::NO_CONTENT,
        "an admin revokes anyone's"
    );
    assert_eq!(w.as_bearer("GET", "/api/v1/me", &token, None).await.0, StatusCode::UNAUTHORIZED, "revoked");
}

#[tokio::test]
async fn api_tokens_in_proxy_mode() {
    let w = world(&["alex"]);
    let (s, made) = w.json("POST", "/api/v1/tokens", "sam", Some(json!({"label": "script"}))).await;
    assert_eq!(s, StatusCode::CREATED);
    let token = made["token"].as_str().expect("token").to_owned();
    assert_eq!(w.as_bearer("GET", "/api/v1/me", &token, None).await.1, json!({"name": "sam", "admin": false}), "no account needed");
    let (s, _, b) = w.call("GET", "/api/v1/me", Some("alex"), None, &[("authorization", &format!("Bearer {token}"))]).await;
    assert_eq!(
        (s, serde_json::from_slice::<Value>(&b).expect("json")["name"].clone()),
        (StatusCode::OK, json!("sam")),
        "the token wins over the header"
    );
    let (s, _, b) = w.call("GET", "/api/v1/me", Some("alex"), None, &[("authorization", "Bearer eyJ-authelia")]).await;
    assert_eq!(
        (s, serde_json::from_slice::<Value>(&b).expect("json")["name"].clone()),
        (StatusCode::OK, json!("alex")),
        "the proxy's own bearer: the header decides"
    );

    // A queue token adds to the queue and reads it; nothing else.
    let (s, made) = w.json("POST", "/api/v1/tokens", "alex", Some(json!({"label": "laptop", "scope": "queue"}))).await;
    assert_eq!((s, made["scope"].clone()), (StatusCode::CREATED, json!("queue")));
    let q = made["token"].as_str().expect("token").to_owned();
    let (s, added) = w.as_bearer("POST", "/api/v1/queue", &q, Some(json!({"targets": ["jNQXAC9IVRw"], "run": false}))).await;
    assert_eq!((s, added["skipped"][0]["reason"].clone()), (StatusCode::OK, json!("already in the library")));
    assert_eq!(w.as_bearer("GET", "/api/v1/queue", &q, None).await.0, StatusCode::OK);
    assert_eq!(w.as_bearer("GET", "/api/v1/tasks", &q, None).await.0, StatusCode::OK);
    assert_eq!(w.as_bearer("DELETE", "/api/v1/videos/jNQXAC9IVRw", &q, None).await.0, StatusCode::FORBIDDEN, "cannot delete");
    assert_eq!(w.as_bearer("GET", "/api/v1/videos", &q, None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(w.json("POST", "/api/v1/tokens", "alex", Some(json!({"label": "x", "scope": "root"}))).await.0, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn the_user_header_only_from_a_trusted_proxy() {
    let trusted = vec!["10.88.0.0/16".parse().expect("cidr")];
    let w = world_auth(Auth::Proxy(Proxy { trusted, ..Proxy::default() }));
    let from = |ip: [u8; 4]| axum::extract::ConnectInfo(std::net::SocketAddr::from((ip, 40000)));
    for (peer, want) in [(from([10, 88, 0, 5]), StatusCode::OK), (from([10, 0, 0, 9]), StatusCode::UNAUTHORIZED)] {
        let req = Request::builder().uri("/api/v1/me").header("remote-user", "alex").extension(peer).body(Body::empty()).expect("req");
        assert_eq!(w.router.clone().oneshot(req).await.expect("resp").status(), want, "{:?}", peer.0);
    }
    let (s, _, _) = w.call("GET", "/api/v1/me", Some("alex"), None, &[]).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED, "no known peer: not the proxy");
}

#[tokio::test]
async fn delete_and_ignore() {
    let w = world(&["alex"]);
    assert_eq!(w.json("DELETE", "/api/v1/videos/jNQXAC9IVRw", "sam", None).await.0, StatusCode::FORBIDDEN, "administrators only");
    let (s, b) = w.json("DELETE", "/api/v1/videos/jNQXAC9IVRw?ignore=true", "alex", None).await;
    assert_eq!(s, StatusCode::OK, "{b}");
    let files = b["removed_files"].as_array().expect("files");
    assert!(files.iter().any(|f| f.as_str().is_some_and(|f| f.ends_with(".mkv"))), "{b}");
    assert_eq!((b["ignored"].clone(), b["warning"].clone()), (json!(true), Value::Null));

    assert_eq!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "alex", None).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.call("GET", "/media/jNQXAC9IVRw", Some("alex"), None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.json("GET", "/api/v1/stats", "alex", None).await.1["videos"], 0);
    assert_eq!(w.json("DELETE", "/api/v1/videos/jNQXAC9IVRw", "alex", None).await.0, StatusCode::NOT_FOUND, "already gone");

    // Ignored: adding it again is refused until a retry.
    let q = w.json("GET", "/api/v1/queue", "alex", None).await.1;
    assert_eq!(q[0]["state"], "ignored", "{q}");
    let (_, added) = w.json("POST", "/api/v1/queue", "alex", Some(json!({"targets": ["jNQXAC9IVRw"], "run": false}))).await;
    assert!(
        added["queued"].as_array().is_some_and(Vec::is_empty)
            && added["skipped"][0]["reason"].as_str().is_some_and(|r| r.contains("ignored")),
        "{added}"
    );
    assert_eq!(w.json("POST", "/api/v1/queue/jNQXAC9IVRw/retry", "alex", None).await.0, StatusCode::NO_CONTENT);
    let q = w.json("GET", "/api/v1/queue", "alex", None).await.1;
    assert_eq!(q[0]["state"], "pending", "{q}");
}

#[tokio::test]
async fn the_ui_is_served_and_the_api_stays_json() {
    let w = world(&[]);
    for path in ["/", "/watch/jNQXAC9IVRw", "/channel/UC4QobU6STFB0P71PMvOGN5A?kind=short"] {
        let (s, h, b) = w.call("GET", path, None, None, &[]).await;
        assert_eq!(s, StatusCode::OK, "{path}");
        assert!(h[header::CONTENT_TYPE].to_str().is_ok_and(|c| c.starts_with("text/html")), "{path}");
        assert_eq!(h[header::CACHE_CONTROL], "no-cache", "the app page is never cached: an upgrade shows at once");
        assert!(String::from_utf8_lossy(&b).contains("tubekeep"));
    }
    let (s, h, b) = w.call("GET", "/api/v1/no-such-route", Some("alex"), None, &[]).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    assert!(h[header::CONTENT_TYPE].to_str().is_ok_and(|c| c.contains("json")), "an unknown API route is not the app page");
    assert!(serde_json::from_slice::<Value>(&b).is_ok_and(|v| v["error"].is_string()));
    assert_eq!(
        w.call("GET", "/assets/index-gone.js", None, None, &[]).await.0,
        StatusCode::NOT_FOUND,
        "a missing asset is not the app page"
    );
}

#[tokio::test]
async fn watch_page_sidecars() {
    let w = world(&[]);
    let dir = w._dir.path().join("library").join(DIR);
    let zst = |suffix: &str, v: Value| {
        std::fs::write(dir.join(format!("{STEM}{suffix}")), zstd::encode_all(v.to_string().as_bytes(), 3).expect("zstd")).expect("write")
    };

    // Nothing kept yet: empty answers, not errors.
    assert_eq!(
        w.json("GET", "/api/v1/videos/jNQXAC9IVRw/timeline", "alex", None).await,
        (StatusCode::OK, json!({"chapters": [], "heatmap": []}))
    );
    assert_eq!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw/comments", "alex", None).await, (StatusCode::OK, json!([])));
    assert_eq!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw/live_chat", "alex", None).await, (StatusCode::OK, json!([])));
    assert_eq!(w.json("GET", "/api/v1/videos/aaaaaaaaaaa/comments", "alex", None).await.0, StatusCode::NOT_FOUND);

    zst(
        ".info.json.zst",
        json!({"chapters": [{"start_time": 0, "end_time": 5, "title": "Intro"}], "heatmap": [{"start_time": 0, "end_time": 1, "value": 0.5}]}),
    );
    zst(
        ".comments.json.zst",
        json!([{"id": "a", "parent": "root", "author": "@zoo", "text": "hi", "like_count": 3}, {"id": "b", "parent": "a", "author": "@jawed", "text": "yo"}]),
    );
    let t = w.json("GET", "/api/v1/videos/jNQXAC9IVRw/timeline", "alex", None).await.1;
    assert_eq!((t["chapters"][0]["title"].clone(), t["heatmap"][0]["value"].clone()), (json!("Intro"), json!(0.5)));
    // The pictures of the chapters: only where one starts, for signed-in users. The test's file is no video, so there
    // is no picture to take (404, and nothing is kept for it).
    let at = |second: &'static str, user: Option<&'static str>| {
        let w = &w;
        async move {
            let (s, _, b) = w.call("GET", &format!("/thumb/jNQXAC9IVRw/at/{second}"), user, None, &[]).await;
            (s, String::from_utf8_lossy(&b).into_owned())
        }
    };
    let (s, b) = at("3", Some("alex")).await;
    assert!(s == StatusCode::NOT_FOUND && b.contains("no chapter starts there"), "{s} {b}");
    let (s, b) = at("0", Some("alex")).await;
    assert!(s == StatusCode::NOT_FOUND && b.contains("no picture there"), "{s} {b}");
    assert_eq!(at("0", None).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(at("x", Some("alex")).await.0, StatusCode::BAD_REQUEST);
    let c = w.json("GET", "/api/v1/videos/jNQXAC9IVRw/comments", "alex", None).await.1;
    assert_eq!((c[0]["parent"].clone(), c[1]["parent"].clone()), (Value::Null, json!("a")));

    let v = w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "alex", None).await.1;
    assert_eq!(v["subtitles"][0]["url"], "/subs/jNQXAC9IVRw/en.vtt");
    assert_eq!(w.call("GET", "/subs/jNQXAC9IVRw/en.vtt", Some("alex"), None, &[]).await.0, StatusCode::NOT_FOUND, "not converted yet");
    std::fs::write(dir.join(format!("{STEM}.en.vtt")), "WEBVTT\n\n00:00.000 --> 00:01.000\nhello\n").expect("vtt");
    let (s, h, b) = w.call("GET", "/subs/jNQXAC9IVRw/en.vtt", Some("alex"), None, &[]).await;
    assert_eq!(s, StatusCode::OK);
    assert!(h[header::CONTENT_TYPE].to_str().is_ok_and(|c| c.starts_with("text/vtt")), "{:?}", h[header::CONTENT_TYPE]);
    assert!(b.starts_with(b"WEBVTT"));
    assert_eq!(w.call("GET", "/subs/jNQXAC9IVRw/..%2Fx.vtt", Some("alex"), None, &[]).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(w.call("GET", "/subs/jNQXAC9IVRw/en.vtt", None, None, &[]).await.0, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn library_settings() {
    let w = world(&["root"]);
    let (s, v) = w.json("GET", "/api/v1/settings", "root", None).await;
    assert_eq!((s, v["downloads"]["comments"]["max"].clone()), (StatusCode::OK, json!(1000)), "defaults before any file");
    assert_eq!(w.json("GET", "/api/v1/settings", "alex", None).await.0, StatusCode::FORBIDDEN);
    let (s, v) =
        w.json("PUT", "/api/v1/settings", "root", Some(json!({"downloads": {"comments": {"max": 3000, "deep_max": 20000}}}))).await;
    assert_eq!((s, v["downloads"]["comments"]["replies_per_thread"].clone()), (StatusCode::OK, json!(10)), "missing keys: defaults");
    assert_eq!(w.json("GET", "/api/v1/settings", "root", None).await.1["downloads"]["comments"]["max"], 3000);
    let (s, v) = w.json("PUT", "/api/v1/settings", "root", Some(json!({"downloads": {"comments": {"max": 3000, "deep_max": 10}}}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().is_some_and(|e| e.contains("deep_max")));
    assert_eq!(w.json("PUT", "/api/v1/settings", "alex", Some(json!({}))).await.0, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn jellyfin_is_for_administrators_and_says_what_is_missing() {
    let w = world(&["root"]);
    assert_eq!(w.json("GET", "/api/v1/jellyfin", "alex", None).await.0, StatusCode::FORBIDDEN);
    assert_eq!(w.json("POST", "/api/v1/jellyfin/sync", "alex", None).await.0, StatusCode::FORBIDDEN);
    let (s, v) = w.json("GET", "/api/v1/jellyfin", "root", None).await;
    assert_eq!((s, v["last"].clone(), v["token_env"].clone()), (StatusCode::OK, json!(null), json!("TUBEKEEP_JELLYFIN_TOKEN")));
    let (s, v) = w.json("POST", "/api/v1/jellyfin/sync", "root", None).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);
    assert!(v["error"].as_str().is_some_and(|e| e.contains("address")), "{v}");
    let (s, _) = w.json("PUT", "/api/v1/settings", "root", Some(json!({"jellyfin": {"url": "jellyfin:8096"}}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "an address without http://");
}

#[tokio::test]
async fn subscriptions() {
    let w = world(&["root"]);
    assert_eq!(
        w.json("POST", "/api/v1/subscriptions", "alex", Some(json!({"target": "@jawed"}))).await.0,
        StatusCode::FORBIDDEN,
        "admins only"
    );
    let (s, v) = w
        .json(
            "POST",
            "/api/v1/subscriptions",
            "root",
            Some(json!({"target": "https://www.youtube.com/@jawed", "keep": "watch-later", "limits": {"shorts": "off", "streams": "off"}})),
        )
        .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        (
            v["subscription"]["id"].clone(),
            v["subscription"]["name"].clone(),
            v["subscription"]["keep"]["keep"].clone(),
            v["existed"].clone()
        ),
        (json!("UC4QobU6STFB0P71PMvOGN5A"), json!("jawed"), json!("archive"), json!(false)),
        "the handle resolved to the channel id"
    );
    assert_eq!(v["subscription"]["limits"], json!({"shorts": "off", "streams": "off"}), "one listing: no pause in this test");
    let again = w.json("POST", "/api/v1/subscriptions", "root", Some(json!({"target": "UC4QobU6STFB0P71PMvOGN5A"}))).await.1;
    assert_eq!(again["existed"], true);
    // A subscription takes what comes out next (its first scan only notes the channel's videos); "all" takes
    // the older ones once, and an active subscription stays active.
    let all = w.json("POST", "/api/v1/subscriptions", "root", Some(json!({"target": "UC4QobU6STFB0P71PMvOGN5A", "all": true}))).await.1;
    assert_eq!((all["existed"].clone(), all["subscription"]["active"].clone()), (json!(true), json!(true)), "{all}");

    // The backfill queued the one video not in the library (the zoo is); then the runner tried it.
    let mut queued = Value::Null;
    for _ in 0..100 {
        queued = w.json("GET", "/api/v1/queue", "alex", None).await.1;
        if queued.as_array().is_some_and(|q| !q.is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        (queued[0]["id"].clone(), queued[0]["keep"].clone()),
        (json!("dQw4w9WgXcQ"), json!("archive")),
        "every download is kept; {queued}"
    );

    let mut list = Value::Null;
    for _ in 0..100 {
        list = w.json("GET", "/api/v1/subscriptions", "alex", None).await.1;
        // The first scan, which adds nothing, may be the last one noted when the backfill's video is already queued.
        if list["subscriptions"][0]["last_added"] == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(list["defaults"]["videos"], 50);
    let sub = &list["subscriptions"][0];
    assert_eq!((sub["last_added"].clone(), sub["last_error"].clone()), (json!(1), Value::Null), "{sub}");

    let (s, v) = w
        .json(
            "PATCH",
            "/api/v1/subscriptions/UC4QobU6STFB0P71PMvOGN5A",
            "root",
            Some(json!({"active": false, "limits": {"videos": "all"}})),
        )
        .await;
    assert_eq!((s, v["active"].clone(), v["limits"]["videos"].clone()), (StatusCode::OK, json!(false), json!("all")));
    assert_eq!(w.call("POST", "/api/v1/subscriptions/scan", Some("root"), None, &[]).await.0, StatusCode::ACCEPTED);
    assert_eq!(w.json("POST", "/api/v1/subscriptions", "root", Some(json!({"target": "not a url"}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        w.json("POST", "/api/v1/subscriptions", "root", Some(json!({"target": "UCuAXFkgsw1L7xaCfnd5JJOw"}))).await.0,
        StatusCode::BAD_GATEWAY,
        "YouTube (here: no yt-dlp) could not be asked"
    );
    assert_eq!(w.call("DELETE", "/api/v1/subscriptions/UC4QobU6STFB0P71PMvOGN5A", Some("root"), None, &[]).await.0, StatusCode::NO_CONTENT);
    assert_eq!(w.call("DELETE", "/api/v1/subscriptions/UC4QobU6STFB0P71PMvOGN5A", Some("root"), None, &[]).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn cookies_file() {
    let w = world(&["root"]);
    assert_eq!(w.json("GET", "/api/v1/settings/cookies", "root", None).await.1["present"], false);
    assert_eq!(w.json("GET", "/api/v1/settings/cookies", "alex", None).await.0, StatusCode::FORBIDDEN);
    let file = "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t1999999999\tSID\tsecret\n";
    let put = |body: &'static str| {
        Request::builder().method("PUT").uri("/api/v1/settings/cookies").header("remote-user", "root").body(Body::from(body)).expect("req")
    };
    let resp = w.router.clone().oneshot(put("hello")).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let resp = w.router.clone().oneshot(put(file)).await.expect("resp");
    assert_eq!(resp.status(), StatusCode::OK);
    let v = w.json("GET", "/api/v1/settings/cookies", "root", None).await.1;
    assert_eq!((v["present"].clone(), v["youtube_cookies"].clone()), (json!(true), json!(1)));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(w._dir.path().join("library/.tubekeep/cookies.txt")).expect("written").permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "owner only");
    }
    // The check asks YouTube once (here the fake answers no signed-in listing): not signed in, file kept.
    let (s, c) = w.json("POST", "/api/v1/settings/cookies/check", "root", Some(json!({}))).await;
    assert_eq!((s, c["signed_in"].clone()), (StatusCode::OK, json!(false)), "{c}");
    assert!(c["message"].as_str().is_some_and(|m| m.contains("not treat these cookies as signed in")), "{c}");
    assert_eq!(w.json("POST", "/api/v1/settings/cookies/check", "alex", Some(json!({}))).await.0, StatusCode::FORBIDDEN);
    assert_eq!(w.call("DELETE", "/api/v1/settings/cookies", Some("root"), None, &[]).await.0, StatusCode::NO_CONTENT);
    assert_eq!(w.json("GET", "/api/v1/settings/cookies", "root", None).await.1["present"], false);
    let (_, c) = w.json("POST", "/api/v1/settings/cookies/check", "root", Some(json!({}))).await;
    assert_eq!(c["message"], "There is no cookies file.");
}

#[tokio::test]
async fn the_schedule_says_what_runs_next_and_what_a_refresh_would_take() {
    let w = world(&[]);
    let (s, v) = w.json("GET", "/api/v1/schedule", "alex", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["upcoming"]["refresh_at"].is_i64(), "refresh at 3 by default: {v}");
    assert_eq!(v["last_refresh"], json!(null), "no refresh ran");
    assert!(v["due_now"]["ladder"].is_u64() && v["missing"]["videos"].is_u64(), "{v}");
    assert_eq!((v["subtitles_per_night"].as_u64(), v["comment_passes_per_night"].as_u64()), (Some(60), Some(2)));
}

#[tokio::test]
async fn playlists_own_and_youtubes() {
    let w = world(&[]);
    let (s, made) = w.json("POST", "/api/v1/playlists", "sam", Some(json!({"title": "  Zoo  ", "videos": ["jNQXAC9IVRw"]}))).await;
    assert_eq!(s, StatusCode::CREATED, "{made}");
    let id = made["id"].as_str().expect("id").to_owned();
    assert!(id.starts_with("tk-"));
    let (s, one) = w.json("GET", &format!("/api/v1/playlists/{id}"), "sam", None).await;
    assert_eq!((s, one["title"].as_str(), one["mine"].as_bool()), (StatusCode::OK, Some("Zoo"), Some(true)));
    assert_eq!(one["entries"][0]["card"]["id"], "jNQXAC9IVRw");
    assert_eq!(w.json("GET", &format!("/api/v1/playlists/{id}"), "alex", None).await.0, StatusCode::NOT_FOUND, "another's is invisible");
    assert_eq!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "sam", None).await.1["playlists"][0]["title"], "Zoo");
    let (s, _) = w.json("PUT", &format!("/api/v1/playlists/{id}/items"), "alex", Some(json!({"videos": []}))).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = w.json("PUT", &format!("/api/v1/playlists/{id}/items"), "sam", Some(json!({"videos": ["aaaaaaaaaaa"]}))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "not in the library");
    let (s, _) = w.json("PATCH", &format!("/api/v1/playlists/{id}"), "sam", Some(json!({"title": "Renamed"}))).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(w.json("GET", "/api/v1/playlists", "sam", None).await.1[0]["title"], "Renamed");
    let r = w.json("GET", "/api/v1/search?q=playlist:%20renam", "sam", None).await.1;
    assert_eq!(
        (r["playlists"]["total"].clone(), r["playlists"]["items"][0]["id"].clone(), r["notes"].clone()),
        (json!(1), json!(id), json!([])),
        "{r}"
    );
    assert_eq!(
        w.json("GET", "/api/v1/search?q=playlist:%20renamed", "alex", None).await.1["playlists"]["total"],
        0,
        "another's is not found"
    );
    assert_eq!(w.json("GET", "/api/v1/search?q=playlist:%20nothing", "sam", None).await.1["playlists"]["total"], 0);
    assert_eq!(w.json("POST", "/api/v1/playlists", "sam", Some(json!({"title": " "}))).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(w.json("DELETE", &format!("/api/v1/playlists/{id}"), "sam", None).await.0, StatusCode::NO_CONTENT);
    assert_eq!(w.json("GET", "/api/v1/playlists", "sam", None).await.1, json!([]));
}

#[tokio::test]
async fn everyone_adds_administrators_remove() {
    let w = world(&["root"]);
    let (s, r) = w.json("POST", "/api/v1/queue", "alex", Some(json!({"targets": ["dQw4w9WgXcQ"], "later": true, "run": false}))).await;
    assert_eq!((s, r["queued"].clone()), (StatusCode::OK, json!(["dQw4w9WgXcQ"])), "a user adds: {r}");
    assert_eq!(
        w.call("DELETE", "/api/v1/queue/dQw4w9WgXcQ", Some("alex"), None, &[]).await.0,
        StatusCode::FORBIDDEN,
        "but does not remove"
    );
    assert_eq!(w.call("DELETE", "/api/v1/videos/jNQXAC9IVRw", Some("alex"), None, &[]).await.0, StatusCode::FORBIDDEN, "nor delete");
    assert_eq!(w.call("POST", "/api/v1/tasks/stop", Some("alex"), None, &[]).await.0, StatusCode::FORBIDDEN);
    let again = w.json("POST", "/api/v1/queue", "root", Some(json!({"targets": ["dQw4w9WgXcQ"], "run": false}))).await.1;
    assert_eq!(again["skipped"][0]["reason"], "already in the queue");
}

#[tokio::test]
async fn problems_reach_administrators_and_the_status() {
    let w = world(&["admin"]);
    tubekeep_core::problems::report("test", "a backup that failed", vec!["detail line".into()]);
    let (s, list) = w.json("GET", "/api/v1/problems", "admin", None).await;
    assert_eq!(s, StatusCode::OK);
    let mine = list.as_array().expect("a list").iter().find(|p| p["text"] == "a backup that failed").expect("reported");
    assert_eq!(mine["source"], "test");
    assert_eq!(mine["detail"], json!(["detail line"]));
    let (_, st) = w.json("GET", "/api/v1/tasks", "alex", None).await;
    assert!(st["problems_seq"].as_u64().expect("a number") >= mine["seq"].as_u64().expect("seq"), "the badge's number");
    assert_eq!(w.json("GET", "/api/v1/problems", "alex", None).await.0, StatusCode::FORBIDDEN, "admins only");
}

#[tokio::test]
async fn a_video_goes_in_the_refresh_queue_and_says_so() {
    let w = world(&["root"]);
    let (_, v) = w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "root", None).await;
    assert_eq!((v["refresh"]["queued"].clone(), v["refresh"]["checked_at"].clone()), (json!(false), json!(null)), "{v}");
    assert!(v["counts"].is_object(), "{v}");
    assert_eq!(w.json("PUT", "/api/v1/videos/jNQXAC9IVRw/refresh", "alex", Some(json!({"queued": true}))).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        w.call("PUT", "/api/v1/videos/jNQXAC9IVRw/refresh", Some("root"), Some(json!({"queued": true})), &[]).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(w.json("GET", "/api/v1/videos/jNQXAC9IVRw", "root", None).await.1["refresh"]["queued"], true);
    assert_eq!(w.json("GET", "/api/v1/schedule", "root", None).await.1["due_now"]["queued"], 1, "the next refresh takes it first");
    assert_eq!(
        w.call("PUT", "/api/v1/videos/zzzzzzzzzzz/refresh", Some("root"), Some(json!({"queued": true})), &[]).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn library_statistics_and_big_files() {
    let w = world(&["root"]);
    let (s, v) = w.json("GET", "/api/v1/stats/library", "alex", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v["videos"].as_u64().is_some_and(|n| n > 0) && v["missing"].is_object() && v["languages"].is_array(), "{v}");
    assert_eq!(w.json("GET", "/api/v1/files/big", "alex", None).await.0, StatusCode::FORBIDDEN, "administrators only");
    let (s, b) = w.json("GET", "/api/v1/files/big?above=1080&min_gib=2", "root", None).await;
    assert_eq!((s, b["above"].clone(), b["files"].as_array().map(Vec::len)), (StatusCode::OK, json!(1080), Some(0)), "{b}");
    let (s, q) = w.json("POST", "/api/v1/files/big?above=1080&min_gib=2", "root", Some(json!({}))).await;
    assert_eq!((s, q["queued"].clone()), (StatusCode::OK, json!(0)), "{q}");
}

/// Turns sharing on with `sharing` merged into the defaults, as Settings → Sharing would.
async fn set_sharing(w: &World, sharing: Value) {
    let (_, mut s) = w.json("GET", "/api/v1/settings", "root", None).await;
    for (k, v) in sharing.as_object().expect("object") {
        s["sharing"][k] = v.clone();
    }
    let (status, b) = w.json("PUT", "/api/v1/settings", "root", Some(s)).await;
    assert_eq!(status, StatusCode::OK, "{b}");
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

#[tokio::test]
async fn public_pages_show_only_what_the_settings_and_links_allow() {
    let w = world(&["root"]);
    let lib = w._dir.path().join("library");
    std::fs::write(lib.join(DIR).join(format!("{STEM}.en.vtt")), "WEBVTT\n\n00:00.000 --> 00:01.000\nhi\n").expect("vtt");
    let get = |uri: &'static str| w.call("GET", uri, None, None, &[]);

    // Off by default: everything is "not found", even with a proxy user claiming to be an administrator.
    for uri in ["/s/", "/s/v/jNQXAC9IVRw", "/s/v/jNQXAC9IVRw/media"] {
        assert_eq!(get(uri).await.0, StatusCode::NOT_FOUND, "{uri}");
        assert_eq!(w.call("GET", uri, Some("root"), None, &[]).await.0, StatusCode::NOT_FOUND, "{uri}: Remote-User means nothing here");
    }
    // On, nothing listed: still nothing.
    set_sharing(&w, json!({"enabled": true, "catalogue": true})).await;
    assert_eq!(get("/s/v/jNQXAC9IVRw").await.0, StatusCode::NOT_FOUND);
    assert!(text(&get("/s/").await.2).contains("0 videos"));

    // The channel on the allow list: its video, its file (with ranges), its subtitles; locked-down headers.
    set_sharing(&w, json!({"enabled": true, "catalogue": true, "allow": ["https://www.youtube.com/channel/UC4QobU6STFB0P71PMvOGN5A"]}))
        .await;
    let (s, h, b) = get("/s/v/jNQXAC9IVRw").await;
    assert_eq!(s, StatusCode::OK);
    let page = text(&b);
    // The web app's watch page, read-only: its files from /s/app/, what it shows from /s/api/.
    assert!(page.contains("/s/app/assets/") && !page.contains("rel=\"manifest\""), "{page}");
    let (s, _, b) = get("/s/api/videos/jNQXAC9IVRw").await;
    let v: Value = serde_json::from_slice(&b).expect("json");
    assert_eq!((s, v["title"].as_str()), (StatusCode::OK, Some("Me at the zoo")), "{v}");
    assert_eq!(v["media_url"], "/s/v/jNQXAC9IVRw/media");
    assert_eq!(v["subtitles"][0]["url"], "/s/v/jNQXAC9IVRw/subs/en.vtt");
    assert_eq!((v["me"]["position_s"].as_f64(), v["playlists"].as_array().map(Vec::len)), (Some(0.0), Some(0)), "nobody's state");
    assert_eq!(get("/s/api/videos/jNQXAC9IVRw/timeline").await.0, StatusCode::OK);
    assert_eq!(get("/s/api/videos/jNQXAC9IVRw/other").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/s/api/videos/aaaaaaaaaaa").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/s/app/index.html").await.0, StatusCode::NOT_FOUND, "only the built files");
    // Read-only: no method but GET/HEAD reaches a public route, by anyone, on a shown page or not.
    for m in ["POST", "PUT", "PATCH", "DELETE"] {
        for uri in ["/s/", "/s/v/jNQXAC9IVRw", "/s/v/jNQXAC9IVRw/media", "/s/l/0123456789abcdef0123456789abcdef", "/s/x"] {
            let s = w.call(m, uri, Some("root"), Some(json!({"enabled": false})), &[]).await.0;
            assert_eq!(s, StatusCode::METHOD_NOT_ALLOWED, "{m} {uri}");
        }
    }
    // Every address the page loads is under /s/.
    for attr in ["src=\"", "href=\"", "poster=\""] {
        for part in page.split(attr).skip(1) {
            assert!(part.starts_with("/s/") || part.starts_with("/s?"), "{attr}{}", &part[..part.len().min(40)]);
        }
    }
    for uri in ["/s/anything", "/s/assets/index.js", "/s/l/x/y/z/w/q"] {
        let (s, _, b) = get(uri).await;
        assert!(s == StatusCode::NOT_FOUND && text(&b).contains("/s/style.css"), "{uri}: the public 404, not the web app");
    }
    let (s, css, _) = get("/s/style.css").await;
    assert_eq!((s, css.get("content-type").and_then(|v| v.to_str().ok())), (StatusCode::OK, Some("text/css; charset=utf-8")));
    let csp = h.get("content-security-policy").and_then(|v| v.to_str().ok()).unwrap_or("");
    assert!(
        csp.contains("default-src 'none'")
            && csp.contains("script-src 'self';")
            && !csp.contains("unsafe-eval")
            && csp.contains("frame-ancestors 'none'"),
        "{csp}"
    );
    assert_eq!(h.get("x-robots-tag").and_then(|v| v.to_str().ok()), Some("noindex, nofollow"));
    assert!(text(&get("/s/").await.2).contains("1 videos"));
    let (s, _, b) = w.call("GET", "/s/v/jNQXAC9IVRw/media", None, None, &[("range", "bytes=0-9")]).await;
    assert_eq!((s, b.len()), (StatusCode::PARTIAL_CONTENT, 10));
    assert_eq!(get("/s/v/jNQXAC9IVRw/subs/en.vtt").await.0, StatusCode::OK);
    assert_eq!(get("/s/v/jNQXAC9IVRw/subs/de.vtt").await.0, StatusCode::NOT_FOUND, "a track it does not have");
    assert_eq!(get("/s/v/jNQXAC9IVRw/subs/..%2F..%2Fx.vtt").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/s/v/jNQXAC9IVRw/other").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/s/v/aaaaaaaaaaa").await.0, StatusCode::NOT_FOUND, "not in the library: the same answer");
    // Subtitles off: no track, and the file is refused.
    set_sharing(&w, json!({"enabled": true, "catalogue": false, "allow": ["UC4QobU6STFB0P71PMvOGN5A"], "show_subtitles": false})).await;
    let (_, _, b) = get("/s/api/videos/jNQXAC9IVRw").await;
    assert_eq!(serde_json::from_slice::<Value>(&b).expect("json")["subtitles"], json!([]));
    assert_eq!(get("/s/v/jNQXAC9IVRw/subs/en.vtt").await.0, StatusCode::NOT_FOUND);
    assert_eq!(get("/s/").await.0, StatusCode::NOT_FOUND, "no catalogue unless asked for");

    // The deny list wins over the allow list and over a link.
    set_sharing(&w, json!({"enabled": true, "allow": [], "deny": []})).await;
    assert_eq!(w.json("POST", "/api/v1/shares", "alex", Some(json!({"target": "jNQXAC9IVRw"}))).await.0, StatusCode::FORBIDDEN);
    assert_eq!(w.json("POST", "/api/v1/shares", "root", Some(json!({"target": "aaaaaaaaaaa"}))).await.0, StatusCode::NOT_FOUND);
    let (s, link) =
        w.json("POST", "/api/v1/shares", "root", Some(json!({"target": "https://youtu.be/jNQXAC9IVRw", "expires_days": 7}))).await;
    assert_eq!(s, StatusCode::CREATED, "{link}");
    let path = link["path"].as_str().expect("path").to_owned();
    assert_eq!(link["label"], "Me at the zoo");
    let (s, _, b) = w.call("GET", &path, None, None, &[]).await;
    assert_eq!(s, StatusCode::OK, "the link opens what it names");
    assert!(text(&b).contains("/s/app/assets/"), "the app's page");
    let (_, _, b) = w.call("GET", &format!("{path}/api/target"), None, None, &[]).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).expect("json")["video"], "jNQXAC9IVRw");
    let (_, _, b) = w.call("GET", &format!("{path}/api/videos/jNQXAC9IVRw"), None, None, &[]).await;
    assert_eq!(serde_json::from_slice::<Value>(&b).expect("json")["media_url"], format!("{path}/v/jNQXAC9IVRw/media"));
    assert_eq!(w.call("GET", &format!("{path}/v/jNQXAC9IVRw/media"), None, None, &[]).await.0, StatusCode::OK);
    assert_eq!(get("/s/v/jNQXAC9IVRw").await.0, StatusCode::NOT_FOUND, "the link does not make it public");
    assert_eq!(w.json("GET", "/api/v1/shares", "root", None).await.1[0]["views"], 1);
    assert_eq!(w.call("GET", "/s/l/00000000000000000000000000000000", None, None, &[]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.call("GET", "/s/l/not-a-token", None, None, &[]).await.0, StatusCode::NOT_FOUND);
    set_sharing(&w, json!({"enabled": true, "deny": ["jNQXAC9IVRw"]})).await;
    assert_eq!(w.call("GET", &path, None, None, &[]).await.0, StatusCode::NOT_FOUND, "never public beats a link");
    assert_eq!(w.json("GET", "/api/v1/shares", "root", None).await.1[0]["working"], false);
    set_sharing(&w, json!({"enabled": true, "deny": []})).await;
    let token = path.rsplit('/').next().expect("token").to_owned();
    assert_eq!(w.call("DELETE", &format!("/api/v1/shares/{token}"), Some("root"), None, &[]).await.0, StatusCode::NO_CONTENT);
    assert_eq!(w.call("GET", &path, None, None, &[]).await.0, StatusCode::NOT_FOUND, "a removed link is gone");
    // A typo in a list is refused, not silently ignored.
    let (_, mut s) = w.json("GET", "/api/v1/settings", "root", None).await;
    s["sharing"]["allow"] = json!(["not an id"]);
    assert_eq!(w.json("PUT", "/api/v1/settings", "root", Some(s)).await.0, StatusCode::BAD_REQUEST);
}

const OWN: &str = "/api/v1/own";

impl World {
    /// A request with bytes for a body, as an upload's piece and a picture are sent.
    async fn bytes(&self, uri: &str, user: &str, body: Vec<u8>) -> (StatusCode, Value) {
        let req = Request::builder().method("PUT").uri(uri).header("remote-user", user).body(Body::from(body)).expect("request");
        let r = self.router.clone().oneshot(req).await.expect("answer");
        let status = r.status();
        let b = r.into_body().collect().await.expect("body").to_bytes();
        (status, serde_json::from_slice(&b).unwrap_or(Value::Null))
    }

    /// The disk these tests run on may have less free than the settings keep.
    fn keep_no_space_free(&self) {
        let lib = tubekeep_files::Library::new(self._dir.path().join("library"));
        let mut s = lib.load_settings().expect("settings");
        s.files.reserve_gib = 0;
        lib.save_settings(&s).expect("save");
    }

    /// The first upload once every video of it has an outcome.
    async fn dealt_with(&self, user: &str) -> Value {
        for _ in 0..600 {
            let (_, o) = self.json("GET", OWN, user, None).await;
            let u = &o["uploads"][0];
            if u["videos"].as_array().is_some_and(|v| v.iter().all(|v| !v["outcome"].is_null())) {
                return u.clone();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the upload was not taken in");
    }
}

/// A clip of one second; `None` without ffmpeg (CI has it).
fn clip() -> Option<Vec<u8>> {
    if !std::process::Command::new("ffprobe").arg("-version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("skipped: ffmpeg/ffprobe not on PATH");
        return None;
    }
    let dir = tempfile::tempdir().expect("tmp");
    let to = dir.path().join("clip.mp4");
    let done = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i", "testsrc=d=1:s=160x90:r=5", "-c:v", "mpeg4"])
        .arg(&to)
        .status()
        .expect("ffmpeg");
    assert!(done.success());
    Some(std::fs::read(to).expect("clip"))
}

#[tokio::test]
async fn own_videos_are_uploaded_edited_and_kept_from_youtube() {
    let w = world(&["alice"]);
    w.keep_no_space_free();
    let Some(clip) = clip() else { return };
    let file = json!({ "name": "Rosa Delgado/The lake at dawn [40318].mp4", "size": clip.len() });

    // What the names say.
    let (s, plan) = w.json("POST", "/api/v1/own/plan", "bob", Some(json!({ "files": [file] }))).await;
    assert_eq!(s, StatusCode::OK, "{plan}");
    assert_eq!((&plan[0]["folder"], &plan[0]["channel"]), (&json!("Rosa Delgado"), &Value::Null));
    assert_eq!(plan[0]["videos"][0]["title"], "The lake at dawn");

    // Any user uploads; in pieces, and a piece in the wrong place is told the right one.
    let start = json!({ "into": { "name": "Rosa Delgado" }, "files": [file], "wishes": { "Rosa Delgado/The lake at dawn [40318].mp4": { "date": "2024-05-03" } } });
    let (s, up) = w.json("POST", "/api/v1/own/uploads", "bob", Some(start)).await;
    assert_eq!(s, StatusCode::CREATED, "{up}");
    let base = format!("/api/v1/own/uploads/{}", up["id"].as_str().expect("id"));
    let half = clip.len() / 2;
    assert_eq!(w.bytes(&format!("{base}/0?offset=0"), "bob", clip[..half].to_vec()).await, (StatusCode::OK, json!({ "have": half })));
    let (s, b) = w.bytes(&format!("{base}/0?offset=0"), "bob", clip[..half].to_vec()).await;
    assert_eq!((s, &b["have"]), (StatusCode::CONFLICT, &json!(half)));
    // Somebody else's upload does not exist for a user; an administrator sees it.
    assert_eq!(w.bytes(&format!("{base}/0?offset={half}"), "carol", vec![0]).await.0, StatusCode::NOT_FOUND);
    assert_eq!(w.json("GET", OWN, "carol", None).await.1["uploads"], json!([]));
    assert_eq!(w.json("GET", OWN, "alice", None).await.1["uploads"][0]["user"], "bob");
    assert_eq!(w.json("GET", OWN, "bob", None).await.1["folder"], Value::Null, "the library's disk is the administrators'");
    assert_eq!(w.bytes(&format!("{base}/0?offset={half}"), "bob", clip[half..].to_vec()).await.0, StatusCode::OK);
    let done = w.dealt_with("bob").await;
    let outcome = &done["videos"][0]["outcome"];
    assert_eq!(outcome["state"], "added", "{done}");
    let id = outcome["id"].as_str().expect("id").to_owned();
    assert!(id.starts_with("own-"));

    // It is a video like the others.
    let page = format!("/api/v1/videos/{id}");
    let (s, v) = w.json("GET", &page, "bob", None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((&v["title"], &v["upload_date"]), (&json!("The lake at dawn"), &json!("2024-05-03")));
    let channel = v["channel_id"].as_str().expect("channel").to_owned();
    assert_eq!(w.call("GET", &format!("/thumb/{id}"), Some("bob"), None, &[]).await.0, StatusCode::OK);
    assert_eq!(w.call("GET", v["media_url"].as_str().expect("media"), Some("bob"), None, &[]).await.2, clip, "not a byte changed");

    // Nothing sends it to YouTube.
    let refused = |s: StatusCode| s.is_client_error();
    assert!(refused(w.json("PUT", &format!("{page}/refresh"), "alice", Some(json!({ "queued": true }))).await.0));
    assert!(refused(w.json("POST", "/api/v1/subscriptions", "alice", Some(json!({ "target": channel }))).await.0));
    let (_, q) = w.json("POST", "/api/v1/queue", "alice", Some(json!({ "targets": [id] }))).await;
    assert!(q["queued"].as_array().is_none_or(Vec::is_empty), "{q}");

    // Changing it is for administrators, and for own videos only.
    let own = format!("/api/v1/own/videos/{id}");
    let change = json!({ "title": "The lake", "date": "2024-06-01", "description": "Cold.", "into": { "name": "Lakes" } });
    assert_eq!(w.json("PATCH", &own, "bob", Some(change.clone())).await.0, StatusCode::FORBIDDEN);
    assert_eq!(w.json("PATCH", &own, "alice", Some(change)).await.0, StatusCode::NO_CONTENT);
    let (_, v) = w.json("GET", &page, "bob", None).await;
    assert_eq!((&v["title"], &v["upload_date"], &v["channel_name"]), (&json!("The lake"), &json!("2024-06-01"), &json!("Lakes")));
    assert_eq!(w.json("POST", &format!("{own}/frame"), "alice", Some(json!({ "at": 0.5 }))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(w.bytes(&format!("{own}/picture"), "alice", b"not a picture".to_vec()).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(w.json("PATCH", "/api/v1/own/videos/jNQXAC9IVRw", "alice", Some(json!({ "title": "x" }))).await.0, StatusCode::BAD_REQUEST);
    let mine = format!("/api/v1/own/channels/{}", v["channel_id"].as_str().expect("channel"));
    assert_eq!(w.json("PATCH", &mine, "alice", Some(json!({ "name": "Waters" }))).await.0, StatusCode::NO_CONTENT);
    assert_eq!(w.json("GET", &page, "bob", None).await.1["channel_name"], "Waters");

    // Deleting leaves nothing that would keep it from being added again.
    assert!(w.json("DELETE", &format!("{page}?ignore=true"), "alice", None).await.0.is_success());
    assert_eq!(w.json("GET", &page, "alice", None).await.0, StatusCode::NOT_FOUND);
    assert!(!w.json("GET", "/api/v1/queue", "alice", None).await.1.to_string().contains(&id));
}

#[tokio::test]
async fn hostile_uploads_are_refused() {
    let w = world(&["alice"]);
    for name in ["../../etc/passwd.mp4", "/etc/x.mp4", "a/../../b.mp4", "nul\u{0}.mp4", ".tubekeep/x.mp4"] {
        let b = json!({ "into": { "name": "X" }, "files": [{ "name": name, "size": 5 }], "wishes": {} });
        let (s, a) = w.json("POST", "/api/v1/own/uploads", "bob", Some(b)).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{name:?}: {a}");
    }
    w.keep_no_space_free();
    let huge = json!({ "into": { "name": "X" }, "files": [{ "name": "a.mp4", "size": 1u64 << 60 }], "wishes": {} });
    assert_eq!(w.json("POST", "/api/v1/own/uploads", "bob", Some(huge)).await.0, StatusCode::INSUFFICIENT_STORAGE);
    assert!(w.json("DELETE", "/api/v1/own/uploads/..%2f..%2fx", "bob", None).await.0.is_client_error());
}
