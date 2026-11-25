<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { computed, ref, watch } from 'vue'
import { errorMessage, t, type Message } from '../i18n'
import type { BranchesMode } from '../repositories'

const props = defineProps<{ url: string; clone: boolean }>()
const mode = defineModel<BranchesMode>('mode', { required: true })
const selected = defineModel<string[]>('selected', { required: true })
const remote = ref<string[] | null>(null)
const error = ref<Message | null>(null)
const loading = ref(false)
const options = computed(() => [...new Set([...(remote.value ?? []), ...selected.value])])
const checked = computed(() => new Set(selected.value))
let request = 0

watch(() => props.url, () => {
  request++
  remote.value = null
  error.value = null
  loading.value = false
})

async function load() {
  const repoUrl = props.url.trim()
  if (!repoUrl || loading.value) return
  const current = ++request
  loading.value = true
  error.value = null
  try {
    const branches = await invoke<string[]>('fetch_remote_branches', { repoUrl })
    if (current !== request) return
    remote.value = branches
  } catch (reason) {
    if (current === request) error.value = errorMessage(reason, 'repos.branches_error')
  } finally {
    if (current === request) loading.value = false
  }
}

function toggle(branch: string, event: Event) {
  if (!(event.target instanceof HTMLInputElement)) return
  selected.value = event.target.checked
    ? [...selected.value, branch]
    : selected.value.filter((value) => value !== branch)
}
</script>

<template>
  <fieldset class="repo-branches">
    <legend>{{ t('repos.branches') }}</legend>
    <label>
      {{ t('repos.branches_scope') }}
      <select v-model="mode">
        <option value="all">{{ t('repos.branches_all') }}</option>
        <option value="selected">{{ t('repos.branches_selected') }}</option>
      </select>
    </label>
    <p v-if="mode === 'all' && clone">{{ t('repos.branches_all_hint') }}</p>
    <template v-if="mode === 'selected'">
      <button type="button" :disabled="!url.trim() || loading" @click="load">{{ t('repos.branches_load') }}</button>
      <p v-if="loading" role="status">{{ t('repos.branches_loading') }}</p>
      <p v-if="error" class="dialog-error" role="alert">{{ t(error) }}</p>
      <p v-if="remote?.length === 0">{{ t('repos.branches_empty') }}</p>
      <div v-if="options.length" class="branch-options">
        <label v-for="branch in options" :key="branch" class="checkbox">
          <input type="checkbox" :checked="checked.has(branch)" @change="toggle(branch, $event)" />
          <span>{{ branch }}</span>
        </label>
      </div>
      <p v-if="clone && selected[0]">{{ t('repos.branches_first', { branch: selected[0] }) }}</p>
    </template>
  </fieldset>
</template>

<style scoped>
.repo-branches { display: grid; justify-items: start; gap: 8px; margin: 0; }
.repo-branches > label:not(.checkbox) { width: 100%; }
.branch-options { display: grid; gap: 8px; width: 100%; max-height: 12rem; padding: 8px; overflow: auto; border: 1px solid var(--line); border-radius: 7px; }
.branch-options span { overflow-wrap: anywhere; }
</style>
