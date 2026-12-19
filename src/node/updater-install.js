/**
 * Installing a downloaded update: a detached helper waits for this process to
 * exit, swaps the app and relaunches it. Works for unsigned builds.
 */
const { spawn, execFileSync } = require('child_process')
const fs = require('fs')
const os = require('os')
const path = require('path')
const { app } = require('electron')

function writable(dir) {
  try {
    fs.accessSync(dir, fs.constants.W_OK)
    return true
  } catch (e) {
    return false
  }
}

function macAppPath() {
  // .../mormiAmp.app/Contents/MacOS/mormiAmp
  return path.resolve(app.getPath('exe'), '..', '..', '..')
}

/**
 * Decides if a self-install is possible here.
 * @returns {{ ok: boolean, why?: string, linuxAppImage?: boolean }}
 */
function installPlan() {
  if (!app.isPackaged) {
    return { ok: false, why: 'Running from source (development build).' }
  }
  if (process.platform === 'darwin') {
    const parent = path.dirname(macAppPath())
    if (!writable(parent)) {
      return { ok: false, why: `The folder ${parent} is not writable.` }
    }
    return { ok: true }
  }
  if (process.platform === 'win32') {
    return { ok: true }
  }
  if (process.platform === 'linux') {
    const appImage = process.env.APPIMAGE
    if (!appImage) {
      return { ok: false, why: 'Not running as an AppImage (installed from a package?).' }
    }
    if (!writable(path.dirname(appImage))) {
      return { ok: false, why: `The folder ${path.dirname(appImage)} is not writable.` }
    }
    return { ok: true, linuxAppImage: true }
  }
  return { ok: false, why: 'Unsupported platform.' }
}

function detach(command, args) {
  const child = spawn(command, args, {
    detached: true,
    stdio: 'ignore',
    windowsHide: true,
  })
  child.unref()
}

function shQuote(s) {
  return `'${String(s).replace(/'/g, `'\\''`)}'`
}

/** Writes and launches the swap helper (macOS/Linux); the caller then quits the app. */
function runUnixHelper(lines) {
  const script = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'mormiamp-')), 'update.sh')
  fs.writeFileSync(
    script,
    [
      '#!/bin/sh',
      `while kill -0 ${process.pid} 2>/dev/null; do sleep 0.2; done`,
      ...lines,
      '',
    ].join('\n'),
    { mode: 0o755 }
  )
  detach('/bin/sh', [script])
}

function installMac(zipPath) {
  const current = macAppPath()
  const stage = fs.mkdtempSync(path.join(path.dirname(current), '.mormiamp-update-'))

  try {
    execFileSync('/usr/bin/ditto', ['-x', '-k', zipPath, stage])
    const newApp = fs.readdirSync(stage).find((n) => n.endsWith('.app'))
    if (!newApp || !fs.existsSync(path.join(stage, newApp, 'Contents', 'Info.plist'))) {
      throw new Error('The downloaded archive does not contain an app')
    }
    const staged = path.join(stage, newApp)
    execFileSync('/usr/bin/xattr', ['-dr', 'com.apple.quarantine', staged])

    const old = `${current}.old`
    runUnixHelper([
      `mv ${shQuote(current)} ${shQuote(old)} || { open ${shQuote(current)}; exit 1; }`,
      `if mv ${shQuote(staged)} ${shQuote(current)}; then`,
      `  rm -rf ${shQuote(old)}`,
      'else',
      `  mv ${shQuote(old)} ${shQuote(current)}`,
      'fi',
      `rm -rf ${shQuote(stage)}`,
      `open ${shQuote(current)}`,
    ])
  } catch (e) {
    fs.rmSync(stage, { recursive: true, force: true })
    throw e
  }
}

function installWindows(setupPath) {
  const cmd = path.join(path.dirname(setupPath), 'update.cmd')
  fs.writeFileSync(
    cmd,
    [
      '@echo off',
      ':wait',
      `tasklist /FI "PID eq ${process.pid}" 2>nul | find "${process.pid}" >nul && (timeout /t 1 /nobreak >nul & goto wait)`,
      `"${setupPath}" /S`,
      `start "" "${process.execPath}"`,
      '',
    ].join('\r\n')
  )
  detach('cmd.exe', ['/c', cmd])
}

function installLinux(appImagePath) {
  const target = process.env.APPIMAGE
  fs.chmodSync(appImagePath, 0o755)
  runUnixHelper([
    `mv -f ${shQuote(appImagePath)} ${shQuote(target)} || cp -f ${shQuote(appImagePath)} ${shQuote(target)}`,
    `chmod +x ${shQuote(target)}`,
    `nohup ${shQuote(target)} >/dev/null 2>&1 &`,
  ])
}

/** Installs the verified package; the caller must quit the app right after. */
function installStaged(file) {
  if (process.platform === 'darwin') return installMac(file)
  if (process.platform === 'win32') return installWindows(file)
  if (process.platform === 'linux') return installLinux(file)
  throw new Error('Unsupported platform')
}

module.exports = { installPlan, installStaged }
