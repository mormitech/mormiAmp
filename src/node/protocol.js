const fs = require('fs')
const path = require('path')
const { Readable } = require('stream')
const mime = require('mime-types')
const { app } = require('electron')

const rootDir = path.resolve(__dirname, '../..')

/**
 * Handler for the `file:` scheme that serves files relative to the app root
 * and adds a strict Content-Security-Policy.
 * Use with `protocol.handle('file', ...)`.
 */
function createFileProtocolHandler() {
  const isDev = !app.isPackaged

  // Content security policy
  const cspSrc = [
    "default-src 'none'",
    "script-src 'self'",
    "style-src 'self' 'unsafe-inline' data:",
    "img-src 'self' data:",
    "font-src 'self' data:",
    "media-src 'self' blob:",
    "object-src 'self' blob:",
    // Webamp loads skins and tracks through XHR/fetch
    "connect-src 'self' blob:",
  ]

  if (isDev) {
    cspSrc.push("connect-src 'self' blob: ws://127.0.0.1:54439")
  }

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

module.exports = createFileProtocolHandler
