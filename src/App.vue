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

const appWindow = getCurrentWindow()
const closeDialog = ref<InstanceType<typeof CloseDialog> | null>(null)
const warning = ref('')
const status = ref<GlobalStatus>('idle')
const settingsOpen = ref(false)
const settingsBusy = ref(false)
const settingsView = ref<InstanceType<typeof SettingsView> | null>(null)
const unlisten: UnlistenFn[] = []

onMounted(async () => {
  try {
    unlisten.push(await appWindow.listen('app://close-requested', () => closeDialog.value?.open()))
    unlisten.push(await appWindow.listen<{ level: string; message: string }>('app://log-entry', ({ payload }) => {
      if (payload.level === 'warning') warning.value = payload.message
    }))
    unlisten.push(await appWindow.listen<GlobalStatus>('app://sync-status', ({ payload }) => { status.value = payload }))
    await invoke('get_config')
  } catch {
    warning.value = 'Nie udało się załadować konfiguracji lub przygotować okna.'
  } finally {
    try {
      await appWindow.show()
      await appWindow.setFocus()
    } catch {
      warning.value = 'Nie udało się pokazać okna RepoWarden.'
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
      <span>{{ warning }}</span>
    </div>
    <SettingsView v-if="settingsOpen" ref="settingsView" @busy-change="settingsBusy = $event" />
    <section v-else class="empty-state" aria-labelledby="welcome-title">
      <div class="feature-icon"><GitBranch :size="24" aria-hidden="true" /></div>
      <h1 id="welcome-title">Repozytoria</h1>
      <p>Lokalne kopie repozytoriów GitHub w jednym miejscu.</p>
    </section>
  </main>
  <CloseDialog ref="closeDialog" @remembered="settingsView?.rememberCloseAction($event)" />
</template>
