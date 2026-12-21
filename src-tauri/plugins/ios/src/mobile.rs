//! iOS: the Swift plugin `PowerToDoIosPlugin` (`ios/Sources`).

use serde::{Deserialize, Serialize};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::plugin::{PluginApi, PluginHandle};
use tauri::{AppHandle, Runtime};

use crate::{BadgeAt, Error, HealthStatus, PathInfo, Result};

tauri::ios_plugin_binding!(init_plugin_powertodo_ios);

pub struct PowerToDoIos<R: Runtime>(PluginHandle<R>);

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    api: PluginApi<R, C>,
) -> Result<PowerToDoIos<R>> {
    let handle = api
        .register_ios_plugin(init_plugin_powertodo_ios)
        .map_err(|e| Error::Failed(e.to_string()))?;
    Ok(PowerToDoIos(handle))
}

impl<R: Runtime> PowerToDoIos<R> {
    /// Calls `handler` for every report of the path monitor. The first report after this call
    /// is the current state; the caller decides what counts as a change (`path_changed`).
    pub fn on_path_change(&self, handler: impl Fn(PathInfo) + Send + Sync + 'static) -> Result<()> {
        #[derive(Serialize)]
        struct RegisterListener {
            event: &'static str,
            handler: Channel,
        }
        let channel = Channel::new(move |body| {
            if let InvokeResponseBody::Json(payload) = body
                && let Ok(info) = serde_json::from_str::<PathInfo>(&payload)
            {
                handler(info);
            }
            Ok(())
        });
        let failed = |e: tauri::plugin::mobile::PluginInvokeError| Error::Failed(e.to_string());
        self.0
            .run_mobile_plugin::<()>(
                "registerListener",
                RegisterListener {
                    event: "pathChanged",
                    handler: channel,
                },
            )
            .map_err(failed)?;
        // Started after the listener exists, so the first report is not lost.
        self.0
            .run_mobile_plugin::<()>("startPathMonitor", ())
            .map_err(failed)
    }

    /// Shows the file at `path` in the system preview (Quick Look). Returns once the preview is asked for
    /// (a preview already up is left as it is). Blocks on the main thread's answer: call it off the main thread.
    pub fn preview_file(&self, path: &str) -> Result<()> {
        #[derive(Serialize)]
        struct Args<'a> {
            path: &'a str,
        }
        self.0
            .run_mobile_plugin::<()>("previewFile", Args { path })
            .map_err(|e| Error::Failed(e.to_string()))
    }

    /// Opens `url` in the system login sheet and returns the URL it ended on (starting with
    /// `callback_scheme`). Blocks until the sheet closes: call it off the main thread. The user
    /// closing the sheet is `Err(Error::Cancelled)`.
    pub fn authenticate(&self, url: &str, callback_scheme: &str) -> Result<String> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Args<'a> {
            url: &'a str,
            callback_scheme: &'a str,
        }
        #[derive(Deserialize)]
        struct Reply {
            url: String,
        }
        use tauri::plugin::mobile::PluginInvokeError;
        match self.0.run_mobile_plugin::<Reply>(
            "authenticate",
            Args {
                url,
                callback_scheme,
            },
        ) {
            Ok(r) => Ok(r.url),
            Err(PluginInvokeError::InvokeRejected(e)) if e.code.as_deref() == Some("cancelled") => {
                Err(Error::Cancelled)
            }
            Err(e) => Err(Error::Failed(e.to_string())),
        }
    }

    /// Sets the number on the app icon (0 hides it).
    pub fn set_badge(&self, count: u32) -> Result<()> {
        #[derive(Serialize)]
        struct Args {
            count: u32,
        }
        self.0
            .run_mobile_plugin::<()>("setBadge", Args { count })
            .map_err(|e| Error::Failed(e.to_string()))
    }

    /// Replaces the badge-only notifications (ids starting with `badge-`) with `items`. Other
    /// scheduled notifications are left alone.
    pub fn schedule_badges(&self, items: &[BadgeAt]) -> Result<()> {
        #[derive(Serialize)]
        struct Args<'a> {
            items: &'a [BadgeAt],
        }
        self.0
            .run_mobile_plugin::<()>("scheduleBadges", Args { items })
            .map_err(|e| Error::Failed(e.to_string()))
    }

    /// Whether HealthKit would show the permission sheet. Blocking: call it off the main thread.
    pub fn health_status(&self) -> Result<HealthStatus> {
        #[derive(Deserialize)]
        struct Reply {
            status: HealthStatus,
        }
        self.0
            .run_mobile_plugin::<Reply>("healthStatus", ())
            .map(|r| r.status)
            .map_err(|e| Error::Failed(e.to_string()))
    }

    /// Asks for reading every type. Returns when HealthKit answers (which may take minutes when no
    /// sheet appears). Blocking: call it off the main thread.
    pub fn health_request(&self) -> Result<()> {
        self.0
            .run_mobile_plugin::<()>("healthRequest", ())
            .map_err(|e| Error::Failed(e.to_string()))
    }

    /// The last `days` days as daily summaries plus the raw sleep intervals (JSON as
    /// `HealthReader.Reading` writes it; the app types it). Blocking: call it off the main thread.
    pub fn health_read(&self, days: u32) -> Result<serde_json::Value> {
        #[derive(Serialize)]
        struct Args {
            days: u32,
        }
        self.0
            .run_mobile_plugin::<serde_json::Value>("healthRead", Args { days })
            .map_err(|e| Error::Failed(e.to_string()))
    }

    /// Tells HealthKit that the background deliveries waiting on a read are handled (the read
    /// ended, failed or was skipped). Without it they end after 25 s.
    pub fn health_read_done(&self) -> Result<()> {
        self.0
            .run_mobile_plugin::<()>("healthReadDone", ())
            .map_err(|e| Error::Failed(e.to_string()))
    }

    /// Calls `handler` whenever HealthKit reports new samples of a watched type (also once right
    /// after starting, and when the app is woken in the background).
    pub fn on_health_change(&self, handler: impl Fn() + Send + Sync + 'static) -> Result<()> {
        #[derive(Serialize)]
        struct RegisterListener {
            event: &'static str,
            handler: Channel,
        }
        let channel = Channel::new(move |_| {
            handler();
            Ok(())
        });
        let failed = |e: tauri::plugin::mobile::PluginInvokeError| Error::Failed(e.to_string());
        self.0
            .run_mobile_plugin::<()>(
                "registerListener",
                RegisterListener {
                    event: "healthChanged",
                    handler: channel,
                },
            )
            .map_err(failed)?;
        self.0
            .run_mobile_plugin::<()>("startHealthObserver", ())
            .map_err(failed)
    }
}
