// Collects the license texts of all components of the program into THIRD-PARTY.txt.
// Usage: node tools/licenses.mjs <folder of the lucide-static package>
import { execFileSync } from 'node:child_process'
import { existsSync, readFileSync, readdirSync, writeFileSync } from 'node:fs'
import { join, dirname } from 'node:path'

const run = (...args) => execFileSync('cargo', args, { encoding: 'utf8', maxBuffer: 1 << 28 })
const used = new Set(
  run('tree', '--prefix', 'none', '-e', 'normal', '--format', '{p}')
    .split('\n')
    .map((l) => l.split(' ').slice(0, 2).join(' '))
)
const meta = JSON.parse(run('metadata', '--format-version', '1'))
const texts = new Map()
for (const p of meta.packages) {
  if (p.name === 'glint' || !used.has(`${p.name} v${p.version}`)) continue
  const dir = dirname(p.manifest_path)
  const files = readdirSync(dir).filter((f) => /^(license|copying|notice)/i.test(f))
  // For a choice of licenses, the MIT text is sufficient.
  const mit = files.filter((f) => /mit/i.test(f))
  const pick = mit.length ? mit : files.slice(0, 1)
  const body = pick.map((f) => readFileSync(join(dir, f), 'utf8').replace(/\r/g, '').trim()).join('\n\n')
  const key = body || `License: ${p.license}`
  texts.set(key, [...(texts.get(key) ?? []), `${p.name} ${p.version} (${p.license})  ${p.repository ?? ''}`])
}
const line = '='.repeat(78)
let out = 'Glint contains the following open source components.\n'
const lucide = process.argv[2] && join(process.argv[2], 'LICENSE')
if (lucide && existsSync(lucide)) out += `\n${line}\nLucide icons  https://lucide.dev\n${line}\n\n${readFileSync(lucide, 'utf8').trim()}\n`
for (const [body, names] of texts) out += `\n${line}\n${names.join('\n')}\n${line}\n\n${body}\n`
writeFileSync('THIRD-PARTY.txt', out)
console.log(`${texts.size} texts`)
