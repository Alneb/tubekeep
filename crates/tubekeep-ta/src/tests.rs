//! An import end to end: a small TubeArchivist (dump, media folder, cache) into an empty library.

use crate::{Dump, How, Options, Source, import};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use tubekeep_core::VideoId;
use tubekeep_core::watch::QueueState;
use tubekeep_files::Library;
use tubekeep_store::Store;

const CH: &str = "UC4QobU6STFB0P71PMvOGN5A";
const A: &str = "jNQXAC9IVRw";
const B: &str = "dQw4w9WgXcQ";

fn video(id: &str, active: bool, watched: bool) -> Value {
    json!({
        "youtube_id": id, "title": format!("Video {id}"), "description": "words", "active": active,
        "channel": {"channel_id": CH, "channel_name": "jawed"},
        "published": "2005-04-23", "date_downloaded": 1_700_000_000, "vid_last_refresh": 1_710_000_000, "vid_type": "videos",
        "player": {"duration": 19, "watched": watched, "watched_date": 1_700_000_500},
        "stats": {"view_count": 10, "like_count": 3, "dislike_count": 1, "average_rating": 4.0},
        "media_url": format!("{CH}/{id}.mp4"), "media_size": 9,
        "subtitles": [{"lang": "en", "ext": "vtt", "source": "user", "media_url": format!("{CH}/{id}.en.vtt")}],
        "sponsorblock": {"last_refresh": 1_700_000_000, "segments": [{"UUID": "u", "category": "sponsor", "segment": [1.0, 2.0], "votes": 1, "locked": 0}]}
    })
}

fn ta(root: &Path) -> (std::path::PathBuf, Source) {
    let media = root.join("youtube");
    let cache = root.join("cache");
    let dump = root.join("dump");
    fs::create_dir_all(media.join(CH)).expect("mkdir");
    fs::create_dir_all(media.join("Twitch")).expect("mkdir");
    fs::create_dir_all(cache.join("videos/j")).expect("mkdir");
    fs::create_dir_all(cache.join("channels")).expect("mkdir");
    for id in [A, B] {
        fs::write(media.join(CH).join(format!("{id}.mp4")), b"not a video").expect("write");
        fs::write(media.join(CH).join(format!("{id}.en.vtt")), "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nhello\n").expect("write");
    }
    fs::write(media.join(CH).join("zzzzzzzzzzz.mp4"), b"stray").expect("write");
    fs::write(cache.join(format!("videos/j/{A}.jpg")), b"jpeg").expect("write");
    fs::write(cache.join(format!("channels/{CH}_thumb.jpg")), b"jpeg").expect("write");
    let missing = "aaaaaaaaaaa";
    Dump::write(
        &dump,
        "ta_config",
        &[(
            "appsettings".into(),
            json!({"subscriptions": {"channel_size": 500, "shorts_channel_size": 0}, "downloads": {"sleep_interval": 30}}),
        )],
    )
    .expect("dump");
    Dump::write(
        &dump,
        "ta_channel",
        &[(
            CH.into(),
            json!({"channel_id": CH, "channel_name": "jawed", "channel_description": "the first channel", "channel_subscribed": true}),
        )],
    )
    .expect("dump");
    let mut gone = video(missing, true, false);
    gone["media_url"] = json!(format!("{CH}/{missing}.mp4"));
    Dump::write(&dump, "ta_video", &[(A.into(), video(A, true, true)), (B.into(), video(B, false, false)), (missing.into(), gone)])
        .expect("dump");
    Dump::write(&dump, "ta_playlist", &[
        ("PLx".into(), json!({"playlist_id": "PLxxxxxxxxxxxxxxxx", "playlist_name": "P", "playlist_subscribed": true, "playlist_type": "regular",
            "playlist_entries": [{"youtube_id": "zzzzzzzzzzz", "title": "elsewhere", "idx": 1}, {"youtube_id": A, "title": "a", "idx": 0}]})),
        ("TA_playlist_1".into(), json!({"playlist_id": "TA_playlist_1", "playlist_name": "Mine", "playlist_type": "custom",
            "playlist_entries": [{"youtube_id": A, "title": "a", "idx": 0}]})),
    ]).expect("dump");
    Dump::write(&dump, "ta_download", &[
        ("q1".into(), json!({"youtube_id": "bbbbbbbbbbb", "status": "pending", "title": "later", "channel_name": "x", "timestamp": 1_700_000_000})),
        ("q2".into(), json!({"youtube_id": "ccccccccccc", "status": "ignore", "title": "never"})),
    ]).expect("dump");
    Dump::write(&dump, "ta_comment", &[(A.into(), json!({"youtube_id": A, "comment_comments": [
        {"comment_id": "c1", "comment_text": "first", "comment_timestamp": 1_200_000_000, "comment_author": "x", "comment_parent": "root"},
        {"comment_id": "c1.r", "comment_text": "reply", "comment_timestamp": 1_200_000_100, "comment_author": "y", "comment_parent": "c1"}
    ]})), ("zzzzzzzzzzz".into(), json!({"youtube_id": "zzzzzzzzzzz", "comment_comments": [
        {"comment_id": "o1", "comment_text": "of a video TA deleted", "comment_timestamp": 1_200_000_000, "comment_author": "z"}
    ]}))]).expect("dump");
    (dump, Source { media, cache: Some(cache) })
}

#[test]
fn a_tubearchivist_library_comes_over_whole() {
    let tmp = tempfile::tempdir().expect("tmp");
    let (dump_dir, src) = ta(tmp.path());
    let lib = Library::new(tmp.path().join("library"));
    let store = Store::open_in_memory().expect("store");
    store.user_add("ana", "x", true, "2026-01-01T00:00:00Z").expect("user");
    let dump = Dump::read(&dump_dir).expect("read");
    let opts = |dry| Options { how: How::Link, dry_run: dry, watched_by: vec!["ana".into()], settings: true };

    // Dry: everything counted, nothing written.
    let dry = import(&dump, &src, &lib, &store, &opts(true), &mut |_| {}).expect("dry");
    assert_eq!((dry.imported, dry.missing.len(), dry.subtitles, dry.thumbnails, dry.comments), (2, 1, 2, 1, 2));
    assert_eq!((dry.comment_videos, dry.comments_orphaned), (1, (1, 1)), "a comment document without its video is counted apart");
    assert!(!lib.root.exists(), "a dry run writes nothing");
    assert!(store.list().expect("list").is_empty());

    let r = import(&dump, &src, &lib, &store, &opts(false), &mut |_| {}).expect("import");
    assert!(r.failed.is_empty(), "{:?}", r.failed);
    assert_eq!((r.imported, r.missing.len(), r.gone), (2, 1, 1));
    assert_eq!((r.subtitles, r.thumbnails, r.thumbnails_missing), (2, 1, 1));
    assert_eq!((r.comment_videos, r.comments, r.sponsorblock, r.watched), (1, 2, 2, 1));
    assert_eq!(r.comments_orphaned, (1, 1));
    assert_eq!((r.playlists, r.custom_playlists), (1, (1, 0)));
    let (files, _) = lib.load_playlists().expect("files");
    assert_eq!(files[0].entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), [A, "zzzzzzzzzzz"], "TA's idx order, gaps kept");
    let own = store.playlists("ana").expect("list");
    assert_eq!(own.iter().map(|p| (p.kind.as_str(), p.items)).collect::<Vec<_>>(), [("user", 1), ("youtube", 2)]);
    assert_eq!((r.subscriptions, r.pending, r.ignored, r.channel_art), (2, 1, 1, 1));
    assert!(r.strays.iter().any(|s| s.starts_with("Twitch/")), "{:?}", r.strays);
    assert!(r.strays.iter().any(|s| s.contains("1 video file")), "{:?}", r.strays);

    // The files, in tubekeep's layout, and the index rebuilt from them agrees.
    let (entries, _) = lib.scan().expect("scan");
    assert_eq!(entries.len(), 2);
    let a = entries.iter().find(|e| e.info.id.as_str() == A).expect("A");
    assert_eq!(a.channel_dir, format!("jawed [{CH}]"));
    assert_eq!(a.stem, format!("2005-04-23 Video {A} [{A}]"));
    assert!(a.has_comments && a.subtitles.len() == 1 && a.subtitles[0].converted);
    let dir = lib.root.join(&a.channel_dir);
    for f in ["mp4", "nfo", "info.json.zst", "description", "community.json", "tubekeep.json"] {
        assert!(dir.join(format!("{}.{f}", a.stem)).is_file(), "{f}");
    }
    assert!(dir.join(format!("{}-thumb.jpg", a.stem)).is_file());
    assert!(dir.join("poster.jpg").is_file());
    assert!(fs::read_to_string(dir.join("tvshow.nfo")).expect("nfo").contains("the first channel"));
    assert_eq!(a.state.added_at, "2023-11-14T22:13:20Z");
    let b = entries.iter().find(|e| e.info.id.as_str() == B).expect("B");
    assert!(b.availability().is_gone(), "inactive in TA = gone");

    // TA's file is untouched: the library holds a second link to the same bytes.
    let ta_file = src.media.join(CH).join(format!("{A}.mp4"));
    assert!(ta_file.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert_eq!(fs::metadata(&ta_file).expect("meta").nlink(), 2);
    }

    // State: watched, SponsorBlock, queue, subscriptions, settings, the dump kept.
    let a_id: VideoId = A.parse().expect("id");
    assert!(store.user_video("ana", &a_id).expect("uv").and_then(|u| u.watched_at).is_some());
    assert!(store.sponsorblock_get(&a_id).expect("sb").is_some());
    let q = store.queue_list().expect("queue");
    assert_eq!(q.iter().filter(|i| i.state == QueueState::Ignored).count(), 1);
    assert_eq!(q.iter().filter(|i| matches!(i.state, QueueState::Pending { .. })).count(), 1);
    assert_eq!(store.sub_list().expect("subs").len(), 2);
    let st = lib.load_settings().expect("settings");
    assert_eq!((st.downloads.pause_seconds, st.subscriptions.shorts), (30, tubekeep_core::Limit::Off));
    assert!(lib.root.join(".tubekeep/import/tubearchivist/ta_video.ndjson.zst").is_file());
    assert!(!lib.work_dir().join(format!("ta-{A}")).exists(), "work folders cleaned");

    // Again: nothing new, nothing doubled.
    let again = import(&dump, &src, &lib, &store, &opts(false), &mut |_| {}).expect("again");
    assert_eq!((again.imported, again.already, again.comments, again.subscriptions, again.pending), (0, 2, 0, 0, 0));
}

#[test]
fn without_a_user_the_watched_flags_are_counted_not_lost_silently() {
    let tmp = tempfile::tempdir().expect("tmp");
    let (dump_dir, src) = ta(tmp.path());
    let lib = Library::new(tmp.path().join("library"));
    let store = Store::open_in_memory().expect("store");
    let dump = Dump::read(&dump_dir).expect("read");
    let r =
        import(&dump, &src, &lib, &store, &Options { how: How::Copy, dry_run: false, watched_by: vec![], settings: false }, &mut |_| {})
            .expect("import");
    assert_eq!((r.watched, r.watched_unassigned), (0, 1));
    assert!(r.settings.is_empty() && !lib.settings_path().exists(), "settings only when asked");
}
