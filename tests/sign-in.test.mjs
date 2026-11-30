import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'

test('cancelling sign-in clears the connecting state and lets Play retry', async t => {
    const html = await readFile(new URL('../src/landing.html', import.meta.url), 'utf8')
    const dom = new JSDOM(html)
    Object.assign(globalThis, { window: dom.window, document: dom.window.document, Node: dom.window.Node })
    t.after(() => {
        dom.window.close()
        delete globalThis.Node
        delete globalThis.document
        delete globalThis.window
    })

    const bootstrap = { serverManifest: { name: 'Test' }, authSummary: { signedIn: false } }
    const cancellation = { ok: false, code: 'AUTH_CANCELLED', bootstrap }
    let signIn
    const startSignIn = t.mock.fn(() => {
        signIn = Promise.withResolvers()
        return signIn.promise
    })
    const cancelSignIn = t.mock.fn(() => signIn.resolve(cancellation))
    window.__TAURI_INTERNALS__ = {
        transformCallback: () => 1,
        async invoke(command){
            switch(command){
            case 'get_bootstrap': return bootstrap
            case 'get_window_state': return { maximized: false }
            case 'get_minecraft_launch_state': return null
            case 'plugin:event|listen': return 1
            case 'sign_in': return startSignIn()
            case 'cancel_sign_in': return cancelSignIn()
            default: assert.fail(`Unexpected Tauri command: ${command}`)
            }
        }
    }
    await import('../src/app/main.js')
    await new Promise(resolve => setImmediate(resolve))

    const play = document.querySelector('#landing-login-button')
    play.click()
    assert.equal(play.disabled, true)
    assert.match(document.querySelector('#launch-progress').textContent, /Microsoft 계정 연결 중/)

    const cancel = document.querySelector('[aria-label="Microsoft 로그인 취소"]')
    assert.equal(cancel.disabled, false)
    cancel.click()
    await new Promise(resolve => setImmediate(resolve))

    assert.equal(cancelSignIn.mock.callCount(), 1)
    assert.equal(document.querySelector('#launch-progress').hidden, true)
    assert.equal(play.disabled, false)

    play.click()
    assert.equal(startSignIn.mock.callCount(), 2)
    signIn.resolve(cancellation)
    await new Promise(resolve => setImmediate(resolve))
})
