import { invoke } from '@tauri-apps/api/core'
import { errorMessage, type Message } from './i18n'

/** GitHub URLs are the only allowed target; the backend validates them again. */
export function githubUrl(repoName: string, path: string) {
  return `https://github.com/${repoName}/${path}`
}

export function githubRepoUrl(repoName: string) {
  return `https://github.com/${repoName}`
}

export async function openExternal(url: string): Promise<Message | null> {
  try {
    await invoke('open_external_link', { url })
    return null
  } catch (reason) {
    return errorMessage(reason, 'error.open_link')
  }
}
