#![forbid(unsafe_code)]
use perigee_bridge::{
    job_hash, platform_background::*, platform_notifications::*, platform_push::*, run_job,
};
use perigee_ffi::PerigeeHostError;
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};
#[derive(Default)]
struct Host(AtomicBool);
impl PlatformJobControl for Host {
    fn stopped(&self) -> Result<bool, PerigeeHostError> {
        Ok(false)
    }
}
impl PlatformNotifications for Host {
    fn permission(&self, _: bool) -> Result<String, PerigeeHostError> {
        unreachable!()
    }
    fn channel(
        &self,
        id: String,
        _: String,
        description: Option<String>,
        silent: bool,
    ) -> Result<bool, PerigeeHostError> {
        Ok(id == "news" && description.is_some() && silent)
    }
    fn cancel(&self, _: String) -> Result<bool, PerigeeHostError> {
        unreachable!()
    }
    fn post(&self, n: LocalNotification) -> Result<bool, PerigeeHostError> {
        assert_eq!(n.route, "inbox");
        assert_eq!(n.values, ["new"]);
        assert_eq!(n.body, "1 marked as read");
        assert!(!n.auto_cancel && n.only_alert_once && !n.ongoing);
        let progress = n.progress.unwrap();
        assert_eq!((progress.value, progress.max), (Some(3), 9));
        assert_eq!((progress.segments, progress.points), (vec![4, 5], vec![4]));
        assert!(progress.promoted && progress.to_ms == 0);
        assert_eq!(n.actions[0].route, None);
        assert_eq!(n.actions[0].values, ["new"]);
        assert_eq!(n.actions[1].route.as_deref(), Some("settings"));
        assert_eq!(
            [0, 1, 2].map(|at| n.actions[at].dismiss),
            [false, false, true]
        );
        self.0.store(true, Ordering::Release);
        Ok(true)
    }
    fn schedule_frames(
        &self,
        group: String,
        frames: Vec<NotificationFrame>,
        redraw_every_ms: i64,
    ) -> Result<bool, PerigeeHostError> {
        assert_eq!((group.as_str(), redraw_every_ms), ("today", 60_000));
        let [session, pause] = &frames[..] else {
            panic!("two frames")
        };
        let progress = session.notice.progress.as_ref().unwrap();
        assert_eq!(
            (progress.from_ms, progress.to_ms),
            (session.from_ms, session.end_ms)
        );
        assert_eq!(session.end_ms, pause.from_ms);
        assert_eq!(session.notice.id, pause.notice.id);
        assert!(!session.notice.auto_cancel && pause.notice.auto_cancel);
        // What iOS answers. The job carries on.
        Err(PerigeeHostError::Unsupported)
    }
    fn clear_frames(&self, _: String) -> Result<bool, PerigeeHostError> {
        unreachable!()
    }
    fn drain_events(&self) -> Result<Vec<NotificationPress>, PerigeeHostError> {
        Ok(vec![NotificationPress {
            id: "latest".into(),
            action: "read".into(),
            keys: vec!["section".into()],
            values: vec!["new".into()],
            at_ms: 1,
        }])
    }
    fn watch_events(&self) -> Result<(), PerigeeHostError> {
        unreachable!()
    }
    fn watch_opened(&self) -> Result<(), PerigeeHostError> {
        unreachable!()
    }
    fn promoted_status(&self) -> Result<PromotedNotifications, PerigeeHostError> {
        unreachable!()
    }
}

/// A process runs one job at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Messages that arrived while the app was closed, and what the job makes of them.
#[derive(Default)]
struct Closed(Mutex<Vec<PlatformPushMessage>>, Mutex<Vec<String>>);
impl PlatformJobControl for Closed {
    fn stopped(&self) -> Result<bool, PerigeeHostError> {
        Ok(false)
    }
}
#[rustfmt::skip]
impl PlatformNotifications for Closed {
    fn permission(&self, _: bool) -> Result<String, PerigeeHostError> { unreachable!() }
    fn channel(&self, _: String, _: String, _: Option<String>, _: bool) -> Result<bool, PerigeeHostError> { Ok(true) }
    fn post(&self, n: LocalNotification) -> Result<bool, PerigeeHostError> {
        self.1.lock().unwrap().push(format!("{} {} {} {:?}", n.title, n.body, n.route, n.values));
        Ok(true)
    }
    fn cancel(&self, _: String) -> Result<bool, PerigeeHostError> { unreachable!() }
    fn schedule_frames(&self, _: String, _: Vec<NotificationFrame>, _: i64) -> Result<bool, PerigeeHostError> { unreachable!() }
    fn clear_frames(&self, _: String) -> Result<bool, PerigeeHostError> { unreachable!() }
    fn drain_events(&self) -> Result<Vec<NotificationPress>, PerigeeHostError> { unreachable!() }
    fn watch_events(&self) -> Result<(), PerigeeHostError> { unreachable!() }
    fn watch_opened(&self) -> Result<(), PerigeeHostError> { unreachable!() }
    fn promoted_status(&self) -> Result<PromotedNotifications, PerigeeHostError> { unreachable!() }
}
#[rustfmt::skip]
impl PlatformPush for Closed {
    fn token(&self) -> Result<Option<String>, PerigeeHostError> { Ok(None) }
    fn watch_token(&self) -> Result<(), PerigeeHostError> { Ok(()) }
    fn drain_messages(&self) -> Result<Vec<PlatformPushMessage>, PerigeeHostError> {
        Ok(std::mem::take(&mut *self.0.lock().unwrap()))
    }
    fn watch_messages(&self) -> Result<(), PerigeeHostError> { Ok(()) }
}

#[test]
fn a_push_starts_a_job_that_reads_it() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let message = |title: Option<&str>, data: &[(&str, &str)]| PlatformPushMessage {
        id: "1".into(),
        title: title.map(String::from),
        body: None,
        keys: data.iter().map(|(key, _)| (*key).into()).collect(),
        values: data.iter().map(|(_, value)| (*value).into()).collect(),
        at_ms: 1,
    };
    let host = Arc::new(Closed::default());
    host.0.lock().unwrap().extend([
        message(Some("Shown"), &[]),
        message(None, &[("title", "Data"), ("body", "only"), ("topic", "x")]),
    ]);
    let job = ScheduledJob {
        id: "push".into(),
        handler: "push".into(),
        input: String::new(),
        network: false,
        interval_ms: 0,
        delay_ms: 0,
    };
    let hash = job_hash().unwrap();
    let ran = run_job(job, hash, host.clone(), host.clone(), host.clone()).unwrap();
    assert_eq!(ran.result, "success", "{}: {}", ran.error, ran.detail);
    let posted = host.1.lock().unwrap();
    assert_eq!(
        posted[..],
        ["Shown  inbox [\"\"]", "Data only inbox [\"x\"]"]
    );
}
#[test]
fn run_and_reject_stale_bundle() {
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let host = Arc::new(Host::default());
    let no_push = Arc::new(Closed::default());
    let job = ScheduledJob {
        id: "news".into(),
        handler: "refresh".into(),
        input: "new".into(),
        network: true,
        interval_ms: 3600000,
        delay_ms: 0,
    };
    let stale = run_job(
        job.clone(),
        "old".into(),
        host.clone(),
        host.clone(),
        no_push.clone(),
    )
    .unwrap();
    assert_eq!(stale.error, "incompatible");
    assert!(!host.0.load(Ordering::Acquire));
    let current = run_job(
        job,
        job_hash().unwrap(),
        host.clone(),
        host.clone(),
        no_push,
    )
    .unwrap();
    assert_eq!(
        current.result, "success",
        "{}: {}",
        current.error, current.detail
    );
    assert_eq!(current.detail, "");
    assert!(host.0.load(Ordering::Acquire));
}
