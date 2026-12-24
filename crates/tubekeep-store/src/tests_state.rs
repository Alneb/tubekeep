//! User state and queue: the parts that must survive `rebuild`.

use crate::tests::entry;
use crate::{Imported, QueueItem, Store, StoredVotes, Waiting};
use tubekeep_core::watch::QueueState;
use tubekeep_core::{Keep, YtVideoId};

fn vid(s: &str) -> YtVideoId {
    s.parse().expect("id")
}

#[test]
fn progress_watched_and_continue() {
    let s = Store::open_in_memory().expect("open");
    s.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert"); // 19 s long
    let id = vid("jNQXAC9IVRw");
    assert!(!s.save_progress("ana", &id, 3.0, "t1").expect("ok"), "under 5 s: ignored");
    assert!(s.user_video("ana", &id).expect("ok").is_none());
    assert!(!s.save_progress("ana", &id, 6.0, "t2").expect("ok"));
    assert_eq!(s.continue_watching("ana", 10).expect("ok").len(), 1);
    assert!(s.continue_watching("ben", 10).expect("ok").is_empty(), "per user");
    assert!(!s.save_progress("ana", &id, 2.0, "t2b").expect("ok"));
    assert_eq!(s.user_video("ana", &id).expect("ok").map(|u| u.position_s), Some(0.0), "started over and left: the old spot is gone");
    assert!(s.continue_watching("ana", 10).expect("ok").is_empty());
    assert!(s.save_progress("ana", &id, 10.0, "t3").expect("ok"), "past half of 19 s: watched now");
    assert!(!s.save_progress("ana", &id, 12.0, "t4").expect("ok"), "only reported once");
    assert_eq!(s.user_video("ana", &id).expect("ok").and_then(|u| u.watched_at).as_deref(), Some("t3"));
    assert!(s.continue_watching("ana", 10).expect("ok").is_empty(), "watched leaves the row");
    s.set_watched("ana", &id, false, "t5").expect("ok");
    let u = s.user_video("ana", &id).expect("ok").expect("row");
    assert_eq!((u.position_s, u.watched_at), (0.0, None), "unwatch clears the position");
    assert!(s.save_progress("ana", &vid("aaaaaaaaaaa"), 30.0, "t").is_err(), "unknown video");
}

#[test]
fn rebuild_keeps_user_state_and_export_round_trips() {
    let s = Store::open_in_memory().expect("open");
    let e = entry("jNQXAC9IVRw", "zoo", "20050424");
    s.upsert(&e).expect("upsert");
    s.set_watched("ana", &vid("jNQXAC9IVRw"), true, "2026-12-07T10:00:00Z").expect("ok");
    s.rebuild(std::slice::from_ref(&e)).expect("rebuild");
    assert!(s.user_video("ana", &vid("jNQXAC9IVRw")).expect("ok").is_some(), "rebuild must not erase it");

    let exported = s.export_user_state().expect("export");
    let fresh = Store::open_in_memory().expect("fresh");
    fresh.upsert(&e).expect("upsert");
    assert_eq!(fresh.import_user_state(&exported).expect("import"), 1);
    assert_eq!(fresh.export_user_state().expect("export"), exported);
    // An older copy does not overwrite newer state.
    fresh.set_watched("ana", &vid("jNQXAC9IVRw"), false, "2026-12-08T00:00:00Z").expect("ok");
    fresh.import_user_state(&exported).expect("import");
    assert!(fresh.user_video("ana", &vid("jNQXAC9IVRw")).expect("ok").and_then(|u| u.watched_at).is_none());
}

#[test]
fn queue_order_failures_and_force() {
    let s = Store::open_in_memory().expect("open");
    let item = |id: &str, state: QueueState, at: &str| QueueItem {
        title: id.into(),
        channel_name: "c".into(),
        state,
        ..QueueItem::pending(vid(id), Keep::WATCH_LATER_DEFAULT, false, at.into(), Some("ana".into()))
    };
    s.queue_put(&item("aaaaaaaaaaa", QueueState::Pending { priority: false }, "1"), false).expect("put");
    s.queue_put(&item("bbbbbbbbbbb", QueueState::Pending { priority: false }, "2"), false).expect("put");
    s.queue_put(&item("ccccccccccc", QueueState::Pending { priority: true }, "3"), false).expect("put");
    s.queue_put(&item("ddddddddddd", QueueState::Ignored, "0"), false).expect("put");
    assert_eq!(s.queue_next(0).expect("next").map(|i| i.id), Some(vid("ccccccccccc")), "priority first");
    // New videos at the top: still "next" first, then the newest added; the list shows the same order.
    s.queue_put(&item("eeeeeeeeeee", QueueState::Pending { priority: true }, "0"), false).expect("put");
    let ids = |v: Vec<QueueItem>| v.into_iter().map(|i| i.id.as_str().chars().next().unwrap_or('?')).collect::<String>();
    assert_eq!(ids(s.queue_list_in(true).expect("list")), "cebad", "next first, then newest first");
    assert_eq!(ids(s.queue_list_in(false).expect("list")), "ecdab", "next first, then oldest first");
    assert_eq!(s.queue_next_in(0, true).expect("next").map(|i| i.id), Some(vid("ccccccccccc")));
    s.queue_remove(&vid("eeeeeeeeeee")).expect("remove");
    s.queue_put(&item("fffffffffff", QueueState::Pending { priority: false }, "4"), false).expect("put");
    assert_eq!(s.queue_next_in(0, true).expect("next").map(|i| i.id), Some(vid("ccccccccccc")));
    s.queue_set_state(&vid("ccccccccccc"), &QueueState::Pending { priority: false }).expect("unprioritise");
    assert_eq!(s.queue_next_in(0, true).expect("next").map(|i| i.id), Some(vid("fffffffffff")), "the newest added");
    assert_eq!(s.queue_next_in(0, false).expect("next").map(|i| i.id), Some(vid("aaaaaaaaaaa")), "the oldest added");
    s.queue_remove(&vid("fffffffffff")).expect("remove");
    s.queue_set_state(&vid("ccccccccccc"), &QueueState::Pending { priority: true }).expect("prioritise");
    s.queue_set_state(&vid("ccccccccccc"), &QueueState::Failed { message: "bot check".into() }).expect("fail");
    assert_eq!(s.queue_next(0).expect("next").map(|i| i.id), Some(vid("aaaaaaaaaaa")), "failed skipped, then oldest");
    let failed = s.queue_get(&vid("ccccccccccc")).expect("get").expect("item");
    assert_eq!(failed.state, QueueState::Failed { message: "bot check".into() });
    assert_eq!(failed.keep, Keep::WATCH_LATER_DEFAULT);
    assert_eq!(s.queue_list().expect("list").len(), 4);

    s.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert");
    assert!(!s.queue_put(&item("jNQXAC9IVRw", QueueState::Pending { priority: false }, "9"), false).expect("put"), "already downloaded");
    assert!(s.queue_put(&item("jNQXAC9IVRw", QueueState::Pending { priority: false }, "9"), true).expect("put"), "re-download");
}

#[test]
fn waiting_items_come_back_after_their_time_and_retry_resets() {
    let s = Store::open_in_memory().expect("open");
    let a = vid("aaaaaaaaaaa");
    s.queue_put(&QueueItem::pending(a.clone(), Keep::Archive, false, "1".into(), None), false).expect("put");
    s.queue_wait(&a, 1000, "network error: timed out").expect("wait");
    assert_eq!(s.queue_next(999).expect("next"), None, "still waiting");
    let item = s.queue_next(1000).expect("next").expect("due");
    assert_eq!(item.attempts, 1);
    assert_eq!(item.waiting, Some(Waiting { until: 1000, last_error: "network error: timed out".into() }));
    assert_eq!(s.queue_pending_count().expect("count"), 1);

    s.queue_set_state(&a, &QueueState::Failed { message: "gave up".into() }).expect("fail");
    let failed = s.queue_get(&a).expect("get").expect("item");
    assert_eq!((failed.attempts, failed.waiting), (1, None), "failing keeps the count, ends the wait");
    s.queue_set_state(&a, &QueueState::Pending { priority: false }).expect("retry");
    assert_eq!(s.queue_get(&a).expect("get").expect("item").attempts, 0, "a human retry starts over");

    s.queue_describe(&a, "Title", "Chan").expect("describe");
    assert_eq!(s.queue_get(&a).expect("get").expect("item").title, "Title");
}

#[test]
fn community_data_round_trips() {
    let s = Store::open_in_memory().expect("open");
    let a = vid("aaaaaaaaaaa");
    assert_eq!(s.sponsorblock_get(&a).expect("get"), None, "never asked");
    s.sponsorblock_put(&a, "t1", "[]").expect("put");
    assert_eq!(s.sponsorblock_get(&a).expect("get"), Some(("t1".into(), "[]".into())), "asked, none");
    let v = StoredVotes { fetched_at: "t2".into(), likes: 10, dislikes: 2, rating: 4.3 };
    s.votes_put(&a, &v).expect("put");
    assert_eq!(s.votes_get(&a).expect("get"), Some(v));
}

#[test]
fn the_state_file_restores_users_and_queue_into_a_new_database() {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("state/state.json");
    let old = Store::open_in_memory().expect("open");
    old.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert");
    old.save_progress("ana", &vid("jNQXAC9IVRw"), 12.0, "2026-12-07T10:00:00Z").expect("progress");
    let mut failed = QueueItem::pending(vid("aaaaaaaaaaa"), Keep::Archive, true, "1".into(), Some("ana".into()));
    failed.state = QueueState::Failed { message: "gone".into() };
    old.queue_put(&failed, false).expect("put");
    old.queue_put(&QueueItem::pending(vid("bbbbbbbbbbb"), Keep::WATCH_LATER_DEFAULT, false, "2".into(), None), false).expect("put");
    old.queue_wait(&vid("bbbbbbbbbbb"), 77, "timed out").expect("wait");
    old.sub_put(&crate::Subscription {
        id: "UC4QobU6STFB0P71PMvOGN5A".into(),
        kind: crate::SubKind::Channel,
        name: "jawed".into(),
        keep: Keep::Archive,
        limits: tubekeep_core::Limits::default(),
        active: true,
        added_at: "3".into(),
        added_by: Some("ana".into()),
        scanned_at: Some(9),
        last_added: 1,
        last_error: None,
    })
    .expect("sub");
    old.write_state_file(&path, "2026-12-07T11:00:00Z").expect("write");

    let new = Store::open_in_memory().expect("open");
    assert_eq!(new.read_state_file(&dir.path().join("missing.json")).expect("read"), None, "no file is fine");
    assert_eq!(new.read_state_file(&path).expect("read"), Some(Imported { user_rows: 1, queue_rows: 2, sub_rows: 1 }));
    assert_eq!(new.sub_list().expect("subs"), old.sub_list().expect("subs"), "subscriptions come back whole");
    assert_eq!(new.queue_list().expect("list"), old.queue_list().expect("list"), "queue identical, waits and failures included");
    assert_eq!(new.user_video("ana", &vid("jNQXAC9IVRw")).expect("uv"), old.user_video("ana", &vid("jNQXAC9IVRw")).expect("uv"));
    assert_eq!(new.read_state_file(&path).expect("again"), Some(Imported { user_rows: 0, queue_rows: 0, sub_rows: 0 }), "idempotent");

    std::fs::write(&path, r#"{"tubekeep_state": 99}"#).expect("write");
    assert!(new.read_state_file(&path).is_err(), "unknown version refused");
}

#[test]
fn history_is_per_user_newest_first_and_paged() {
    let s = Store::open_in_memory().expect("open");
    s.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert");
    s.upsert(&entry("aaaaaaaaaaa", "zoo", "20060101")).expect("upsert");
    s.upsert(&entry("bbbbbbbbbbb", "zoo", "20070101")).expect("upsert");
    s.save_progress("ana", &vid("jNQXAC9IVRw"), 6.0, "2026-12-01T00:00:00Z").expect("ok");
    s.set_watched("ana", &vid("aaaaaaaaaaa"), true, "2026-12-02T00:00:00Z").expect("ok");
    s.set_watched("ben", &vid("bbbbbbbbbbb"), true, "2026-12-03T00:00:00Z").expect("ok");
    let (rows, total) = s.watch_history("ana", 0, 10).expect("history");
    let ids: Vec<_> = rows.iter().map(|r| r.id.to_string()).collect();
    assert_eq!((ids, total), (vec!["aaaaaaaaaaa".to_string(), "jNQXAC9IVRw".to_string()], 2));
    let (page2, total) = s.watch_history("ana", 1, 1).expect("history");
    assert_eq!((page2.len(), total), (1, 2));
    s.set_watched("ana", &vid("aaaaaaaaaaa"), false, "2026-12-04T00:00:00Z").expect("ok");
    assert_eq!(s.watch_history("ana", 0, 10).expect("history").1, 1, "unwatched and not started: out of the history");
}

#[test]
fn watch_later_is_per_user_oldest_first_and_exported() {
    let s = Store::open_in_memory().expect("open");
    s.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert");
    s.upsert(&entry("aaaaaaaaaaa", "zoo", "20060101")).expect("upsert");
    assert!(s.set_later("ana", &vid("aaaaaaaaaaa"), true, "2026-12-01T00:00:00Z").expect("ok"));
    assert!(s.set_later("ana", &vid("jNQXAC9IVRw"), true, "2026-12-02T00:00:00Z").expect("ok"));
    assert!(!s.set_later("ana", &vid("jNQXAC9IVRw"), true, "2026-12-03T00:00:00Z").expect("ok"), "already on it");
    assert!(s.set_later("ana", &vid("bbbbbbbbbbb"), true, "t").is_err(), "unknown video");
    let (rows, total) = s.watch_later("ana", 0, 10).expect("list");
    assert_eq!((rows[0].id.as_str(), total), ("aaaaaaaaaaa", 2));
    assert!(s.is_later("ana", &vid("aaaaaaaaaaa")).expect("ok") && !s.is_later("ben", &vid("aaaaaaaaaaa")).expect("ok"));
    let exported = s.export_later().expect("export");
    let fresh = Store::open_in_memory().expect("open");
    fresh.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert");
    assert_eq!(fresh.import_later(&exported).expect("import"), 2);
    assert!(s.set_later("ana", &vid("aaaaaaaaaaa"), false, "t").expect("ok"));
    assert_eq!(s.watch_later("ana", 0, 10).expect("list").1, 1);
}

#[test]
fn the_library_sorts_and_filters_by_the_users_watched_state() {
    use crate::{Sort, VideoFilter};
    let s = Store::open_in_memory().expect("open");
    s.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert");
    s.upsert(&entry("aaaaaaaaaaa", "zoo", "20060101")).expect("upsert");
    let ids = |f: &VideoFilter| s.find_videos(f, 0, 10).expect("find").items.iter().map(|r| r.id.to_string()).collect::<Vec<_>>();
    assert_eq!(ids(&VideoFilter::default()), ["aaaaaaaaaaa", "jNQXAC9IVRw"], "newest first");
    assert_eq!(ids(&VideoFilter { sort: Sort::Oldest, ..VideoFilter::default() }), ["jNQXAC9IVRw", "aaaaaaaaaaa"]);
    s.set_watched("ana", &vid("jNQXAC9IVRw"), true, "t").expect("ok");
    assert_eq!(ids(&VideoFilter { watched: Some(("ana".into(), true)), ..VideoFilter::default() }), ["jNQXAC9IVRw"]);
    assert_eq!(ids(&VideoFilter { watched: Some(("ana".into(), false)), ..VideoFilter::default() }), ["aaaaaaaaaaa"]);
    assert_eq!(ids(&VideoFilter { watched: Some(("ben".into(), false)), ..VideoFilter::default() }).len(), 2);
    assert_eq!(Sort::parse("longest"), Some(Sort::Longest));
    assert_eq!(Sort::parse("best"), None);
}

#[test]
fn suggestions_find_channels_and_title_prefixes() {
    let s = Store::open_in_memory().expect("open");
    s.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert");
    let v = s.video(&vid("jNQXAC9IVRw")).expect("ok").expect("row");
    let title = v.row.title.clone();
    let first = title.split_whitespace().next().expect("a word").to_lowercase();
    let half = &first[..first.len().div_ceil(2)];
    let got = s.suggest(half, 5, 5).expect("suggest");
    assert_eq!(got.videos.first().map(|(id, _)| id.as_str()), Some("jNQXAC9IVRw"), "{half:?} is a prefix of {title:?}");
    let chan = s.suggest(&v.row.channel_name[..2], 5, 5).expect("suggest");
    assert_eq!(chan.channels.len(), 1);
    assert_eq!(s.suggest("   ", 5, 5).expect("ok"), crate::Suggestions::default());
    assert!(s.suggest("\"*(", 5, 5).is_ok(), "FTS syntax in what is typed is taken literally");
}

#[test]
fn playlists_youtube_for_all_user_ones_for_their_owner() {
    use tubekeep_core::{Playlist, PlaylistEntry};
    let s = Store::open_in_memory().expect("open");
    s.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert");
    s.upsert(&entry("aaaaaaaaaaa", "zoo", "20060101")).expect("upsert");
    let yt = Playlist {
        id: "PLbpi6ZahtOH6Blw3RGYpWkSByi_T7Rygb".into(),
        title: "Zoo trips".into(),
        channel_id: None,
        channel_name: Some("jawed".into()),
        description: String::new(),
        entries: vec![
            PlaylistEntry { id: "zzzzzzzzzzz".into(), title: "not archived".into(), channel_name: None },
            PlaylistEntry { id: "jNQXAC9IVRw".into(), title: "Me at the zoo".into(), channel_name: None },
        ],
        fetched_at: "2026-12-18T00:00:00Z".into(),
        source: "youtube".into(),
    };
    s.playlist_put_youtube(&yt).expect("put");
    let (row, items) = s.playlist("ben", &yt.id).expect("ok").expect("everyone sees YouTube's");
    assert_eq!((row.items, row.held, row.cover.as_deref()), (2, 1, Some("jNQXAC9IVRw")));
    assert!(items[0].video.is_none() && items[1].video.is_some(), "the gap shows");

    s.playlist_create("ana", "tk-abc", "Mine", "t1").expect("create");
    assert!(s.playlist_set_items("ana", "tk-abc", &[vid("aaaaaaaaaaa").into(), vid("jNQXAC9IVRw").into()], "t2").expect("ok"));
    assert!(!s.playlist_set_items("ben", "tk-abc", &[], "t3").expect("ok"), "not ben's");
    assert!(!s.playlist_set_items("ana", &yt.id, &[], "t3").expect("ok"), "YouTube's are read-only");
    assert!(s.playlist_set_items("ana", "tk-abc", &[vid("bbbbbbbbbbb").into()], "t3").is_err(), "unknown video");
    assert!(s.playlist("ben", "tk-abc").expect("ok").is_none());
    let titles: Vec<_> = s.playlists("ana").expect("list").into_iter().map(|p| p.title).collect();
    assert_eq!(titles, ["Mine", "Zoo trips"], "own first");
    assert_eq!(s.playlists("ben").expect("list").len(), 1);
    assert_eq!(s.playlists_with("ana", &vid("jNQXAC9IVRw")).expect("ok").len(), 2);

    // The state export carries user playlists; rebuild keeps them and drops YouTube ones without a file.
    let exported = s.export_user_playlists().expect("export");
    let fresh = Store::open_in_memory().expect("open");
    assert_eq!(fresh.import_user_playlists(&exported).expect("import"), 1);
    assert_eq!(fresh.playlist("ana", "tk-abc").expect("ok").expect("back").1.len(), 2);
    s.playlists_rebuild(&[]).expect("rebuild");
    assert_eq!(s.playlists("ana").expect("list").len(), 1);
    assert!(s.playlist_edit("ana", "tk-abc", "Renamed", "", "t4").expect("ok"));
    assert!(s.playlist_delete("ana", "tk-abc").expect("ok"));
    assert!(s.playlists("ana").expect("list").is_empty());
}

#[test]
fn jellyfin_sync_state() {
    use crate::SyncState;
    let s = Store::open_in_memory().expect("open");
    s.upsert(&entry("jNQXAC9IVRw", "zoo", "20050424")).expect("upsert");
    let id = vid("jNQXAC9IVRw");
    let now = "2026-12-18T10:00:00Z";
    assert!(s.video_id_set().expect("ids").contains(id.as_str()));
    s.put_user_state("alex", &id, SyncState { watched: false, position_s: 42.0 }, now).expect("put");
    let st = s.user_states("alex").expect("states");
    assert_eq!(st[id.as_str()].0, SyncState { watched: false, position_s: 42.0 });
    s.put_user_state("alex", &id, SyncState { watched: true, position_s: 0.0 }, now).expect("watched");
    let first = s.user_video("alex", &id).expect("uv").expect("some").watched_at;
    s.put_user_state("alex", &id, SyncState { watched: true, position_s: 5.0 }, "2026-12-19T00:00:00Z").expect("again");
    assert_eq!(s.user_video("alex", &id).expect("uv").expect("some").watched_at, first, "the first watched date is kept");
    s.put_user_state("alex", &id, SyncState { watched: false, position_s: 0.0 }, now).expect("unwatched");
    assert_eq!(s.user_video("alex", &id).expect("uv").expect("some").watched_at, None);

    assert!(s.jellyfin_agreed("alex", "tv").expect("agreed").is_empty());
    s.jellyfin_agree("alex", "tv", &[(id.to_string(), "i1".into(), SyncState { watched: true, position_s: 0.0 })]).expect("agree");
    s.jellyfin_agree("alex", "tv", &[(id.to_string(), "i2".into(), SyncState { watched: false, position_s: 9.0 })]).expect("agree again");
    assert_eq!(
        s.jellyfin_agreed("alex", "tv").expect("agreed")[id.as_str()],
        (SyncState { watched: false, position_s: 9.0 }, "i2".to_owned())
    );
    assert!(s.jellyfin_agreed("alex", "phone").expect("agreed").is_empty(), "per Jellyfin user");
    s.video_delete(&id, None).expect("delete");
    assert!(s.jellyfin_agreed("alex", "tv").expect("agreed").is_empty(), "forgotten with the video");
}

#[test]
fn adding_again_keeps_the_queued_row() {
    use crate::{Added, QueueItem};
    use tubekeep_core::watch::QueueState;
    let s = Store::open_in_memory().expect("open");
    let id = vid("dQw4w9WgXcQ");
    let mut first = QueueItem::pending(id.clone(), tubekeep_core::Keep::Archive, false, "t1".into(), Some("scan".into()));
    first.title = "Never gonna".into();
    assert_eq!(s.queue_add(&first).expect("add"), Added::Queued);
    s.queue_wait(&id, 99, "slow down").expect("wait");
    let again = QueueItem::pending(id.clone(), tubekeep_core::Keep::Archive, true, "t2".into(), Some("ana".into()));
    assert_eq!(s.queue_add(&again).expect("again"), Added::AlreadyQueued);
    let q = s.queue_get(&id).expect("get").expect("row");
    assert_eq!(
        (q.title.as_str(), q.added_by.as_deref(), q.added_at.as_str(), q.state),
        ("Never gonna", Some("scan"), "t1", QueueState::Pending { priority: true }),
        "kept, only moved first"
    );
    s.queue_set_state(&id, &QueueState::Failed { message: "gone".into() }).expect("fail");
    assert_eq!(s.queue_add(&again).expect("retry"), Added::Queued, "a failed one is tried again");
    assert!(matches!(s.queue_get(&id).expect("get").expect("row").state, QueueState::Pending { .. }));
}
