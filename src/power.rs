//! Whether the machine runs on its battery or saves power, so the
//! animated backdrop moves less then. As in Gentle Shell, only the machine's own
//! battery counts, never a wireless mouse's.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use eframe::egui;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Power {
    /// On mains, or not known.
    #[default]
    Plugged,
    Battery,
    /// Windows' battery saver, or the low-power profile on Linux.
    Saving,
}

/// How long a reading counts.
pub const POLL: Duration = Duration::from_secs(20);

/// The last power state read. It is read off the UI thread: some batteries
/// take their time to answer.
#[derive(Default)]
pub struct Watch {
    state: Arc<AtomicU8>,
    /// egui's time at the last reading.
    asked: Option<f64>,
}

impl Watch {
    /// The state as last read, read again in the background when that is
    /// [`POLL`] old at egui's time `now`; a change repaints.
    pub fn now(&mut self, ctx: &egui::Context, now: f64) -> Power {
        // Not under test: a test must not depend on the machine's battery.
        if !cfg!(test) && self.asked.is_none_or(|at| now - at >= POLL.as_secs_f64()) {
            self.asked = Some(now);
            let (state, ctx) = (self.state.clone(), ctx.clone());
            std::thread::spawn(move || {
                let read = current() as u8;
                if state.swap(read, Ordering::Relaxed) != read {
                    ctx.request_repaint();
                }
            });
        }
        let last = self.state.load(Ordering::Relaxed);
        [Power::Battery, Power::Saving].into_iter().find(|p| *p as u8 == last).unwrap_or_default()
    }

    /// Sets the state as if it had been read.
    #[cfg(test)]
    pub fn set(&mut self, power: Power) {
        self.state.store(power as u8, Ordering::Relaxed);
    }
}

#[cfg(windows)]
fn current() -> Power {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    // SAFETY: an all-zero SYSTEM_POWER_STATUS is valid.
    let mut status: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: `status` is valid and writable for the call.
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return Power::Plugged;
    }
    match (status.SystemStatusFlag, status.ACLineStatus) {
        (1, _) => Power::Saving,
        (_, 0) => Power::Battery,
        _ => Power::Plugged,
    }
}

#[cfg(not(windows))]
fn current() -> Power {
    read_from(std::path::Path::new("/sys/firmware/acpi/platform_profile"), std::path::Path::new("/sys/class/power_supply"))
}

/// The state Linux tells in the file `profile` and the folder `supplies`: a
/// low-power profile saves power; the machine's battery discharging with no
/// mains online is running on it. Without them (other systems), plugged.
#[cfg(not(windows))]
fn read_from(profile: &std::path::Path, supplies: &std::path::Path) -> Power {
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).map(|text| text.trim().to_owned()).unwrap_or_default();
    if read(profile.to_owned()) == "low-power" {
        return Power::Saving;
    }
    let (mut mains, mut discharging) = (false, false);
    for supply in std::fs::read_dir(supplies).into_iter().flatten().flatten() {
        let file = |name: &str| read(supply.path().join(name));
        if file("type") == "Battery" {
            discharging |= file("scope") != "Device" && file("status") == "Discharging";
        } else {
            mains |= file("online") == "1";
        }
    }
    if discharging && !mains { Power::Battery } else { Power::Plugged }
}

#[cfg(all(test, not(windows)))]
mod tests {
    use super::*;

    #[test]
    fn only_the_machines_own_battery_without_mains_is_running_on_battery() {
        let dir = crate::fs::ops::tests::fresh_fixture("power-supplies");
        let profile = dir.join("profile");
        let supplies = dir.join("supplies");
        let supply = |name: &str, files: &[(&str, &str)]| {
            std::fs::create_dir_all(supplies.join(name)).unwrap();
            for (file, text) in files {
                std::fs::write(supplies.join(name).join(file), format!("{text}\n")).unwrap();
            }
        };
        assert_eq!(read_from(&profile, &supplies), Power::Plugged, "nothing to read");
        supply("mouse", &[("type", "Battery"), ("scope", "Device"), ("status", "Discharging")]);
        assert_eq!(read_from(&profile, &supplies), Power::Plugged, "a wireless mouse");
        supply("BAT0", &[("type", "Battery"), ("status", "Discharging")]);
        assert_eq!(read_from(&profile, &supplies), Power::Battery);
        supply("AC", &[("type", "Mains"), ("online", "1")]);
        assert_eq!(read_from(&profile, &supplies), Power::Plugged, "mains online");
        supply("AC", &[("online", "0")]);
        assert_eq!(read_from(&profile, &supplies), Power::Battery);
        std::fs::write(&profile, "low-power\n").unwrap();
        assert_eq!(read_from(&profile, &supplies), Power::Saving);
        std::fs::write(&profile, "balanced\n").unwrap();
        assert_eq!(read_from(&profile, &supplies), Power::Battery);
    }
}
