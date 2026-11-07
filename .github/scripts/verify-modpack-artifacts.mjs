import fs from 'node:fs'
import path from 'node:path'
import crypto from 'node:crypto'
import { spawnSync } from 'node:child_process'
import { readModArtifact } from './modpack-artifacts.mjs'

const sources = JSON.parse(fs.readFileSync('config/distribution.sources.json', 'utf8'))
const lock = JSON.parse(fs.readFileSync('config/minecraft-artifacts.lock.json', 'utf8'))
const artifacts = [lock.artifacts.find(file => file.path.includes('/fabric-loader/')), lock.artifacts.find(file => file.path.includes('/gson/'))]
const classpath = []
for (const artifact of artifacts) {
    if (!artifact) throw new Error('Verifier libraries are missing from the Minecraft artifact lock')
    const url = new URL(artifact.url)
    if (url.protocol !== 'https:' || !['maven.fabricmc.net', 'libraries.minecraft.net'].includes(url.hostname)) {
        throw new Error('Unexpected verifier library source')
    }
    const file = path.join('.tmp', path.basename(artifact.path))
    fs.mkdirSync('.tmp', { recursive: true })
    let bytes
    if (fs.existsSync(file)) bytes = fs.readFileSync(file)
    else {
        const response = await fetch(url, { redirect: 'error', signal: AbortSignal.timeout(30_000) })
        if (!response.ok) throw new Error(`Verifier library HTTP ${response.status}`)
        bytes = Buffer.from(await response.arrayBuffer())
    }
    if (bytes.length !== artifact.size || crypto.createHash('sha256').update(bytes).digest('hex') !== artifact.sha256) {
        throw new Error('Verifier library integrity mismatch')
    }
    fs.writeFileSync(file, bytes)
    classpath.push(file)
}
for (const file of sources.files) await readModArtifact(file, sources.minecraftVersion)
const result = spawnSync('java', ['-cp', classpath.join(path.delimiter), '.github/scripts/VerifyModpack.java', classpath[0]], { stdio: 'inherit', windowsHide: true })
if (result.error) throw result.error
process.exitCode = result.status ?? 1
