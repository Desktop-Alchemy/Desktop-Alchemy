<script setup lang="ts">
import { computed, ref, watch } from "vue";
import { useDesktopAlchemy } from "../store";
import { t } from "../i18n";
import AppDialog from "./AppDialog.vue";
import AppSelect from "./AppSelect.vue";

const props = defineProps<{
  profileId?: string;
  pluginId?: string;
  pageId?: string;
}>();
const emit = defineEmits<{
  close: [];
  saved: [profileId: string, pageId: string];
}>();
const w = useDesktopAlchemy();
const profileId = ref(props.profileId ?? w.selectedProfileId);
const templateKey = ref("");
const busy = ref(false);
const plugins = computed(() =>
  w.state.plugins.filter(
    (plugin) => !props.pluginId || plugin.manifest.id === props.pluginId,
  ),
);
const profiles = computed(() =>
  w.workspace.devices.filter(
    (profile) =>
      (!props.profileId || profile.profile_id === props.profileId) &&
      profile.definition.supports_pages &&
      !profile.config_error &&
      (props.pageId || profile.state.config.pages.length < 200) &&
      plugins.value.some(({ manifest }) =>
        manifest.dynamic_pages?.some((template) =>
          template.adapter_ids.includes(profile.adapter_id),
        ),
      ),
  ),
);
watch(
  profiles,
  (options) => {
    if (!options.some((profile) => profile.profile_id === profileId.value))
      profileId.value = options[0]?.profile_id ?? "";
  },
  { immediate: true },
);
const templates = computed(() => {
  const profile = profiles.value.find(
    (entry) => entry.profile_id === profileId.value,
  );
  return plugins.value.flatMap(({ manifest }) =>
    (manifest.dynamic_pages ?? [])
      .filter(
        (item) => profile && item.adapter_ids.includes(profile.adapter_id),
      )
      .map((item) => ({
        value: manifest.id + ":" + item.id,
        label:
          item.name === manifest.name
            ? item.name
            : manifest.name + " · " + item.name,
        owner: { plugin_id: manifest.id, template_id: item.id },
      })),
  );
});
watch(
  templates,
  (options) => {
    if (!options.some((item) => item.value === templateKey.value))
      templateKey.value = options[0]?.value ?? "";
  },
  { immediate: true },
);
async function save() {
  const template = templates.value.find(
    (item) => item.value === templateKey.value,
  );
  if (!template || busy.value) return;
  const target = profileId.value;
  busy.value = true;
  try {
    const page = await w.saveDynamicPage(target, template.owner, props.pageId);
    if (page) emit("saved", target, page.id);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <AppDialog
    :title="t(pageId ? 'ui.dynamicPageChangeOwner' : 'ui.createDynamicPage')"
    :close-disabled="busy"
    @close="!busy && $emit('close')"
  >
    <label v-if="!props.profileId">
      {{ t("ui.pluginPageTarget") }}
      <AppSelect
        v-model="profileId"
        :aria-label="t('ui.pluginPageTarget')"
        :disabled="busy || !profiles.length"
        :options="
          profiles.map((entry) => ({
            value: entry.profile_id,
            label: entry.name,
          }))
        "
      />
    </label>
    <label v-if="templates.length">
      {{ t("ui.dynamicPageProvider") }}
      <AppSelect
        v-model="templateKey"
        :aria-label="t('ui.dynamicPageProvider')"
        :options="templates"
        :disabled="busy"
      />
    </label>
    <p v-else>{{ t("ui.dynamicPageNoProviders") }}</p>
    <p v-if="pageId">{{ t("ui.dynamicPageChangeOwnerDescription") }}</p>
    <div class="button-row dialog-actions">
      <button data-cancel :disabled="busy" @click="$emit('close')">
        {{ t("ui.cancel") }}
      </button>
      <button class="primary" :disabled="busy || !templateKey" @click="save">
        {{ t("ui.confirmAction") }}
      </button>
    </div>
  </AppDialog>
</template>
