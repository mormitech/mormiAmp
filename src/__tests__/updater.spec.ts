const core = require('../node/updater-core.js')

describe('newer', () => {
  it('compares numerically', () => {
    expect(core.newer('0.10.0', '0.9.0')).toBe(true)
    expect(core.newer('1.0.0', '0.99.99')).toBe(true)
    expect(core.newer('0.4.0', '0.4.0')).toBe(false)
    expect(core.newer('0.3.9', '0.4.0')).toBe(false)
  })
  it('handles v prefix and pre-releases', () => {
    expect(core.newer('v0.5.0', '0.4.0')).toBe(true)
    expect(core.newer('0.5.0', '0.5.0-beta.1')).toBe(true)
    expect(core.newer('0.5.0-beta.1', '0.5.0')).toBe(false)
  })
  it('never treats unparseable versions as newer', () => {
    expect(core.newer('dev', '0.4.0')).toBe(false)
    expect(core.newer('0.4.0', 'dev')).toBe(false)
  })
})

describe('packageName', () => {
  it('matches artifactName for each platform', () => {
    expect(core.packageName('darwin', 'arm64', 'v0.5.0')).toBe('mormiAmp-0.5.0-mac-arm64.zip')
    expect(core.packageName('win32', 'x64', '0.5.0')).toBe('mormiAmp-0.5.0-win-x64.exe')
    expect(core.packageName('linux', 'x64', '0.5.0', true)).toBe('mormiAmp-0.5.0-linux-x86_64.AppImage')
    expect(core.packageName('linux', 'x64', '0.5.0', false)).toBeNull()
  })
})

describe('parseSums', () => {
  it('reads sha256sum output', () => {
    const h = 'a'.repeat(64)
    expect(core.parseSums(`${h}  one.zip\n${h.toUpperCase()} *two.exe\njunk\n`)).toEqual({
      'one.zip': h,
      'two.exe': h,
    })
  })
})

describe('isAllowedUrl', () => {
  it('only allows https GitHub hosts', () => {
    expect(core.isAllowedUrl('https://api.github.com/repos/x/y/releases/latest')).toBe(true)
    expect(core.isAllowedUrl('https://objects.githubusercontent.com/a')).toBe(true)
    expect(core.isAllowedUrl('http://github.com/a')).toBe(false)
    expect(core.isAllowedUrl('https://evilgithub.com/a')).toBe(false)
    expect(core.isAllowedUrl('https://github.com.evil.io/a')).toBe(false)
  })
})
