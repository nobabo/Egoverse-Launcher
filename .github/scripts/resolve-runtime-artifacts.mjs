import crypto from 'node:crypto'
import fs from 'node:fs'
import https from 'node:https'

import yauzl from 'yauzl'

const DISTRIBUTION_PATH = 'config/distribution.json'
const LOCK_PATH = 'config/runtime-artifacts.lock.json'
const ALLOWED_HOSTS = new Set([
    'github.com',
    'objects.githubusercontent.com',
    'release-assets.githubusercontent.com',
    'github-releases.githubusercontent.com'
])
const MAX_REDIRECTS = 8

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
        fail(`Runtime URL is outside the pinned HTTPS boundary: ${url.origin}`)
    }
    return url
}

function requestBytes(value, maximumSize, redirectsLeft = MAX_REDIRECTS) {
    const url = validateUrl(value)
    return new Promise((resolve, reject) => {
        const request = https.get(url, { headers: { 'User-Agent': 'egoverse-runtime-lock-v1' } }, (response) => {
            const status = response.statusCode ?? 0
            if ([301, 302, 303, 307, 308].includes(status)) {
                const location = response.headers.location
                response.resume()
                if (redirectsLeft === 0 || location == null) {
                    reject(new Error('Invalid or excessive runtime redirect'))
                    return
                }
                requestBytes(new URL(location, url).href, maximumSize, redirectsLeft - 1).then(resolve, reject)
                return
            }
            if (status < 200 || status >= 300) {
                response.resume()
                reject(new Error(`Runtime download returned HTTP ${status}`))
                return
            }
            const declared = Number(response.headers['content-length'] ?? 0)
            if (declared > maximumSize) {
                response.resume()
                reject(new Error('Runtime archive exceeds its signed size'))
                return
            }
            const chunks = []
            let size = 0
            response.on('data', (chunk) => {
                size += chunk.length
                if (size > maximumSize) {
                    response.destroy(new Error('Runtime archive exceeds its signed size'))
                    return
                }
                chunks.push(chunk)
            })
            response.on('end', () => resolve(Buffer.concat(chunks)))
            response.on('error', reject)
        })
        request.on('error', reject)
    })
}

function assertArchivePath(value) {
    if (
        value.includes('\\') ||
        value.startsWith('/') ||
        value.split('/').some((part) => part === '' || part === '.' || part === '..' || part.includes(':'))
    ) {
        fail(`Unsafe runtime archive path: ${value}`)
    }
}

function hashRuntimeEntries(buffer) {
    return new Promise((resolve, reject) => {
        const files = []
        let settled = false
        const finish = (error) => {
            if (settled) return
            settled = true
            if (error) reject(error)
            else resolve(files)
        }
        yauzl.fromBuffer(buffer, { lazyEntries: true, validateEntrySizes: true }, (error, archive) => {
            if (error) {
                finish(error)
                return
            }
            archive.on('error', finish)
            archive.on('end', () => finish())
            archive.on('entry', (entry) => {
                const processEntry = async () => {
                    if (entry.fileName.endsWith('/')) return
                    assertArchivePath(entry.fileName)
                    const unixMode = (entry.externalFileAttributes >>> 16) & 0xffff
                    if ((unixMode & 0o170000) === 0o120000) {
                        fail(`Runtime archive contains a symbolic link: ${entry.fileName}`)
                    }
                    const stream = await new Promise((streamResolve, streamReject) => {
                        archive.openReadStream(entry, (streamError, value) => {
                            if (streamError) streamReject(streamError)
                            else streamResolve(value)
                        })
                    })
                    const digest = crypto.createHash('sha256')
                    let size = 0
                    for await (const chunk of stream) {
                        size += chunk.length
                        digest.update(chunk)
                    }
                    if (size !== entry.uncompressedSize) {
                        fail(`Runtime entry size mismatch: ${entry.fileName}`)
                    }
                    files.push({ archivePath: entry.fileName, size, sha256: digest.digest('hex') })
                }
                processEntry()
                    .then(() => archive.readEntry())
                    .catch((entryError) => {
                        archive.close()
                        finish(entryError)
                    })
            })
            archive.readEntry()
        })
    })
}

const distribution = JSON.parse(fs.readFileSync(DISTRIBUTION_PATH, 'utf8'))
const runtime = distribution.channels?.stable?.runtime
if (!runtime || !Number.isSafeInteger(runtime.size) || !/^[a-f0-9]{64}$/.test(runtime.sha256)) {
    fail('Signed runtime archive descriptor is invalid')
}
const archive = await requestBytes(runtime.url, runtime.size)
if (archive.length !== runtime.size || crypto.createHash('sha256').update(archive).digest('hex') !== runtime.sha256) {
    fail('Runtime archive does not match its size and SHA-256 descriptor')
}

const entries = await hashRuntimeEntries(archive)
const executableSuffix = `/${runtime.executablePath}`
const roots = entries
    .filter((entry) => entry.archivePath.endsWith(executableSuffix))
    .map((entry) => entry.archivePath.slice(0, -executableSuffix.length))
if (roots.length !== 1 || entries.length === 0) fail('Runtime archive root or executable inventory is ambiguous')
const root = `${roots[0]}/`
const files = entries
    .map((entry) => {
        if (!entry.archivePath.startsWith(root)) fail(`Runtime entry is outside archive root: ${entry.archivePath}`)
        return { path: entry.archivePath.slice(root.length), size: entry.size, sha256: entry.sha256 }
    })
    .sort((left, right) => left.path.localeCompare(right.path, 'en'))
const lock = {
    schemaVersion: 1,
    runtimeId: runtime.id,
    runtimeVersion: runtime.version,
    archiveSha256: runtime.sha256,
    files
}

if (process.argv.includes('--write')) {
    fs.writeFileSync(LOCK_PATH, `${JSON.stringify(lock, null, 2)}\n`, 'utf8')
    runtime.managedFiles = files
    const executable = files.find((file) => file.path === runtime.executablePath)
    if (!executable) fail('Runtime executable is not in its archive inventory')
    runtime.executableSize = executable.size
    runtime.executableSha256 = executable.sha256
    fs.writeFileSync(DISTRIBUTION_PATH, `${JSON.stringify(distribution, null, 2)}\n`, 'utf8')
    console.log(`Locked ${files.length} runtime files`)
} else {
    const expected = JSON.parse(fs.readFileSync(LOCK_PATH, 'utf8'))
    if (JSON.stringify(expected) !== JSON.stringify(lock)) fail('Tracked runtime lock does not match archive')
    if (JSON.stringify(runtime.managedFiles) !== JSON.stringify(files)) {
        fail('distribution.json runtime managedFiles do not match the tracked runtime lock')
    }
    console.log(`Verified ${files.length} runtime files`)
}
