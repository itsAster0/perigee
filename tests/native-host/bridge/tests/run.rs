#![forbid(unsafe_code)]
use perigee_bridge::{job_hash, platform_background::*, platform_notifications::*, run_job};
use perigee_ffi::PerigeeHostError;
use std::sync::{
    Arc,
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
    fn channel(&self, id: String, _: String) -> Result<bool, PerigeeHostError> {
        Ok(id == "news")
    }
    fn cancel(&self, _: String) -> Result<bool, PerigeeHostError> {
        unreachable!()
    }
    fn post(&self, n: LocalNotification) -> Result<bool, PerigeeHostError> {
        assert_eq!(n.route, "inbox");
        assert_eq!(n.values, ["new"]);
        self.0.store(true, Ordering::Release);
        Ok(true)
    }
}
#[test]
fn run_and_reject_stale_bundle() {
    let host = Arc::new(Host::default());
    let job = ScheduledJob {
        id: "news".into(),
        handler: "refresh".into(),
        input: "new".into(),
        network: true,
        interval_ms: 3600000,
        delay_ms: 0,
    };
    let stale = run_job(job.clone(), "old".into(), host.clone(), host.clone()).unwrap();
    assert_eq!(stale.error, "incompatible");
    assert!(!host.0.load(Ordering::Acquire));
    let current = run_job(job, job_hash().unwrap(), host.clone(), host.clone()).unwrap();
    assert_eq!(current.result, "success", "{}", current.error);
    assert!(host.0.load(Ordering::Acquire));
}
