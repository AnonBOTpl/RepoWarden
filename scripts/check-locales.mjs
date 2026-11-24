import { readdirSync, readFileSync } from 'node:fs'

const directory = new URL('../locales/', import.meta.url)
const catalogs = new Map()
const problems = []
const problem = (file, detail) => problems.push(`${file}: ${detail}`)
const isRecord = (value) => value !== null && typeof value === 'object' && !Array.isArray(value)
const placeholders = (text) => JSON.stringify([...new Set(
  Array.from(text.matchAll(/\{([a-zA-Z][a-zA-Z0-9_]*)\}/g), (match) => match[1]),
)].sort())

for (const file of readdirSync(directory).filter((name) => name.endsWith('.json'))) {
  try {
    const catalog = JSON.parse(readFileSync(new URL(file, directory), 'utf8'))
    if (!isRecord(catalog) || typeof catalog.code !== 'string' || catalog.code === 'auto' ||
        `${catalog.code}.json` !== file || Intl.getCanonicalLocales(catalog.code)[0] !== catalog.code ||
        !Intl.PluralRules.supportedLocalesOf(catalog.code).length ||
        typeof catalog.name !== 'string' || !catalog.name.trim() || !isRecord(catalog.messages)) {
      problem(file, 'invalid catalog metadata')
    } else {
      catalogs.set(catalog.code, catalog.messages)
    }
  } catch (error) {
    problem(file, error.message)
  }
}

const reference = catalogs.get('pl')
if (!reference) problem('pl.json', 'reference catalog missing')
if (!catalogs.has('en')) problem('en.json', 'fallback catalog missing')
if (!Object.hasOwn(catalogs.get('en') ?? {}, 'error.unknown')) problem('en.json', 'generic error missing')

for (const [code, messages] of catalogs) {
  if (!reference) break
  const file = `${code}.json`
  const categories = new Intl.PluralRules(code).resolvedOptions().pluralCategories
  for (const key of Object.keys(messages)) {
    if (!Object.hasOwn(reference, key)) problem(file, `extra key: ${key}`)
  }
  for (const [key, original] of Object.entries(reference)) {
    if (!Object.hasOwn(messages, key)) {
      problem(file, `missing key: ${key}`)
      continue
    }
    const value = messages[key]
    const plural = isRecord(original)
    if (plural ? !isRecord(value) : typeof value !== 'string') {
      problem(file, `wrong message type: ${key}`)
      continue
    }
    if (plural) {
      for (const category of categories) {
        if (!Object.hasOwn(value, category)) problem(file, `missing plural form: ${key}.${category}`)
      }
      for (const category of Object.keys(value)) {
        if (!categories.includes(category)) problem(file, `extra plural form: ${key}.${category}`)
      }
    }
    const source = plural ? original.other : original
    for (const [form, text] of plural ? Object.entries(value) : [['text', value]]) {
      if (typeof text !== 'string' || !text.trim() || /[{}]/.test(text.replace(/\{[a-zA-Z][a-zA-Z0-9_]*\}/g, ''))) {
        problem(file, `empty, invalid or malformed text: ${key}.${form}`)
      } else if (typeof source !== 'string' || placeholders(text) !== placeholders(source) ||
          (plural && !text.includes('{count}'))) {
        problem(file, `placeholder mismatch: ${key}.${form}`)
      }
    }
  }
}

if (problems.length) {
  console.error(problems.join('\n'))
  process.exitCode = 1
} else {
  console.log(`Validated ${catalogs.size} locale catalogs.`)
}
