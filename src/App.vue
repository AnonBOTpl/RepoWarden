<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { AlertTriangle } from 'lucide-vue-next'
import { onMounted, onUnmounted, ref } from 'vue'
import CloseDialog from './components/CloseDialog.vue'
import RepositoriesView from './components/RepositoriesView.vue'
import TitleBar from './components/TitleBar.vue'
import SettingsView from './components/SettingsView.vue'
import SyncLog from './components/SyncLog.vue'
import type { GlobalStatus } from './settings'
import { applyLanguage, errorMessage, t, type Language, type Message } from './i18n'
import { repositoryName, type RepoConfig } from './repositories'
import { canSync, isSyncLogEntry, type LogEntry, type SyncLogEntry } from './sync'

const appWindow = getCurrentWindow()
const closeDialog = ref<InstanceType<typeof CloseDialog> | null>(null)
const warning = ref<Message | null>(null)
const status = ref<GlobalStatus>('idle')
const ready = ref(false)
const settingsOpen = ref(false)
const settingsBusy = ref(false)
const repositoriesBusy = ref(false)
const settingsView = ref<InstanceType<typeof SettingsView> | null>(null)
const unlisten: UnlistenFn[] = []
const syncPending = ref(false)
const syncLog = ref<SyncLogEntry[]>([])
const logLimit = 250
let logSequence = 0

function appendSyncLog(entry: LogEntry) {
  const item = { ...entry, at: entry.at ?? new Date().toISOString(), sequence: ++logSequence }
  syncLog.value = [item, ...syncLog.value.slice(0, logLimit - 1)]
}

async function sync(repo: RepoConfig | null) {
  if (syncPending.value || status.value === 'syncing' || (repo && !canSync(repo))) return
  syncPending.value = true
  const start = logSequence
  try {
    await invoke('sync_now', { repoId: repo?.id ?? null })
  } catch (reason) {
    const message = errorMessage(reason, 'error.sync_failed')
    const logged = syncLog.value.some(entry => entry.sequence > start && entry.level === 'error' &&
      entry.code === message.code && (!repo || entry.repoId === repo.id))
    if (!logged) appendSyncLog({
      ...message,
      level: 'error',
      ...(repo ? { repoId: repo.id, repoName: repositoryName(repo) } : {}),
    })
  } finally {
    syncPending.value = false
  }
}

onMounted(async () => {
  try {
    unlisten.push(await appWindow.listen('app://close-requested', () => closeDialog.value?.open()))
    unlisten.push(await listen<LogEntry>('app://log-entry', ({ payload }) => {
      if (isSyncLogEntry(payload)) appendSyncLog(payload)
      else if (payload.level === 'warning') warning.value = payload
    }))
    unlisten.push(await listen<GlobalStatus>('app://sync-status', ({ payload }) => { status.value = payload }))
    applyLanguage(await invoke<Language>('get_language'))
    const stateWarning = await invoke<Message | null>('get_sync_state_warning')
    if (stateWarning) warning.value = stateWarning
  } catch {
    warning.value = { code: 'error.startup' }
  } finally {
    ready.value = true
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
    :settings-busy="settingsBusy || repositoriesBusy"
    @toggle-settings="settingsOpen = !settingsOpen"
    @window-error="warning = $event"
  />
  <main>
    <div v-if="warning" class="warning" role="alert">
      <AlertTriangle :size="18" aria-hidden="true" />
      <span>{{ t(warning) }}</span>
    </div>
    <div class="app-content">
      <SettingsView v-if="settingsOpen" ref="settingsView" @busy-change="settingsBusy = $event" />
      <RepositoriesView
        v-else-if="ready"
        :syncing="syncPending || status === 'syncing'"
        @busy-change="repositoriesBusy = $event"
        @sync="sync"
      />
    </div>
    <SyncLog v-if="ready" :entries="syncLog" />
  </main>
  <CloseDialog ref="closeDialog" @remembered="settingsView?.rememberCloseAction($event)" />
</template>
