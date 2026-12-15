import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { requiredModPolicy } from './mod-policy.mjs'

export function validateModSource(file, minecraftVersion) {
    requiredModPolicy(file)
    if (file.sourceType === 'bundled') {
        const kokonut = file.slug === 'kokonut-client' && file.updateRepository === 'https://github.com/onestarluv/kokonut_client'
        if (!kokonut || typeof file.version !== 'string' || !/^[a-zA-Z0-9._+-]+$/.test(file.version)
            || file.version.includes('..') || file.sourcePath !== `config/mods/${file.slug}-${file.version}.jar`
            || file.targetPath !== `mods/${path.basename(file.sourcePath)}`) {
            throw new Error('Bundled source must match its pinned project and version')
        }
    } else {
        if (file.sourceType != null && file.sourceType !== 'modrinth') throw new Error('Unknown mod source type')
        const url = new URL(file.sourceUrl)
        if (url.protocol !== 'https:' || url.hostname !== 'cdn.modrinth.com' || url.username || url.password || url.port) {
            throw new Error('Mod source must be a direct Modrinth HTTPS URL')
        }
        if (!url.pathname.startsWith(`/data/${file.projectId}/versions/${file.versionId}/`)) {
            throw new Error('Mod source URL does not match its pinned project/version')
        }
    }
    if (!/^mods\/[a-zA-Z0-9._+ -]+\.jar$/.test(file.targetPath) || file.targetPath.includes('..')) {
        throw new Error('Mod target must be a safe filename inside mods/')
    }
    if (file.kind !== 'mod' || !file.gameVersions?.includes(minecraftVersion) || !file.loaders?.includes('fabric')) {
        throw new Error('Mod source does not support the configured Fabric/Minecraft version')
    }
    if (!/^[a-f0-9]{64}$/.test(file.sha256) || !/^[a-f0-9]{128}$/.test(file.sha512)
        || !Number.isSafeInteger(file.size) || file.size <= 0 || file.size > 128 * 1024 * 1024) {
        throw new Error('Mod integrity metadata is invalid')
    }
}

function verify(bytes, file) {
    return bytes.length === file.size
        && crypto.createHash('sha256').update(bytes).digest('hex') === file.sha256
        && crypto.createHash('sha512').update(bytes).digest('hex') === file.sha512
}

export async function readModArtifact(file, minecraftVersion) {
    validateModSource(file, minecraftVersion)
    const directory = path.join('.files', 'mods')
    fs.mkdirSync(directory, { recursive: true })
    const cachePath = path.join(directory, path.basename(file.targetPath))
    if (file.sourceType === 'bundled') {
        const bytes = fs.readFileSync(file.sourcePath)
        if (!verify(bytes, file)) throw new Error(`Bundled mod integrity mismatch: ${file.slug}`)
        fs.writeFileSync(cachePath, bytes)
        return bytes
    }
    if (fs.existsSync(cachePath)) {
        const bytes = fs.readFileSync(cachePath)
        if (verify(bytes, file)) return bytes
        throw new Error(`Cached mod integrity mismatch: ${file.slug}`)
    }
    const response = await fetch(file.sourceUrl, { redirect: 'error', signal: AbortSignal.timeout(60_000) })
    if (!response.ok) throw new Error(`Mod source HTTP ${response.status}: ${file.slug}`)
    const chunks = []
    let size = 0
    for await (const chunk of response.body) {
        size += chunk.length
        if (size > file.size) throw new Error(`Mod exceeds its pinned size: ${file.slug}`)
        chunks.push(chunk)
    }
    const bytes = Buffer.concat(chunks)
    if (!verify(bytes, file)) throw new Error(`Mod integrity mismatch: ${file.slug}`)
    fs.writeFileSync(cachePath, bytes)
    return bytes
}
