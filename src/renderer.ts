// Temporary switch to custom webamp build
// import Webamp from 'webamp'
import Webamp from './webamp/webamp.bundle.js'

const DEFAULT_DOCUMENT_TITLE = document.title

// Where files came from, by file name (see rememberFiles below)
const filePaths = new Map<string, string>()

// --- Saved settings ------------------------------------------------------------
// Layout, skin, volume, EQ, double size, shown/hidden windows and the playlist
// (as file paths) are saved to the user data folder and restored on the next start.

const saved = window.loadSettings()

const mediaUrl = (filePath: string) => 'mormiamp-file://local/' + encodeURIComponent(filePath)
const baseName = (filePath: string) => filePath.split(/[\\/]/).pop() || filePath
const pathFromMediaUrl = (url: string | undefined) =>
  url && url.startsWith('mormiamp-file:') ? decodeURIComponent(new URL(url).pathname.slice(1)) : undefined

const INTRO_TRACK = {
  metaData: {
    artist: 'DJ Mike Llama',
    title: 'Llama Whippin\' Intro',
  },
  url: './mp3/llama-2.91.mp3'
}

const initialTracks = saved && Array.isArray(saved.tracks)
  ? saved.tracks.map((t: { path?: string, bundled?: boolean }) => {
    if (t.bundled) return INTRO_TRACK
    filePaths.set(baseName(t.path as string), t.path as string)
    return { url: mediaUrl(t.path as string), defaultName: baseName(t.path as string) }
  })
  : [INTRO_TRACK]

const webamp = new Webamp({
  initialTracks,
  initialSkin: {
    url: './skins/base-2.91.wsz'
  },
  availableSkins: [
    { url: './skins/base-2.91.wsz', name: 'Base v2.91' },
    { url: './skins/Green-Dimension-V2.wsz', name: 'Green Dimension V2' },
    { url: './skins/MacOSXAqua1-5.wsz', name: 'Mac OSX v1.5 (Aqua)' },
    { url: './skins/Skinner_Atlas.wsz', name: 'Skinner Atlas' },
    { url: './skins/TopazAmp1-2.wsz', name: 'TopazAmp v1.2' },
    { url: './skins/Vizor1-01.wsz', name: 'Vizor v1.01' },
    { url: './skins/XMMS-Turquoise.wsz', name: 'XMMS Turquoise' },
    { url: './skins/ZaxonRemake1-0.wsz', name: 'Zaxon Remake v1.0' },
  ],
  enableHotkeys: true,
})

const unsubscribeOnMinimize = webamp.onMinimize(() => {
  window.minimizeElectronWindow()
})

const unsubscribeOnClose = webamp.onClose(() => {
  window.closeElectronWindow()
  unsubscribeOnMinimize()
  unsubscribeOnClose()
})

webamp.onTrackDidChange(track => {
  // window.webampOnTrackDidChange(track)

  if (track && 'metaData' in track && track.metaData.title && track.metaData.artist) {
    document.title = `${track.metaData.title} - ${track.metaData.artist}`
  } else if (track && 'defaultName' in track) {
    document.title = track.defaultName
  } else {
    document.title = DEFAULT_DOCUMENT_TITLE
  }
})

// Render after the skin has loaded.
webamp.renderWhenReady(document.getElementById('app')).then(() => {
  restoreSettings()
  window.setupRendered()
  startSavingSettings()
  // Only now show the window (it stays hidden until the first content bounds arrive)
  trackingEnabled = true
  scheduleContentBoundsUpdate()
})

// Expose some webamp API on the window for the main process
window.webampPlay = function () {
  // @ts-ignore
  webamp.play()
}

window.webampPlay = function () {
  // @ts-ignore
  webamp.play()
}

window.webampPause = function () {
  // @ts-ignore
  webamp.pause()
}

window.webampNext = function () {
  // @ts-ignore
  webamp.nextTrack()
}

window.webampPrevious = function () {
  // @ts-ignore
  webamp.previousTrack()
}

// --- Keep the OS window as small as the Webamp windows -----------------------
// The Electron window starts as large as the screen's work area. Webamp positions
// its windows in page coordinates, so we keep the page at that "virtual screen"
// size and let the OS window be just a viewport on it: it is resized to the
// bounding box of the Webamp windows (+ margin) and the page is scrolled to match.

const VIRTUAL_WIDTH = window.innerWidth
const VIRTUAL_HEIGHT = window.innerHeight
const MARGIN = 48

const virtualStyle = document.createElement('style')
virtualStyle.textContent =
  `html, body { width: ${VIRTUAL_WIDTH}px; height: ${VIRTUAL_HEIGHT}px; overflow: hidden; }`
document.head.appendChild(virtualStyle)

let lastBounds = ''
let updateScheduled = false
let trackingEnabled = false
// While a window is being dragged or resized the OS window covers the whole virtual
// screen, so that the drag itself needs no OS window resizing (which stutters).
let dragging = false
let shrinkTimeout: number | undefined

function contentBounds() {
  const elements = document.querySelectorAll('#webamp .window, #webamp-context-menu ul')
  let left = Infinity
  let top = Infinity
  let right = -Infinity
  let bottom = -Infinity

  elements.forEach((el) => {
    const rect = el.getBoundingClientRect()
    if (rect.width === 0 && rect.height === 0) return
    left = Math.min(left, rect.left + window.scrollX)
    top = Math.min(top, rect.top + window.scrollY)
    right = Math.max(right, rect.right + window.scrollX)
    bottom = Math.max(bottom, rect.bottom + window.scrollY)
  })

  if (left === Infinity) return null

  const x = Math.max(0, Math.floor(left - MARGIN))
  const y = Math.max(0, Math.floor(top - MARGIN))
  return {
    x,
    y,
    width: Math.min(VIRTUAL_WIDTH, Math.ceil(right + MARGIN)) - x,
    height: Math.min(VIRTUAL_HEIGHT, Math.ceil(bottom + MARGIN)) - y,
  }
}

async function updateContentBounds() {
  updateScheduled = false
  if (dragging || !trackingEnabled) return
  const bounds = contentBounds()
  if (!bounds) return
  const key = JSON.stringify(bounds)
  if (key === lastBounds) return
  lastBounds = key
  await window.setContentBounds(bounds)
  window.scrollTo(bounds.x, bounds.y)
}

async function setBoundsAndScroll(bounds: { x: number, y: number, width: number, height: number }) {
  lastBounds = JSON.stringify(bounds)
  await window.setContentBounds(bounds)
  window.scrollTo(bounds.x, bounds.y)
}

const DRAG_START_DISTANCE = 4
const DRAG_TARGETS = '.draggable, #gen-resize-target, #playlist-resize-target'
let pressStart: { x: number, y: number } | null = null

document.addEventListener('mousedown', (e) => {
  clearTimeout(shrinkTimeout)
  const target = e.target as Element | null
  pressStart = target && target.closest && target.closest(DRAG_TARGETS) ? { x: e.screenX, y: e.screenY } : null
}, true)

document.addEventListener('mousemove', (e) => {
  if (!pressStart || dragging || e.buttons !== 1) return
  if (Math.hypot(e.screenX - pressStart.x, e.screenY - pressStart.y) < DRAG_START_DISTANCE) return
  dragging = true
  setBoundsAndScroll({ x: 0, y: 0, width: VIRTUAL_WIDTH, height: VIRTUAL_HEIGHT })
}, true)

window.addEventListener('mouseup', () => {
  pressStart = null
  if (!dragging) return
  // Wait a moment (and for Webamp to settle) before shrinking back
  shrinkTimeout = window.setTimeout(() => {
    dragging = false
    lastBounds = ''
    scheduleContentBoundsUpdate()
  }, 300)
}, true)

function scheduleContentBoundsUpdate() {
  if (updateScheduled) return
  updateScheduled = true
  requestAnimationFrame(updateContentBounds)
}

new MutationObserver(scheduleContentBoundsUpdate).observe(document.body, {
  attributes: true,
  childList: true,
  subtree: true,
  attributeFilter: ['style', 'class'],
})

// --- Dropping files from apps that only provide paths ------------------------
// Real file drags work through Webamp (dataTransfer.files). Some apps, like
// mormiCommander by default, drag only text: file:// URLs (text/uri-list) and/or
// paths (text/plain). Handle those too.

const AUDIO_OR_SKIN = /\.(mp3|flac|ogg|oga|opus|wav|m4a|aac|mp4|wsz|zip|eqf)$/i

function droppedPaths(dt: DataTransfer): string[] {
  const fromUris = dt.getData('text/uri-list')
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l.startsWith('file:'))
  const fromText = dt.getData('text/plain')
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l.startsWith('file:') || l.startsWith('/') || /^[A-Za-z]:[\\/]/.test(l))
  // Some browsers/webviews only export the first URL, so take whichever list is longer
  const list = fromText.length > fromUris.length ? fromText : fromUris
  return list.filter((l) => AUDIO_OR_SKIN.test(l))
}

// Webamp only gets File objects without a path. Remember where files came from
// (by file name) so the File Info dialog can read and edit the real file.
function rememberFiles(files: FileList | null | undefined) {
  if (!files) return
  for (const file of Array.from(files)) {
    const filePath = window.getPathForFile(file)
    if (filePath) filePaths.set(file.name, filePath)
  }
}

document.addEventListener('drop', (e) => rememberFiles(e.dataTransfer && e.dataTransfer.files), true)
document.addEventListener('change', (e) => {
  const input = e.target as HTMLInputElement
  if (input && input.type === 'file') rememberFiles(input.files)
}, true)

document.addEventListener('drop', async (e) => {
  const dt = e.dataTransfer
  if (!dt || dt.files.length > 0) return // real files: Webamp handles them
  const paths = droppedPaths(dt)
  if (paths.length === 0) return
  e.preventDefault()
  e.stopPropagation()

  for (const p of paths) {
    try {
      const { name, path: filePath, data } = await window.readDroppedFile(p)
      filePaths.set(name.replace(/\.[^.]+$/, ''), filePath)
      filePaths.set(name, filePath)
      webamp.appendTracks([{ blob: new Blob([data as unknown as BlobPart]), defaultName: name.replace(/\.[^.]+$/, '') }])
    } catch (err) {
      console.error('Could not load dropped file', p, err)
    }
  }
}, true)

// Let the drop happen anywhere in the player even if a source only offers text
document.addEventListener('dragover', (e) => {
  if (e.dataTransfer && e.dataTransfer.dropEffect !== 'copy') e.dataTransfer.dropEffect = 'copy'
  e.preventDefault()
}, true)


// --- File info (double-click on the title) -----------------------------------

async function showFileInfo() {
  const state = (webamp as any).store.getState()
  const id = state.playlist.currentTrack
  const track = id != null ? state.tracks[id] : null
  if (!track) return

  const saved = await window.openFileInfo({
    name: track.defaultName || track.title,
    path: (track.defaultName && filePaths.get(track.defaultName)) || undefined,
    url: track.url,
    fallback: { title: track.title, artist: track.artist, album: track.album, kbps: track.kbps, khz: track.khz },
  })

  // Show the edited tag in the player right away
  if (saved) {
    ;(webamp as any).store.dispatch({ type: 'SET_MEDIA_TAGS', id, ...saved })
  }
}

document.addEventListener('dblclick', (e) => {
  const target = e.target as Element | null
  if (target && target.closest && target.closest('#marquee')) {
    showFileInfo()
  }
})

// --- Restoring and saving settings ---------------------------------------------

function restoreSettings() {
  if (!saved || !saved.state) return
  try {
    const store = (webamp as any).store
    ;(webamp as any).__loadSerializedState(saved.state)
    // Select the track that was current (without playing it)
    const order = store.getState().playlist.trackOrder
    const id = order[saved.currentIndex]
    if (id != null) store.dispatch({ type: 'BUFFER_TRACK', id })
  } catch (err) {
    console.error('Could not restore the saved settings', err)
  }
}

function snapshot() {
  const webampAny = webamp as any
  const state = webampAny.store.getState()
  const serialized = webampAny.__getSerializedState()

  const tracks = state.playlist.trackOrder
    .map((id: number) => {
      const t = state.tracks[id]
      if (!t) return null
      if (t.url && t.url.startsWith('./')) return { bundled: true }
      const path = (t.defaultName && filePaths.get(t.defaultName)) || pathFromMediaUrl(t.url)
      return path ? { path } : null
    })
    .filter(Boolean)

  const currentIndex = state.playlist.trackOrder.indexOf(state.playlist.currentTrack)
  return { serialized, tracks, currentIndex }
}

function startSavingSettings() {
  const webampAny = webamp as any
  let lastKey = ''
  let lastSkin: unknown
  let timeout: number | undefined

  const check = () => {
    const { serialized, tracks, currentIndex } = snapshot()
    // Everything except the (big) skin images and the constantly changing marquee step
    const display = {
      ...serialized.display,
      skinImages: null, skinCursors: null, skinRegion: null,
      skinGenLetterWidths: null, skinColors: null, skinPlaylistStyle: null,
      marqueeStep: 0,
    }
    const key = JSON.stringify({ ...serialized, display, tracks, currentIndex })
    const skinChanged = serialized.display.skinImages !== lastSkin
    if (key === lastKey && !skinChanged) return
    lastKey = key
    lastSkin = serialized.display.skinImages

    clearTimeout(timeout)
    timeout = window.setTimeout(() => {
      const latest = snapshot()
      window.saveSettings({
        version: 1,
        state: latest.serialized,
        tracks: latest.tracks,
        currentIndex: latest.currentIndex,
      })
    }, 600)
  }

  webampAny.__onStateChange(check)
}
