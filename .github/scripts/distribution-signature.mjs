import crypto from 'node:crypto'

export const SIGNATURE_DOMAIN = 'egoverse-distribution-v2'

function fail(message) {
    throw new Error(message)
}

function isLowerHexSha256(value) {
    return typeof value === 'string' && /^[a-f0-9]{64}$/.test(value)
}

function decodeCanonicalBase64(value, label) {
    if (typeof value !== 'string' || value.length === 0) fail(`${label} is missing`)
    const decoded = Buffer.from(value, 'base64')
    if (decoded.toString('base64') !== value) fail(`${label} is not canonical base64`)
    return decoded
}

function readPublicKeys(config) {
    if (
        config?.schemaVersion !== 1 ||
        !Array.isArray(config.keys) ||
        config.keys.length < 1 ||
        config.keys.length > 2
    ) {
        fail('Pinned public key config must contain one or two keys with schemaVersion 1')
    }
    const keys = new Map()
    for (const entry of config.keys) {
        if (typeof entry?.keyId !== 'string' || entry.keyId.length === 0 || keys.has(entry.keyId)) {
            fail('Pinned public key keyId is empty or duplicated')
        }
        const raw = decodeCanonicalBase64(entry.publicKey, `public key ${entry.keyId}`)
        if (raw.length !== 32) fail(`Pinned public key must be 32 bytes: ${entry.keyId}`)
        const key = crypto.createPublicKey({
            key: { kty: 'OKP', crv: 'Ed25519', x: raw.toString('base64url') },
            format: 'jwk'
        })
        keys.set(entry.keyId, { key, raw })
    }
    return keys
}

function signatureInput(keyId, manifestSha256) {
    return Buffer.from(`${SIGNATURE_DOMAIN}\n${keyId}\n${manifestSha256}\n`, 'utf8')
}

export function signDistributionManifest(manifestBytes, keyId, privateKeyDer, publicKeyConfig) {
    if (!Buffer.isBuffer(manifestBytes) || manifestBytes.length === 0) fail('Manifest bytes are empty')
    JSON.parse(manifestBytes.toString('utf8'))
    const keys = readPublicKeys(publicKeyConfig)
    const pinned = keys.get(keyId)
    if (!pinned) fail(`Signing keyId is not pinned: ${keyId}`)
    const privateKey = crypto.createPrivateKey({ key: privateKeyDer, format: 'der', type: 'pkcs8' })
    const derivedJwk = crypto.createPublicKey(privateKey).export({ format: 'jwk' })
    const derivedRaw = Buffer.from(derivedJwk.x, 'base64url')
    if (!crypto.timingSafeEqual(derivedRaw, pinned.raw)) {
        fail(`Private key does not match pinned public key: ${keyId}`)
    }

    const manifestSha256 = crypto.createHash('sha256').update(manifestBytes).digest('hex')
    const signature = crypto.sign(null, signatureInput(keyId, manifestSha256), privateKey)
    if (signature.length !== 64) fail('Ed25519 signature is not 64 bytes')
    return {
        schemaVersion: 1,
        algorithm: 'Ed25519',
        keyId,
        manifestSha256,
        signature: signature.toString('base64')
    }
}

export function verifyDistributionManifest(manifestBytes, sidecar, publicKeyConfig, expectedTag) {
    if (!Buffer.isBuffer(manifestBytes) || manifestBytes.length === 0) fail('Manifest bytes are empty')
    const manifest = JSON.parse(manifestBytes.toString('utf8'))
    const exactFields = ['algorithm', 'keyId', 'manifestSha256', 'schemaVersion', 'signature']
    if (
        sidecar == null ||
        typeof sidecar !== 'object' ||
        Array.isArray(sidecar) ||
        Object.keys(sidecar).sort().join('\0') !== exactFields.sort().join('\0') ||
        sidecar.schemaVersion !== 1 ||
        sidecar.algorithm !== 'Ed25519'
    ) {
        fail('Signature sidecar contract is invalid')
    }
    if (!isLowerHexSha256(sidecar.manifestSha256)) fail('manifestSha256 must be lowercase hex')
    const actualDigest = crypto.createHash('sha256').update(manifestBytes).digest('hex')
    if (actualDigest !== sidecar.manifestSha256) fail('Manifest digest does not match sidecar')
    if (manifest.schemaVersion !== 2 || manifest.releaseTag !== expectedTag) {
        fail('Manifest schemaVersion or releaseTag does not match the release')
    }

    const keys = readPublicKeys(publicKeyConfig)
    const pinned = keys.get(sidecar.keyId)
    if (!pinned) fail(`Signature keyId is not pinned: ${sidecar.keyId}`)
    const signature = decodeCanonicalBase64(sidecar.signature, 'signature')
    if (signature.length !== 64) fail('Ed25519 signature must be 64 bytes')
    if (!crypto.verify(null, signatureInput(sidecar.keyId, actualDigest), pinned.key, signature)) {
        fail('Ed25519 signature verification failed')
    }
    return manifest
}
