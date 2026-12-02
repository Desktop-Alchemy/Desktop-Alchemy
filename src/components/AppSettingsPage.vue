<script setup lang="ts">
import { onMounted, ref, watch } from "vue";
import { t } from "../i18n";
import { useDesktopAlchemy } from "../store";
import AppIcon from "./AppIcon.vue";
import AppSelect from "./AppSelect.vue";
import AppSwitch from "./AppSwitch.vue";
import AppAboutSettings from "./AppAboutSettings.vue";
import BackupControls from "./BackupControls.vue";

const w = useDesktopAlchemy();
const sections = [
  { id: "general", label: "ui.settingsGeneral", icon: "settings" },
  { id: "backup", label: "ui.configurationBackup", icon: "export" },
  { id: "about", label: "ui.settingsAbout", icon: "info" },
] as const;
const section = ref<(typeof sections)[number]>(sections[0]);
const heading = ref<HTMLElement>();

onMounted(() => heading.value?.focus({ preventScroll: true }));
watch(
  section,
  (next) => {
    if (next.id === "general") void w.updateLoginStartup();
  },
  { immediate: true },
);
</script>

<template>
  <div class="settings-page">
    <h1 ref="heading" tabindex="-1">{{ t("ui.appSettings") }}</h1>
    <div class="settings-layout">
      <nav class="settings-navigation" :aria-label="t('ui.settingsSections')">
        <button
          v-for="item in sections"
          :key="item.id"
          type="button"
          :aria-current="section.id === item.id ? 'page' : undefined"
          @click="section = item"
        >
          <AppIcon :name="item.icon" :size="18" />
          {{ t(item.label) }}
        </button>
      </nav>
      <section
        class="settings-section"
        aria-labelledby="settings-section-heading"
      >
        <h2 id="settings-section-heading">{{ t(section.label) }}</h2>
        <template v-if="section.id === 'general'">
          <div class="settings-row">
            <div id="settings-language" class="settings-label">
              {{ t("app.language") }}
            </div>
            <AppSelect
              aria-labelledby="settings-language"
              :model-value="w.language.preference"
              :options="[
                { value: 'system', label: t('app.system') },
                { value: 'zh-CN', label: t('app.chinese') },
                { value: 'en', label: 'English' },
              ]"
              :disabled="w.languageSaving"
              @change="w.setLanguage"
            />
          </div>
          <div class="settings-row">
            <div>
              <div class="settings-label">{{ t("ui.loginStartup") }}</div>
              <p id="settings-login-startup-help">
                {{ t("ui.loginStartupHelp") }}
              </p>
            </div>
            <AppSwitch
              class="settings-switch"
              :model-value="w.loginStartupEnabled"
              :label="t('ui.loginStartup')"
              :disabled="w.loginStartupBusy || w.updateInstalling"
              aria-describedby="settings-login-startup-help"
              hide-label
              @update:model-value="w.updateLoginStartup"
            />
            <div v-if="w.loginStartupError" class="settings-row-error">
              <p class="error-text" role="alert">{{ w.loginStartupError }}</p>
              <button
                v-if="w.loginStartupEnabled === null"
                type="button"
                :disabled="w.updateInstalling"
                @click="w.updateLoginStartup()"
              >
                {{ t("ui.retry") }}
              </button>
            </div>
          </div>
          <div class="settings-row">
            <div>
              <div id="settings-close-behavior" class="settings-label">
                {{ t("ui.whenClosingTheMainWindow") }}
              </div>
              <p
                v-if="w.settings.close_behavior === 'tray'"
                id="settings-close-help"
              >
                {{ t("ui.keyActionsAndDeviceControlsKeep") }}
              </p>
            </div>
            <AppSelect
              aria-labelledby="settings-close-behavior"
              :aria-describedby="
                w.settings.close_behavior === 'tray'
                  ? 'settings-close-help'
                  : undefined
              "
              :model-value="w.settings.close_behavior"
              :options="[
                { value: 'tray', label: t('ui.minimizeToTray') },
                { value: 'exit', label: t('ui.quitApp') },
              ]"
              :disabled="!w.desktop || w.pending > 0"
              @change="w.setAppSettings({ close_behavior: $event })"
            />
          </div>
        </template>
        <BackupControls
          v-else-if="section.id === 'backup'"
          :key="w.exitRequested"
        />
        <AppAboutSettings v-else-if="section.id === 'about'" />
        <p
          v-if="section.id !== 'about' && w.error"
          class="settings-error error-text"
          role="alert"
        >
          {{ w.error }}
        </p>
      </section>
    </div>
  </div>
</template>

<style scoped>
.settings-page {
  width: min(100%, 920px);
  margin: 4px auto 0;
  container-type: inline-size;
}
.settings-layout {
  display: grid;
  grid-template-columns: 194px minmax(0, 1fr);
  gap: 28px;
  margin-top: 24px;
}
.settings-navigation {
  display: flex;
  flex-direction: column;
  align-items: stretch;
  gap: 5px;
  padding-right: 16px;
  border-right: 1px solid var(--border);
}
.settings-navigation button {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 38px;
  padding: 8px 10px;
  border-color: transparent;
  background: transparent;
  color: var(--subtle);
  text-align: left;
  white-space: normal;
}
.settings-navigation button[aria-current="page"] {
  background: var(--primary-soft);
  color: var(--primary-text);
}
.settings-section h2 {
  margin: 7px 0 12px;
  font-size: 18px;
}
.settings-row {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(175px, 220px);
  align-items: center;
  gap: 10px 20px;
  padding: 14px 0;
  border-top: 1px solid var(--border);
}
.settings-label {
  font-weight: 600;
}
.settings-switch {
  justify-self: start;
}
.settings-row-error {
  grid-column: 1 / -1;
  display: flex;
  align-items: center;
  gap: 10px;
}
.settings-row p,
.settings-error {
  margin-top: 4px;
}
@container (max-width: 780px) {
  .settings-layout {
    grid-template-columns: minmax(0, 1fr);
    gap: 16px;
  }
  .settings-navigation {
    flex-direction: row;
    flex-wrap: wrap;
    padding: 0 0 12px;
    border-right: 0;
    border-bottom: 1px solid var(--border);
  }
}
</style>
