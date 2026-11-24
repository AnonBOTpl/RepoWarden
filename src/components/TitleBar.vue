<script setup lang="ts">
import { getCurrentWindow } from '@tauri-apps/api/window'
import { Minus, Settings, Square, X } from 'lucide-vue-next'
import appIcon from '../../generated-icons/32x32.png'
import type { GlobalStatus } from '../settings'

defineProps<{ status: GlobalStatus; settingsOpen: boolean; settingsBusy: boolean }>()
const emit = defineEmits<{ windowError: [message: string]; toggleSettings: [] }>()
const labels: Record<GlobalStatus, string> = {
  idle: 'Bezczynny', syncing: 'Synchronizacja', error: 'Błąd', offline: 'Brak połączenia', rate_limited: 'Limit API',
}
const appWindow = getCurrentWindow()

async function run(action: () => Promise<void>) {
  try {
    await action()
  } catch {
    emit('windowError', 'Nie udało się wykonać operacji na oknie.')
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
    <span class="status" :data-status="status" role="status" aria-label="Status aplikacji">
      <span class="status-dot" aria-hidden="true"></span> {{ labels[status] }}
    </span>
    <button type="button" class="window-button settings-button" title="Ustawienia" aria-label="Ustawienia"
      :aria-pressed="settingsOpen" :disabled="settingsBusy" @click="emit('toggleSettings')">
      <Settings :size="16" aria-hidden="true" />
    </button>
    <div class="window-controls" role="group" aria-label="Sterowanie oknem">
      <button type="button" class="window-button" title="Minimalizuj" aria-label="Minimalizuj" @click="run(() => appWindow.minimize())">
        <Minus :size="16" aria-hidden="true" />
      </button>
      <button type="button" class="window-button" title="Maksymalizuj lub przywróć" aria-label="Maksymalizuj lub przywróć" @click="run(() => appWindow.toggleMaximize())">
        <Square :size="13" aria-hidden="true" />
      </button>
      <button type="button" class="window-button close-button" title="Zamknij" aria-label="Zamknij" @click="run(() => appWindow.close())">
        <X :size="18" aria-hidden="true" />
      </button>
    </div>
  </header>
</template>
