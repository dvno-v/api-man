import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { app, BrowserWindow, Menu, shell } from 'electron'
import { registerIpc } from './ipc.js'
import { stopAllWatchers } from './watcher.js'
import { closeConnections } from './http/engine.js'

const dirname = path.dirname(fileURLToPath(import.meta.url))

function createWindow(): BrowserWindow {
  const window = new BrowserWindow({
    width: 1440,
    height: 900,
    minWidth: 900,
    minHeight: 600,
    show: false,
    backgroundColor: '#12131a',
    title: 'api-man',
    webPreferences: {
      preload: path.join(dirname, '../preload/index.mjs'),
      // The renderer is untrusted by construction: it renders response bodies
      // from arbitrary servers. It gets no Node, and no direct main-process reach.
      contextIsolation: true,
      nodeIntegration: false,
      sandbox: false
    }
  })

  window.once('ready-to-show', () => window.show())

  // Anything trying to open a new window goes to the real browser instead.
  window.webContents.setWindowOpenHandler(({ url }) => {
    if (/^https?:/.test(url)) void shell.openExternal(url)
    return { action: 'deny' }
  })

  const devServer = process.env.ELECTRON_RENDERER_URL
  if (devServer) void window.loadURL(devServer)
  else void window.loadFile(path.join(dirname, '../renderer/index.html'))

  return window
}

function buildMenu(): void {
  const isMac = process.platform === 'darwin'

  Menu.setApplicationMenu(
    Menu.buildFromTemplate([
      ...(isMac ? [{ role: 'appMenu' as const }] : []),
      {
        label: 'File',
        submenu: [
          {
            label: 'New Request',
            accelerator: 'CmdOrCtrl+N',
            click: () => send('menu:new-request')
          },
          {
            label: 'Open Collection…',
            accelerator: 'CmdOrCtrl+O',
            click: () => send('menu:open-collection')
          },
          { type: 'separator' },
          {
            label: 'Import Postman Collection…',
            accelerator: 'CmdOrCtrl+I',
            click: () => send('menu:import-postman')
          },
          {
            label: 'Export as Postman Collection…',
            click: () => send('menu:export-postman')
          },
          { type: 'separator' },
          {
            label: 'Save',
            accelerator: 'CmdOrCtrl+S',
            click: () => send('menu:save')
          },
          { type: 'separator' },
          isMac ? { role: 'close' as const } : { role: 'quit' as const }
        ]
      },
      { role: 'editMenu' },
      {
        label: 'Request',
        submenu: [
          { label: 'Send', accelerator: 'CmdOrCtrl+Return', click: () => send('menu:send') },
          { label: 'Run Folder', accelerator: 'CmdOrCtrl+Shift+Return', click: () => send('menu:run-folder') }
        ]
      },
      {
        label: 'View',
        submenu: [
          { role: 'reload' },
          { role: 'toggleDevTools' },
          { type: 'separator' },
          { role: 'resetZoom' },
          { role: 'zoomIn' },
          { role: 'zoomOut' },
          { type: 'separator' },
          { role: 'togglefullscreen' }
        ]
      },
      { role: 'windowMenu' }
    ])
  )
}

function send(channel: string): void {
  BrowserWindow.getFocusedWindow()?.webContents.send(channel)
}

void app.whenReady().then(() => {
  registerIpc()
  buildMenu()
  createWindow()

  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow()
  })
})

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') app.quit()
})

app.on('before-quit', () => {
  stopAllWatchers()
  void closeConnections()
})
