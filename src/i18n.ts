import { readonly, ref } from 'vue'

type Params = Record<string, string | number>
export type Message = { code: string; params?: Params }
export type Language = { preference: string; locale: string }
type Translation = string | Partial<Record<Intl.LDMLPluralRule, string>>
type Catalog = { code: string; name: string; messages: Record<string, Translation> }

const catalogs = new Map(Object.values(import.meta.glob<Catalog>('../locales/*.json', {
  eager: true,
  import: 'default',
})).map((catalog) => [catalog.code, catalog]))
export const languages = Array.from(catalogs.values(), ({ code, name }) => ({ code, name }))
const active = ref('en')
const chosen = ref('auto')
export const preference = readonly(chosen)

export function applyLanguage(language: Language) {
  chosen.value = language.preference
  active.value = catalogs.has(language.locale) ? language.locale : 'en'
  document.documentElement.lang = active.value
}

export function t(message: string | Message, params: Params = {}) {
  const code = typeof message === 'string' ? message : message.code
  const values = typeof message === 'string' ? params : message.params ?? {}
  return render(active.value, code, values) ?? render('en', code, values)
    ?? render('en', 'error.unknown', {})!
}

function render(locale: string, code: string, params: Params) {
  const entry = catalogs.get(locale)?.messages[code]
  const text = typeof entry === 'string' ? entry : typeof params.count === 'number'
    ? entry?.[new Intl.PluralRules(locale).select(params.count)] : undefined
  if (!text?.trim()) return undefined
  let missing = false
  const result = text.replace(/\{([a-zA-Z][a-zA-Z0-9_]*)\}/g, (_, key: string) => {
    const value = Object.hasOwn(params, key) ? params[key] : undefined
    if (typeof value === 'number') return new Intl.NumberFormat(locale).format(value)
    if (typeof value === 'string') return value
    missing = true
    return ''
  })
  return missing ? undefined : result
}

export function errorMessage(error: unknown, fallback: string): Message {
  // Never display raw IPC errors or pass their untrusted parameters to the UI.
  if (error && typeof error === 'object' && 'code' in error && typeof error.code === 'string' &&
      error.code.startsWith('error.') && Object.hasOwn(catalogs.get('en')!.messages, error.code)) {
    return { code: error.code }
  }
  return { code: fallback }
}

export function formatNumber(value: number) {
  return new Intl.NumberFormat(active.value).format(value)
}

export function formatRelative(value: Date, now = new Date()) {
  if (Number.isNaN(value.getTime())) return t('common.unavailable')
  const diff = value.getTime() - now.getTime()
  const abs = Math.abs(diff)
  const formatter = new Intl.RelativeTimeFormat(active.value, { numeric: 'auto' })
  if (abs < 45_000) return formatter.format(0, 'second')
  if (abs < 45 * 60_000) return formatter.format(Math.round(diff / 60_000), 'minute')
  if (abs < 22 * 3_600_000) return formatter.format(Math.round(diff / 3_600_000), 'hour')
  if (abs < 26 * 86_400_000) return formatter.format(Math.round(diff / 86_400_000), 'day')
  return formatDate(value)
}

export function formatDate(value: Date) {
  return Number.isNaN(value.getTime()) ? t('common.unavailable')
    : new Intl.DateTimeFormat(active.value, { dateStyle: 'medium', timeStyle: 'short' }).format(value)
}
