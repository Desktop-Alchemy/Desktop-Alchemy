//! Runtime state and device presentation for a plugin-managed dynamic page.
use crate::{
    core::{ActivationSource, Core, Inner, Work},
    model::{
        now, DeviceDefinition, DeviceEvent, DynamicPagePreview, HardwareCommand,
        PluginActionDefinition,
    },
    plugin_actions::ActionEvent,
};
use alchemy_device_api::{ApiError, ErrorCode};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{codecs::png::PngEncoder, ImageEncoder};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, VecDeque},
    io::Cursor,
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

const LEASE: Duration = Duration::from_secs(12);
const TILE_LIMIT: usize = 32 * 1024;
const CANVAS_LIMIT: usize = 320 * 1024;
const REMEMBERED_EVENTS: usize = 256;
const BACKGROUND: [u8; 3] = [17, 20, 29];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Present {
    pub profile_id: String,
    pub page_id: String,
    revision: u64,
    frame: Pixels,
    actions: Vec<Binding>,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Pixels {
    Tiles { tiles: Vec<Tile> },
    Canvas { png: String, scale: Option<u8> },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tile {
    key: u8,
    png: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    key: u8,
    action_id: String,
}

struct Frame {
    revision: u64,
    preview_revision: uuid::Uuid,
    pixels: BTreeMap<u8, Arc<Vec<u8>>>,
    preview_pixels: Option<BTreeMap<u8, Arc<Vec<u8>>>>,
    actions: BTreeMap<u8, String>,
    preview_actions: BTreeMap<u8, String>,
    background: String,
}

struct CachedFrame {
    owner: String,
    template: String,
    grant_id: uuid::Uuid,
    latest: Arc<Frame>,
    last_revision: u64,
}

#[derive(Clone, PartialEq, Eq)]
struct Trigger {
    owner: String,
    page: String,
    event: String,
}

struct Automatic {
    trigger: Trigger,
    until: Instant,
}

struct View {
    page: String,
    owner: String,
    grant_id: uuid::Uuid,
    automatic: Option<Automatic>,
    submitted: Option<Arc<Frame>>,
    pending: Option<(u64, Arc<Frame>)>,
    armed: bool,
    restoring: bool,
}

impl View {
    fn is_fresh(&self) -> bool {
        self.automatic
            .as_ref()
            .is_none_or(|entry| Instant::now() < entry.until)
    }
}

pub(crate) struct Action<'a> {
    pub owner: &'a str,
    pub id: &'a str,
    pub page: &'a str,
    pub revision: u64,
    pub event: Option<&'a str>,
}

#[derive(Default)]
pub(crate) struct DynamicPages {
    frames: BTreeMap<String, CachedFrame>,
    rejected: VecDeque<Trigger>,
    view: Option<View>,
    manual_generation: u64,
    returning_to_base: bool,
    base_batch: Option<u64>,
}

impl DynamicPages {
    pub fn showing(&self) -> bool {
        self.view.is_some()
    }

    pub fn blocks_base_input(&self) -> bool {
        self.showing() || self.returning_to_base
    }

    pub fn admit_base_batch(&mut self, epoch: u64) {
        if self.returning_to_base {
            self.base_batch = Some(epoch);
        }
    }

    pub fn action(&self, key: u8) -> Option<Action<'_>> {
        let view = self
            .view
            .as_ref()
            .filter(|view| view.armed && view.is_fresh())?;
        let frame = view.submitted.as_ref()?;
        Some(Action {
            owner: &view.owner,
            id: frame.actions.get(&key)?,
            page: &view.page,
            revision: frame.revision,
            event: view
                .automatic
                .as_ref()
                .map(|entry| entry.trigger.event.as_str()),
        })
    }

    pub fn detach(&mut self) {
        self.base_batch = None;
        if let Some(view) = &mut self.view {
            view.pending = None;
            view.armed = false;
        }
    }

    pub fn invalidate_manual(&mut self) {
        self.manual_generation = self.manual_generation.wrapping_add(1);
    }

    pub fn take_view(&mut self) -> bool {
        let Some(view) = self.view.take() else {
            return false;
        };
        if let Some(automatic) = view.automatic {
            self.reject(automatic.trigger);
        }
        self.returning_to_base = true;
        self.base_batch = None;
        true
    }

    fn reject(&mut self, trigger: Trigger) {
        if self.rejected.contains(&trigger) {
            return;
        }
        if self.rejected.len() >= REMEMBERED_EVENTS {
            self.rejected.pop_front();
        }
        self.rejected.push_back(trigger);
    }
}

/// Once the effective presentation changes, queued presses and unsubmitted
/// visual commands from the old page cannot act on the replacement page.
fn invalidate_visuals(core: &Core, inner: &mut Inner) {
    core.cancel_plugin_presses(inner);
    inner.epoch += 1;
    inner.widgets.clear_frames();
    let stale: Vec<_> = inner
        .queue
        .iter()
        .filter(|work| work.command.visual())
        .filter_map(|work| work.receipt_id.clone())
        .collect();
    inner.queue.retain(|work| !work.command.visual());
    for receipt in &mut inner.snapshot.receipts {
        if stale.contains(&receipt.id) {
            receipt.status = "cancelled".into();
            receipt.detail = "页面已更新".into();
        }
    }
    inner.overrides.retain(|_, (_, command)| !command.visual());
    inner.icon_overrides.clear();
    inner.scene_receipts.clear();
    inner.scene_repaint = false;
    inner.scene_frame_error = None;
}

fn png_bytes(image: &[u8], width: u32, height: u32) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes).write_image(image, width, height, image::ColorType::Rgb8.into())?;
    Ok(bytes)
}

fn decode_png(png: &str, limit: usize, width: u32, height: u32) -> Result<image::RgbImage> {
    ensure!(
        png.len() <= limit.div_ceil(3) * 4,
        "动态页面图像超过大小限制"
    );
    let bytes = STANDARD.decode(png).context("动态页面图像编码无效")?;
    ensure!(bytes.len() <= limit, "动态页面图像超过大小限制");
    let reader = image::ImageReader::with_format(Cursor::new(&bytes), image::ImageFormat::Png);
    ensure!(
        reader.into_dimensions()? == (width, height),
        "动态页面图像尺寸不符"
    );
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(u64::from(width) * u64::from(height) * 16);
    reader.limits(limits);
    let rgba = reader.decode()?.to_rgba8();
    Ok(image::RgbImage::from_fn(width, height, |x, y| {
        let [r, g, b, opacity] = rgba[(x, y)].0;
        let alpha = u16::from(opacity);
        image::Rgb(std::array::from_fn(|i| {
            ((u16::from([r, g, b][i]) * alpha + u16::from(BACKGROUND[i]) * (255 - alpha)) / 255)
                as u8
        }))
    }))
}

fn neutral_background() -> Result<String> {
    static BACKGROUND_DATA: OnceLock<String> = OnceLock::new();
    if let Some(data) = BACKGROUND_DATA.get() {
        return Ok(data.clone());
    }
    // The M18 hardware background lies behind the grid of opaque key images.
    let image = image::RgbImage::from_pixel(480, 272, image::Rgb(BACKGROUND));
    let bytes = png_bytes(&image, 480, 272)?;
    let data = format!("data:image/png;base64,{}", STANDARD.encode(bytes));
    Ok(BACKGROUND_DATA.get_or_init(|| data).clone())
}

fn prepare(
    request: Present,
    definition: DeviceDefinition,
    declared: &[PluginActionDefinition],
) -> Result<Frame> {
    let layout = definition.normalized();
    let displays = &layout.displays;
    let mut pixels = BTreeMap::new();
    let mut preview_pixels = None;
    let mut actions = BTreeMap::new();
    let mut preview_actions = BTreeMap::new();
    ensure!(
        request.actions.len() <= displays.len(),
        "动态页面按键动作过多"
    );
    for binding in request.actions {
        let key = binding.key;
        let action = declared
            .iter()
            .find(|action| action.id == binding.action_id)
            .context("动态页面按键或动作无效")?;
        ensure!(
            displays.iter().any(|display| display.key == key)
                && actions.insert(key, binding.action_id).is_none(),
            "动态页面按键或动作无效"
        );
        if action.preview_press {
            preview_actions.insert(key, action.id.clone());
        }
    }
    match request.frame {
        Pixels::Canvas { png, scale } => {
            let scale = u32::from(scale.unwrap_or(1));
            ensure!(matches!(scale, 1 | 2), "动态页面画布缩放倍数无效");
            let width = u32::from(layout.layout.key_width);
            let height = u32::from(layout.layout.key_height);
            let source_width = width * scale;
            let source_height = height * scale;
            let columns = displays
                .iter()
                .map(|display| display.column)
                .max()
                .context("设备没有屏幕")?;
            let rows = displays
                .iter()
                .map(|display| display.row)
                .max()
                .context("设备没有屏幕")?;
            let canvas = decode_png(
                &png,
                CANVAS_LIMIT,
                source_width * (u32::from(columns) + 1),
                source_height * (u32::from(rows) + 1),
            )?;
            preview_pixels = (scale == 2).then(BTreeMap::new);
            for display in displays {
                let tile = image::imageops::crop_imm(
                    &canvas,
                    u32::from(display.column) * source_width,
                    u32::from(display.row) * source_height,
                    source_width,
                    source_height,
                )
                .to_image();
                let tile = if let Some(previews) = &mut preview_pixels {
                    let preview = png_bytes(&tile, source_width, source_height)?;
                    previews.insert(display.key, Arc::new(preview));
                    image::imageops::resize(
                        &tile,
                        width,
                        height,
                        image::imageops::FilterType::Lanczos3,
                    )
                } else {
                    tile
                };
                pixels.insert(display.key, Arc::new(png_bytes(&tile, width, height)?));
            }
        }
        Pixels::Tiles { tiles } => {
            ensure!(
                tiles.len() == displays.len(),
                "动态页面需要每个显示键的图像"
            );
            for tile in tiles {
                let display = displays
                    .iter()
                    .find(|display| display.key == tile.key)
                    .context("动态页面显示键无效")?;
                ensure!(!pixels.contains_key(&tile.key), "动态页面显示键重复");
                let (width, height) = (u32::from(display.width), u32::from(display.height));
                let decoded = decode_png(&tile.png, TILE_LIMIT, width, height)?;
                pixels.insert(tile.key, Arc::new(png_bytes(&decoded, width, height)?));
            }
        }
    }
    Ok(Frame {
        revision: request.revision,
        preview_revision: uuid::Uuid::new_v4(),
        pixels,
        preview_pixels,
        actions,
        preview_actions,
        background: neutral_background()?,
    })
}

fn grant(core: &Core, inner: &Inner, page: &str) -> Result<crate::dynamic_grants::DynamicGrant> {
    let profile = core.profile_id.as_deref().context("动态页面缺少设备配置")?;
    ensure!(
        core.adapter_id == "mirabox.m18" && core.supports_pages,
        "设备不支持动态页面"
    );
    let slot = inner
        .snapshot
        .config
        .pages
        .iter()
        .find(|candidate| candidate.id == page)
        .and_then(|page| page.dynamic.as_ref())
        .context("动态页面不存在")?;
    let grant = crate::dynamic_grants::status(&core.root, profile, page)?
        .filter(|grant| grant.plugin_id == slot.plugin_id && grant.template_id == slot.template_id)
        .context("动态页面尚未授权")?;
    Ok(grant)
}

fn latest(
    inner: &Inner,
    page: &str,
    grant: &crate::dynamic_grants::DynamicGrant,
) -> Option<Arc<Frame>> {
    inner
        .dynamic_pages
        .frames
        .get(page)
        .filter(|cached| {
            cached.owner == grant.plugin_id
                && cached.template == grant.template_id
                && cached.grant_id == grant.grant_id
        })
        .map(|cached| cached.latest.clone())
}

fn ready_plugin(inner: &Inner, owner: &str) -> bool {
    !inner
        .snapshot
        .config
        .disabled_plugins
        .iter()
        .any(|id| id == owner)
        && inner.snapshot.plugins.iter().any(|plugin| {
            plugin.manifest.id == owner && matches!(plugin.status.as_str(), "starting" | "running")
        })
}

fn preview_action(
    inner: &Inner,
    page: &str,
    grant: &crate::dynamic_grants::DynamicGrant,
    revision: uuid::Uuid,
    key: u8,
) -> Option<(Arc<Frame>, String)> {
    let frame = latest(inner, page, grant)?;
    if !ready_plugin(inner, &grant.plugin_id) || frame.preview_revision != revision {
        return None;
    }
    let action_id = frame.preview_actions.get(&key)?.clone();
    Some((frame, action_id))
}

fn view_valid(core: &Core, inner: &Inner, view: &View) -> bool {
    view.is_fresh()
        && ready_plugin(inner, &view.owner)
        && grant(core, inner, &view.page).is_ok_and(|grant| {
            grant.plugin_id == view.owner
                && grant.grant_id == view.grant_id
                && (view.automatic.is_none() || grant.auto_enter)
        })
}

fn dismiss(core: &Core, inner: &mut Inner) -> bool {
    let changed = inner.dynamic_pages.take_view();
    if changed {
        inner.snapshot.active_dynamic_page = None;
        invalidate_visuals(core, inner);
    }
    changed
}

impl Core {
    pub(crate) async fn navigate_page(self: &Arc<Self>, forward: bool) -> Result<()> {
        let target = {
            let inner = self.inner.lock().unwrap();
            let pages = &inner.snapshot.config.pages;
            if pages.is_empty() {
                return Ok(());
            }
            let current = inner
                .dynamic_pages
                .view
                .as_ref()
                .map_or(inner.snapshot.active_page.as_str(), |view| {
                    view.page.as_str()
                });
            let index = pages
                .iter()
                .position(|page| page.id == current)
                .unwrap_or(0);
            (1..=pages.len()).find_map(|offset| {
                let following = if forward {
                    index + offset
                } else {
                    index + pages.len() - offset
                } % pages.len();
                let page = &pages[following];
                if page.dynamic.is_none()
                    || grant(self, &inner, &page.id)
                        .is_ok_and(|grant| ready_plugin(&inner, &grant.plugin_id))
                {
                    Some(page.id.clone())
                } else {
                    None
                }
            })
        };
        if let Some(page) = target {
            self.activate(&page).await?;
        }
        Ok(())
    }

    pub(crate) fn dynamic_active(&self) -> Option<(String, String, Option<String>)> {
        self.inner
            .lock()
            .unwrap()
            .dynamic_pages
            .view
            .as_ref()
            .map(|view| {
                (
                    view.page.clone(),
                    view.owner.clone(),
                    view.automatic.as_ref().map(|a| a.trigger.event.clone()),
                )
            })
    }

    pub(crate) fn dynamic_preview(&self, page_id: &str) -> Option<DynamicPagePreview> {
        let (frame, ready) = {
            let inner = self.inner.lock().unwrap();
            let grant = grant(self, &inner, page_id).ok()?;
            (
                latest(&inner, page_id, &grant)?,
                ready_plugin(&inner, &grant.plugin_id),
            )
        };
        Some(DynamicPagePreview {
            revision: frame.preview_revision.to_string(),
            tiles: frame
                .preview_pixels
                .as_ref()
                .unwrap_or(&frame.pixels)
                .iter()
                .map(|(key, png)| {
                    (
                        *key,
                        format!("data:image/png;base64,{}", STANDARD.encode(png.as_ref())),
                    )
                })
                .collect(),
            actions: if ready {
                frame
                    .preview_actions
                    .iter()
                    .map(|(key, id)| (*key, id.clone()))
                    .collect()
            } else {
                Vec::new()
            },
        })
    }

    pub(crate) fn press_dynamic_preview(
        &self,
        page_id: &str,
        revision: uuid::Uuid,
        key: u8,
    ) -> Result<()> {
        let inner = self.inner.lock().unwrap();
        let grant = grant(self, &inner, page_id)?;
        let (frame, action_id) = preview_action(&inner, page_id, &grant, revision, key).context(
            alchemy_device_api::UiFailure::new(
                "backend.dynamicPreviewChanged",
                "动态页面预览已更新，请重试",
            ),
        )?;
        let mut event = ActionEvent::press(
            grant.plugin_id,
            action_id,
            inner.plugin_binding_generation.clone(),
        );
        event.profile_id = self.profile_id.clone();
        event.page_id = Some(page_id.into());
        event.revision = Some(frame.revision);
        event.preview = Some((revision, key));
        self.plugin_actions
            .send(event)
            .map_err(|_| anyhow::anyhow!("Plugin action receiver is unavailable"))?;
        Ok(())
    }

    pub(crate) fn dynamic_preview_action_is_current(
        &self,
        page_id: &str,
        event: &ActionEvent,
    ) -> bool {
        let Some((revision, key)) = event.preview else {
            return true;
        };
        let inner = self.inner.lock().unwrap();
        grant(self, &inner, page_id).is_ok_and(|grant| {
            grant.plugin_id == event.plugin_id
                && preview_action(&inner, page_id, &grant, revision, key)
                    .is_some_and(|(_, action_id)| action_id == event.action_id)
        })
    }

    pub(crate) async fn publish_dynamic(
        self: &Arc<Self>,
        owner: &str,
        presentation: Present,
        declared_actions: &[PluginActionDefinition],
    ) -> Result<()> {
        ensure!(
            self.profile_id.as_deref() == Some(presentation.profile_id.as_str()),
            "动态页面设备配置不符"
        );
        let page = presentation.page_id.clone();
        let initial_grant = grant(self, &self.inner.lock().unwrap(), &page)?;
        ensure!(initial_grant.plugin_id == owner, "动态页面属于另一个插件");
        let definition = self.definition();
        let actions = declared_actions.to_vec();
        let prepared = Arc::new(
            tokio::task::spawn_blocking(move || prepare(presentation, definition, &actions))
                .await??,
        );
        let queued = {
            let mut inner = self.inner.lock().unwrap();
            let current = grant(self, &inner, &page)?;
            ensure!(
                current.grant_id == initial_grant.grant_id && current.plugin_id == owner,
                "动态页面授权已改变"
            );
            let existing = inner.dynamic_pages.frames.get(&page);
            if let Some(cached) = existing.filter(|cached| cached.grant_id == current.grant_id) {
                if cached.last_revision == prepared.revision
                    && cached.latest.revision == prepared.revision
                    && cached.latest.pixels == prepared.pixels
                    && cached.latest.preview_pixels == prepared.preview_pixels
                    && cached.latest.actions == prepared.actions
                    && cached.latest.preview_actions == prepared.preview_actions
                {
                    return Ok(());
                }
                ensure!(
                    prepared.revision > cached.last_revision,
                    "动态页面帧版本已过期"
                );
            }
            let queued = inner.dynamic_pages.view.as_ref().is_some_and(|view| {
                view.page == page && view.pending.is_none() && view_valid(self, &inner, view)
            }) && inner.snapshot.selected_device.is_some();
            if queued {
                queue_frame(self, &mut inner, prepared.clone(), false)?;
            }
            inner.dynamic_pages.frames.insert(
                page.clone(),
                CachedFrame {
                    owner: owner.into(),
                    template: current.template_id,
                    grant_id: current.grant_id,
                    latest: prepared.clone(),
                    last_revision: prepared.revision,
                },
            );
            queued
        };
        self.dynamic_updates.notify_waiters();
        if queued {
            self.wake.notify_one();
        }
        self.emit();
        Ok(())
    }

    pub(crate) async fn enter_dynamic(
        self: &Arc<Self>,
        page_id: &str,
        automatic: Option<(&str, &str)>,
    ) -> Result<()> {
        self.expire_dynamic();
        let initial_grant = grant(self, &self.inner.lock().unwrap(), page_id)?;
        let request = automatic.map(|(owner, event)| Trigger {
            owner: owner.into(),
            page: page_id.into(),
            event: event.into(),
        });
        if let Some(trigger) = &request {
            ensure!(
                trigger.owner == initial_grant.plugin_id && initial_grant.auto_enter,
                "动态页面尚未授权自动进入"
            );
            ensure!(
                !trigger.event.is_empty()
                    && trigger.event.len() <= 128
                    && !trigger.event.chars().any(char::is_control),
                "动态页面事件 ID 无效"
            );
        }
        let manual_generation = {
            let mut inner = self.inner.lock().unwrap();
            if request.is_none() {
                inner.dynamic_pages.invalidate_manual();
            }
            inner.dynamic_pages.manual_generation
        };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            // Register before reading the cache so a simultaneous present is observed.
            let changed = self.dynamic_updates.notified();
            tokio::pin!(changed);
            changed.as_mut().enable();
            {
                let mut inner = self.inner.lock().unwrap();
                let current = grant(self, &inner, page_id)?;
                ensure!(
                    current.grant_id == initial_grant.grant_id,
                    "动态页面授权已改变"
                );
                ensure!(
                    ready_plugin(&inner, &current.plugin_id),
                    "动态页面插件未运行"
                );
                ensure!(inner.snapshot.selected_device.is_some(), "设备尚未连接");
                if let Some(trigger) = &request {
                    ensure!(current.auto_enter, "动态页面尚未授权自动进入");
                    ensure!(
                        !inner.dynamic_pages.rejected.contains(trigger),
                        "动态页面事件已结束"
                    );
                    if inner.dynamic_pages.returning_to_base && !inner.dynamic_pages.showing() {
                        inner.dynamic_pages.reject(trigger.clone());
                        return Err(ApiError::new(
                            ErrorCode::ResourceExhausted,
                            "设备正在恢复普通页面",
                        )
                        .into());
                    }
                    if let Some(view) = &mut inner.dynamic_pages.view {
                        if view.page == page_id && view.owner == trigger.owner {
                            if let Some(entry) = &mut view.automatic {
                                if entry.trigger == *trigger && Instant::now() < entry.until {
                                    entry.until = Instant::now() + LEASE;
                                    return Ok(());
                                }
                            } else {
                                // The user's manual visit owns its lifetime.
                                return Ok(());
                            }
                        }
                        inner.dynamic_pages.reject(trigger.clone());
                        return Err(ApiError::new(
                            ErrorCode::ResourceExhausted,
                            "设备正在显示动态页面",
                        )
                        .into());
                    }
                } else {
                    ensure!(
                        inner.dynamic_pages.manual_generation == manual_generation,
                        "已执行新的页面导航"
                    );
                    if let Some(view) = &mut inner.dynamic_pages.view {
                        if view.page == page_id && view.grant_id == current.grant_id {
                            if let Some(entry) = view.automatic.take() {
                                inner.dynamic_pages.reject(entry.trigger);
                            }
                            return Ok(());
                        }
                    }
                }
                if let Some(frame) = latest(&inner, page_id, &current) {
                    let previous = inner.dynamic_pages.view.take();
                    inner.dynamic_pages.view = Some(View {
                        page: page_id.into(),
                        owner: current.plugin_id,
                        grant_id: current.grant_id,
                        automatic: request.map(|trigger| Automatic {
                            trigger,
                            until: Instant::now() + LEASE,
                        }),
                        submitted: None,
                        pending: None,
                        armed: false,
                        restoring: false,
                    });
                    if let Err(error) = queue_frame(self, &mut inner, frame, true) {
                        inner.dynamic_pages.view = previous;
                        return Err(error);
                    }
                    if let Some(automatic) = previous.and_then(|view| view.automatic) {
                        inner.dynamic_pages.reject(automatic.trigger);
                    }
                    drop(inner);
                    self.wake.notify_one();
                    self.emit();
                    return Ok(());
                }
                ensure!(request.is_none(), "动态页面尚未提交画面");
            }
            tokio::time::timeout_at(deadline, changed)
                .await
                .context("等待动态页面画面超时")?;
        }
    }

    pub(crate) async fn leave_dynamic(
        self: &Arc<Self>,
        owner: &str,
        page_id: &str,
        event_id: &str,
    ) -> Result<()> {
        let closed = {
            let mut inner = self.inner.lock().unwrap();
            let trigger = Trigger {
                owner: owner.into(),
                page: page_id.into(),
                event: event_id.into(),
            };
            let matches = inner
                .dynamic_pages
                .view
                .as_ref()
                .and_then(|view| view.automatic.as_ref())
                .is_some_and(|entry| entry.trigger == trigger);
            if matches {
                dismiss(self, &mut inner)
            } else {
                inner.dynamic_pages.reject(trigger);
                false
            }
        };
        if closed {
            self.restore_dynamic().await?;
        }
        Ok(())
    }

    pub(crate) async fn clear_dynamic(
        self: &Arc<Self>,
        owner: &str,
        page_id: Option<&str>,
    ) -> Result<()> {
        let closed = {
            let mut inner = self.inner.lock().unwrap();
            inner.dynamic_pages.frames.retain(|id, cached| {
                cached.owner != owner || page_id.is_some_and(|page| id != page)
            });
            let matches = inner.dynamic_pages.view.as_ref().is_some_and(|view| {
                view.owner == owner && page_id.is_none_or(|page| view.page == page)
            });
            matches && dismiss(self, &mut inner)
        };
        self.dynamic_updates.notify_waiters();
        if closed {
            self.restore_dynamic().await?;
        }
        Ok(())
    }

    pub(crate) async fn clear_dynamic_auto(
        self: &Arc<Self>,
        owner: &str,
        page_id: &str,
    ) -> Result<()> {
        let closed = {
            let mut inner = self.inner.lock().unwrap();
            let matches = inner.dynamic_pages.view.as_ref().is_some_and(|view| {
                view.owner == owner && view.page == page_id && view.automatic.is_some()
            });
            matches && dismiss(self, &mut inner)
        };
        if closed {
            self.restore_dynamic().await?;
        }
        Ok(())
    }

    pub(crate) async fn restore_dynamic(self: &Arc<Self>) -> Result<()> {
        self.activate_from("", ActivationSource::DynamicRestore)
            .await
    }

    pub(crate) fn expire_dynamic(self: &Arc<Self>) {
        let (closed, queued) = {
            let mut inner = self.inner.lock().unwrap();
            let Some(view) = inner.dynamic_pages.view.as_ref() else {
                return;
            };
            if !view.is_fresh() {
                (dismiss(self, &mut inner), false)
            } else {
                let newer = inner
                    .dynamic_pages
                    .frames
                    .get(&view.page)
                    .map(|cached| cached.latest.clone())
                    .filter(|frame| {
                        view.pending.is_none()
                            && !view.restoring
                            && view
                                .submitted
                                .as_ref()
                                .is_some_and(|submitted| frame.revision > submitted.revision)
                            && inner.snapshot.selected_device.is_some()
                            && view_valid(self, &inner, view)
                    });
                (
                    false,
                    newer.is_some_and(|frame| queue_frame(self, &mut inner, frame, false).is_ok()),
                )
            }
        };
        if closed {
            self.schedule_dynamic_restore();
        } else if queued {
            self.wake.notify_one();
        }
    }

    fn schedule_dynamic_restore(self: &Arc<Self>) {
        self.emit();
        let core = self.clone();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = core.restore_dynamic().await {
                core.log("warning", format!("恢复动态页面前的画面失败：{error}"));
            }
        });
    }

    pub(crate) fn reconnect_dynamic(self: &Arc<Self>) -> bool {
        let queued = {
            let mut inner = self.inner.lock().unwrap();
            if let Some(view) = &inner.dynamic_pages.view {
                let usable = view_valid(self, &inner, view)
                    .then(|| {
                        inner
                            .dynamic_pages
                            .frames
                            .get(&view.page)
                            .map(|cached| cached.latest.clone())
                            .or_else(|| view.submitted.clone())
                    })
                    .flatten();
                if let Some(frame) = usable {
                    if queue_frame(self, &mut inner, frame, false).is_ok() {
                        true
                    } else {
                        dismiss(self, &mut inner);
                        false
                    }
                } else {
                    dismiss(self, &mut inner);
                    false
                }
            } else {
                false
            }
        };
        if queued {
            self.wake.notify_one();
            self.emit();
        }
        queued
    }

    pub(crate) fn dynamic_batch_current(&self, epoch: u64) -> bool {
        let inner = self.inner.lock().unwrap();
        inner
            .dynamic_pages
            .view
            .as_ref()
            .filter(|v| v.pending.as_ref().is_some_and(|(id, _)| *id == epoch))
            .is_none_or(|view| view_valid(self, &inner, view))
    }

    pub(crate) fn dynamic_batch_completed(self: &Arc<Self>, epoch: u64, success: bool) {
        let mut changed_page = None;
        let mut queued = false;
        let restore = {
            let mut inner = self.inner.lock().unwrap();
            if inner.dynamic_pages.base_batch == Some(epoch) && inner.epoch == epoch {
                inner.dynamic_pages.base_batch = None;
                if success {
                    inner.dynamic_pages.returning_to_base = false;
                }
            }
            let Some(view) = inner.dynamic_pages.view.as_ref() else {
                return;
            };
            if !view.pending.as_ref().is_some_and(|(id, _)| *id == epoch) || epoch != inner.epoch {
                return;
            }
            if !view_valid(self, &inner, view) {
                dismiss(self, &mut inner)
            } else {
                let view = inner.dynamic_pages.view.as_mut().expect("pending view");
                let (_, frame) = view.pending.take().expect("pending frame");
                let page = view.page.clone();
                if success {
                    view.armed = true;
                    view.restoring = false;
                    view.submitted = Some(frame.clone());
                    inner.dynamic_pages.returning_to_base = false;
                    inner.dynamic_pages.base_batch = None;
                    if inner.snapshot.active_dynamic_page.as_ref() != Some(&page) {
                        changed_page = Some(page.clone());
                        inner.snapshot.active_dynamic_page = Some(page.clone());
                    }
                    let newer = inner
                        .dynamic_pages
                        .frames
                        .get(&page)
                        .map(|cached| cached.latest.clone())
                        .filter(|latest| latest.revision > frame.revision);
                    if let Some(newer) = newer {
                        queued = queue_frame(self, &mut inner, newer, false).is_ok();
                    }
                    false
                } else if let Some(previous) = view.submitted.clone().filter(|_| !view.restoring) {
                    view.restoring = true;
                    if let Some(cached) = inner.dynamic_pages.frames.get_mut(&page) {
                        if cached.latest.revision == frame.revision {
                            cached.latest = previous.clone();
                        }
                    }
                    queued = queue_frame(self, &mut inner, previous, false).is_ok();
                    !queued && dismiss(self, &mut inner)
                } else {
                    dismiss(self, &mut inner)
                }
            }
        };
        if queued {
            self.wake.notify_one();
        }
        if let Some(page_id) = changed_page {
            self.event(DeviceEvent {
                input: None,
                at: now(),
                kind: "page.changed".into(),
                device_id: self.snapshot().selected_device.unwrap_or_default(),
                key: None,
                pressed: None,
                page_id: Some(page_id),
            });
        } else {
            self.emit();
        }
        if restore {
            self.schedule_dynamic_restore();
        }
    }

    pub(crate) fn reconcile_dynamic_pages(&self, inner: &mut Inner) -> bool {
        inner.dynamic_pages.frames.retain(|id, cached| {
            inner.snapshot.config.pages.iter().any(|page| {
                page.id == *id
                    && page.dynamic.as_ref().is_some_and(|slot| {
                        slot.plugin_id == cached.owner && slot.template_id == cached.template
                    })
            })
        });
        let removed = inner.dynamic_pages.view.as_ref().is_some_and(|view| {
            !grant(self, inner, &view.page).is_ok_and(|grant| grant.grant_id == view.grant_id)
        });
        removed && dismiss(self, inner)
    }
}

fn queue_frame(
    core: &Core,
    inner: &mut Inner,
    frame: Arc<Frame>,
    page_changed: bool,
) -> Result<()> {
    let device = inner
        .snapshot
        .selected_device
        .as_ref()
        .context("设备尚未连接")?;
    let path = inner
        .paths
        .get(device)
        .filter(|path| !path.is_empty())
        .context("设备已断开")?
        .clone();
    let device = inner
        .snapshot
        .devices
        .iter()
        .find(|candidate| &candidate.id == device)
        .context("设备已断开")?;
    let device_id = device.id.clone();
    let supports = |command: &HardwareCommand| {
        let capability = command.capability();
        device
            .capabilities
            .get(capability)
            .is_some_and(|value| value.available)
            && !inner
                .snapshot
                .config
                .disabled_capabilities
                .iter()
                .any(|id| id == capability)
    };
    let mut commands = vec![
        HardwareCommand::StopGif,
        HardwareCommand::BackgroundData {
            data: frame.background.clone(),
            persistent: false,
        },
    ];
    commands.retain(|command| supports(command));
    for key in &core.layout.display_keys {
        let command = HardwareCommand::KeyData {
            key: *key,
            data: String::new(),
        };
        ensure!(supports(&command), "设备显示键不可用");
        commands.push(command);
    }
    ensure!(supports(&HardwareCommand::Refresh), "设备刷新不可用");
    commands.push(HardwareCommand::Refresh);
    let limits = core
        .adapter
        .get()
        .map(|adapter| adapter.batch_limits())
        .unwrap_or_default();
    ensure!(
        commands.len() <= limits.operations
            && frame
                .pixels
                .values()
                .map(|image| image.len())
                .sum::<usize>()
                + frame.background.len()
                <= limits.bytes,
        "动态页面超过设备批次限制"
    );
    ensure!(
        inner
            .queue
            .iter()
            .filter(|work| !work.command.visual())
            .count()
            + commands.len()
            <= 4096,
        "设备命令队列已满"
    );
    invalidate_visuals(core, inner);
    let batch = inner.epoch;
    let connection_epoch = inner.connection_epoch;
    let view = inner
        .dynamic_pages
        .view
        .as_mut()
        .context("动态页面已离开")?;
    view.armed = false;
    view.pending = Some((batch, frame.clone()));
    inner.queue.extend(commands.into_iter().map(|command| {
        let image_frame = match &command {
            HardwareCommand::KeyData { key, .. } => frame.pixels.get(key).cloned(),
            _ => None,
        };
        Work {
            widget_frame: None,
            image_frame,
            icon_revision: None,
            source: None,
            source_epoch: 0,
            page_batch: Some(batch),
            page_changed,
            receipt_id: None,
            device_id: device_id.clone(),
            device_path: path.clone(),
            connection_epoch,
            epoch: Some(batch),
            command,
            led_command: None,
        }
    }));
    Ok(())
}

#[cfg(all(test, feature = "device-m18"))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preview_press_dispatches_only_current_opted_in_actions() {
        use crate::{
            dynamic_grants::{self, DynamicGrant},
            model::{DynamicPage, Page, PluginInfo, PluginManifest},
            plugin_actions::{self, Phase},
        };

        let root =
            std::env::temp_dir().join(format!("alchemy-dynamic-preview-{}", uuid::Uuid::new_v4()));
        let core = Core::new_test_device(root.clone()).unwrap();
        let mut manifest: PluginManifest =
            serde_json::from_str(include_str!("../tests/fixtures/bound-action-plugin.json"))
                .unwrap();
        manifest.actions[0].preview_press = true;
        assert!(plugin_actions::validate_manifest(&manifest).is_err());
        manifest.actions[0].preview_press = false;
        manifest.actions.push(PluginActionDefinition {
            id: "presence".into(),
            name: "Choose status".into(),
            localized_names: BTreeMap::new(),
            dynamic_only: true,
            hold: true,
            preview_press: true,
        });
        assert!(plugin_actions::validate_manifest(&manifest).is_err());
        manifest.actions.last_mut().unwrap().hold = false;
        plugin_actions::validate_manifest(&manifest).unwrap();

        let mut page = Page::new("Test preview");
        page.dynamic = Some(DynamicPage {
            plugin_id: manifest.id.clone(),
            template_id: "voice".into(),
        });
        let grant = DynamicGrant {
            grant_id: uuid::Uuid::new_v4(),
            profile_id: core.profile_id.clone().unwrap(),
            page_id: page.id.clone(),
            plugin_id: manifest.id.clone(),
            template_id: "voice".into(),
            auto_enter: false,
        };
        let page_id = &grant.page_id;
        {
            let mut inner = core.inner.lock().unwrap();
            inner.snapshot.config.pages.push(page);
            inner.snapshot.plugins.push(PluginInfo {
                ui_message: None,
                manifest: manifest.clone(),
                path: String::new(),
                status: "running".into(),
                error: None,
                built_in: false,
            });
        }
        dynamic_grants::edit(&root, |grants| grants.push(grant.clone())).unwrap();
        let tile = image::RgbImage::new(64, 64);
        let tile_png = STANDARD.encode(png_bytes(&tile, 64, 64).unwrap());
        let frame = |revision| Present {
            profile_id: grant.profile_id.clone(),
            page_id: page_id.clone(),
            revision,
            frame: Pixels::Tiles {
                tiles: (1..=15)
                    .map(|key| Tile {
                        key,
                        png: tile_png.clone(),
                    })
                    .collect(),
            },
            actions: vec![
                Binding {
                    key: 6,
                    action_id: "presence".into(),
                },
                Binding {
                    key: 7,
                    action_id: "hang_up".into(),
                },
            ],
        };
        core.publish_dynamic(&manifest.id, frame(1), &manifest.actions)
            .await
            .unwrap();
        let preview = core.dynamic_preview(page_id).unwrap();
        let revision = preview.revision.parse().unwrap();
        assert_eq!(preview.tiles.len(), 15);
        assert_eq!(preview.actions, [(6, "presence".into())]);

        let mut events = core.plugin_actions.subscribe();
        assert!(core.press_dynamic_preview(page_id, revision, 7).is_err());
        assert!(events.try_recv().is_err());
        core.press_dynamic_preview(page_id, revision, 6).unwrap();
        let event = events.try_recv().unwrap();
        assert_eq!(event.action_id, "presence");
        assert_eq!(event.phase, Phase::Press);
        assert_eq!(event.profile_id.as_deref(), Some(grant.profile_id.as_str()));
        assert_eq!(event.page_id.as_deref(), Some(page_id.as_str()));
        assert_eq!(event.revision, Some(1));
        assert!(core.dynamic_preview_action_is_current(page_id, &event));

        core.publish_dynamic(&manifest.id, frame(2), &manifest.actions)
            .await
            .unwrap();
        assert!(!core.dynamic_preview_action_is_current(page_id, &event));
        assert!(core.press_dynamic_preview(page_id, revision, 6).is_err());
        let revision = core
            .dynamic_preview(page_id)
            .unwrap()
            .revision
            .parse()
            .unwrap();
        dynamic_grants::edit(&root, Vec::clear).unwrap();
        assert!(core.dynamic_preview(page_id).is_none());
        assert!(core.press_dynamic_preview(page_id, revision, 6).is_err());
        assert!(events.try_recv().is_err());
        drop(core);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn double_resolution_canvas_preserves_preview_and_downsamples_each_key() {
        let definition = crate::devices::definition("mirabox.m18");
        let canvas = image::RgbImage::from_fn(640, 384, |x, y| {
            image::Rgb([
                (x / 128 * 60) as u8,
                (y / 128 * 90) as u8,
                (x % 2 * 255) as u8,
            ])
        });
        let png = STANDARD.encode(png_bytes(&canvas, 640, 384).unwrap());
        let request = |scale: Option<u8>| Present {
            profile_id: "device".into(),
            page_id: "page".into(),
            revision: 1,
            frame: Pixels::Canvas {
                png: png.clone(),
                scale,
            },
            actions: vec![],
        };
        assert!(prepare(request(None), definition.clone(), &[]).is_err());
        assert!(prepare(request(Some(3)), definition.clone(), &[]).is_err());

        let frame = prepare(request(Some(2)), definition, &[]).unwrap();
        let previews = frame.preview_pixels.unwrap();
        assert_eq!(previews.len(), 15);
        assert_eq!(frame.pixels.len(), 15);
        let preview = image::load_from_memory(&previews[&15]).unwrap().to_rgb8();
        assert_eq!(preview.dimensions(), (128, 128));
        assert_eq!(preview[(0, 0)], canvas[(512, 256)]);
        assert_eq!(preview[(127, 127)], canvas[(639, 383)]);

        let device = image::load_from_memory(&frame.pixels[&15])
            .unwrap()
            .to_rgb8();
        assert_eq!(device.dimensions(), (64, 64));
        assert!(device.pixels().all(|pixel| pixel.0[..2] == [240, 180]));
        assert!((100..155).contains(&device[(32, 32)].0[2]));
    }
}
