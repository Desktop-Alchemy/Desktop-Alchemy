<script setup lang="ts">
import { t } from "../i18n";
import { useDesktopAlchemy } from "../store";
import AppIcon from "./AppIcon.vue";

defineProps<{
  busy: boolean;
  error: string;
  size: string;
  progress?: number;
  showRelease?: boolean;
}>();
const w = useDesktopAlchemy();
</script>

<template>
  <div class="update-actions">
    <p v-if="w.appUpdate?.phase === 'ready'">
      {{ t("updates.restart_description") }}
    </p>
    <p
      v-else-if="
        w.appUpdate?.phase === 'available' &&
        w.appUpdate.can_download &&
        w.appUpdate.preferences.auto_download
      "
    >
      <template v-if="w.appUpdate.metered">{{ t("updates.metered") }}</template>
      <template v-else-if="w.appUpdate.metered === null">{{
        t("updates.unknown_cost")
      }}</template>
    </p>
    <p v-if="error" class="error-text" role="status">{{ error }}</p>
    <div v-if="progress !== undefined" class="update-progress">
      <progress
        :aria-label="t('updates.downloading')"
        max="100"
        :value="progress"
      />
      <span>{{ progress }}%</span>
    </div>
    <div class="button-row wrap">
      <template v-if="w.appUpdate?.release">
        <button
          v-if="w.appUpdate.phase === 'ready'"
          class="primary"
          type="button"
          :disabled="busy"
          @click="w.installAppUpdate(w.appUpdate.release.version)"
        >
          {{ t("updates.restart_install") }}
        </button>
        <button
          v-else-if="
            w.appUpdate.phase === 'available' && w.appUpdate.can_download
          "
          class="primary"
          type="button"
          :disabled="busy"
          @click="w.downloadAppUpdate(w.appUpdate.release.version)"
        >
          {{
            size ? t("updates.download_size", { size }) : t("updates.download")
          }}
        </button>
        <button
          v-if="showRelease || !w.appUpdate.can_download || error"
          type="button"
          :disabled="w.appUpdate.phase === 'installing'"
          @click="w.openAppUpdateLink(w.appUpdate.release.page)"
        >
          <AppIcon name="export" :size="15" /> {{ t("updates.github_release") }}
        </button>
      </template>
      <slot />
    </div>
  </div>
</template>

<style scoped>
.update-actions {
  display: grid;
  gap: 8px;
}
.update-actions p {
  margin: 0;
}
.update-actions .button-row {
  justify-content: flex-start;
}
.update-progress {
  display: flex;
  gap: 10px;
  align-items: center;
  color: var(--subtle);
}
.update-progress progress {
  flex: 1;
  accent-color: var(--primary);
}
</style>
