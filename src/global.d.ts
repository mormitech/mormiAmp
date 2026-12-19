import { Track } from './webamp/webamp.bundle'

declare global {
    interface Window {
        minimizeElectronWindow: () => void
        closeElectronWindow: () => void
        setupRendered: () => void
        readDroppedFile: (pathOrUrl: string) => Promise<{ name: string, data: Uint8Array }>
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
