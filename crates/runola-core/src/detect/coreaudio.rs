//! Hears from Core Audio when a process starts or stops recording from an input.
//!
//! Core Audio keeps an object for each process using audio. A listener on the list of them
//! hears processes come and go, and one on each process hears it start and stop recording.
//! Either way the whole list is read again, which is cheap, and compared with what was open.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchRetained, DispatchTime};
use objc2_core_audio::{
    AudioObjectAddPropertyListenerBlock, AudioObjectGetPropertyData, AudioObjectGetPropertyDataSize, AudioObjectID,
    AudioObjectPropertyAddress, AudioObjectPropertyListenerBlock, AudioObjectRemovePropertyListenerBlock,
    kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectSystemObject, kAudioProcessPropertyIsRunningInput, kAudioProcessPropertyPID,
};

use super::{MicEvent, MicUser, OWN_APP_NAME};

/// How soon to ask again when Core Audio doesn't answer.
const RETRY: Duration = Duration::from_secs(1);

const SYSTEM: AudioObjectID = kAudioObjectSystemObject as AudioObjectID;

type Listener = RcBlock<dyn Fn(u32, NonNull<AudioObjectPropertyAddress>)>;

struct Watching {
    on_event: Box<dyn FnMut(MicEvent) + Send>,
    /// Who is recording, by process id.
    open: HashMap<u32, MicUser>,
    /// The process objects whose recording the listener hears.
    heard: HashSet<AudioObjectID>,
    /// `None` once stopped.
    listener: Option<Listener>,
    /// Core Audio failed to answer, and will be asked again shortly.
    retrying: bool,
}

// SAFETY: a block's reference count is atomic, and this one only holds a weak reference to
// the `Watching` it sits in, behind the same mutex. Everything else in it is `Send`.
unsafe impl Send for Watching {}

pub(super) struct Handle {
    /// Every change is handled here, one at a time.
    queue: DispatchRetained<DispatchQueue>,
    watching: Arc<Mutex<Watching>>,
}

impl Handle {
    pub(super) fn stop(self) {
        // Out of the lock first: a change being handled may be waiting on it.
        let (listener, heard) = {
            let mut watching = lock(&self.watching);
            (watching.listener.take(), std::mem::take(&mut watching.heard))
        };
        if let Some(listener) = listener {
            let listener = RcBlock::as_ptr(&listener);
            unlisten(SYSTEM, kAudioHardwarePropertyProcessObjectList, &self.queue, listener);
            for object in heard {
                unlisten(object, kAudioProcessPropertyIsRunningInput, &self.queue, listener);
            }
        }
        // Let a change already on its way finish before going.
        self.queue.exec_sync(|| {});
    }
}

pub(super) fn watch(on_event: Box<dyn FnMut(MicEvent) + Send>) -> Result<Handle> {
    process_objects().context("listing the processes Core Audio knows")?;
    let queue = DispatchQueue::new("com.zain.runola.detect", None);
    let watching = Arc::new(Mutex::new(Watching {
        on_event,
        open: HashMap::new(),
        heard: HashSet::new(),
        listener: None,
        retrying: false,
    }));
    let listener: Listener = {
        let (watching, queue) = (Arc::downgrade(&watching), queue.clone());
        RcBlock::new(move |_changed: u32, _addresses: NonNull<AudioObjectPropertyAddress>| {
            if let Some(watching) = watching.upgrade() {
                refresh(&watching, &queue);
            }
        })
    };
    listen(SYSTEM, kAudioHardwarePropertyProcessObjectList, &queue, RcBlock::as_ptr(&listener))
        .context("listening for processes using audio")?;
    lock(&watching).listener = Some(listener);
    // Whoever is recording already, found on the queue like every later change.
    let (first, on) = (watching.clone(), queue.clone());
    queue.exec_async(move || refresh(&first, &on));
    Ok(Handle { queue, watching })
}

fn lock(watching: &Mutex<Watching>) -> MutexGuard<'_, Watching> {
    watching.lock().unwrap_or_else(|e| e.into_inner())
}

/// Reads who is recording, listens to any process not heard yet, and reports what changed.
fn refresh(shared: &Arc<Mutex<Watching>>, queue: &DispatchRetained<DispatchQueue>) {
    let mut watching = lock(shared);
    let Some(listener) = watching.listener.as_ref().map(RcBlock::as_ptr) else { return };
    let now = match process_objects() {
        Ok(objects) => {
            watching.heard.retain(|&object| {
                let alive = objects.contains(&object);
                if !alive {
                    unlisten(object, kAudioProcessPropertyIsRunningInput, queue, listener);
                }
                alive
            });
            for &object in &objects {
                if !watching.heard.contains(&object)
                    && listen(object, kAudioProcessPropertyIsRunningInput, queue, listener).is_ok()
                {
                    watching.heard.insert(object);
                }
            }
            // Read after listening, so a start in between is heard one way or the other.
            recording_pids(&objects)
        }
        Err(e) => {
            // Core Audio restarting, say. Nothing may tell us when it is back, so ask again
            // in a moment rather than guess who is recording meanwhile.
            log::warn!("call detection: {e:#}");
            if !watching.retrying {
                watching.retrying = true;
                let (again, on) = (shared.clone(), queue.clone());
                let when = DispatchTime::try_from(RETRY).unwrap_or(DispatchTime::NOW);
                let _ = queue.after(when, move || {
                    lock(&again).retrying = false;
                    refresh(&again, &on);
                });
            }
            return;
        }
    };
    let Watching { on_event, open, .. } = &mut *watching;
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
}

fn listen(
    object: AudioObjectID,
    selector: u32,
    queue: &DispatchQueue,
    listener: AudioObjectPropertyListenerBlock,
) -> Result<()> {
    let mut addr = address(selector);
    // SAFETY: the block stays alive until it is removed, in `Handle::stop`.
    let status =
        unsafe { AudioObjectAddPropertyListenerBlock(object, NonNull::from(&mut addr), Some(queue), listener) };
    if status != 0 {
        bail!("Core Audio said {status}");
    }
    Ok(())
}

fn unlisten(object: AudioObjectID, selector: u32, queue: &DispatchQueue, listener: AudioObjectPropertyListenerBlock) {
    let mut addr = address(selector);
    // SAFETY: the same block and queue it was added with. A process already gone says no.
    let _ = unsafe { AudioObjectRemovePropertyListenerBlock(object, NonNull::from(&mut addr), Some(queue), listener) };
}

/// Every other process among `objects` recording from an input right now.
fn recording_pids(objects: &[AudioObjectID]) -> Vec<u32> {
    let own = std::process::id();
    let mut found = Vec::new();
    for &object in objects {
        // A process can go away between the list and these questions; skip it then.
        let Ok(running) = property::<u32>(object, kAudioProcessPropertyIsRunningInput) else { continue };
        let Ok(pid) = property::<i32>(object, kAudioProcessPropertyPID) else { continue };
        if running == 0 || pid <= 0 || pid as u32 == own {
            continue;
        }
        found.push(pid as u32);
    }
    found
}

fn address(selector: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        mSelector: selector,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    }
}

fn process_objects() -> Result<Vec<AudioObjectID>> {
    let mut addr = address(kAudioHardwarePropertyProcessObjectList);
    let mut bytes = 0u32;
    // SAFETY: the address and size point at locals that outlive the call.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(SYSTEM, NonNull::from(&mut addr), 0, std::ptr::null(), NonNull::from(&mut bytes))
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
            SYSTEM,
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
