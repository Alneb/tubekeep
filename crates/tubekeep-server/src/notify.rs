//! Messages after a task, through the `apprise` program (TA sends its task notifications through Apprise too:
//! one URL list, every service Apprise knows). Sent from a thread of its own, so a slow or missing `apprise`
//! never holds up the runner; a failure is a log line.

use crate::worker::TaskKind;
use std::process::{Command, Stdio};
use tubekeep_core::NotifySettings;
use tubekeep_jobs::RunEnd;

/// The message for a finished task, if the settings ask for one. `counts` is the run's `(done, failed)`.
pub fn message(
    n: &NotifySettings,
    kind: TaskKind,
    end: Option<&RunEnd>,
    counts: Option<(usize, usize)>,
    error: Option<String>,
) -> Option<(String, String)> {
    if n.urls.is_empty() {
        return None;
    }
    let (done, failed) = counts.unwrap_or((0, 0));
    let what = match kind {
        TaskKind::Download => "download",
        TaskKind::Refresh => "refresh",
        TaskKind::Scan => "subscription scan",
        TaskKind::Comments => "comments",
    };
    let problem = match (end, error) {
        (_, Some(e)) => Some(e),
        (Some(RunEnd::NeedsFix { message }), _) => Some(format!("needs a fix: {message}")),
        (Some(RunEnd::BackOff { message, .. }), _) => Some(format!("held back: {message}")),
        _ => None,
    };
    if n.on_problems
        && let Some(p) = problem
    {
        return Some((format!("tubekeep: the {what} stopped"), p));
    }
    match kind {
        TaskKind::Download if n.on_downloads && done > 0 => {
            let tail = if failed > 0 { format!(", {failed} failed") } else { String::new() };
            Some(("tubekeep: downloads finished".into(), format!("{done} video{} downloaded{tail}", if done == 1 { "" } else { "s" })))
        }
        TaskKind::Download if n.on_problems && failed > 0 => {
            Some(("tubekeep: downloads failed".into(), format!("{failed} failed; see Downloads")))
        }
        TaskKind::Scan if n.on_scan && done > 0 => {
            Some(("tubekeep: new videos".into(), format!("the subscriptions brought {done} new video{}", if done == 1 { "" } else { "s" })))
        }
        TaskKind::Scan if n.on_problems && failed > 0 => Some((
            "tubekeep: subscriptions".into(),
            format!("{failed} subscription{} could not be listed; see Subscriptions", if failed == 1 { "" } else { "s" }),
        )),
        _ => None,
    }
}

pub fn after_task(n: &NotifySettings, kind: TaskKind, end: Option<&RunEnd>, counts: Option<(usize, usize)>, error: Option<String>) {
    if let Some((title, body)) = message(n, kind, end, counts, error) {
        send(n.urls.clone(), title, body);
    }
}

/// Runs `apprise -v -t <title> -b <body> <url>…` on a thread of its own; a failure is tried once more a minute
/// later (the apprise server restarting, a timeout upstream), then reported with what apprise said (`-v`: without
/// it apprise prints nothing on a failure, and the log only had the exit status).
pub fn send(urls: Vec<String>, title: String, body: String) {
    let spawned = std::thread::Builder::new().name("tubekeep-notify".into()).spawn(move || {
        let run = || Command::new("apprise").arg("-v").arg("-t").arg(&title).arg("-b").arg(&body).args(&urls).stdin(Stdio::null()).output();
        let mut out = run();
        if matches!(&out, Ok(o) if !o.status.success()) {
            std::thread::sleep(RETRY_AFTER);
            out = run();
        }
        match out {
            Ok(o) if o.status.success() => eprintln!("[notify] sent: {title}"),
            Ok(o) => tubekeep_core::problems::report(
                "notify",
                format!("apprise failed twice ({}) sending {title:?}", o.status),
                said(&o.stdout, &o.stderr),
            ),
            Err(e) => tubekeep_core::problems::report(
                "notify",
                format!("apprise could not be run ({e}); install it (pip install apprise) or clear the notification URLs"),
                vec![],
            ),
        }
    });
    if let Err(e) = spawned {
        tubekeep_core::problems::report("notify", e.to_string(), vec![]);
    }
}

const RETRY_AFTER: std::time::Duration = std::time::Duration::from_secs(60);

/// What apprise printed: the last 10 lines (the reason comes at the end).
fn said(stdout: &[u8], stderr: &[u8]) -> Vec<String> {
    let text = format!("{}\n{}", String::from_utf8_lossy(stderr), String::from_utf8_lossy(stdout));
    let lines: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_owned).collect();
    let from = lines.len().saturating_sub(10);
    let mut kept = lines[from..].to_vec();
    if kept.is_empty() {
        kept.push("apprise printed nothing".into());
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_apprise_said_is_kept_short() {
        let err: String = (1..=15).map(|i| format!("line {i}\n")).collect();
        let kept = said(b"", err.as_bytes());
        assert_eq!((kept.len(), kept[0].as_str(), kept[9].as_str()), (10, "line 6", "line 15"));
        assert_eq!(said(b"", b"  \n"), ["apprise printed nothing"]);
    }

    #[test]
    fn messages_follow_the_settings() {
        let on = NotifySettings { urls: vec!["ntfy://h/t".into()], on_downloads: true, on_problems: true, on_scan: true };
        assert_eq!(
            message(&NotifySettings::default(), TaskKind::Download, Some(&RunEnd::Drained), Some((3, 0)), None),
            None,
            "no URLs, no message"
        );
        assert_eq!(
            message(&on, TaskKind::Download, Some(&RunEnd::Drained), Some((1, 2)), None).map(|m| m.1),
            Some("1 video downloaded, 2 failed".into())
        );
        assert_eq!(message(&on, TaskKind::Download, Some(&RunEnd::Drained), Some((0, 0)), None), None, "nothing happened");
        let bot = RunEnd::NeedsFix { message: "bot check".into() };
        assert!(message(&on, TaskKind::Scan, Some(&bot), Some((0, 0)), None).is_some_and(|m| m.1.contains("bot check")));
        let quiet = NotifySettings { on_problems: false, ..on.clone() };
        assert_eq!(message(&quiet, TaskKind::Refresh, Some(&bot), None, None), None);
        assert_eq!(
            message(&on, TaskKind::Scan, Some(&RunEnd::Drained), Some((4, 0)), None).map(|m| m.1),
            Some("the subscriptions brought 4 new videos".into())
        );
    }
}
