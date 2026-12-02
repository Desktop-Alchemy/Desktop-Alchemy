use crate::{desktop, model::UiError, storage};
use anyhow::{bail, Context, Result};
use reqwest::{Client, Response, StatusCode};
use semver::Version;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_updater::{Update, UpdaterExt};
use ts_rs::TS;
use url::Url;

#[cfg(test)]
mod tests;
mod windows;

#[cfg(all(windows, debug_assertions, feature = "diagnostics"))]
pub(crate) use windows::run_install_fixture;

const API: &str = "https://api.github.com/repos/Desktop-Alchemy/Desktop-Alchemy/releases";
const RELEASES: &str = "https://github.com/Desktop-Alchemy/Desktop-Alchemy/releases";
const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const MAX_METADATA: u64 = 1024 * 1024;
const MAX_PACKAGE: u64 = 512 * 1024 * 1024;
const PREFERENCES: &str = "update-settings.json";
const RECEIPT: &str = "update-result.json";
const CACHE_RECORD: &str = "ready.json";
const CACHE_PACKAGE: &str = "update.exe";

#[derive(Clone, Copy, Deserialize, Serialize, TS)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct UpdatePreferences {
    auto_download: bool,
    auto_download_on_metered: bool,
}

impl Default for UpdatePreferences {
    fn default() -> Self {
        Self {
            auto_download: true,
            auto_download_on_metered: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UpdatePhase {
    Idle,
    Checking,
    NoRelease,
    Current,
    Available,
    Downloading,
    Verifying,
    Ready,
    Installing,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, TS)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UpdateFailure {
    Check,
    Download,
    Signature,
    Cache,
    Cleanup,
    Install,
    Preferences,
}

#[derive(Clone, Deserialize, Serialize, TS)]
pub(crate) struct UpdateRelease {
    version: String,
    tag: String,
    title: String,
    notes: String,
    page: String,
    size: Option<u32>,
    asset_revision: Option<String>,
}

#[derive(Clone, Serialize, TS)]
pub(crate) struct UpdateSnapshot {
    revision: u32,
    current_version: String,
    phase: UpdatePhase,
    release: Option<UpdateRelease>,
    failure: Option<UpdateFailure>,
    notice: Option<UpdateFailure>,
    preferences: UpdatePreferences,
    can_check: bool,
    can_download: bool,
    metered: Option<bool>,
    downloaded: u32,
}

#[derive(Clone, Deserialize, Serialize)]
struct Staged {
    release: UpdateRelease,
    manifest: serde_json::Value,
}

#[derive(Deserialize, Serialize)]
struct InstallReceipt {
    version: Version,
    failure: Option<UpdateFailure>,
}

#[derive(Deserialize)]
struct GitHubRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    draft: bool,
    prerelease: bool,
    assets: Vec<GitHubAsset>,
}

#[derive(Deserialize)]
struct GitHubAsset {
    id: u64,
    name: String,
    size: u64,
    state: String,
}

fn installer_name(version: &Version) -> String {
    format!("Desktop-Alchemy-Windows-x64-v{version}-setup.exe")
}

fn stable_version(tag: &str) -> Option<Version> {
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    (version.pre.is_empty() && version.build.is_empty()).then_some(version)
}

impl GitHubRelease {
    fn published_release(self) -> Result<Option<UpdateRelease>> {
        if self.draft || self.prerelease {
            return Ok(None);
        }
        let version = stable_version(&self.tag_name).context("Invalid stable release tag")?;
        let installer = installer_name(&version);
        let uploaded_asset = |name: &str| {
            self.assets
                .iter()
                .find(|asset| asset.name == name && asset.state == "uploaded")
        };
        let package =
            uploaded_asset(&installer).filter(|asset| (1..=MAX_PACKAGE).contains(&asset.size));
        let manifest =
            uploaded_asset("latest.json").filter(|asset| (1..=MAX_METADATA).contains(&asset.size));
        let signature = uploaded_asset(&format!("{installer}.sig"))
            .filter(|asset| (1..=8192).contains(&asset.size));
        let delivery = package.zip(manifest).zip(signature);
        Ok(Some(UpdateRelease {
            page: format!("{RELEASES}/tag/{}", self.tag_name),
            version: version.to_string(),
            tag: self.tag_name,
            title: self.name.unwrap_or_default(),
            notes: self.body.unwrap_or_default(),
            size: delivery.map(|((package, _), _)| package.size as u32),
            asset_revision: delivery.map(|((package, manifest), signature)| {
                format!("{}:{}:{}", package.id, manifest.id, signature.id)
            }),
        }))
    }
}

impl UpdateRelease {
    fn same_package(&self, other: &Self) -> bool {
        self.tag == other.tag
            && self.size == other.size
            && self.asset_revision.is_some()
            && self.asset_revision == other.asset_revision
    }
}

struct Inner {
    snapshot: UpdateSnapshot,
    ready: Option<Staged>,
}

pub(crate) struct AppUpdates {
    root: PathBuf,
    cache: PathBuf,
    current: Version,
    installed: bool,
    client: Client,
    inner: Mutex<Inner>,
    operation: tokio::sync::Mutex<()>,
    stop: tokio_util::sync::CancellationToken,
}

impl AppUpdates {
    pub(crate) fn new(app: &AppHandle, root: &Path, isolated: bool) -> Result<Arc<Self>> {
        let current = app.package_info().version.clone();
        let executable = std::env::current_exe()?;
        let installed = !isolated
            && !cfg!(debug_assertions)
            && windows::is_installed(&executable)
            && app
                .config()
                .plugins
                .0
                .get("updater")
                .and_then(|config| config.get("pubkey"))
                .and_then(serde_json::Value::as_str)
                .is_some_and(|key| !key.trim().is_empty());
        let installation = Sha256::digest(executable.as_os_str().as_encoded_bytes());
        let cache = if isolated {
            root.join("cache")
        } else {
            app.path().app_cache_dir()?
        }
        .join("updates")
        .join(format!("{installation:x}"));
        let (preferences, failure) = match read_json(&root.join(PREFERENCES)) {
            Ok(saved) => (saved, None),
            Err(error) if file_missing(&error) => (UpdatePreferences::default(), None),
            Err(_) => (
                UpdatePreferences {
                    auto_download: false,
                    auto_download_on_metered: false,
                },
                Some(UpdateFailure::Preferences),
            ),
        };
        let receipt_path = root.join(RECEIPT);
        let notice = read_json::<InstallReceipt>(&receipt_path)
            .ok()
            .and_then(|receipt| {
                (receipt.version > current)
                    .then_some(receipt.failure.unwrap_or(UpdateFailure::Install))
            });
        if receipt_path.is_file() {
            let _ = std::fs::remove_file(&receipt_path);
        }
        let client = Client::builder()
            .user_agent("Desktop-Alchemy-Updater")
            .connect_timeout(Duration::from_secs(12))
            .read_timeout(Duration::from_secs(30))
            .timeout(Duration::from_secs(30 * 60))
            .redirect(reqwest::redirect::Policy::custom(|attempt| {
                if attempt.previous().len() < 5 && github_url(attempt.url()) {
                    attempt.follow()
                } else {
                    attempt.error("Unexpected GitHub update redirect")
                }
            }))
            .build()?;
        Ok(Arc::new(Self {
            root: root.to_path_buf(),
            cache,
            current: current.clone(),
            installed,
            client,
            inner: Mutex::new(Inner {
                ready: None,
                snapshot: UpdateSnapshot {
                    revision: 0,
                    current_version: current.to_string(),
                    phase: UpdatePhase::Idle,
                    release: None,
                    failure,
                    notice,
                    preferences,
                    can_check: !isolated
                        || (cfg!(all(debug_assertions, feature = "diagnostics"))
                            && std::env::var_os("DESKTOP_ALCHEMY_UI_TEST_UPDATES").as_deref()
                                == Some(std::ffi::OsStr::new("1"))),
                    can_download: false,
                    metered: None,
                    downloaded: 0,
                },
            }),
            operation: tokio::sync::Mutex::new(()),
            stop: tokio_util::sync::CancellationToken::new(),
        }))
    }

    pub(crate) fn start(self: Arc<Self>, app: AppHandle) {
        if !self.snapshot().can_check {
            return;
        }
        tauri::async_runtime::spawn(async move {
            let update_loop = async {
                loop {
                    self.check(&app).await;
                    tokio::time::sleep(CHECK_INTERVAL).await;
                }
            };
            tokio::select! { _ = self.stop.cancelled() => {}, _ = update_loop => {} }
        });
    }

    pub(crate) fn stop_background(&self) {
        self.stop.cancel();
    }

    pub(crate) fn installing(&self) -> bool {
        self.inner.lock().unwrap().snapshot.phase == UpdatePhase::Installing
    }

    fn snapshot(&self) -> UpdateSnapshot {
        self.inner.lock().unwrap().snapshot.clone()
    }

    fn publish(&self, app: &AppHandle, modify: impl FnOnce(&mut Inner)) -> UpdateSnapshot {
        let snapshot = {
            let mut inner = self.inner.lock().unwrap();
            modify(&mut inner);
            inner.snapshot.revision = inner.snapshot.revision.wrapping_add(1);
            inner.snapshot.clone()
        };
        let _ = app.emit_to("main", "app-update-state", &snapshot);
        snapshot
    }

    fn report(app: &AppHandle, error: impl std::fmt::Display) {
        app.state::<crate::app::AppState>()
            .core
            .log("warning", format!("App update: {error}"));
    }

    async fn check(&self, app: &AppHandle) -> UpdateSnapshot {
        let Ok(_operation) = self.operation.try_lock() else {
            return self.snapshot();
        };
        if self.stop.is_cancelled() || !self.snapshot().can_check {
            return self.snapshot();
        }
        if self.installed && self.snapshot().phase == UpdatePhase::Idle {
            self.restore_cache(app).await;
        }
        let previous = self.snapshot();
        self.publish(app, |inner| {
            inner.snapshot.phase = UpdatePhase::Checking;
            inner.snapshot.failure = None;
        });
        let release = match latest_release(&self.client).await {
            Ok(release) => release,
            Err(error) => {
                Self::report(app, error);
                return self.publish(app, |inner| {
                    inner.snapshot.phase = previous.phase;
                    inner.snapshot.failure = Some(UpdateFailure::Check);
                });
            }
        };
        let phase = if release.is_some() {
            UpdatePhase::Current
        } else {
            UpdatePhase::NoRelease
        };
        let release = release.filter(|release| {
            stable_version(&release.version).is_some_and(|version| version > self.current)
        });
        let can_download = self.installed
            && release
                .as_ref()
                .is_some_and(|release| release.size.is_some());
        let ready_matches = can_download
            && self
                .inner
                .lock()
                .unwrap()
                .ready
                .as_ref()
                .zip(release.as_ref())
                .is_some_and(|(ready, release)| ready.release.same_package(release));
        if !ready_matches {
            self.clear_cache();
        }
        let metered = if can_download && !ready_matches {
            network_cost().await
        } else {
            None
        };
        let preferences = self.snapshot().preferences;
        let automatic =
            can_download && !ready_matches && permits_auto_download(preferences, metered);
        let snapshot = self.publish(app, |inner| {
            if !ready_matches {
                inner.ready = None;
            }
            inner.snapshot.phase = if ready_matches {
                UpdatePhase::Ready
            } else if automatic {
                UpdatePhase::Downloading
            } else if release.is_some() {
                UpdatePhase::Available
            } else {
                phase
            };
            inner.snapshot.metered = metered;
            inner.snapshot.release = release.clone();
            inner.snapshot.can_download = can_download;
            inner.snapshot.downloaded = 0;
        });
        if automatic {
            if let Some(release) = release {
                return self.download(app, release).await;
            }
        }
        snapshot
    }

    fn restore(&self, app: &AppHandle, staged: &Staged) -> Result<Update> {
        let version = stable_version(&staged.release.tag).context("Invalid cached release tag")?;
        if version.to_string() != staged.release.version || version <= self.current {
            bail!("Update is not a newer version");
        }
        let expected = format!(
            "{RELEASES}/download/{}/{}",
            staged.release.tag,
            installer_name(&version)
        );
        let update = app
            .updater_builder()
            .target("windows-x86_64")
            .build()?
            .restore_update(staged.manifest.clone())?
            .context("No compatible Windows installer")?;
        if update.version != staged.release.version
            || update.download_url.as_str() != expected
            || update.signature.is_empty()
            || update.signature.len() > 8192
        {
            bail!("Update manifest does not match the GitHub release");
        }
        Ok(update)
    }

    async fn verify_cached(&self, app: &AppHandle, staged: &Staged) -> Result<(Update, Vec<u8>)> {
        let update = self.restore(app, staged)?;
        let package = self.cache.join(CACHE_PACKAGE);
        let size = staged.release.size.context("No expected installer size")? as u64;
        if !(1..=MAX_PACKAGE).contains(&size) {
            bail!("Invalid installer size");
        }
        tokio::task::spawn_blocking(move || {
            let bytes = read_limited(&package, size)?;
            if bytes.len() as u64 != size {
                bail!("Incomplete cached installer");
            }
            update.verify(&bytes)?;
            Ok((update, bytes))
        })
        .await?
    }

    async fn restore_cache(&self, app: &AppHandle) {
        let staged = match read_json::<Staged>(&self.cache.join(CACHE_RECORD)) {
            Ok(staged) => staged,
            Err(error) => {
                if !file_missing(&error) {
                    Self::report(app, error);
                }
                self.clear_cache();
                return;
            }
        };
        if staged.release.page != format!("{RELEASES}/tag/{}", staged.release.tag)
            || self.verify_cached(app, &staged).await.is_err()
        {
            self.clear_cache();
            return;
        }
        self.publish(app, |inner| {
            inner.snapshot.phase = UpdatePhase::Ready;
            inner.snapshot.release = Some(staged.release.clone());
            inner.snapshot.can_download = true;
            inner.ready = Some(staged);
        });
    }

    fn clear_cache(&self) {
        for name in [
            CACHE_RECORD,
            CACHE_PACKAGE,
            "ready.json.tmp",
            "update.exe.tmp",
        ] {
            let _ = std::fs::remove_file(self.cache.join(name));
        }
    }

    async fn download(&self, app: &AppHandle, release: UpdateRelease) -> UpdateSnapshot {
        self.publish(app, |inner| {
            inner.snapshot.phase = UpdatePhase::Downloading;
            inner.snapshot.failure = None;
            inner.snapshot.downloaded = 0;
        });
        let result = self.download_package(app, release).await;
        match result {
            Ok(staged) => self.publish(app, |inner| {
                inner.snapshot.phase = UpdatePhase::Ready;
                inner.ready = Some(staged);
            }),
            Err((failure, error)) => {
                Self::report(app, error);
                self.clear_cache();
                self.publish(app, |inner| {
                    inner.snapshot.phase = UpdatePhase::Available;
                    inner.snapshot.failure = Some(failure);
                    inner.snapshot.downloaded = 0;
                })
            }
        }
    }

    async fn download_package(
        &self,
        app: &AppHandle,
        release: UpdateRelease,
    ) -> Result<Staged, (UpdateFailure, anyhow::Error)> {
        let manifest = fetch_manifest(
            &self.client,
            &format!("{RELEASES}/download/{}/latest.json", release.tag),
        )
        .await
        .map_err(|error| (UpdateFailure::Download, error))?;
        let staged = Staged { release, manifest };
        let update = self
            .restore(app, &staged)
            .map_err(|error| (UpdateFailure::Signature, error))?;
        let size = staged.release.size.unwrap_or(0) as u64;
        let result = async {
            if !(1..=MAX_PACKAGE).contains(&size) {
                bail!("Invalid installer size");
            }
            let response = self
                .client
                .get(update.download_url.clone())
                .send()
                .await?
                .error_for_status()?;
            let mut last = Instant::now();
            read_package(response, size, |length| {
                if last.elapsed() >= Duration::from_millis(150) {
                    last = Instant::now();
                    self.publish(app, |inner| inner.snapshot.downloaded = length as u32);
                }
            })
            .await
        };
        let bytes = tokio::select! {
            _ = self.stop.cancelled() => Err(anyhow::anyhow!("Update download cancelled during shutdown")),
            result = result => result,
        }.map_err(|error| (UpdateFailure::Download, error))?;
        self.publish(app, |inner| {
            inner.snapshot.phase = UpdatePhase::Verifying;
            inner.snapshot.downloaded = size as u32;
        });
        let cache = self.cache.clone();
        tokio::task::spawn_blocking(move || {
            update
                .verify(&bytes)
                .map_err(|error| (UpdateFailure::Signature, error.into()))?;
            let persist = || -> Result<()> {
                storage::write_atomic(&cache, CACHE_PACKAGE, &bytes)?;
                storage::save_json(&cache, CACHE_RECORD, &staged)?;
                Ok(())
            };
            persist().map_err(|error| (UpdateFailure::Cache, error))?;
            Ok(staged)
        })
        .await
        .map_err(|error| (UpdateFailure::Cache, error.into()))?
    }
}

fn permits_auto_download(preferences: UpdatePreferences, metered: Option<bool>) -> bool {
    preferences.auto_download
        && match metered {
            Some(false) => true,
            Some(true) => preferences.auto_download_on_metered,
            None => false,
        }
}

async fn network_cost() -> Option<bool> {
    tokio::task::spawn_blocking(windows::network_metered)
        .await
        .ok()
        .flatten()
}

fn github_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && matches!(
            url.host_str(),
            Some(
                "api.github.com"
                    | "github.com"
                    | "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        )
}

fn github_json(client: &Client, url: &str) -> reqwest::RequestBuilder {
    client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
}

async fn latest_release(client: &Client) -> Result<Option<UpdateRelease>> {
    let release = tokio::time::timeout(
        Duration::from_secs(20),
        fetch_release(
            client,
            &format!("{API}/latest"),
            &format!("{API}?per_page=10"),
        ),
    )
    .await??;
    Ok(release
        .map(GitHubRelease::published_release)
        .transpose()?
        .flatten())
}

async fn fetch_release(client: &Client, latest: &str, list: &str) -> Result<Option<GitHubRelease>> {
    let response = github_json(client, latest).send().await?;
    if response.status() == StatusCode::NOT_FOUND {
        let list = github_json(client, list).send().await?.error_for_status()?;
        let releases: Vec<GitHubRelease> =
            serde_json::from_slice(&read_response(list, MAX_METADATA, |_| {}).await?)?;
        return Ok(releases
            .into_iter()
            .find(|release| !release.draft && !release.prerelease));
    }
    let response = response.error_for_status()?;
    Ok(Some(serde_json::from_slice(
        &read_response(response, MAX_METADATA, |_| {}).await?,
    )?))
}

async fn fetch_manifest(client: &Client, url: &str) -> Result<serde_json::Value> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?;
    Ok(serde_json::from_slice(
        &read_response(response, MAX_METADATA, |_| {}).await?,
    )?)
}

async fn read_response(
    mut response: Response,
    limit: u64,
    mut progress: impl FnMut(usize),
) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|length| length > limit)
    {
        bail!("Response exceeds size limit");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if bytes.len() as u64 + chunk.len() as u64 > limit {
            bail!("Response exceeds size limit");
        }
        bytes.extend_from_slice(&chunk);
        progress(bytes.len());
    }
    Ok(bytes)
}

async fn read_package(
    response: Response,
    size: u64,
    progress: impl FnMut(usize),
) -> Result<Vec<u8>> {
    let bytes = read_response(response, size, progress).await?;
    if bytes.len() as u64 != size {
        bail!("Installer length differs from release metadata");
    }
    Ok(bytes)
}

fn read_limited(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        bail!("File exceeds size limit");
    }
    Ok(bytes)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T> {
    Ok(serde_json::from_slice(&read_limited(path, MAX_METADATA)?)?)
}

fn file_missing(error: &anyhow::Error) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

type Reply<T> = Result<T, UiError>;

#[tauri::command]
pub(crate) fn app_update_status(updates: State<'_, Arc<AppUpdates>>) -> UpdateSnapshot {
    updates.snapshot()
}

#[tauri::command]
pub(crate) async fn check_app_update(
    app: AppHandle,
    updates: State<'_, Arc<AppUpdates>>,
) -> Reply<UpdateSnapshot> {
    Ok(updates.check(&app).await)
}

#[tauri::command]
pub(crate) async fn set_app_update_preferences(
    app: AppHandle,
    updates: State<'_, Arc<AppUpdates>>,
    preferences: UpdatePreferences,
) -> Reply<UpdateSnapshot> {
    {
        let _operation = updates.operation.try_lock().map_err(|_| {
            UiError::localized("updates.busy", "An update operation is in progress")
        })?;
        if !updates.snapshot().can_check || updates.stop.is_cancelled() {
            return Err(UiError::localized(
                "updates.unavailable",
                "Updates are disabled for this session",
            ));
        }
        storage::save_json(&updates.root, PREFERENCES, &preferences)
            .map_err(|error| UiError::localized("updates.preferences_failed", error.to_string()))?;
        updates.publish(&app, |inner| inner.snapshot.preferences = preferences);
    }
    let service = updates.inner().clone();
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        service.check(&handle).await;
    });
    Ok(updates.snapshot())
}

#[tauri::command]
pub(crate) async fn download_app_update(
    app: AppHandle,
    updates: State<'_, Arc<AppUpdates>>,
    version: String,
) -> Reply<UpdateSnapshot> {
    let _operation = updates
        .operation
        .try_lock()
        .map_err(|_| UiError::localized("updates.busy", "An update operation is in progress"))?;
    let snapshot = updates.snapshot();
    let release = snapshot
        .release
        .filter(|release| {
            release.version == version
                && snapshot.can_download
                && snapshot.phase == UpdatePhase::Available
                && !updates.stop.is_cancelled()
        })
        .ok_or_else(|| {
            UiError::localized("updates.unavailable", "This update is no longer available")
        })?;
    Ok(updates.download(&app, release).await)
}

#[tauri::command]
pub(crate) async fn install_app_update(
    app: AppHandle,
    updates: State<'_, Arc<AppUpdates>>,
    version: String,
) -> Reply<()> {
    let _operation = updates
        .operation
        .try_lock()
        .map_err(|_| UiError::localized("updates.busy", "An update operation is in progress"))?;
    let staged = updates
        .inner
        .lock()
        .unwrap()
        .ready
        .clone()
        .filter(|staged| {
            staged.release.version == version && updates.installed && !updates.stop.is_cancelled()
        })
        .ok_or_else(|| {
            UiError::localized("updates.unavailable", "This update is no longer ready")
        })?;
    updates.publish(&app, |inner| inner.snapshot.phase = UpdatePhase::Verifying);
    // A successful response supersedes cached metadata. Offline installation can
    // still use the locally verified package from the last successful check.
    if let Ok(latest) = latest_release(&updates.client).await {
        if !latest
            .as_ref()
            .is_some_and(|latest| latest.same_package(&staged.release))
        {
            updates.clear_cache();
            updates.publish(&app, |inner| {
                inner.ready = None;
                inner.snapshot.phase = UpdatePhase::Idle;
                inner.snapshot.release = None;
                inner.snapshot.can_download = false;
            });
            let service = updates.inner().clone();
            let handle = app.clone();
            drop(_operation);
            tauri::async_runtime::spawn(async move {
                service.check(&handle).await;
            });
            return Err(UiError::localized(
                "updates.changed",
                "The latest published installer changed",
            ));
        }
    }
    let (update, bytes) = match updates.verify_cached(&app, &staged).await {
        Ok(verified) => verified,
        Err(error) => {
            updates.clear_cache();
            updates.publish(&app, |inner| {
                inner.ready = None;
                inner.snapshot.phase = UpdatePhase::Available;
                inner.snapshot.failure = Some(UpdateFailure::Signature);
            });
            return Err(UiError::localized(
                "updates.signature_failed",
                error.to_string(),
            ));
        }
    };
    let receipt = InstallReceipt {
        version: stable_version(&version)
            .ok_or_else(|| UiError::localized("updates.unavailable", "Invalid update version"))?,
        failure: None,
    };
    if !desktop::begin_shutdown(&app) {
        updates.publish(&app, |inner| inner.snapshot.phase = UpdatePhase::Ready);
        return Err(UiError::localized(
            "updates.busy",
            "Desktop Alchemy is already closing",
        ));
    }
    if let Err(error) = storage::save_json(&updates.root, RECEIPT, &receipt) {
        desktop::cancel_shutdown(&app);
        updates.publish(&app, |inner| inner.snapshot.phase = UpdatePhase::Ready);
        return Err(UiError::localized(
            "updates.cache_failed",
            error.to_string(),
        ));
    }
    updates.publish(&app, |inner| inner.snapshot.phase = UpdatePhase::Installing);
    let service = updates.inner().clone();
    tauri::async_runtime::spawn(async move {
        service.stop_background();
        let released = tokio::time::timeout(Duration::from_secs(45), desktop::drain(&app))
            .await
            .unwrap_or(false);
        let failure = if !released {
            Some(UpdateFailure::Cleanup)
        } else if !desktop::restart_requested(&app) {
            let result = tokio::task::spawn_blocking(move || update.install(bytes)).await;
            AppUpdates::report(
                &app,
                format!("Installer did not replace the running client: {result:?}"),
            );
            Some(UpdateFailure::Install)
        } else {
            None
        };
        if let Some(failure) = failure {
            AppUpdates::report(
                &app,
                format!("Restarting the current version after {failure:?}"),
            );
            let _ = storage::save_json(
                &service.root,
                RECEIPT,
                &InstallReceipt {
                    failure: Some(failure),
                    ..receipt
                },
            );
        } else {
            let _ = std::fs::remove_file(service.root.join(RECEIPT));
        }
        let _ = app.state::<crate::app::AppState>().core.stop.send(true);
        app.restart();
    });
    Ok(())
}

#[tauri::command]
pub(crate) fn open_app_update_link(url: String) -> Reply<()> {
    let parsed = Url::parse(&url)
        .ok()
        .filter(|url| {
            url.scheme() == "https"
                && url.host_str().is_some()
                && url.username().is_empty()
                && url.password().is_none()
        })
        .ok_or_else(|| {
            UiError::localized(
                "updates.link_failed",
                "Only HTTPS update links can be opened",
            )
        })?;
    crate::launcher::open_uri(parsed.as_str())
        .map_err(|error| UiError::localized("updates.link_failed", error.to_string()))
}
