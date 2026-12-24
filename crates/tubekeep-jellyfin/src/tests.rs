use super::*;
use std::cell::RefCell;
use tubekeep_core::{JellyfinSettings, Keep, UserPair};
use tubekeep_files::{Entry, UserState};
use tubekeep_ytdlp::VideoInfo;

const A: &str = "jNQXAC9IVRw";
const B: &str = "aaaaaaaaaaa";
const C: &str = "bbbbbbbbbbb";

fn st(watched: bool, position_s: f64) -> SyncState {
    SyncState { watched, position_s }
}

fn store() -> Store {
    let s = Store::open_in_memory().expect("open");
    for id in [A, B, C] {
        let info = VideoInfo::from_json(&serde_json::json!({
            "id": id, "title": "t", "channel": "jawed", "channel_id": "UC4QobU6STFB0P71PMvOGN5A",
            "upload_date": "20050424", "duration": 600, "availability": "public"
        }))
        .expect("info");
        s.upsert(&Entry {
            stem: format!("t [{id}]"),
            info,
            channel_dir: "jawed [UC4QobU6STFB0P71PMvOGN5A]".into(),
            media_ext: Some("mkv".into()),
            subtitles: Vec::new(),
            has_comments: false,
            has_live_chat: false,
            imported_from: None,
            state: UserState { keep: Keep::Archive, added_at: "2026-12-07T00:00:00Z".into(), comments_deep_at: None },
            history: Vec::new(),
        })
        .expect("upsert");
    }
    s
}

/// Jellyfin in memory: one user "tv" (id u1), items by id.
struct Fake {
    items: RefCell<Vec<Item>>,
    writes: RefCell<Vec<(String, SyncState)>>,
}

impl Fake {
    fn new(items: &[(&str, &str, SyncState, Option<i64>)]) -> Fake {
        Fake {
            items: RefCell::new(
                items
                    .iter()
                    .map(|(id, path, s, lp)| Item { id: (*id).into(), path: (*path).into(), state: *s, last_played: *lp })
                    .collect(),
            ),
            writes: RefCell::new(Vec::new()),
        }
    }
    fn state(&self, item: &str) -> SyncState {
        self.items.borrow().iter().find(|i| i.id == item).expect("item").state
    }
    fn play(&self, item: &str, s: SyncState, at: i64) {
        let mut items = self.items.borrow_mut();
        let i = items.iter_mut().find(|i| i.id == item).expect("item");
        i.state = s;
        i.last_played = Some(at);
    }
}

impl Server for Fake {
    fn users(&self) -> Result<Vec<(String, String)>, String> {
        Ok(vec![("TV".into(), "u1".into())])
    }
    fn library(&self, name: &str) -> Result<Option<String>, String> {
        Ok((name == "YouTube").then(|| "lib1".into()))
    }
    fn items(&self, user: &str, _: Option<&str>) -> Result<Vec<Item>, String> {
        assert_eq!(user, "u1");
        Ok(self.items.borrow().clone())
    }
    fn set(&self, _: &str, item: &str, s: SyncState, _: Option<&str>) -> Result<(), String> {
        self.writes.borrow_mut().push((item.into(), s));
        let mut items = self.items.borrow_mut();
        let i = items.iter_mut().find(|i| i.id == item).ok_or("no item")?;
        i.state = SyncState { watched: s.watched, position_s: if s.watched { 0.0 } else { s.position_s } };
        Ok(())
    }
}

fn settings() -> JellyfinSettings {
    JellyfinSettings {
        url: "http://jf".into(),
        users: vec![UserPair { tubekeep: "alex".into(), jellyfin: "tv".into() }],
        ..Default::default()
    }
}

#[test]
fn ids_come_from_either_layout() {
    let id = |p: &str| video_id_from_path(p).map(|v| v.to_string());
    assert_eq!(id("/srv/tubekeep/jawed [UC4QobU6STFB0P71PMvOGN5A]/2005-04-24 Me at the zoo [jNQXAC9IVRw].mkv").as_deref(), Some(A));
    assert_eq!(id("/srv/ta/videos/UC4QobU6STFB0P71PMvOGN5A/jNQXAC9IVRw.mp4").as_deref(), Some(A));
    assert_eq!(id("/media/hdd1/Movies/Heat (1995)/Heat (1995).mkv"), None);
    assert_eq!(id("/x/a [tooshort].mkv"), None);
}

#[test]
fn the_rule() {
    let (w, un, at60, at62) = (st(true, 0.0), st(false, 0.0), st(false, 60.0), st(false, 62.0));
    assert!(same(at60, at62) && same(st(true, 5.0), w) && !same(w, un));
    assert_eq!(decide(at60, at62, None, false), at60, "about the same: nothing to do");
    assert_eq!(decide(w, un, Some(un), false), w, "only tubekeep changed");
    assert_eq!(decide(un, w, Some(w), true), un, "only tubekeep changed, back to unwatched: stays unwatched though Jellyfin is newer");
    assert_eq!(decide(at60, st(false, 300.0), Some(at60), true), st(false, 300.0), "only Jellyfin changed");
    assert_eq!(decide(st(false, 100.0), st(false, 300.0), Some(at60), true), st(false, 100.0), "both changed: the newer");
    assert_eq!(decide(un, st(true, 0.0), None, true), w, "first meeting: watched anywhere stays watched");
    assert_eq!(decide(st(false, 400.0), at60, None, false), at60, "first meeting: the more recent position");
}

#[test]
fn both_ways_without_fighting() {
    let s = store();
    let tk_path = |id: &str| format!("/media/tubekeep/jawed [UC4QobU6STFB0P71PMvOGN5A]/t [{id}].mkv");
    let jf = Fake::new(&[
        ("i1", &tk_path(A), st(true, 0.0), Some(1_000)),
        ("i2", &tk_path(B), st(false, 0.0), None),
        ("i3", "/srv/ta/videos/UC4QobU6STFB0P71PMvOGN5A/bbbbbbbbbbb.mp4", st(false, 0.0), None),
        ("i4", "/media/Movies/Heat (1995).mkv", st(true, 0.0), Some(1_000)),
    ]);
    let vb: VideoId = B.parse().expect("id");
    s.put_user_state("alex", &vb, st(false, 120.0), "2026-12-18T10:00:00Z").expect("put");

    let dry = sync(&jf, &s, &settings(), true, "2026-12-18T11:00:00Z").expect("dry");
    assert_eq!((dry[0].items, dry[0].matched), (4, 3));
    assert_eq!((dry[0].to_tubekeep.clone(), dry[0].to_jellyfin.clone()), (vec![A.to_string()], vec![B.to_string()]));
    assert!(jf.writes.borrow().is_empty() && s.user_states("alex").expect("st").len() == 1, "a dry run writes nothing");

    let r = sync(&jf, &s, &settings(), false, "2026-12-18T11:00:00Z").expect("sync");
    assert!(r[0].error.is_none() && r[0].failed.is_empty());
    assert!(s.user_states("alex").expect("st")[A].0.watched, "watched in Jellyfin → watched here");
    assert_eq!(jf.state("i2"), st(false, 120.0), "the position here → Jellyfin");

    let again = sync(&jf, &s, &settings(), false, "2026-12-18T11:01:00Z").expect("again");
    assert!(again[0].to_tubekeep.is_empty() && again[0].to_jellyfin.is_empty(), "in step: nothing to do");

    // Unwatched here, after the sync: Jellyfin's older "watched" must not come back.
    let va: VideoId = A.parse().expect("id");
    s.put_user_state("alex", &va, st(false, 0.0), "2026-12-18T12:00:00Z").expect("unwatch");
    sync(&jf, &s, &settings(), false, "2026-12-18T12:01:00Z").expect("sync");
    assert_eq!(jf.state("i1"), st(false, 0.0));
    assert!(!s.user_states("alex").expect("st")[A].0.watched);

    // Watched in Jellyfin (TA's layout file): copied here.
    jf.play("i3", st(true, 0.0), 2_000_000_000);
    let r = sync(&jf, &s, &settings(), false, "2026-12-18T13:00:00Z").expect("sync");
    assert_eq!(r[0].to_tubekeep, vec![C.to_string()]);
    assert!(s.user_states("alex").expect("st")[C].0.watched);
}

#[test]
fn a_moved_library_keeps_what_was_watched() {
    // Jellyfin's library pointed at TubeArchivist's folder, then at tubekeep's: the same videos come back as new
    // items, played state empty. That is no decision to unwatch them here.
    let s = store();
    let jf = Fake::new(&[("old", "/srv/ta/videos/UC4QobU6STFB0P71PMvOGN5A/jNQXAC9IVRw.mp4", st(true, 0.0), Some(1_000))]);
    sync(&jf, &s, &settings(), false, "2026-12-18T11:00:00Z").expect("sync");
    assert!(s.user_states("alex").expect("st")[A].0.watched);
    let moved = Fake::new(&[("new", "/media/tubekeep/jawed [UC4QobU6STFB0P71PMvOGN5A]/t [jNQXAC9IVRw].mkv", st(false, 0.0), None)]);
    let r = sync(&moved, &s, &settings(), false, "2026-12-19T11:00:00Z").expect("sync after the move");
    assert!(s.user_states("alex").expect("st")[A].0.watched, "still watched here");
    assert_eq!((r[0].to_tubekeep.len(), r[0].to_jellyfin.clone()), (0, vec![A.to_string()]));
    assert!(moved.state("new").watched, "and Jellyfin's new item learns it");
    // The agreement now belongs to the new item: unwatching it in Jellyfin is believed again.
    moved.play("new", st(false, 0.0), 2_000_000_000);
    sync(&moved, &s, &settings(), false, "2026-12-19T12:00:00Z").expect("sync");
    assert!(!s.user_states("alex").expect("st")[A].0.watched);
}

#[test]
fn a_rewritten_file_keeps_its_resume_position() {
    // File updates turn an MP4 into an MKV: Jellyfin drops the old item and finds a new one at position 0. The
    // half-watched place must come back from tubekeep, not be taken for "the user started again".
    let s = store();
    let old = Fake::new(&[("old", "/media/tubekeep/jawed [UC4QobU6STFB0P71PMvOGN5A]/t [jNQXAC9IVRw].mp4", st(false, 0.0), None)]);
    old.play("old", st(false, 600.0), 1_000);
    sync(&old, &s, &settings(), false, "2026-12-19T10:00:00Z").expect("sync");
    assert_eq!(s.user_states("alex").expect("st")[A].0.position_s, 600.0, "Jellyfin's place reached tubekeep");
    let new = Fake::new(&[("new", "/media/tubekeep/jawed [UC4QobU6STFB0P71PMvOGN5A]/t [jNQXAC9IVRw].mkv", st(false, 0.0), None)]);
    let r = sync(&new, &s, &settings(), false, "2026-12-20T10:00:00Z").expect("sync after the rewrite");
    assert_eq!(r[0].to_tubekeep.len(), 0, "tubekeep keeps its place");
    assert_eq!(new.state("new").position_s, 600.0, "and the new item gets it");
}

#[test]
fn one_jellyfin_user_for_two_tubekeep_users() {
    // One person who signs in to tubekeep two ways: what one account watches reaches the other through Jellyfin.
    let s = store();
    let jf = Fake::new(&[("i1", "/media/tubekeep/jawed [UC4QobU6STFB0P71PMvOGN5A]/t [jNQXAC9IVRw].mkv", st(false, 0.0), None)]);
    let mut set = settings();
    set.users.push(UserPair { tubekeep: "bob".into(), jellyfin: "tv".into() });
    assert!(set.check().is_ok(), "{:?}", set.check());
    let va: VideoId = A.parse().expect("id");
    s.put_user_state("alex", &va, st(true, 0.0), "2026-12-18T10:00:00Z").expect("put");
    sync(&jf, &s, &set, false, "2026-12-18T11:00:00Z").expect("sync");
    assert!(jf.state("i1").watched && s.user_states("bob").expect("st")[A].0.watched, "alex → Jellyfin → bob");
    let again = sync(&jf, &s, &set, false, "2026-12-18T11:05:00Z").expect("again");
    assert!(again.iter().all(|r| r.to_tubekeep.is_empty() && r.to_jellyfin.is_empty()), "then in step");
    set.users.push(UserPair { tubekeep: "Bob".into(), jellyfin: "TV".into() });
    assert!(set.check().is_err(), "the same pair twice");
}

#[test]
fn unknown_users_and_libraries_are_reported() {
    let s = store();
    let jf = Fake::new(&[]);
    let mut set = settings();
    set.users.push(UserPair { tubekeep: "alex".into(), jellyfin: "nobody".into() });
    let r = sync(&jf, &s, &set, false, "2026-12-18T11:00:00Z").expect("sync");
    assert!(r[0].error.is_none() && r[1].error.as_deref().is_some_and(|e| e.contains("nobody")));
    set.library = "Films".into();
    assert!(sync(&jf, &s, &set, false, "t").is_err_and(|e| e.contains("Films")));
}

#[test]
fn items_parse() {
    let v = serde_json::json!({"TotalRecordCount": 2, "Items": [
        {"Id": "x1", "Path": "/a/b [jNQXAC9IVRw].mkv", "UserData": {"Played": false, "PlaybackPositionTicks": 12_340_000_000_i64, "LastPlayedDate": "2026-12-18T10:00:00.0000000Z"}},
        {"Id": "x2", "UserData": {"Played": true}}
    ]});
    let (items, total) = client::parse_items(&v);
    assert_eq!(total, 2);
    assert_eq!(items[0].state, st(false, 1234.0));
    assert_eq!(items[0].last_played, Some(1_797_588_000));
    assert_eq!((items[1].path.as_str(), items[1].state), ("", st(true, 0.0)));
}

/// A one-request-per-connection HTTP server answering from `answer(request line, body)`; returns its address
/// and every request it saw (`"METHOD path"`, the Authorization header, the body).
type Seen = std::sync::Arc<std::sync::Mutex<Vec<(String, String, String)>>>;

fn http_fake(answer: impl Fn(&str) -> (u16, String) + Send + 'static) -> (String, Seen) {
    use std::io::{BufRead, BufReader, Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let addr = format!("http://{}", l.local_addr().expect("addr"));
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for conn in l.incoming() {
            let Ok(mut c) = conn else { return };
            let mut r = BufReader::new(c.try_clone().expect("clone"));
            let mut line = String::new();
            r.read_line(&mut line).expect("line");
            let (mut auth, mut len) = (String::new(), 0usize);
            loop {
                let mut h = String::new();
                r.read_line(&mut h).expect("header");
                if h.trim().is_empty() {
                    break;
                }
                let (k, v) = h.split_once(':').unwrap_or((&h, ""));
                match k.to_ascii_lowercase().as_str() {
                    "authorization" => auth = v.trim().to_owned(),
                    "content-length" => len = v.trim().parse().unwrap_or(0),
                    _ => {}
                }
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).expect("body");
            let req = line.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
            let (status, text) = answer(&req);
            log.lock().expect("log").push((req, auth, String::from_utf8_lossy(&body).into_owned()));
            let _ = write!(
                c,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                text.len()
            );
        }
    });
    (addr, seen)
}

#[test]
fn a_jellyfin_that_is_away_is_told_from_one_that_refuses() {
    let ask = |status: u16| {
        let (url, _) = http_fake(move |_| (status, "{}".into()));
        let c = client::Client::new(&url, "SECRET");
        (c.users().expect_err("no users"), c.scan(None).expect_err("no scan"))
    };
    for status in [502, 503, 504] {
        let (users, scan) = ask(status);
        assert!(users.starts_with(client::AWAY) && users.contains(&status.to_string()), "{users}");
        assert!(scan.starts_with(client::AWAY), "{scan}");
    }
    for status in [401, 404, 500] {
        let (users, scan) = ask(status);
        assert!(!users.starts_with(client::AWAY) && !scan.starts_with(client::AWAY), "{users} / {scan}");
    }
    // Nobody listens there.
    let port = std::net::TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("addr").port();
    let e = client::Client::new(&format!("http://127.0.0.1:{port}"), "SECRET").users().expect_err("nobody");
    assert!(e.starts_with(client::AWAY), "{e}");
}

#[test]
fn the_client_speaks_jellyfins_api() {
    let (url, seen) = http_fake(|req| {
        let item = |n: usize| {
            format!(r#"{{"Id":"it{n}","Path":"/m/x [jNQXAC9IVRw].mkv","UserData":{{"Played":false,"PlaybackPositionTicks":0}}}}"#)
        };
        match req {
            "GET /Users" => (200, r#"[{"Name":"TV","Id":"abc123"}]"#.into()),
            "GET /Library/VirtualFolders" => (200, r#"[{"Name":"Movies","ItemId":"m1"},{"Name":"YouTube","ItemId":"yt1"}]"#.into()),
            r if r.starts_with("GET /Items?") && r.contains("StartIndex=0&") => {
                (200, format!(r#"{{"TotalRecordCount":1001,"Items":[{}]}}"#, (0..1000).map(item).collect::<Vec<_>>().join(",")))
            }
            r if r.starts_with("GET /Items?") => (200, format!(r#"{{"TotalRecordCount":1001,"Items":[{}]}}"#, item(1000))),
            r if r.starts_with("POST /UserItems/it7/UserData?userId=abc123") => (200, "{}".into()),
            r if r.starts_with("POST /Items/yt1/Refresh?Recursive=true") => (204, String::new()),
            "POST /Library/Refresh" => (204, String::new()),
            _ => (404, "{}".into()),
        }
    });
    let c = client::Client::new(&format!("{url}/"), "SECRET");
    assert_eq!(c.users().expect("users"), vec![("TV".to_string(), "abc123".to_string())]);
    assert_eq!(c.library("youtube").expect("lib").as_deref(), Some("yt1"));
    assert_eq!(c.items("abc123", Some("yt1")).expect("items").len(), 1001, "two pages");
    c.set("abc123", "it7", st(false, 90.5), Some("2026-12-18T10:00:00Z")).expect("set");
    assert!(c.set("abc123", "nope", st(true, 0.0), None).is_err_and(|e| e.contains("404")));
    c.scan(Some("yt1")).expect("scan one library");
    c.scan(None).expect("scan all");
    let seen = seen.lock().expect("seen");
    assert!(seen.iter().all(|(_, auth, _)| auth.starts_with("MediaBrowser ") && auth.contains("Token=\"SECRET\"")));
    let items: Vec<&String> = seen.iter().map(|(r, _, _)| r).filter(|r| r.starts_with("GET /Items")).collect();
    assert!(
        items[0].contains("userId=abc123")
            && items[0].contains("ParentId=yt1")
            && items[0].contains("Recursive=true")
            && items[0].contains("Fields=Path")
    );
    assert!(items[1].contains("StartIndex=1000"));
    let body: serde_json::Value = serde_json::from_str(&seen.iter().find(|(r, _, _)| r.contains("it7")).expect("post").2).expect("json");
    assert_eq!(body, serde_json::json!({"Played": false, "PlaybackPositionTicks": 905_000_000, "LastPlayedDate": "2026-12-18T10:00:00Z"}));
}
