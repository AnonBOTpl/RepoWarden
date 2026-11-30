<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { AlertTriangle } from 'lucide-vue-next'
import { computed, nextTick, onMounted, onUnmounted, ref } from 'vue'
import CloseDialog from './components/CloseDialog.vue'
import RepositoriesView from './components/RepositoriesView.vue'
import TitleBar from './components/TitleBar.vue'
import SettingsView from './components/SettingsView.vue'
import SyncLog from './components/SyncLog.vue'
import { eventMessage, type RepoEvent } from './events'
import { applyLanguage, formatDate, t, type Language, type Message } from './i18n'
import { repositoryError, repositoryName, type RepoConfig } from './repositories'
import { isSyncLogEntry, type LogEntry, type SyncLogEntry, type SyncStatus } from './sync'

const appWindow = getCurrentWindow()
const closeDialog = ref<InstanceType<typeof CloseDialog> | null>(null)
const warning = ref<Message | null>(null)
const storageWarnings = ref<Message[]>([])
const status = ref<SyncStatus>({ status: 'idle' })
const syncingIds = ref<string[]>([])
const syncProgress = ref<{ done: number; total: number } | null>(null)
const syncNotice = computed(() => {
  if (status.value.status === 'offline') return t('sync.offline_resume')
  if (status.value.status !== 'rate_limited') return null
  const reset = status.value.resetAt
  return reset ? t('status.rate_reset', { date: formatDate(new Date(reset * 1000)) }) : t('error.rate_limit')
})
const ready = ref(false)
const settingsOpen = ref(false)
const settingsBusy = ref(false)
const repositoriesBusy = ref(false)
const settingsView = ref<InstanceType<typeof SettingsView> | null>(null)
const titleBar = ref<InstanceType<typeof TitleBar> | null>(null)

async function toggleSettings() {
  if (settingsBusy.value || repositoriesBusy.value) return
  settingsOpen.value = !settingsOpen.value
  if (!settingsOpen.value) {
    await nextTick()
    titleBar.value?.focusSettings()
  }
}
const unlisten: UnlistenFn[] = []
const syncPending = ref(false)
const syncLog = ref<SyncLogEntry[]>([])
const logLimit = 250
let logSequence = 0

function appendSyncLog(entry: LogEntry) {
  const item = { ...entry, at: entry.at ?? new Date().toISOString(), sequence: ++logSequence }
  if (entry.event && syncLog.value.some(current => current.event?.id === entry.event?.id)) return
  syncLog.value = [item, ...syncLog.value.slice(0, logLimit - 1)]
}

async function restoreEventLog() {
  const events = await invoke<RepoEvent[]>('get_events', { limit: logLimit, repoId: null })
  const present = new Set(syncLog.value.map(entry => entry.event?.id))
  const restored = events.filter(event => !present.has(event.id)).map(event => ({
    ...eventMessage(event), level: 'info', event, sequence: ++logSequence,
    repoId: event.repoId, repoName: event.repoName, at: event.at,
  }))
  syncLog.value = [...syncLog.value, ...restored].sort((a, b) => Date.parse(b.at) - Date.parse(a.at)).slice(0, logLimit)
}

async function sync(repo: RepoConfig | null) {
  if (syncPending.value || (repo && !repo.enabled)) return
  syncPending.value = true
  const start = logSequence
  try {
    await invoke('sync_now', { repoId: repo?.id ?? null })
  } catch (reason) {
    const message = repositoryError(reason, 'error.sync_failed')
    const logged = syncLog.value.some(entry => entry.sequence > start && (entry.level === 'error' || entry.level === 'warning') &&
      entry.code === message.code && (!repo || entry.repoId === repo.id))
    if (!logged) appendSyncLog({
      ...message,
      level: 'error',
      ...(repo ? { repoId: repo.id, repoName: repositoryName(repo) } : {}),
    })
  } finally {
    syncPending.value = false
    syncProgress.value = null
  }
}

onMounted(async () => {
  try {
    unlisten.push(await appWindow.listen('app://close-requested', () => closeDialog.value?.open()))
    unlisten.push(await listen<LogEntry>('app://log-entry', ({ payload }) => {
      if (isSyncLogEntry(payload)) appendSyncLog(payload)
      else if (payload.level === 'warning') warning.value = payload
    }))
    let statusReceived = false
    unlisten.push(await listen<SyncStatus>('app://sync-status', ({ payload }) => {
      statusReceived = true
      status.value = payload
    }))
    unlisten.push(await listen<string[]>('app://syncing-repos', ({ payload }) => {
      syncingIds.value = payload
    }))
    unlisten.push(await listen<{ done: number; total: number }>('app://sync-progress', ({ payload }) => {
      syncProgress.value = payload
    }))
    const initialStatus = await invoke<SyncStatus>('get_sync_status')
    if (!statusReceived) status.value = initialStatus
    syncingIds.value = await invoke<string[]>('get_syncing_repos')
    applyLanguage(await invoke<Language>('get_language'))
    const stateWarning = await invoke<Message | null>('get_sync_state_warning')
    const eventsWarning = await invoke<Message | null>('get_events_warning')
    storageWarnings.value = [stateWarning, eventsWarning].filter(message => message !== null)
  } catch {
    warning.value = { code: 'error.startup' }
  }
  ready.value = true
  try {
    await restoreEventLog()
  } catch {
    // An unreadable history already has its own warning; the live log keeps working.
  }
  try {
    await appWindow.show()
    await appWindow.setFocus()
  } catch {
    warning.value = { code: 'error.window_show' }
  }
})

onUnmounted(() => unlisten.forEach((stop) => stop()))
</script>

<template>
  <TitleBar
    ref="titleBar"
    :status="status.status"
    :reset-at="status.resetAt"
    :settings-open="settingsOpen"
    :settings-busy="settingsBusy || repositoriesBusy"
    @toggle-settings="toggleSettings"
    @window-error="warning = $event"
  />
  <main>
    <div v-if="warning || storageWarnings.length || syncNotice" class="warning">
      <AlertTriangle :size="18" aria-hidden="true" />
      <div>
        <div v-if="warning || storageWarnings.length" role="alert">
          <div v-for="(message, index) in storageWarnings" :key="`${index}-${message.code}`">{{ t(message) }}</div>
          <div v-if="warning">{{ t(warning) }}</div>
        </div>
        <div v-if="syncNotice" role="status">{{ syncNotice }}</div>
      </div>
    </div>
    <div class="app-content">
      <SettingsView v-if="settingsOpen" ref="settingsView" @busy-change="settingsBusy = $event" @close="toggleSettings" />
      <RepositoriesView
        v-else-if="ready"
        :syncing="syncPending"
        :syncing-ids="syncingIds"
        :progress="syncProgress"
        @busy-change="repositoriesBusy = $event"
        @sync="sync"
      />
    </div>
    <div class="activity-dock">
      <SyncLog v-if="ready" :entries="syncLog" />
    </div>
  </main>
  <CloseDialog ref="closeDialog" @remembered="settingsView?.rememberCloseAction($event)" />
</template>
