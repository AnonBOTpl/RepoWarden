<script setup lang="ts">
import { invoke } from '@tauri-apps/api/core'
import { onMounted, ref } from 'vue'
import type { AppConfig, AuthMode, AuthStatus, GitStatus } from '../settings'

const emit = defineEmits<{ busyChange: [busy: boolean] }>()
const title = ref<HTMLElement | null>(null)
const config = ref<AppConfig | null>(null)
const savedMode = ref<AuthMode>('auto')
const git = ref<GitStatus | null>(null)
const auth = ref<AuthStatus | null>(null)
const token = ref('')
const busy = ref(false)
const settingsMessage = ref('')
const authMessage = ref('')
const gitError = ref('')
const priorityLabels = { high: 'Wysoki', normal: 'Zwykły', low: 'Niski' }
const sources = { gh_cli: 'GitHub CLI (gh)', manual: 'Token ręczny', none: 'Brak' }

function message(error: unknown, fallback: string) {
  return typeof error === 'string' ? error : fallback
}

async function detectGit() {
  gitError.value = ''
  try {
    git.value = await invoke<GitStatus>('check_git_available')
  } catch {
    gitError.value = 'Nie udało się sprawdzić dostępności Git.'
  }
}

onMounted(() => {
  title.value?.focus()
  void detectGit()
  void invoke<AppConfig>('get_config').then((value) => {
    config.value = value
    savedMode.value = value.authMode
  }).catch(() => {
    settingsMessage.value = 'Nie udało się wczytać ustawień.'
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

async function saveConfig() {
  if (!config.value) return
  const next = config.value
  await run(async () => {
    try {
      await invoke('save_config', { config: next })
      if (savedMode.value !== next.authMode) {
        savedMode.value = next.authMode
        auth.value = null
        authMessage.value = ''
      }
      settingsMessage.value = 'Zapisano ustawienia.'
    } catch (error) {
      settingsMessage.value = message(error, 'Nie udało się zapisać ustawień.')
    }
  })
}

function verify() {
  return run(async () => {
    auth.value = null
    authMessage.value = 'Sprawdzanie połączenia…'
    try {
      const [result] = await Promise.all([invoke<AuthStatus>('verify_github_connection'), detectGit()])
      auth.value = result
      authMessage.value = result.error ?? 'Token GitHub jest poprawny.'
    } catch {
      authMessage.value = 'Nie udało się sprawdzić połączenia z GitHubem.'
    }
  })
}

function setToken() {
  return run(async () => {
    const value = token.value.trim()
    token.value = ''
    if (!value) return
    authMessage.value = 'Sprawdzanie tokena…'
    try {
      await invoke('set_manual_token', { token: value })
      auth.value = null
      authMessage.value = 'Zapisano token w Menedżerze poświadczeń Windows.'
    } catch (error) {
      const fallback = 'Nie udało się zapisać tokena.'
      const detail = message(error, fallback)
      authMessage.value = detail.includes(value) ? fallback : detail
    }
  })
}

function clearToken() {
  return run(async () => {
    token.value = ''
    try {
      await invoke('clear_manual_token')
      auth.value = null
      authMessage.value = 'Usunięto ręczny token.'
    } catch (error) {
      authMessage.value = message(error, 'Nie udało się usunąć ręcznego tokena.')
    }
  })
}

function formatReset(timestamp: number) {
  return new Date(timestamp * 1000).toLocaleString('pl-PL')
}

function rememberCloseAction(action: 'tray' | 'exit') {
  if (config.value) config.value.closeBehavior = action
}

defineExpose({ rememberCloseAction })
</script>

<template>
  <section class="settings-view" aria-labelledby="settings-title">
    <h1 id="settings-title" ref="title" tabindex="-1">Ustawienia</h1>
    <div class="settings-columns">
      <form class="settings-card" @submit.prevent="saveConfig">
        <h2>Aplikacja</h2>
        <fieldset v-if="config" :disabled="busy">
          <div class="intervals">
            <label v-for="(label, priority) in priorityLabels" :key="priority">
              {{ label }} (s)
              <input v-model.number="config.intervals[priority]" type="number" min="60" max="4294967295" step="1" required />
            </label>
          </div>
          <p>Interwały według priorytetu, minimum 60 sekund.</p>
          <label>
            Limit równoległości
            <input v-model.number="config.maxConcurrency" type="number" min="1" max="6" step="1" required />
          </label>
          <label>
            Przy zamykaniu okna
            <select v-model="config.closeBehavior">
              <option value="ask">Pytaj za każdym razem</option>
              <option value="tray">Ukryj w zasobniku</option>
              <option value="exit">Zakończ aplikację</option>
            </select>
          </label>
          <label class="checkbox">
            <input v-model="config.autostart" type="checkbox" />
            Uruchamiaj z Windowsem
          </label>
          <label>
            Źródło tokena GitHub
            <select v-model="config.authMode">
              <option value="auto">Automatycznie (gh, potem token ręczny)</option>
              <option value="manual">Tylko token ręczny</option>
            </select>
          </label>
          <button type="submit" class="settings-primary">Zapisz ustawienia</button>
        </fieldset>
        <p v-if="settingsMessage" role="status">{{ settingsMessage }}</p>
      </form>

      <section class="settings-card" aria-labelledby="github-title">
        <h2 id="github-title">GitHub i Git</h2>
        <p v-if="gitError" role="alert">{{ gitError }}</p>
        <p v-else-if="!git" role="status">Wykrywanie Git…</p>
        <p v-else-if="git.available">Git {{ git.version }}</p>
        <p v-else class="settings-warning" role="alert">Nie znaleziono Git lub nie można go uruchomić. Zainstaluj Git i sprawdź PATH.</p>

        <fieldset :disabled="busy">
          <label>
            Token ręczny (PAT)
            <input v-model="token" type="password" maxlength="1024" autocomplete="off" spellcheck="false" @keydown.enter.prevent="setToken" />
          </label>
          <div class="settings-actions">
            <button type="button" :disabled="!token.trim()" @click="setToken">Zapisz token</button>
            <button type="button" @click="clearToken">Usuń ręczny token</button>
          </div>
          <button type="button" class="settings-primary" :disabled="!config || config.authMode !== savedMode" @click="verify">Testuj połączenie</button>
        </fieldset>
        <p v-if="config && config.authMode !== savedMode">Zapisz zmianę źródła tokena przed testem połączenia.</p>
        <p v-if="authMessage" role="status">{{ authMessage }}</p>
        <dl v-if="auth">
          <dt>Źródło tokena</dt><dd>{{ sources[auth.source] }}</dd>
          <dt>Konto</dt><dd>{{ auth.username ?? '—' }}</dd>
          <dt>Pozostały limit API</dt><dd>{{ auth.rateLimitRemaining ?? '—' }}</dd>
          <template v-if="auth.rateLimitReset !== null">
            <dt>Odnowienie limitu</dt><dd>{{ formatReset(auth.rateLimitReset) }}</dd>
          </template>
        </dl>
        <p v-if="!auth?.connected" class="settings-warning">Śledzenie PR wymaga poprawnego tokena. Git dla publicznych repozytoriów nie wymaga tokena API.</p>
      </section>
    </div>
  </section>
</template>
