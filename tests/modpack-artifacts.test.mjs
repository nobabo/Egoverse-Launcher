import assert from 'node:assert/strict'
import { test } from 'node:test'
import crypto from 'node:crypto'
import fs from 'node:fs/promises'
import fsSync from 'node:fs'
import path from 'node:path'
import { validateModSource, readModArtifact } from '../.github/scripts/modpack-artifacts.mjs'
import { requiredModPolicy } from '../.github/scripts/mod-policy.mjs'

test('the modpack excludes known startup crashes and only retains existing prerelease pins', async () => {
    const sources = JSON.parse(await fs.readFile('config/distribution.sources.json', 'utf8'))
    const report = JSON.parse(await fs.readFile('config/modpack-upgrade-report.json', 'utf8'))
    const distribution = JSON.parse(await fs.readFile('config/distribution.json', 'utf8'))
    const inventory = distribution.channels.stable.modpackManifest.files
    assert.equal(report.minecraftVersion, sources.minecraftVersion)
    assert.equal(report.totalMods, sources.files.length)
    assert.equal(inventory.length, sources.files.length)
    for (const fix of report.runtimeFixes) {
        const file = sources.files.find(entry => entry.slug === fix.mod)
        if (!file) continue
        assert.notEqual(file.version, fix.from, fix.reason)
        if (file.version === fix.to) assert.equal(file.sha256, fix.sha256)
    }
    for (const file of sources.files) {
        const installed = inventory.find(entry => entry.path === file.targetPath)
        assert.equal(installed?.sha256, file.sha256, file.slug)
        if (file.sourceType === 'bundled' || file.releaseType === 'release') continue
        assert.ok(report.retainedPrereleasePins.some(pin =>
            pin.slug === file.slug && pin.versionId === file.versionId
        ), `Unexpected prerelease: ${file.slug} ${file.version}`)
    }
})

test('the supplied Kokonut is pinned and the built inventory matches the source policy', async t => {
    const sources = JSON.parse(await fs.readFile('config/distribution.sources.json', 'utf8'))
    const distribution = JSON.parse(await fs.readFile('config/distribution.json', 'utf8'))
    const file = sources.files.find(file => file.slug === 'kokonut-client')
    assert.ok(file)
    assert.equal(file.required, true)
    assert.equal(file.updateRepository, 'https://github.com/onestarluv/kokonut_client')
    assert.equal(file.sourceType, 'bundled')
    const inventory = distribution.channels.stable.modpackManifest.files
    const requiredPaths = sources.files.filter(entry => requiredModPolicy(entry)).map(entry => entry.targetPath).sort()
    assert.deepEqual(inventory.filter(entry => entry.required).map(entry => entry.path).sort(), requiredPaths)
    const bytes = await readModArtifact(file, sources.minecraftVersion)
    assert.equal(crypto.createHash('sha256').update(bytes).digest('hex'), file.sha256)
    for(const patch of [{ sourcePath: '../outside.jar' }, { sourcePath: 'config/mods/other.jar' }, { updateRepository: 'https://github.com/other/Kokonut' }]){
        assert.throws(() => validateModSource({ ...file, ...patch }, sources.minecraftVersion))
    }
    const read = fsSync.readFileSync
    t.mock.method(fsSync, 'readFileSync', (name, ...args) => name === file.sourcePath ? Buffer.from('tampered') : read(name, ...args))
    const fetch = t.mock.method(globalThis, 'fetch', () => { throw new Error('Unexpected request') })
    await assert.rejects(readModArtifact(file, sources.minecraftVersion), /integrity mismatch/)
    assert.equal(fetch.mock.callCount(), 0)
})

test('Jade stays optional and the integrated client replaces the standalone bridge', async () => {
    const sources = JSON.parse(await fs.readFile('config/distribution.sources.json', 'utf8'))
    const distribution = JSON.parse(await fs.readFile('config/distribution.json', 'utf8'))
    const file = sources.files.find(entry => entry.slug === 'jade')
    const inventory = distribution.channels.stable.modpackManifest.files
    const installed = inventory.find(entry => entry.path === file.targetPath)
    assert.equal(installed.required, false)
    assert.equal(installed.sha256, file.sha256)
    assert.equal(file.releaseType, 'release')
    validateModSource(file, sources.minecraftVersion)
    assert.ok(!sources.files.some(entry => entry.slug === 'kokonut-mine-jade'))
    assert.ok(!inventory.some(entry => entry.path.startsWith('mods/kokonut-mine-jade-')))
})

function fixture() {
    const bytes = Buffer.from('verified mod fixture')
    const minecraftVersion = `test-${crypto.randomUUID()}`
    const file = {
        sourceUrl: 'https://cdn.modrinth.com/data/project/versions/version/mod.jar',
        projectId: 'project', versionId: 'version', slug: 'test-mod', kind: 'mod',
        targetPath: `mods/egoverse-${crypto.randomUUID()}.jar`, gameVersions: [minecraftVersion], loaders: ['fabric'],
        size: bytes.length,
        sha256: crypto.createHash('sha256').update(bytes).digest('hex'),
        sha512: crypto.createHash('sha512').update(bytes).digest('hex')
    }
    return { bytes, file, minecraftVersion }
}

test('mod sources reject origin, version, loader and path substitution', () => {
    const { file, minecraftVersion } = fixture()
    validateModSource(file, minecraftVersion)
    for (const patch of [
        { sourceUrl: 'https://cdn.modrinth.com.evil.invalid/data/project/versions/version/mod.jar' },
        { sourceUrl: 'https://user:secret@cdn.modrinth.com/data/project/versions/version/mod.jar' },
        { sourceUrl: 'https://cdn.modrinth.com/data/project/versions/other/mod.jar' },
        { targetPath: 'mods/../outside.jar' },
        { targetPath: 'mods\\outside.jar' },
        { gameVersions: ['unsupported-version'] },
        { loaders: ['neoforge'] }
    ]) assert.throws(() => validateModSource({ ...file, ...patch }, minecraftVersion))
})

test('cached artifact tampering fails before any network fallback', async t => {
    const { file, minecraftVersion } = fixture()
    const directory = path.join('.files', 'mods')
    const cachePath = path.join(directory, path.basename(file.targetPath))
    await fs.mkdir(directory, { recursive: true })
    await fs.writeFile(cachePath, 'tampered')
    t.after(async () => { await fs.unlink(cachePath) })
    const fetch = t.mock.method(globalThis, 'fetch', () => { throw new Error('Unexpected request') })
    await assert.rejects(readModArtifact(file, minecraftVersion), /Cached mod integrity mismatch/)
    assert.equal(fetch.mock.callCount(), 0)
})

test('oversized downloads abort before caching untrusted bytes', async t => {
    const { file, bytes, minecraftVersion } = fixture()
    const directory = path.join('.files', 'mods')
    t.mock.method(globalThis, 'fetch', async (_url, options) => {
        assert.equal(options.redirect, 'error')
        return new Response(Buffer.concat([bytes, Buffer.from('extra')]))
    })
    await assert.rejects(readModArtifact(file, minecraftVersion), /exceeds its pinned size/)
    await assert.rejects(fs.stat(path.join(directory, path.basename(file.targetPath))), { code: 'ENOENT' })
})
