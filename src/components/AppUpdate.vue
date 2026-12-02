<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import MarkdownIt from "markdown-it";
import { language, t } from "../i18n";
import { useDesktopAlchemy } from "../store";
import AppDialog from "./AppDialog.vue";
import AppIcon from "./AppIcon.vue";
import AppSwitch from "./AppSwitch.vue";
import UpdateActions from "./UpdateActions.vue";

const props = defineProps<{ titlebar?: boolean }>();
const w = useDesktopAlchemy();
const detailsOpen = ref(false);
const trigger = ref<HTMLButtonElement>();
const notesHeading = ref<HTMLHeadingElement>();
const markdown = new MarkdownIt({ html: false });
markdown.validateLink = (value) => {
  try {
    const url = new URL(value);
    return url.protocol === "https:" && !url.username && !url.password;
  } catch {
    return false;
  }
};
markdown.renderer.rules.image = (tokens, index) =>
  markdown.utils.escapeHtml(tokens[index].content);

const status = computed(() => w.appUpdate);
const phase = computed(() => status.value?.phase ?? "idle");
const release = computed(() => status.value?.release);
const backgroundTransfer = computed(
  () => phase.value === "downloading" || phase.value === "verifying",
);
const busy = computed(
  () =>
    w.updateAction ||
    backgroundTransfer.value ||
    phase.value === "checking" ||
    phase.value === "installing",
);
const showIndicator = computed(
  () =>
    !!release.value &&
    (phase.value === "available" ||
      phase.value === "ready" ||
      !!status.value?.failure),
);
const heading = computed(() =>
  t(`updates.${phase.value === "idle" ? "title" : phase.value}`),
);
const description = computed(() =>
  release.value
    ? t("updates.release_description", {
        version: release.value.tag,
        current: status.value?.current_version,
      })
    : "",
);
const notes = computed(() => markdown.render(release.value?.notes ?? ""));
const preferences = computed(() => status.value?.preferences);
const error = computed(
  () =>
    w.updateActionError ||
    (status.value?.failure ? t(`updates.${status.value.failure}_failed`) : ""),
);
const size = computed(() =>
  release.value?.size
    ? new Intl.NumberFormat(language.locale, {
        style: "unit",
        unit: "megabyte",
        maximumFractionDigits: 1,
      }).format(release.value.size / 1_000_000)
    : "",
);
const progress = computed(() =>
  release.value?.size && phase.value === "downloading"
    ? Math.min(
        100,
        Math.floor(
          (100 * (status.value?.downloaded ?? 0)) / release.value.size,
        ),
      )
    : undefined,
);

function closeDetails() {
  detailsOpen.value = false;
  void nextTick(() => trigger.value?.focus({ preventScroll: true }));
}

watch(
  () => release.value?.version,
  (version, previous) => {
    if (version !== previous && detailsOpen.value) closeDetails();
  },
);

async function openDetails() {
  detailsOpen.value = true;
  await nextTick();
  notesHeading.value?.focus({ preventScroll: true });
}

function openNotesLink(event: MouseEvent) {
  const href = (event.target as HTMLElement).closest("a")?.getAttribute("href");
  if (!href) return;
  event.preventDefault();
  if (markdown.validateLink(href)) void w.openAppUpdateLink(href);
}
</script>

<template>
  <button
    v-if="titlebar && (showIndicator || detailsOpen)"
    ref="trigger"
    type="button"
    class="titlebar-button update-indicator"
    :aria-label="heading"
    :title="heading"
    @mousedown.stop
    @click="openDetails"
  >
    <AppIcon name="download" :size="17" />
  </button>

  <section
    v-if="!props.titlebar && w.desktop"
    class="update-card"
    :aria-label="t('updates.title')"
  >
    <div aria-live="polite">
      <h3>{{ heading }}</h3>
      <p v-if="description">{{ description }}</p>
      <p v-else-if="!status?.can_check && phase === 'idle'">
        {{ t("updates.unavailable") }}
      </p>
    </div>
    <div v-if="preferences && status?.can_check" class="update-preferences">
      <AppSwitch
        :label="t('updates.auto_download')"
        :model-value="preferences.auto_download"
        :disabled="busy"
        @update:model-value="
          w.setAppUpdatePreferences({ ...preferences, auto_download: $event })
        "
      />
      <AppSwitch
        :label="t('updates.on_metered')"
        :model-value="preferences.auto_download_on_metered"
        :disabled="busy || !preferences.auto_download"
        @update:model-value="
          w.setAppUpdatePreferences({
            ...preferences,
            auto_download_on_metered: $event,
          })
        "
      />
    </div>
    <UpdateActions
      :busy="busy"
      :error="error"
      :size="size"
      :progress="progress"
    >
      <button v-if="release" ref="trigger" type="button" @click="openDetails">
        {{ t("updates.release_notes") }}
      </button>
      <button
        class="quiet"
        type="button"
        :disabled="busy || !status?.can_check"
        @click="w.checkAppUpdate"
      >
        {{ t("updates.check_now") }}
      </button>
    </UpdateActions>
  </section>

  <AppDialog
    v-if="detailsOpen && release"
    class="update-dialog"
    :title="heading"
    :close-disabled="w.updateInstalling"
    @close="closeDetails"
  >
    <p>{{ description }}</p>
    <div class="update-notes" @click="openNotesLink">
      <h3 ref="notesHeading" tabindex="-1">{{ t("updates.release_notes") }}</h3>
      <p v-if="release.title">{{ release.title }}</p>
      <div v-if="notes" class="release-notes" v-html="notes" />
      <p v-else>{{ t("updates.empty_notes") }}</p>
    </div>
    <UpdateActions
      class="update-dialog-actions"
      :busy="busy"
      :error="error"
      :size="size"
      :progress="progress"
      show-release
    />
  </AppDialog>
</template>

<style scoped>
button.update-indicator {
  color: var(--success);
}
.update-card {
  display: grid;
  gap: 14px;
  padding: 16px;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  background: var(--card);
}
.update-card h3 {
  margin: 0 0 4px;
  font-size: 14px;
}
.update-preferences {
  display: grid;
  gap: 8px;
}
.update-dialog {
  width: min(640px, calc(100vw - 48px));
  max-height: 85vh;
}
.update-notes {
  max-height: min(48vh, 440px);
  overflow: auto;
  overflow-wrap: anywhere;
  overscroll-behavior: contain;
}
.update-notes p {
  margin: 0 0 8px;
}
.release-notes :deep(p),
.release-notes :deep(ul),
.release-notes :deep(ol) {
  margin: 6px 0 12px;
}
.release-notes :deep(a) {
  color: var(--primary-text);
}
.release-notes :deep(pre) {
  overflow: auto;
  background: var(--muted);
  padding: 8px;
}
.update-dialog-actions {
  border-top: 1px solid var(--border);
  padding-top: 12px;
}
</style>
