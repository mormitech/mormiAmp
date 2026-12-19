const fs = require("fs");
const path = require("path");
const url = require("url");

const { setupUpdateUi } = require("./src/node/updater-ui.js");
const { init: initFileInfo } = require("./src/node/fileinfo.js");
const createFileProtocolHandler = require("./src/node/protocol.js");
const { createLocalMediaHandler } = createFileProtocolHandler;

const {
  app,
  protocol,
  screen,
  ipcMain,
  shell,
  BrowserWindow,
} = require("electron");


protocol.registerSchemesAsPrivileged([
  {
    scheme: "mormiamp-file",
    privileges: { standard: true, secure: true, supportFetchAPI: true, stream: true, corsEnabled: true },
  },
]);

// User settings (window layout, skin, playlist, ...) live in the user data folder
const settingsFile = () => path.join(app.getPath("userData"), "settings.json");

ipcMain.on("loadSettings", (event) => {
  try {
    event.returnValue = JSON.parse(fs.readFileSync(settingsFile(), "utf8"));
  } catch (e) {
    event.returnValue = null;
  }
});

ipcMain.handle("saveSettings", async (_, settings) => {
  const file = settingsFile();
  const tmp = file + ".tmp";
  await fs.promises.writeFile(tmp, JSON.stringify(settings));
  await fs.promises.rename(tmp, file);
});

// Keep a global reference of the window object, if you don't, the window will
// be closed automatically when the JavaScript object is garbage collected.
let mainWindow;

function createWindow() {
  setupUpdateUi(() => mainWindow);
  protocol.handle("file", createFileProtocolHandler());
  protocol.handle("mormiamp-file", createLocalMediaHandler());

  const { width, height } = screen.getPrimaryDisplay().workAreaSize;

  // Create the browser window.
  mainWindow = new BrowserWindow({
    x: 0,
    y: 0,
    width: width,
    height: height,
    transparent: true,
    frame: false,
    hasShadow: false,
    show: false,
    resizable: false,
    movable: false,
    fullscreenable: false,
    icon: path.join(__dirname, "res/icon.png"),
    webPreferences: {
      nodeIntegration: false,
      preload: path.join(__dirname, "src/preload/index.js"),
    },
  });

  // The window starts as large as the work area so Webamp lays itself out (and
  // centers its windows) on the whole screen. The renderer then keeps the OS window
  // shrunk to just the Webamp windows (plus margin) and scrolls its virtual
  // screen-sized page so that page coordinates stay equal to screen coordinates.
  let origin = null;
  ipcMain.handle("setContentBounds", (_, rect) => {
    if (!mainWindow) return;
    if (!origin) {
      const { x, y } = mainWindow.getBounds();
      origin = { x, y };
    }
    mainWindow.setBounds({
      x: origin.x + Math.round(rect.x),
      y: origin.y + Math.round(rect.y),
      width: Math.max(1, Math.round(rect.width)),
      height: Math.max(1, Math.round(rect.height)),
    });
    if (!mainWindow.isVisible()) {
      mainWindow.show();
    }
  });

  // Fallback for drag sources that only provide paths / file:// URLs as text
  // (e.g. mormiCommander's default HTML drag) instead of real files.
  const DROPPABLE = /\.(mp3|flac|ogg|oga|opus|wav|m4a|aac|mp4|wsz|zip|eqf)$/i;
  ipcMain.handle("readDroppedFile", async (_, pathOrUrl) => {
    const text = String(pathOrUrl).trim();
    const filePath = text.startsWith("file:") ? url.fileURLToPath(text) : text;
    if (!path.isAbsolute(filePath) || !DROPPABLE.test(filePath)) {
      throw new Error("Not a supported audio or skin file: " + filePath);
    }
    return { name: path.basename(filePath), path: filePath, data: await fs.promises.readFile(filePath) };
  });

  initFileInfo(() => mainWindow);

  ipcMain.on("minimize", () => mainWindow.minimize());
  ipcMain.on("close", () => mainWindow.close());
  ipcMain.on("setThumbnailClip", (_, clip) => mainWindow.setThumbnailClip(clip));
  ipcMain.handle("getBounds", () => mainWindow.getBounds());
  ipcMain.handle("getCursorScreenPoint", () => screen.getCursorScreenPoint());
  ipcMain.on("ignoreMouseEvents", (_, ignore) => {
    if (ignore) {
      mainWindow.setIgnoreMouseEvents(true, { forward: true })
    } else {
      mainWindow.setIgnoreMouseEvents(false)
    }
  });
  mainWindow.on('minimize', () => ipcMain.emit('minimized'));
  mainWindow.on('restore', () => ipcMain.emit('restored'));
  mainWindow.on('closed', () => ipcMain.emit('closed'));

  // and load the index.html of the app.
  mainWindow.loadURL(
    url.format({
      pathname: "./dist/index.html",
      protocol: "file:",
      slashes: true,
    })
  );

  // and show window once it's ready (to prevent flashing)
  mainWindow.once("ready-to-show", () => {
    // Normally shown by the first "setContentBounds"; this is just a safety net
    setTimeout(() => {
      if (mainWindow && !mainWindow.isVisible()) mainWindow.show();
    }, 5000);
    if (!app.isPackaged) {
      mainWindow.webContents.openDevTools({ mode: "detach" });
    }
  });

  mainWindow.on("closed", function () {
    // Dereference the window object
    mainWindow = null;
  });
}

// This method will be called when Electron has finished
// initialization and is ready to create browser windows.
// Some APIs can only be used after this event occurs.
// Linux has transparency disabled and window creation delayed
// due to issues with transparency of Chromium on Linux.
// See https://bugs.chromium.org/p/chromium/issues/detail?id=854601#c7
if (process.platform === "linux") {
  app.disableHardwareAcceleration();
  app.on("ready", () => setTimeout(createWindow, 100));
} else {
  app.on("ready", createWindow);
}

app.on("web-contents-created", (event, contents) => {
  // Prevent all navigation for security reasons
  // See https://github.com/electron/electron/blob/master/docs/tutorial/security.md#13-disable-or-limit-navigation
  contents.on("will-navigate", (event, navigationUrl) => {
    event.preventDefault();
  });
  // Prevent new window creation for security reasons
  // and open the URLs in the default browser instead
  // See https://github.com/electron/electron/blob/master/docs/tutorial/security.md#14-disable-or-limit-creation-of-new-windows
  contents.setWindowOpenHandler(({ url: targetUrl }) => {
    const parsedUrl = new URL(targetUrl);

    if (
      parsedUrl.protocol === "file:" ||
      parsedUrl.protocol === "chrome-devtools:"
    ) {
      return { action: "deny" };
    }

    shell.openExternal(targetUrl);
    return { action: "deny" };
  });
});

// Quit when all windows are closed.
app.on("window-all-closed", function () {
  // On OS X it is common for applications and their menu bar
  // to stay active until the user quits explicitly with Cmd + Q
  if (process.platform !== "darwin") {
    app.quit();
  }
});

app.on("activate", function () {
  // On OS X it's common to re-create a window in the app when the
  // dock icon is clicked and there are no other windows open.
  if (mainWindow === null) {
    createWindow();
  }
});
