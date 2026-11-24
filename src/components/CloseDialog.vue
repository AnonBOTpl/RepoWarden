<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { ref } from 'vue'
import { errorMessage, t, type Message } from '../i18n'

type CloseAction = 'tray' | 'exit'

const emit = defineEmits<{ remembered: [action: CloseAction] }>()
const dialog = ref<HTMLDialogElement | null>(null)
const remember = ref(false)
const busy = ref(false)
const error = ref<Message | null>(null)

function open() {
  if (!dialog.value || dialog.value.open) return
  remember.value = false
  error.value = null
  dialog.value.showModal()
}

async function choose(action: CloseAction) {
  if (busy.value) return
  busy.value = true
  error.value = null
  try {
    await invoke('handle_close_action', { action, remember: remember.value })
    if (remember.value) emit('remembered', action)
    dialog.value?.close()
  } catch (reason) {
    error.value = errorMessage(reason, 'error.window_close')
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
    <h2 id="close-title">{{ t('close.title') }}</h2>
    <p id="close-description">{{ t('close.description') }}</p>
    <label class="remember">
      <input v-model="remember" type="checkbox" :disabled="busy" />
      {{ t('close.remember') }}
    </label>
    <p v-if="error" class="dialog-error" role="alert">{{ t(error) }}</p>
    <div class="dialog-actions">
      <button type="button" class="text-button" autofocus :disabled="busy" @click="dialog?.close()">{{ t('common.cancel') }}</button>
      <button type="button" class="secondary-button" :disabled="busy" @click="choose('exit')">{{ t('close.exit') }}</button>
      <button type="button" class="primary-button" :disabled="busy" @click="choose('tray')">{{ t('close.tray') }}</button>
    </div>
  </dialog>
</template>
