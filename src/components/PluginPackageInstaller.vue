<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import type { PluginPackageSummary } from "../bindings";
import { t } from "../i18n";
import { pluginName } from "../plugin-labels";
import { useDesktopAlchemy } from "../store";
import AppDialog from "./AppDialog.vue";

const w = useDesktopAlchemy();
const review = ref<{
  path: string | null;
  summary: PluginPackageSummary;
} | null>(null);
let processing = false;
let trigger: HTMLElement | null = null;

async function inspectNext() {
  if (processing || !w.pluginPackageQueue.length) return;
  processing = true;
  while (w.pluginPackageQueue.length) {
    const path = w.pluginPackageQueue.shift()!;
    trigger = document.activeElement as HTMLElement | null;
    const summary = await w.inspectPluginPackage(path);
    if (summary) {
      review.value = { path, summary };
      return;
    }
  }
  processing = false;
}

watch(() => w.pluginPackageQueue.length, inspectNext, { flush: "post" });

async function close() {
  if (w.pending > 0) return;
  review.value = null;
  await nextTick();
  trigger?.focus({ preventScroll: true });
  processing = false;
  void inspectNext();
}

async function install() {
  if (!review.value || w.pending > 0) return;
  const result = await w.installPluginPackage(
    review.value.path,
    review.value.summary.fingerprint,
  );
  if (result) await close();
}
</script>

<template>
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
      <button data-cancel :disabled="w.pending > 0" @click="close">
        {{ t("ui.cancel") }}</button
      ><button class="primary" :disabled="w.pending > 0" @click="install">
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
