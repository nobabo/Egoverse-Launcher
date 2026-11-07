import assert from 'node:assert/strict'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'
import { createInitialState } from '../src/app/state.js'
import { createLauncherController } from '../src/controllers/launcher.js'
import { renderLandingView } from '../src/views/landing.js'

function openMenu(t){
    const dom = new JSDOM()
    Object.assign(globalThis, { window: dom.window, document: dom.window.document, Node: dom.window.Node })
    t.after(() => {
        dom.window.close()
        delete globalThis.Node
        delete globalThis.document
        delete globalThis.window
    })

    const state = createInitialState()
    state.bootstrap = { serverManifest: { name: 'Test', address: 'map.gomsv.kr:20002' }, authSummary: { signedIn: true } }
    const render = () => document.body.replaceChildren(renderLandingView(state))
    const result = Promise.withResolvers()
    const launch = t.mock.fn(() => result.promise)
    const showOverlay = t.mock.fn()
    window.egoverseLauncher = { launch }
    const controller = createLauncherController({ state, render, showOverlay, hideOverlay: async () => {} })
    render()
    return { controller, state, result, launch, showOverlay }
}

test('Play launches once, shows progress on the menu and hands off without a confirmation', async t => {
    const { controller, result, launch, showOverlay } = openMenu(t)
    assert.doesNotMatch(document.querySelector('.launcher-menu__footer').textContent, /map\.gomsv\.kr/)
    assert.equal(launch.mock.callCount(), 0)
    const pending = controller.handleLaunchButtonClick()
    await controller.handleLaunchButtonClick()
    await controller.handleLaunchStateChanged({ label: '게임 파일 확인', progress: 0.54 })

    assert.equal(launch.mock.callCount(), 1)
    assert.equal(document.querySelector('#landing-login-button').disabled, true)
    assert.equal(document.querySelector('#launch-progress').hidden, false)
    assert.equal(document.querySelector('progress').value, 54)
    assert.equal(showOverlay.mock.callCount(), 0)

    result.resolve({ ok: true, mode: 'launched', processId: 42 })
    await pending
    assert.equal(document.querySelector('#landing-login-button').getAttribute('aria-label'), '게임 종료')
    assert.equal(document.querySelector('#launch-progress').hidden, true)
    assert.equal(showOverlay.mock.callCount(), 0)
})

test('an early game exit keeps the failure visible and restores Play', async t => {
    const { controller, result, state, showOverlay } = openMenu(t)
    const pending = controller.handleLaunchButtonClick()
    await controller.handleLaunchStateChanged({ stage: 'game-ended', processId: 42, exitCode: 1 })
    result.resolve({ ok: true, mode: 'launched', processId: 42 })
    await pending

    assert.equal(state.minecraftProcessId, null)
    assert.equal(document.querySelector('#landing-login-button').disabled, false)
    assert.equal(showOverlay.mock.callCount(), 1)
    assert.equal(showOverlay.mock.calls[0].arguments[0].title, '비정상 종료')
})

test('a javaw failure shows the crash cause and report without interpreting log text as HTML', async t => {
    const { controller, showOverlay } = openMenu(t)
    const errorDetail = 'toadlib: ClassNotFoundException: de.marhali.json5.Json5Element <img src=x onerror=alert(1)>'
    await controller.handleLaunchStateChanged({
        stage: 'game-ended', processId: 42, exitCode: -1,
        errorDetail,
        crashReportPath: 'profile/crash-reports/crash-current-client.txt',
        logPath: 'logs/minecraft-process-current.log'
    })
    const overlay = showOverlay.mock.calls[0].arguments[0]
    document.body.replaceChildren(overlay.body)
    assert.match(document.body.textContent, /충돌 원인/)
    assert.ok(document.body.textContent.includes(errorDetail))
    assert.match(document.body.textContent, /profile\/crash-reports\/crash-current-client.txt/)
    assert.match(document.body.textContent, /logs\/minecraft-process-current.log/)
    assert.equal(document.querySelector('img'), null)
})
