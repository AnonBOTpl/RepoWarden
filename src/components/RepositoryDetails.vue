<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { ExternalLink, RefreshCw } from 'lucide-vue-next'
import { computed, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'
import { eventMessage, type PullStatus, type RepoDetails, type RepoEvent } from '../events'
import { errorMessage, formatDate, formatNumber, t, type Message } from '../i18n'
import { githubRepoUrl, githubUrl, openExternal } from '../links'
import { repositoryName, type RepoConfig } from '../repositories'

const props = defineProps<{ repository: RepoConfig; syncing: boolean }>()
const emit = defineEmits<{ back: []; sync: [] }>()
const repoId = computed(() => props.repository.id)
const repoName = computed(() => repositoryName(props.repository))
const data = shallowRef<RepoDetails>()
const error = ref<Message>()
const linkError = ref<Message>()
const heading = ref<HTMLElement>()
const pullStatus = ref<PullStatus | 'all'>('all')
const statuses = ['open', 'draft', 'merged', 'closed'] as const
const pageSize = 20
const pullLimit = ref(pageSize)
const eventLimit = ref(pageSize)
const pulls = computed(() => (data.value?.pulls ?? []).filter(pull => pullStatus.value === 'all' || pull.status === pullStatus.value))
watch(pullStatus, () => { pullLimit.value = pageSize })
let unlisten: UnlistenFn | undefined
let disposed = false
let request = 0

async function openLink(url: string) {
  linkError.value = (await openExternal(url)) ?? undefined
}

function openEvent(event: RepoEvent) {
  if (event.url) void openLink(event.url)
}

async function refresh() {
  if (disposed) return
  const version = ++request
  error.value = undefined
  try {
    const details = await invoke<RepoDetails>('get_repo_details', { repoId: repoId.value })
    if (version === request) data.value = details
  } catch (reason) {
    if (version === request) error.value = errorMessage(reason, 'error.details_load')
  }
}

onMounted(async () => {
  heading.value?.focus()
  try {
    const stop = await listen<{ repoId: string }>('app://repo-state-changed', ({ payload }) => {
      if (payload.repoId === repoId.value) void refresh()
    })
    if (disposed) stop()
    else unlisten = stop
  } catch {
    // Initial loading does not depend on the event listener.
  }
  void refresh()
})

onUnmounted(() => {
  disposed = true
  request++
  unlisten?.()
})
</script>

<template>
  <section class="details-view" aria-labelledby="details-heading">
    <header>
      <div class="details-heading">
        <button type="button" class="repo-button" @click="emit('back')">{{ t('details.back') }}</button>
        <div class="details-title-block">
          <div class="details-title">
            <h1 id="details-heading" ref="heading" tabindex="-1">{{ data?.repoName ?? repoName }}</h1>
            <span class="status-badge" :data-tone="props.repository.priority">
              {{ t('repos.priority_badge', { priority: t(`repos.priority_${props.repository.priority}`) }) }}
            </span>
            <span class="status-badge" :data-tone="props.repository.enabled ? 'enabled' : undefined">
              {{ t(props.repository.enabled ? 'repos.enabled' : 'repos.disabled') }}
            </span>
          </div>
          <p v-if="props.repository.localPath" class="details-path" :title="t('details.path')">{{ props.repository.localPath }}</p>
        </div>
      </div>
      <div class="repo-inline-actions" role="group" :aria-label="t('details.actions')">
        <button type="button" class="repo-button" :disabled="!props.repository.enabled || props.syncing" @click="emit('sync')">
          <RefreshCw :size="16" aria-hidden="true" />{{ t('sync.repo') }}
        </button>
        <button type="button" class="repo-button" @click="openLink(githubRepoUrl(repoName))">
          <ExternalLink :size="16" aria-hidden="true" />{{ t('details.open_github') }}
        </button>
      </div>
    </header>
    <div v-if="error" class="repo-inline-actions">
      <p class="dialog-error" role="alert">{{ t(error) }}</p>
      <button type="button" class="repo-button" @click="refresh">{{ t('repos.retry') }}</button>
    </div>
    <p v-if="linkError" class="dialog-error" role="alert">{{ t(linkError) }}</p>
    <p v-if="!data && !error" role="status">{{ t('details.loading') }}</p>
    <template v-if="data">
      <section class="details-panel" aria-labelledby="details-commits">
        <h2 id="details-commits">{{ t(data.mode === 'watch' ? 'details.watch_previews' : 'details.commits') }}</h2>
        <p v-if="data.mode === 'watch'" class="details-meta">{{ t('details.watch_commits') }}</p>
        <p v-if="data.commitsWarning" class="dialog-error" role="status">{{ t(data.commitsWarning) }}</p>
        <p v-else-if="!data.commits.length">{{ t('details.no_commits') }}</p>
        <ul v-else>
          <li v-for="commit in data.commits" :key="commit.sha">
            <strong>
              <button type="button" class="link-button" :aria-label="t('details.open_commit', { sha: commit.sha.slice(0, 12) })" @click="openLink(githubUrl(data.repoName, `commit/${commit.sha}`))">{{ commit.subject || t('common.unavailable') }}</button>
            </strong>
            <div class="details-meta">
              <code>{{ commit.sha.slice(0, 12) }}</code>
              <span v-if="commit.author">{{ commit.author }}</span>
              <time v-if="commit.at" :datetime="commit.at">{{ formatDate(new Date(commit.at)) }}</time>
            </div>
          </li>
        </ul>
      </section>
      <section class="details-panel" aria-labelledby="details-pulls">
        <h2 id="details-pulls">{{ t('details.pulls') }}</h2>
        <p v-if="!data.trackPullRequests">{{ t('details.pulls_disabled') }}</p>
        <template v-else>
          <p v-if="data.pullsWithoutToken" class="details-meta">{{ t('repos.pr_without_token') }}</p>
          <p v-else-if="data.pullsPaused" class="details-meta">{{ t('sync.pulls_paused') }}</p>
          <p v-else-if="!data.pullsBaselineDone" class="details-meta">{{ t('details.pulls_pending') }}</p>
          <div v-if="data.pulls.length" class="pull-filter">
            <span id="pull-status-label">{{ t('details.pull_status') }}</span>
            <select v-model="pullStatus" class="repo-input" aria-labelledby="pull-status-label">
              <option value="all">{{ t('details.all_statuses') }}</option>
              <option v-for="status in statuses" :key="status" :value="status">{{ t(`details.pull_${status}`) }}</option>
            </select>
          </div>
          <p v-if="!pulls.length && data.pullsBaselineDone">{{ t('details.no_pulls') }}</p>
          <ul v-if="pulls.length">
            <li v-for="pull in pulls.slice(0, pullLimit)" :key="pull.number">
              <strong>
                <button type="button" class="link-button" :aria-label="t('details.open_pr', { number: pull.number })" @click="openLink(githubUrl(data.repoName, `pull/${pull.number}`))">#{{ formatNumber(pull.number) }} {{ pull.title }}</button>
              </strong>
              <div class="details-meta">
                <span class="status-badge" :data-tone="pull.status">{{ t(`details.pull_${pull.status}`) }}</span>
                <time :datetime="pull.updatedAt">{{ formatDate(new Date(pull.updatedAt)) }}</time>
              </div>
            </li>
          </ul>
          <button v-if="pulls.length > pullLimit" type="button" class="repo-button" @click="pullLimit += pageSize">{{ t('details.more_pulls') }}</button>
        </template>
      </section>
      <section class="details-panel" aria-labelledby="details-events">
        <h2 id="details-events">{{ t('details.events') }}</h2>
        <p v-if="!data.events.length">{{ t('details.no_events') }}</p>
        <ol v-else>
          <li v-for="event in data.events.slice(0, eventLimit)" :key="event.id">
            <div>{{ t(eventMessage(event, data.mode === 'watch')) }}</div>
            <div class="details-meta">
              <time :datetime="event.at">{{ formatDate(new Date(event.at)) }}</time>
              <button v-if="event.url" type="button" class="link-button" @click="openEvent(event)">{{ t('details.open_github') }}</button>
            </div>
          </li>
        </ol>
        <button v-if="data.events.length > eventLimit" type="button" class="repo-button" @click="eventLimit += pageSize">{{ t('details.more_events') }}</button>
      </section>
    </template>
  </section>
</template>

<style scoped>
.details-view { width: min(100%, var(--workspace-width)); min-width: 0; justify-self: center; margin: 20px 0 28px; overflow-wrap: anywhere; }
.details-view header, .details-meta, .pull-filter { display: flex; align-items: center; gap: 10px 16px; flex-wrap: wrap; }
.details-view header {
  position: sticky;
  top: 0;
  z-index: 2;
  justify-content: space-between;
  align-items: flex-start;
  padding: 4px 0 14px;
  border-bottom: 1px solid var(--line);
  background: var(--page);
}
.details-heading { display: flex; align-items: center; gap: 14px; min-width: 0; }
.details-title-block { min-width: 0; }
.details-title { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
.details-title h1 { font-size: 21px; overflow-wrap: anywhere; }
.details-path { margin: 4px 0 0; color: var(--muted); font-family: 'Cascadia Mono', Consolas, monospace; font-size: .82rem; overflow-wrap: anywhere; }
.details-panel { margin: 16px 0; padding: clamp(14px, 2vw, 22px); border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
.pull-filter { margin-bottom: 8px; }
.pull-filter select { max-width: 100%; }
.details-panel h2 { margin: 0 0 8px; font-size: 17px; }
.details-panel ol, .details-panel ul { padding: 0; margin: 0; list-style: none; }
.details-panel li { padding: 8px 0; }
.details-panel li + li { border-top: 1px solid var(--line); }
.details-meta { color: var(--muted); font-size: .9rem; }
</style>
