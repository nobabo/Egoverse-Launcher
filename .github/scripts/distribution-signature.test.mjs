import assert from 'node:assert/strict'
import crypto from 'node:crypto'
import test from 'node:test'
import { signDistributionManifest, verifyDistributionManifest } from './distribution-signature.mjs'

function fixture() {
    const { privateKey, publicKey } = crypto.generateKeyPairSync('ed25519')
    const privateKeyDer = privateKey.export({ format: 'der', type: 'pkcs8' })
    const publicJwk = publicKey.export({ format: 'jwk' })
    const publicKeyConfig = {
        schemaVersion: 1,
        keys: [
            {
                keyId: 'test-key',
                publicKey: Buffer.from(publicJwk.x, 'base64url').toString('base64')
            }
        ]
    }
    const manifestBytes = Buffer.from(JSON.stringify({ schemaVersion: 2, sequence: 2, releaseTag: '1.0.1' }), 'utf8')
    return { privateKeyDer, publicKeyConfig, manifestBytes }
}

test('signs and verifies exact manifest bytes', () => {
    const { privateKeyDer, publicKeyConfig, manifestBytes } = fixture()
    const sidecar = signDistributionManifest(manifestBytes, 'test-key', privateKeyDer, publicKeyConfig)
    const verified = verifyDistributionManifest(manifestBytes, sidecar, publicKeyConfig, '1.0.1')
    assert.equal(verified.sequence, 2)
})

test('rejects manifest tampering, wrong tag, and unknown keys', () => {
    const { privateKeyDer, publicKeyConfig, manifestBytes } = fixture()
    const sidecar = signDistributionManifest(manifestBytes, 'test-key', privateKeyDer, publicKeyConfig)
    assert.throws(() =>
        verifyDistributionManifest(Buffer.concat([manifestBytes, Buffer.from(' ')]), sidecar, publicKeyConfig, '1.0.1')
    )
    assert.throws(() => verifyDistributionManifest(manifestBytes, sidecar, publicKeyConfig, '1.0.2'))
    assert.throws(() =>
        verifyDistributionManifest(manifestBytes, { ...sidecar, keyId: 'unknown' }, publicKeyConfig, '1.0.1')
    )
})
