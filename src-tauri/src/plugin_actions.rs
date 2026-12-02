use crate::model::*;
use anyhow::{ensure, Context, Result};
use serde::Serialize;
use std::collections::HashSet;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};

#[derive(Clone, Serialize)]
pub(crate) struct ActionEvent {
    pub plugin_id: String,
    pub action_id: String,
    pub invocation_id: uuid::Uuid,
    pub phase: Phase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_id: Option<String>,
    #[serde(skip)]
    pub preview: Option<(uuid::Uuid, u8)>,
    #[serde(skip)]
    generation: Arc<AtomicU64>,
    #[serde(skip)]
    binding_revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Phase {
    Press,
    Release,
    Cancel,
}

impl ActionEvent {
    pub fn press(plugin_id: String, action_id: String, generation: Arc<AtomicU64>) -> Self {
        let binding_revision = generation.load(Ordering::Acquire);
        Self {
            plugin_id,
            action_id,
            invocation_id: uuid::Uuid::new_v4(),
            phase: Phase::Press,
            profile_id: None,
            page_id: None,
            revision: None,
            event_id: None,
            preview: None,
            generation,
            binding_revision,
        }
    }
    pub fn is_current(&self) -> bool {
        !matches!(self.phase, Phase::Press)
            || self.binding_revision == self.generation.load(Ordering::Acquire)
    }
    pub fn end(mut self, phase: Phase) -> Self {
        self.phase = phase;
        self
    }
}

pub(crate) fn validate_manifest(manifest: &PluginManifest) -> Result<()> {
    if manifest.actions.is_empty()
        && !manifest.connection_controls
        && manifest.default_page.is_none()
    {
        return Ok(());
    }
    ensure!(
        manifest.executable.is_some()
            && manifest.permissions.iter().any(|p| p == "actions.receive"),
        "Plugin actions require an executable and the actions.receive permission"
    );
    let mut ids = HashSet::new();
    ensure!(manifest.actions.len() <= 32, "Too many plugin actions");
    for action in &manifest.actions {
        ensure!(
            crate::widgets::identifier(&action.id)
                && ids.insert(action.id.to_ascii_lowercase())
                && valid_label(&action.name)
                && action.localized_names.len() <= 16
                && action.localized_names.iter().all(|(locale, name)| {
                    crate::widgets::identifier(locale) && valid_label(name)
                })
                && (!action.dynamic_only || !manifest.dynamic_pages.is_empty())
                && (!action.preview_press || (action.dynamic_only && !action.hold)),
            "Invalid or duplicate plugin action"
        );
    }
    if let Some(template) = &manifest.default_page {
        let mut keys = HashSet::new();
        ensure!(
            valid_label(&template.name)
                && crate::widgets::identifier(&template.adapter_id)
                && !template.keys.is_empty()
                && template.keys.len() <= 64,
            "Invalid plugin page template"
        );
        for key in &template.keys {
            ensure!(
                key.key != 0
                    && keys.insert(key.key)
                    && (key.label.is_empty() || valid_label(&key.label))
                    && key
                        .icon_id
                        .as_ref()
                        .is_none_or(|id| { manifest.icons.iter().any(|icon| &icon.id == id) })
                    && key.action_id.as_ref().is_none_or(|id| {
                        manifest.actions.iter().any(|action| &action.id == id && !action.dynamic_only)
                    })
                    && key.widget_id.as_ref().is_none_or(|id| {
                        manifest
                            .widgets
                            .iter()
                            .any(|widget| &widget.id == id && !widget.select_source)
                    })
                    && key
                        .background
                        .as_ref()
                        .is_none_or(|value| crate::storage::color(value).is_ok()),
                "Invalid key in plugin page template"
            );
        }
    }
    Ok(())
}

fn valid_label(value: &str) -> bool {
    !value.is_empty()
        && value.trim() == value
        && value.chars().count() <= 32
        && !value.chars().any(char::is_control)
}

pub(crate) fn default_page(core: &crate::core::Core, manifest: &PluginManifest) -> Result<Page> {
    let template = manifest
        .default_page
        .as_ref()
        .context("Plugin has no default page")?;
    ensure!(
        core.supports_pages && core.adapter_id == template.adapter_id,
        "The plugin page is unavailable for this device"
    );
    let mut page = core
        .adapter
        .get()
        .map(|adapter| adapter.new_page(&template.name))
        .unwrap_or_else(|| alchemy_device_api::default_page(&template.name, &core.definition()));
    for key in &mut page.keys {
        key.text.clear();
    }
    for item in &template.keys {
        if let Some(action_id) = &item.action_id {
            let binding = page
                .bindings
                .iter_mut()
                .find(|binding| {
                    binding.control_id == item.key.to_string()
                        && matches!(binding.trigger, alchemy_device_api::InputTrigger::Press)
                })
                .context("Template action does not refer to a button")?;
            binding.action = KeyAction::Plugin {
                plugin_id: manifest.id.clone(),
                action_id: action_id.clone(),
            };
        }
        if item.icon_id.is_some()
            || item.widget_id.is_some()
            || !item.label.is_empty()
            || item.background.is_some()
        {
            ensure!(
                core.layout.display_keys.contains(&item.key),
                "Template requires a display key"
            );
            let visual = page
                .keys
                .iter_mut()
                .find(|key| key.key == item.key)
                .context("Display key missing")?;
            visual.text.clone_from(&item.label);
            visual.content_mode = None;
            if let Some(background) = &item.background {
                visual.background.clone_from(background);
            }
            visual.plugin_icon = item.icon_id.as_ref().map(|icon_id| PluginIconRef {
                plugin_id: manifest.id.clone(),
                icon_id: icon_id.clone(),
            });
            if let Some(widget_id) = &item.widget_id {
                let definition = manifest
                    .widgets
                    .iter()
                    .find(|widget| &widget.id == widget_id)
                    .context("Template widget is missing")?;
                visual.widget = Some(WidgetBinding {
                    plugin_id: manifest.id.clone(),
                    widget_id: widget_id.clone(),
                    source_id: None,
                    source_name: None,
                    presentation_id: None,
                    style: definition.default_style.clone(),
                });
            }
        }
    }
    Ok(page)
}

#[cfg(all(test, feature = "device-m18"))]
mod tests {
    use super::*;

    #[test]
    fn plugin_template_creates_independent_m18_pages_with_navigation() {
        let root =
            std::env::temp_dir().join(format!("alchemy-plugin-page-{}", uuid::Uuid::new_v4()));
        let core = crate::core::Core::new_test_device(root.clone()).unwrap();
        let manifest: PluginManifest =
            serde_json::from_str(include_str!("../tests/fixtures/bound-action-plugin.json")).unwrap();
        crate::plugins::validate_manifest(&manifest).unwrap();
        let page = default_page(&core, &manifest).unwrap();
        assert_ne!(page.id, default_page(&core, &manifest).unwrap().id);
        assert_eq!(page.name, "Voice");
        assert_eq!(
            page.bindings
                .iter()
                .filter_map(|binding| {
                    match &binding.action {
                        KeyAction::Plugin {
                            plugin_id,
                            action_id,
                        } => {
                            assert_eq!(plugin_id, &manifest.id);
                            Some((binding.control_id.as_str(), action_id.as_str()))
                        }
                        _ => None,
                    }
                })
                .collect::<Vec<_>>(),
            [("7", "mute"), ("8", "ptt"), ("9", "deafen")]
        );
        assert!(matches!(page.bindings[16].action, KeyAction::Home));
        assert!(page.keys[2].widget.is_some());
        assert!(page.keys[7].plugin_icon.is_some());
        assert_eq!(
            page.keys.iter().filter(|key| key.widget.is_some()).count(),
            4
        );
        {
            let mut core_state = core.inner.lock().unwrap();
            core_state.snapshot.config.pages = vec![page.clone()];
            core_state.snapshot.active_page = page.id;
            core_state
                .paths
                .insert("m18-test".into(), "test-path".into());
            core_state.connection_epoch = 1;
        }
        let mut actions = core.plugin_actions.subscribe();
        core.input_event("m18-test", "test-path", 1, 8, true);
        let press = actions.try_recv().unwrap();
        assert_eq!(press.phase, Phase::Press);
        assert_eq!(press.action_id, "ptt");
        core.input_event("m18-test", "test-path", 1, 8, true);
        assert!(actions.try_recv().is_err());
        core.input_event("m18-test", "test-path", 1, 8, false);
        let release = actions.try_recv().unwrap();
        assert_eq!(release.phase, Phase::Release);
        assert_eq!(release.invocation_id, press.invocation_id);
        drop(core);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancelling_a_page_drops_queued_presses_but_preserves_the_matching_release() {
        let generation = Arc::new(AtomicU64::new(0));
        let press = ActionEvent::press("plugin".into(), "ptt".into(), generation.clone());
        assert!(press.is_current());
        generation.fetch_add(1, Ordering::Release);
        assert!(!press.is_current());
        let id = press.invocation_id;
        let release = press.end(Phase::Cancel);
        assert!(release.is_current());
        assert_eq!(release.invocation_id, id);
    }
}
