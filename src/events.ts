import type { Message } from './i18n'
import type { RepositoryMode } from './repositories'

export type CommitPreview = { sha: string; subject: string; author: string; at?: string | null }
export type PullStatus = 'open' | 'draft' | 'merged' | 'closed'
export type Pull = { number: number; status: PullStatus; headSha: string; updatedAt: string; title: string }

type EventKind = 'commits_pushed' | 'force_pushed' | 'branch_created' | 'branch_deleted' |
  'pr_opened' | 'pr_ready' | 'pr_merged' | 'pr_closed' | 'pr_reopened' | 'pr_pushed' | 'repo_unavailable'

export type RepoEvent = {
  id: string
  repoId: string
  repoName: string
  kind: EventKind
  branch: string | null
  prNumber: number | null
  title: string | null
  count: number | null
  oldSha: string | null
  newSha: string | null
  commitsPreview: CommitPreview[]
  url: string | null
  at: string
}

export type RepoDetails = {
  repoName: string
  mode: RepositoryMode
  commits: CommitPreview[]
  commitsWarning: Message | null
  pulls: Pull[]
  trackPullRequests: boolean
  pullsBaselineDone: boolean
  pullsWithoutToken: boolean
  pullsPaused: boolean
  events: RepoEvent[]
}

export function eventMessage(event: RepoEvent, showSha = true): Message {
  const { kind, count, oldSha, newSha } = event
  const branch = event.branch ?? ''
  switch (kind) {
    case 'commits_pushed':
      if (count !== null) return { code: 'sync.commits_pushed', params: { branch, count } }
      if (showSha && oldSha && newSha) {
        return { code: 'sync.watch_sha_changed', params: { branch, old: oldSha.slice(0, 12), new: newSha.slice(0, 12) } }
      }
      return { code: 'sync.commits_unknown', params: { branch } }
    case 'branch_created':
      if (count !== null) return { code: 'sync.branches_created', params: { count } }
      return { code: 'sync.branch_created', params: { branch } }
    case 'branch_deleted':
    case 'force_pushed':
      return { code: `sync.${kind}`, params: { branch } }
    case 'repo_unavailable':
      return { code: 'sync.repo_unavailable' }
    default:
      return { code: `sync.${kind}`, params: { number: event.prNumber ?? 0, title: event.title ?? '' } }
  }
}
