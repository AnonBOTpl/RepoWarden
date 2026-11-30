<script setup lang="ts">
import { ChevronRight } from 'lucide-vue-next'
import { formatDate, t } from '../i18n'
import type { SyncLogEntry } from '../sync'

const props = defineProps<{ entries: SyncLogEntry[] }>()

function levelLabel(level: string) {
  if (level === 'error') return 'sync.log_error'
  if (level === 'warning' || level === 'warn') return 'sync.log_warning'
  return 'sync.log_info'
}
</script>

<template>
  <details class="sync-log">
    <summary>
      <ChevronRight class="log-chevron" :size="16" aria-hidden="true" />
      <span id="sync-log-title">{{ t('sync.log_title') }}</span>
      <span class="log-count">{{ props.entries.length }}</span>
      <span v-if="props.entries[0]" class="log-preview" :data-level="props.entries[0].level">
        {{ props.entries[0].repoName ? `${props.entries[0].repoName}: ` : '' }}{{ t(props.entries[0]) }}
      </span>
    </summary>
    <p v-if="!props.entries.length" class="log-empty">{{ t('sync.log_empty') }}</p>
    <div v-else class="log-scroll" role="region" aria-labelledby="sync-log-title" tabindex="0">
      <ol>
        <li v-for="entry in props.entries" :key="entry.sequence">
          <div class="log-meta">
            <time :datetime="entry.at">{{ formatDate(new Date(entry.at)) }}</time>
            <span :data-level="entry.level">{{ t(levelLabel(entry.level)) }}</span>
            <strong v-if="entry.repoName">{{ entry.repoName }}</strong>
          </div>
          <div>{{ t(entry) }}</div>
        </li>
      </ol>
    </div>
  </details>
</template>

<style scoped>
.sync-log { min-width: 0; border: 1px solid var(--line); border-radius: 9px; background: var(--surface); }
summary { display: flex; align-items: center; gap: 9px; min-height: 38px; padding: 6px 12px; border-radius: 8px; cursor: pointer; list-style: none; font-weight: 600; }
summary:hover { background: var(--surface-hover); }
summary::-webkit-details-marker { display: none; }
.log-chevron { flex: none; color: var(--muted); }
.sync-log[open] .log-chevron { transform: rotate(90deg); }
.log-count { padding: 0 6px; border-radius: 5px; background: var(--field); color: var(--muted); font-size: .75rem; font-weight: 600; }
.log-preview { min-width: 0; margin-inline-start: auto; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--muted); font-size: .85rem; font-weight: 400; }
.sync-log[open] .log-preview { display: none; }
.log-scroll { max-height: min(180px, 20vh); padding: 0 12px; overflow: auto; border-radius: 0 0 8px 8px; background: var(--page); }
.log-empty { margin: 0; padding: 2px 12px 12px; }
@media (prefers-reduced-motion: no-preference) {
  summary { transition: background-color 110ms ease; }
  .log-chevron { transition: transform 150ms ease-out; }
  .sync-log[open] .log-scroll, .sync-log[open] .log-empty { animation: view-in 150ms ease-out; }
}
ol { margin: 0; padding: 0; list-style: none; }
li { padding: 8px 0; overflow-wrap: anywhere; }
li + li { border-top: 1px solid var(--line); }
.log-meta { display: flex; flex-wrap: wrap; gap: 4px 10px; margin-bottom: 2px; color: var(--muted); font-size: .85rem; }
[data-level='error'] { color: var(--danger); }
[data-level='warning'], [data-level='warn'] { color: var(--warning); }
</style>
