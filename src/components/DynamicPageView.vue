<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";
import type { DynamicGrantView, DynamicPagePreview, Page } from "../bindings";
import { useDesktopAlchemy } from "../store";
import { t } from "../i18n";
import { pluginActionName } from "../plugin-labels";
import AppDialog from "./AppDialog.vue";

const props = defineProps<{ profileId: string; page: Page }>();
const emit = defineEmits<{ changeOwner: [] }>();
const w = useDesktopAlchemy();
const grant = ref<DynamicGrantView>();
const checking = ref(true);
const busy = ref(false);
const pending = ref<"content" | "auto" | null>(null);
const frame = ref<DynamicPagePreview | null>(null);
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
    if (!grant.value?.content) frame.value = null;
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
    frame.value = null;
    pending.value = null;
    void refreshGrant();
  },
  { immediate: true },
);
watch(
  () => provider.value?.manifest.version,
  () => {
    frame.value = null;
    void refreshGrant();
  },
);
async function refreshFrame() {
  if (!grant.value?.content || frameRequest) return;
  frameRequest = true;
  const revision = request;
  try {
    const data = await w.previewDynamicPage(props.profileId, props.page.id);
    if (data !== undefined && revision === request && grant.value?.content)
      frame.value = data;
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
      </component>
    </div>
    <p class="helper" v-if="!frame?.tiles.length">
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
.dynamic-preview .dynamic-tile {
  aspect-ratio: 1;
  border-radius: 0.3rem;
  background: var(--surface-muted, #242632);
  overflow: hidden;
}
.dynamic-preview button.dynamic-tile {
  border: 0;
  padding: 0;
  min-width: 0;
  cursor: pointer;
}
.dynamic-preview button.dynamic-tile:hover {
  filter: brightness(1.18);
}
.dynamic-preview button.dynamic-tile:focus-visible {
  outline: 2px solid var(--focus, #8c97ff);
  outline-offset: 1px;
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
