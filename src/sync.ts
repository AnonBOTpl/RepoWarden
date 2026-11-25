import type { Message } from './i18n'
import type { RepoConfig } from './repositories'

export type SyncActivity = Record<string, { lastActivityAt: string | null; lastCheckedAt: string | null }>

export type LogEntry = Message & {
  level: string
  repoId?: string
  repoName?: string
  at?: string
}

export type SyncLogEntry = LogEntry & { sequence: number; at: string }

export function canSync(repo: RepoConfig) {
  return repo.enabled && repo.mode === 'clone'
}

export function isSyncLogEntry(entry: LogEntry) {
  return /^(sync\.|error\.(sync_|state_|git_))/.test(entry.code) ||
    Boolean((entry.repoId || entry.repoName) && entry.code.startsWith('error.'))
}
