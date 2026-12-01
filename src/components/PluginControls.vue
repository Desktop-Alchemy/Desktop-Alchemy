<script setup lang="ts">
import { pluginName } from "../plugin-labels";
import UiFailure from "./UiFailure.vue";
import { t, errorText } from "../i18n";

import { ref, computed, nextTick } from "vue";
import { open } from "@tauri-apps/plugin-dialog";
import { useDesktopAlchemy } from "../store";
import type { PluginInfo, PluginPackageSummary } from "../bindings";
import { statusLabels } from "../labels";
import AppDialog from "./AppDialog.vue";
import AppIcon from "./AppIcon.vue";
import AppSelect from "./AppSelect.vue";
import DynamicPagePicker from "./DynamicPagePicker.vue";
import McpControls from "./McpControls.vue";

const w = useDesktopAlchemy();
const choosing = ref(false);
const review = ref<{
  path: string | null;
  summary: PluginPackageSummary;
} | null>(null);
const uninstall = ref<{ id: string; name: string } | null>(null);
const pageTarget = ref<{ plugin: PluginInfo; profileId: string } | null>(null);
const addingPage = ref(false);
const dynamicPlugin = ref<string>();
const emit = defineEmits<{
  openDynamicPage: [profileId: string, pageId: string];
}>();
function openDynamicPage(profileId: string, pageId: string) {
  dynamicPlugin.value = undefined;
  emit("openDynamicPage", profileId, pageId);
}
const missing = computed(() =>
  w.state.config.managed_plugin_ids.filter(
    (id) => !w.state.plugins.some((p) => p.manifest.id === id),
  ),
);
const trigger = ref<HTMLElement>();
const busy = () => choosing.value || addingPage.value || w.pending > 0;
const disabled = (plugin: PluginInfo) =>
  w.state.config.disabled_plugins.includes(plugin.manifest.id);
function label(plugin: PluginInfo) {
  if (["running", "starting", "stopping", "error"].includes(plugin.status))
    return statusLabels[plugin.status];
  return disabled(plugin) ? t("ui.disabled") : t("ui.enabledNotRunning");
}
function connectionState(plugin: PluginInfo) {
  return w.widgetSamples.find(
    (sample) =>
      sample.plugin_id === plugin.manifest.id &&
      sample.data.widget_id === "connection" &&
      sample.data.valid,
  )?.data.value;
}
const authorizationLabels: Record<string, string> = {
  Unauthorized: "ui.pluginUnauthorized",
  Authorizing: "ui.pluginAuthorizing",
  Authorized: "ui.pluginAuthorized",
  Refreshing: "ui.pluginRefreshing",
  Reauthorize: "ui.pluginReauthorize",
  "Upgrade grant": "ui.pluginReauthorize",
  "Authorization failed": "ui.pluginAuthorizationFailed",
  Offline: "ui.pluginConnectionUnavailable",
  Unavailable: "ui.pluginConnectionUnavailable",
  Revoking: "ui.pluginRevoking",
  "Revoke failed": "ui.pluginRevokeFailed",
  "Storage error": "ui.pluginCredentialError",
};
function authorizationLabel(plugin: PluginInfo) {
  const state = connectionState(plugin);
  const key = state ? authorizationLabels[state] : undefined;
  return key ? t(key) : (state ?? "");
}
function pageProfiles(plugin: PluginInfo) {
  return w.workspace.devices.filter(
    (profile) =>
      profile.adapter_id === plugin.manifest.default_page?.adapter_id &&
      profile.definition.supports_pages &&
      !profile.config_error &&
      profile.state.config.pages.length < 200,
  );
}
async function offerPluginPage(plugin: PluginInfo) {
  const profiles = pageProfiles(plugin);
  if (busy() || !profiles.length) return;
  trigger.value = document.activeElement as HTMLElement;
  if (profiles.length === 1) {
    await addPluginPage(plugin.manifest.id, profiles[0].profile_id);
    return;
  }
  pageTarget.value = {
    plugin,
    profileId:
      profiles.find((profile) => profile.profile_id === w.selectedProfileId)
        ?.profile_id ?? profiles[0].profile_id,
  };
}
async function addPluginPage(id: string, profileId: string) {
  if (addingPage.value) return;
  addingPage.value = true;
  try {
    await w.addPluginPage(id, profileId);
  } finally {
    addingPage.value = false;
    if (pageTarget.value) await close();
  }
}
async function choose(example = false) {
  if (busy()) return;
  trigger.value = document.activeElement as HTMLElement;
  choosing.value = true;
  try {
    const path = example
      ? null
      : await open({
          title: t("ui.importPluginPackage"),
          multiple: false,
          filters: [
            {
              name: t("ui.desktopAlchemyPluginPackage"),
              extensions: ["m18plugin"],
            },
          ],
        });
    if (!example && typeof path !== "string") return;
    const summary = await w.inspectPluginPackage(path as string | null);
    if (summary) review.value = { path: path as string | null, summary };
  } catch (e) {
    w.error = errorText(e);
  } finally {
    choosing.value = false;
  }
}
async function close() {
  if (busy()) return;
  review.value = null;
  uninstall.value = null;
  pageTarget.value = null;
  await nextTick();
  trigger.value?.focus({ preventScroll: true });
}
async function install() {
  if (!review.value || busy()) return;
  const result = await w.installPluginPackage(
    review.value.path,
    review.value.summary.fingerprint,
  );
  if (result) await close();
}
function askUninstall(id: string, name: string) {
  trigger.value = document.activeElement as HTMLElement;
  uninstall.value = { id, name };
}
async function remove() {
  if (!uninstall.value || busy()) return;
  // call returns null on successful unit replies, undefined on failure.
  const result = await w.removePlugin(uninstall.value.id);
  if (result !== undefined) await close();
}
</script>

<template>
  <div class="page-heading">
    <div>
      <p class="eyebrow">{{ t("ui.localServices") }}</p>
      <h1>{{ t("ui.localExtensions") }}</h1>
    </div>
    <div class="button-row">
      <button
        class="secondary"
        :disabled="!w.desktop || busy()"
        @click="choose(true)"
      >
        {{ t("ui.addBuiltInExample") }}
      </button>
      <button
        class="primary"
        :disabled="!w.desktop || busy()"
        @click="choose()"
      >
        {{ t("ui.importPluginPackage") }}
      </button>
    </div>
  </div>
  <McpControls />
  <div class="notice">{{ t("ui.pluginsRunWithYourUserPermissions") }}</div>
  <p v-if="choosing" role="status" class="helper">
    {{ t("ui.checkingPluginPackage") }}
  </p>
  <section
    v-if="!w.state.plugins.length && !missing.length"
    class="panel empty-state"
  >
    <div class="empty-icon"><AppIcon name="extensions" :size="44" /></div>
    <h2>{{ t("ui.noPluginsAdded") }}</h2>
    <p>{{ t("ui.importAnM18pluginPackageOrAdd") }}</p>
  </section>
  <section
    v-for="plugin in w.state.plugins"
    :key="plugin.manifest.id"
    class="panel plugin-panel"
  >
    <div class="panel-heading">
      <div>
        <h2>
          {{ pluginName(plugin.manifest) }}
          <span class="version">{{ plugin.manifest.version }}</span>
        </h2>
        <p class="helper">
          {{ plugin.built_in ? t("ui.builtInPlugin") : t("ui.installed") }} ·
          {{ plugin.manifest.id }}
        </p>
      </div>
      <span class="badge" :class="plugin.status">{{
        plugin.manifest.executable ? label(plugin) : t("ui.iconPack")
      }}</span>
    </div>
    <p v-if="plugin.manifest.id === 'dev.masterain.counter'" class="helper">
      {{ t("ui.key1CountKey2Next") }}
    </p>
    <div class="permission-list">
      <span
        v-for="permission in plugin.manifest.permissions"
        :key="permission"
        class="tag"
        >{{ permission }}</span
      >
    </div>
    <p v-if="plugin.manifest.icons?.length" class="helper">
      {{ t("phrases.includedIcons", { count: plugin.manifest.icons.length }) }}
    </p>
    <UiFailure
      v-if="plugin.error"
      :detail="plugin.error"
      :message="plugin.ui_message"
    />
    <p v-if="plugin.manifest.widgets.length" class="helper">
      {{ t("ui.runsWhenEnabledAndReferencedBy") }}
    </p>
    <div class="button-row">
      <template
        v-if="
          plugin.manifest.connection_controls && plugin.status === 'running'
        "
      >
        <span v-if="authorizationLabel(plugin)" class="badge" role="status">{{
          authorizationLabel(plugin)
        }}</span>
        <button
          :disabled="
            busy() ||
            [
              'Authorized',
              'Authorizing',
              'Refreshing',
              'Revoking',
              'Revoke failed',
              'Offline',
              'Unavailable',
            ].includes(connectionState(plugin) ?? '')
          "
          @click="w.setPluginConnection(plugin.manifest.id, true)"
        >
          {{ t("ui.authorizePlugin", { name: pluginName(plugin.manifest) }) }}
        </button>
        <button
          :disabled="
            busy() ||
            ['Unauthorized', 'Revoking', 'Reauthorize'].includes(
              connectionState(plugin) ?? '',
            )
          "
          @click="w.setPluginConnection(plugin.manifest.id, false)"
        >
          {{ t("ui.revokePluginAuthorization") }}
        </button>
      </template>
      <button
        v-if="plugin.manifest.dynamic_pages?.length"
        :disabled="busy() || !w.desktop"
        @click="dynamicPlugin = plugin.manifest.id"
      >
        {{
          t("ui.addPluginDynamicPage", { plugin: pluginName(plugin.manifest) })
        }}
      </button>
      <button
        v-if="plugin.manifest.default_page"
        :disabled="busy() || !w.desktop || !pageProfiles(plugin).length"
        @click="offerPluginPage(plugin)"
      >
        {{ t("ui.addPluginPage", { name: plugin.manifest.default_page.name }) }}
      </button>
      <button
        v-if="plugin.manifest.executable"
        class="primary"
        :disabled="
          busy() ||
          ['starting', 'stopping', 'running'].includes(plugin.status) ||
          (!disabled(plugin) &&
            plugin.manifest.widgets.length > 0 &&
            plugin.status !== 'error')
        "
        @click="w.setPluginEnabled(plugin.manifest.id, true)"
      >
        {{
          plugin.status === "error" && !disabled(plugin)
            ? t("ui.retry")
            : disabled(plugin)
              ? t("ui.enable")
              : plugin.manifest.widgets.length
                ? t("ui.enabled")
                : t("ui.start")
        }}
      </button>
      <button
        v-if="plugin.manifest.executable"
        :disabled="
          busy() ||
          plugin.status === 'stopping' ||
          (disabled(plugin) && plugin.status !== 'error')
        "
        @click="w.setPluginEnabled(plugin.manifest.id, false)"
      >
        {{
          disabled(plugin) && plugin.status === "error"
            ? t("ui.retryDisabling")
            : t("ui.disable")
        }}
      </button>
      <button
        v-if="!plugin.built_in"
        class="quiet danger"
        :disabled="busy() || plugin.status === 'stopping'"
        @click="askUninstall(plugin.manifest.id, pluginName(plugin.manifest))"
      >
        {{ t("ui.uninstall") }}
      </button>
    </div>
  </section>
  <section v-for="id in missing" :key="id" class="panel plugin-panel">
    <div class="panel-heading">
      <h2>{{ id }}</h2>
      <span class="badge error">{{ t("ui.pluginUnavailable") }}</span>
    </div>
    <p class="helper">{{ t("ui.pluginFilesAreMissingOrDamaged") }}</p>
    <button
      class="quiet danger"
      :disabled="busy()"
      @click="askUninstall(id, id)"
    >
      {{ t("ui.uninstall") }}
    </button>
  </section>
  <DynamicPagePicker
    v-if="dynamicPlugin"
    :plugin-id="dynamicPlugin"
    @close="dynamicPlugin = undefined"
    @saved="openDynamicPage"
  />
  <AppDialog
    v-if="pageTarget"
    :title="
      t('ui.addPluginPage', {
        name:
          pageTarget.plugin.manifest.default_page?.name ??
          pluginName(pageTarget.plugin.manifest),
      })
    "
    @close="close"
  >
    <label>
      {{ t("ui.pluginPageTarget") }}
      <AppSelect
        v-model="pageTarget.profileId"
        :aria-label="t('ui.pluginPageTarget')"
        :options="
          pageProfiles(pageTarget.plugin).map((profile) => ({
            value: profile.profile_id,
            label: profile.name,
          }))
        "
      />
    </label>
    <div class="button-row">
      <button :disabled="addingPage" @click="close">
        {{ t("ui.cancel") }}
      </button>
      <button
        class="primary"
        :disabled="
          busy() ||
          !pageProfiles(pageTarget.plugin).some(
            (profile) => profile.profile_id === pageTarget?.profileId,
          )
        "
        @click="
          addPluginPage(pageTarget.plugin.manifest.id, pageTarget.profileId)
        "
      >
        {{
          t("ui.addPluginPage", {
            name:
              pageTarget.plugin.manifest.default_page?.name ??
              pluginName(pageTarget.plugin.manifest),
          })
        }}
      </button>
    </div>
  </AppDialog>
  <AppDialog
    v-if="review"
    :title="
      review.summary.installed_version === null
        ? t('ui.installPlugin')
        : t('ui.replacePlugin')
    "
    @close="close"
  >
    <dl class="plugin-summary">
      <dt>{{ t("ui.plugin") }}</dt>
      <dd>{{ pluginName(review.summary.manifest) }}</dd>
      <dt>{{ t("ui.identifier") }}</dt>
      <dd>{{ review.summary.manifest.id }}</dd>
      <dt>{{ t("ui.version") }}</dt>
      <dd>
        {{
          review.summary.installed_version
            ? `${review.summary.installed_version} → `
            : ""
        }}{{ review.summary.manifest.version }}
      </dd>
      <dt>{{ t("ui.permissions") }}</dt>
      <dd>
        {{
          review.summary.manifest.permissions.join(t("app.listSeparator")) ||
          t("ui.none")
        }}
      </dd>
      <dt>{{ t("ui.installedSize") }}</dt>
      <dd>{{ (review.summary.total_bytes / 1024 / 1024).toFixed(1) }} MiB</dd>
    </dl>
    <p>
      {{
        review.summary.installed_version === null
          ? t("ui.disabledByDefaultAfterInstallationEnable")
          : t("ui.replacementStopsTheOldProcessAnd")
      }}
    </p>
    <p v-if="w.error" role="alert" class="error-text">{{ w.error }}</p>
    <div class="button-row dialog-actions">
      <button data-cancel :disabled="busy()" @click="close">
        {{ t("ui.cancel") }}</button
      ><button class="primary" :disabled="busy()" @click="install">
        {{
          w.pending
            ? t("ui.installing")
            : review.summary.installed_version === null
              ? t("ui.install")
              : t("ui.confirmReplacement")
        }}
      </button>
    </div>
  </AppDialog>
  <AppDialog v-if="uninstall" :title="t('ui.uninstallPlugin')" @close="close">
    <p>{{ t("phrases.uninstallPlugin", { name: uninstall.name }) }}</p>
    <p class="helper">{{ t("ui.pageBindingsAreRetainedAndCan") }}</p>
    <p v-if="w.error" role="alert" class="error-text">{{ w.error }}</p>
    <div class="button-row dialog-actions">
      <button data-cancel :disabled="busy()" @click="close">
        {{ t("ui.cancel") }}</button
      ><button class="danger" :disabled="busy()" @click="remove">
        {{ t("ui.confirmUninstall") }}
      </button>
    </div>
  </AppDialog>
</template>

<style scoped>
.plugin-summary {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  gap: 10px 20px;
  font-size: 13px;
}
.plugin-summary dt {
  color: var(--subtle);
}
.plugin-summary dd {
  margin: 0;
  overflow-wrap: anywhere;
}
</style>
