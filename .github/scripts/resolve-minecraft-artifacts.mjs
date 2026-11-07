import crypto from 'node:crypto'
import fs from 'node:fs'
import http from 'node:http'
import https from 'node:https'

const MAX_REDIRECTS = 8
const MAX_JSON_BYTES = 16 * 1024 * 1024
const MAX_ARTIFACT_BYTES = 512 * 1024 * 1024
const ALLOWED_HOSTS = new Set([
    'piston-meta.mojang.com',
    'piston-data.mojang.com',
    'launcher.mojang.com',
    'libraries.minecraft.net',
    'meta.fabricmc.net',
    'maven.fabricmc.net'
])

function fail(message) {
    throw new Error(message)
}

function validateUrl(value) {
    const url = new URL(value)
    if (
        url.protocol !== 'https:' ||
        url.username !== '' ||
        url.password !== '' ||
        (url.port !== '' && url.port !== '443') ||
        !ALLOWED_HOSTS.has(url.hostname.toLowerCase())
    ) {
        fail(`Minecraft source URL is outside the approved HTTPS boundary: ${url.origin}`)
    }
    return url
}

function requestBytes(value, maximumSize, redirectsLeft = MAX_REDIRECTS) {
    const url = validateUrl(value)
    return new Promise((resolve, reject) => {
        const client = url.protocol === 'https:' ? https : http
        const request = client.get(
            url,
            { headers: { 'User-Agent': 'egoverse-minecraft-lock-resolver' } },
            (response) => {
                const status = response.statusCode ?? 0
                const location = response.headers.location
                if ([301, 302, 303, 307, 308].includes(status)) {
                    response.resume()
                    if (redirectsLeft === 0 || location == null) {
                        reject(new Error(`Invalid or excessive redirect from ${url.origin}`))
                        return
                    }
                    requestBytes(new URL(location, url).href, maximumSize, redirectsLeft - 1).then(resolve, reject)
                    return
                }
                if (status < 200 || status >= 300) {
                    response.resume()
                    reject(new Error(`HTTP ${status} from ${url.origin}`))
                    return
                }
                const declaredSize = Number(response.headers['content-length'] ?? 0)
                if (declaredSize > maximumSize) {
                    response.resume()
                    reject(new Error(`Response exceeds size limit from ${url.origin}`))
                    return
                }
                const chunks = []
                let size = 0
                response.on('data', (chunk) => {
                    size += chunk.length
                    if (size > maximumSize) {
                        response.destroy(new Error(`Response exceeds size limit from ${url.origin}`))
                        return
                    }
                    chunks.push(chunk)
                })
                response.on('end', () => resolve(Buffer.concat(chunks)))
                response.on('error', reject)
            }
        )
        request.on('error', reject)
    })
}

async function jsonDescriptor(url) {
    const bytes = await requestBytes(url, MAX_JSON_BYTES)
    return {
        value: JSON.parse(bytes.toString('utf8')),
        bytes,
        descriptor: {
            url,
            size: bytes.length,
            sha256: crypto.createHash('sha256').update(bytes).digest('hex')
        }
    }
}

function libraryAllowedOnWindows(library) {
    if (!Array.isArray(library.rules)) return true
    let allowed = false
    for (const rule of library.rules) {
        const osMatches = rule.os?.name == null || rule.os.name === 'windows'
        if (osMatches) allowed = (rule.action ?? 'allow') !== 'disallow'
    }
    return allowed
}

function mavenPath(name) {
    const parts = String(name).split(':')
    if (parts.length < 3) fail(`Invalid Maven coordinate: ${name}`)
    const [group, artifact, version, classifier] = parts
    const fileName = classifier ? `${artifact}-${version}-${classifier}.jar` : `${artifact}-${version}.jar`
    return `${group.replaceAll('.', '/')}/${artifact}/${version}/${fileName}`
}

function assertPath(value) {
    if (
        typeof value !== 'string' ||
        value.length === 0 ||
        value.includes('\\') ||
        value.startsWith('/') ||
        value.split('/').some((part) => part === '' || part === '.' || part === '..' || part.includes(':'))
    ) {
        fail(`Unsafe Minecraft artifact path: ${value}`)
    }
}

const serverManifest = JSON.parse(fs.readFileSync('config/server.manifest.json', 'utf8'))
const distribution = JSON.parse(fs.readFileSync('config/distribution.json', 'utf8'))
const clientBundle = distribution.channels?.stable?.clientBundle
const minecraftVersion = String(serverManifest.minecraftVersion ?? '')
const loaderVersion = String(clientBundle?.loaderVersion ?? '')
if (!minecraftVersion || !loaderVersion || loaderVersion === 'latest') {
    fail('Exact Minecraft and Fabric loader versions are required')
}

const versionManifest = await jsonDescriptor('https://piston-meta.mojang.com/mc/game/version_manifest_v2.json')
const versionUrl = versionManifest.value.versions?.find((version) => version.id === minecraftVersion)?.url
if (!versionUrl) fail(`Minecraft version was not found: ${minecraftVersion}`)
const versionMetadata = await jsonDescriptor(versionUrl)
const fabricProfileUrl = `https://meta.fabricmc.net/v2/versions/loader/${minecraftVersion}/${loaderVersion}/profile/json`
const fabricProfile = await jsonDescriptor(fabricProfileUrl)

const requested = []
function addArtifact(url, artifactPath, kind) {
    assertPath(artifactPath)
    validateUrl(url)
    requested.push({ url, path: artifactPath, kind })
}

for (const library of versionMetadata.value.libraries ?? []) {
    if (!libraryAllowedOnWindows(library)) continue
    const artifact = library.downloads?.artifact
    if (artifact?.url && artifact?.path) addArtifact(artifact.url, artifact.path, 'library')
    const nativeKey = String(library.natives?.windows ?? '').replace('${arch}', process.arch === 'x64' ? '64' : '32')
    const native = nativeKey ? library.downloads?.classifiers?.[nativeKey] : null
    if (native?.url && native?.path) addArtifact(native.url, native.path, 'native-archive')
}
for (const library of fabricProfile.value.libraries ?? []) {
    if (!libraryAllowedOnWindows(library)) continue
    const artifact = library.downloads?.artifact
    if (artifact?.url && artifact?.path) {
        addArtifact(artifact.url, artifact.path, 'library')
        continue
    }
    const artifactPath = mavenPath(library.name)
    const baseUrl = String(library.url ?? 'https://libraries.minecraft.net/').replace(/\/$/, '')
    addArtifact(`${baseUrl}/${artifactPath}`, artifactPath, 'library')
}
const client = versionMetadata.value.downloads?.client
if (!client?.url) fail('Minecraft client download descriptor is missing')
addArtifact(client.url, `versions/${minecraftVersion}/${minecraftVersion}.jar`, 'client')

const unique = new Map()
for (const artifact of requested) {
    const existing = unique.get(artifact.path)
    if (existing && existing.url !== artifact.url) fail(`Artifact path collision: ${artifact.path}`)
    unique.set(artifact.path, artifact)
}
const artifacts = [...unique.values()].sort((left, right) => left.path.localeCompare(right.path, 'en'))
let nextIndex = 0
const workerCount = Math.min(8, artifacts.length)
await Promise.all(
    Array.from({ length: workerCount }, async () => {
        while (true) {
            const index = nextIndex
            nextIndex += 1
            if (index >= artifacts.length) return
            const artifact = artifacts[index]
            const bytes = await requestBytes(artifact.url, MAX_ARTIFACT_BYTES)
            artifact.size = bytes.length
            artifact.sha256 = crypto.createHash('sha256').update(bytes).digest('hex')
            console.log(`${index + 1}/${artifacts.length} ${artifact.kind} ${artifact.path}`)
        }
    })
)

const output = {
    schemaVersion: 1,
    minecraftVersion,
    loaderVersion,
    versionMetadata: versionMetadata.descriptor,
    fabricProfile: fabricProfile.descriptor,
    artifacts
}
fs.writeFileSync('config/fabric-profile.snapshot.json', fabricProfile.bytes)
fs.writeFileSync('config/minecraft-artifacts.lock.json', `${JSON.stringify(output, null, 2)}\n`, 'utf8')
console.log(`Locked ${artifacts.length} executable Minecraft/Fabric artifacts`)
