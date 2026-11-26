//! System audio on macOS: a Core Audio tap on what every app plays, whichever output it plays
//! through, read from a private aggregate device made for it.
//!
//! The tap is global rather than on one output. A tap on the default output records nothing
//! once a call moves to another one, and a Bluetooth headset is both a microphone and an
//! output, which cpal's own loopback won't tap at all: it opens the headset's microphone instead.

use std::ffi::CStr;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Result, bail};
use objc2::AnyThread;
use objc2_core_audio::{
    AudioHardwareCreateAggregateDevice, AudioHardwareCreateProcessTap, AudioHardwareDestroyAggregateDevice,
    AudioHardwareDestroyProcessTap, AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress,
    CATapDescription, CATapMuteBehavior, kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey, kAudioAggregateDeviceUIDKey,
    kAudioHardwarePropertyTranslatePIDToProcessObject, kAudioObjectPropertyElementMain,
    kAudioObjectPropertyScopeGlobal, kAudioObjectSystemObject, kAudioObjectUnknown, kAudioSubTapDriftCompensationKey,
    kAudioSubTapUIDKey,
};
use objc2_core_foundation::{CFArray, CFBoolean, CFDictionary, CFString, CFType};
use objc2_foundation::{NSArray, NSNumber, NSString};

/// Each tap this process makes gets its own aggregate device.
static MADE: AtomicU32 = AtomicU32::new(0);

/// A tap on everything the system plays, but Runola, and the aggregate device it is read from.
/// Both are taken down when this is dropped.
pub(super) struct SystemTap {
    tap: AudioObjectID,
    aggregate: AudioObjectID,
    uid: String,
}

impl SystemTap {
    pub(super) fn new() -> Result<Self> {
        let uid =
            format!("com.zain.runola.system-audio.{}.{}", std::process::id(), MADE.fetch_add(1, Ordering::Relaxed));
        // Runola playing an earlier meeting back is not part of this one.
        let own = own_process_object().map(NSNumber::new_u32);
        let excluded = NSArray::from_retained_slice(own.as_slice());
        let description = unsafe {
            let description =
                CATapDescription::initStereoGlobalTapButExcludeProcesses(CATapDescription::alloc(), &excluded);
            description.setName(&NSString::from_str("Runola system audio"));
            description.setPrivate(true);
            // Recorded, and still heard.
            description.setMuteBehavior(CATapMuteBehavior::Unmuted);
            description
        };
        let mut tap = kAudioObjectUnknown;
        check(unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut tap) }, "making a tap on system audio")?;
        let tap_uid = CFString::from_str(&unsafe { description.UUID().UUIDString() }.to_string());

        let yes: &CFType = CFBoolean::new(true);
        let sub_tap = CFDictionary::<CFString, CFType>::from_slices(
            &[&key(kAudioSubTapUIDKey), &key(kAudioSubTapDriftCompensationKey)],
            &[&tap_uid, yes],
        );
        let taps = CFArray::from_retained_objects(&[sub_tap]);
        let (name, aggregate_uid) = (CFString::from_static_str("Runola system audio"), CFString::from_str(&uid));
        let properties = CFDictionary::<CFString, CFType>::from_slices(
            &[
                &key(kAudioAggregateDeviceNameKey),
                &key(kAudioAggregateDeviceUIDKey),
                &key(kAudioAggregateDeviceIsPrivateKey),
                &key(kAudioAggregateDeviceTapAutoStartKey),
                &key(kAudioAggregateDeviceTapListKey),
            ],
            &[&name, &aggregate_uid, yes, yes, &taps],
        );
        let mut aggregate = kAudioObjectUnknown;
        let made = unsafe { AudioHardwareCreateAggregateDevice(properties.as_opaque(), NonNull::from(&mut aggregate)) };
        if let Err(e) = check(made, "making a device to read system audio from") {
            unsafe { AudioHardwareDestroyProcessTap(tap) };
            return Err(e);
        }
        Ok(SystemTap { tap, aggregate, uid })
    }

    /// The aggregate device's unique id, which is cpal's id for it.
    pub(super) fn uid(&self) -> &str {
        &self.uid
    }
}

impl Drop for SystemTap {
    fn drop(&mut self) {
        let device = unsafe { AudioHardwareDestroyAggregateDevice(self.aggregate) };
        let tap = unsafe { AudioHardwareDestroyProcessTap(self.tap) };
        // Both go with the process anyway; a failure here only matters for a long-running one.
        if let Err(e) = check(device, "taking down the system audio device").and(check(tap, "taking down the tap")) {
            log::warn!("{e:#}");
        }
    }
}

fn key(name: &CStr) -> objc2_core_foundation::CFRetained<CFString> {
    CFString::from_str(name.to_str().expect("Core Audio's keys are ASCII"))
}

/// Core Audio's object for this process, once it has used audio at all.
fn own_process_object() -> Option<AudioObjectID> {
    let pid = std::process::id() as i32;
    let address = AudioObjectPropertyAddress {
        mSelector: kAudioHardwarePropertyTranslatePIDToProcessObject,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut object = kAudioObjectUnknown;
    let mut size = size_of::<AudioObjectID>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(
            kAudioObjectSystemObject as AudioObjectID,
            NonNull::from(&address),
            size_of::<i32>() as u32,
            (&raw const pid).cast(),
            NonNull::from(&mut size),
            NonNull::from(&mut object).cast(),
        )
    };
    (status == 0 && object != kAudioObjectUnknown).then_some(object)
}

fn check(status: i32, doing: &str) -> Result<()> {
    if status != 0 {
        bail!("{doing} failed ({})", four_cc(status));
    }
    Ok(())
}

/// Core Audio's errors are mostly four letters packed into a number.
fn four_cc(status: i32) -> String {
    let bytes = status.to_be_bytes();
    if bytes.iter().all(|b| b.is_ascii_graphic() || *b == b' ') {
        format!("'{}'", String::from_utf8_lossy(&bytes))
    } else {
        status.to_string()
    }
}
