<script setup lang="ts">
import { computed, onUnmounted, shallowRef } from 'vue'
import { t } from '../i18n'
import { eventMessage, type RepoEvent } from '../events'

const active = shallowRef<RepoEvent[]>([])
let timer: ReturnType<typeof setTimeout> | undefined
const repositoryCount = computed(() => new Set(active.value.map(event => event.repoId)).size)
const title = computed(() => active.value.length === 1
  ? t('notification.repo_title', { repo: active.value[0]!.repoName })
  : t('notification.batch_title', {
    count: active.value.length,
    repositories: t('notification.repo_count', { count: repositoryCount.value }),
  }))

function show(events: RepoEvent[]) {
  if (!events.length) return
  clearTimeout(timer)
  active.value = events
  timer = setTimeout(dismiss, 10000)
}

function dismiss() {
  clearTimeout(timer)
  active.value = []
}

onUnmounted(() => clearTimeout(timer))
defineExpose({ show })
</script>

<template>
  <div class="toast-region" role="status" aria-atomic="true">
    <Transition name="activity-toast">
      <div v-if="active.length" class="toast">
        <strong>{{ title }}</strong>
        <ul>
          <li v-for="event in active.slice(0, 3)" :key="event.id">
            {{ active.length === 1 ? t(eventMessage(event)) : t('notification.batch_line', { repo: event.repoName, change: t(eventMessage(event)) }) }}
          </li>
        </ul>
        <p v-if="active.length > 3">{{ t('notification.more', { count: active.length - 3 }) }}</p>
      </div>
    </Transition>
  </div>
</template>

<style scoped>
.toast { margin-block-end: 8px; padding: 8px 14px; border: 1px solid var(--line); border-inline-start: 3px solid var(--accent); border-radius: 9px; background: var(--surface); }
.toast ul { margin: 4px 0 0; padding: 0; list-style: none; }
.toast strong, .toast li { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.toast li, .toast p { margin: 2px 0; font-size: .9rem; line-height: 1.35; }
@media (max-height: 540px) {
  .toast li:nth-child(n+2), .toast p { display: none; }
}
@media (prefers-reduced-motion: no-preference) {
  .activity-toast-enter-active { transition: opacity 160ms ease-out, transform 160ms ease-out; }
  .activity-toast-leave-active { transition: opacity 120ms ease-in, transform 120ms ease-in; }
  .activity-toast-enter-from, .activity-toast-leave-to { opacity: 0; transform: translateY(6px); }
}
</style>
