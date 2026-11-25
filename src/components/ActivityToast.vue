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
      <div v-if="active.length" :key="active[0]!.id" class="toast">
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
.toast-region { position: fixed; inset-inline-end: 20px; bottom: 20px; z-index: 5; width: min(420px, calc(100% - 40px)); pointer-events: none; }
.toast { padding: 12px 16px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); box-shadow: 0 6px 18px #0008; overflow-wrap: anywhere; }
.toast ul { margin: 6px 0 0; padding: 0; list-style: none; }
.toast li, .toast p { margin: 2px 0; }
.activity-toast-enter-active, .activity-toast-leave-active { transition: opacity .15s ease; }
.activity-toast-leave-active { position: absolute; inset-inline: 0; bottom: 0; }
.activity-toast-enter-from, .activity-toast-leave-to { opacity: 0; }
@media (prefers-reduced-motion: reduce) { .activity-toast-enter-active, .activity-toast-leave-active { transition: none; } }
</style>
