/**
 * "Check for updates" user interface: menu item, tray icon (Windows/Linux, as
 * the window is frameless) and the dialogs. Checking is only ever started by the
 * user, the app never contacts GitHub on its own.
 */
const fs = require('fs')
const os = require('os')
const path = require('path')
const { app, dialog, Menu, shell, Tray, nativeImage } = require('electron')

const core = require('./updater-core.js')
const { installPlan, installStaged } = require('./updater-install.js')

const USER_AGENT = `mormiAmp/${app.getVersion()}`
let busy = false

function mb(bytes) {
  return (bytes / 1024 / 1024).toFixed(1)
}

function shortNotes(notes) {
  const text = String(notes || '').trim()
  return text.length > 1500 ? text.slice(0, 1500) + '\n…' : text
}

async function checkForUpdates(getWindow) {
  if (busy) return
  busy = true
  const win = () => {
    const w = getWindow()
    return w && !w.isDestroyed() ? w : undefined
  }
  const box = (options) => dialog.showMessageBox(win() || undefined, { noLink: true, ...options })

  let tmpDir
  try {
    const current = app.getVersion()
    const release = await core.latest(USER_AGENT)

    if (!core.newer(release.version, current)) {
      await box({
        type: 'info',
        message: `mormiAmp ${current} is the latest version.`,
        buttons: ['OK'],
      })
      return
    }

    const plan = installPlan()
    const name = core.packageName(process.platform, process.arch, release.version, plan.linuxAppImage)
    const asset = name && release.assets.find((a) => a.name === name)
    const canInstall = plan.ok && !!asset

    const { response } = await box({
      type: 'info',
      message: `mormiAmp ${release.version} is available (you have ${current}).`,
      detail:
        shortNotes(release.notes) +
        (canInstall
          ? ''
          : `\n\nCannot install automatically: ${plan.ok ? 'no package for this system in the release.' : plan.why}`),
      buttons: canInstall
        ? ['Install and restart', 'Release notes', 'Not now']
        : ['Release notes', 'Not now'],
      defaultId: 0,
      cancelId: canInstall ? 2 : 1,
    })
    const choice = canInstall ? ['install', 'notes', 'later'][response] : ['notes', 'later'][response]

    if (choice === 'notes') {
      shell.openExternal(release.page)
      return
    }
    if (choice !== 'install') return

    const sums = await core.fetchSums(release, USER_AGENT)
    if (!sums[asset.name]) throw new Error(`No checksum for ${asset.name}`)

    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'mormiamp-update-'))
    const file = await core.download(asset, sums[asset.name], tmpDir, USER_AGENT, (done, total) => {
      const w = win()
      if (w && total) {
        w.setProgressBar(done / total)
        w.setTitle(`Downloading update… ${mb(done)} / ${mb(total)} MB`)
      }
    })
    const w = win()
    if (w) w.setProgressBar(-1)

    installStaged(file)
    // The detached helper swaps the app once this process is gone.
    app.quit()
    tmpDir = undefined // the helper still needs the downloaded file
  } catch (err) {
    const w = win()
    if (w) w.setProgressBar(-1)
    const { response } = await box({
      type: 'error',
      message: 'Could not check for or install the update.',
      detail: String((err && err.message) || err),
      buttons: ['Open releases page', 'Close'],
      cancelId: 1,
    })
    if (response === 0) shell.openExternal(core.RELEASES_PAGE)
  } finally {
    busy = false
    if (tmpDir) fs.rmSync(tmpDir, { recursive: true, force: true })
  }
}

/** Installs the application menu (Help › Check for updates) and a tray icon where there's no menu bar. */
function setupUpdateUi(getWindow) {
  const item = {
    label: 'Check for Updates…',
    click: () => checkForUpdates(getWindow),
  }

  if (process.platform === 'darwin') {
    Menu.setApplicationMenu(
      Menu.buildFromTemplate([
        {
          label: app.name,
          submenu: [{ role: 'about' }, item, { type: 'separator' }, { role: 'hide' }, { role: 'hideOthers' }, { role: 'unhide' }, { type: 'separator' }, { role: 'quit' }],
        },
        { role: 'editMenu' },
        { role: 'windowMenu' },
        { label: 'Help', role: 'help', submenu: [item] },
      ])
    )
    return
  }

  // Frameless window without a menu bar: offer the item from a tray icon.
  const icon = nativeImage
    .createFromPath(path.join(__dirname, '../../res/icon.png'))
    .resize({ width: 24, height: 24 })
  const tray = new Tray(icon)
  tray.setToolTip('mormiAmp')
  tray.setContextMenu(
    Menu.buildFromTemplate([
      { label: `mormiAmp ${app.getVersion()}`, enabled: false },
      item,
      { type: 'separator' },
      { role: 'quit' },
    ])
  )
  app.on('before-quit', () => tray.destroy())
}

module.exports = { setupUpdateUi, checkForUpdates }
