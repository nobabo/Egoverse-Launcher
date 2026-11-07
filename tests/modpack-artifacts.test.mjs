import assert from 'node:assert/strict'
import { test } from 'node:test'
import crypto from 'node:crypto'
import fs from 'node:fs/promises'
import path from 'node:path'
import { validateModSource, readModArtifact } from '../.github/scripts/modpack-artifacts.mjs'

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
