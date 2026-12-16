//! Every platform but iOS: nothing to do.

use std::marker::PhantomData;

use tauri::plugin::PluginApi;
use tauri::{AppHandle, Runtime};

use crate::{BadgeAt, Error, HealthStatus, PathInfo, Result};

pub struct PowerToDoIos<R: Runtime>(PhantomData<fn() -> R>);

pub fn init<R: Runtime, C: serde::de::DeserializeOwned>(
    _app: &AppHandle<R>,
    _api: PluginApi<R, C>,
) -> Result<PowerToDoIos<R>> {
    Ok(PowerToDoIos(PhantomData))
}

impl<R: Runtime> PowerToDoIos<R> {
    /// Does nothing off iOS.
    pub fn on_path_change(
        &self,
        _handler: impl Fn(PathInfo) + Send + Sync + 'static,
    ) -> Result<()> {
        Ok(())
    }

    /// Always `Err(Error::Unsupported)` off iOS.
    pub fn preview_file(&self, _path: &str) -> Result<()> {
        Err(Error::Unsupported)
    }

    /// Always `Err(Error::Unsupported)` off iOS.
    pub fn authenticate(&self, _url: &str, _callback_scheme: &str) -> Result<String> {
        Err(Error::Unsupported)
    }

    /// Always `Err(Error::Unsupported)` off iOS.
    pub fn set_badge(&self, _count: u32) -> Result<()> {
        Err(Error::Unsupported)
    }

    /// Always `Err(Error::Unsupported)` off iOS.
    pub fn schedule_badges(&self, _items: &[BadgeAt]) -> Result<()> {
        Err(Error::Unsupported)
    }

    /// Always `Err(Error::Unsupported)` off iOS.
    pub fn health_status(&self) -> Result<HealthStatus> {
        Err(Error::Unsupported)
    }

    /// Always `Err(Error::Unsupported)` off iOS.
    pub fn health_request(&self) -> Result<()> {
        Err(Error::Unsupported)
    }

    /// Always `Err(Error::Unsupported)` off iOS.
    pub fn health_read(&self, _days: u32) -> Result<serde_json::Value> {
        Err(Error::Unsupported)
    }

    /// Always `Err(Error::Unsupported)` off iOS.
    pub fn on_health_change(&self, _handler: impl Fn() + Send + Sync + 'static) -> Result<()> {
        Err(Error::Unsupported)
    }

    /// Always `Err(Error::Unsupported)` off iOS.
    pub fn health_read_done(&self) -> Result<()> {
        Err(Error::Unsupported)
    }
}
