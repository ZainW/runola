//! Noticing that a meeting has probably started: another app opened the
//! microphone. PipeWire tells us on Linux; Core Audio does on macOS 14 and later.

use std::time::{Duration, Instant};

use anyhow::Result;

/// The name Runola's own streams carry, so it never detects itself.
pub const OWN_APP_NAME: &str = "Runola";

/// An app holding a microphone stream open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MicUser {
    /// Unique while the stream lives.
    pub id: u32,
    /// The app's name as it reports it, such as `Firefox` or `ZOOM VoiceEngine`.
    pub app: String,
}

impl MicUser {
    /// Whether this app is one people hold meetings in. Dictation tools,
    /// visualizers and recorders also open the microphone and are not.
    pub fn is_meeting_app(&self) -> bool {
        const MEETING_APPS: &[&str] = &[
            // Browsers, where Meet, Teams and most others run.
            "firefox",
            "librewolf",
            "zen",
            "chrom",
            "brave",
            "vivaldi",
            "edge",
            "opera",
            "helium",
            "epiphany",
            "safari",
            // Native clients.
            "zoom",
            "teams",
            "slack",
            "discord",
            "vesktop",
            "webcord",
            "webex",
            "skype",
            "signal",
            "telegram",
            "whatsapp",
            "element",
            "jitsi",
            "mumble",
            "facetime",
            "tuple",
            "around",
            "huddle",
            // FaceTime calls record from this macOS service, not the app.
            "avconferenced",
        ];
        // Names too short to look for inside other words.
        const WHOLE_WORDS: &[&str] = &["arc", "dia", "comet", "orion"];
        let app = self.app.to_lowercase();
        MEETING_APPS.iter().any(|known| app.contains(known))
            || app.split(|c: char| !c.is_alphanumeric()).any(|word| WHOLE_WORDS.contains(&word))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicEvent {
    Opened(MicUser),
    Closed(MicUser),
}

/// Watches which apps hold the microphone. Events arrive on a background
/// thread until the watcher is stopped or dropped.
pub struct Watcher(Option<platform::Handle>);

impl Watcher {
    pub fn start(on_event: impl FnMut(MicEvent) + Send + 'static) -> Result<Self> {
        Ok(Self(Some(platform::watch(Box::new(on_event))?)))
    }

    pub fn stop(mut self) {
        if let Some(handle) = self.0.take() {
            handle.stop();
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        if let Some(handle) = self.0.take() {
            handle.stop();
        }
    }
}

/// Decides when microphone use amounts to a meeting worth offering to record.
///
/// Browsers open the microphone for a moment to check permissions or show a
/// preview, so a stream has to stay open for a while before it counts.
#[derive(Debug)]
pub struct MeetingDetector {
    settle: Duration,
    open: Vec<(MicUser, Instant, bool)>,
}

impl Default for MeetingDetector {
    fn default() -> Self {
        Self::new(Duration::from_secs(4))
    }
}

impl MeetingDetector {
    pub fn new(settle: Duration) -> Self {
        Self { settle, open: Vec::new() }
    }

    pub fn handle(&mut self, event: MicEvent, now: Instant) {
        match event {
            MicEvent::Opened(user) if user.is_meeting_app() => self.open.push((user, now, false)),
            MicEvent::Opened(_) => {}
            MicEvent::Closed(user) => self.open.retain(|(open, _, _)| open.id != user.id),
        }
    }

    /// Call periodically. Returns a meeting app once its stream has stayed open
    /// long enough. One call can hold several streams, such as FaceTime and the
    /// service it records through, so it is reported only while none was before.
    pub fn poll(&mut self, now: Instant) -> Option<MicUser> {
        let settle = self.settle;
        let reported = self.open.iter().any(|(_, _, told)| *told);
        let ready = self.open.iter_mut().find(|(_, since, told)| !*told && now.duration_since(*since) >= settle)?;
        ready.2 = true;
        (!reported).then(|| ready.0.clone())
    }

    /// Whether any meeting app still holds the microphone, which is the cue
    /// to offer stopping a recording when it turns false.
    pub fn in_meeting(&self) -> bool {
        !self.open.is_empty()
    }
}

#[cfg(target_os = "linux")]
#[path = "detect/pipewire.rs"]
mod platform;

#[cfg(target_os = "macos")]
#[path = "detect/coreaudio.rs"]
mod platform;

/// The app a program belongs to, from where it lives on macOS. Browsers record from helper
/// processes deep inside their bundles, so the outermost `.app` names the app people know.
/// Safari records from WebKit's own service, outside any app.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn app_from_path(path: &str) -> String {
    if let Some(app) = path.split('/').find_map(|part| part.strip_suffix(".app")) {
        return app.to_string();
    }
    if path.contains("/WebKit.framework/") {
        return "Safari".to_string();
    }
    path.rsplit('/').next().unwrap_or(path).to_string()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
mod platform {
    use super::*;

    pub(super) struct Handle;

    impl Handle {
        pub(super) fn stop(self) {}
    }

    pub(super) fn watch(_on_event: Box<dyn FnMut(MicEvent) + Send>) -> Result<Handle> {
        anyhow::bail!("meeting detection is only implemented on Linux and macOS so far")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(id: u32, app: &str) -> MicUser {
        MicUser { id, app: app.into() }
    }

    #[test]
    fn meeting_apps_are_recognised_by_name() {
        for app in [
            "Firefox",
            "Chromium input",
            "Google Chrome input",
            "ZOOM VoiceEngine",
            "Slack",
            "WEBRTC VoiceEngine in Brave",
            "Google Chrome",
            "Arc",
            "Safari",
            "zoom.us",
            "Microsoft Teams",
            "avconferenced",
        ] {
            assert!(user(1, app).is_meeting_app(), "{app}");
        }
        for app in ["hex", "cava", "OBS Studio", "PipeWire ALSA [arecord]", "Archive Utility", "Voice Memos", "sox"] {
            assert!(!user(1, app).is_meeting_app(), "{app}");
        }
    }

    #[test]
    fn mac_programs_are_named_after_their_app() {
        let chrome = "/Applications/Google Chrome.app/Contents/Frameworks/Google Chrome Framework.framework/Versions/131.0/Helpers/Google Chrome Helper.app/Contents/MacOS/Google Chrome Helper";
        assert_eq!(app_from_path(chrome), "Google Chrome");
        assert_eq!(app_from_path("/Applications/zoom.us.app/Contents/MacOS/zoom.us"), "zoom.us");
        let webkit = "/System/Library/Frameworks/WebKit.framework/Versions/A/XPCServices/com.apple.WebKit.GPU.xpc/Contents/MacOS/com.apple.WebKit.GPU";
        assert_eq!(app_from_path(webkit), "Safari");
        assert_eq!(app_from_path("/usr/libexec/avconferenced"), "avconferenced");
    }

    #[test]
    fn a_meeting_is_reported_once_after_it_settles() {
        let t0 = Instant::now();
        let mut detector = MeetingDetector::new(Duration::from_secs(4));
        detector.handle(MicEvent::Opened(user(7, "Firefox")), t0);
        assert_eq!(detector.poll(t0 + Duration::from_secs(1)), None);
        assert_eq!(detector.poll(t0 + Duration::from_secs(4)), Some(user(7, "Firefox")));
        assert_eq!(detector.poll(t0 + Duration::from_secs(9)), None, "not reported twice");
        assert!(detector.in_meeting());

        detector.handle(MicEvent::Closed(user(7, "Firefox")), t0 + Duration::from_secs(60));
        assert!(!detector.in_meeting());
    }

    #[test]
    fn a_second_stream_during_a_call_is_the_same_call() {
        let t0 = Instant::now();
        let mut detector = MeetingDetector::new(Duration::from_secs(4));
        detector.handle(MicEvent::Opened(user(1, "FaceTime")), t0);
        assert_eq!(detector.poll(t0 + Duration::from_secs(4)), Some(user(1, "FaceTime")));
        detector.handle(MicEvent::Opened(user(2, "avconferenced")), t0 + Duration::from_secs(5));
        assert_eq!(detector.poll(t0 + Duration::from_secs(10)), None);

        // Once it ends, the next call is offered again.
        detector.handle(MicEvent::Closed(user(1, "FaceTime")), t0 + Duration::from_secs(60));
        detector.handle(MicEvent::Closed(user(2, "avconferenced")), t0 + Duration::from_secs(60));
        detector.handle(MicEvent::Opened(user(3, "Google Chrome")), t0 + Duration::from_secs(70));
        assert_eq!(detector.poll(t0 + Duration::from_secs(75)), Some(user(3, "Google Chrome")));
    }

    #[test]
    fn a_brief_permission_check_is_ignored() {
        let t0 = Instant::now();
        let mut detector = MeetingDetector::new(Duration::from_secs(4));
        detector.handle(MicEvent::Opened(user(3, "Chromium input")), t0);
        detector.handle(MicEvent::Closed(user(3, "Chromium input")), t0 + Duration::from_secs(1));
        assert_eq!(detector.poll(t0 + Duration::from_secs(10)), None);
    }

    #[test]
    fn dictation_and_other_tools_never_count() {
        let t0 = Instant::now();
        let mut detector = MeetingDetector::default();
        detector.handle(MicEvent::Opened(user(5, "hex")), t0);
        assert_eq!(detector.poll(t0 + Duration::from_secs(60)), None);
        assert!(!detector.in_meeting());
    }
}
