//! When usage statistics are sent, and how.
//!
//! The counting and the rules for who may send (consent, the off switches, six hours between
//! attempts, six requests a day) live in `dutchman-telemetry`, in the one `telemetry.json` the app
//! and Dutchman Sync share. This module decides *when* to look: right after the day's first
//! finished batch while nothing is running, then at most every six hours, plus one catch-up
//! request for each earlier day at start and at the first idle moment of a new day. It never
//! sends on quit and never retries: a failure drops the attempt and the counts wait for a later
//! eligible send.
//!
//! The clock, the state file and the transport are injected, so tests use no network.

use dutchman_telemetry::TelemetryEnv;
use std::{
    sync::{mpsc, Arc},
    time::Duration,
};

/// Every send gives up after this long.
#[cfg_attr(debug_assertions, allow(dead_code))]
pub(crate) const TIMEOUT: Duration = Duration::from_secs(5);
/// How soon after a refused look the next one is made.
const RETRY_LOOK_SECS: u64 = 300;

/// Where a report goes.
pub(crate) trait Transport: Send + Sync {
    /// Posts one report body. Any failure, including the timeout, is an `Err`.
    fn post(&self, body: &str) -> Result<(), String>;
}

/// The real endpoint. Source builds are compiled without it.
#[cfg(not(debug_assertions))]
pub(crate) struct Http;
#[cfg(not(debug_assertions))]
const ENDPOINT: &str = "https://dutchmancad.xyz/telemetry/v1/report";
#[cfg(not(debug_assertions))]
impl Transport for Http {
    fn post(&self, body: &str) -> Result<(), String> {
        // No cookies, no credentials, no redirects.
        let agent = ureq::AgentBuilder::new()
            .timeout(TIMEOUT)
            .redirects(0)
            .build();
        dutchman_core::activity::request(ENDPOINT, "send usage statistics");
        agent
            .post(ENDPOINT)
            .set("Content-Type", "application/json")
            .send_string(body)
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

/// What one pass did with one day.
#[derive(Debug, PartialEq, Eq)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Attempt {
    pub day: String,
    pub sent: bool,
}

/// Sends what the shared file allows: earlier days (one request each), then today's counts when
/// `include_today`. Stops after the first failure. Nothing is sent while a switch is off.
pub(crate) fn pass(
    env: &TelemetryEnv,
    transport: &dyn Transport,
    now: u64,
    updates_allowed: bool,
    include_today: bool,
) -> Vec<Attempt> {
    let mut attempts = Vec::new();
    if !updates_allowed || env.off_explanation().is_some() {
        return attempts;
    }
    let today = dutchman_telemetry::day_string(env.today);
    let Ok(days) = env.pending_days() else {
        return attempts;
    };
    for day in days {
        if day == today && !include_today {
            continue;
        }
        let Ok(Some(reservation)) = env.reserve_send(&day, now) else {
            continue;
        };
        let sent = match transport.post(&reservation.body) {
            Ok(()) => {
                if let Err(error) = env.mark_sent(&reservation.day, reservation.final_send) {
                    log::debug!("Could not record a sent usage report: {error}");
                }
                true
            }
            Err(error) => {
                log::debug!("A usage report was not sent: {error}");
                false
            }
        };
        attempts.push(Attempt { day, sent });
        if !sent {
            break;
        }
    }
    attempts
}

/// When to look: a plain state machine over an injected clock.
#[derive(Default)]
pub(crate) struct Schedule {
    started: bool,
    dirty: bool,
    pass_day: Option<u64>,
    next_look: u64,
}
impl Schedule {
    /// A conversion batch or Sync regeneration batch finished.
    pub(crate) fn batch_finished(&mut self) {
        self.dirty = true;
        self.next_look = 0;
    }
    /// Whether to run a pass now, and whether it includes today's counts. Never while busy.
    pub(crate) fn due(&mut self, now: u64, idle: bool) -> Option<bool> {
        if !idle || now < self.next_look {
            return None;
        }
        let day = now / 86400;
        let first = !self.started || self.pass_day != Some(day);
        if first || self.dirty {
            self.started = true;
            self.pass_day = Some(day);
            Some(self.dirty)
        } else {
            None
        }
    }
    /// The pass ran. When it made no request, the next look is a few minutes away.
    pub(crate) fn finished(&mut self, now: u64, attempted: bool, included_today: bool) {
        if included_today && attempted {
            self.dirty = false;
        }
        if !attempted && self.dirty {
            self.next_look = now.saturating_add(RETRY_LOOK_SECS);
        }
    }
}

type Done = (bool, bool, u64);
/// The app's or Sync's sender: owns the schedule and runs each pass on its own thread.
pub(crate) struct Uploader {
    schedule: Schedule,
    enabled: bool,
    env: Arc<dyn Fn() -> Option<TelemetryEnv> + Send + Sync>,
    transport: Arc<dyn Transport>,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    rx: Option<mpsc::Receiver<Done>>,
    inline: bool,
}
fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |t| t.as_secs())
}
impl Uploader {
    /// Production: only a release build with the endpoint compiled in ever sends.
    pub(crate) fn production() -> Self {
        #[cfg(not(debug_assertions))]
        let (enabled, transport): (bool, Arc<dyn Transport>) =
            (dutchman_telemetry::release_build(), Arc::new(Http));
        #[cfg(debug_assertions)]
        let (enabled, transport): (bool, Arc<dyn Transport>) = (false, Arc::new(Unavailable));
        Self {
            schedule: Schedule::default(),
            enabled,
            env: Arc::new(TelemetryEnv::current),
            transport,
            clock: Arc::new(unix_now),
            rx: None,
            inline: false,
        }
    }
    /// Injected controls, run on the calling thread.
    #[cfg(test)]
    pub(crate) fn with(
        env: impl Fn() -> Option<TelemetryEnv> + Send + Sync + 'static,
        transport: Arc<dyn Transport>,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            schedule: Schedule::default(),
            enabled: true,
            env: Arc::new(env),
            transport,
            clock: Arc::new(clock),
            rx: None,
            inline: true,
        }
    }
    pub(crate) fn batch_finished(&mut self) {
        if self.enabled {
            self.schedule.batch_finished();
        }
    }
    /// A request is in flight: no conversion may start until it ends (at most five seconds).
    pub(crate) fn uploading(&self) -> bool {
        self.rx.is_some()
    }
    /// Called every frame (app) or second (Sync) with whether all work is idle.
    pub(crate) fn poll(&mut self, idle: bool, updates_allowed: bool) {
        if !self.enabled {
            return;
        }
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok((attempted, included, at)) => {
                    self.schedule.finished(at, attempted, included);
                    self.rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => self.rx = None,
            }
        }
        let now = (self.clock)();
        let Some(include_today) = (updates_allowed && idle)
            .then(|| self.schedule.due(now, idle))
            .flatten()
        else {
            return;
        };
        let (env, transport) = (self.env.clone(), self.transport.clone());
        let run = move || -> Done {
            let Some(env) = env() else {
                return (false, include_today, now);
            };
            let attempts = pass(&env, transport.as_ref(), now, true, include_today);
            (!attempts.is_empty(), include_today, now)
        };
        let (tx, rx) = mpsc::channel();
        if self.inline {
            let _ = tx.send(run());
        } else {
            std::thread::spawn(move || {
                let _ = tx.send(run());
            });
        }
        self.rx = Some(rx);
        if self.inline {
            self.poll(idle, updates_allowed);
        }
    }
}
#[cfg(debug_assertions)]
struct Unavailable;
#[cfg(debug_assertions)]
impl Transport for Unavailable {
    fn post(&self, _body: &str) -> Result<(), String> {
        Err("Source builds never send usage statistics.".into())
    }
}

/// Whether the reader's own update switches let statistics go out.
pub(crate) fn updates_allowed(automatic: bool) -> bool {
    automatic && std::env::var("DUTCHMAN_UPDATE_CHECK").as_deref() != Ok("0")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use dutchman_telemetry::{Consent, Conversion, EntryPoint, Outcome};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        bodies: Mutex<Vec<String>>,
        fail: Mutex<bool>,
    }
    impl Transport for Fake {
        fn post(&self, body: &str) -> Result<(), String> {
            if *self.fail.lock().unwrap() {
                return Err("timed out after 5 seconds".into());
            }
            self.bodies.lock().unwrap().push(body.into());
            Ok(())
        }
    }
    const DAY: u64 = 20000;
    fn env(dir: &std::path::Path, today: u64) -> TelemetryEnv {
        TelemetryEnv {
            enabled_build: true,
            config: dir.join("config"),
            policy: dir.join("policy.json"),
            do_not_track: None,
            no_telemetry: None,
            today,
        }
    }
    fn record(env: &TelemetryEnv) {
        env.record(Conversion {
            format: "onshape",
            entry_point: EntryPoint::App,
            outcome: Outcome::Partial,
            loss_codes: vec!["dutchman/appearance.other"],
            size: Some(1 << 20),
            elapsed: Some(1000),
        })
        .unwrap();
    }
    fn consented(dir: &std::path::Path, today: u64) -> TelemetryEnv {
        let e = env(dir, today);
        e.set_consent(Consent::Accepted).unwrap();
        e
    }

    #[test]
    fn the_body_sent_is_the_json_settings_shows() {
        let dir = tempfile::tempdir().unwrap();
        let e = consented(dir.path(), DAY);
        record(&e);
        let day = dutchman_telemetry::day_string(DAY);
        let shown = dutchman_telemetry::report_json(&e.peek_report(&day).unwrap().unwrap());
        let fake = Fake::default();
        let attempts = pass(&e, &fake, DAY * 86400 + 60, true, true);
        assert_eq!(attempts, vec![Attempt { day, sent: true }]);
        assert_eq!(fake.bodies.lock().unwrap().as_slice(), [shown]);
    }

    #[test]
    fn nothing_is_recorded_or_sent_before_ok() {
        let dir = tempfile::tempdir().unwrap();
        let e = env(dir.path(), DAY);
        record(&e);
        assert!(e.pending_days().unwrap().is_empty());
        assert!(!e.config.exists());
        let fake = Fake::default();
        assert!(pass(&e, &fake, DAY * 86400, true, true).is_empty());
        assert!(fake.bodies.lock().unwrap().is_empty());
    }

    #[test]
    fn every_off_switch_stops_sending_and_deletes_pending_counts() {
        type Turn = fn(&mut TelemetryEnv);
        let turns: [Turn; 4] = [
            |e| e.do_not_track = Some("1".into()),
            |e| e.no_telemetry = Some("yes".into()),
            |e| std::fs::write(&e.policy, r#"{"UsageStatistics": 0}"#).unwrap(),
            |e| e.enabled_build = false,
        ];
        for turn in turns {
            let dir = tempfile::tempdir().unwrap();
            let mut e = consented(dir.path(), DAY);
            record(&e);
            turn(&mut e);
            let fake = Fake::default();
            assert!(pass(&e, &fake, DAY * 86400, true, true).is_empty());
            assert!(fake.bodies.lock().unwrap().is_empty());
        }
        // The reader's own update switches stop it too.
        let dir = tempfile::tempdir().unwrap();
        let e = consented(dir.path(), DAY);
        record(&e);
        let fake = Fake::default();
        assert!(pass(&e, &fake, DAY * 86400, false, true).is_empty());
        assert!(!updates_allowed(false));
        // A switch turned on deletes what was pending.
        let mut e = e;
        e.no_telemetry = Some("1".into());
        assert!(e.pending_days().unwrap().is_empty());
        e.no_telemetry = None;
        assert!(e.pending_days().unwrap().is_empty());
    }

    #[test]
    fn a_timeout_or_rejection_drops_the_attempt_and_keeps_the_counts() {
        let dir = tempfile::tempdir().unwrap();
        let e = consented(dir.path(), DAY);
        record(&e);
        let fake = Fake::default();
        *fake.fail.lock().unwrap() = true;
        let now = DAY * 86400 + 10;
        let attempts = pass(&e, &fake, now, true, true);
        assert_eq!(attempts.len(), 1);
        assert!(!attempts[0].sent);
        // No immediate retry, and the counts are still waiting.
        assert!(pass(&e, &fake, now + 1, true, true).is_empty());
        assert_eq!(e.pending_days().unwrap().len(), 1);
        *fake.fail.lock().unwrap() = false;
        assert!(pass(&e, &fake, now + 6 * 3600, true, true)[0].sent);
        assert_eq!(TIMEOUT, Duration::from_secs(5));
    }

    #[test]
    fn catch_up_sends_each_earlier_day_once_and_a_final_send_clears_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut e = consented(dir.path(), DAY - 2);
        record(&e);
        e.today = DAY - 1;
        record(&e);
        e.today = DAY;
        record(&e);
        let fake = Fake::default();
        let now = DAY * 86400 + 5;
        let attempts = pass(&e, &fake, now, true, false);
        assert_eq!(attempts.len(), 2, "two earlier days, one request each");
        assert!(attempts.iter().all(|a| a.sent));
        assert_eq!(e.pending_days().unwrap().len(), 1, "today's stays");
        assert!(pass(&e, &fake, now + 1, true, false).is_empty());
        assert_eq!(fake.bodies.lock().unwrap().len(), 2);
    }

    #[test]
    fn the_schedule_sends_after_the_first_batch_then_every_six_hours_and_never_while_busy() {
        let dir = tempfile::tempdir().unwrap();
        let e = consented(dir.path(), DAY);
        let clock = Arc::new(Mutex::new(DAY * 86400 + 100));
        let fake = Arc::new(Fake::default());
        let path = dir.path().to_owned();
        let tick = clock.clone();
        let mut up = Uploader::with(
            move || Some(env(&path, DAY)),
            fake.clone(),
            move || *tick.lock().unwrap(),
        );
        let sent = || fake.bodies.lock().unwrap().len();
        let at = |s: u64| *clock.lock().unwrap() = DAY * 86400 + s;
        // Start: nothing to catch up, nothing recorded.
        up.poll(true, true);
        assert_eq!(sent(), 0);
        // The first finished batch, but a conversion is still running: not yet.
        record(&e);
        up.batch_finished();
        up.poll(false, true);
        assert_eq!(sent(), 0);
        assert!(!up.uploading());
        // Idle: sent right away.
        at(200);
        up.poll(true, true);
        assert_eq!(sent(), 1);
        // A second batch an hour later waits for six hours, with no extra timer.
        at(3800);
        record(&e);
        up.batch_finished();
        for s in [3800, 4200, 20000] {
            at(s);
            up.poll(true, true);
        }
        assert_eq!(sent(), 1);
        at(200 + 6 * 3600);
        up.poll(true, true);
        assert_eq!(sent(), 2);
        // Nothing new, nothing sent.
        at(200 + 13 * 3600);
        up.poll(true, true);
        assert_eq!(sent(), 2);
        // Updates switched off: a finished batch does not send.
        record(&e);
        up.batch_finished();
        at(200 + 20 * 3600);
        up.poll(true, false);
        assert_eq!(sent(), 2);
        // Each send posted a growing, cumulative report of the same day.
        let bodies = fake.bodies.lock().unwrap();
        assert!(bodies[0].contains(r#""conversions": 1"#));
        assert!(bodies[1].contains(r#""conversions": 2"#));
    }

    #[test]
    fn the_next_start_catches_up_a_finished_day_once() {
        let dir = tempfile::tempdir().unwrap();
        let e = consented(dir.path(), DAY);
        record(&e);
        let clock = (DAY + 1) * 86400 + 30;
        let fake = Arc::new(Fake::default());
        let path = dir.path().to_owned();
        let mut up = Uploader::with(
            move || Some(env(&path, clock / 86400)),
            fake.clone(),
            move || clock,
        );
        up.poll(true, true);
        assert_eq!(fake.bodies.lock().unwrap().len(), 1);
        assert!(env(dir.path(), DAY + 1).pending_days().unwrap().is_empty());
        // The same day again: nothing more.
        up.poll(true, true);
        assert_eq!(fake.bodies.lock().unwrap().len(), 1);
    }

    #[test]
    fn schedule_waits_and_retries_a_refused_look_after_five_minutes() {
        let mut s = Schedule::default();
        assert_eq!(s.due(1000, false), None);
        assert_eq!(s.due(1000, true), Some(false));
        assert_eq!(s.due(1001, true), None);
        s.batch_finished();
        assert_eq!(s.due(1002, true), Some(true));
        s.finished(1002, false, true);
        assert!(s.dirty, "refused: the batch is not forgotten");
        assert_eq!(s.due(1100, true), None);
        assert_eq!(s.due(1002 + 300, true), Some(true));
        s.finished(1302, true, true);
        assert_eq!(s.due(1303, true), None);
        // A new UTC day gets a catch-up look.
        assert_eq!(s.due(86400 + 5, true), Some(false));
    }
}
