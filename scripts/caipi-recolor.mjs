#!/usr/bin/env node
// CaipiVodka rebrand helper.
//
//  * Recolors every ORANGE colour (hue 12°–34°, saturation ≥ 55%) found in the launcher
//    sources (CSS / TS / HTML) to the CaipiVodka lime green (logo hue ≈ 83°), preserving
//    relative lightness/alpha so hover/active/glow variants keep working.
//    Amber/gold (hue ≥ 36°, used for "warn") and reds are left untouched.
//  * Replaces the visible "Aperol Spritz [MultiGPU]" strings with "CaipiVodka" in the
//    launcher sources and Tauri config (productName / window title).
//
// Usage (from the repo root):   node scripts/caipi-recolor.mjs [--dry]
// It is idempotent: running it twice changes nothing the second time.
import fs from 'node:fs'
import path from 'node:path'

const DRY = process.argv.includes('--dry')
const ROOT = process.cwd()
const SCAN = ['launcher/src', 'launcher/index.html', 'launcher/src-tauri/tauri.conf.json']
const EXTS = new Set(['.css', '.ts', '.tsx', '.js', '.html', '.json', '.svg'])
const HUE = 83 // lime of the CaipiVodka logo

function rgb2hsl(r, g, b) {
  r /= 255; g /= 255; b /= 255
  const mx = Math.max(r, g, b), mn = Math.min(r, g, b), l = (mx + mn) / 2
  if (mx === mn) return [0, 0, l]
  const d = mx - mn
  const s = l > 0.5 ? d / (2 - mx - mn) : d / (mx + mn)
  let h = mx === r ? (g - b) / d + (g < b ? 6 : 0) : mx === g ? (b - r) / d + 2 : (r - g) / d + 4
  return [h * 60, s, l]
}
function hsl2rgb(h, s, l) {
  h /= 360
  if (s === 0) { const v = Math.round(l * 255); return [v, v, v] }
  const q = l < 0.5 ? l * (1 + s) : l + s - l * s, p = 2 * l - q
  const f = (t) => {
    if (t < 0) t += 1; if (t > 1) t -= 1
    if (t < 1 / 6) return p + (q - p) * 6 * t
    if (t < 1 / 2) return q
    if (t < 2 / 3) return p + (q - p) * (2 / 3 - t) * 6
    return p
  }
  return [f(h + 1 / 3), f(h), f(h - 1 / 3)].map((v) => Math.round(v * 255))
}
const isOrange = (h, s) => h >= 12 && h <= 34 && s >= 0.55
// Orange is brighter than the logo's lime, so pull lightness down a bit (lime reads brighter).
const mapL = (l) => (l <= 0.65 ? 0.83 * l : 0.54 + ((l - 0.65) * 0.46) / 0.35)
function recolor(r, g, b) {
  const [h, s, l] = rgb2hsl(r, g, b)
  if (!isOrange(h, s)) return null
  return hsl2rgb(HUE, Math.min(s, 0.85), mapL(l))
}
const hex2 = (n) => n.toString(16).padStart(2, '0')
let count = 0

function recolorText(text) {
  // #rgb / #rrggbb / #rrggbbaa
  text = text.replace(/#([0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b/g, (m, hx) => {
    let a = ''
    if (hx.length === 3) hx = hx.split('').map((c) => c + c).join('')
    if (hx.length === 8) { a = hx.slice(6); hx = hx.slice(0, 6) }
    const [r, g, b] = [0, 2, 4].map((i) => parseInt(hx.slice(i, i + 2), 16))
    const n = recolor(r, g, b)
    if (!n) return m
    count++
    const up = hx === hx.toUpperCase() && hx !== hx.toLowerCase()
    const out = '#' + n.map(hex2).join('') + a
    return up ? out.toUpperCase() : out
  })
  // rgb(r, g, b) / rgba(r, g, b, a)  and bare "r, g, b" triples used with CSS vars
  text = text.replace(/\b(25[0-5]|2[0-4]\d|1?\d?\d)(\s*,\s*)(25[0-5]|2[0-4]\d|1?\d?\d)(\s*,\s*)(25[0-5]|2[0-4]\d|1?\d?\d)\b/g,
    (m, r, s1, g, s2, b) => {
      const n = recolor(+r, +g, +b)
      if (!n) return m
      count++
      return `${n[0]}${s1}${n[1]}${s2}${n[2]}`
    })
  // rgb(249 115 22 / 40%)  (space-separated modern syntax)
  text = text.replace(/(rgba?\(\s*)(\d{1,3})(\s+)(\d{1,3})(\s+)(\d{1,3})\b/g, (m, pre, r, s1, g, s2, b) => {
    const n = recolor(+r, +g, +b)
    if (!n) return m
    count++
    return `${pre}${n[0]}${s1}${n[1]}${s2}${n[2]}`
  })
  // hsl(h s% l%) / hsl(h, s%, l%) / hsla(...)
  text = text.replace(/(hsla?\(\s*)(\d+(?:\.\d+)?)(deg)?(\s*,?\s*)(\d+(?:\.\d+)?)%(\s*,?\s*)(\d+(?:\.\d+)?)%/g,
    (m, pre, h, deg, s1, s, s2, l) => {
      if (!isOrange(+h, +s / 100)) return m
      count++
      const nl = Math.round(mapL(+l / 100) * 100)
      return `${pre}${HUE}${deg || ''}${s1}${Math.min(+s, 85)}%${s2}${nl}%`
    })
  return text
}

function rebrandText(text) {
  return text
    .replace(/Aperol Spritz MultiGPU/g, 'CaipiVodka')
    .replace(/Aperol Spritz Multi-GPU/g, 'CaipiVodka Multi-GPU')
    .replace(/Aperol Spritz/g, 'CaipiVodka')
    .replace(/aperol-logo\.png/g, 'caipi-logo.png')
    .replace(/aperol-icon\.png/g, 'caipi-icon.png')
}

function walk(p, out = []) {
  if (!fs.existsSync(p)) return out
  const st = fs.statSync(p)
  if (st.isDirectory()) {
    if (['node_modules', 'dist', 'assets', 'target'].includes(path.basename(p))) return out
    for (const f of fs.readdirSync(p)) walk(path.join(p, f), out)
  } else if (EXTS.has(path.extname(p))) out.push(p)
  return out
}

let changed = 0
for (const entry of SCAN) {
  for (const file of walk(path.join(ROOT, entry))) {
    const before = fs.readFileSync(file, 'utf8')
    const c0 = count
    let after = recolorText(before)
    const isConf = file.endsWith('tauri.conf.json')
    after = rebrandText(after)
    if (isConf) after = after.replace(/"productName"\s*:\s*"[^"]*"/, '"productName": "CaipiVodka"')
    if (after !== before) {
      changed++
      console.log(`${DRY ? '[dry] ' : ''}${path.relative(ROOT, file)}  (${count - c0} cores)`)
      if (!DRY) fs.writeFileSync(file, after)
    }
  }
}
console.log(`\n${changed} arquivo(s) alterado(s), ${count} cor(es) laranja -> verde CaipiVodka${DRY ? ' (dry-run)' : ''}.`)
if (changed === 0) console.log('Nada a fazer (ja aplicado?).')
