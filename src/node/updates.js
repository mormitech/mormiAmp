const { autoUpdater } = require('electron-updater')
const log = require('electron-log')
const electron = require('electron')
const { convert } = require('html-to-text')

function checkForUpdatesAndNotify() {
  if (!electron.app.isPackaged) {
    console.warn('Updates are not checked in dev mode')
    return
  }

  autoUpdater.autoDownload = false
  autoUpdater.autoInstallOnAppQuit = false
  autoUpdater.fullChangelog = true
  autoUpdater.logger = log

  autoUpdater.on('update-available', (info) => {
    log.info('Got info about update available', info)
    const notes = Array.isArray(info.releaseNotes)
      ? info.releaseNotes.reduce((acc, n) => acc + n.version + '<hr>' + n.note, '')
      : String(info.releaseNotes || '')

    electron.dialog.showMessageBox({
      type: 'none',
      buttons: ['Open', 'Cancel'],
      title: 'New version available',
      message: [
        `There is a new version ${info.version}.`,
        ` Would you like to open the download page?`,
      ].join(''),
      detail: convert(notes, { wordwrap: false }),
      noLink: true,
    }).then(({ response }) => {
      if (response === 0) {
        electron.shell.openExternal('https://github.com/mormitech/mormiAmp/releases')
      }
    })
  })

  autoUpdater.on('error', (err) => {
    log.error('Update check failed', err)
  })

  autoUpdater.checkForUpdates()
}

module.exports = checkForUpdatesAndNotify
