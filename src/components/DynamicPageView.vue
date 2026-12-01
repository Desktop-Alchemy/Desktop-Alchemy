<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import type { DynamicGrantView, Page } from "../bindings";
import { useDesktopAlchemy } from "../store";
import { t } from "../i18n";
import AppDialog from "./AppDialog.vue";

const props = defineProps<{ profileId: string; page: Page }>();
const emit = defineEmits<{ changeOwner: [] }>();
const w = useDesktopAlchemy();
const grant = ref<DynamicGrantView>();
const checking = ref(true);
const busy = ref(false);
const pending = ref<"content" | "auto" | null>(null);
const frames = ref<Record<number, string>>({});
const provider = computed(() =>
  w.state.plugins.find(
    ({ manifest }) => manifest.id === props.page.dynamic?.plugin_id,
  ),
);
const template = computed(() =>
  provider.value?.manifest.dynamic_pages?.find(
    ({ id }) => id === props.page.dynamic?.template_id,
  ),
);
const name = computed(
  () => provider.value?.manifest.name ?? props.page.dynamic?.plugin_id ?? "",
);
const scope = computed(() => ({
  plugin: name.value,
  page: props.page.name,
  device:
    w.workspace.devices.find((entry) => entry.profile_id === props.profileId)
      ?.name ?? props.profileId,
}));
let request = 0;
let frameRequest = false;
async function refreshGrant() {
  const revision = ++request;
  const current = props.page.id;
  const result = await w.getDynamicGrants(props.profileId);
  if (revision === request) {
    grant.value = result?.find((item) => item.page_id === current);
    checking.value = result === undefined;
    if (!grant.value?.content) frames.value = {};
  }
}
watch(
  [
    () => props.profileId,
    () => props.page.id,
    () => props.page.dynamic?.plugin_id,
    () => props.page.dynamic?.template_id,
  ],
  () => {
    grant.value = undefined;
    checking.value = true;
    frames.value = {};
    pending.value = null;
    void refreshGrant();
  },
  { immediate: true },
);
watch(
  () => provider.value?.manifest.version,
  () => void refreshGrant(),
);
async function refreshFrame() {
  if (!grant.value?.content || frameRequest) return;
  frameRequest = true;
  const revision = request;
  try {
    const data = await w.previewDynamicPage(props.profileId, props.page.id);
    if (data !== undefined && revision === request && grant.value?.content)
      frames.value = Object.fromEntries(data);
  } finally {
    frameRequest = false;
  }
}
const timer = setInterval(() => void refreshFrame(), 800);
onBeforeUnmount(() => {
  request++;
  clearInterval(timer);
});
async function change(content: boolean, autoEnter: boolean) {
  const owner = props.page.dynamic;
  if (busy.value || !owner) return;
  busy.value = true;
  try {
    if (
      (await w.setDynamicGrant(
        props.profileId,
        props.page.id,
        owner,
        content,
        autoEnter,
      )) !== undefined
    ) {
      pending.value = null;
      await refreshGrant();
    }
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <div class="dynamic-page-view">
    <div class="dynamic-preview" :aria-label="t('ui.configurationPreview')">
      <div v-for="key in 15" :key="key">
        <img v-if="frames[key]" :src="frames[key]" alt="" />
      </div>
    </div>
    <p class="helper" v-if="!Object.keys(frames).length">
      {{ t("ui.dynamicPageNoPreview") }}
    </p>
    <div class="button-row">
      <span class="badge">{{ name }}</span>
      <span v-if="!template" class="badge error">{{
        t("ui.pluginUnavailable")
      }}</span>
      <span v-else-if="!grant?.content" class="badge">{{
        t("ui.dynamicPagePendingGrant")
      }}</span>
    </div>
    <div class="button-row">
      <button
        v-if="grant?.content"
        :disabled="busy"
        @click="change(false, false)"
      >
        {{ t("ui.dynamicPageRevoke") }}
      </button>
      <button
        v-else
        :disabled="busy || checking || !template"
        @click="pending = 'content'"
      >
        {{ t("ui.dynamicPageAuthorize") }}
      </button>
      <button
        v-if="grant?.auto_enter"
        :disabled="busy"
        @click="change(true, false)"
      >
        {{ t("ui.dynamicPageDisableAuto") }}
      </button>
      <button
        v-else-if="grant?.content && template?.auto_enter_description"
        :disabled="busy"
        @click="pending = 'auto'"
      >
        {{ t("ui.dynamicPageAllowAuto") }}
      </button>
      <button :disabled="busy" @click="emit('changeOwner')">
        {{ t("ui.dynamicPageChangeOwner") }}
      </button>
    </div>
    <AppDialog
      v-if="pending"
      :title="
        t(
          pending === 'auto'
            ? 'ui.dynamicPageAllowAuto'
            : 'ui.dynamicPageAuthorize',
        )
      "
      @close="!busy && (pending = null)"
    >
      <p>
        {{
          t(
            pending === "auto"
              ? "ui.dynamicPageConfirmAuto"
              : "ui.dynamicPageConfirmContent",
            scope,
          )
        }}
      </p>
      <p v-if="pending === 'auto' && template?.auto_enter_description">
        {{ template.auto_enter_description }}
      </p>
      <div class="button-row dialog-actions">
        <button :disabled="busy" @click="pending = null">
          {{ t("ui.cancel") }}
        </button>
        <button
          class="primary"
          :disabled="busy"
          @click="change(true, pending === 'auto')"
        >
          {{ t("ui.confirmAction") }}
        </button>
      </div>
    </AppDialog>
  </div>
</template>

<style scoped>
.dynamic-preview {
  display: grid;
  gap: 0.25rem;
  grid-template-columns: repeat(5, minmax(0, 1fr));
  max-width: 28rem;
  margin: 0.75rem auto;
}
.dynamic-preview > div {
  aspect-ratio: 1;
  border-radius: 0.3rem;
  background: var(--surface-muted, #242632);
  overflow: hidden;
}
.dynamic-preview img {
  width: 100%;
  height: 100%;
  display: block;
}
.dynamic-page-view .button-row {
  margin-top: 0.65rem;
}
</style>
