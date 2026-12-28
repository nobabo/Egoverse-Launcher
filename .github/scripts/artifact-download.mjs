export const GITHUB_HOSTS = new Set([
    'github.com', 'objects.githubusercontent.com', 'release-assets.githubusercontent.com',
    'github-releases.githubusercontent.com'
])

export function validateArtifactUrl(value, hosts) {
    const url = new URL(value)
    if (url.protocol !== 'https:' || url.username || url.password || url.port || !hosts.has(url.hostname)) {
        throw new Error('Artifact URL is outside the approved HTTPS origins')
    }
    return url
}

export async function* artifactChunks(value, limit, hosts) {
    if (!Number.isSafeInteger(limit) || limit < 1) throw new Error('Invalid size limit')
    let url = validateArtifactUrl(value, hosts)
    const signal = AbortSignal.timeout(120_000)
    for (let hop = 0; hop <= 8; hop++) {
        const response = await fetch(url, {
            signal, redirect: 'manual',
            headers: { 'user-agent': 'egoverse-artifact-verifier', 'accept-encoding': 'identity' }
        })
        if ([301, 302, 303, 307, 308].includes(response.status)) {
            await response.body?.cancel()
            const location = response.headers.get('location')
            if (!location) throw new Error('Missing artifact redirect location')
            url = validateArtifactUrl(new URL(location, url), hosts)
            continue
        }
        if (response.status !== 200 || !response.body) {
            await response.body?.cancel()
            throw new Error(`Artifact HTTP ${response.status}`)
        }
        if (Number(response.headers.get('content-length')) > limit) {
            await response.body.cancel()
            throw new Error('Artifact exceeds size limit')
        }
        let size = 0
        for await (const chunk of response.body) {
            size += chunk.byteLength
            if (size > limit) throw new Error('Artifact exceeds size limit')
            yield chunk
        }
        return
    }
    throw new Error('Too many artifact redirects')
}

export async function readArtifact(value, limit, hosts) {
    const chunks = []
    for await (const chunk of artifactChunks(value, limit, hosts)) chunks.push(chunk)
    return Buffer.concat(chunks)
}
