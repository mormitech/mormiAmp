/**
 * Update logic without UI: asks the GitHub releases API for the latest
 * release, picks the right package, downloads it and verifies SHA-256.
 *
 * Deliberately no electron-updater: Squirrel.Mac needs a code-signed app,
 * which this project does not have. Only user-initiated, same as mormiCommander.
 */
const crypto = require('crypto')
const fs = require('fs')
const path = require('path')

const REPO = 'mormitech/mormiAmp'
const API_URL = `https://api.github.com/repos/${REPO}/releases/latest`
const RELEASES_PAGE = `https://github.com/${REPO}/releases`
const MAX_REDIRECTS = 5

function isAllowedUrl(raw) {
  let u
  try {
    u = new URL(raw)
  } catch (e) {
    return false
  }
  if (u.protocol !== 'https:') return false
  return (
    u.hostname === 'api.github.com' ||
    u.hostname === 'github.com' ||
    u.hostname.endsWith('.githubusercontent.com')
  )
}

/** fetch() restricted to GitHub hosts, following redirects manually. */
async function safeFetch(url, userAgent, signal) {
  let current = url
  for (let i = 0; i <= MAX_REDIRECTS; i++) {
    if (!isAllowedUrl(current)) {
      throw new Error(`Refusing to fetch ${current}`)
    }
    const res = await fetch(current, {
      redirect: 'manual',
      signal,
      headers: { 'User-Agent': userAgent, Accept: 'application/vnd.github+json' },
    })
    if (res.status >= 300 && res.status < 400 && res.headers.get('location')) {
      current = new URL(res.headers.get('location'), current).toString()
      continue
    }
    if (!res.ok) throw new Error(`GitHub answered HTTP ${res.status}`)
    return res
  }
  throw new Error('Too many redirects')
}

function parseVersion(v) {
  const m = /^v?(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?/.exec(String(v).trim())
  if (!m) return null
  return { nums: [+m[1], +m[2], +m[3]], pre: m[4] || '' }
}

/** True if version `a` is newer than version `b`. Unparseable (e.g. "dev") is never newer. */
function newer(a, b) {
  const pa = parseVersion(a)
  const pb = parseVersion(b)
  if (!pa || !pb) return false
  for (let i = 0; i < 3; i++) {
    if (pa.nums[i] !== pb.nums[i]) return pa.nums[i] > pb.nums[i]
  }
  if (pa.pre === pb.pre) return false
  if (!pa.pre) return true // release > pre-release
  if (!pb.pre) return false
  return pa.pre > pb.pre
}

/** Name of the release asset for this platform, matching artifactName in package.json. */
function packageName(platform, arch, version, linuxAppImage) {
  const v = String(version).replace(/^v/, '')
  if (platform === 'darwin') return `mormiAmp-${v}-mac-${arch}.zip`
  if (platform === 'win32') return `mormiAmp-${v}-win-${arch}.exe`
  if (platform === 'linux' && linuxAppImage) {
    // electron-builder names AppImages after the machine architecture
    const machine = { x64: 'x86_64', arm64: 'arm64', ia32: 'i386', armv7l: 'armv7l' }[arch] || arch
    return `mormiAmp-${v}-linux-${machine}.AppImage`
  }
  return null
}

/** Parses `sha256sum` output into { filename: hexdigest }. */
function parseSums(text) {
  const sums = {}
  for (const line of String(text).split(/\r?\n/)) {
    const m = /^([0-9a-fA-F]{64})\s+\*?(.+)$/.exec(line.trim())
    if (m) sums[m[2]] = m[1].toLowerCase()
  }
  return sums
}

async function latest(userAgent) {
  const res = await safeFetch(API_URL, userAgent)
  const rel = await res.json()
  return {
    version: String(rel.tag_name || '').replace(/^v/, ''),
    notes: rel.body || '',
    page: rel.html_url || RELEASES_PAGE,
    assets: (rel.assets || []).map((a) => ({
      name: a.name,
      size: a.size,
      url: a.browser_download_url,
    })),
  }
}

async function fetchSums(release, userAgent) {
  const asset = release.assets.find((a) => a.name === 'SHA256SUMS.txt')
  if (!asset) throw new Error('Release has no SHA256SUMS.txt')
  const res = await safeFetch(asset.url, userAgent)
  return parseSums(await res.text())
}

/**
 * Streams `asset` to `destDir`, verifying SHA-256; the file is deleted on mismatch.
 * `onProgress(done, total)` is throttled to every 200 ms.
 */
async function download(asset, expectedSha, destDir, userAgent, onProgress) {
  const res = await safeFetch(asset.url, userAgent)
  const total = Number(res.headers.get('content-length')) || asset.size || 0
  const dest = path.join(destDir, path.basename(asset.name))
  const hash = crypto.createHash('sha256')
  const out = fs.createWriteStream(dest)
  let done = 0
  let lastEmit = 0

  try {
    for await (const chunk of res.body) {
      hash.update(chunk)
      done += chunk.length
      if (!out.write(chunk)) {
        await new Promise((r) => out.once('drain', r))
      }
      const now = Date.now()
      if (onProgress && now - lastEmit >= 200) {
        lastEmit = now
        onProgress(done, total)
      }
    }
    await new Promise((resolve, reject) => {
      out.end((err) => (err ? reject(err) : resolve()))
    })
  } catch (e) {
    out.destroy()
    fs.rmSync(dest, { force: true })
    throw e
  }

  if (hash.digest('hex') !== expectedSha) {
    fs.rmSync(dest, { force: true })
    throw new Error('Checksum mismatch, the download was discarded')
  }
  if (onProgress) onProgress(done, total)
  return dest
}

module.exports = {
  REPO,
  RELEASES_PAGE,
  isAllowedUrl,
  newer,
  packageName,
  parseSums,
  latest,
  fetchSums,
  download,
}
