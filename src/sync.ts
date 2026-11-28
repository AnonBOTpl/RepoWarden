import type { RepoEvent } from './events'
import type { Message } from './i18n'
import type { GlobalStatus } from './settings'

export type SyncStatus = { status: GlobalStatus; resetAt?: number }

export type SyncActivity = Record<string, {
  lastActivityAt: string | null
  lastCheckedAt: string | null
  nextCheckAt: string | null
  pauseReason: 'auth_required' | 'not_found' | 'paused' | null
  lastAttemptFailed: boolean
  lastError: Message | null
  lastCommit: { sha: string; subject: string; author: string; at: string | null } | null
  pullsWithoutToken: boolean
  pullsPaused: boolean
}>

export type LogEntry = Message & {
  level: string
  repoId?: string
  repoName?: string
  at?: string
  event?: RepoEvent
}

export type SyncLogEntry = LogEntry & { sequence: number; at: string }

export function isSyncLogEntry(entry: LogEntry) {
  return /^(sync\.|error\.(sync_|state_|git_))/.test(entry.code) ||
    Boolean((entry.repoId || entry.repoName) && entry.code.startsWith('error.'))
}
