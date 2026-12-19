import { Track } from './webamp/webamp.bundle'

declare global {
    interface Window {
        minimizeElectronWindow: () => void
        closeElectronWindow: () => void
        setupRendered: () => void
        openFileInfo: (payload: { name?: string, path?: string, url?: string, fallback?: object }) => Promise<{ title: string, artist: string, album: string } | null>
        getPathForFile: (file: File) => string
        loadSettings: () => any
        saveSettings: (settings: object) => Promise<void>
        readDroppedFile: (pathOrUrl: string) => Promise<{ name: string, path: string, data: Uint8Array }>
        setContentBounds: (rect: { x: number, y: number, width: number, height: number }) => Promise<void>
        webampOnTrackDidChange: (track: Track) => void
        webampPlay: () => void
        webampPause: () => void
        webampNext: () => void
        webampPrevious: () => void

        // Spectron smoke tests only
        spectronRequire: (path: string) => void
    }
}
