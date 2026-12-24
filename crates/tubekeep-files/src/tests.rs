//! finalize → scan round trip on a simulated yt-dlp work directory.

use super::*;
use serde_json::json;
use tubekeep_core::Availability;

fn info_json() -> Value {
    json!({
        "id": "jNQXAC9IVRw", "title": "Me at the zoo: part 1/2", "description": "The first video.",
        "channel": "jawed", "channel_id": "UC4QobU6STFB0P71PMvOGN5A", "uploader_id": "@jawed",
        "upload_date": "20050424", "timestamp": 1114313512, "duration": 19, "availability": "public",
        "media_type": "video", "tags": ["zoo"],
        "subtitles": {"en": [{"ext": "json3"}], "live_chat": [{"ext": "json"}]},
        "automatic_captions": {"fr-orig": [{"ext": "vtt"}]},
        "comments": [{"id": "c1", "text": "first", "parent": "root", "author": "a"}]
    })
}

/// What yt-dlp leaves behind with tubekeep's arguments (`-o <work>/%(id)s.%(ext)s`).
fn fake_work_dir(work: &Path) {
    let id = "jNQXAC9IVRw";
    let w = |name: &str, body: &[u8]| fs::write(work.join(format!("{id}.{name}")), body).expect("write");
    w("mkv", b"not really a video");
    w("info.json", info_json().to_string().as_bytes());
    w("description", b"The first video.");
    w("jpg", b"jpeg bytes");
    w("en.json3", br#"{"events":[{"tStartMs":0,"dDurationMs":1500,"segs":[{"utf8":"All right"}]}]}"#);
    w("fr-orig.vtt", b"WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nBon\n");
    w("live_chat.json", b"{\"replayChatItemAction\":{}}\n");
    w("f137.mp4.part", b"leftover");
}

fn state() -> UserState {
    UserState { keep: Keep::WatchLater { delete_after_watched_days: 3 }, added_at: "2026-12-07T12:00:00Z".into(), comments_deep_at: None }
}

#[test]
fn finalize_then_scan_is_identical() {
    let work = tempfile::tempdir().expect("work");
    let root = tempfile::tempdir().expect("root");
    fake_work_dir(work.path());
    let lib = Library::new(root.path());
    let probe = info_json();
    let info = VideoInfo::from_json(&probe).expect("info");

    let (entry, notes) = lib.finalize(work.path(), &info, &probe, &["fr-orig".into()], state()).expect("finalize");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(entry.channel_dir, "jawed [UC4QobU6STFB0P71PMvOGN5A]");
    assert_eq!(entry.stem, "2005-04-24 Me at the zoo꞉ part 1∕2 [jNQXAC9IVRw]");
    assert!(entry.has_comments && entry.has_live_chat);
    assert_eq!(
        entry.subtitles,
        vec![
            SubtitleFile { lang: "en".into(), auto: false, original_ext: "json3".into(), converted: true },
            SubtitleFile { lang: "fr".into(), auto: true, original_ext: "vtt".into(), converted: true },
        ]
    );

    let dir = root.path().join(&entry.channel_dir);
    for suffix in [
        ".mkv",
        ".nfo",
        "-thumb.jpg",
        ".info.json.zst",
        ".comments.json.zst",
        ".description",
        ".en.json3.zst",
        ".en.srt",
        ".en.vtt",
        ".fr.auto.vtt.zst",
        ".fr.auto.srt",
        ".live_chat.json.zst",
        ".tubekeep.json",
    ] {
        assert!(dir.join(format!("{}{suffix}", entry.stem)).is_file(), "missing {suffix}");
    }
    assert!(dir.join("tvshow.nfo").is_file());
    let srt = fs::read_to_string(dir.join(format!("{}.en.srt", entry.stem))).expect("srt");
    assert_eq!(srt, "1\n00:00:00,000 --> 00:00:01,500\nAll right\n\n");

    // The comments live in their own file, not in the kept info.json.
    let kept: Value = serde_json::from_slice(
        &zstd::decode_all(fs::File::open(dir.join(format!("{}.info.json.zst", entry.stem))).expect("open")).expect("zstd"),
    )
    .expect("json");
    assert!(kept.get("comments").is_none());
    assert_eq!(kept["timestamp"], 1114313512);

    let (scanned, notes) = lib.scan().expect("scan");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(scanned, vec![entry], "the files alone reproduce the entry");
}

#[test]
fn refuses_to_overwrite_and_reuses_renamed_channel_folder() {
    let root = tempfile::tempdir().expect("root");
    let lib = Library::new(root.path());
    let probe = info_json();
    let info = VideoInfo::from_json(&probe).expect("info");

    // A folder from before the channel's rename is reused (names are frozen).
    fs::create_dir(root.path().join("Old Name [UC4QobU6STFB0P71PMvOGN5A]")).expect("mkdir");
    let work = tempfile::tempdir().expect("work");
    fake_work_dir(work.path());
    let (entry, _) = lib.finalize(work.path(), &info, &probe, &[], state()).expect("first");
    assert_eq!(entry.channel_dir, "Old Name [UC4QobU6STFB0P71PMvOGN5A]");

    let work2 = tempfile::tempdir().expect("work2");
    fake_work_dir(work2.path());
    assert!(matches!(lib.finalize(work2.path(), &info, &probe, &[], state()), Err(FilesError::Exists(_))));
}

#[test]
fn scan_reports_what_it_cannot_place() {
    let root = tempfile::tempdir().expect("root");
    fs::create_dir(root.path().join("Random folder")).expect("mkdir");
    let ch = root.path().join("x [UC4QobU6STFB0P71PMvOGN5A]");
    fs::create_dir(&ch).expect("mkdir");
    fs::write(ch.join("no id.info.json.zst"), b"").expect("write");
    let (entries, notes) = Library::new(root.path()).scan().expect("scan");
    assert!(entries.is_empty());
    assert_eq!(notes.len(), 2, "{notes:?}");
}

/// A library with the one video of [`info_json`] in it.
fn library_with_video() -> (tempfile::TempDir, Library, Entry) {
    let work = tempfile::tempdir().expect("work");
    let root = tempfile::tempdir().expect("root");
    fake_work_dir(work.path());
    let lib = Library::new(root.path());
    let probe = info_json();
    let info = VideoInfo::from_json(&probe).expect("info");
    let (entry, _) = lib.finalize(work.path(), &info, &probe, &["fr-orig".into()], state()).expect("finalize");
    (root, lib, entry)
}

#[test]
fn refresh_with_nothing_new_writes_no_history() {
    let (_root, lib, entry) = library_with_video();
    let mut fresh = info_json();
    fresh["view_count"] = json!(999); // moves on every refresh; not a watched change
    let thumb = Some((b"jpeg bytes".to_vec(), "jpg".to_owned()));
    let (next, line, notes) =
        lib.apply_refresh(&entry, "2027-01-03T12:00:00Z", Fresh::Metadata { json: &fresh, thumbnail: thumb }).expect("refresh");
    assert!(line.is_none() && notes.is_empty(), "{line:?} {notes:?}");
    assert_eq!(next, entry);
    let dir = lib.root.join(&entry.channel_dir);
    assert!(!dir.join(format!("{}.history.jsonl", entry.stem)).exists());
    assert_eq!(
        fs::read_dir(&dir).expect("dir").filter_map(Result::ok).filter(|e| e.file_name().to_string_lossy().contains(".was-")).count(),
        0
    );
}

#[test]
fn refresh_keeps_old_versions_and_scan_reads_them_back() {
    let (_root, lib, entry) = library_with_video();
    let dir = lib.root.join(&entry.channel_dir);
    let file = |suffix: &str| dir.join(format!("{}{suffix}", entry.stem));

    // 1. New title and a new thumbnail (JPEG, so no ffmpeg is needed).
    let mut fresh = info_json();
    fresh["title"] = json!("Me at the zoo (remastered)");
    fresh["format_id"] = json!("18"); // what a bare -J would pick; the downloaded file's value must stay
    let thumb = Some((b"new jpeg".to_vec(), "jpg".to_owned()));
    let (e1, line, _) =
        lib.apply_refresh(&entry, "2027-01-03T12:00:00Z", Fresh::Metadata { json: &fresh, thumbnail: thumb }).expect("refresh");
    let line = line.expect("a change");
    assert_eq!(line.changes.names(), ["title", "thumbnail"]);
    assert_eq!(line.changes.title, Some(Change { was: "Me at the zoo: part 1/2".into(), now: "Me at the zoo (remastered)".into() }));
    assert_eq!(e1.info.title, "Me at the zoo (remastered)");
    assert_eq!(e1.stem, entry.stem, "names are frozen");
    assert!(fs::read_to_string(file(".nfo")).expect("nfo").contains("Me at the zoo (remastered)"));
    assert_eq!(fs::read(file("-thumb.jpg")).expect("thumb"), b"new jpeg");
    assert_eq!(fs::read(file(".was-20270103T120000Z.thumb.jpg")).expect("old thumb"), b"jpeg bytes");
    let snap = line.snapshot.clone().expect("snapshot");
    let old: Value =
        serde_json::from_slice(&zstd::decode_all(fs::File::open(dir.join(&snap)).expect("snap")).expect("zstd")).expect("json");
    assert_eq!(old["title"], "Me at the zoo: part 1/2");
    let now: Value =
        serde_json::from_slice(&zstd::decode_all(fs::File::open(file(".info.json.zst")).expect("info")).expect("zstd")).expect("json");
    assert!(now.get("format_id").is_none(), "download keys come from the old info.json (which had none)");

    // 2. Gone: only availability changes; the metadata files stay as they were.
    let (e2, line, _) = lib.apply_refresh(&e1, "2027-02-10T08:30:00Z", Fresh::Gone(Availability::Private)).expect("gone");
    let line = line.expect("a change");
    assert_eq!(line.changes.availability, Some(Change { was: Availability::Public, now: Availability::Private }));
    assert!(line.snapshot.is_none());
    assert_eq!(e2.availability(), Availability::Private);
    assert_eq!(e2.info.availability, Availability::Public, "info.json is yt-dlp's word and was not rewritten");
    assert_eq!(e2.availability_change(), Some(("2027-02-10T08:30:00Z", Availability::Private)));
    // Gone again: no change, no line.
    assert!(lib.apply_refresh(&e2, "2027-03-01T00:00:00Z", Fresh::Gone(Availability::Private)).expect("again").1.is_none());

    // 3. Back again: public, recorded, availability follows the newest line.
    let (e3, line, _) = lib.apply_refresh(&e2, "2027-04-01T00:00:00Z", Fresh::Metadata { json: &fresh, thumbnail: None }).expect("back");
    assert_eq!(line.expect("a change").changes.names(), ["availability"]);
    assert_eq!(e3.availability(), Availability::Public);

    // The files alone reproduce all of it; snapshots are neither subtitles nor videos.
    let (scanned, notes) = lib.scan().expect("scan");
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(scanned, vec![e3.clone()]);
    assert_eq!(lib.read_one(&e3.channel_dir, &e3.stem).expect("one").0, e3);
}

#[test]
fn a_torn_history_line_is_reported_not_fatal() {
    let (_root, lib, entry) = library_with_video();
    let (e1, _, _) = lib.apply_refresh(&entry, "2027-02-10T08:30:00Z", Fresh::Gone(Availability::Deleted)).expect("gone");
    let log = lib.root.join(&entry.channel_dir).join(format!("{}.history.jsonl", entry.stem));
    let mut text = fs::read_to_string(&log).expect("log");
    text.push_str("{\"at\":\"2027-");
    fs::write(&log, text).expect("tear");
    let (scanned, notes) = lib.scan().expect("scan");
    assert_eq!(scanned, vec![e1]);
    assert_eq!(notes.len(), 1, "{notes:?}");
}

#[test]
fn delete_removes_every_file_of_the_video_and_nothing_else() {
    let (_root, lib, entry) = library_with_video();
    let dir = lib.root.join(&entry.channel_dir);
    let thumb = Some((b"new".to_vec(), "jpg".to_owned()));
    let mut fresh = info_json();
    fresh["title"] = json!("Renamed");
    lib.apply_refresh(&entry, "2027-01-03T12:00:00Z", Fresh::Metadata { json: &fresh, thumbnail: thumb }).expect("history + .was- files");
    // A neighbour whose name merely starts the same way, and a stranger.
    let near = format!("{} copy.mkv", entry.stem);
    fs::write(dir.join(&near), b"x").expect("near");
    fs::write(dir.join("notes.txt"), b"x").expect("other");
    // What Jellyfin saves beside a video it indexed: a trickplay folder and its own .nfo.
    let trick = dir.join(format!("{}.trickplay/320 - 10x10", entry.stem));
    fs::create_dir_all(&trick).expect("trickplay");
    fs::write(trick.join("0.jpg"), b"x").expect("tile");
    // A link named after the video that points at a folder elsewhere: the link goes, the folder stays.
    let outside = lib.root.join("keep-me");
    fs::create_dir_all(&outside).expect("outside");
    fs::write(outside.join("precious"), b"x").expect("precious");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, dir.join(format!("{}.link", entry.stem))).expect("symlink");
    let before = fs::read_dir(&dir).expect("dir").count();

    let gone = lib.delete_video(&entry.channel_dir, &entry.stem).expect("delete");
    assert!(gone.iter().any(|n| n.ends_with(".mkv")) && gone.iter().any(|n| n.ends_with("-thumb.jpg")), "{gone:?}");
    assert!(gone.iter().any(|n| n.contains(".was-")) && gone.iter().any(|n| n.ends_with(".history.jsonl")), "{gone:?}");
    assert!(gone.iter().any(|n| n.ends_with(".trickplay")), "{gone:?}");
    assert!(gone.last().is_some_and(|n| n.ends_with(".tubekeep.json")), "the state sidecar goes last: {gone:?}");
    let left: Vec<String> =
        fs::read_dir(&dir).expect("dir").filter_map(Result::ok).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(left.len(), 3, "the neighbour, the stranger and the channel's tvshow.nfo stay: {left:?}");
    assert!(left.contains(&near));
    assert_eq!(before, gone.len() + 3);
    assert!(outside.join("precious").exists(), "a link is never followed");
    assert!(lib.scan().expect("scan").0.is_empty());
}

#[test]
fn settings_default_then_saved_then_refused_when_broken() {
    let dir = tempfile::tempdir().expect("tmp");
    let lib = Library::new(dir.path());
    assert_eq!(lib.load_settings().expect("none yet"), tubekeep_core::Settings::default());
    let mut s = tubekeep_core::Settings::default();
    s.downloads.comments.max = 2500;
    lib.save_settings(&s).expect("save");
    assert_eq!(lib.load_settings().expect("load").downloads.comments.max, 2500);
    std::fs::write(lib.settings_path(), b"{ not json").expect("break");
    assert!(lib.load_settings().is_err(), "a broken file is an error, not the defaults");
}

#[test]
fn playlists_are_files_and_bad_ones_are_reported() {
    let tmp = tempfile::tempdir().expect("tmp");
    let lib = Library::new(tmp.path());
    assert_eq!(lib.load_playlists().expect("none yet"), (vec![], vec![]));
    let p = tubekeep_core::Playlist {
        id: "PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb".into(),
        title: "T".into(),
        channel_id: None,
        channel_name: None,
        description: String::new(),
        entries: vec![tubekeep_core::PlaylistEntry { id: "jNQXAC9IVRw".into(), title: "zoo".into(), channel_name: None }],
        fetched_at: "t".into(),
        source: "youtube".into(),
    };
    lib.save_playlist(&p).expect("save");
    assert!(lib.save_playlist(&tubekeep_core::Playlist { id: "../evil".into(), ..p.clone() }).is_err(), "the id names the file");
    std::fs::write(lib.playlists_dir().join("PLbroken0000.json"), b"{").expect("write");
    let (ok, bad) = lib.load_playlists().expect("load");
    assert_eq!((ok, bad.len()), (vec![p], 1));
}

#[test]
fn subtitles_go_inside_the_file_and_again_changes_nothing() {
    let ok = |c: &mut std::process::Command| c.output().is_ok_and(|o| o.status.success());
    if !ok(std::process::Command::new("ffmpeg").arg("-version")) || !ok(std::process::Command::new("ffprobe").arg("-version")) {
        eprintln!("skipped: ffmpeg/ffprobe not on PATH");
        return;
    }
    let (_tmp, lib, entry) = library_with_video();
    let media = lib.root.join(entry.media_rel_path().expect("media"));
    // A real one-second video in place of the fixture's fake bytes.
    assert!(ok(std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=duration=1:size=64x48:rate=5"])
        // What --embed-info-json leaves: an attachment, which must survive the subtitles going in.
        .arg("-attach")
        .arg(media.with_extension("info.json.zst"))
        .args(["-metadata:s:t", "mimetype=application/json", "-metadata:s:t", "filename=info.json"])
        .arg(&media)));
    let streams = || {
        let out = std::process::Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=codec_type:stream_tags=language,title", "-of", "csv=p=0"])
            .arg(&media)
            .output()
            .expect("ffprobe");
        String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.starts_with("subtitle")).map(str::to_owned).collect::<Vec<_>>()
    };
    let n = lib.embed_subtitles(&entry).expect("embed");
    let subs = streams();
    assert_eq!(n, subs.len());
    assert!(n >= 2, "the manual en and the automatic fr: {subs:?}");
    assert!(subs[0].contains("en") && !subs[0].contains("auto"), "people's tracks first: {subs:?}");
    assert!(subs.iter().any(|s| s.contains("fr (auto)")), "{subs:?}");
    assert_eq!(lib.embed_subtitles(&entry).expect("again"), n);
    assert_eq!(streams(), subs, "replaced, not doubled");
    let out = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "stream=codec_type:stream_tags=filename", "-of", "csv=p=0"])
        .arg(&media)
        .output()
        .expect("ffprobe");
    assert!(String::from_utf8_lossy(&out.stdout).contains("attachment,info.json"), "the attachment is kept");
    assert!(!media.with_extension("embedding.mkv").exists());
}

#[test]
fn an_mp4_becomes_an_mkv_with_everything_inside_and_the_chapters() {
    use crate::chapters::{Gentle, Plan, Span, merge, probe};
    let ok = |c: &mut std::process::Command| c.output().is_ok_and(|o| o.status.success());
    if !ok(std::process::Command::new("ffmpeg").arg("-version")) || !ok(std::process::Command::new("ffprobe").arg("-version")) {
        eprintln!("skipped: ffmpeg/ffprobe not on PATH");
        return;
    }
    let (_tmp, lib, mut entry) = library_with_video();
    let old = lib.root.join(entry.media_rel_path().expect("media"));
    fs::remove_file(&old).expect("rm");
    let mp4 = old.with_extension("mp4");
    // What TubeArchivist kept: an MP4 with video, audio and a cover picture, nothing else inside.
    let cover = lib.root.join(&entry.channel_dir).join(format!("{}{}", entry.stem, crate::names::THUMB_SUFFIX));
    assert!(ok(std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=6:s=64x48:r=5"])
        .args(["-frames:v", "1", "-update", "1"])
        .arg(&cover)));
    let plain = old.with_extension("plain.mp4");
    assert!(ok(std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=6:s=64x48:r=5", "-f", "lavfi", "-i", "sine=d=6"])
        .args(["-c:v", "mpeg4", "-c:a", "aac"])
        .arg(&plain)));
    assert!(ok(std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-i"])
        .arg(&plain)
        .arg("-i")
        .arg(&cover)
        .args(["-map", "0", "-map", "1", "-c", "copy", "-disposition:v:1", "attached_pic"])
        .arg(&mp4)));
    fs::remove_file(&plain).expect("rm");
    entry.media_ext = Some("mp4".into());
    let plan = Plan {
        ext: "mkv".into(),
        chapters: merge(&[], &[Span { title: "[SponsorBlock]: Sponsor".into(), start_s: 2.0, end_s: 4.0, edl_action: Some(3) }], 6.0),
        subtitles: true,
        metadata: true,
    };
    assert!(!lib.conforms(&entry, &plan).expect("conforms"), "an MP4 is not an MKV");
    // A hard link elsewhere (TubeArchivist's folder after an import): never rewritten, the original untouched.
    let other = mp4.with_file_name("ta-copy.mp4");
    fs::hard_link(&mp4, &other).expect("link");
    let before = fs::read(&mp4).expect("read");
    let e = lib.conform(&entry, &plan, Gentle::default(), 0, &mut |_, _| true).expect_err("shared data is refused");
    assert!(e.starts_with(crate::chapters::SHARED), "{e}");
    assert_eq!(fs::read(&mp4).expect("read"), before, "the original as it was");
    assert!(!mp4.with_extension("mkv").exists(), "no copy left behind");
    fs::remove_file(&other).expect("the other copy goes");
    // While it works, a media server that watches the folder must see no second video.
    let folder = lib.root.join(&entry.channel_dir);
    let mut seen = Vec::new();
    let mut watch = |_, _| {
        let names = fs::read_dir(&folder).expect("dir").map(|e| e.expect("e").file_name().to_string_lossy().into_owned());
        seen.extend(names.filter(|n| n.contains("conform-tmp")));
        true
    };
    assert_eq!(lib.conform(&entry, &plan, Gentle::default(), 0, &mut watch).expect("conform"), "mkv");
    assert!(seen.iter().all(|n| n.starts_with('.')), "{seen:?}");
    assert!(!mp4.exists(), "the MP4 is replaced");
    let mkv = mp4.with_extension("mkv");
    let p = probe(&mkv).expect("probe");
    assert_eq!((p.av, p.pictures, p.attachments, p.chapters), (2, 1, 1, 3), "the cover kept, the info.json attached: {p:?}");
    assert!(p.subtitles >= 2 && p.titled, "{p:?}");
    let tags = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format_tags:stream_tags=language,title,filename", "-of", "json"])
        .arg(&mkv)
        .output()
        .expect("ffprobe");
    let tags = String::from_utf8_lossy(&tags.stdout).to_lowercase();
    assert!(tags.contains(&entry.info.title.to_lowercase()) && tags.contains("youtube.com/watch?v="), "{tags}");
    assert!(tags.contains("\"language\": \"eng\"") || tags.contains("\"language\": \"en\""), "subtitle languages: {tags}");
    assert!(tags.contains("info.json"), "{tags}");
    assert!(
        !fs::read_dir(lib.root.join(&entry.channel_dir)).expect("dir").any(|e| e
            .expect("e")
            .file_name()
            .to_string_lossy()
            .contains("conform-tmp"))
    );
    entry.media_ext = Some("mkv".into());
    assert!(lib.conforms(&entry, &plan).expect("conforms"), "done: nothing left to do");
    // Again on the MKV: the attachments are kept, not doubled.
    lib.conform(&entry, &plan, Gentle::default(), 0, &mut |_, _| true).expect("again");
    let again = probe(&mkv).expect("probe");
    assert_eq!((again.pictures, again.attachments), (1, 1), "{again:?}");
}

#[test]
fn an_mp4_kept_as_mp4_holds_the_same_as_an_mkv_but_the_info_json() {
    use crate::chapters::{Gentle, Plan, Span, merge, probe};
    let ok = |c: &mut std::process::Command| c.output().is_ok_and(|o| o.status.success());
    if !ok(std::process::Command::new("ffmpeg").arg("-version")) || !ok(std::process::Command::new("ffprobe").arg("-version")) {
        eprintln!("skipped: ffmpeg/ffprobe not on PATH");
        return;
    }
    let (_tmp, lib, mut entry) = library_with_video();
    let old = lib.root.join(entry.media_rel_path().expect("media"));
    fs::remove_file(&old).expect("rm");
    let mp4 = old.with_extension("mp4");
    let cover = lib.root.join(&entry.channel_dir).join(format!("{}{}", entry.stem, crate::names::THUMB_SUFFIX));
    assert!(ok(std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=6:s=64x48:r=5"])
        .args(["-frames:v", "1", "-update", "1"])
        .arg(&cover)));
    let plain = old.with_extension("plain.mp4");
    assert!(ok(std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=6:s=64x48:r=5", "-f", "lavfi", "-i", "sine=d=6"])
        .args(["-c:v", "mpeg4", "-c:a", "aac"])
        .arg(&plain)));
    assert!(ok(std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-i"])
        .arg(&plain)
        .arg("-i")
        .arg(&cover)
        .args(["-map", "0", "-map", "1", "-c", "copy", "-disposition:v:1", "attached_pic"])
        .arg(&mp4)));
    fs::remove_file(&plain).expect("rm");
    entry.media_ext = Some("mp4".into());
    let plan = Plan {
        ext: "mp4".into(),
        chapters: merge(&[], &[Span { title: "[SponsorBlock]: Sponsor".into(), start_s: 2.0, end_s: 4.0, edl_action: Some(3) }], 6.0),
        subtitles: true,
        metadata: true,
    };
    assert!(!lib.conforms(&entry, &plan).expect("conforms"));
    assert_eq!(lib.conform(&entry, &plan, Gentle::default(), 0, &mut |_, _| true).expect("conform"), "mp4");
    let p = probe(&mp4).expect("probe");
    // The same as the MKV: video and audio, the cover, the subtitles, the chapters and the tags; no attachments.
    assert_eq!((p.av, p.pictures, p.attachments, p.chapters), (2, 1, 0, 3), "{p:?}");
    assert!(p.subtitles >= 2 && p.titled, "{p:?}");
    let tags = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format_tags=title,artist,date,comment:stream_tags=language,title", "-of", "json"])
        .arg(&mp4)
        .output()
        .expect("ffprobe");
    let tags = String::from_utf8_lossy(&tags.stdout).to_string();
    assert!(tags.contains(&entry.info.title) && tags.contains("youtube.com/watch?v="), "{tags}");
    assert!(tags.contains("\"language\": \"eng\"") || tags.contains("\"language\": \"en\""), "subtitle languages: {tags}");
    assert!(lib.conforms(&entry, &plan).expect("conforms"), "done");
    lib.conform(&entry, &plan, Gentle::default(), 0, &mut |_, _| true).expect("again");
    let again = probe(&mp4).expect("probe");
    assert_eq!((again.pictures, again.subtitles, again.chapters), (1, p.subtitles, 3), "nothing doubled: {again:?}");
}

#[test]
fn a_subtitle_with_a_cue_ffmpeg_would_cut_stays_out_of_the_media_file() {
    let d = tempfile::tempdir().expect("dir");
    let ok = d.path().join("ok.srt");
    let cue = |n: usize, text: &str| format!("{n}\r\n00:00:0{n},000 --> 00:00:0{n},900\r\n{text}\r\n\r\n");
    fs::write(&ok, format!("{}{}", cue(1, "Olá, amigos"), cue(2, &"é".repeat(1500)))).expect("write");
    assert!(embeddable(&ok));
    // YouTube's machine translation, now and then: a whole episode's text in one cue
    let whole = d.path().join("whole.srt");
    fs::write(&whole, cue(1, &"Olá, amigos, e sejam bem-vindos. ".repeat(500))).expect("write");
    assert!(!embeddable(&whole));
    assert!(!embeddable(&d.path().join("missing.srt")));
}

#[test]
fn a_subtitle_ffmpeg_cannot_read_stays_a_sidecar_and_the_video_is_still_updated() {
    use crate::chapters::{Gentle, Plan, probe};
    let ok = |c: &mut std::process::Command| c.output().is_ok_and(|o| o.status.success());
    if !ok(std::process::Command::new("ffmpeg").arg("-version")) || !ok(std::process::Command::new("ffprobe").arg("-version")) {
        eprintln!("skipped: ffmpeg/ffprobe not on PATH");
        return;
    }
    let (_tmp, lib, mut entry) = library_with_video();
    let media = lib.root.join(entry.media_rel_path().expect("media"));
    assert!(ok(std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=d=3:s=64x48:r=5", "-f", "lavfi", "-i", "sine=d=3"])
        .args(["-c:v", "mpeg4", "-c:a", "aac"])
        .arg(&media)));
    // The automatic French track is not a subtitle file at all; the English one is fine.
    let fr = lib.root.join(&entry.channel_dir).join(format!("{}.fr.auto.srt", entry.stem));
    assert!(fr.is_file(), "the fixture has it");
    fs::write(&fr, "this is not a subtitle file\njust words\n").expect("write");
    assert_eq!(lib.embed_subtitles(&entry).expect("embedded without the broken track"), 1);
    let plan = Plan { ext: "mkv".into(), chapters: Vec::new(), subtitles: true, metadata: false };
    assert_eq!(lib.conform(&entry, &plan, Gentle::default(), 0, &mut |_, _| true).expect("updated without the broken track"), "mkv");
    entry.media_ext = Some("mkv".into());
    let p = probe(&media.with_extension("mkv")).expect("probe");
    assert_eq!((p.av, p.subtitles), (2, 1), "{p:?}");
    assert!(fr.is_file(), "the broken track stays beside the video");
}
