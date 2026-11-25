<script setup lang="ts">
import { getCurrentWindow } from '@tauri-apps/api/window'
import { Minus, Settings, Square, X } from 'lucide-vue-next'
import { ref } from 'vue'
import appIcon from '../../generated-icons/32x32.png'
import type { GlobalStatus } from '../settings'
import { formatDate, t, type Message } from '../i18n'

defineProps<{ status: GlobalStatus; resetAt?: number; settingsOpen: boolean; settingsBusy: boolean }>()
const emit = defineEmits<{ windowError: [message: Message]; toggleSettings: [] }>()
const appWindow = getCurrentWindow()
const settingsButton = ref<HTMLButtonElement>()

defineExpose({ focusSettings: () => settingsButton.value?.focus() })

async function run(action: () => Promise<void>) {
  try {
    await action()
  } catch {
    emit('windowError', { code: 'error.window_action' })
  }
}
</script>

<template>
  <header class="titlebar" data-tauri-drag-region>
    <div class="brand" data-tauri-drag-region>
      <img :src="appIcon" width="20" height="20" alt="" />
      <span>RepoWarden</span>
    </div>
    <div class="drag-space" data-tauri-drag-region></div>
    <span class="status" :data-status="status" role="status" :aria-label="t('window.status')"
      :title="resetAt ? t('status.rate_reset', { date: formatDate(new Date(resetAt * 1000)) }) : t(`status.${status}`)">
      <span class="status-dot" aria-hidden="true"></span><span class="status-text">{{ t(`status.${status}`) }}</span>
    </span>
    <button ref="settingsButton" type="button" class="window-button settings-button" :title="t('settings.title')" :aria-label="t('settings.title')"
      :aria-pressed="settingsOpen" :disabled="settingsBusy" @click="emit('toggleSettings')">
      <Settings :size="16" aria-hidden="true" />
    </button>
    <div class="window-controls" role="group" :aria-label="t('window.controls')">
      <button type="button" class="window-button" :title="t('window.minimize')" :aria-label="t('window.minimize')" @click="run(() => appWindow.minimize())">
        <Minus :size="16" aria-hidden="true" />
      </button>
      <button type="button" class="window-button" :title="t('window.maximize')" :aria-label="t('window.maximize')" @click="run(() => appWindow.toggleMaximize())">
        <Square :size="13" aria-hidden="true" />
      </button>
      <button type="button" class="window-button close-button" :title="t('window.close')" :aria-label="t('window.close')" @click="run(() => appWindow.close())">
        <X :size="18" aria-hidden="true" />
      </button>
    </div>
  </header>
</template>
