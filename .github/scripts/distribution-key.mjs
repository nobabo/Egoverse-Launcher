// Only the isolated release process should receive these variables. Never
// automatically decrypt a key stored alongside the launcher's writable data.
export function withDistributionKey(sign, env = process.env) {
    const keyId = env.DISTRIBUTION_ED25519_KEY_ID?.trim()
    const encoded = env.DISTRIBUTION_ED25519_PRIVATE_KEY_PKCS8_B64?.trim()
    delete env.DISTRIBUTION_ED25519_PRIVATE_KEY_PKCS8_B64
    if (!keyId || !encoded) throw new Error('Approved Ed25519 keyId/private key environment is required')
    const privateKeyDer = Buffer.from(encoded, 'base64')
    try {
        if (privateKeyDer.toString('base64') !== encoded) {
            throw new Error('Ed25519 private key must be canonical base64 PKCS#8 DER')
        }
        return sign(keyId, privateKeyDer)
    } finally {
        privateKeyDer.fill(0)
    }
}
