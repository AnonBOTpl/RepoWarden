<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { AlertTriangle, ChevronRight, ExternalLink, GitBranch, GitCommitHorizontal, MoreHorizontal, Plus, RefreshCw } from 'lucide-vue-next'
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'
import { errorMessage, formatDate, formatRelative, t, type Message } from '../i18n'
import { githubRepoUrl, githubUrl, openExternal } from '../links'
import { priorities, repositoryName, updateRepository, type RepoConfig, type UpdateMode } from '../repositories'
import type { SyncActivity } from '../sync'
import RepositoryDetails from './RepositoryDetails.vue'
import RepositoryEditor from './RepositoryEditor.vue'
import RepositoryRemoval from './RepositoryRemoval.vue'

const props = defineProps<{ syncing: boolean; syncingIds: string[]; progress: { done: number; total: number } | null }>()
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
const filters = ['all', 'high', 'enabled', 'paused'] as const
type StateFilter = typeof filters[number]
type SortOrder = 'name' | 'priority' | 'activity'
const viewKey = 'repowarden.repos-view'

function storedView(): { stateFilter?: StateFilter; order?: SortOrder } {
  try {
    const raw = localStorage.getItem(viewKey)
    const value: unknown = raw ? JSON.parse(raw) : null
    if (!value || typeof value !== 'object') return {}
    const { stateFilter, order } = value as Record<string, unknown>
    return {
      stateFilter: filters.includes(stateFilter as StateFilter) ? stateFilter as StateFilter : undefined,
      order: order === 'name' || order === 'priority' || order === 'activity' ? order : undefined,
    }
  } catch {
    return {}
  }
}

const savedView = storedView()
const query = ref('')
const stateFilter = ref<StateFilter>(savedView.stateFilter ?? 'all')
const order = ref<SortOrder>(savedView.order ?? 'name')
const page = ref(1)
const details = shallowRef<RepoConfig | null>(null)
const openMenu = ref<string | null>(null)
let detailsOpener: HTMLElement | null = null
let menuTrigger: HTMLElement | null = null
const modal = shallowRef<{ kind: 'editor'; repo: RepoConfig | null } | { kind: 'remove'; repo: RepoConfig } | null>(null)
const compareName = new Intl.Collator('en', { numeric: true, sensitivity: 'base' }).compare
let unlisten: UnlistenFn | undefined
let refreshTimer: ReturnType<typeof setTimeout> | undefined
let readVersion = 0
let disposed = false

const hasSyncTargets = computed(() => repositories.value?.some(repo => repo.enabled) ?? false)
const activityTimes = computed(() => new Map(Object.entries(activity.value).map(([id, state]) => [
  id, Date.parse(state.lastCommit?.at ?? state.lastActivityAt ?? ''),
] as const).filter(([, time]) => Number.isFinite(time))))

function compareActivity(a: RepoConfig, b: RepoConfig) {
  const first = activityTimes.value.get(a.id) ?? -Infinity
  const second = activityTimes.value.get(b.id) ?? -Infinity
  return first === second ? 0 : first > second ? -1 : 1
}

const matching = computed(() => {
  const search = query.value.trim().toLowerCase()
  return (repositories.value ?? [])
    .filter((repo) => {
      if (!repositoryName(repo).toLowerCase().includes(search)) return false
      if (stateFilter.value === 'high') return repo.priority === 'high'
      if (stateFilter.value === 'enabled') return repo.enabled
      if (stateFilter.value === 'paused') return !repo.enabled
      return true
    })
    .sort((a, b) => {
      const rank = order.value === 'priority' ? priorities.indexOf(a.priority) - priorities.indexOf(b.priority)
        : order.value === 'activity' ? compareActivity(a, b) : 0
      return rank || compareName(a.repo, b.repo) || compareName(a.owner, b.owner)
    })
})
const pageCount = computed(() => Math.max(1, Math.ceil(matching.value.length / pageSize)))
const visible = computed(() => matching.value.slice((page.value - 1) * pageSize, page.value * pageSize))

watch([query, order, stateFilter], () => { page.value = 1 })
watch(pageCount, (count) => { page.value = Math.min(page.value, count) })
watch([query, order, stateFilter, page], () => closeMenu())
watch([stateFilter, order], () => {
  try {
    localStorage.setItem(viewKey, JSON.stringify({ stateFilter: stateFilter.value, order: order.value }))
  } catch {
    // A blocked storage must not break filtering; the view just is not remembered.
  }
})

function commitOf(repoId: string) {
  return activity.value[repoId]?.lastCommit ?? null
}

function commitRelative(repoId: string) {
  const at = commitOf(repoId)?.at
  return at ? formatRelative(new Date(at)) : ''
}

function commitAbsolute(repoId: string) {
  const at = commitOf(repoId)?.at
  return at ? formatDate(new Date(at)) : ''
}

async function openRepository(repo: RepoConfig) {
  actionError.value = await openExternal(githubRepoUrl(`${repo.owner}/${repo.repo}`))
}

async function openCommit(repo: RepoConfig) {
  const sha = commitOf(repo.id)?.sha
  if (!sha) return
  actionError.value = await openExternal(githubUrl(`${repo.owner}/${repo.repo}`, `commit/${sha}`))
}

function errorText(repoId: string) {
  const message = activity.value[repoId]?.lastError
  return message ? t(message) : ''
}

function timeText(value: string | null | undefined, fallback: string) {
  return value ? formatRelative(new Date(value)) : t(fallback)
}

function timeTitle(value: string | null | undefined) {
  return value ? formatDate(new Date(value)) : ''
}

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
  document.addEventListener('pointerdown', onPointerDown)
  document.addEventListener('keydown', onKeydown)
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
  document.removeEventListener('pointerdown', onPointerDown)
  document.removeEventListener('keydown', onKeydown)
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

function toggleMenu(repoId: string, event: MouseEvent) {
  if (openMenu.value === repoId) {
    closeMenu(true)
    return
  }
  menuTrigger = event.currentTarget as HTMLElement
  openMenu.value = repoId
}

function closeMenu(refocus = false) {
  openMenu.value = null
  if (refocus && menuTrigger?.isConnected) menuTrigger.focus()
  menuTrigger = null
}

function onPointerDown(event: PointerEvent) {
  if (!openMenu.value) return
  if (event.target instanceof Element && event.target.closest('.row-menu')) return
  closeMenu()
}

function onKeydown(event: KeyboardEvent) {
  if (event.key !== 'Escape' || !openMenu.value) return
  event.stopPropagation()
  closeMenu(true)
}

function edit(repo: RepoConfig) {
  closeMenu()
  modal.value = { kind: 'editor', repo }
}

function remove(repo: RepoConfig) {
  closeMenu()
  modal.value = { kind: 'remove', repo }
}

function syncRepo(repo: RepoConfig) {
  closeMenu()
  emit('sync', repo)
}

async function toggle(repo: RepoConfig) {
  closeMenu()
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
  <RepositoryDetails
    v-if="details"
    :repository="details"
    :syncing="props.syncingIds.includes(details.id)"
    @back="closeDetails"
    @sync="emit('sync', details)"
  />
  <section v-show="!details" class="repos-view" aria-labelledby="repos-title">
    <header class="repos-header">
      <div>
        <div class="repos-heading">
          <h1 id="repos-title" ref="title" tabindex="-1">{{ t('welcome.title') }}</h1>
          <span v-if="repositories" class="repo-count" role="status" :aria-label="t('repos.matching', { count: matching.length })">{{ matching.length }}</span>
        </div>
        <p>{{ t('welcome.description') }}</p>
      </div>
      <div class="repo-inline-actions">
        <button type="button" class="repo-button" :disabled="!hasSyncTargets || toggling || props.syncing" @click="emit('sync', null)">
          <RefreshCw :size="16" :class="{ 'sync-spin': props.syncing }" aria-hidden="true" />{{ props.progress && props.progress.total > 1 ? t('sync.progress', props.progress) : t('sync.all') }}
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
        <div class="repo-filter" role="group" :aria-label="t('repos.filter')">
          <button
            v-for="value in filters"
            :key="value"
            type="button"
            class="repo-pill"
            :aria-pressed="stateFilter === value"
            @click="stateFilter = value"
          >{{ t(`repos.filter_${value}`) }}</button>
        </div>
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
      <TransitionGroup v-else tag="ul" name="repo" class="repo-list">
        <li
          v-for="repo in visible"
          :key="repo.id"
          class="repo-row"
          :class="{ 'is-syncing': props.syncingIds.includes(repo.id) }"
        >
          <div class="repo-info">
            <h2 class="repo-title">
              <button type="button" class="repo-name" :aria-label="t('details.open_named', { name: repositoryName(repo) })" @click="openDetails(repo, $event)">
                <span>{{ repositoryName(repo) }}</span><ChevronRight :size="16" aria-hidden="true" />
              </button>
              <button type="button" class="repo-link" :title="t('details.open_github')" :aria-label="t('details.open_repo', { name: repositoryName(repo) })" @click="openRepository(repo)">
                <ExternalLink :size="15" aria-hidden="true" />
              </button>
            </h2>
            <p class="repo-path" :title="repo.localPath ?? t('repos.mode_watch')">{{ repo.localPath ?? t('repos.mode_watch') }}</p>
            <p v-if="commitOf(repo.id)" class="repo-commit" :title="commitOf(repo.id)?.subject ?? t('repos.last_commit')">
              <GitCommitHorizontal :size="14" aria-hidden="true" />
              <button
                type="button"
                class="repo-commit-subject link-button"
                :aria-label="t('details.open_commit', { sha: commitOf(repo.id)?.sha.slice(0, 12) ?? '' })"
                @click="openCommit(repo)"
              >{{ commitOf(repo.id)?.subject || t('common.unavailable') }}</button>
              <time v-if="commitOf(repo.id)?.at" :datetime="commitOf(repo.id)?.at ?? undefined" :title="commitAbsolute(repo.id)">{{ commitRelative(repo.id) }}</time>
            </p>
            <div class="repo-meta">
              <div class="repo-badges">
                <span class="status-badge" :data-tone="repo.priority">{{ t('repos.priority_badge', { priority: t(`repos.priority_${repo.priority}`) }) }}</span>
                <span v-if="!repo.enabled" class="status-badge">{{ t('repos.disabled') }}</span>
                <span v-else-if="activity[repo.id]?.pauseReason" class="status-badge" data-tone="closed">{{ t(`repos.pause_${activity[repo.id].pauseReason}`) }}</span>
                <span v-else-if="activity[repo.id]?.lastAttemptFailed" class="status-badge" data-tone="closed">{{ t('repos.check_failed') }}</span>
                <span v-else class="status-badge" data-tone="enabled">{{ t('repos.enabled') }}</span>
              </div>
              <div class="repo-checks">
                <span>{{ t('repos.last_check') }}:
                  <time v-if="activity[repo.id]?.lastCheckedAt" :datetime="activity[repo.id].lastCheckedAt ?? undefined" :title="timeTitle(activity[repo.id]?.lastCheckedAt)">{{ timeText(activity[repo.id]?.lastCheckedAt, 'repos.not_checked') }}</time>
                  <template v-else>{{ t('repos.not_checked') }}</template>
                </span>
                <span v-if="repo.enabled && !activity[repo.id]?.pauseReason">{{ t('repos.next_check') }}:
                  <time v-if="activity[repo.id]?.nextCheckAt" :datetime="activity[repo.id].nextCheckAt ?? undefined" :title="timeTitle(activity[repo.id]?.nextCheckAt)">{{ timeText(activity[repo.id]?.nextCheckAt, 'repos.awaiting_check') }}</time>
                  <template v-else>{{ t('repos.awaiting_check') }}</template>
                </span>
              </div>
            </div>
            <p v-if="errorText(repo.id)" class="repo-error">{{ errorText(repo.id) }}</p>
            <p v-if="repo.enabled && repo.trackPullRequests && (activity[repo.id]?.pullsWithoutToken || activity[repo.id]?.pullsPaused)" class="repo-pr-warning">
              <AlertTriangle :size="14" aria-hidden="true" />
              {{ t(activity[repo.id]?.pullsWithoutToken ? 'repos.pr_without_token' : 'sync.pulls_paused') }}
            </p>
          </div>
          <div class="repo-actions">
            <button
              v-if="repo.enabled"
              type="button"
              class="repo-button"
              :aria-label="t('sync.repo_named', { name: repositoryName(repo) })"
              :disabled="toggling || props.syncingIds.includes(repo.id)"
              @click="syncRepo(repo)"
            >{{ t('sync.repo') }}</button>
            <div class="row-menu">
              <button
                type="button"
                class="repo-button icon-button"
                aria-haspopup="menu"
                :aria-expanded="openMenu === repo.id"
                :aria-label="t('repos.more_actions_named', { name: repositoryName(repo) })"
                @click="toggleMenu(repo.id, $event)"
              >
                <MoreHorizontal :size="18" aria-hidden="true" />
              </button>
              <ul v-if="openMenu === repo.id" class="row-menu-list" role="menu">
                <li role="none">
                  <button type="button" role="menuitem" :disabled="toggling" @click="toggle(repo)">{{ t(repo.enabled ? 'repos.disable' : 'repos.enable') }}</button>
                </li>
                <li role="none">
                  <button type="button" role="menuitem" :disabled="toggling" @click="edit(repo)">{{ t('repos.edit_action') }}</button>
                </li>
                <li role="none">
                  <button type="button" role="menuitem" class="danger" :disabled="toggling" @click="remove(repo)">{{ t('repos.remove') }}</button>
                </li>
              </ul>
            </div>
          </div>
        </li>
      </TransitionGroup>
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
.repos-heading { display: flex; align-items: center; gap: 10px; }
.repo-count {
  padding: 1px 8px;
  border: 1px solid var(--line);
  border-radius: 9999px;
  background: var(--field);
  color: var(--muted);
  font-size: .75rem;
  font-weight: 600;
}
.repo-controls { margin-top: 24px; padding-bottom: 14px; border-bottom: 1px solid var(--line); }
.repo-filter { display: flex; align-items: center; gap: 2px; padding: 3px; border: 1px solid var(--line); border-radius: 9px; background: var(--field); }
.repo-pill { padding: 4px 10px; border: 0; border-radius: 6px; background: transparent; color: var(--muted); font-size: .82rem; font-weight: 500; }
.repo-pill:not(:disabled):hover { background: var(--surface-hover); color: #e6edf3; }
.repo-pill[aria-pressed='true'] { background: var(--surface-hover); color: #e6edf3; }
.repo-pill[aria-pressed='true']:not(:disabled):hover { background: #232c38; }
.repo-controls label { display: grid; gap: 6px; min-width: 0; }
.repo-controls label:first-child { flex: 1 1 200px; }
.repo-list { display: grid; gap: 10px; margin: 14px 0 0; padding: 0; list-style: none; }
.repo-row, .repos-empty { padding: 16px clamp(14px, 2vw, 20px); border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
.repo-row { align-items: flex-start; }
.repo-row:hover, .repo-row:focus-within { border-color: var(--line-hover); background: var(--surface-hover); }
.repo-info { display: grid; flex: 1 1 230px; gap: 6px; min-width: 0; overflow-wrap: anywhere; }
.repo-info h2 { margin: 0; font-size: 16px; }
.repo-title { display: flex; align-items: center; gap: 3px; min-width: 0; }
.repo-link { display: grid; flex: none; padding: 3px; place-items: center; border: 0; border-radius: 5px; background: transparent; color: var(--muted); }
.repo-link:not(:disabled):hover { background: var(--field); color: var(--link); }
.repo-name { display: inline-flex; align-items: center; gap: 4px; max-width: 100%; border: 0; padding: 0 2px; border-radius: 4px; text-align: start; background: transparent; font-weight: 600; }
.repo-name svg { flex: none; color: var(--accent); }
.repo-name:hover { color: var(--accent); }
.repo-info p { margin: 0; font-size: .9rem; }
.repo-path { min-width: 0; overflow: hidden; color: var(--muted); font-family: 'Cascadia Mono', Consolas, monospace; font-size: .82rem; text-overflow: ellipsis; white-space: nowrap; }
.repo-meta { display: flex; flex-wrap: wrap; align-items: center; gap: 6px 16px; margin-top: 2px; }
.repo-badges, .repo-checks { display: flex; flex-wrap: wrap; align-items: center; gap: 5px 12px; }
.repo-checks { color: var(--muted); font-size: .85rem; }
.repo-checks time { color: #d7e3f1; }
.repo-commit { display: flex; align-items: baseline; gap: 6px; min-width: 0; }
.repo-commit svg { flex: none; align-self: center; color: var(--muted); }
.repo-commit-subject { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--link); }
.repo-commit time { flex: none; color: var(--muted); font-size: .85rem; }
.repo-error { margin-top: 4px; color: var(--warning); font-size: .85rem; }
.repo-info .repo-pr-warning { display: flex; align-items: baseline; gap: 6px; color: var(--warning); }
.repo-pr-warning svg { flex: none; }
.repo-actions { display: flex; flex: none; align-items: center; gap: 6px; margin-inline-start: auto; }
.icon-button { padding: 7px 9px; }
.row-menu { position: relative; }
.row-menu-list {
  position: absolute;
  z-index: 5;
  inset-inline-end: 0;
  top: calc(100% + 4px);
  min-width: 180px;
  margin: 0;
  padding: 4px;
  list-style: none;
  border: 1px solid var(--line);
  border-radius: 9px;
  background: var(--surface-hover);
  box-shadow: 0 10px 24px rgb(0 0 0 / 45%);
}
.row-menu-list button { width: 100%; padding: 8px 10px; border: 0; border-radius: 6px; text-align: start; background: transparent; color: inherit; font: inherit; }
.row-menu-list button:not(:disabled):hover, .row-menu-list button:focus-visible { background: var(--field); }
.row-menu-list button:disabled { opacity: .6; }
.row-menu-list .danger { color: var(--danger); }
.repos-empty { margin-top: 20px; padding: 36px 16px; text-align: center; }
.repo-pagination { justify-content: flex-end; margin-top: 14px; }
.repo-pagination p { margin: 0; }
.repo-enter-from { opacity: 0; transform: translateY(-4px); }
.repo-enter-active { transition: opacity 120ms ease, transform 120ms ease; }

@media (prefers-reduced-motion: no-preference) {
  .repo-row { transition: border-color 110ms ease, background-color 110ms ease; }
  .repo-name { transition: color 110ms ease; }
  .repo-pill { transition: background-color 120ms ease, color 120ms ease; }
  .repo-row.is-syncing { animation: row-pulse 1.8s ease-in-out infinite; }
  @keyframes row-pulse {
    50% { border-color: var(--accent); box-shadow: 0 0 0 1px rgb(155 213 180 / 30%); }
  }
}
@media (prefers-reduced-motion: reduce) {
  .repo-row.is-syncing { border-color: var(--accent); }
}
</style>
