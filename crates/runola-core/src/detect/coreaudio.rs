//! Asks Core Audio which processes are recording from an input (macOS 14 and later).
//!
//! Core Audio has no event for "a process started recording" that names the process, so
//! this looks once a second, which is plenty next to the few seconds a call takes to settle.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::NonNull;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID, AudioObjectPropertyAddress,
    kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectSystemObject, kAudioProcessPropertyIsRunningInput, kAudioProcessPropertyPID,
};

use super::{MicEvent, MicUser, OWN_APP_NAME};

const EVERY: Duration = Duration::from_secs(1);

pub(super) struct Handle {
    quit: Sender<()>,
    thread: JoinHandle<()>,
}

impl Handle {
    pub(super) fn stop(self) {
        let _ = self.quit.send(());
        let _ = self.thread.join();
    }
}

pub(super) fn watch(mut on_event: Box<dyn FnMut(MicEvent) + Send>) -> Result<Handle> {
    // Before macOS 14 there is no process list, and nothing to watch.
    recording_pids().context("listing the processes Core Audio knows")?;
    let (quit, quit_rx) = mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("runola-detect".into())
        .spawn(move || {
            let mut open: HashMap<u32, MicUser> = HashMap::new();
            loop {
                let now = recording_pids().unwrap_or_else(|e| {
                    // Core Audio restarting, say. Counting nothing as recording lets a call
                    // that was open end, rather than keeping it open for good.
                    log::warn!("call detection: {e:#}");
                    Vec::new()
                });
                open.retain(|pid, user| {
                    let still = now.contains(pid);
                    if !still {
                        on_event(MicEvent::Closed(user.clone()));
                    }
                    still
                });
                for pid in now {
                    if let Entry::Vacant(slot) = open.entry(pid)
                        && let Some(app) = app_of(pid as i32).filter(|app| app != OWN_APP_NAME)
                    {
                        on_event(MicEvent::Opened(slot.insert(MicUser { id: pid, app }).clone()));
                    }
                }
                match quit_rx.recv_timeout(EVERY) {
                    Err(RecvTimeoutError::Timeout) => {}
                    _ => return,
                }
            }
        })
        .context("starting the detection thread")?;
    Ok(Handle { quit, thread })
}

/// Every other process recording from an input right now.
fn recording_pids() -> Result<Vec<u32>> {
    let own = std::process::id();
    let mut found = Vec::new();
    for object in process_objects()? {
        // A process can go away between the list and these questions; skip it then.
        let Ok(running) = property::<u32>(object, kAudioProcessPropertyIsRunningInput) else { continue };
        let Ok(pid) = property::<i32>(object, kAudioProcessPropertyPID) else { continue };
        if running == 0 || pid <= 0 || pid as u32 == own {
            continue;
        }
        found.push(pid as u32);
    }
    Ok(found)
}

fn address(selector: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn process_objects() -> Result<Vec<AudioObjectID>> {
    let system = kAudioObjectSystemObject as AudioObjectID;
    let mut addr = address(kAudioHardwarePropertyProcessObjectList);
    let mut bytes = 0u32;
    // SAFETY: the address and size point at locals that outlive the call.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(system, NonNull::from(&mut addr), 0, std::ptr::null(), NonNull::from(&mut bytes))
    };
    if status != 0 {
        bail!("Core Audio said {status}");
    }
    let mut objects = vec![0 as AudioObjectID; bytes as usize / size_of::<AudioObjectID>()];
    if objects.is_empty() {
        return Ok(objects);
    }
    // SAFETY: `objects` holds `bytes` bytes, and Core Audio writes no more than that.
    let status = unsafe {
        AudioObjectGetPropertyData(
            system,
            NonNull::from(&mut addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut bytes),
            NonNull::from(objects.as_mut_slice()).cast::<c_void>(),
        )
    };
    if status != 0 {
        bail!("Core Audio said {status}");
    }
    objects.truncate(bytes as usize / size_of::<AudioObjectID>());
    Ok(objects)
}

/// A fixed-size property, such as a flag or a process id.
fn property<T: Copy + Default>(object: AudioObjectID, selector: u32) -> Result<T> {
    let mut addr = address(selector);
    let mut value = T::default();
    let mut bytes = size_of::<T>() as u32;
    // SAFETY: `value` is `bytes` bytes long and only plain integers are asked for.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&mut addr),
            0,
            std::ptr::null(),
            NonNull::from(&mut bytes),
            NonNull::from(&mut value).cast::<c_void>(),
        )
    };
    if status != 0 || bytes as usize != size_of::<T>() {
        bail!("Core Audio said {status}");
    }
    Ok(value)
}

/// The app a process belongs to, from where its program lives.
fn app_of(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: the buffer is as long as we say it is.
    let len = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
    if len <= 0 {
        return None;
    }
    buf.truncate(len as usize);
    Some(super::app_from_path(&String::from_utf8_lossy(&buf)))
}
