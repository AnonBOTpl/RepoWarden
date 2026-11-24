<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { ref } from 'vue'

type CloseAction = 'tray' | 'exit'

const emit = defineEmits<{ remembered: [action: CloseAction] }>()
const dialog = ref<HTMLDialogElement | null>(null)
const remember = ref(false)
const busy = ref(false)
const error = ref('')

function open() {
  if (!dialog.value || dialog.value.open) return
  remember.value = false
  error.value = ''
  dialog.value.showModal()
}

async function choose(action: CloseAction) {
  if (busy.value) return
  busy.value = true
  error.value = ''
  try {
    await invoke('handle_close_action', { action, remember: remember.value })
    if (remember.value) emit('remembered', action)
    dialog.value?.close()
  } catch (reason) {
    error.value = typeof reason === 'string' ? reason : 'Nie udało się zamknąć okna.'
  } finally {
    busy.value = false
  }
}

defineExpose({ open })
</script>

<template>
  <dialog
    ref="dialog"
    class="close-dialog"
    aria-labelledby="close-title"
    aria-describedby="close-description"
    @cancel="busy && $event.preventDefault()"
  >
    <h2 id="close-title">Zamknąć RepoWarden?</h2>
    <p id="close-description">Możesz ukryć okno i zostawić aplikację w zasobniku albo całkowicie ją zamknąć.</p>
    <label class="remember">
      <input v-model="remember" type="checkbox" :disabled="busy" />
      Zapamiętaj mój wybór
    </label>
    <p v-if="error" class="dialog-error" role="alert">{{ error }}</p>
    <div class="dialog-actions">
      <button type="button" class="text-button" autofocus :disabled="busy" @click="dialog?.close()">Anuluj</button>
      <button type="button" class="secondary-button" :disabled="busy" @click="choose('exit')">Zamknij całkowicie</button>
      <button type="button" class="primary-button" :disabled="busy" @click="choose('tray')">Zminimalizuj do tray</button>
    </div>
  </dialog>
</template>
