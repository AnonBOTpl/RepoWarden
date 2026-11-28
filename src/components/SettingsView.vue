<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { onMounted, ref } from 'vue'
import { applyLanguage, errorMessage, formatDate, formatNumber, languages, preference, t, type Language, type Message } from '../i18n'
import type { AppConfig, AuthMode, AuthStatus, GitStatus } from '../settings'

const emit = defineEmits<{ busyChange: [busy: boolean]; close: [] }>()
const title = ref<HTMLElement | null>(null)
const config = ref<AppConfig | null>(null)
const savedMode = ref<AuthMode>('auto')
const git = ref<GitStatus | null>(null)
const auth = ref<AuthStatus | null>(null)
const token = ref('')
const busy = ref(false)
const settingsMessage = ref<Message | null>(null)
const selectedLanguage = ref(preference.value)
const authMessages = ref<Message[]>([])
const gitError = ref(false)
const priorities = ['high', 'normal', 'low'] as const
const intervals = ref<Record<typeof priorities[number], number>>({ high: 5, normal: 30, low: 360 })

function changeLanguage() {
  return run(async () => {
    try {
      applyLanguage(await invoke<Language>('set_language', { preference: selectedLanguage.value }))
    } catch (error) {
      selectedLanguage.value = preference.value
      settingsMessage.value = errorMessage(error, 'error.language_save')
    }
  })
}

async function detectGit() {
  gitError.value = false
  try {
    git.value = await invoke<GitStatus>('check_git_available')
  } catch {
    gitError.value = true
  }
}

onMounted(() => {
  title.value?.focus()
  void detectGit()
  void invoke<AppConfig>('get_config').then((value) => {
    config.value = value
    savedMode.value = value.authMode
    intervals.value = {
      high: value.intervals.high / 60,
      normal: value.intervals.normal / 60,
      low: value.intervals.low / 60,
    }
  }).catch(() => {
    settingsMessage.value = { code: 'error.settings_load' }
  })
})

async function run(action: () => Promise<void>) {
  if (busy.value) return
  busy.value = true
  emit('busyChange', true)
  try {
    await action()
  } finally {
    busy.value = false
    emit('busyChange', false)
  }
}

function pickDefaultCloneDir() {
  return run(async () => {
    settingsMessage.value = null
    try {
      const path = await invoke<string | null>('pick_repository_folder')
      if (config.value && path !== null) config.value.defaultCloneDir = path
    } catch (error) {
      settingsMessage.value = errorMessage(error, 'repos.folder_pick_error')
    }
  })
}

async function saveConfig(event: SubmitEvent) {
  if (!config.value || !(event.currentTarget instanceof HTMLFormElement)) return
  const invalid = event.currentTarget.querySelector<HTMLInputElement>('input:invalid')
  if (invalid) {
    settingsMessage.value = {
      code: invalid.name === 'maxConcurrency' ? 'error.config_concurrency'
        : invalid.name === 'batchWindow' ? 'error.config_notifications' : 'error.config_intervals',
    }
    invalid.focus()
    return
  }
  const next = config.value
  next.intervals = {
    high: Math.round(intervals.value.high * 60),
    normal: Math.round(intervals.value.normal * 60),
    low: Math.round(intervals.value.low * 60),
  }
  await run(async () => {
    try {
      await invoke('save_config', { config: next })
      if (savedMode.value !== next.authMode) {
        savedMode.value = next.authMode
        auth.value = null
        authMessages.value = []
      }
      settingsMessage.value = { code: 'settings.saved' }
    } catch (error) {
      settingsMessage.value = errorMessage(error, 'error.settings_save')
    }
  })
}

function verify() {
  return run(async () => {
    auth.value = null
    authMessages.value = [{ code: 'settings.connection_testing' }]
    try {
      const [result] = await Promise.all([invoke<AuthStatus>('verify_github_connection'), detectGit()])
      auth.value = result
      authMessages.value = result.error.length ? result.error : [{ code: 'settings.token_valid' }]
    } catch {
      authMessages.value = [{ code: 'error.connection_test' }]
    }
  })
}

function setToken() {
  return run(async () => {
    const value = token.value.trim()
    token.value = ''
    if (!value) return
    authMessages.value = [{ code: 'settings.token_testing' }]
    try {
      await invoke('set_manual_token', { token: value })
      auth.value = null
      authMessages.value = [{ code: 'settings.token_saved' }]
    } catch (error) {
      authMessages.value = [errorMessage(error, 'error.token_save')]
    }
  })
}

function clearToken() {
  return run(async () => {
    token.value = ''
    try {
      await invoke('clear_manual_token')
      auth.value = null
      authMessages.value = [{ code: 'settings.token_removed' }]
    } catch (error) {
      authMessages.value = [errorMessage(error, 'error.token_remove')]
    }
  })
}

function rememberCloseAction(action: 'tray' | 'exit') {
  if (config.value) config.value.closeBehavior = action
}

defineExpose({ rememberCloseAction })
</script>

<template>
  <section class="settings-view" aria-labelledby="settings-title">
    <header class="settings-header">
      <h1 id="settings-title" ref="title" tabindex="-1">{{ t('settings.title') }}</h1>
      <button type="button" class="repo-button" :disabled="busy" @click="emit('close')">{{ t('settings.close') }}</button>
    </header>
    <div class="settings-columns">
      <form class="settings-card" novalidate @submit.prevent="saveConfig">
        <h2>{{ t('settings.application') }}</h2>
        <fieldset :disabled="busy">
          <label>
            {{ t('settings.language') }}
            <select v-model="selectedLanguage" @change="changeLanguage">
              <option value="auto">{{ t('settings.language_auto') }}</option>
              <option v-for="language in languages" :key="language.code" :value="language.code" :lang="language.code">{{ language.name }}</option>
            </select>
          </label>
        </fieldset>
        <fieldset v-if="config" :disabled="busy">
          <div class="intervals">
            <label v-for="priority in priorities" :key="priority">
              {{ t(`settings.priority_${priority}`) }}
              <input v-model.number="intervals[priority]" name="intervals" type="number" min="1" max="71582788" step="any" required />
            </label>
          </div>
          <p>{{ t('settings.intervals') }}</p>
          <label>
            {{ t('settings.batch_window') }}
            <input v-model.number="config.notifications.batchWindowSeconds" name="batchWindow" type="number" min="0" max="600" step="1" required />
          </label>
          <label>
            {{ t('settings.concurrency') }}
            <input v-model.number="config.maxConcurrency" name="maxConcurrency" type="number" min="1" max="6" step="1" required />
          </label>
          <label>
            {{ t('settings.close_behavior') }}
            <select v-model="config.closeBehavior">
              <option value="ask">{{ t('settings.close_ask') }}</option>
              <option value="tray">{{ t('settings.close_tray') }}</option>
              <option value="exit">{{ t('settings.close_exit') }}</option>
            </select>
          </label>
          <label class="checkbox">
            <input v-model="config.autostart" type="checkbox" />
            {{ t('settings.autostart') }}
          </label>
          <label>
            {{ t('settings.auth_mode') }}
            <select v-model="config.authMode">
              <option value="auto">{{ t('settings.auth_auto') }}</option>
              <option value="manual">{{ t('settings.auth_manual') }}</option>
            </select>
          </label>
          <label>
            {{ t('settings.default_clone_dir') }}
            <input :value="config.defaultCloneDir ?? ''" :placeholder="t('settings.default_clone_dir_empty')" readonly />
          </label>
          <div class="settings-actions">
            <button type="button" @click="pickDefaultCloneDir">{{ t('repos.folder_pick') }}</button>
            <button type="button" :disabled="!config.defaultCloneDir" @click="config.defaultCloneDir = null">{{ t('settings.default_clone_dir_clear') }}</button>
          </div>
          <button type="submit" class="settings-primary">{{ t('settings.save') }}</button>
        </fieldset>
        <p v-if="settingsMessage" role="status">{{ t(settingsMessage) }}</p>
      </form>

      <section class="settings-card" aria-labelledby="github-title">
        <h2 id="github-title">{{ t('settings.git_section') }}</h2>
        <p v-if="gitError" role="alert">{{ t('error.git_check') }}</p>
        <p v-else-if="!git" role="status">{{ t('settings.git_detecting') }}</p>
        <p v-else-if="git.available">{{ t('settings.git_version', { version: git.version ?? t('common.unavailable') }) }}</p>
        <p v-else class="settings-warning" role="alert">{{ t('settings.git_missing') }}</p>

        <fieldset :disabled="busy">
          <label>
            {{ t('settings.pat') }}
            <input v-model="token" type="password" maxlength="1024" autocomplete="off" spellcheck="false" @keydown.enter.prevent="setToken" />
          </label>
          <div class="settings-actions">
            <button type="button" :disabled="!token.trim()" @click="setToken">{{ t('settings.token_save') }}</button>
            <button type="button" @click="clearToken">{{ t('settings.token_remove') }}</button>
          </div>
          <button type="button" class="settings-primary" :disabled="!config || config.authMode !== savedMode" @click="verify">{{ t('settings.connection_test') }}</button>
        </fieldset>
        <p v-if="config && config.authMode !== savedMode">{{ t('settings.auth_mode_unsaved') }}</p>
        <p v-if="authMessages.length" role="status">{{ authMessages.map((message) => t(message)).join(' ') }}</p>
        <dl v-if="auth">
          <dt>{{ t('settings.token_source') }}</dt><dd>{{ t(`settings.source_${auth.source}`) }}</dd>
          <dt>{{ t('settings.account') }}</dt><dd>{{ auth.username ?? t('common.unavailable') }}</dd>
          <dt>{{ t('settings.rate_remaining') }}</dt><dd>{{ auth.rateLimitRemaining === null ? t('common.unavailable') : formatNumber(auth.rateLimitRemaining) }}</dd>
          <template v-if="auth.rateLimitReset !== null">
            <dt>{{ t('settings.rate_reset') }}</dt><dd>{{ formatDate(new Date(auth.rateLimitReset * 1000)) }}</dd>
          </template>
        </dl>
        <p v-if="!auth?.connected" class="settings-warning">{{ t('settings.pr_warning') }}</p>
      </section>
    </div>
  </section>
</template>
