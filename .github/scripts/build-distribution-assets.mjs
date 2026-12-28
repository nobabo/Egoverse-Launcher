import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import yazl from 'yazl'
import { readModArtifact } from './modpack-artifacts.mjs'
import { modManifestEntry } from './mod-policy.mjs'

const sources = JSON.parse(fs.readFileSync('config/distribution.sources.json', 'utf8'))
const distributionPath = 'config/distribution.json'
const distribution = JSON.parse(fs.readFileSync(distributionPath, 'utf8'))
const server = JSON.parse(fs.readFileSync('config/server.manifest.json', 'utf8'))
// A runtime-only release can reuse a previous immutable set of archives.
const archiveTag = sources.archiveTag ?? distribution.releaseTag
if (!/^\d+\.\d+\.\d+$/.test(archiveTag) || archiveTag !== distribution.channels.stable.version) {
    throw new Error('Archive tag must match the pinned content version')
}
if (sources.schemaVersion !== 2 || sources.releaseTag !== distribution.releaseTag || sources.sequence !== distribution.sequence
    || sources.minecraftVersion !== server.minecraftVersion || sources.loader !== 'fabric'
    || sources.loaderVersion !== distribution.channels.stable.clientBundle.loaderVersion || !Array.isArray(sources.files)) {
    throw new Error('Pinned mod sources do not match the distribution, server or Fabric loader')
}
const requestedOutput = process.argv.slice(2).find(arg => !arg.startsWith('--'))
const tempRoot = path.resolve('.tmp')
const outputRoot = path.resolve(requestedOutput ?? path.join(tempRoot, `release-build-${process.pid}-${Date.now()}`))
const relative = path.relative(tempRoot, outputRoot)
if (!relative || relative.startsWith('..') || path.isAbsolute(relative) || fs.existsSync(outputRoot)) {
    throw new Error('Build output must be a new child directory of .tmp')
}
fs.mkdirSync(outputRoot, { recursive: true })
const names = new Set()
const entries = []
for (const file of [...sources.files].sort((a, b) => a.targetPath.localeCompare(b.targetPath, 'en'))) {
    const key = file.targetPath.toLowerCase()
    if (names.has(key)) throw new Error(`Duplicate or case-colliding mod path: ${file.targetPath}`)
    names.add(key)
    entries.push({ file, bytes: await readModArtifact(file, sources.minecraftVersion) })
}

async function writeArchive(name, files) {
    const zip = new yazl.ZipFile()
    const chunks = []
    const done = new Promise((resolve, reject) => {
        zip.outputStream.on('data', chunk => chunks.push(chunk))
        zip.outputStream.on('error', reject)
        zip.outputStream.on('end', resolve)
        zip.on('error', reject)
    })
    for (const { file, bytes } of files) {
        zip.addBuffer(bytes, file.targetPath, { mtime: new Date('2000-01-01T00:00:00Z'), mode: 0o100644, forceDosTimestamp: true })
    }
    zip.end()
    await done
    const bytes = Buffer.concat(chunks)
    fs.writeFileSync(path.join(outputRoot, name), bytes, { flag: 'wx' })
    return {
        version: distribution.channels.stable.version,
        fileName: name,
        url: `https://github.com/nobabo/Egoverse-Launcher/releases/download/${archiveTag}/${name}`,
        size: bytes.length,
        sha256: crypto.createHash('sha256').update(bytes).digest('hex')
    }
}

const releaseArchives = {
    mods: await writeArchive('mods.zip', entries),
    config: await writeArchive('config.zip', []),
    shaderpacks: await writeArchive('shaders.zip', [])
}
const modpackManifest = {
    schemaVersion: 1,
    id: 'egoverse',
    version: distribution.channels.stable.version,
    minecraftVersion: sources.minecraftVersion,
    loader: 'fabric',
    files: sources.files.map(modManifestEntry)
}
if (process.argv.includes('--write')) {
    if (archiveTag !== distribution.releaseTag && JSON.stringify(releaseArchives) !== JSON.stringify(distribution.channels.stable.releaseArchives)) {
        throw new Error('Changed archives require a new content version and release tag')
    }
    Object.assign(distribution.channels.stable, { releaseArchives, modpackManifest })
    fs.writeFileSync(distributionPath, `${JSON.stringify(distribution, null, 2)}\n`)
} else if (JSON.stringify(releaseArchives) !== JSON.stringify(distribution.channels.stable.releaseArchives)
    || JSON.stringify(modpackManifest) !== JSON.stringify(distribution.channels.stable.modpackManifest)) {
    throw new Error('Built assets differ from distribution.json; review and rebuild with --write to update the pins')
}
fs.writeFileSync(path.join(outputRoot, 'SHA256SUMS'), Object.values(releaseArchives).map(file => `${file.sha256}  ${file.fileName}`).sort().join('\n') + '\n')
console.log(`Built ${entries.length} verified Minecraft ${sources.minecraftVersion} mods: ${outputRoot}`)
