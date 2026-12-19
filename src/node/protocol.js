const fs = require('fs')
const path = require('path')
const { Readable } = require('stream')
const url = require('url')
const mime = require('mime-types')
const { net } = require('electron')

const rootDir = path.resolve(__dirname, '../..')

/**
 * Handler for the `file:` scheme that serves files relative to the app root
 * and adds a strict Content-Security-Policy.
 * Use with `protocol.handle('file', ...)`.
 */
function createFileProtocolHandler() {
  // Content security policy
  const cspSrc = [
    "default-src 'none'",
    "script-src 'self'",
    "style-src 'self' 'unsafe-inline' data:",
    "img-src 'self' data:",
    "font-src 'self' data:",
    "media-src 'self' blob: mormiamp-file:",
    "object-src 'self' blob:",
    // Webamp loads skins and tracks through XHR/fetch
    "connect-src 'self' blob: mormiamp-file:",
  ]

  return async function (request) {
    const urlPath = decodeURIComponent(new URL(request.url).pathname)
    const filePath = path.normalize(path.join(rootDir, urlPath))
    const headers = {
      'Access-Control-Allow-Origin': '*',
      'Cache-Control': 'private, max-age=0',
      'Content-Security-Policy': cspSrc.join(';'),
      'X-Frame-Options': 'DENY',
    }

    const insideRoot = filePath === rootDir || filePath.startsWith(rootDir + path.sep)
    let stat
    try {
      stat = insideRoot ? fs.statSync(filePath) : null
    } catch (e) {
      stat = null
    }

    if (!stat || !stat.isFile()) {
      return new Response('Not found', { status: 404, headers })
    }

    headers['Content-Type'] = mime.contentType(path.extname(filePath)) || 'application/octet-stream'
    headers['Content-Length'] = String(stat.size)

    return new Response(Readable.toWeb(fs.createReadStream(filePath)), {
      status: 200,
      headers,
    })
  }
}

const MEDIA = /\.(mp3|flac|ogg|oga|opus|wav|m4a|aac|mp4|wsz|zip|eqf)$/i

/**
 * Handler for `mormiamp-file://local/<encodeURIComponent(absolute path)>`: streams
 * a local audio/skin file (with Range support) so a saved playlist can be restored
 * without reading every file into memory.
 */
function createLocalMediaHandler() {
  return async function (request) {
    const headers = { 'Access-Control-Allow-Origin': '*' }
    try {
      const filePath = decodeURIComponent(new URL(request.url).pathname.slice(1))
      if (!path.isAbsolute(filePath) || !MEDIA.test(filePath)) {
        return new Response('Forbidden', { status: 403, headers })
      }
      const res = await net.fetch(url.pathToFileURL(filePath).toString(), {
        headers: request.headers,
        bypassCustomProtocolHandlers: true,
      })
      const out = new Headers(res.headers)
      out.set('Access-Control-Allow-Origin', '*')
      if (!out.get('Content-Type') || out.get('Content-Type') === 'application/octet-stream') {
        out.set('Content-Type', mime.contentType(path.extname(filePath)) || 'application/octet-stream')
      }
      return new Response(res.body, { status: res.status, headers: out })
    } catch (e) {
      return new Response('Not found', { status: 404, headers })
    }
  }
}

module.exports = createFileProtocolHandler
module.exports.createLocalMediaHandler = createLocalMediaHandler
