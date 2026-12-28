//! Whether this is a moment to put something on the screen.

use windows::Win32::UI::Shell::{QUNS_ACCEPTS_NOTIFICATIONS, SHQueryUserNotificationState};

/// False during a full-screen game or video, a presentation, or while the PC is locked. A popup
/// over an exclusive full-screen game could knock it out of full screen, so alerts wait.
pub fn accepts_now() -> bool {
    // When Windows does not say, it is.
    !unsafe { SHQueryUserNotificationState() }.is_ok_and(|state| state != QUNS_ACCEPTS_NOTIFICATIONS)
}
