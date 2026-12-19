const { contextBridge, ipcRenderer } = require("electron");

contextBridge.exposeInMainWorld("fileInfo", {
  load: () => ipcRenderer.invoke("fileinfo:load"),
  save: (tags) => ipcRenderer.invoke("fileinfo:save", tags),
  remove: () => ipcRenderer.invoke("fileinfo:remove"),
  close: () => ipcRenderer.send("fileinfo:close"),
});
