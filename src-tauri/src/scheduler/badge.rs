//! The number on the iPhone app icon: today's and overdue open tasks (`views::today_count`).
//!
//! The number is set now and a badge-only notification is scheduled for each of the next
//! midnights, so it is right after midnight without the app running. The pure part
//! ([`notifications`]) is tested everywhere; what touches the OS is iOS only and checked by hand.
//!
//! Ids of the badge notifications start with [`ID_PREFIX`]. The reminder notifications use the
//! integer ids of `notification_id`, so the reminder code never cancels these, and the Swift side
//! removes only ids with this prefix.

use chrono::NaiveDate;
use tauri_plugin_powertodo_ios::BadgeAt;

use super::local_timestamp;

/// Today and the next 7 midnights.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
const DAYS: u32 = 8;
const ID_PREFIX: &str = "badge-";

/// How many reminders may be scheduled when the OS keeps `total` pending notifications: the
/// badge takes one request per following midnight (`DAYS - 1`) while it is on.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub fn reminder_limit(total: usize, badge_on: bool) -> usize {
    if badge_on {
        total.saturating_sub(DAYS as usize - 1)
    } else {
        total
    }
}

/// The badge-only notifications for `plan[1..]`: each at local midnight of its day. A midnight
/// that does not exist (a DST gap) is left out.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
fn notifications(plan: &[(NaiveDate, u32)]) -> Vec<BadgeAt> {
    plan.iter()
        .skip(1)
        .filter_map(|(day, count)| {
            let timestamp = local_timestamp(day.and_hms_opt(0, 0, 0)?)?;
            Some(BadgeAt {
                id: format!("{ID_PREFIX}{day}"),
                timestamp,
                count: *count,
            })
        })
        .collect()
}

#[cfg(target_os = "ios")]
pub use ios::{reset, update};

#[cfg(target_os = "ios")]
mod ios {
    use std::sync::Mutex;

    use chrono::{Local, NaiveDate};
    use tauri::{AppHandle, Manager};
    use tauri_plugin_notification::{NotificationExt, PermissionState};
    use tauri_plugin_powertodo_ios::PowerToDoIosExt;

    use super::{DAYS, notifications};
    use crate::commands::AppState;
    use crate::domain::views::badge_plan;

    /// What the OS was last told (`Some(vec![])` for "off"), so an unchanged plan costs nothing.
    static LAST: Mutex<Option<Vec<(NaiveDate, u32)>>> = Mutex::new(None);

    /// Forgets what the OS was told, so the next [`update`] sends it again (back from the
    /// background: a permission may have been given in iOS Settings meanwhile).
    pub fn reset() {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// Brings the icon number and the scheduled midnights in line with the tasks and this device's
    /// setting; with the setting off, clears both. While on and the notification permission has
    /// not been asked yet, asks. Does nothing when the plan is what the OS already has.
    pub fn update(app: &AppHandle) {
        let state = app.state::<AppState>();
        // Asked outside `LAST` (the prompt waits for the user), and only once a data folder is open: before that
        // there is nothing to count, and the prompt would appear on the setup screens.
        if state.icon_badge() && state.reminder_inputs().is_some() {
            let notification = app.notification();
            if matches!(
                notification.permission_state(),
                Ok(PermissionState::Prompt | PermissionState::PromptWithRationale)
            ) {
                let _ = notification.request_permission();
            }
        }
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        // Read under `LAST`: a `set_icon_badge(false)` in between cannot be undone by this call.
        // The tasks are read under `LAST` too, so an older read cannot overwrite a newer plan.
        let Some((tasks, _, _)) = state.reminder_inputs() else {
            return;
        };
        let plan = if state.icon_badge() {
            badge_plan(&tasks, Local::now().date_naive(), DAYS)
        } else {
            Vec::new()
        };
        if last.as_ref() == Some(&plan) {
            return;
        }
        let ios = app.powertodo_ios();
        let now_count = plan.first().map_or(0, |(_, c)| *c);
        let applied = ios
            .set_badge(now_count)
            .and_then(|()| ios.schedule_badges(&notifications(&plan)));
        match applied {
            Ok(()) => *last = Some(plan),
            Err(e) => eprintln!("could not update the icon badge: {e}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn badge_leaves_room_for_its_midnights() {
        assert_eq!(reminder_limit(64, true), 57);
        assert_eq!(reminder_limit(64, false), 64);
        assert_eq!(reminder_limit(3, true), 0);
    }

    #[test]
    fn notifications_skip_today_and_use_badge_ids() {
        let plan = vec![
            (d("2026-12-14"), 2),
            (d("2026-12-15"), 3),
            (d("2026-12-16"), 0),
        ];
        let items = notifications(&plan);
        assert_eq!(
            items.iter().map(|i| (i.id.as_str(), i.count)).collect::<Vec<_>>(),
            vec![("badge-2026-12-15", 3), ("badge-2026-12-16", 0)]
        );
        assert!(items[0].timestamp < items[1].timestamp);
        assert_eq!(items[1].timestamp - items[0].timestamp, 86_400);
        assert!(notifications(&[]).is_empty());
        assert!(notifications(&plan[..1]).is_empty());
    }
}
