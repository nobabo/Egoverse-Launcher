import fs from 'node:fs'

const distributionPath = 'config/distribution.json'
const lockPath = 'config/minecraft-artifacts.lock.json'
const distribution = JSON.parse(fs.readFileSync(distributionPath, 'utf8'))
const lock = JSON.parse(fs.readFileSync(lockPath, 'utf8'))
const clientBundle = distribution.channels?.stable?.clientBundle
if (!clientBundle || clientBundle.loaderVersion !== lock.loaderVersion) {
    throw new Error('Minecraft artifact lock does not match the distribution client bundle')
}
clientBundle.lock = lock
fs.writeFileSync(distributionPath, `${JSON.stringify(distribution, null, 2)}\n`, 'utf8')
console.log(`Embedded ${lock.artifacts.length} locked Minecraft/Fabric artifacts`)
