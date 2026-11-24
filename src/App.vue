<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { AlertTriangle, GitBranch } from 'lucide-vue-next'
import { onMounted, onUnmounted, ref } from 'vue'
import CloseDialog from './components/CloseDialog.vue'
import TitleBar from './components/TitleBar.vue'
import SettingsView from './components/SettingsView.vue'
import type { GlobalStatus } from './settings'
import { applyLanguage, t, type Language, type Message } from './i18n'

const appWindow = getCurrentWindow()
const closeDialog = ref<InstanceType<typeof CloseDialog> | null>(null)
const warning = ref<Message | null>(null)
const status = ref<GlobalStatus>('idle')
const settingsOpen = ref(false)
const settingsBusy = ref(false)
const settingsView = ref<InstanceType<typeof SettingsView> | null>(null)
const unlisten: UnlistenFn[] = []

onMounted(async () => {
  try {
    unlisten.push(await appWindow.listen('app://close-requested', () => closeDialog.value?.open()))
    unlisten.push(await appWindow.listen<Message & { level: string }>('app://log-entry', ({ payload }) => {
      if (payload.level === 'warning') warning.value = payload
    }))
    unlisten.push(await appWindow.listen<GlobalStatus>('app://sync-status', ({ payload }) => { status.value = payload }))
    applyLanguage(await invoke<Language>('get_language'))
    await invoke('get_config')
  } catch {
    warning.value = { code: 'error.startup' }
  } finally {
    try {
      await appWindow.show()
      await appWindow.setFocus()
    } catch {
      warning.value = { code: 'error.window_show' }
    }
  }
})

onUnmounted(() => unlisten.forEach((stop) => stop()))
</script>

<template>
  <TitleBar
    :status="status"
    :settings-open="settingsOpen"
    :settings-busy="settingsBusy"
    @toggle-settings="settingsOpen = !settingsOpen"
    @window-error="warning = $event"
  />
  <main>
    <div v-if="warning" class="warning" role="alert">
      <AlertTriangle :size="18" aria-hidden="true" />
      <span>{{ t(warning) }}</span>
    </div>
    <SettingsView v-if="settingsOpen" ref="settingsView" @busy-change="settingsBusy = $event" />
    <section v-else class="empty-state" aria-labelledby="welcome-title">
      <div class="feature-icon"><GitBranch :size="24" aria-hidden="true" /></div>
      <h1 id="welcome-title">{{ t('welcome.title') }}</h1>
      <p>{{ t('welcome.description') }}</p>
    </section>
  </main>
  <CloseDialog ref="closeDialog" @remembered="settingsView?.rememberCloseAction($event)" />
</template>
