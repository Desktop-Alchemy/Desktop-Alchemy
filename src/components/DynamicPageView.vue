<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, watch } from "vue";
import type { DynamicGrantView, DynamicPagePreview, Page } from "../bindings";
import { useDesktopAlchemy } from "../store";
import { t } from "../i18n";
import { pluginActionName } from "../plugin-labels";
import AppDialog from "./AppDialog.vue";
import AppIcon from "./AppIcon.vue";

const props = defineProps<{ profileId: string; page: Page }>();
const emit = defineEmits<{ changeOwner: [] }>();
const w = useDesktopAlchemy();
const grant = ref<DynamicGrantView>();
const grantStatus = ref<"checking" | "ready" | "error">("checking");
const busy = ref(false);
const pending = ref<"content" | "auto" | null>(null);
const permissionTrigger = ref<HTMLButtonElement>();
const frame = ref<DynamicPagePreview | null>();
const frameReadFailed = ref(false);
const pressing = ref(false);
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
const tiles = computed(() => Object.fromEntries(frame.value?.tiles ?? []));
const actions = computed(() => {
  const declared = provider.value?.manifest.actions ?? [];
  const labels = new Map<number, string>();
  for (const [key, id] of frame.value?.actions ?? []) {
    const definition = declared.find((action) => action.id === id);
    if (definition) labels.set(key, pluginActionName(definition));
  }
  return labels;
});
const previewMessage = computed(() => {
  if (!template.value) return t("ui.pluginUnavailable");
  if (grantStatus.value === "checking") return t("ui.dynamicPageCheckingGrant");
  if (grantStatus.value === "error") return t("ui.dynamicPageGrantReadFailed");
  if (!grant.value?.content) return t("ui.dynamicPagePendingGrant");
  if (frame.value?.tiles.length || actions.value.size) return "";
  if (frameReadFailed.value) return t("ui.previewUnavailable");
  if (frame.value === undefined) return t("ui.loadingPreview");
  return t("ui.dynamicPageNoPreview");
});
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
  grantStatus.value = "checking";
  const result = await w.getDynamicGrants(props.profileId);
  if (revision === request) {
    grant.value = result?.find((item) => item.page_id === current);
    grantStatus.value = result === undefined ? "error" : "ready";
    if (grant.value?.content) void refreshFrame();
    else frame.value = undefined;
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
    frame.value = undefined;
    frameReadFailed.value = false;
    pending.value = null;
    void refreshGrant();
  },
  { immediate: true },
);
watch(
  () => provider.value?.manifest.version,
  () => {
    frame.value = undefined;
    frameReadFailed.value = false;
    void refreshGrant();
  },
);
async function refreshFrame() {
  if (
    !template.value ||
    grantStatus.value !== "ready" ||
    !grant.value?.content ||
    frameRequest
  )
    return;
  frameRequest = true;
  const revision = request;
  try {
    const data = await w.previewDynamicPage(props.profileId, props.page.id);
    if (revision === request) {
      frameReadFailed.value = data === undefined;
      if (data !== undefined) frame.value = data;
    }
  } finally {
    frameRequest = false;
  }
}
async function press(key: number) {
  const current = frame.value;
  if (
    !current ||
    !actions.value.has(key) ||
    !grant.value?.content ||
    busy.value ||
    pressing.value
  )
    return;
  pressing.value = true;
  try {
    await w.pressDynamicPreview(
      props.profileId,
      props.page.id,
      current.revision,
      key,
    );
  } finally {
    pressing.value = false;
    void refreshFrame();
  }
}
const timer = setInterval(() => void refreshFrame(), 800);
onBeforeUnmount(() => {
  request++;
  clearInterval(timer);
});
async function cancelPermission() {
  if (busy.value) return;
  pending.value = null;
  await nextTick();
  permissionTrigger.value?.focus({ preventScroll: true });
}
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
    <figure class="dynamic-preview">
      <figcaption>{{ t("ui.configurationPreview") }}</figcaption>
      <div v-if="previewMessage" class="dynamic-preview-placeholder">
        <p role="status">{{ previewMessage }}</p>
        <button
          v-if="template && grantStatus === 'error'"
          class="quiet"
          @click="refreshGrant"
        >
          {{ t("ui.retry") }}
        </button>
      </div>
      <div v-else class="dynamic-preview-grid">
        <component
          v-for="key in 15"
          :is="actions.has(key) ? 'button' : 'div'"
          :key="key"
          class="dynamic-tile"
          v-bind="
            actions.has(key)
              ? {
                  type: 'button',
                  title: actions.get(key),
                  'aria-label': actions.get(key),
                  disabled: busy,
                  onClick: () => press(key),
                }
              : {}
          "
        >
          <img v-if="tiles[key]" :src="tiles[key]" alt="" />
          <AppIcon v-else-if="actions.has(key)" name="keyboard" :size="20" />
        </component>
      </div>
    </figure>
    <div class="dynamic-page-settings">
      <div class="button-row wrap dynamic-provider">
        <p>
          {{ t("ui.plugin") }} <strong>{{ name }}</strong>
        </p>
        <button class="quiet" :disabled="busy" @click="emit('changeOwner')">
          {{ t("ui.dynamicPageChangeOwner") }}
        </button>
      </div>
      <div
        v-if="grantStatus === 'ready' && (template || grant?.content)"
        class="button-row wrap dynamic-permissions"
      >
        <button
          v-if="!grant?.content"
          ref="permissionTrigger"
          :disabled="busy"
          @click="pending = 'content'"
        >
          {{ t("ui.dynamicPageAuthorize") }}
        </button>
        <template v-else>
          <button
            v-if="grant.auto_enter"
            :disabled="busy"
            @click="change(true, false)"
          >
            {{ t("ui.dynamicPageDisableAuto") }}
          </button>
          <button
            v-else-if="template?.auto_enter_description"
            ref="permissionTrigger"
            :disabled="busy"
            @click="pending = 'auto'"
          >
            {{ t("ui.dynamicPageAllowAuto") }}
          </button>
          <button
            class="quiet danger"
            :disabled="busy"
            @click="change(false, false)"
          >
            {{ t("ui.dynamicPageRevoke") }}
          </button>
        </template>
      </div>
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
      :close-disabled="busy"
      @close="cancelPermission"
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
        <button data-cancel :disabled="busy" @click="cancelPermission">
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
  margin: 0;
}
.dynamic-preview figcaption {
  margin-bottom: 8px;
  color: var(--subtle);
  font-size: 11px;
}
.dynamic-preview-grid,
.dynamic-preview-placeholder {
  max-width: clamp(18rem, calc(100vh - 22rem), 28rem);
  margin: 0 auto;
}
.dynamic-preview-grid {
  display: grid;
  gap: 5px;
  grid-template-columns: repeat(5, minmax(0, 1fr));
}
.dynamic-preview-placeholder {
  display: grid;
  min-height: 8rem;
  justify-items: center;
  align-content: center;
  gap: 6px;
  padding: 12px;
  border: 1px dashed var(--border);
  border-radius: 9px;
  background: var(--muted);
  text-align: center;
}
.dynamic-tile {
  display: grid;
  place-items: center;
  aspect-ratio: 1;
  border-radius: 6px;
  background: #151928;
  overflow: hidden;
}
button.dynamic-tile {
  border: 1px solid #777f9e;
  padding: 0;
  min-width: 0;
  color: #fff;
}
button.dynamic-tile:hover:not(:disabled) {
  background: #151928;
  filter: brightness(1.2);
}
button.dynamic-tile:focus-visible {
  outline-offset: 1px;
}
.dynamic-preview img {
  width: 100%;
  height: 100%;
  display: block;
}
.dynamic-page-settings {
  display: grid;
  gap: 8px;
  margin-top: 16px;
  padding-top: 10px;
  border-top: 1px solid var(--border);
}
.dynamic-provider {
  justify-content: space-between;
}
.dynamic-provider p {
  overflow-wrap: anywhere;
}
.dynamic-provider strong {
  margin-inline-start: 4px;
  color: var(--fg);
}
.dynamic-permissions button {
  white-space: normal;
}
</style>
