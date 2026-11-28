import type { Message } from './i18n'
import type { UpdateMode } from './repositories'

export type GlobalStatus = 'idle' | 'syncing' | 'error' | 'offline' | 'rate_limited'
export type AuthMode = 'auto' | 'manual'

export interface AppConfig {
  schemaVersion: number
  language: string
  intervals: { high: number; normal: number; low: number }
  maxConcurrency: number
  notifications: { batchWindowSeconds: number }
  defaultUpdateMode: UpdateMode
  defaultCloneDir?: string | null
  closeBehavior: 'ask' | 'tray' | 'exit'
  autostart: boolean
  authMode: AuthMode
}

export interface GitStatus {
  available: boolean
  version: string | null
}

export interface AuthStatus {
  connected: boolean
  source: 'gh_cli' | 'manual' | 'none'
  username: string | null
  rateLimitRemaining: number | null
  rateLimitReset: number | null
  error: Message[]
}
