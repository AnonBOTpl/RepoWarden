<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { computed, onMounted, ref } from 'vue'
import { t, type Message } from '../i18n'
import { repositoryError, repositoryName, type RepoConfig } from '../repositories'

const props = defineProps<{ repository: RepoConfig }>()
const emit = defineEmits<{ close: []; removed: [repoId: string] }>()
const dialog = ref<HTMLDialogElement | null>(null)
const deleteFiles = ref(false)
const busy = ref(false)
const error = ref<Message | null>(null)
const removalCommitted = computed(() => error.value?.code === 'error.repo_delete_incomplete')
const localPath = computed(() => props.repository.managedByApp && props.repository.mode === 'clone'
  ? props.repository.localPath : null)

onMounted(() => dialog.value?.showModal())

function dismiss() {
  if (!busy.value) dialog.value?.close()
}

async function remove() {
  if (busy.value) return
  busy.value = true
  error.value = null
  const repoId = props.repository.id
  try {
    await invoke('remove_repository', { repoId, deleteFiles: !!localPath.value && deleteFiles.value })
    emit('removed', repoId)
    dialog.value?.close()
  } catch (reason) {
    error.value = repositoryError(reason, 'repos.remove_error')
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <dialog
    ref="dialog"
    class="close-dialog repo-dialog"
    aria-labelledby="repo-remove-title"
    aria-describedby="repo-remove-description"
    @cancel.prevent="dismiss"
    @close="emit('close')"
  >
    <h2 id="repo-remove-title">{{ t('repos.remove') }}</h2>
    <p id="repo-remove-description">{{ t('repos.remove_description', { name: repositoryName(repository) }) }}</p>
    <div v-if="localPath && !removalCommitted">
      <label class="remember">
        <input v-model="deleteFiles" type="checkbox" :disabled="busy" aria-describedby="repo-delete-path" />
        {{ t('repos.delete_files') }}
      </label>
      <p id="repo-delete-path">{{ localPath }}</p>
    </div>
    <p v-if="error" class="dialog-error" role="alert">{{ t(error) }}</p>
    <p v-if="busy" role="status">{{ t('repos.removing') }}</p>
    <div class="dialog-actions">
      <button type="button" class="text-button" autofocus :disabled="busy" @click="dismiss">{{ t(removalCommitted ? 'window.close' : 'common.cancel') }}</button>
      <button v-if="!removalCommitted" type="button" class="danger-button" :disabled="busy" @click="remove">{{ t(deleteFiles ? 'repos.remove_with_files' : 'repos.remove') }}</button>
    </div>
  </dialog>
</template>

<style scoped>
#repo-delete-path { overflow-wrap: anywhere; }
.danger-button { border-color: #734049; background: #4b2b32; color: #ffdce1; }
.danger-button:not(:disabled):hover { background: #63333d; }
</style>
