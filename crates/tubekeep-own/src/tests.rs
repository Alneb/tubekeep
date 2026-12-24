//! A folder like people have, taken in for real with ffmpeg's test clips, then the index thrown away and rebuilt.

use crate::edit::{self, Change, Picture};
use crate::folder::{LOOSE, SETTLE, State, Watch, list, prepare};
use crate::upload::{Dest, Outcome, UploadError, Uploads};
use crate::{After, Found, Looked, Shelf, Taken, Wish, plan};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;
use tubekeep_core::{Availability, VideoId, YtVideoId};
use tubekeep_files::{ADD_DIR, Library};
use tubekeep_store::{Store, VideoFilter};

/// A clip of one second; `hue` makes each one different.
fn clip(path: &Path, hue: u32) {
    fs::create_dir_all(path.parent().expect("folder")).expect("mkdir");
    let done = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", &format!("testsrc=d=1:s=160x90:r=5,hue=h={hue}")])
        .args(["-f", "lavfi", "-i", "sine=d=1", "-c:v", "mpeg4", "-c:a", "aac", "-shortest"])
        .arg(path)
        .status()
        .expect("ffmpeg");
    assert!(done.success(), "{}", path.display());
}

fn picture(path: &Path) {
    let done = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", "color=red:s=64x64", "-frames:v", "1"])
        .arg(path)
        .status()
        .expect("ffmpeg");
    assert!(done.success());
}

struct Home {
    _tmp: tempfile::TempDir,
    library: Library,
    store: Store,
}

/// `None` without ffmpeg, as in the other crates' tests; CI has it.
fn home() -> Option<Home> {
    if !Command::new("ffprobe").arg("-version").output().is_ok_and(|o| o.status.success()) {
        eprintln!("skipped: ffmpeg/ffprobe not on PATH");
        return None;
    }
    let tmp = tempfile::tempdir().expect("tmp");
    let library = Library::with_state(tmp.path().join("lib"), tmp.path().join("state"));
    fs::create_dir_all(&library.root).expect("mkdir");
    fs::create_dir_all(library.root.join(".tubekeep")).expect("mkdir");
    let mut s = library.load_settings().expect("settings");
    s.files.reserve_gib = 0;
    library.save_settings(&s).expect("save");
    prepare(&library).expect("the folder");
    Some(Home { _tmp: tmp, library, store: Store::open_in_memory().expect("store") })
}

/// Nobody may ask YouTube in these tests unless they say what it answers.
fn nobody(id: &YtVideoId) -> Looked {
    panic!("YouTube was asked about {id}")
}

impl Home {
    fn shelf<'a>(&'a self, youtube: &'a dyn Fn(&YtVideoId) -> Looked) -> Shelf<'a> {
        Shelf { library: &self.library, store: &self.store, youtube }
    }

    fn add_dir(&self) -> std::path::PathBuf {
        self.library.root.join(ADD_DIR)
    }

    /// Looks twice, a settled minute apart.
    fn look(&self, w: &mut Watch, youtube: &dyn Fn(&YtVideoId) -> Looked) -> usize {
        let now = Instant::now();
        let shelf = self.shelf(youtube);
        assert_eq!(w.look(&shelf, now, &|| false, &mut |_, _| {}), 0, "never at first sight");
        w.look(&shelf, now + SETTLE, &|| false, &mut |_, _| {})
    }

    fn titles(&self) -> Vec<String> {
        let mut t: Vec<String> =
            self.store.find_videos(&VideoFilter::default(), 0, 100).expect("videos").items.into_iter().map(|v| v.title).collect();
        t.sort();
        t
    }

    fn id_of(&self, title: &str) -> VideoId {
        self.store.list().expect("list").into_iter().find(|v| v.title == title).expect("the video").id
    }

    /// The index thrown away and read back from the files says the same.
    fn rebuilds_the_same(&self) {
        let before = self.store.snapshot().expect("snapshot");
        let (entries, notes) = self.library.scan().expect("scan");
        assert!(notes.is_empty(), "{notes:?}");
        let fresh = Store::open_in_memory().expect("store");
        fresh.rebuild(&entries).expect("rebuild");
        let strip = |s: Vec<String>| s.into_iter().filter(|l| !l.starts_with("video_fts")).collect::<Vec<_>>();
        assert_eq!(strip(fresh.snapshot().expect("snapshot")), strip(before));
    }
}

#[test]
fn two_folders_become_two_channels_and_survive_a_rebuild() {
    let Some(h) = home() else { return };
    let add = h.add_dir();
    clip(&add.join("Rosa/El lago está frío [40318275].mp4"), 10);
    clip(&add.join("Rosa/2021-02-03 Otra tarde [40296113].mp4"), 20);
    fs::write(add.join("Rosa/El lago está frío [40318275].es.srt"), "1\n00:00:00,000 --> 00:00:01,000\nHola\n").expect("srt");
    clip(&add.join("Mesa/Mesa - Cap. 3 - El Faro -T2 - Juegos 1ª.mp4"), 30);
    clip(&add.join("Mesa/Mesa - Cap.. 4 - El Mar - FINAL- T2.mkv"), 40);
    picture(&add.join("Mesa/fondo.jpg"));
    clip(&add.join("suelto.mp4"), 50);

    let mut w = Watch::default();
    assert_eq!(h.look(&mut w, &nobody), 5);
    assert_eq!(
        h.titles(),
        ["El lago está frío", "Mesa - Cap. 3 - El Faro - T2 - Juegos 1ª", "Mesa - Cap. 4 - El Mar - FINAL - T2", "Otra tarde", "suelto"]
    );
    let mut channels: Vec<(String, usize)> =
        h.store.find_channels(&[], 0, 10).expect("channels").items.into_iter().map(|c| (c.name, c.videos)).collect();
    channels.sort();
    assert_eq!(channels, [("Mesa".into(), 2), (LOOSE.into(), 1), ("Rosa".into(), 2)]);

    // Nothing is left in the folder but its own note, and nothing in the work folder.
    let left: Vec<_> = fs::read_dir(&add).expect("dir").flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, [".ignore"]);
    assert_eq!(fs::read_dir(h.library.work_dir()).map(|d| d.count()).unwrap_or(0), 0);
    assert!(w.status().is_empty());

    let lake = h.store.video(&h.id_of("El lago está frío")).expect("db").expect("video");
    assert!(lake.row.id.is_own() && lake.row.channel_id.is_own());
    assert_eq!(lake.subtitles, [("es".to_owned(), false)]);
    let dir = h.library.root.join(&lake.channel_dir);
    let vtt = fs::read_to_string(dir.join(format!("{}.es.vtt", lake.stem))).expect("for the player");
    assert!(vtt.contains("Hola"), "{vtt}");
    assert_eq!(lake.row.duration_s, Some(1));
    assert!(h.library.root.join(lake.thumb_rel()).is_file(), "a frame as its thumbnail");
    assert_eq!(h.store.video(&h.id_of("Otra tarde")).expect("db").expect("v").row.upload_date.as_deref(), Some("2021-02-03"));
    let mesa = h.store.video(&h.id_of("Mesa - Cap. 4 - El Mar - FINAL - T2")).expect("db").expect("v");
    assert!(h.library.root.join(&mesa.channel_dir).join("poster.jpg").is_file(), "the loose picture is the channel's");
    let nfo = fs::read_to_string(h.library.root.join(&mesa.channel_dir).join(format!("{}.nfo", mesa.stem))).expect("nfo");
    assert!(nfo.contains("type=\"tubekeep\"") && !nfo.contains("youtube"), "{nfo}");
    assert!(h.store.refresh_candidates().expect("candidates").is_empty(), "nothing to ask YouTube about");
    assert_eq!(h.store.stats().expect("stats").gone, 0);
    h.rebuilds_the_same();
}

#[test]
fn a_growing_copy_waits_and_bad_files_stay_with_a_reason() {
    let Some(h) = home() else { return };
    let add = h.add_dir().join("Rosa");
    clip(&add.join("one.mp4"), 1);
    let (mut w, t0) = (Watch::default(), Instant::now());
    let shelf = h.shelf(&nobody);
    let look = |w: &mut Watch, at| w.look(&shelf, at, &|| false, &mut |_, _| {});
    look(&mut w, t0);
    fs::write(add.join("two.mp4"), "half a file").expect("write");
    assert_eq!(look(&mut w, t0 + SETTLE), 0, "it changed: the minute starts again");
    assert_eq!(w.status()[0].state, State::Settling);

    // A link to a file elsewhere, and a playlist dressed as a video.
    let secret = h.library.root.join("secret.mp4");
    clip(&secret, 2);
    std::os::unix::fs::symlink(&secret, add.join("link.mp4")).expect("link");
    fs::write(add.join("list.mp4"), format!("#EXTM3U\n#EXTINF:1,\nfile://{}\n", secret.display())).expect("write");
    look(&mut w, t0 + SETTLE);
    assert_eq!(look(&mut w, t0 + SETTLE * 2), 1);
    let st = w.status();
    assert_eq!((st[0].state, st[0].videos), (State::Left, 2));
    let mut why: Vec<(&str, &str)> = st[0].left.iter().map(|l| (l.file.as_str(), l.why.as_str())).collect();
    why.sort();
    assert_eq!(why.iter().map(|w| w.0).collect::<Vec<_>>(), ["link.mp4", "list.mp4", "two.mp4"]);
    assert!(why[0].1.contains("link") && why[1].1.contains("cannot be read") && why[2].1.contains("cannot be read"), "{why:?}");
    assert!(secret.is_file() && add.join("two.mp4").is_file() && add.join("list.mp4").is_file());
    assert_eq!(look(&mut w, t0 + SETTLE * 9), 0, "not tried again until something changes");
}

#[test]
fn the_same_file_twice_is_noticed_and_kept() {
    let Some(h) = home() else { return };
    let add = h.add_dir();
    clip(&add.join("Rosa/one.mp4"), 7);
    let copy = add.join("Mesa/other name.mp4");
    let bytes = fs::read(add.join("Rosa/one.mp4")).expect("read");
    let mut w = Watch::default();
    assert_eq!(h.look(&mut w, &nobody), 1);
    fs::create_dir_all(copy.parent().expect("dir")).expect("mkdir");
    fs::write(&copy, bytes).expect("copy");
    assert_eq!(h.look(&mut w, &nobody), 0);
    assert_eq!(w.status()[0].left[0].why, "already in the library, as \"one\"");
    assert!(copy.is_file(), "never removed: it is another copy");

    // Stopped after filing, before the original went: the next look finishes that.
    let id = h.id_of("one");
    let rel = h.store.video(&id).expect("db").expect("v").row.media.expect("media");
    fs::remove_dir_all(add.join("Mesa")).expect("rm");
    fs::create_dir_all(add.join("Rosa")).expect("mkdir");
    fs::hard_link(h.library.root.join(&rel), add.join("Rosa/one.mp4")).expect("link");
    h.look(&mut w, &nobody);
    assert!(!add.join("Rosa").exists() && h.library.root.join(rel).is_file());
}

fn zoo() -> serde_json::Value {
    serde_json::json!({ "id": "jNQXAC9IVRw", "title": "Me at the zoo", "channel": "jawed", "channel_id": "UC4QobU6STFB0P71PMvOGN5A",
        "upload_date": "20050424", "duration": 19, "availability": "public", "extractor_key": "Youtube", "formats": [], "vcodec": "vp9" })
}

#[test]
fn a_youtube_id_makes_it_that_youtube_video() {
    let Some(h) = home() else { return };
    let add = h.add_dir();
    let mut w = Watch::default();
    // No answer: it waits. Then YouTube answers.
    clip(&add.join("Old/zoo [jNQXAC9IVRw].mp4"), 60);
    assert_eq!(h.look(&mut w, &|_| Looked::NotNow("offline".into())), 0);
    assert!(w.status()[0].left[0].why.contains("offline"));
    w.again();
    assert_eq!(w.look(&h.shelf(&|_| Looked::Found(Box::new(zoo()))), Instant::now() + SETTLE * 3, &|| false, &mut |_, _| {}), 1);
    let v = h.store.video(&"jNQXAC9IVRw".parse().expect("id")).expect("db").expect("video");
    assert_eq!(
        (v.row.title.as_str(), v.row.channel_name.as_str(), v.row.upload_date.as_deref()),
        ("Me at the zoo", "jawed", Some("2005-04-24"))
    );
    assert_eq!(h.store.refresh_candidates().expect("c").len(), 1, "refreshed like any other");

    // yt-dlp's info.json beside the file is enough; nobody is asked.
    clip(&add.join("Old/a name without id.mp4"), 61);
    let mut j = zoo();
    j["id"] = "dQw4w9WgXcQ".into();
    fs::write(add.join("Old/a name without id.info.json"), j.to_string()).expect("json");
    // Gone from there: kept in the folder's channel, and known as gone.
    clip(&add.join("Old/Lost [aaaaaaaaaA0].mp4"), 62);
    assert_eq!(h.look(&mut w, &|id| if id.as_str() == "aaaaaaaaaA0" { Looked::Gone(Availability::Deleted) } else { nobody(id) }), 2);
    let lost = h.store.video(&"aaaaaaaaaA0".parse().expect("id")).expect("db").expect("video");
    assert_eq!((lost.row.channel_name.as_str(), lost.row.availability), ("Old", Availability::Deleted));
    assert!(lost.row.channel_id.is_own());
    h.rebuilds_the_same();
}

#[test]
fn the_command_leaves_the_originals() {
    let Some(h) = home() else { return };
    let elsewhere = tempfile::tempdir().expect("tmp");
    clip(&elsewhere.path().join("talk.mp4"), 3);
    fs::write(
        elsewhere.path().join("talk.nfo"),
        "<movie><title>A talk &amp; more</title><plot>About it</plot><premiered>2019-04-05</premiered></movie>",
    )
    .expect("nfo");
    let (files, _) = list(elsewhere.path(), 4);
    let p = plan(&files);
    let shelf = h.shelf(&nobody);
    let c = shelf.channel("Talks").expect("channel");
    let at = |f: &str| elsewhere.path().join(f);
    let got = shelf.take(&p.videos[0], &Wish::default(), None, &c, &at, After::Keep).expect("taken");
    assert!(matches!(&got, Taken::Added { title, .. } if title == "A talk & more"));
    assert!(elsewhere.path().join("talk.mp4").is_file() && elsewhere.path().join("talk.nfo").is_file());
    let v = h.store.video(&h.id_of("A talk & more")).expect("db").expect("v");
    assert_eq!((v.description.as_str(), v.row.upload_date.as_deref()), ("About it", Some("2019-04-05")));
    assert!(matches!(shelf.take(&p.videos[0], &Wish::default(), None, &c, &at, After::Keep), Ok(Taken::Already { .. })));
    assert_eq!(shelf.channel("tALKS").expect("channel").id, c.id, "the same channel, however it is written");
}

#[test]
fn everything_can_be_changed_afterwards() {
    let Some(h) = home() else { return };
    clip(&h.add_dir().join("Rosa/one.mp4"), 4);
    clip(&h.add_dir().join("Mesa/two.mp4"), 5);
    let mut w = Watch::default();
    h.look(&mut w, &nobody);
    let id = h.id_of("one");
    let stem = h.store.location(&id).expect("db").expect("there").1;
    let change = Change { title: Some(" A better  title ".into()), date: Some("2020-01-02".into()), description: Some("Words".into()) };
    edit::video(&h.library, &h.store, &id, &change).expect("edit");
    edit::video_picture(&h.library, &h.store, &id, Picture::Frame(0.5)).expect("frame");
    assert!(edit::video_picture(&h.library, &h.store, &id, Picture::Bytes(b"<html>".to_vec())).is_err());
    assert!(edit::video(&h.library, &h.store, &id, &Change { date: Some("yesterday".into()), ..Change::default() }).is_err());

    let shelf = h.shelf(&nobody);
    let mesa = shelf.channel("Mesa").expect("channel");
    edit::move_video(&h.library, &h.store, &id, &mesa).expect("move");
    edit::channel_name(&h.library, &h.store, &mesa.id, "Mesa y más").expect("name");
    let v = h.store.video(&id).expect("db").expect("v");
    assert_eq!(
        (v.row.title.as_str(), v.description.as_str(), v.row.upload_date.as_deref()),
        ("A better title", "Words", Some("2020-01-02"))
    );
    assert_eq!((v.row.channel_name.as_str(), v.stem.as_str()), ("Mesa y más", stem.as_str()));
    assert!(h.library.root.join(v.row.media.expect("media")).is_file());
    assert_eq!(h.store.channel(&mesa.id).expect("db").expect("c").videos, 2);
    assert_eq!(shelf.channel("Mesa").expect("c").id, mesa.id, "its folder's name still finds it");
    // The emptied channel is only in the old index until a rebuild; the videos are the same.
    let (entries, _) = h.library.scan().expect("scan");
    let fresh = Store::open_in_memory().expect("store");
    fresh.rebuild(&entries).expect("rebuild");
    assert_eq!(fresh.list().expect("list"), h.store.list().expect("list"));
}

#[test]
fn uploads_come_in_pieces_and_go_on_after_a_break() {
    let Some(h) = home() else { return };
    let from = tempfile::tempdir().expect("tmp");
    clip(&from.path().join("one [123456].mp4"), 8);
    let video = fs::read(from.path().join("one [123456].mp4")).expect("read");
    let srt = b"1\n00:00:00,000 --> 00:00:01,000\nHola\n".to_vec();
    let found = |n: &str, b: &[u8]| Found { name: n.into(), size: b.len() as u64, modified: Some(1_600_000_000) };
    let files = vec![found("Rosa/one [123456].mp4", &video), found("Rosa/one [123456].es.srt", &srt)];
    let up = Uploads::new(&h.library);
    assert!(matches!(
        up.start(&h.library, "ana", Dest::Name("x".into()), vec![found("notes.txt", b"x")], BTreeMap::new()),
        Err(UploadError::Bad(_))
    ));
    assert!(matches!(
        up.start(&h.library, "ana", Dest::Name("x".into()), vec![Found { size: 1 << 60, ..found("a.mp4", b"") }], BTreeMap::new()),
        Err(UploadError::NoRoom(_))
    ));
    let wishes = BTreeMap::from([(files[0].name.clone(), Wish { title: Some("My title".into()), ..Wish::default() })]);
    let u = up.start(&h.library, "ana", Dest::Name("Rosa".into()), files, wishes).expect("start");

    let half = video.len() / 2;
    assert_eq!(up.append(&u.id, 0, 0, &video[..half]), Ok(half as u64));
    assert_eq!(up.append(&u.id, 0, 0, &video[..half]), Err(UploadError::Offset(half as u64)), "a piece sent twice");
    assert_eq!(up.append(&u.id, 9, 0, b"x"), Err(UploadError::NotFound));
    assert_eq!(up.append("../../etc", 0, 0, b"x"), Err(UploadError::NotFound));
    let shelf = h.shelf(&nobody);
    assert_eq!(up.take_ready(&shelf, &|| false, &mut |_| {}), 0, "not whole yet");
    assert_eq!(up.append(&u.id, 0, half as u64, &video[half..]), Ok(video.len() as u64));
    assert!(matches!(up.append(&u.id, 0, video.len() as u64, b"x"), Err(UploadError::Bad(_))));
    assert_eq!(up.take_ready(&shelf, &|| false, &mut |_| {}), 0, "its subtitles are still coming");
    up.append(&u.id, 1, 0, &srt).expect("srt");
    assert_eq!(up.take_ready(&shelf, &|| false, &mut |_| {}), 1);
    let view = up.view(&up.get(&u.id).expect("there"));
    assert!(matches!(&view.videos[0].outcome, Some(Outcome::Taken(Taken::Added { title, .. })) if title == "My title"));
    let v = h.store.video(&h.id_of("My title")).expect("db").expect("v");
    assert_eq!((v.row.upload_date.as_deref(), v.subtitles.len()), (Some("2020-09-13"), 1), "the file's own date");
    assert_eq!(up.take_ready(&shelf, &|| false, &mut |_| {}), 0, "once");
    up.remove(&u.id).expect("remove");
    assert!(up.list().is_empty());
    h.rebuilds_the_same();
}
