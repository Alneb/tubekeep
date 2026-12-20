//! The runner against a fake yt-dlp: ordering, every retry verdict, stop + restart, live videos, and the
//! community stage. The fake writes what real yt-dlp leaves in a work directory (see tubekeep-files' tests).

use super::*;
use std::cell::RefCell;
use std::collections::HashMap;
use tubekeep_core::watch::SbCategory;
use tubekeep_core::{Availability, Keep};
use tubekeep_ytdlp::{CookieReason, VideoInfo};

const A: &str = "aaaaaaaaaaa";
const B: &str = "bbbbbbbbbbb";
const C: &str = "ccccccccccc";

fn vid(s: &str) -> VideoId {
    s.parse().expect("id")
}

fn info_json(id: &str, live_status: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id, "title": format!("Video {id}"), "description": "d", "channel": "Chan",
        "channel_id": "UC4QobU6STFB0P71PMvOGN5A", "upload_date": "20240503", "duration": 60,
        "availability": "public", "media_type": "video", "live_status": live_status, "tags": []
    })
}

/// A scripted yt-dlp. Errors are consumed in order per video; with none left, the call succeeds.
#[derive(Default)]
struct Fake {
    probe_errors: RefCell<HashMap<String, Vec<YtError>>>,
    download_errors: RefCell<HashMap<String, Vec<YtError>>>,
    live: Vec<String>,
    /// Press the stop button while downloading this video, then behave like yt-dlp being killed.
    stop_during: Option<(String, Stop)>,
    community_down: bool,
    /// What SponsorBlock answers (`None`: one sponsor segment at 1–2 s).
    segments: Option<Vec<Segment>>,
    downloads: RefCell<Vec<String>>,
    /// Scripted refresh answers per video, consumed in order; with none left, the download's metadata.
    metadata: RefCell<HashMap<String, Vec<Result<serde_json::Value, YtError>>>>,
    /// What the thumbnail URL serves (the downloaded one is `b"jpeg"`).
    thumb: Option<Vec<u8>>,
    /// Serve thumbnails like YouTube does (see the test that uses it) and record the URLs asked for.
    real_thumbs: bool,
    thumb_urls: RefCell<Vec<String>>,
    /// The comment cap of each metadata call (`None`: no comment pass), in order.
    comment_caps: RefCell<Vec<Option<u32>>>,
    probe_caps: RefCell<Vec<Option<u32>>>,
    /// The subtitle-only fetches: (people's, automatic) languages asked for.
    sub_calls: RefCell<Vec<(Vec<String>, Vec<String>)>>,
    /// What every subtitle track says (`None`: "hello").
    sub_text: Option<&'static str>,
    /// Scripted listings per URL, consumed in order; with none left, an empty listing.
    listings: RefCell<HashMap<String, Vec<Result<tubekeep_ytdlp::Listing, YtError>>>>,
    /// Every listing asked for: (url, cap).
    listed: RefCell<Vec<(String, Option<u32>)>>,
    /// The probe offers a Spanish subtitle track written by a person.
    spanish: bool,
    /// The subtitle languages each download asked for, in order.
    download_langs: RefCell<Vec<Vec<String>>>,
}

impl Fake {
    fn fail_probe(self, id: &str, e: YtError) -> Fake {
        self.probe_errors.borrow_mut().entry(id.into()).or_default().push(e);
        self
    }
    fn fail_download(self, id: &str, e: YtError) -> Fake {
        self.download_errors.borrow_mut().entry(id.into()).or_default().push(e);
        self
    }
    fn answer(self, id: &str, a: Result<serde_json::Value, YtError>) -> Fake {
        self.metadata.borrow_mut().entry(id.into()).or_default().push(a);
        self
    }
    fn next_error(map: &RefCell<HashMap<String, Vec<YtError>>>, id: &VideoId) -> Option<YtError> {
        let mut m = map.borrow_mut();
        let list = m.get_mut(id.as_str())?;
        (!list.is_empty()).then(|| list.remove(0))
    }
}

impl Sources for Fake {
    fn list(&self, url: &str, cap: Option<u32>) -> Result<tubekeep_ytdlp::Listing, YtError> {
        self.listed.borrow_mut().push((url.to_owned(), cap));
        let mut m = self.listings.borrow_mut();
        match m.get_mut(url) {
            Some(l) if !l.is_empty() => l.remove(0),
            _ => Ok(tubekeep_ytdlp::Listing::default()),
        }
    }

    fn probe(&self, id: &VideoId, comments: Option<CommentPass<'_>>) -> Result<Probe, YtError> {
        self.probe_caps.borrow_mut().push(comments.map(|c| c.cap));
        if let Some(e) = Fake::next_error(&self.probe_errors, id) {
            return Err(e);
        }
        let live = if self.live.iter().any(|l| l == id.as_str()) { "is_upcoming" } else { "not_live" };
        let mut json = info_json(id.as_str(), live);
        if self.spanish {
            json["subtitles"] = serde_json::json!({"es": [{"ext": "json3", "url": "https://www.youtube.com/api/timedtext?lang=es"}]});
        }
        Ok(Probe { info: VideoInfo::from_json(&json)?, json })
    }

    fn download(
        &self,
        plan: &DownloadPlan,
        work: &Path,
        cancelled: &dyn Fn() -> bool,
        on_progress: &mut dyn FnMut(Progress),
    ) -> Result<(), YtError> {
        let id = plan.video.as_str().to_owned();
        // The download runs from the probe's JSON, saved in the work directory: no second page load.
        let saved = plan.info_json.as_deref().expect("the probe's JSON is handed over");
        assert!(saved.is_file() && saved.starts_with(work), "{}", saved.display());
        self.downloads.borrow_mut().push(id.clone());
        self.download_langs.borrow_mut().push(plan.manual_langs.iter().chain(&plan.auto_langs).cloned().collect());
        std::fs::create_dir_all(work).map_err(|e| YtError::Io(e.to_string()))?;
        let w = |name: &str, body: &[u8]| std::fs::write(work.join(format!("{id}.{name}")), body).map_err(|e| YtError::Io(e.to_string()));
        w("f137.mp4.part", b"half")?;
        if let Some((stop_id, stop)) = &self.stop_during
            && *stop_id == id
            && !stop.requested()
        {
            stop.request();
            assert!(cancelled(), "the runner's cancel check sees the stop");
            return Err(YtError::Cancelled);
        }
        if let Some(e) = Fake::next_error(&self.download_errors, &plan.video) {
            return Err(e);
        }
        on_progress(Progress {
            status: "downloading".into(),
            downloaded_bytes: 50,
            total_bytes: Some(100),
            speed: None,
            eta_seconds: None,
            filename: None,
            stream: None,
            postprocessor: None,
        });
        std::fs::remove_file(work.join(format!("{id}.f137.mp4.part"))).map_err(|e| YtError::Io(e.to_string()))?;
        w("mkv", b"video")?;
        w("info.json", info_json(&id, "not_live").to_string().as_bytes())?;
        w("jpg", b"jpeg")?;
        on_progress(Progress {
            status: "finished".into(),
            downloaded_bytes: 100,
            total_bytes: Some(100),
            speed: None,
            eta_seconds: None,
            filename: None,
            stream: None,
            postprocessor: None,
        });
        Ok(())
    }

    fn sponsorblock(&self, _id: &VideoId) -> Result<Vec<Segment>, NetError> {
        if self.community_down {
            return Err(NetError::Status { service: "SponsorBlock", code: 503 });
        }
        Ok(self.segments.clone().unwrap_or_else(|| vec![seg(SbCategory::Sponsor, 1.0, 2.0, 3)]))
    }

    fn votes(&self, _id: &VideoId) -> Result<Option<Votes>, NetError> {
        if self.community_down {
            return Err(NetError::Http { service: "RYD", message: "timed out".into() });
        }
        Ok(Some(Votes { likes: 10, dislikes: 1, rating: 4.6 }))
    }

    fn subtitles(&self, plan: &DownloadPlan, work: &Path) -> Result<(), YtError> {
        assert!(plan.info_json.as_deref().is_some_and(Path::is_file), "subtitles come from the refresh's own JSON");
        self.sub_calls.borrow_mut().push((plan.manual_langs.clone(), plan.auto_langs.clone()));
        let text = self.sub_text.unwrap_or("hello");
        let cue = format!(r#"{{"events":[{{"tStartMs":0,"dDurationMs":1000,"segs":[{{"utf8":"{text}"}}]}}]}}"#);
        for l in plan.manual_langs.iter().chain(&plan.auto_langs) {
            std::fs::write(work.join(format!("{}.{l}.json3", plan.video)), &cue).map_err(|e| YtError::Io(e.to_string()))?;
        }
        Ok(())
    }

    fn metadata(&self, id: &VideoId, comments: Option<tubekeep_ytdlp::CommentPass<'_>>) -> Result<Probe, YtError> {
        self.comment_caps.borrow_mut().push(comments.map(|c| c.cap));
        let scripted = self.metadata.borrow_mut().get_mut(id.as_str()).and_then(|l| (!l.is_empty()).then(|| l.remove(0)));
        let mut json = scripted.unwrap_or_else(|| Ok(info_json(id.as_str(), "not_live")))?;
        if comments.is_some() {
            json["comments"] = serde_json::json!([
                {"id": "c1", "parent": "root", "text": "first"},
                {"id": "c1.r", "parent": "c1", "text": "a reply"}
            ]);
        }
        json["thumbnail"] = serde_json::json!(format!("https://i.ytimg.com/vi/{id}/maxresdefault.jpg"));
        if self.real_thumbs {
            // Shaped like jNQXAC9IVRw's real info.json (2026-12-07): the top-level `thumbnail` is a signed
            // JPEG, the list ends with WebP entries, the very last of which does not exist for old videos.
            json["thumbnail"] = serde_json::json!(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg?sqp=x&rs=y"));
            json["thumbnails"] = serde_json::json!([
                {"id": "36", "url": format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg?sqp=x&rs=y")},
                {"id": "37", "url": format!("https://i.ytimg.com/vi_webp/{id}/hqdefault.webp")},
                {"id": "41", "url": format!("https://i.ytimg.com/vi_webp/{id}/maxresdefault.webp")},
            ]);
        }
        Ok(Probe { info: VideoInfo::from_json(&json)?, json })
    }

    fn thumbnail(&self, url: &str) -> Result<Option<Vec<u8>>, NetError> {
        self.thumb_urls.borrow_mut().push(url.to_owned());
        if self.real_thumbs {
            // maxres is missing; the hq WebP is what the download stored (the fake download writes b"jpeg");
            // the JPEG is the same picture in another encoding.
            return Ok(if url.contains("maxresdefault") {
                None
            } else if url.ends_with(".webp") {
                Some(b"jpeg".to_vec())
            } else {
                Some(b"other encoding".to_vec())
            });
        }
        Ok(Some(self.thumb.clone().unwrap_or_else(|| b"jpeg".to_vec())))
    }
}

/// A library + index on disk (a file, so a "restart" can reopen it) with some items queued.
struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    db: PathBuf,
    config: Config,
}

impl World {
    fn new(queue: &[(&str, bool)]) -> World {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path().join("library");
        let db = root.join(".tubekeep/index.db");
        std::fs::create_dir_all(db.parent().expect("parent")).expect("mkdir");
        let store = Store::open(&db).expect("open");
        for (i, (id, priority)) in queue.iter().enumerate() {
            let item = QueueItem::pending(vid(id), Keep::Archive, *priority, format!("2026-12-07T00:00:0{i}Z"), None);
            store.queue_put(&item, false).expect("put");
        }
        let mut config = Config::new(root.join(".tubekeep/work"));
        config.pause = Duration::ZERO;
        // The deep comment pass has its own test; elsewhere it would only add a comment call to every refresh.
        config.settings.comments.deep_max = 0;
        World { _dir: dir, root, db, config }
    }

    fn store(&self) -> Store {
        Store::open(&self.db).expect("open")
    }

    fn refresh(&self, fake: &Fake, ids: &[&str]) -> (RunEnd, Vec<Event>) {
        let mut events = Vec::new();
        let ids: Vec<VideoId> = ids.iter().map(|i| vid(i)).collect();
        let end = refresh(&self.store(), &Library::new(&self.root), fake, &self.config, &Stop::new(), &ids, &mut |e| events.push(e))
            .expect("refresh");
        (end, events)
    }

    fn run(&self, fake: &Fake, stop: &Stop) -> (RunEnd, Vec<Event>) {
        let mut events = Vec::new();
        let end = run(&self.store(), &Library::new(&self.root), fake, &self.config, stop, &mut |e| events.push(e)).expect("run");
        (end, events)
    }
}

fn finished(events: &[Event]) -> (usize, usize, usize) {
    match events.last() {
        Some(Event::RunFinished { done, failed, waiting, .. }) => (*done, *failed, *waiting),
        other => panic!("last event is not RunFinished: {other:?}"),
    }
}

#[test]
fn drains_the_queue_priority_first_through_all_five_stages() {
    let w = World::new(&[(A, false), (B, true)]);
    let fake = Fake::default();
    let (end, events) = w.run(&fake, &Stop::new());
    assert_eq!(end, RunEnd::Drained);
    assert_eq!(*fake.downloads.borrow(), [B, A], "priority first");
    assert_eq!(finished(&events), (2, 0, 0));
    assert!(matches!(events[0], Event::RunStarted { pending: 2 }));

    let stages: Vec<Stage> = events
        .iter()
        .filter_map(|e| match e {
            Event::Stage { id, stage, .. } if id.as_str() == A => Some(*stage),
            _ => None,
        })
        .collect();
    stages.windows(2).for_each(|p| assert!(p[0].label().0 <= p[1].label().0, "stages in order: {stages:?}"));
    assert_eq!(stages.last(), Some(&Stage::Community));
    assert!(
        events.iter().any(|e| matches!(e, Event::Progress { fraction: Some(f), .. } if *f == 1.0)),
        "the finish is never throttled away"
    );

    let store = w.store();
    assert!(store.queue_list().expect("list").is_empty(), "both left the queue");
    assert_eq!(store.list().expect("list").len(), 2, "both indexed");
    assert!(store.sponsorblock_get(&vid(A)).expect("sb").is_some());
    assert_eq!(store.votes_get(&vid(A)).expect("votes").map(|v| v.dislikes), Some(1));
    let chan = w.root.join("Chan [UC4QobU6STFB0P71PMvOGN5A]");
    let sidecar = chan.join(format!("2024-05-03 Video {A} [{A}].community.json"));
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&sidecar).expect("community sidecar")).expect("json");
    assert_eq!(json["sponsorblock"][0]["category"], "sponsor");
    assert_eq!(json["votes"]["likes"], 10);
    assert!(!w.config.work_root.join(A).exists(), "work directory removed");
    // The sidecar does not confuse a rebuild.
    let (entries, notes) = Library::new(&w.root).scan().expect("scan");
    assert_eq!((entries.len(), notes), (2, Vec::<String>::new()));
}

#[test]
fn each_failure_kind_gets_its_verdict_and_the_run_goes_on() {
    let w = World::new(&[(A, false), (B, false), (C, false)]);
    let fake =
        Fake::default().fail_probe(A, YtError::Unavailable(Availability::Deleted)).fail_download(B, YtError::Network("timed out".into()));
    let (end, events) = w.run(&fake, &Stop::new());
    assert_eq!(end, RunEnd::Drained);
    assert_eq!(finished(&events), (1, 1, 1), "C done, A failed, B waiting");

    let store = w.store();
    let a = store.queue_get(&vid(A)).expect("get").expect("a");
    assert!(matches!(a.state, QueueState::Failed { ref message } if message.contains("was removed")), "{a:?}");
    let b = store.queue_get(&vid(B)).expect("get").expect("b");
    assert_eq!(b.state, QueueState::Pending { priority: false });
    assert_eq!(b.attempts, 1);
    let waiting = b.waiting.expect("waiting");
    assert!(waiting.until > unix_now() + 60, "5 minutes, not now");
    assert!(waiting.last_error.contains("timed out"));
    assert_eq!(store.queue_get(&vid(B)).expect("get").expect("b").title, format!("Video {B}"), "probe described it");
    assert!(w.config.work_root.join(B).join(format!("{B}.f137.mp4.part")).exists(), "partial files kept for the resume");
}

#[test]
fn a_transient_error_fails_the_item_on_the_last_attempt() {
    let w = World::new(&[(A, false)]);
    let store = w.store();
    store.queue_wait(&vid(A), 0, "earlier").expect("wait");
    store.queue_wait(&vid(A), 0, "earlier").expect("wait");
    let fake = Fake::default().fail_download(A, YtError::Other("ERROR: something new".into()));
    let (_, events) = w.run(&fake, &Stop::new());
    assert_eq!(finished(&events), (0, 1, 0));
    assert!(matches!(store.queue_get(&vid(A)).expect("get").expect("a").state, QueueState::Failed { .. }));
}

#[test]
fn a_broken_setup_stops_the_run_and_touches_nothing() {
    for err in [YtError::JsChallenge, YtError::NotInstalled("x".into())] {
        let w = World::new(&[(A, false), (B, false)]);
        let fake = Fake::default().fail_probe(A, err.clone());
        let (end, events) = w.run(&fake, &Stop::new());
        assert!(matches!(end, RunEnd::NeedsFix { .. }), "{err:?} → {end:?}");
        assert_eq!(finished(&events), (0, 0, 0));
        let a = w.store().queue_get(&vid(A)).expect("get").expect("a");
        assert_eq!((a.state, a.attempts, a.waiting), (QueueState::Pending { priority: false }, 0, None), "untouched");
        assert!(fake.downloads.borrow().is_empty(), "B was not tried either");
    }
}

#[test]
fn an_age_gate_fails_only_that_video() {
    let w = World::new(&[(A, false), (B, false)]);
    let fake = Fake::default().fail_probe(A, YtError::NeedsCookies(CookieReason::AgeRestricted));
    let (end, events) = w.run(&fake, &Stop::new());
    assert_eq!(end, RunEnd::Drained);
    assert_eq!(finished(&events), (1, 1, 0));
}

#[test]
fn a_rate_limit_holds_the_item_and_ends_the_run() {
    let w = World::new(&[(A, false), (B, false)]);
    let fake = Fake::default().fail_download(A, YtError::RateLimited);
    let (end, _) = w.run(&fake, &Stop::new());
    let RunEnd::BackOff { until, .. } = end else { panic!("{end:?}") };
    assert!(until >= unix_now() + 29 * 60);
    assert_eq!(*fake.downloads.borrow(), [A], "B not tried while throttled");
    assert_eq!(w.store().queue_get(&vid(A)).expect("get").expect("a").waiting.map(|x| x.until), Some(until));
}

#[test]
fn a_refused_caption_file_keeps_the_video_without_subtitles() {
    let mut world = World::new(&[(A, false), (B, false)]);
    world.config.settings.subtitle_langs = vec!["es".into()];
    let why = "ERROR: Unable to download video subtitles for 'es': HTTP Error 429: Too Many Requests";
    let fake = Fake { spanish: true, ..Fake::default() }.fail_download(A, YtError::Subtitles(why.into()));
    let (end, events) = world.run(&fake, &Stop::new());
    assert_eq!(end, RunEnd::Drained, "a caption file is no reason to stop the run");
    assert_eq!(finished(&events), (2, 0, 0));
    assert_eq!(*fake.downloads.borrow(), [A, A, B]);
    let langs = fake.download_langs.borrow();
    assert_eq!((langs[0].as_slice(), langs[1].as_slice(), langs[2].as_slice()), (&["es".to_owned()][..], &[][..], &["es".to_owned()][..]));
    assert!(
        events.iter().any(
            |e| matches!(e, Event::Note { id, text } if id.as_str() == A && text.contains("subtitles skipped") && text.contains("429"))
        ),
        "the note says why and what comes next"
    );
    assert!(world.store().queue_get(&vid(A)).expect("get").is_none(), "downloaded, off the queue");
}

#[test]
fn comments_after_filing_come_in_a_call_of_their_own_and_never_fail_the_video() {
    let mut w = World::new(&[(A, false), (B, false)]);
    w.config.settings.comments.when = tubekeep_core::CommentTiming::AfterFiling;
    let refused = YtError::NeedsCookies(tubekeep_ytdlp::CookieReason::BotCheck);
    let fake = Fake::default().answer(B, Err(refused));
    let (end, events) = w.run(&fake, &Stop::new());
    assert_eq!(end, RunEnd::Drained);
    assert_eq!(finished(&events), (2, 0, 0), "a comment problem is not a failed download");
    assert_eq!(*fake.probe_caps.borrow(), [None, None], "the probe asks for no comments");
    assert_eq!(*fake.comment_caps.borrow(), [Some(1000), Some(1000)], "one comment call per filed video");
    let store = w.store();
    assert!(store.video(&vid(A)).expect("v").expect("row").has_comments, "A got its comments");
    assert!(!store.video(&vid(B)).expect("v").expect("row").has_comments);
    assert!(events.iter().any(|e| matches!(e, Event::Note { id, text } if id.as_str() == B && text.starts_with("comments not read"))));

    let mut w = World::new(&[(A, false)]);
    w.config.settings.comments.when = tubekeep_core::CommentTiming::WithDownload;
    let fake = Fake::default();
    w.run(&fake, &Stop::new());
    assert_eq!(
        (fake.probe_caps.borrow().as_slice(), fake.comment_caps.borrow().len()),
        (&[Some(1000)][..], 0),
        "the default: with the probe"
    );
}

#[test]
fn stop_mid_download_then_a_restart_finishes_the_item() {
    let w = World::new(&[(A, false), (B, false)]);
    let stop = Stop::new();
    let fake = Fake { stop_during: Some((A.into(), stop.clone())), ..Fake::default() };
    let (end, events) = w.run(&fake, &stop);
    assert_eq!(end, RunEnd::Stopped);
    assert_eq!(finished(&events), (0, 0, 0));
    let a = w.store().queue_get(&vid(A)).expect("get").expect("a");
    assert_eq!((a.state, a.attempts, a.waiting), (QueueState::Pending { priority: false }, 0, None), "a stop is not a failure");
    assert!(w.config.work_root.join(A).join(format!("{A}.f137.mp4.part")).exists(), "partial file kept");

    // "Restart": a fresh connection, a fresh stop button, the same files.
    let (end, events) = w.run(&Fake::default(), &Stop::new());
    assert_eq!(end, RunEnd::Drained);
    assert_eq!(finished(&events), (2, 0, 0));
    assert!(w.store().contains(&vid(A)).expect("contains"));
}

#[test]
fn a_stop_during_the_pause_ends_the_run_at_once() {
    let mut w = World::new(&[(A, false), (B, false)]);
    w.config.pause = Duration::from_secs(3600);
    let stop = Stop::new();
    let other = stop.clone();
    let t = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(100));
        other.request();
    });
    let started = std::time::Instant::now();
    let (end, events) = w.run(&Fake::default(), &stop);
    t.join().expect("join");
    assert_eq!(end, RunEnd::Stopped);
    assert!(started.elapsed() < Duration::from_secs(30), "the hour-long pause was cut short");
    assert_eq!(finished(&events), (1, 0, 0));
}

#[test]
fn a_live_video_waits_without_using_an_attempt() {
    let w = World::new(&[(A, false), (B, false)]);
    let fake = Fake { live: vec![A.into()], ..Fake::default() };
    let (end, events) = w.run(&fake, &Stop::new());
    assert_eq!(end, RunEnd::Drained);
    assert_eq!(finished(&events), (1, 0, 1));
    let a = w.store().queue_get(&vid(A)).expect("get").expect("a");
    assert_eq!(a.attempts, 0);
    assert!(a.waiting.expect("waiting").until > unix_now() + 3600);
}

fn seg(category: SbCategory, start_s: f64, end_s: f64, votes: i64) -> Segment {
    Segment { uuid: "u".into(), category, start_s, end_s, votes, locked: false }
}

#[test]
fn sponsorblock_changes_go_in_the_history_and_votes_do_not() {
    let w = World::new(&[(A, false)]);
    w.run(&Fake::default(), &Stop::new());
    let history = |w: &World| w.store().history(&vid(A)).expect("history");
    assert!(history(&w).is_empty(), "the first answer is not a change");

    // Same segment, more votes and a float wobble: nothing to record.
    w.refresh(&Fake { segments: Some(vec![seg(SbCategory::Sponsor, 1.00001, 2.0, 40)]), ..Fake::default() }, &[A]);
    assert!(history(&w).iter().all(|l| l.changes.sponsorblock.is_none()), "{:?}", history(&w));

    let now = vec![seg(SbCategory::Sponsor, 1.0, 2.0, 40), seg(SbCategory::Outro, 50.0, 60.0, 1)];
    let (_, events) = w.refresh(&Fake { segments: Some(now), ..Fake::default() }, &[A]);
    let lines: Vec<_> = history(&w).into_iter().filter_map(|l| l.changes.sponsorblock).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].added.iter().map(|s| (s.category, s.start_s)).collect::<Vec<_>>(), [(SbCategory::Outro, 50.0)]);
    assert!(lines[0].removed.is_empty());
    assert!(events.iter().any(|e| matches!(e, Event::Note { text, .. } if text.contains("1 new, 0 gone"))), "{events:?}");

    // The file is the truth: a rebuild reads the same line back.
    let (entries, _) = Library::new(&w.root).scan().expect("scan");
    assert!(entries[0].history.iter().any(|l| l.changes.sponsorblock.is_some()));

    // Gone again.
    w.refresh(&Fake { segments: Some(vec![]), ..Fake::default() }, &[A]);
    let last = history(&w).into_iter().rev().find_map(|l| l.changes.sponsorblock).expect("line");
    assert_eq!((last.added.len(), last.removed.len()), (0, 2));
}

#[test]
fn community_outages_are_notes_not_failures() {
    let w = World::new(&[(A, false)]);
    let fake = Fake { community_down: true, ..Fake::default() };
    let (end, events) = w.run(&fake, &Stop::new());
    assert_eq!(end, RunEnd::Drained);
    assert_eq!(finished(&events), (1, 0, 0));
    let notes: Vec<&str> =
        events.iter().filter_map(|e| if let Event::Note { text, .. } = e { Some(text.as_str()) } else { None }).collect();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(w.store().sponsorblock_get(&vid(A)).expect("sb").is_none(), "never asked successfully: stays 'unknown'");
}

#[test]
fn verdict_table() {
    let now = 1000;
    assert_eq!(decide(&YtError::Unavailable(Availability::Private), 0, now, 3), Verdict::Fail);
    assert_eq!(decide(&YtError::FormatUnavailable, 0, now, 3), Verdict::Fail);
    assert_eq!(decide(&YtError::Network("x".into()), 0, now, 3), Verdict::Wait { until: now + 300 });
    assert_eq!(decide(&YtError::Network("x".into()), 2, now, 3), Verdict::Fail);
    assert_eq!(decide(&YtError::Cancelled, 0, now, 3), Verdict::Stop(RunEnd::Stopped));
    assert!(
        matches!(decide(&YtError::Offline("dns".into()), 0, now, 3), Verdict::Stop(RunEnd::BackOff { until, .. }) if until == now + 300),
        "offline: the run stops, the item untouched"
    );
    assert!(matches!(decide(&YtError::JsChallenge, 0, now, 3), Verdict::Stop(RunEnd::NeedsFix { .. })));
    assert!(matches!(decide(&YtError::RateLimited, 0, now, 3), Verdict::WaitAndStop { until: 2800, .. }));
}

#[test]
fn events_serialize_for_the_event_stream() {
    let e = Event::Stage { id: vid(A), stage: Stage::Download, detail: "x".into() };
    assert_eq!(serde_json::to_string(&e).expect("json"), format!(r#"{{"event":"stage","id":"{A}","stage":"download","detail":"x"}}"#));
    let e = Event::RunFinished { end: RunEnd::BackOff { until: 5, message: "m".into() }, done: 1, failed: 0, waiting: 2 };
    assert!(serde_json::to_string(&e).expect("json").contains(r#""end":{"reason":"back_off","until":5,"message":"m"}"#));
}

fn refreshed(events: &[Event]) -> Vec<(String, Vec<String>)> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Refreshed { id, changed } => Some((id.as_str().to_owned(), changed.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn refresh_records_a_new_title_and_thumbnail_and_nothing_when_unchanged() {
    let w = World::new(&[(A, false), (B, false)]);
    assert_eq!(w.run(&Fake::default(), &Stop::new()).0, RunEnd::Drained);

    let mut new = info_json(A, "not_live");
    new["title"] = serde_json::json!("A better title");
    let fake = Fake { thumb: Some(b"new thumbnail".to_vec()), ..Fake::default() }.answer(A, Ok(new));
    let (end, events) = w.refresh(&fake, &[A, B]);
    assert_eq!(end, RunEnd::Drained);
    assert_eq!(
        refreshed(&events),
        [(A.to_owned(), vec!["title".to_owned(), "thumbnail".to_owned()]), (B.to_owned(), vec!["thumbnail".to_owned()]),]
    );
    let store = w.store();
    assert!(store.list().expect("list").iter().any(|r| r.title == "A better title"));
    assert_eq!(store.history(&vid(A)).expect("history").len(), 1);
    assert!(store.refresh_candidates().expect("cands").iter().all(|c| c.checked_at.is_some()));

    // Same answers again: nothing new, nothing written.
    let fake = Fake { thumb: Some(b"new thumbnail".to_vec()), ..Fake::default() }.answer(
        A,
        Ok({
            let mut j = info_json(A, "not_live");
            j["title"] = serde_json::json!("A better title");
            j
        }),
    );
    let (_, events) = w.refresh(&fake, &[A, B]);
    assert_eq!(refreshed(&events), [(A.to_owned(), vec![]), (B.to_owned(), vec![])]);
    assert_eq!(w.store().history(&vid(A)).expect("history").len(), 1);
}

#[test]
fn a_refresh_fetches_the_subtitles_again_and_keeps_the_old_versions() {
    let mut w = World::new(&[(A, false)]);
    assert_eq!(w.run(&Fake::default(), &Stop::new()).0, RunEnd::Drained);
    w.config.settings.auto_caption_langs = vec!["de".into()];
    w.config.settings.subtitle_langs = vec!["en".into(), "es".into()];
    let answer = || {
        let mut j = info_json(A, "not_live");
        j["subtitles"] = serde_json::json!({"en": [{"ext": "json3"}], "ja": [{"ext": "json3"}]});
        j["automatic_captions"] = serde_json::json!({"de": [{"ext": "json3"}], "en": [{"ext": "json3"}]});
        Ok(j)
    };
    let fake = Fake::default().answer(A, answer());
    let (end, events) = w.refresh(&fake, &[A]);
    assert_eq!(end, RunEnd::Drained);
    assert_eq!(*fake.sub_calls.borrow(), [(vec!["en".to_owned()], vec!["de".to_owned()])], "ja is not asked for");
    assert!(events.iter().any(|e| matches!(e, Event::Note { text, .. } if text == "subtitles added: de.auto, en")), "{events:?}");
    let (dir, stem) = w.store().location(&vid(A)).expect("loc").expect("there");
    assert!(w.root.join(&dir).join(format!("{stem}.en.srt")).is_file() && w.root.join(&dir).join(format!("{stem}.de.auto.vtt")).is_file());
    assert!(!w.config.work_root.join(A).exists(), "the scratch goes");

    // All there now: the next refresh asks again, and the same tracks change nothing.
    let fake = Fake::default().answer(A, answer());
    w.refresh(&fake, &[A]);
    assert_eq!(fake.sub_calls.borrow().len(), 1, "asked again");
    assert!(w.store().history(&vid(A)).expect("history").iter().all(|h| h.changes.subtitles.is_none()));

    // YouTube edited them: the new versions replace the stored ones, the old ones are kept and named.
    let fake = Fake { sub_text: Some("hello, edited"), ..Fake::default() }.answer(A, answer());
    let (_, events) = w.refresh(&fake, &[A]);
    assert!(
        events.iter().any(
            |e| matches!(e, Event::Note { text, .. } if text == "subtitles changed on YouTube: de.auto, en (the old versions are kept)")
        ),
        "{events:?}"
    );
    let dir = w.root.join(&dir);
    let kept: Vec<String> = std::fs::read_dir(&dir)
        .expect("dir")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.contains(".was-") && n.ends_with(".json3.zst"))
        .collect();
    assert_eq!(kept.len(), 2, "{kept:?}");
    assert!(std::fs::read_to_string(dir.join(format!("{stem}.en.srt"))).expect("srt").contains("hello, edited"));
    let (entry, _) = Library::new(&w.root).read_one(&dir.file_name().expect("name").to_string_lossy(), &stem).expect("entry");
    assert_eq!(entry.subtitles.len(), 2, "the kept versions are not tracks: {:?}", entry.subtitles);
    let line = entry.history.last().expect("a history line");
    let mut named = line.changes.subtitles.clone().expect("subtitles named");
    named.sort();
    let mut kept = kept;
    kept.sort();
    assert_eq!(named, kept);
}

#[test]
fn a_refresh_rations_subtitles_and_deep_comment_passes() {
    let mut w = World::new(&[(A, false), (B, false)]);
    assert_eq!(w.run(&Fake::default(), &Stop::new()).0, RunEnd::Drained);
    w.config.settings.subtitle_langs = vec!["en".into()];
    w.config.refresh.subtitles_per_night = 1;
    w.config.settings.comments.deep_max = 5000;
    w.config.settings.comments.deep_per_night = 1;
    w.config.settings.comments.deep_after_days = 0;
    let answer = |id: &str| {
        let mut j = info_json(id, "not_live");
        j["subtitles"] = serde_json::json!({"en": [{"ext": "json3"}]});
        Ok(j)
    };
    let fake = Fake::default().answer(A, answer(A)).answer(B, answer(B));
    w.refresh(&fake, &[A, B]);
    assert_eq!(fake.sub_calls.borrow().len(), 1, "one subtitle fetch per night");
    let deep = fake.comment_caps.borrow().iter().filter(|c| c.is_some()).count();
    assert_eq!(deep, 1, "one deep pass per night: {:?}", fake.comment_caps.borrow());
}

#[test]
fn gone_needs_two_answers_and_a_throttle_is_not_gone() {
    let mut w = World::new(&[(A, false)]);
    assert_eq!(w.run(&Fake::default(), &Stop::new()).0, RunEnd::Drained);

    // YouTube's throttle says "Video unavailable" too: it must end the run, not mark anything.
    let throttle =
        tubekeep_ytdlp::classify("ERROR: [youtube] aaaaaaaaaaa: Video unavailable. This content isn’t available, try again later.");
    let (end, events) = w.refresh(&Fake::default().answer(A, Err(throttle)), &[A]);
    assert!(matches!(end, RunEnd::BackOff { .. }), "{end:?}");
    assert!(refreshed(&events).is_empty());
    assert!(w.store().refresh_candidates().expect("c")[0].suspect.is_none());

    // First "private": only a suspicion; the index still says public.
    let (_, events) = w.refresh(&Fake::default().answer(A, Err(YtError::Unavailable(Availability::Private))), &[A]);
    assert!(events.iter().any(|e| matches!(e, Event::Suspect { availability: Availability::Private, .. })));
    assert_eq!(finished(&events), (0, 0, 1));
    assert_eq!(w.store().list().expect("list")[0].availability, Availability::Public);

    // Second look too early (default recheck is 20 h): still only suspected.
    let (_, events) = w.refresh(&Fake::default().answer(A, Err(YtError::Unavailable(Availability::Private))), &[A]);
    assert_eq!(finished(&events), (0, 0, 1));

    // Second look after the wait: confirmed, written to the history and the index.
    w.config.refresh.recheck = Duration::ZERO;
    let (_, events) = w.refresh(&Fake::default().answer(A, Err(YtError::Unavailable(Availability::Private))), &[A]);
    assert_eq!(refreshed(&events), [(A.to_owned(), vec!["availability".to_owned()])]);
    let store = w.store();
    assert_eq!(store.list().expect("list")[0].availability, Availability::Private);
    assert!(store.refresh_candidates().expect("c")[0].suspect.is_none());

    // It comes back: a successful probe is believed at once (being served is not ambiguous).
    let (_, events) = w.refresh(&Fake::default(), &[A]);
    assert_eq!(refreshed(&events), [(A.to_owned(), vec!["availability".to_owned()])]);
    assert_eq!(w.store().list().expect("list")[0].availability, Availability::Public);
    assert_eq!(w.store().history(&vid(A)).expect("h").len(), 2);
}

#[test]
fn a_bot_wall_stops_the_refresh_and_a_network_error_skips_one() {
    let w = World::new(&[(A, false), (B, false)]);
    assert_eq!(w.run(&Fake::default(), &Stop::new()).0, RunEnd::Drained);
    let fake =
        Fake::default().answer(A, Err(YtError::Network("timed out".into()))).answer(B, Err(YtError::NeedsCookies(CookieReason::BotCheck)));
    let (end, events) = w.refresh(&fake, &[A, B]);
    assert!(matches!(end, RunEnd::BackOff { .. }), "the bot wall is waited out: {end:?}");
    assert!(events.iter().any(|e| matches!(e, Event::Skipped { id, .. } if id.as_str() == A)));
    assert!(w.store().refresh_candidates().expect("c").iter().all(|c| c.checked_at.is_none()), "nothing counted as checked");
}

#[test]
fn refresh_compares_the_thumbnail_yt_dlp_would_write_not_the_top_level_one() {
    // Regression from real data: comparing with `thumbnail` reported a change right after every download.
    let w = World::new(&[(A, false)]);
    assert_eq!(w.run(&Fake::default(), &Stop::new()).0, RunEnd::Drained);
    let fake = Fake { real_thumbs: true, ..Fake::default() };
    let (_, events) = w.refresh(&fake, &[A]);
    assert_eq!(refreshed(&events), [(A.to_owned(), vec![])], "{events:?}");
    let asked = fake.thumb_urls.borrow();
    assert_eq!(asked.len(), 2, "last entry first (404), then the next one: {asked:?}");
    assert!(asked[0].contains("maxresdefault.webp") && asked[1].contains("hqdefault.webp"));
}

#[test]
fn the_deep_comment_pass_runs_once_merges_and_survives_a_comment_failure() {
    let mut w = World::new(&[(A, false)]);
    assert_eq!(w.run(&Fake::default(), &Stop::new()).0, RunEnd::Drained);
    w.config.settings.comments.deep_max = 5000;

    // A comment pass that fails for a comment reason: the refresh still happens, without comments.
    let fake = Fake::default().answer(A, Err(YtError::BadOutput("Incomplete data received for comment reply thread".into())));
    let (_, events) = w.refresh(&fake, &[A]);
    assert_eq!(*fake.comment_caps.borrow(), [Some(5000), None], "tried with comments, then without");
    assert_eq!(finished(&events), (1, 0, 0));
    assert!(events.iter().any(|e| matches!(e, Event::Note { text, .. } if text.contains("comment pass failed"))));

    // Next refresh: the deep pass, merged into the file; the state file remembers it.
    let fake = Fake::default();
    let (_, events) = w.refresh(&fake, &[A]);
    assert_eq!(*fake.comment_caps.borrow(), [Some(5000)]);
    assert!(events.iter().any(|e| matches!(e, Event::Note { text, .. } if text.contains("deep pass brought 2 (2 new"))), "{events:?}");
    let (dir, stem) = w.store().location(&vid(A)).expect("loc").expect("row");
    let (entry, _) = Library::new(&w.root).read_one(&dir, &stem).expect("read");
    assert!(entry.has_comments && entry.state.comments_deep_at.is_some());
    assert!(w.store().video(&vid(A)).expect("v").expect("row").has_comments, "the index knows too");
    let kept: serde_json::Value = serde_json::from_slice(
        &tubekeep_files::player::read_zst(&w.root.join(&dir).join(format!("{stem}.comments.json.zst"))).expect("read").expect("file"),
    )
    .expect("json");
    assert_eq!(kept.as_array().map(Vec::len), Some(2));
    assert!(kept[0]["_first_seen"].is_i64());

    // Once only.
    let fake = Fake::default();
    w.refresh(&fake, &[A]);
    assert_eq!(*fake.comment_caps.borrow(), [None]);
}

#[test]
fn the_deep_comment_pass_waits_until_the_video_has_settled() {
    use tubekeep_files::{Entry, UserState};
    let limits = tubekeep_core::CommentLimits::default();
    let info = tubekeep_ytdlp::VideoInfo::from_json(&info_json(A, "not_live")).expect("info"); // uploaded 2024-05-03
    let e = Entry {
        info,
        channel_dir: "c".into(),
        stem: "s".into(),
        media_ext: None,
        subtitles: Vec::new(),
        has_comments: true,
        has_live_chat: false,
        imported_from: None,
        state: UserState { keep: tubekeep_core::Keep::Archive, added_at: "2024-05-03T00:00:00Z".into(), comments_deep_at: None },
        history: Vec::new(),
    };
    let day = |d: &str| jiff::civil::Date::from_str(d).expect("date").to_zoned(jiff::tz::TimeZone::UTC).expect("z").timestamp().as_second();
    use std::str::FromStr;
    assert!(!crate::refresh::deep_comments_due(&e, &limits, day("2024-05-09")), "6 days after publication: too early");
    assert!(crate::refresh::deep_comments_due(&e, &limits, day("2024-05-10")));
    let mut done = e.clone();
    done.state.comments_deep_at = Some("2024-05-11T00:00:00Z".into());
    assert!(!crate::refresh::deep_comments_due(&done, &limits, day("2025-01-01")), "once");
    let off = tubekeep_core::CommentLimits { max: 0, ..limits.clone() };
    assert!(!crate::refresh::deep_comments_due(&e, &off, day("2025-01-01")), "comments off");
    let imported = Entry { imported_from: Some("tubearchivist".into()), ..e.clone() };
    assert!(!crate::refresh::deep_comments_due(&imported, &limits, day("2025-01-01")), "TA's comments stay as they came");
    let wanted = tubekeep_core::CommentLimits { deep_imported: true, ..limits.clone() };
    assert!(crate::refresh::deep_comments_due(&imported, &wanted, day("2025-01-01")), "unless asked for");
}

// ---- subscriptions ---------------------------------------------------------------------------------------

const JAWED: &str = "UC4QobU6STFB0P71PMvOGN5A";

fn listing(channel: &str, entries: &[(&str, &str)]) -> tubekeep_ytdlp::Listing {
    tubekeep_ytdlp::Listing {
        title: format!("{channel} - Videos"),
        channel_id: Some(JAWED.parse().expect("channel")),
        channel: Some(channel.into()),
        handle: None,
        entries: entries
            .iter()
            .map(|(id, live)| tubekeep_ytdlp::Listed {
                id: vid(id),
                title: format!("Video {id}"),
                not_yet: *live == "upcoming",
                unavailable: *live == "private",
            })
            .collect(),
        ..Default::default()
    }
}

fn subscribe(store: &Store, id: &str, kind: tubekeep_store::SubKind, limits: tubekeep_core::Limits) {
    store
        .sub_put(&tubekeep_store::Subscription {
            id: id.into(),
            kind,
            name: "old name".into(),
            keep: Keep::WATCH_LATER_DEFAULT,
            limits,
            active: true,
            added_at: "2026-12-18T00:00:00Z".into(),
            added_by: Some("ana".into()),
            scanned_at: None,
            last_added: 0,
            last_error: None,
        })
        .expect("subscribe");
}

impl World {
    fn scan(&self, fake: &Fake) -> (RunEnd, u32, Vec<Event>) {
        let mut events = Vec::new();
        let settings = tubekeep_core::SubscriptionSettings::default();
        let (end, added) =
            scan(&self.store(), &Library::new(&self.root), fake, &settings, Duration::ZERO, &Stop::new(), &[], &mut |e| events.push(e))
                .expect("scan");
        (end, added, events)
    }
}

#[test]
fn a_new_subscription_queues_only_what_comes_out_after_it_and_a_backfill_queues_the_rest() {
    // First scan: A (in the queue), B (ignored), C (old) are only noted; nothing is queued.
    let w = World::new(&[(A, false)]);
    let store = w.store();
    store.queue_put(&QueueItem::pending(vid(B), Keep::Archive, false, "t".into(), None), false).expect("b");
    store.queue_set_state(&vid(B), &QueueState::Ignored).expect("ignore");
    let own =
        tubekeep_core::Limits { shorts: Some(tubekeep_core::Limit::Off), streams: Some(tubekeep_core::Limit::All), ..Default::default() };
    subscribe(&store, JAWED, tubekeep_store::SubKind::Channel, own);
    let videos = tab_url(&JAWED.parse().expect("c"), tubekeep_core::Tab::Videos);
    let streams = tab_url(&JAWED.parse().expect("c"), tubekeep_core::Tab::Streams);
    let new = "fffffffffff";
    let fake = Fake::default();
    fake.listings.borrow_mut().insert(
        videos.clone(),
        vec![
            Ok(listing("jawed", &[(A, ""), (B, ""), (C, ""), ("ddddddddddd", "upcoming"), ("eeeeeeeeeee", "private")])),
            Ok(listing("jawed", &[(new, ""), (A, ""), (B, ""), (C, "")])),
            Ok(listing("jawed", &[(new, ""), (A, ""), (B, ""), (C, "")])),
            Ok(listing("jawed", &[(new, ""), (A, ""), (B, ""), (C, "")])),
        ],
    );

    let (end, added, _) = w.scan(&fake);
    assert_eq!((end, added), (RunEnd::Drained, 0), "the first scan only notes what is there");
    assert_eq!(
        fake.listed.borrow().clone(),
        vec![(videos.clone(), Some(50)), (streams.clone(), None)],
        "videos at the library's size, shorts off, streams all"
    );
    assert!(store.queue_get(&vid(C)).expect("get").is_none());
    let sub = store.sub_get(JAWED).expect("get").expect("sub");
    assert_eq!((sub.name.as_str(), sub.last_error.as_deref()), ("jawed", None), "renamed from what YouTube says");
    assert!(sub.scanned_at.is_some());

    // Second scan: the video that came out since is queued, with the subscription's keep.
    let (_, added, events) = w.scan(&fake);
    assert_eq!(added, 1);
    let f = store.queue_get(&vid(new)).expect("get").expect("queued");
    assert_eq!(
        (f.keep, f.title.as_str(), f.channel_name.as_str(), f.added_by.as_deref()),
        (Keep::WATCH_LATER_DEFAULT, "Video fffffffffff", "jawed", Some("ana"))
    );
    assert!(events.iter().any(|e| matches!(e, Event::Scanned { added: 1, .. })));
    assert_eq!(w.scan(&fake).1, 0, "a third scan finds nothing new");

    // A backfill queues the older ones too, uncapped, once; an ignored video stays ignored.
    store.sub_set_backfill(JAWED, true).expect("backfill");
    fake.listed.borrow_mut().clear();
    assert_eq!(w.scan(&fake).1, 1, "C");
    assert!(store.queue_get(&vid(C)).expect("get").is_some());
    assert_eq!(fake.listed.borrow()[0], (videos, None), "a backfill lists everything");
    assert_eq!(store.queue_get(&vid(B)).expect("get").expect("b").state, QueueState::Ignored);
    assert!(!store.sub_backfill(JAWED).expect("flag"), "once");

    // Unsubscribing takes what it queued out of the queue.
    assert!(store.sub_remove(JAWED).expect("remove"));
    assert!(store.queue_get(&vid(new)).expect("get").is_none() && store.queue_get(&vid(C)).expect("get").is_none());
    assert_eq!(store.queue_get(&vid(B)).expect("get").expect("b").state, QueueState::Ignored, "ignored stays");
}

#[test]
fn a_bot_wall_ends_the_scan_and_a_gone_channel_is_noted() {
    let w = World::new(&[]);
    let store = w.store();
    let gone = "UCuAXFkgsw1L7xaCfnd5JJOw";
    let off =
        tubekeep_core::Limits { shorts: Some(tubekeep_core::Limit::Off), streams: Some(tubekeep_core::Limit::Off), ..Default::default() };
    subscribe(&store, gone, tubekeep_store::SubKind::Channel, off);
    subscribe(&store, "PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb", tubekeep_store::SubKind::Playlist, off);
    subscribe(&store, JAWED, tubekeep_store::SubKind::Channel, off);
    let fake = Fake::default();
    fake.listings
        .borrow_mut()
        .insert(tab_url(&gone.parse().expect("c"), tubekeep_core::Tab::Videos), vec![Err(YtError::Unavailable(Availability::Deleted))]);
    fake.listings
        .borrow_mut()
        .insert(playlist_url("PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb"), vec![Err(YtError::NeedsCookies(CookieReason::BotCheck))]);

    // Channels come first (by kind, then name): the gone one is noted and the scan goes on to the playlist,
    // whose bot wall ends it before jawed is asked.
    let (end, added, _) = w.scan(&fake);
    assert!(matches!(end, RunEnd::BackOff { .. }), "{end:?}");
    assert_eq!(added, 0);
    let gone_sub = store.sub_get(gone).expect("get").expect("sub");
    assert!(gone_sub.last_error.is_some_and(|e| e.contains("does not serve this video")));
    assert_eq!(fake.listed.borrow().len(), 3, "gone channel, jawed (same kind, sorted by name), then the playlist");
}

#[test]
fn offline_ends_a_download_run_without_spending_attempts() {
    let w = World::new(&[(A, false), (B, false)]);
    let fake = Fake::default().fail_probe(A, YtError::Offline("Temporary failure in name resolution".into()));
    let (end, _) = w.run(&fake, &Stop::new());
    assert!(matches!(end, RunEnd::BackOff { .. }), "{end:?}");
    let store = w.store();
    for id in [A, B] {
        let q = store.queue_get(&vid(id)).expect("get").expect("queued");
        assert_eq!((q.attempts, q.waiting), (0, None), "{id} untouched");
    }
}

#[test]
fn a_playlist_scan_writes_the_playlist_file_and_a_capped_one_keeps_the_rest() {
    let w = World::new(&[]);
    let store = w.store();
    let lib = Library::new(&w.root);
    let pl = "PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb";
    subscribe(&store, pl, tubekeep_store::SubKind::Playlist, tubekeep_core::Limits { audio_only: true, ..Default::default() });
    store.sub_scanned(pl, 1, 0, None, None).expect("scanned before"); // an existing subscription: new videos queue
    // What an earlier, longer scan had seen.
    let entry = |id: &str| tubekeep_core::PlaylistEntry { id: id.into(), title: format!("old {id}"), channel_name: None };
    lib.save_playlist(&tubekeep_core::Playlist {
        id: pl.into(),
        title: "Old title".into(),
        channel_id: None,
        channel_name: None,
        description: "kept".into(),
        entries: vec![entry(B), entry("ddddddddddd")],
        fetched_at: "t".into(),
        source: "youtube".into(),
    })
    .expect("save");
    let fake = Fake::default();
    let mut l = listing("jawed", &[(A, ""), (B, "")]);
    l.title = "Zoo trips".into();
    fake.listings.borrow_mut().insert(playlist_url(pl), vec![Ok(l)]);
    let (end, _, _) = w.scan(&fake);
    assert_eq!(end, RunEnd::Drained);
    assert!(fake.listed.borrow()[0].1.is_some(), "the default playlist size caps the listing");
    let p = lib.load_playlists().expect("load").0.remove(0);
    let ids: Vec<&str> = p.entries.iter().map(|e| e.id.as_str()).collect();
    assert_eq!((p.title.as_str(), p.description.as_str(), ids), ("Zoo trips", "kept", vec![A, B, "ddddddddddd"]));
    assert_eq!(store.playlist("ana", pl).expect("ok").expect("indexed").1.len(), 3);
    assert!(store.queue_get(&vid(A)).expect("get").expect("queued").audio_only, "an audio-only subscription queues audio only");
}

#[test]
fn transcripts_follow_the_files() {
    let w = World::new(&[]);
    let store = w.store();
    let lib = Library::new(&w.root);
    let info = VideoInfo::from_json(&serde_json::json!({
        "id": A, "title": "Video", "channel": "Chan", "channel_id": "UC4QobU6STFB0P71PMvOGN5A", "upload_date": "20240503", "duration": 19
    }))
    .expect("info");
    let mut entry = Entry {
        info,
        channel_dir: "Chan [UC4QobU6STFB0P71PMvOGN5A]".into(),
        stem: format!("2024-05-03 Video [{A}]"),
        media_ext: Some("mkv".into()),
        subtitles: vec![tubekeep_files::SubtitleFile { lang: "en".into(), auto: true, original_ext: "json3".into(), converted: true }],
        has_comments: false,
        has_live_chat: false,
        imported_from: None,
        state: UserState { keep: Keep::Archive, added_at: "2026-12-07T00:00:00Z".into(), comments_deep_at: None },
        history: Vec::new(),
    };
    store.upsert(&entry).expect("upsert");
    let vtt = w.root.join(&entry.channel_dir).join(format!("{}.en.auto.vtt", entry.stem));
    std::fs::create_dir_all(vtt.parent().expect("dir")).expect("mkdir");
    std::fs::write(&vtt, "WEBVTT\n\n00:00:01.000 --> 00:00:03.000\nhere we are\nin front of\n\n00:00:03.000 --> 00:00:04.000\nhere we are\nin front of\n\n00:00:04.000 --> 00:00:06.000\nthe elephants\n").expect("vtt");

    let never = || false;
    let r = index_transcripts(&lib, &store, &never).expect("index");
    assert_eq!((r.indexed, r.lines, r.unchanged, r.dropped), (1, 2, 0, 0), "a repeated rolling line is one line: {r:?}");
    let f = tubekeep_store::CueFilter { terms: vec!["elephant".into()], ..Default::default() };
    let hit = store.find_cues(&f, 0, 5).expect("find");
    assert_eq!((hit.total, hit.items[0].start_ms, hit.items[0].text.as_str()), (1, 4000, "the elephants"));
    assert_eq!(index_transcripts(&lib, &store, &never).expect("again").unchanged, 1, "nothing read twice");

    std::fs::write(&vtt, "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nzebras now\n").expect("rewrite");
    // The size alone tells the change here; the time may land in the same second.
    assert_eq!(index_transcripts(&lib, &store, &never).expect("changed").indexed, 1);
    assert_eq!(store.find_cues(&f, 0, 5).expect("old gone").total, 0);

    assert_eq!(index_transcripts(&lib, &store, &|| true).expect("stopped").indexed, 0, "stop is asked before each track");
    entry.subtitles.clear();
    store.upsert(&entry).expect("no subtitles now");
    assert_eq!(index_transcripts(&lib, &store, &never).expect("dropped").dropped, 1);
    assert_eq!(store.transcript_counts().expect("counts"), (0, 0));
}

#[test]
fn leftover_work_of_videos_no_longer_waiting_goes() {
    let tmp = tempfile::tempdir().expect("tmp");
    let store = Store::open_in_memory().expect("store");
    let waiting: VideoId = "dQw4w9WgXcQ".parse().expect("id");
    let failed: VideoId = "jNQXAC9IVRw".parse().expect("id");
    for id in [&waiting, &failed] {
        store.queue_add(&QueueItem::pending(id.clone(), Keep::Archive, false, "t".into(), None)).expect("add");
        std::fs::create_dir_all(tmp.path().join(id.as_str())).expect("dir");
        std::fs::write(tmp.path().join(id.as_str()).join("v.part"), b"x").expect("part");
    }
    store.queue_set_state(&failed, &QueueState::Failed { message: "x".into() }).expect("fail");
    std::fs::create_dir_all(tmp.path().join("aaaaaaaaaaa")).expect("removed from the queue");
    std::fs::create_dir_all(tmp.path().join("ta-jNQXAC9IVRw")).expect("an import at work");
    assert!(prune_work(&store, tmp.path()).expect("prune").is_empty());
    assert!(tmp.path().join("dQw4w9WgXcQ/v.part").exists(), "a waiting download resumes");
    assert!(!tmp.path().join("jNQXAC9IVRw").exists());
    assert!(!tmp.path().join("aaaaaaaaaaa").exists());
    assert!(tmp.path().join("ta-jNQXAC9IVRw").exists(), "not the downloader's");
    assert!(prune_work(&store, &tmp.path().join("none")).expect("no folder yet").is_empty());
}

#[test]
fn a_new_channel_gets_its_pictures_once() {
    let w = World::new(&[(A, false), (B, false)]);
    let fake = Fake::default();
    let url = format!("https://www.youtube.com/channel/{JAWED}/videos");
    let mut art = listing("jawed", &[]);
    art.avatar_url = Some("https://yt3.example/avatar=s0".into());
    art.banner_url = Some("https://yt3.example/banner=s0".into());
    fake.listings.borrow_mut().insert(url.clone(), vec![Ok(art)]);
    let (_, events) = w.run(&fake, &Stop::new());
    assert_eq!(finished(&events), (2, 0, 0), "pictures never fail a download");
    let asked: Vec<_> = fake.listed.borrow().iter().filter(|(u, _)| u == &url).cloned().collect();
    assert_eq!(asked, [(url.clone(), Some(1))], "one listing for the channel, not one per video");
    assert!(fake.thumb_urls.borrow().iter().any(|u| u.contains("avatar=s0")));
}

#[test]
fn channels_and_playlists_are_looked_at_again_once_per_interval() {
    let mut w = World::new(&[(A, false)]);
    assert_eq!(w.run(&Fake::default(), &Stop::new()).0, RunEnd::Drained);
    // A day's share is interval-sized (two playlists over 90 days: one a day); a one-day interval takes all.
    w.config.refresh.interval_days = 1;
    let lib = Library::new(&w.root);
    let channel: tubekeep_core::ChannelId = JAWED.parse().expect("channel");
    let old = tubekeep_core::Playlist {
        id: "PLaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
        title: "Old title".into(),
        channel_id: None,
        channel_name: None,
        description: String::new(),
        entries: vec![tubekeep_core::PlaylistEntry { id: A.into(), title: "a".into(), channel_name: None }],
        fetched_at: "2020-01-01T00:00:00Z".into(),
        source: "tubearchivist".into(),
    };
    lib.save_playlist(&old).expect("save");
    let gone = tubekeep_core::Playlist { id: "PLbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into(), ..old.clone() };
    lib.save_playlist(&gone).expect("save");

    let mut about = listing("Jawed Karim", &[]);
    about.description = Some("The first".into());
    about.avatar_url = Some("https://yt3.example/a".into());
    let mut pl = listing("jawed", &[(B, "")]);
    pl.title = "New title".into();
    let jpeg = vec![0xFF, 0xD8, 0xFF, 7];
    let fake = Fake { thumb: Some(jpeg.clone()), ..Fake::default() };
    fake.listings.borrow_mut().insert(format!("{}/videos", tubekeep_ytdlp::channel_url(&channel)), vec![Ok(about)]);
    fake.listings.borrow_mut().insert(playlist_url("PLaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"), vec![Ok(pl)]);
    // PLgone answers with nothing: its kept entries stay.

    let (end, r) = refresh_collections(&w.store(), &lib, &fake, &w.config, &Stop::new()).expect("pass");
    assert_eq!((end, r.channels, r.playlists), (RunEnd::Drained, 1, 1), "{:?}", r.notes);
    let dir = w.root.join(w.store().channel_dir(&channel).expect("q").expect("dir"));
    let nfo = std::fs::read_to_string(dir.join("tvshow.nfo")).expect("nfo");
    assert!(nfo.contains("Jawed Karim") && nfo.contains("The first"), "{nfo}");
    assert_eq!(std::fs::read(dir.join("poster.jpg")).expect("poster"), jpeg);
    let (now, _) = lib.load_playlists().expect("load");
    let p = now.iter().find(|p| p.id == "PLaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa").expect("PLaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    assert_eq!((p.title.as_str(), p.entries.len(), p.entries[0].id.as_str()), ("New title", 1, B));
    assert_eq!(now.iter().find(|p| p.id == "PLbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb").expect("kept").entries.len(), 1);
    assert!(r.notes.iter().any(|n| n.contains("PLbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb") && n.contains("kept list stays")), "{:?}", r.notes);

    // Looked at: not due again until the interval has passed (PLgone is, as nothing was read).
    let fake = Fake::default();
    let (_, r) = refresh_collections(&w.store(), &lib, &fake, &w.config, &Stop::new()).expect("again");
    assert_eq!((r.channels, r.playlists), (0, 0));
    assert_eq!(
        fake.listed.borrow().iter().map(|(u, _)| u.as_str()).collect::<Vec<_>>(),
        [playlist_url("PLbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")]
    );
}

#[test]
fn a_routine_scan_asks_for_one_page_and_goes_deeper_only_when_all_of_it_is_new() {
    let w = World::new(&[]);
    let store = w.store();
    let own =
        tubekeep_core::Limits { shorts: Some(tubekeep_core::Limit::Off), streams: Some(tubekeep_core::Limit::Off), ..Default::default() };
    subscribe(&store, JAWED, tubekeep_store::SubKind::Channel, own);
    let videos = tab_url(&JAWED.parse().expect("c"), tubekeep_core::Tab::Videos);
    let ids: Vec<String> = (0..40).map(|i| format!("n{i:010}")).collect();
    let page: Vec<(&str, &str)> = ids[..30].iter().map(|i| (i.as_str(), "")).collect();
    let mut deep = page.clone();
    deep.extend(ids[30..35].iter().map(|i| (i.as_str(), "")));
    deep.push((A, ""));
    let fake = Fake::default();
    fake.listings.borrow_mut().insert(
        videos.clone(),
        vec![
            Ok(listing("jawed", &[(A, "")])),
            Ok(listing("jawed", &[(B, ""), (A, "")])),
            Ok(listing("jawed", &page)),
            Ok(listing("jawed", &deep)),
        ],
    );
    assert_eq!(w.scan(&fake).1, 0, "the first scan only notes");
    fake.listed.borrow_mut().clear();

    // One new video since: the first page shows it next to one already seen; nothing more is asked.
    assert_eq!(w.scan(&fake).1, 1);
    assert_eq!(fake.listed.borrow().clone(), vec![(videos.clone(), Some(crate::scan::FIRST_PAGE))], "one page, one request");
    fake.listed.borrow_mut().clear();

    // A whole page of new videos: there may be more, so the listing is asked again to the full size.
    assert_eq!(w.scan(&fake).1, 35, "the page and the five beyond it");
    assert_eq!(fake.listed.borrow().clone(), vec![(videos.clone(), Some(crate::scan::FIRST_PAGE)), (videos, Some(50))]);
}
