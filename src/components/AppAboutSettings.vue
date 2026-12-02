<script setup lang="ts">
import { onMounted } from "vue";
import logo from "../assets/brand/logo.png";
import { t } from "../i18n";
import { useDesktopAlchemy } from "../store";
import AppUpdate from "./AppUpdate.vue";

const w = useDesktopAlchemy();
onMounted(w.loadAppVersion);
</script>

<template>
  <div class="about-app">
    <div class="about-identity">
      <img :src="logo" alt="" width="48" height="48" />
      <strong>Desktop Alchemy</strong>
    </div>
    <dl class="about-details">
      <div class="about-detail">
        <dt>{{ t("ui.appVersion") }}</dt>
        <dd>
          <span aria-live="polite" class="about-version">
            <template v-if="w.appVersion">{{ w.appVersion }}</template>
            <template v-else-if="w.appVersion === null">{{
              t("ui.appVersionUnavailable")
            }}</template>
            <template v-else>{{ t("ui.loadingAppVersion") }}</template>
          </span>
          <button
            v-if="w.appVersion === null"
            type="button"
            @click="w.loadAppVersion"
          >
            {{ t("ui.retry") }}
          </button>
        </dd>
      </div>
    </dl>
    <AppUpdate />
  </div>
</template>

<style scoped>
.about-app {
  display: grid;
  gap: 16px;
}
.about-identity {
  display: flex;
  align-items: center;
  gap: 14px;
  padding: 4px 0 0;
}
.about-identity img {
  flex: 0 0 auto;
  border: 1px solid var(--border);
  border-radius: 10px;
  background: var(--muted);
}
.about-identity strong {
  font-size: 17px;
  font-weight: 650;
}
.about-details {
  margin: 0;
}
.about-detail {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 8px 16px;
  padding: 14px 0;
  border-top: 1px solid var(--border);
}
.about-detail dt {
  font-weight: 600;
}
.about-detail dd {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0;
  color: var(--subtle);
}
.about-version {
  font-variant-numeric: tabular-nums;
  overflow-wrap: anywhere;
}
</style>
