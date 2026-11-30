<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { errorMessage, t, type Message } from '../i18n'
import { notificationTypes, priorities, repositoryDraft, repositoryError, saveRepository } from '../repositories'
import type { PathCheck, RepoConfig, RepositoryInput, UpdateMode } from '../repositories'
import RepositoryBranches from './RepositoryBranches.vue'

const props = defineProps<{ repository: RepoConfig | null; defaultUpdateMode: UpdateMode }>()
const emit = defineEmits<{ close: []; saved: [repo: RepoConfig] }>()
const initial = props.repository
const modes = ['clone', 'watch'] as const
const draft = ref(repositoryDraft(initial, props.defaultUpdateMode))
const dialog = ref<HTMLDialogElement | null>(null)
const cancelButton = ref<HTMLButtonElement | null>(null)
const urlField = ref<HTMLInputElement | null>(null)
const pathField = ref<HTMLInputElement | null>(null)
const error = ref<Message | null>(null)
const cancelError = ref<Message | null>(null)
const pathCheck = ref<PathCheck | null>(null)
const pathOverridden = ref(false)
const suggestingPath = ref(false)
const folderTask = ref<'pick' | 'check' | null>(null)
const progress = ref<'saving' | 'cloning' | 'finishing' | null>(null)
const sendingCancel = ref(false)
const cancelAccepted = ref(false)
const cancelling = computed(() => sendingCancel.value || cancelAccepted.value)
let repoId = initial?.id
let disposed = false
let unlisten: UnlistenFn | undefined

watch(() => [draft.value.url, draft.value.localPath, draft.value.mode], () => { pathCheck.value = null })

watch([() => draft.value.url, () => draft.value.mode, pathOverridden], async ([repoUrl, mode, overridden], _, onCleanup) => {
  suggestingPath.value = false
  if (initial || mode !== 'clone' || overridden) return
  draft.value.localPath = null
  if (!repoUrl.trim()) return

  let current = true
  onCleanup(() => { current = false })
  suggestingPath.value = true
  try {
    const path = await invoke<string | null>('suggest_clone_path', { repoUrl })
    if (current) draft.value.localPath = path
  } catch {
    // A path not available as a suggestion can still be entered manually and validated on save.
  } finally {
    if (current) suggestingPath.value = false
  }
}, { flush: 'sync' })

onMounted(() => {
  dialog.value?.showModal()
  void listen<{ repoId: string; code: string }>('app://log-entry', ({ payload }) => {
    if (!progress.value || payload.repoId !== repoId) return
    if (payload.code === 'git.clone_started') progress.value = 'cloning'
    if (payload.code === 'git.clone_finished') progress.value = 'finishing'
  }).then((stop) => {
    if (disposed) stop()
    else unlisten = stop
  }).catch(() => {
    // Saving and cancellation do not depend on progress events.
  })
})

onUnmounted(() => {
  disposed = true
  unlisten?.()
})

function dismiss() {
  if (!progress.value && !folderTask.value && !cancelling.value) dialog.value?.close()
}

async function chooseFolder(parent: boolean) {
  if (folderTask.value || progress.value) return
  folderTask.value = 'pick'
  error.value = null
  try {
    const folder = await invoke<string | null>('pick_repository_folder', { repoUrl: parent ? draft.value.url : null })
    if (folder !== null) {
      pathOverridden.value = true
      draft.value.localPath = folder
    }
  } catch (reason) {
    error.value = errorMessage(reason, 'repos.folder_pick_error')
  } finally {
    folderTask.value = null
    await nextTick()
    pathField.value?.focus()
  }
}

async function checkPath() {
  const path = draft.value.localPath?.trim()
  const url = draft.value.url.trim()
  if (folderTask.value || progress.value || !path || !url) return
  folderTask.value = 'check'
  error.value = null
  pathCheck.value = null
  try {
    pathCheck.value = await invoke<PathCheck>('validate_local_path', { path, url })
  } catch (reason) {
    error.value = errorMessage(reason, 'repos.path_check_error')
  } finally {
    folderTask.value = null
  }
}

async function save() {
  if (progress.value || folderTask.value || suggestingPath.value || cancelling.value) return
  error.value = null
  cancelError.value = null
  const value = draft.value
  const input: RepositoryInput = {
    ...value,
    url: value.url.trim(),
    localPath: value.mode === 'clone' ? value.localPath?.trim() || null : null,
    selectedBranches: value.branchesMode === 'selected' ? [...value.selectedBranches] : [],
    notify: { ...value.notify },
  }
  if (!input.url) {
    error.value = { code: 'repos.url_required' }
    urlField.value?.focus()
    return
  }
  if (input.mode === 'clone' && !input.localPath) {
    error.value = { code: 'repos.path_required' }
    pathField.value?.focus()
    return
  }
  if (input.branchesMode === 'selected' && !input.selectedBranches.length) {
    error.value = { code: 'repos.branch_required' }
    return
  }

  progress.value = 'saving'
  void nextTick(() => cancelButton.value?.focus())
  try {
    repoId ??= crypto.randomUUID()
    const saved = await saveRepository(repoId, input, initial)
    emit('saved', saved)
    dialog.value?.close()
  } catch (reason) {
    error.value = repositoryError(reason, 'repos.save_error')
  } finally {
    progress.value = null
    cancelAccepted.value = false
  }
}

async function cancelSave() {
  if (!repoId || !progress.value || cancelling.value) return
  sendingCancel.value = true
  cancelError.value = null
  try {
    await invoke('cancel_clone', { repoId })
    // Keep inputs locked until the original operation settles, not just the cancel command.
    cancelAccepted.value = !!progress.value
  } catch (reason) {
    if (progress.value) cancelError.value = errorMessage(reason, 'repos.cancel_error')
  } finally {
    sendingCancel.value = false
  }
}
</script>

<template>
  <dialog
    ref="dialog"
    class="close-dialog repo-dialog repo-editor"
    aria-labelledby="repo-editor-title"
    @cancel.prevent="dismiss"
    @close="emit('close')"
  >
    <h2 id="repo-editor-title">{{ t(initial ? 'repos.edit' : 'repos.add') }}</h2>
    <form class="repo-form" novalidate @submit.prevent="save">
      <fieldset class="repo-fields" :disabled="!!progress || !!folderTask || cancelling">
        <div class="repo-mode">
          <span class="repo-mode-label">{{ t('repos.mode') }}</span>
          <div class="repo-mode-group" role="group" :aria-label="t('repos.mode')">
            <button
              v-for="mode in modes"
              :key="mode"
              type="button"
              class="repo-mode-button"
              :aria-pressed="draft.mode === mode"
              @click="draft.mode = mode"
            >{{ t(`repos.mode_${mode}`) }}</button>
          </div>
          <p v-if="initial?.mode === 'clone' && draft.mode === 'watch'" class="repo-mode-hint">{{ t('repos.switch_watch_hint') }}</p>
        </div>
        <label>
          {{ t('repos.url') }}
          <input ref="urlField" v-model="draft.url" type="text" autocomplete="off" spellcheck="false" autofocus required />
        </label>
        <div v-if="draft.mode === 'clone'" class="repo-folder">
          <label>
            {{ t('repos.local_path') }}
            <input ref="pathField" v-model="draft.localPath" type="text" autocomplete="off" spellcheck="false" required @input="pathOverridden = true" />
          </label>
          <div class="repo-inline-actions">
            <button v-if="initial?.mode !== 'clone'" type="button" :disabled="!draft.url.trim()" @click="chooseFolder(true)">{{ t('repos.folder_pick_parent') }}</button>
            <button type="button" @click="chooseFolder(false)">{{ t('repos.folder_pick_exact') }}</button>
            <button type="button" :disabled="!draft.localPath?.trim() || !draft.url.trim()" @click="checkPath">{{ t('repos.path_check') }}</button>
          </div>
          <p v-if="initial?.mode !== 'clone' && !pathCheck && folderTask !== 'check'">{{ t('repos.folder_parent_hint') }}</p>
          <p v-if="folderTask === 'check'" role="status">{{ t('repos.path_checking') }}</p>
          <p
            v-if="pathCheck"
            :class="{ 'dialog-error': pathCheck === 'other_repo' || pathCheck === 'non_empty_no_git' }"
            role="status"
          >{{ t(`repos.path_${pathCheck}`) }}</p>
        </div>

        <RepositoryBranches
          v-model:mode="draft.branchesMode"
          v-model:selected="draft.selectedBranches"
          :url="draft.url"
          :clone="draft.mode === 'clone'"
        />

        <div class="repo-form-columns">
          <label v-if="draft.mode === 'clone'">
            {{ t('repos.update_mode') }}
            <select v-model="draft.updateMode">
              <option value="ff-safe">{{ t('repos.ff_safe') }}</option>
              <option value="fetch-only">{{ t('repos.fetch_only') }}</option>
            </select>
          </label>
          <label>
            {{ t('repos.priority') }}
            <select v-model="draft.priority">
              <option v-for="priority in priorities" :key="priority" :value="priority">{{ t(`repos.priority_${priority}`) }}</option>
            </select>
          </label>
        </div>
        <div class="repo-form-columns repo-options">
          <label v-if="draft.mode === 'clone'" class="checkbox">
            <input v-model="draft.partialClone" type="checkbox" />{{ t('repos.partial_clone') }}
          </label>
          <div>
            <label class="checkbox">
              <input v-model="draft.trackPullRequests" type="checkbox" aria-describedby="repo-pr-hint" />{{ t('repos.track_prs') }}
            </label>
            <p id="repo-pr-hint">{{ t('settings.pr_warning') }}</p>
          </div>
        </div>
        <fieldset class="repo-form-columns repo-notifications">
          <legend>{{ t('repos.notifications') }}</legend>
          <label v-for="kind in notificationTypes" :key="kind" class="checkbox">
            <input v-model="draft.notify[kind]" type="checkbox" />{{ t(`repos.notify_${kind}`) }}
          </label>
          <label class="checkbox">
            <input v-model="draft.muted" type="checkbox" />{{ t('repos.mute') }}
          </label>
        </fieldset>

      </fieldset>

      <p v-if="error" class="dialog-error" role="alert">{{ t(error) }}</p>
      <p v-if="cancelError" class="dialog-error" role="alert">{{ t(cancelError) }}</p>
      <p v-if="progress" role="status">{{ t(cancelling ? 'repos.cancelling' : `repos.${progress}`) }}</p>
      <div class="dialog-actions">
        <button
          v-if="progress"
          ref="cancelButton"
          type="button"
          class="secondary-button"
          :disabled="cancelling"
          @click="cancelSave"
        >{{ t('repos.cancel_save') }}</button>
        <template v-else>
          <button type="button" class="text-button" :disabled="!!folderTask || cancelling" @click="dismiss">{{ t('common.cancel') }}</button>
          <button type="submit" class="primary-button" :disabled="!!folderTask || suggestingPath || cancelling">{{ t('repos.save') }}</button>
        </template>
      </div>
    </form>
  </dialog>
</template>

<style scoped>
.repo-editor { width: min(840px, calc(100vw - 32px)); padding: clamp(16px, 3vw, 24px); }
.repo-fields { display: grid; gap: 14px; padding: 0; border: 0; }
.repo-fields > fieldset { min-width: 0; padding: 12px; border: 1px solid var(--line); border-radius: 9px; background: var(--surface-hover); }
.repo-fields > fieldset legend { padding: 0 6px; color: var(--muted); font-size: .82rem; font-weight: 600; letter-spacing: .04em; text-transform: uppercase; }
.repo-mode { display: grid; gap: 6px; }
.repo-mode-label { color: var(--muted); font-size: .85rem; }
.repo-mode-group { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 2px; padding: 3px; border: 1px solid var(--line); border-radius: 9px; background: var(--page); }
.repo-mode-button { padding: 6px 10px; border: 0; border-radius: 6px; background: transparent; color: var(--muted); font-size: .88rem; }
.repo-mode-button:not(:disabled):hover { background: var(--surface-hover); color: #e6edf3; }
.repo-mode-button[aria-pressed='true'] { background: var(--surface-hover); color: #e6edf3; font-weight: 600; }
.repo-mode-hint { margin: 0; color: var(--warning); font-size: .85rem; }
.repo-editor .dialog-actions {
  position: sticky;
  bottom: calc(-1 * clamp(16px, 3vw, 24px));
  margin-bottom: calc(-1 * clamp(16px, 3vw, 24px));
  padding: 12px clamp(16px, 3vw, 24px);
  background: var(--surface);
}
.repo-folder { display: grid; gap: 8px; }
.repo-form p { margin: 0; }
.repo-form > p { margin-top: 12px; }
.repo-fields p { font-size: .92rem; }
.repo-form-columns { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(100%, 220px), 1fr)); gap: 10px; }
.repo-options { align-items: start; }
.repo-options > div p { margin-top: 4px; }
.repo-notifications { padding: 12px; }
</style>
