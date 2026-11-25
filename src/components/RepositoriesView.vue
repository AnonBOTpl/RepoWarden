<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { AlertTriangle, ChevronRight, GitBranch, Plus, RefreshCw } from 'lucide-vue-next'
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'
import { errorMessage, formatDate, t, type Message } from '../i18n'
import { priorities, repositoryName, updateRepository, type RepoConfig, type UpdateMode } from '../repositories'
import type { SyncActivity } from '../sync'
import RepositoryDetails from './RepositoryDetails.vue'
import RepositoryEditor from './RepositoryEditor.vue'
import RepositoryRemoval from './RepositoryRemoval.vue'

const props = defineProps<{ syncing: boolean }>()
const emit = defineEmits<{ busyChange: [busy: boolean]; sync: [repo: RepoConfig | null] }>()
const pageSize = 20
const title = ref<HTMLElement | null>(null)
const repositories = shallowRef<RepoConfig[] | null>(null)
const activity = shallowRef<SyncActivity>({})
const defaultUpdateMode = ref<UpdateMode>('ff-safe')
const loading = ref(true)
const loadError = ref<Message | null>(null)
const actionError = ref<Message | null>(null)
const toggling = ref(false)
const query = ref('')
const order = ref<'name' | 'priority' | 'activity'>('name')
const page = ref(1)
const details = shallowRef<RepoConfig | null>(null)
let detailsOpener: HTMLElement | null = null
const modal = shallowRef<{ kind: 'editor'; repo: RepoConfig | null } | { kind: 'remove'; repo: RepoConfig } | null>(null)
const compareName = new Intl.Collator('en', { numeric: true, sensitivity: 'base' }).compare
let unlisten: UnlistenFn | undefined
let refreshTimer: ReturnType<typeof setTimeout> | undefined
let readVersion = 0
let disposed = false

const hasSyncTargets = computed(() => repositories.value?.some(repo => repo.enabled) ?? false)
const activityTimes = computed(() => new Map(Object.entries(activity.value).map(([id, state]) => [
  id, Date.parse(state.lastActivityAt ?? ''),
] as const).filter(([, time]) => Number.isFinite(time))))

function compareActivity(a: RepoConfig, b: RepoConfig) {
  const first = activityTimes.value.get(a.id) ?? -Infinity
  const second = activityTimes.value.get(b.id) ?? -Infinity
  return first === second ? 0 : first > second ? -1 : 1
}

const matching = computed(() => {
  const filter = query.value.trim().toLowerCase()
  return (repositories.value ?? [])
    .filter((repo) => repositoryName(repo).toLowerCase().includes(filter))
    .sort((a, b) => {
      const rank = order.value === 'priority' ? priorities.indexOf(a.priority) - priorities.indexOf(b.priority)
        : order.value === 'activity' ? compareActivity(a, b) : 0
      return rank || compareName(a.repo, b.repo) || compareName(a.owner, b.owner)
    })
})
const pageCount = computed(() => Math.max(1, Math.ceil(matching.value.length / pageSize)))
const visible = computed(() => matching.value.slice((page.value - 1) * pageSize, page.value * pageSize))

watch([query, order], () => { page.value = 1 })
watch(pageCount, (count) => { page.value = Math.min(page.value, count) })

async function refresh() {
  if (disposed) return
  const request = ++readVersion
  loading.value = true
  loadError.value = null
  void invoke<SyncActivity>('get_sync_activity').then((state) => {
    if (request === readVersion) activity.value = state
  }).catch(() => {
    // Keep the last known activity; repository management does not depend on it.
  })
  try {
    const config = await invoke<{ repositories: RepoConfig[]; defaultUpdateMode: UpdateMode }>('get_config')
    if (request !== readVersion) return
    repositories.value = config.repositories
    defaultUpdateMode.value = config.defaultUpdateMode
  } catch (reason) {
    if (request === readVersion) loadError.value = errorMessage(reason, 'repos.load_error')
  } finally {
    if (request === readVersion) loading.value = false
  }
}

onMounted(async () => {
  try {
    const stop = await listen('app://repo-state-changed', () => {
      if (disposed || refreshTimer !== undefined) return
      refreshTimer = setTimeout(() => {
        refreshTimer = undefined
        void refresh()
      }, 80)
    })
    if (disposed) stop()
    else unlisten = stop
  } catch {
    // Initial loading and post-action refresh still work without the event listener.
  }
  void refresh()
})

onUnmounted(() => {
  disposed = true
  readVersion++
  clearTimeout(refreshTimer)
  unlisten?.()
})

function saved(repo: RepoConfig) {
  const snapshot = repositories.value ?? []
  repositories.value = snapshot.some(({ id }) => id === repo.id)
    ? snapshot.map((current) => current.id === repo.id ? repo : current)
    : [...snapshot, repo]
  void refresh()
}

function removed(repoId: string) {
  repositories.value = (repositories.value ?? []).filter(({ id }) => id !== repoId)
  void refresh()
}

function closeModal() {
  modal.value = null
  // Native dialogs restore the opener unless its row was removed or re-sorted off the page.
  if (document.activeElement === document.body) title.value?.focus()
}

function openDetails(repo: RepoConfig, event: MouseEvent) {
  detailsOpener = event.currentTarget as HTMLElement
  details.value = repo
}

async function closeDetails() {
  details.value = null
  await nextTick()
  if (detailsOpener?.isConnected) detailsOpener.focus()
  if (document.activeElement === document.body) title.value?.focus()
  detailsOpener = null
}

async function toggle(repo: RepoConfig) {
  if (toggling.value) return
  toggling.value = true
  emit('busyChange', true)
  actionError.value = null
  try {
    saved(await updateRepository(repo.id, { enabled: !repo.enabled }))
  } catch (reason) {
    actionError.value = errorMessage(reason, 'repos.toggle_error')
  } finally {
    toggling.value = false
    emit('busyChange', false)
  }
}
</script>

<template>
  <RepositoryDetails v-if="details" :repo-id="details.id" :repo-name="repositoryName(details)" @back="closeDetails" />
  <section v-show="!details" class="repos-view" aria-labelledby="repos-title">
    <header class="repos-header">
      <div>
        <h1 id="repos-title" ref="title" tabindex="-1">{{ t('welcome.title') }}</h1>
        <p>{{ t('welcome.description') }}</p>
      </div>
      <div class="repo-inline-actions">
        <button type="button" class="repo-button" :disabled="!hasSyncTargets || toggling || props.syncing" @click="emit('sync', null)">
          <RefreshCw :size="16" aria-hidden="true" />{{ t('sync.all') }}
        </button>
        <button type="button" class="repo-button repo-primary" :disabled="!repositories || toggling" @click="modal = { kind: 'editor', repo: null }">
          <Plus :size="18" aria-hidden="true" />{{ t('repos.add') }}
        </button>
      </div>
    </header>

    <div v-if="loadError" class="repo-inline-actions">
      <p class="dialog-error" role="alert">{{ t(loadError) }}</p>
      <button type="button" class="repo-button" @click="refresh">{{ t('repos.retry') }}</button>
    </div>
    <p v-if="actionError" class="dialog-error" role="alert">{{ t(actionError) }}</p>
    <p v-if="loading && !repositories" role="status">{{ t('repos.loading') }}</p>

    <template v-if="repositories">
      <div v-if="repositories.length" class="repo-controls">
        <label>
          {{ t('repos.search') }}
          <input v-model="query" class="repo-input" type="search" />
        </label>
        <label>
          {{ t('repos.sort') }}
          <select v-model="order" class="repo-input">
            <option value="name">{{ t('repos.sort_name') }}</option>
            <option value="priority">{{ t('repos.priority') }}</option>
            <option value="activity">{{ t('repos.sort_activity') }}</option>
          </select>
        </label>
      </div>
      <div v-if="!repositories.length" class="repos-empty">
        <div class="feature-icon"><GitBranch :size="24" aria-hidden="true" /></div>
        <p>{{ t('repos.empty') }}</p>
      </div>
      <p v-else-if="!visible.length" role="status">{{ t('repos.no_results') }}</p>
      <ul v-else class="repo-list">
        <li v-for="repo in visible" :key="repo.id" class="repo-row">
          <div class="repo-info">
            <h2>
              <button type="button" class="repo-name" :aria-label="t('details.open_named', { name: repositoryName(repo) })" @click="openDetails(repo, $event)">
                <span>{{ repositoryName(repo) }}</span><ChevronRight :size="16" aria-hidden="true" />
              </button>
            </h2>
            <p>{{ repo.localPath ?? t('repos.mode_watch') }}</p>
            <div class="repo-badges">
              <span class="status-badge" :data-tone="repo.priority">{{ t('repos.priority_badge', { priority: t(`repos.priority_${repo.priority}`) }) }}</span>
              <span v-if="!repo.enabled" class="status-badge">{{ t('repos.disabled') }}</span>
              <span v-else-if="activity[repo.id]?.pauseReason" class="status-badge" data-tone="closed">{{ t(`repos.pause_${activity[repo.id].pauseReason}`) }}</span>
              <span v-else-if="activity[repo.id]?.lastAttemptFailed" class="status-badge" data-tone="closed">{{ t('repos.check_failed') }}</span>
              <span v-else class="status-badge" data-tone="enabled">{{ t('repos.enabled') }}</span>
            </div>
            <div class="repo-checks">
              <span>{{ t('repos.last_check') }}:
                <time v-if="activity[repo.id]?.lastCheckedAt" :datetime="activity[repo.id].lastCheckedAt!">{{ formatDate(new Date(activity[repo.id].lastCheckedAt!)) }}</time>
                <template v-else>{{ t('repos.not_checked') }}</template>
              </span>
              <span v-if="repo.enabled && !activity[repo.id]?.pauseReason">{{ t('repos.next_check') }}:
                <time v-if="activity[repo.id]?.nextCheckAt" :datetime="activity[repo.id].nextCheckAt!">{{ formatDate(new Date(activity[repo.id].nextCheckAt!)) }}</time>
                <template v-else>{{ t('repos.awaiting_check') }}</template>
              </span>
            </div>
            <p v-if="repo.enabled && repo.trackPullRequests && (activity[repo.id]?.pullsWithoutToken || activity[repo.id]?.pullsPaused)" class="repo-pr-warning">
              <AlertTriangle :size="14" aria-hidden="true" />
              {{ t(activity[repo.id]?.pullsWithoutToken ? 'repos.pr_without_token' : 'sync.pulls_paused') }}
            </p>
          </div>
          <div class="repo-inline-actions">
            <button
              v-if="repo.enabled"
              type="button"
              class="repo-button"
              :aria-label="t('sync.repo_named', { name: repositoryName(repo) })"
              :disabled="toggling || props.syncing"
              @click="emit('sync', repo)"
            >{{ t('sync.repo') }}</button>
            <button type="button" class="repo-button row-secondary" :aria-label="t(repo.enabled ? 'repos.disable_named' : 'repos.enable_named', { name: repositoryName(repo) })" :disabled="toggling" @click="toggle(repo)">{{ t(repo.enabled ? 'repos.disable' : 'repos.enable') }}</button>
            <button type="button" class="repo-button row-secondary" :aria-label="t('repos.edit_named', { name: repositoryName(repo) })" :disabled="toggling" @click="modal = { kind: 'editor', repo }">{{ t('repos.edit_action') }}</button>
            <button type="button" class="repo-button row-secondary" :aria-label="t('repos.remove_named', { name: repositoryName(repo) })" :disabled="toggling" @click="modal = { kind: 'remove', repo }">{{ t('repos.remove') }}</button>
          </div>
        </li>
      </ul>
      <nav v-if="pageCount > 1" class="repo-pagination" :aria-label="t('repos.pages')">
        <button type="button" class="repo-button" :disabled="page === 1" @click="page--">{{ t('repos.previous') }}</button>
        <p role="status">{{ t('repos.page', { page, total: pageCount }) }}</p>
        <button type="button" class="repo-button" :disabled="page === pageCount" @click="page++">{{ t('repos.next') }}</button>
      </nav>
    </template>

    <RepositoryEditor v-if="modal?.kind === 'editor'" :repository="modal.repo" :default-update-mode="defaultUpdateMode" @saved="saved" @close="closeModal" />
    <RepositoryRemoval v-else-if="modal?.kind === 'remove'" :repository="modal.repo" @removed="removed" @close="closeModal" />
  </section>
</template>

<style scoped>
.repos-view { width: min(100%, var(--workspace-width)); min-width: 0; justify-self: center; margin: 20px 0 28px; }
.repos-header, .repo-row, .repo-controls, .repo-pagination { display: flex; align-items: center; gap: 14px; flex-wrap: wrap; }
.repos-header, .repo-row { justify-content: space-between; }
.repos-header p { max-width: 54ch; margin-top: 6px; }
.repo-controls { margin-top: 24px; }
.repo-controls label { display: grid; gap: 6px; min-width: 0; }
.repo-controls label:first-child { flex: 1 1 200px; }
.repo-list { display: grid; gap: 10px; margin: 14px 0 0; padding: 0; list-style: none; }
.repo-row, .repos-empty { padding: 14px clamp(12px, 2vw, 20px); border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
.repo-row:hover, .repo-row:focus-within { border-color: var(--line-hover); }
.repo-info { flex: 1 1 230px; min-width: 0; overflow-wrap: anywhere; }
.repo-info h2 { margin: 0; font-size: 16px; }
.repo-name { display: inline-flex; align-items: center; gap: 4px; max-width: 100%; border: 0; padding: 0 2px; border-radius: 4px; text-align: start; background: transparent; font-weight: 600; }
.repo-name svg { flex: none; color: var(--accent); }
.repo-name:hover { color: var(--accent); }
.repo-info p { margin: 4px 0 0; font-size: .9rem; }
.repo-badges, .repo-checks { display: flex; flex-wrap: wrap; gap: 5px 12px; margin-top: 6px; }
.repo-checks { color: var(--muted); font-size: .85rem; }
.repo-checks time { color: #d7e3f1; }
.repo-info .repo-pr-warning { display: flex; align-items: baseline; gap: 6px; color: #f2d6a0; }
.repo-pr-warning svg { flex: none; }
.row-secondary { border-color: transparent; background: transparent; color: var(--muted); }
.repos-empty { margin-top: 20px; padding: 36px 16px; text-align: center; }
.repo-pagination { justify-content: flex-end; margin-top: 14px; }
.repo-pagination p { margin: 0; }
@media (prefers-reduced-motion: no-preference) {
  .repo-row { transition: border-color 110ms ease; }
  .repo-name { transition: color 110ms ease; }
}
</style>
