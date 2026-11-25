<script setup lang="ts">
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
  <section class="sync-log" aria-labelledby="sync-log-title">
    <h2 id="sync-log-title">{{ t('sync.log_title') }}</h2>
    <p v-if="!props.entries.length">{{ t('sync.log_empty') }}</p>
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
  </section>
</template>

<style scoped>
.sync-log { grid-row: 3; width: min(100%, 900px); justify-self: center; padding: 14px; border: 1px solid var(--line); border-radius: 12px; background: var(--surface); }
h2 { margin: 0 0 8px; font-size: 17px; }
.log-scroll { max-height: min(180px, 24vh); overflow: auto; }
ol { margin: 0; padding: 0; list-style: none; }
li { padding: 8px 0; overflow-wrap: anywhere; }
li + li { border-top: 1px solid var(--line); }
.log-meta { display: flex; flex-wrap: wrap; gap: 4px 10px; margin-bottom: 2px; color: var(--muted); font-size: .85rem; }
[data-level='error'] { color: #ffb6b9; }
[data-level='warning'], [data-level='warn'] { color: #f2d6a0; }
</style>
