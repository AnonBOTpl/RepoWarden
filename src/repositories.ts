import { invoke } from '@tauri-apps/api/core'
import { errorMessage, type Message } from './i18n'

export type RepositoryMode = 'clone' | 'watch'
export type BranchesMode = 'selected' | 'all'
export type UpdateMode = 'ff-safe' | 'fetch-only'
export const priorities = ['high', 'normal', 'low'] as const
export type Priority = typeof priorities[number]
export const notificationTypes = ['commits', 'pullRequests', 'forcePush', 'branches', 'prPushed'] as const

export interface RepositoryInput {
  url: string
  mode: RepositoryMode
  localPath: string | null
  partialClone: boolean
  branchesMode: BranchesMode
  selectedBranches: string[]
  updateMode: UpdateMode
  priority: Priority
  trackPullRequests: boolean
  notify: Record<typeof notificationTypes[number], boolean>
  muted: boolean
  enabled: boolean
}

export interface RepoConfig extends RepositoryInput {
  id: string
  owner: string
  repo: string
  managedByApp: boolean
}

export type PathCheck = 'missing' | 'empty' | 'matching_repo' | 'other_repo' | 'non_empty_no_git'

export function repositoryName(repo: RepoConfig) {
  return `${repo.owner}/${repo.repo}`
}

export function repositoryDraft(initial: RepoConfig | null, defaultUpdateMode: UpdateMode): RepositoryInput {
  return {
    url: initial?.url ?? '',
    mode: initial?.mode ?? 'clone',
    localPath: initial?.localPath ?? null,
    partialClone: initial?.partialClone ?? false,
    branchesMode: initial?.branchesMode ?? 'all',
    selectedBranches: [...(initial?.selectedBranches ?? [])],
    updateMode: initial?.updateMode ?? defaultUpdateMode,
    priority: initial?.priority ?? 'normal',
    trackPullRequests: initial?.trackPullRequests ?? true,
    notify: { ...(initial?.notify ?? { commits: true, pullRequests: true, forcePush: true, branches: false, prPushed: false }) },
    muted: initial?.muted ?? false,
    enabled: initial?.enabled ?? true,
  }
}

export function repositoryError(reason: unknown, fallback: string): Message {
  const message = errorMessage(reason, fallback)
  // Forward only parameters emitted by known domain errors, never raw Git output.
  const param = (() => {
    switch (message.code) {
      case 'error.git_redirect_named': return 'name'
      case 'error.repo_branch_missing': return 'branch'
      case 'error.repo_cloned_unsaved':
      case 'error.repo_delete_restore':
      case 'error.repo_delete_incomplete': return 'path'
    }
  })()
  if (!param) return message
  if (!reason || typeof reason !== 'object' || !('params' in reason) ||
      !reason.params || typeof reason.params !== 'object' || !Object.hasOwn(reason.params, param)) {
    return { code: fallback }
  }
  const value = (reason.params as Record<string, unknown>)[param]
  if (param === 'name' && (typeof value !== 'string' || !/^[A-Za-z0-9._-]{1,100}\/[A-Za-z0-9._-]{1,100}$/.test(value))) {
    return { code: 'error.git_redirect' }
  }
  return typeof value === 'string' ? { ...message, params: { [param]: value } } : { code: fallback }
}

export function updateRepository(repoId: string, patch: Partial<RepositoryInput>) {
  return invoke<RepoConfig>('update_repository', { repoId, patch })
}

export function saveRepository(repoId: string, input: RepositoryInput, original: RepoConfig | null) {
  if (!original) return invoke<RepoConfig>('add_repository', { input: { id: repoId, ...input } })

  const entries = Object.entries(input) as [keyof RepositoryInput, RepositoryInput[keyof RepositoryInput]][]
  const patch = Object.fromEntries(entries.filter(([key, value]) =>
    JSON.stringify(value) !== JSON.stringify(original[key]),
  )) as Partial<RepositoryInput>
  return Object.keys(patch).length ? updateRepository(repoId, patch) : Promise.resolve(original)
}
