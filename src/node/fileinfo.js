/**
 * "File Info" window (double-click on the title): shows the tags and technical
 * info of the playing file and lets you edit the ID3 tag of MP3 files.
 */
const fs = require('fs')
const path = require('path')
const { app, BrowserWindow, ipcMain } = require('electron')

const NodeID3 = require('node-id3')
const GENRES = require('../fileinfo/genres.json')

const rootDir = path.resolve(__dirname, '../..')
const EDITABLE = /\.mp3$/i

let win = null
let current = null // { path, fallback, editable, resolve, saved }

function channelsText(n) {
  if (n === 1) return 'mono'
  if (n === 2) return 'stereo'
  return n ? `${n} channels` : ''
}

function lengthText(seconds) {
  if (seconds == null || !isFinite(seconds)) return ''
  const s = Math.round(seconds)
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`
}

function text(value) {
  if (value == null) return ''
  if (Array.isArray(value)) return value.map(text).filter(Boolean).join(', ')
  if (typeof value === 'object') return typeof value.text === 'string' ? value.text : ''
  return String(value)
}

/** Reads tags + technical info for the dialog. */
async function readFile(filePath) {
  const { parseFile } = await import('music-metadata')
  const md = await parseFile(filePath, { duration: true, native: true })
  const c = md.common
  const f = md.format
  const stat = fs.statSync(filePath)

  // music-metadata 13 renamed several fields, accept both spellings
  const track = c.trackNumber != null ? c.trackNumber : c.track && c.track.no
  const yearText = c.year ? String(c.year) : c.date ? String(c.date).slice(0, 4) : ''
  const tags = {
    title: text(c.title),
    artist: text(c.artist),
    album: text(c.album),
    year: yearText,
    comment: text(c.comment || c.comments),
    track: track ? String(track) : '',
    genre: text(c.genres || c.genre).split(', ')[0],
  }

  const kbps = f.bitrate ? `${Math.round(f.bitrate / 1000)} kbps` : ''
  const info = [
    [f.container, f.codec].filter(Boolean).join(' - '),
    [kbps, f.codecProfile].filter(Boolean).join(' '),
    f.sampleRate ? `${(f.sampleRate / 1000).toFixed(1)} kHz` : '',
    channelsText(f.numberOfChannels),
    f.bitsPerSample ? `${f.bitsPerSample} bit` : '',
    f.lossless ? 'lossless' : '',
  ].filter(Boolean)

  return {
    tags,
    info,
    length: lengthText(f.duration),
    size: stat.size,
    tagTypes: f.tagTypes || [],
  }
}

/**
 * Keeps an existing ID3v1 tag (last 128 bytes) in sync with the edited fields, like
 * Winamp does. Fields are Latin-1 and truncated to 30 (comment 28 + track number).
 */
function writeId3v1IfPresent(filePath, tags) {
  const fd = fs.openSync(filePath, 'r+')
  try {
    const size = fs.fstatSync(fd).size
    if (size < 128) return
    const head = Buffer.alloc(3)
    fs.readSync(fd, head, 0, 3, size - 128)
    if (head.toString('latin1') !== 'TAG') return

    const field = (value, length) => {
      const buf = Buffer.alloc(length)
      buf.write(String(value || '').slice(0, length), 'latin1')
      return buf
    }
    const track = parseInt(tags.track, 10)
    const genre = GENRES.indexOf(tags.genre)
    const tag = Buffer.concat([
      Buffer.from('TAG', 'latin1'),
      field(tags.title, 30),
      field(tags.artist, 30),
      field(tags.album, 30),
      field(String(tags.year || '').slice(0, 4), 4),
      field(tags.comment, 28),
      Buffer.from([0, track > 0 && track < 256 ? track : 0]),
      Buffer.from([genre >= 0 && genre < 255 ? genre : 255]),
    ])
    fs.writeSync(fd, tag, 0, 128, size - 128)
  } finally {
    fs.closeSync(fd)
  }
}

/** Removes a trailing ID3v1 tag (node-id3 only removes ID3v2). */
function removeId3v1(filePath) {
  const fd = fs.openSync(filePath, 'r+')
  try {
    const size = fs.fstatSync(fd).size
    if (size < 128) return
    const head = Buffer.alloc(3)
    fs.readSync(fd, head, 0, 3, size - 128)
    if (head.toString('latin1') === 'TAG') fs.ftruncateSync(fd, size - 128)
  } finally {
    fs.closeSync(fd)
  }
}

function resolveTrackPath(payload) {
  if (payload.path) return payload.path
  if (payload.url && payload.url.startsWith('mormiamp-file:')) {
    return decodeURIComponent(new URL(payload.url).pathname.slice(1))
  }
  // Bundled tracks are plain relative URLs like ./mp3/llama-2.91.mp3
  if (payload.url && !/^(blob|data|https?):/.test(payload.url)) {
    const pathname = decodeURIComponent(new URL(payload.url, 'file:///dist/index.html').pathname)
    const candidate = path.normalize(path.join(rootDir, pathname))
    if (candidate.startsWith(rootDir + path.sep) && fs.existsSync(candidate)) return candidate
  }
  return null
}

function open(payload, parent) {
  if (win && !win.isDestroyed()) {
    win.focus()
    return Promise.resolve(null)
  }

  const filePath = resolveTrackPath(payload)
  current = {
    path: filePath,
    name: payload.name,
    fallback: payload.fallback || {},
    // Only files outside the app bundle can be edited
    editable: !!filePath && EDITABLE.test(filePath) && !filePath.startsWith(rootDir + path.sep),
    saved: null,
  }

  win = new BrowserWindow({
    width: 480,
    height: 470,
    resizable: false,
    minimizable: false,
    maximizable: false,
    fullscreenable: false,
    title: 'File Info',
    backgroundColor: '#c0c0c0',
    autoHideMenuBar: true,
    webPreferences: {
      nodeIntegration: false,
      sandbox: true,
      preload: path.join(__dirname, '../fileinfo/preload.js'),
    },
  })
  win.setMenu(null)
  win.loadURL('file:///src/fileinfo/index.html')

  return new Promise((resolve) => {
    win.on('closed', () => {
      win = null
      const saved = current && current.saved
      current = null
      resolve(saved)
    })
    if (parent) parent.on('closed', () => win && !win.isDestroyed() && win.close())
  })
}

function init(getMainWindow) {
  ipcMain.handle('openFileInfo', (_, payload) => open(payload, getMainWindow()))

  // The dialog asks for its data
  ipcMain.handle('fileinfo:load', async () => {
    if (!current) return null
    const base = { name: current.name, path: current.path, editable: current.editable }

    if (!current.path) {
      const fb = current.fallback
      return {
        ...base,
        tags: { title: fb.title || '', artist: fb.artist || '', album: fb.album || '', year: '', comment: '', track: '', genre: '' },
        info: [fb.kbps ? `${fb.kbps} kbps` : '', fb.khz ? `${fb.khz} kHz` : ''].filter(Boolean),
        length: '',
        size: 0,
        tagTypes: [],
        note: 'The location of this file is not known, so it cannot be read or edited.',
      }
    }

    try {
      const data = await readFile(current.path)
      let note = ''
      if (!current.editable) {
        note = EDITABLE.test(current.path)
          ? 'This file is part of the application and cannot be edited.'
          : 'Tag editing is supported for MP3 files only.'
      }
      return { ...base, ...data, note }
    } catch (err) {
      return { ...base, error: String((err && err.message) || err) }
    }
  })

  ipcMain.handle('fileinfo:save', (_, tags) => {
    if (!current || !current.editable) throw new Error('This file cannot be edited')
    const trackNumber = String(tags.track || '').trim()
    const update = {
      title: String(tags.title || ''),
      artist: String(tags.artist || ''),
      album: String(tags.album || ''),
      year: String(tags.year || '').trim(),
      genre: String(tags.genre || ''),
      trackNumber,
      comment: { language: 'eng', text: String(tags.comment || '') },
    }
    // node-id3 skips empty strings in update(), so clear fields explicitly
    const ok = NodeID3.update(update, current.path)
    if (ok !== true) throw new Error('Could not write the tag: ' + ok)
    writeId3v1IfPresent(current.path, tags)
    current.saved = { title: update.title, artist: update.artist, album: update.album }
    return true
  })

  ipcMain.handle('fileinfo:remove', () => {
    if (!current || !current.editable) throw new Error('This file cannot be edited')
    const ok = NodeID3.removeTags(current.path)
    if (ok !== true) throw new Error('Could not remove the tag: ' + ok)
    removeId3v1(current.path)
    current.saved = { title: '', artist: '', album: '' }
    return true
  })

  ipcMain.on('fileinfo:close', () => win && !win.isDestroyed() && win.close())
}

module.exports = { init }
