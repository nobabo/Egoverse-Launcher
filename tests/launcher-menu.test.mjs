import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'
import { createInitialState } from '../src/app/state.js'
import { buildLaunchProgress, updateLaunchProgress } from '../src/components/launch-progress.js'
import { createLauncherController } from '../src/controllers/launcher.js'
import { getLandingLaunchProgress, renderLandingView } from '../src/views/landing.js'

function pendingWindow(sequence, processId = 42){
    return { stage: 'game-window-pending', sequence, processId, label: '게임 창을 여는 중', progress: 0.96 }
}

function launched(launchState){
    return { ok: true, mode: 'launched', processId: launchState.processId, windowPending: true, launchState }
}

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
    const progress = buildLaunchProgress(null)
    const render = () => {
        document.body.replaceChildren(renderLandingView(state), progress)
        updateLaunchProgress(progress, getLandingLaunchProgress(state))
    }
    let nextTimer = 0
    const scheduledChecks = new Map()
    t.mock.method(window, 'setTimeout', callback => {
        nextTimer += 1
        scheduledChecks.set(nextTimer, callback)
        return nextTimer
    })
    t.mock.method(window, 'clearTimeout', timer => scheduledChecks.delete(timer))
    const result = Promise.withResolvers()
    const launch = t.mock.fn(() => result.promise)
    const getMinecraftLaunchState = t.mock.fn(async () => null)
    const showOverlay = t.mock.fn()
    window.egoverseLauncher = { launch, getMinecraftLaunchState }
    const controller = createLauncherController({ state, render, showOverlay, hideOverlay: async () => {} })
    render()
    return { controller, state, result, launch, showOverlay, progress, getMinecraftLaunchState, scheduledChecks }
}

test('menu buttons have labels and bundled SVGs before and after game launch', async t => {
    const { state } = openMenu(t)
    const icons = new Set()
    for(const processId of [null, 42]){
        state.minecraftProcessId = processId
        const menu = renderLandingView(state)
        assert.ok(menu.querySelector('#landing-login-button'))
        for(const button of menu.querySelectorAll('button')){
            assert.ok(button.getAttribute('aria-label')?.trim())
            assert.ok(button.title.trim())
            const src = button.querySelector('img')?.getAttribute('src')
            assert.match(src, /^\.\/assets\/[\w-]+\.svg$/)
            icons.add(src)
        }
    }
    for(const src of icons){
        const svg = await readFile(new URL(`../src/${src}`, import.meta.url), 'utf8')
        assert.match(svg, /<svg\b/, src)
    }
})

test('Play launches once, shows progress on the menu and hands off without a confirmation', async t => {
    const { controller, state, result, launch, showOverlay, progress } = openMenu(t)
    assert.doesNotMatch(document.querySelector('.launcher-menu__footer').textContent, /map\.gomsv\.kr/)
    assert.equal(state.launchTransitionId, null)
    assert.equal(launch.mock.callCount(), 0)
    const pending = controller.handleLaunchButtonClick()
    const transitionId = state.launchTransitionId
    await controller.handleLaunchButtonClick()
    await controller.handleLaunchStateChanged({ label: '게임 파일 확인', progress: 0.54 })

    assert.equal(launch.mock.callCount(), 1)
    assert.equal(document.querySelector('#landing-login-button').disabled, true)
    assert.equal(document.querySelector('#launch-progress').hidden, false)
    assert.ok(transitionId != null)
    assert.equal(document.querySelector('progress').value, 54)
    assert.equal(showOverlay.mock.callCount(), 0)

    result.resolve(launched(pendingWindow(1)))
    await pending
    assert.equal(document.querySelector('#landing-login-button').getAttribute('aria-label'), '게임 종료')
    assert.equal(progress.hidden, false)
    assert.equal(state.launchTransitionId, transitionId)

    await controller.handleLaunchStateChanged({ stage: 'game-window-ready', sequence: 2, processId: 42 })
    assert.equal(progress.hidden, true)
    assert.equal(state.launchProgress, null)
    assert.equal(state.launchTransitionId, transitionId)
    assert.equal(showOverlay.mock.callCount(), 0)
})

test('an early game exit keeps the failure visible and restores Play', async t => {
    const { controller, result, state, showOverlay } = openMenu(t)
    const pending = controller.handleLaunchButtonClick()
    await controller.handleLaunchStateChanged({ stage: 'game-ended', sequence: 2, processId: 42, exitCode: 1 })
    result.resolve(launched(pendingWindow(1)))
    await pending

    assert.equal(state.minecraftProcessId, null)
    assert.equal(document.querySelector('#landing-login-button').disabled, false)
    assert.equal(state.launchTransitionId, null)
    assert.equal(showOverlay.mock.callCount(), 1)
    assert.equal(showOverlay.mock.calls[0].arguments[0].title, '비정상 종료')
})

test('Play shows the window wait after spawn and tracks a replacement Java process', async t => {
    const { controller, result, state, showOverlay } = openMenu(t)
    const pending = controller.handleLaunchButtonClick()
    result.resolve(launched(pendingWindow(1)))
    await pending
    assert.match(document.querySelector('#launch-progress').textContent, /게임 창을 여는 중/)
    assert.equal(document.querySelector('#landing-login-button').getAttribute('aria-label'), '게임 종료')

    await controller.handleLaunchStateChanged({ ...pendingWindow(3, 43), label: 'AOT 캐시 없이 게임 창을 여는 중' })
    await controller.handleLaunchStateChanged(pendingWindow(2))
    assert.equal(state.minecraftProcessId, 43)
    assert.match(document.querySelector('#launch-progress').textContent, /AOT 캐시 없이/)
    await controller.handleLaunchStateChanged({ stage: 'game-window-ready', sequence: 4, processId: 43 })
    assert.equal(state.minecraftProcessId, 43)
    assert.equal(document.querySelector('#launch-progress').hidden, true)
    assert.equal(showOverlay.mock.callCount(), 0)
})

for(const stage of ['game-window-ready', 'game-window-timeout']){
    test(`${stage} clears progress before a delayed IPC reply and ignores older updates`, async t => {
        const { controller, state, result, progress, scheduledChecks } = openMenu(t)
        const pending = controller.handleLaunchButtonClick()
        await controller.handleLaunchStateChanged({ stage, sequence: 2, processId: 42 })
        assert.equal(state.pendingAction, 'launch')
        assert.equal(state.launchProgress, null)
        assert.equal(progress.hidden, true)
        assert.equal(progress.textContent, '')
        assert.equal(progress.querySelector('progress').hasAttribute('value'), false)

        await controller.handleLaunchStateChanged({ label: '뒤늦은 준비 상태', progress: 0.9 })
        await controller.handleLaunchStateChanged(pendingWindow(1))
        result.resolve(launched(pendingWindow(1)))
        await pending
        assert.equal(state.minecraftProcessId, 42)
        assert.equal(state.launchProgress, null)
        assert.equal(progress.hidden, true)
        assert.equal(scheduledChecks.size, 0)
    })

    test(`polling restores ${stage} if the WebView misses the event`, async t => {
        const { controller, state, result, progress, getMinecraftLaunchState, scheduledChecks } = openMenu(t)
        const launch = controller.handleLaunchButtonClick()
        result.resolve(launched(pendingWindow(1)))
        await launch
        assert.equal(progress.hidden, false)
        assert.equal(scheduledChecks.size, 1)

        getMinecraftLaunchState.mock.mockImplementationOnce(async () => ({ stage, sequence: 2, processId: 42 }))
        const [timer, check] = [...scheduledChecks][0]
        scheduledChecks.delete(timer)
        await check()
        assert.equal(state.minecraftProcessId, 42)
        assert.equal(state.launchProgress, null)
        assert.equal(progress.hidden, true)
        assert.equal(scheduledChecks.size, 0)
    })
}

test('a blocked launch clears the transition and keeps the failure available for retry', async t => {
    const { controller, state, result, launch, showOverlay } = openMenu(t)
    const pending = controller.handleLaunchButtonClick()
    const transitionId = state.launchTransitionId
    assert.ok(transitionId != null)

    result.resolve({ ok: false, mode: 'blocked', message: '게임 파일을 확인해주세요.' })
    await pending

    assert.equal(state.launchTransitionId, null)
    assert.equal(document.querySelector('#launch-progress').hidden, true)
    assert.equal(document.querySelector('#landing-login-button').disabled, false)
    assert.match(showOverlay.mock.calls[0].arguments[0].body.textContent, /게임 파일을 확인해주세요/)

    const retry = Promise.withResolvers()
    launch.mock.mockImplementationOnce(() => retry.promise)
    const retryPending = controller.handleLaunchButtonClick()
    assert.ok(state.launchTransitionId > transitionId)
    assert.equal(launch.mock.callCount(), 2)
    retry.resolve(launched(pendingWindow(1, 43)))
    await retryPending
    assert.ok(state.launchTransitionId != null)
})

test('a rejected launch restores the menu and a termination prompt does not play the transition', async t => {
    const { controller, result, state } = openMenu(t)
    const pending = controller.handleLaunchButtonClick()
    result.reject(new Error('실행 명령 실패'))
    await assert.rejects(pending, /실행 명령 실패/)
    assert.equal(state.launchTransitionId, null)
    assert.equal(document.querySelector('#landing-login-button').disabled, false)

    state.minecraftProcessId = 42
    await controller.handleLaunchButtonClick()
    assert.equal(state.launchTransitionId, null)
})

test('a javaw failure shows the crash cause and report without interpreting log text as HTML', async t => {
    const { controller, showOverlay } = openMenu(t)
    const errorDetail = 'toadlib: ClassNotFoundException: de.marhali.json5.Json5Element <img src=x onerror=alert(1)>'
    await controller.handleLaunchStateChanged(pendingWindow(1))
    await controller.handleLaunchStateChanged({
        stage: 'game-ended', sequence: 2, processId: 42, exitCode: -1,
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
