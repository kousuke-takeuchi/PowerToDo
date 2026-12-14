//! Google Calendar import (spec 2026-11-27): accounts, which calendar a project shows, and the events.
//! Read-only. The accounts and the last fetch are per device (`calendar.json`); the refresh token of each account is in
//! the OS keychain (service `app.powertodo.gcal`, account = the e-mail address), never in a file.
//! A login is also shared through the common workbook (a `Googleカレンダー:<e-mail>` row of the 設定 sheet), so a
//! second device needs no login of its own: see `find_token`. Tokens issued by the iOS client are usable everywhere,
//! tokens issued by the desktop client only on desktops (`usable_on`).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};

#[cfg(not(target_os = "ios"))]
use super::sync::guarded_opener;
use super::sync::{Secrets, blocking, oauth_error, production_oauth, revoke_unused};
use super::{AppState, mutate, with_store};
use crate::calendar::file::{CalendarFile, is_fresh};
use crate::calendar::http::{CalError, CalendarApi};
use crate::calendar::{CalEvent, CalendarInfo};
use crate::error::{AppError, AppResult};
use crate::store::calendar_link::CalendarLink;
use crate::store::common_book::SharedCalendarLogin;
use crate::sync::oauth::{CALENDAR_SCOPE, GoogleOAuth, ISSUING_CLIENT, OAuthError, TokenSource};

/// Service name of the calendar accounts' refresh tokens.
pub const CALENDAR_SERVICE: &str = "app.powertodo.gcal";
/// Service of the marker that says which OAuth client (`ios` or `desktop`) issued the token of an account. Without a
/// marker the token is this device's own (`ISSUING_CLIENT`).
const CLIENT_SERVICE: &str = "app.powertodo.gcal.client";

const NOT_GRANTED: &str = "カレンダーの読み取りが許可されませんでした。もう一度ログインし、カレンダーの閲覧にチェックを入れてください";
const NO_ADDRESS: &str =
    "Google のアカウントのメールアドレスを読めませんでした。もう一度ログインしてください";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// One writer of `calendar.json` at a time (read, change, write).
static FILE_LOCK: Mutex<()> = Mutex::new(());
/// The token source of each account: kept so an access token is reused until it expires.
static SOURCES: Mutex<Option<HashMap<String, Arc<TokenSource>>>> = Mutex::new(None);

fn source_for(account: &str) -> Option<Arc<TokenSource>> {
    lock(&SOURCES)
        .as_ref()
        .and_then(|m| m.get(account).cloned())
}

fn put_source(account: &str, source: Arc<TokenSource>) {
    lock(&SOURCES)
        .get_or_insert_with(HashMap::new)
        .insert(account.to_string(), source);
}

fn drop_source(account: &str) {
    if let Some(m) = lock(&SOURCES).as_mut() {
        m.remove(account);
    }
}

/// Updates the device file under the lock.
fn update_file<R>(
    app_data_dir: &std::path::Path,
    f: impl FnOnce(&mut CalendarFile) -> R,
) -> AppResult<R> {
    let _guard = lock_file();
    let mut file = CalendarFile::load(app_data_dir);
    let out = f(&mut file);
    file.save(app_data_dir)?;
    Ok(out)
}

fn lock_file() -> MutexGuard<'static, ()> {
    lock(&FILE_LOCK)
}

/// Whether a shared login issued by `client` can be refreshed on a device that is (`is_ios`) or is not an iPhone: the
/// desktop client has a secret that is not in the iOS app.
fn usable_on(client: &str, is_ios: bool) -> bool {
    match client {
        "ios" => true,
        "desktop" => !is_ios,
        _ => false,
    }
}

/// `usable_on` for this device, and this build has the OAuth client to refresh such a token (an iOS build without the
/// plist cannot, nor a desktop build without `google-oauth.json`).
fn usable_on_this_device(client: &str) -> bool {
    usable_on(client, cfg!(target_os = "ios")) && GoogleOAuth::for_client(client).is_some()
}

#[derive(Debug, PartialEq, Eq)]
enum TokenPick {
    Own,
    Row,
    None,
}

/// Which login to use: the keychain's `(token, marker client)` or the usable shared row. A token copied from another
/// device's row (its marker is not this device's client) gives way to a row that holds a different token: the row is
/// the newer login. A token this device obtained itself is kept.
fn pick_token(own: Option<(&str, &str)>, row: Option<&SharedCalendarLogin>) -> TokenPick {
    match (own, row) {
        (None, None) => TokenPick::None,
        (None, Some(_)) => TokenPick::Row,
        (Some(_), None) => TokenPick::Own,
        (Some((token, client)), Some(r)) => {
            if client != ISSUING_CLIENT && r.token != token {
                TokenPick::Row
            } else {
                TokenPick::Own
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    /// The account's login no longer works: its projects say 「ログインが必要です」.
    NeedsLogin,
    /// Any other failure, shown as it is.
    Shown(String),
}

fn classify_failure(e: &CalError) -> Failure {
    match e {
        CalError::Auth => Failure::NeedsLogin,
        other => Failure::Shown(other.to_string()),
    }
}

/// The login a successful sign-in on this device shares.
fn new_shared_login(token: &str, scope: &str) -> SharedCalendarLogin {
    SharedCalendarLogin {
        client: ISSUING_CLIENT.to_string(),
        token: token.to_string(),
        scope: scope.to_string(),
        saved_at: Utc::now().to_rfc3339(),
    }
}

/// Keeps a login in the keychain (token, and which client issued it). May block: call from `blocking`.
fn store_login_secret(secrets: &Secrets, email: &str, login: &SharedCalendarLogin) {
    secrets.set(CALENDAR_SERVICE, email, &login.token);
    secrets.set(CLIENT_SERVICE, email, &login.client);
}

/// The refresh token of `account` and the client that issued it (see `pick_token`). A shared row is used only when
/// `usable(client)` says this device and build can refresh it; it is copied into the keychain, so the next start does
/// not need the row. May block.
fn find_token(
    secrets: &Secrets,
    account: &str,
    shared: Option<SharedCalendarLogin>,
    usable: impl Fn(&str) -> bool,
) -> Option<(String, String)> {
    let row = shared.filter(|r| usable(&r.client));
    let own = secrets.get(CALENDAR_SERVICE, account).map(|token| {
        let client = secrets
            .get(CLIENT_SERVICE, account)
            .unwrap_or_else(|| ISSUING_CLIENT.to_string());
        (token, client)
    });
    match pick_token(
        own.as_ref().map(|(t, c)| (t.as_str(), c.as_str())),
        row.as_ref(),
    ) {
        TokenPick::Own => own,
        TokenPick::Row => {
            let row = row?;
            store_login_secret(secrets, account, &row);
            Some((row.token, row.client))
        }
        TokenPick::None => None,
    }
}

/// Which (token, client) pairs Google is to be told to forget: the keychain's, and the shared row's too when this
/// device can use its client and it holds another token (other devices read that row, so it must stop working).
fn tokens_to_revoke(
    own: Option<(String, String)>,
    row: Option<SharedCalendarLogin>,
    usable: impl Fn(&str) -> bool,
) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = own.into_iter().collect();
    if let Some(r) = row.filter(|r| usable(&r.client)) {
        if !out.iter().any(|(t, _)| *t == r.token) {
            out.push((r.token, r.client));
        }
    }
    out
}

/// Takes the login of `account` out of the keychain and returns what Google is to be told to forget (token, client):
/// the keychain's and, when this device can use it, the shared row's (see `tokens_to_revoke`). May block.
fn forget_login(
    secrets: &Secrets,
    account: &str,
    shared: Option<SharedCalendarLogin>,
) -> Vec<(String, String)> {
    let own = secrets.get_fresh(CALENDAR_SERVICE, account).map(|t| {
        let client = secrets
            .get_fresh(CLIENT_SERVICE, account)
            .unwrap_or_else(|| ISSUING_CLIENT.to_string());
        (t, client)
    });
    let _ = secrets.delete(CALENDAR_SERVICE, account);
    let _ = secrets.delete(CLIENT_SERVICE, account);
    tokens_to_revoke(own, shared, usable_on_this_device)
}

/// The accounts of this device's file, then the shared logins `usable` accepts (each once).
fn accounts_with_shared(
    mut own: Vec<String>,
    shared: &[(String, SharedCalendarLogin)],
    usable: impl Fn(&str) -> bool,
) -> Vec<String> {
    for (email, login) in shared {
        if usable(&login.client) && !own.contains(email) {
            own.push(email.clone());
        }
    }
    own
}

fn shared_logins(state: &AppState) -> Vec<(String, SharedCalendarLogin)> {
    with_store(state, |s| Ok(s.shared_calendar_logins())).unwrap_or_default()
}

fn all_accounts(state: &AppState) -> Vec<String> {
    accounts_with_shared(
        CalendarFile::load(state.app_data_dir()).accounts,
        &shared_logins(state),
        usable_on_this_device,
    )
}

/// The token source of a logged-in account, or `None` when this device has no token for it.
async fn token_source(app: &AppHandle, account: &str) -> AppResult<Option<Arc<TokenSource>>> {
    if let Some(s) = source_for(account) {
        return Ok(Some(s));
    }
    let state = app.state::<AppState>();
    let secrets = state.sync_rt.secrets();
    let shared = shared_logins(state.inner())
        .into_iter()
        .find(|(e, _)| e == account)
        .map(|(_, l)| l);
    let a = account.to_string();
    let found = blocking(move || find_token(&secrets, &a, shared, usable_on_this_device)).await?;
    let Some((token, client)) = found else {
        return Ok(None);
    };
    let oauth = if client == ISSUING_CLIENT {
        production_oauth()?
    } else {
        // Another kind of client: this build may not have it (no plist): then the account is not usable here.
        match GoogleOAuth::for_client(&client) {
            Some(Ok(o)) => o,
            // A client this build cannot build: this account is not usable here, the others still are.
            _ => return Ok(None),
        }
    }
    .with_scope(CALENDAR_SCOPE);
    // A rejection (`invalid_grant`) drops this source (`calendar_events`), so the next fetch reads the keychain and the
    // shared row again; the row itself is left alone, because the device that issued it may log in again.
    let source = Arc::new(TokenSource::new(oauth, token));
    put_source(account, Arc::clone(&source));
    Ok(Some(source))
}

fn api_error(e: CalError) -> AppError {
    match e {
        CalError::Offline(message) => AppError::Io { message },
        other => AppError::Invalid {
            message: other.to_string(),
        },
    }
}

fn to_local(d: DateTime<FixedOffset>) -> NaiveDateTime {
    d.with_timezone(&Local).naive_local()
}

/// `00:00` of `day` in this device's time zone, as RFC 3339 (what Google's `timeMin` / `timeMax` take).
fn midnight(day: NaiveDate) -> String {
    let t = day.and_hms_opt(0, 0, 0).unwrap_or_default();
    Local
        .from_local_datetime(&t)
        .earliest()
        .map(|d| d.to_rfc3339())
        .unwrap_or_else(|| Utc.from_utc_datetime(&t).to_rfc3339())
}

// ---- accounts ----

#[tauri::command]
pub async fn calendar_accounts(state: State<'_, AppState>) -> AppResult<Vec<String>> {
    Ok(all_accounts(state.inner()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarLoginDto {
    /// `done`, `cancelled` or `denied`. The last two are not failures.
    pub outcome: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

/// 「アカウントを追加」: the Google login for the calendar scope. It shares the one login place with the Drive login
/// (`google_login_cancel` cancels it too). The account is kept only when the user granted calendar reading.
#[tauri::command]
pub async fn calendar_login(app: AppHandle) -> AppResult<CalendarLoginDto> {
    let oauth = production_oauth()?.with_scope(CALENDAR_SCOPE);
    let state = app.state::<AppState>();
    let Some(slot) = state.sync_rt.begin_login() else {
        return Err(AppError::Invalid {
            message: "ログインの途中です。開いたブラウザで続けるか、「キャンセル」を押してください"
                .into(),
        });
    };
    let cancel = Arc::clone(&slot.cancel);
    #[cfg(target_os = "ios")]
    let result = {
        let redirect = crate::sync::oauth::ios_client_id()
            .and_then(crate::sync::oauth::ios_redirect_uri)
            .ok_or_else(|| AppError::Invalid {
                message: "このビルドでは Google にログインできません".into(),
            })?;
        let scheme = redirect.split(':').next().unwrap_or_default().to_string();
        let sheet_app = app.clone();
        oauth
            .login_with_redirect(
                &redirect,
                move |url| super::sync::present_login_sheet(sheet_app, url, scheme),
                async move { cancel.notified().await },
            )
            .await
    };
    #[cfg(not(target_os = "ios"))]
    let result = {
        let failure = Arc::new(Mutex::new(None));
        let opener_app = app.clone();
        let open = guarded_opener(Arc::clone(&cancel), Arc::clone(&failure), move |url| {
            crate::platform::open_url(&opener_app, url)
                .map_err(|_| "ブラウザを開けませんでした".to_string())
        });
        let result = oauth
            .login(open, async move { cancel.notified().await })
            .await;
        if let Some(message) = lock(&failure).take() {
            drop(slot);
            return Err(AppError::Io { message });
        }
        result
    };
    drop(slot);
    let tokens = match result {
        Ok(t) => t,
        Err(OAuthError::Cancelled) => {
            return Ok(CalendarLoginDto {
                outcome: "cancelled",
                email: None,
            });
        }
        Err(OAuthError::Denied) => {
            return Ok(CalendarLoginDto {
                outcome: "denied",
                email: None,
            });
        }
        Err(e) => return Err(oauth_error(e)),
    };
    if !tokens.grants_calendar() {
        revoke_unused(&oauth, &tokens.refresh_token).await;
        return Err(AppError::Invalid {
            message: NOT_GRANTED.into(),
        });
    }
    let Some(email) = tokens.email.clone() else {
        revoke_unused(&oauth, &tokens.refresh_token).await;
        return Err(AppError::Invalid {
            message: NO_ADDRESS.into(),
        });
    };
    let secrets = state.sync_rt.secrets();
    let login = new_shared_login(
        &tokens.refresh_token,
        tokens.scope.as_deref().unwrap_or_default(),
    );
    let (a, l) = (email.clone(), login.clone());
    blocking(move || store_login_secret(&secrets, &a, &l)).await?;
    put_source(
        &email,
        Arc::new(TokenSource::new(
            oauth.clone(),
            tokens.refresh_token.clone(),
        )),
    );
    let e = email.clone();
    update_file(state.app_data_dir(), move |f| f.add_account(&e))?;
    // Share the login with the other devices through the common workbook. Without an open data folder there is
    // nowhere to share it; the login still works on this device.
    let _ = mutate(&app, state.inner(), &[], true, |s| {
        s.set_shared_calendar_login(&email, &login);
        Ok(())
    });
    Ok(CalendarLoginDto {
        outcome: "done",
        email: Some(email),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarLogoutDto {
    /// Google was told to forget the login (false: offline; the token is gone from this device all the same).
    pub revoked: bool,
}

/// 「ログアウト」 of one calendar account: Google forgets the login, the token leaves the keychain, the account and its
/// fetched events leave this device. A project that used it keeps its setting and shows 「ログインが必要です」.
#[tauri::command]
pub async fn calendar_logout(email: String, app: AppHandle) -> AppResult<CalendarLogoutDto> {
    let state = app.state::<AppState>();
    let secrets = state.sync_rt.secrets();
    let shared = shared_logins(state.inner())
        .into_iter()
        .find(|(e, _)| *e == email)
        .map(|(_, l)| l);
    let a = email.clone();
    let gone = blocking(move || forget_login(&secrets, &a, shared)).await?;
    let mut revoked = true;
    for (token, client) in &gone {
        let ok = match GoogleOAuth::for_client(client) {
            Some(Ok(oauth)) => oauth.revoke(token).await.is_ok(),
            _ => false,
        };
        revoked &= ok;
    }
    drop_source(&email);
    let e = email.clone();
    update_file(state.app_data_dir(), move |f| f.remove_account(&e))?;
    let _ = mutate(&app, state.inner(), &[], true, |s| {
        s.remove_shared_calendar_login(&email);
        Ok(())
    });
    Ok(CalendarLogoutDto { revoked })
}

/// The calendars an account can read (the chooser of a project).
#[tauri::command]
pub async fn calendar_calendars(email: String, app: AppHandle) -> AppResult<Vec<CalendarInfo>> {
    let Some(source) = token_source(&app, &email).await? else {
        return Err(AppError::Invalid {
            message: "このアカウントにはこの端末でログインしていません".into(),
        });
    };
    CalendarApi::production()
        .map_err(api_error)?
        .calendars(&source)
        .await
        .map_err(api_error)
}

// ---- projects ----

#[tauri::command]
pub async fn calendar_links(
    state: State<'_, AppState>,
) -> AppResult<BTreeMap<String, Vec<CalendarLink>>> {
    with_store(state.inner(), |s| Ok(s.calendar_links()))
}

/// Chooses the calendars a project shows (several, of several accounts); an empty list takes them all off.
#[tauri::command]
pub async fn calendar_set_links(
    project: String,
    links: Vec<CalendarLink>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<()> {
    mutate(&app, state.inner(), &[], true, |s| {
        s.set_calendar_links(&project, &links)
    })
}

// ---- events ----

/// An event with the calendar it comes from (its color and name), for the rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacedEvent {
    #[serde(flatten)]
    pub event: CalEvent,
    pub color: String,
    pub calendar: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectEvents {
    /// The events of all the project's calendars, by date, then all-day first, then by start time.
    pub events: Vec<PlacedEvent>,
    /// This device is not logged in to the account of one of the calendars: the project says 「ログインが必要です」.
    pub needs_login: bool,
    /// Why the last fetch of a calendar failed (the events shown are the earlier ones, or none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The events of `[from, to]` (`YYYY-MM-DD`) of every project that has calendars. A calendar fetched less than five
/// minutes ago is not fetched again unless `force`; an account that fails fails only its own calendars.
#[tauri::command]
pub async fn calendar_events(
    from: String,
    to: String,
    force: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<BTreeMap<String, ProjectEvents>> {
    let parse = |s: &str| {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| AppError::Invalid {
            message: format!("日付が正しくありません: {s}"),
        })
    };
    let (from, to) = (parse(&from)?, parse(&to)?);
    let links = with_store(state.inner(), |s| Ok(s.calendar_links()))?;
    let dir = state.app_data_dir().to_path_buf();
    let mut file = CalendarFile::load(&dir);
    let accounts = all_accounts(state.inner());
    let now = Utc::now().timestamp();
    let api = CalendarApi::production().map_err(api_error)?;
    // One fetch per (account, calendar), however many projects share it.
    let mut errors: BTreeMap<(String, String), String> = BTreeMap::new();
    // Accounts whose login does not work (no usable token here, or Google rejected it): asked once per fetch.
    let mut needs_login_accounts: std::collections::BTreeSet<String> = Default::default();
    let mut fetched: Vec<(String, String)> = Vec::new();
    for link in links.values().flatten() {
        let key = (link.account.clone(), link.calendar_id.clone());
        if errors.contains_key(&key)
            || needs_login_accounts.contains(&link.account)
            || !accounts.contains(&link.account)
        {
            continue;
        }
        if !force && is_fresh(file.get(&link.account, &link.calendar_id, from, to), now) {
            continue;
        }
        let Some(source) = token_source(&app, &link.account).await? else {
            needs_login_accounts.insert(link.account.clone());
            continue;
        };
        match api
            .events(
                &source,
                &link.calendar_id,
                &midnight(from),
                &midnight(to + chrono::Duration::days(1)),
                to_local,
            )
            .await
        {
            Ok(events) => {
                file.put(&link.account, &link.calendar_id, from, to, now, events);
                fetched.push(key.clone());
            }
            Err(e) => match classify_failure(&e) {
                Failure::NeedsLogin => {
                    drop_source(&link.account);
                    needs_login_accounts.insert(link.account.clone());
                }
                Failure::Shown(text) => {
                    errors.insert(key, text);
                }
            },
        }
    }
    if !fetched.is_empty() {
        // Only the cache changed here: merge it into the file as it is now (a login may have changed the accounts meanwhile).
        let cache = file.cache.clone();
        update_file(&dir, move |f| {
            f.merge_fetched(
                &CalendarFile {
                    cache,
                    ..Default::default()
                },
                &fetched,
            )
        })?;
    }
    let mut out = BTreeMap::new();
    for (project, project_links) in links {
        let mut events = Vec::new();
        let mut needs_login = false;
        let mut failures: Vec<String> = Vec::new();
        for link in &project_links {
            if !accounts.contains(&link.account) || needs_login_accounts.contains(&link.account) {
                needs_login = true;
            }
            if let Some(e) = file.get(&link.account, &link.calendar_id, from, to) {
                events.extend(e.events.iter().cloned().map(|event| PlacedEvent {
                    event,
                    color: link.color.clone(),
                    calendar: link.name.clone(),
                }));
            }
            if let Some(msg) = errors.get(&(link.account.clone(), link.calendar_id.clone()))
                && !failures.contains(msg)
            {
                failures.push(msg.clone());
            }
        }
        events.sort_by(|a, b| {
            let key = |p: &PlacedEvent| {
                (
                    p.event.date,
                    !p.event.all_day,
                    p.event.start_time.clone(),
                    p.event.title.clone(),
                )
            };
            key(a).cmp(&key(b))
        });
        events.retain(|p| p.event.date >= from && p.event.date <= to);
        out.insert(
            project,
            ProjectEvents {
                events,
                needs_login,
                error: (!failures.is_empty()).then(|| failures.join(" / ")),
            },
        );
    }
    Ok(out)
}

/// Opens a link of an event (its page in Google Calendar, a video meeting) in the browser. Only `https` links open.
#[tauri::command]
pub async fn open_web_link(url: String, app: AppHandle) -> AppResult<()> {
    let https =
        url::Url::parse(&url).is_ok_and(|u| u.scheme() == "https" && u.host_str().is_some());
    if !https {
        return Err(AppError::Invalid {
            message: "開けないリンクです".into(),
        });
    }
    crate::platform::open_url(&app, &url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::common_book::SharedCalendarLogin;
    use crate::store::paths::Paths;
    use crate::store::project_store::ProjectStore;
    use crate::sync::secrets::MemoryStore;

    const EMAIL: &str = "user@example.com";
    const SCOPE: &str = "https://www.googleapis.com/auth/calendar.readonly";

    fn secrets() -> Secrets {
        Secrets::new(Arc::new(MemoryStore::new()))
    }

    fn open_store(dir: &std::path::Path) -> ProjectStore {
        let now = NaiveDate::from_ymd_opt(2026, 12, 14)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        ProjectStore::open(Paths::new(dir), move || now, true).unwrap()
    }

    fn row(client: &str, token: &str) -> SharedCalendarLogin {
        SharedCalendarLogin {
            client: client.into(),
            token: token.into(),
            scope: SCOPE.into(),
            saved_at: "2026-12-14T09:00:00+09:00".into(),
        }
    }

    #[test]
    fn login_writes_keychain_and_shared_row() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_store(&dir.path().join("data"));
        let secrets = secrets();
        let login = new_shared_login("fake-refresh", SCOPE);
        assert_eq!(login.client, ISSUING_CLIENT);
        store_login_secret(&secrets, EMAIL, &login);
        store.set_shared_calendar_login(EMAIL, &login);
        assert_eq!(
            secrets.get(CALENDAR_SERVICE, EMAIL).as_deref(),
            Some("fake-refresh")
        );
        assert_eq!(
            store.shared_calendar_logins(),
            vec![(EMAIL.to_string(), login)]
        );
        assert!(store.common_dirty(), "the common workbook is to be saved");
    }

    fn any(_: &str) -> bool {
        true
    }

    #[test]
    fn token_source_falls_back_to_shared_row_and_copies_to_keychain() {
        let secrets = secrets();
        let found = find_token(&secrets, EMAIL, Some(row("ios", "fake-shared")), any);
        assert_eq!(found, Some(("fake-shared".to_string(), "ios".to_string())));
        assert_eq!(
            secrets.get(CALENDAR_SERVICE, EMAIL).as_deref(),
            Some("fake-shared")
        );
        // The next lookup needs no row, and still knows which client issued the token.
        assert_eq!(
            find_token(&secrets, EMAIL, None, any),
            Some(("fake-shared".to_string(), "ios".to_string()))
        );
    }

    #[test]
    fn a_device_own_keychain_token_wins_over_the_shared_row() {
        let secrets = secrets();
        secrets.set(CALENDAR_SERVICE, EMAIL, "fake-own");
        let found = find_token(&secrets, EMAIL, Some(row("ios", "fake-shared")), any);
        assert_eq!(
            found,
            Some(("fake-own".to_string(), ISSUING_CLIENT.to_string()))
        );
    }

    #[test]
    fn a_stale_copied_token_is_replaced_by_the_newer_shared_row() {
        let other = if ISSUING_CLIENT == "ios" {
            "desktop"
        } else {
            "ios"
        };
        // Pure choice.
        assert_eq!(
            pick_token(Some(("old", other)), Some(&row(other, "new"))),
            TokenPick::Row
        );
        assert_eq!(
            pick_token(Some(("same", other)), Some(&row(other, "same"))),
            TokenPick::Own
        );
        assert_eq!(
            pick_token(Some(("own", ISSUING_CLIENT)), Some(&row(other, "new"))),
            TokenPick::Own
        );
        assert_eq!(pick_token(Some(("old", other)), None), TokenPick::Own);
        assert_eq!(pick_token(None, Some(&row(other, "new"))), TokenPick::Row);
        assert_eq!(pick_token(None, None), TokenPick::None);
        // Through the keychain: the copy and the marker are overwritten.
        let secrets = secrets();
        secrets.set(CALENDAR_SERVICE, EMAIL, "fake-old");
        secrets.set(CLIENT_SERVICE, EMAIL, other);
        let found = find_token(&secrets, EMAIL, Some(row("ios", "fake-new")), any);
        assert_eq!(found, Some(("fake-new".to_string(), "ios".to_string())));
        assert_eq!(
            secrets.get(CALENDAR_SERVICE, EMAIL).as_deref(),
            Some("fake-new")
        );
        assert_eq!(secrets.get(CLIENT_SERVICE, EMAIL).as_deref(), Some("ios"));
    }

    #[test]
    fn rows_this_build_cannot_use_are_neither_copied_nor_listed() {
        let secrets = secrets();
        let no_ios = |c: &str| c != "ios";
        assert_eq!(
            find_token(&secrets, EMAIL, Some(row("ios", "fake")), no_ios),
            None
        );
        assert!(secrets.get(CALENDAR_SERVICE, EMAIL).is_none());
        let shared = vec![("a@example.com".to_string(), row("ios", "t"))];
        assert!(accounts_with_shared(vec![], &shared, no_ios).is_empty());
    }

    #[test]
    fn ios_ignores_desktop_issued_rows() {
        assert!(usable_on("ios", true));
        assert!(usable_on("ios", false));
        assert!(usable_on("desktop", false));
        assert!(!usable_on("desktop", true));
        assert!(!usable_on("something-else", false));
        let secrets = secrets();
        assert_eq!(
            find_token(
                &secrets,
                EMAIL,
                Some(row("desktop", "fake")),
                |c| usable_on(c, true)
            ),
            None
        );
        assert!(secrets.get(CALENDAR_SERVICE, EMAIL).is_none());
    }

    #[test]
    fn a_rejected_login_asks_for_a_login_and_other_failures_keep_their_text() {
        assert_eq!(classify_failure(&CalError::Auth), Failure::NeedsLogin);
        assert_eq!(
            classify_failure(&CalError::Offline("つながりません".into())),
            Failure::Shown("つながりません".into())
        );
        assert_eq!(
            classify_failure(&CalError::Other("x".into())),
            Failure::Shown("x".into())
        );
    }

    #[test]
    fn logout_removes_shared_row() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = open_store(&dir.path().join("data"));
        let secrets = secrets();
        let login = new_shared_login("fake-refresh", SCOPE);
        store_login_secret(&secrets, EMAIL, &login);
        store.set_shared_calendar_login(EMAIL, &login);
        store.set_shared_calendar_login("other@example.com", &row("ios", "fake-other"));
        let shared = store
            .shared_calendar_logins()
            .into_iter()
            .next()
            .map(|(_, l)| l);
        let gone = forget_login(&secrets, EMAIL, shared);
        store.remove_shared_calendar_login(EMAIL);
        assert_eq!(
            gone,
            vec![("fake-refresh".to_string(), ISSUING_CLIENT.to_string())]
        );
        assert!(secrets.get_fresh(CALENDAR_SERVICE, EMAIL).is_none());
        let left: Vec<String> = store
            .shared_calendar_logins()
            .into_iter()
            .map(|(e, _)| e)
            .collect();
        assert_eq!(left, ["other@example.com"]);
    }

    #[test]
    fn calendar_accounts_include_usable_shared_rows_once() {
        let shared = vec![
            ("a@example.com".to_string(), row("ios", "t")),
            ("b@example.com".to_string(), row("desktop", "t")),
            ("c@example.com".to_string(), row("ios", "t")),
        ];
        let own = vec!["c@example.com".to_string()];
        assert_eq!(
            accounts_with_shared(own.clone(), &shared, |c| usable_on(c, true)),
            ["c@example.com", "a@example.com"]
        );
        assert_eq!(
            accounts_with_shared(own, &shared, |c| usable_on(c, false)),
            ["c@example.com", "a@example.com", "b@example.com"]
        );
    }

    #[test]
    fn revokes_the_row_token_too_when_it_differs_and_is_usable() {
        let own = Some(("own".to_string(), "desktop".to_string()));
        let usable = |c: &str| usable_on(c, true);
        // Different token, usable client: both.
        assert_eq!(
            tokens_to_revoke(own.clone(), Some(row("ios", "other")), usable),
            vec![
                ("own".to_string(), "desktop".to_string()),
                ("other".to_string(), "ios".to_string())
            ]
        );
        // Same token: once.
        assert_eq!(
            tokens_to_revoke(own.clone(), Some(row("ios", "own")), usable),
            vec![("own".to_string(), "desktop".to_string())]
        );
        // Client this build cannot use: row left alone.
        assert_eq!(
            tokens_to_revoke(own.clone(), Some(row("ios", "other")), |c| c != "ios"),
            vec![("own".to_string(), "desktop".to_string())]
        );
        // No keychain token: the row's.
        assert_eq!(
            tokens_to_revoke(None, Some(row("ios", "other")), usable),
            vec![("other".to_string(), "ios".to_string())]
        );
        assert!(tokens_to_revoke(None, None, usable).is_empty());
    }
}
