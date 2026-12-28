import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'
import {
    MONOCHROME_COLORS,
    TRANSITION_TOTAL_MS,
    WAVE1_STAGGER_MS,
    WAVE2_START_MS,
    buildLaunchTransition,
    createMeteorBurstScene,
    renderMeteorBurstFrame,
    shouldHoldLaunchTransitionWave2,
    stepMeteorBurstScene,
    syncLaunchTransition
} from '../src/components/launch-transition.js'

function createMockContext(){
    const calls = []
    const compositeModes = new Set()
    const lineCaps = new Set()
    const gradient = { addColorStop(){} }
    let currentComposite = 'source-over'
    let currentLineCap = 'butt'
    return {
        calls,
        compositeModes,
        lineCaps,
        globalAlpha: 1,
        get globalCompositeOperation(){
            return currentComposite
        },
        set globalCompositeOperation(mode){
            currentComposite = mode
            compositeModes.add(mode)
        },
        get lineCap(){
            return currentLineCap
        },
        set lineCap(cap){
            currentLineCap = cap
            lineCaps.add(cap)
        },
        fillStyle: '#000',
        strokeStyle: '#000',
        lineWidth: 1,
        save(){},
        restore(){},
        translate(){},
        rotate(){},
        scale(){},
        setTransform(){},
        clearRect(...args){
            calls.push(['clearRect', ...args])
        },
        fillRect(...args){
            calls.push(['fillRect', ...args])
        },
        beginPath(){},
        closePath(){},
        moveTo(){},
        lineTo(){},
        arc(){
            calls.push(['arc'])
        },
        fill(){
            calls.push(['fill'])
        },
        stroke(){
            calls.push(['stroke'])
        },
        drawImage(source){
            calls.push(['drawImage', source])
        },
        createRadialGradient(){
            return gradient
        },
        createLinearGradient(){
            return gradient
        }
    }
}

test('createMeteorBurstScene partitions viewport into staggered monochrome rounded-head pillar waves', () => {
    const scene = createMeteorBurstScene({ width: 1312, height: 792, seed: 42 })

    assert.ok(scene.wave1Pillars.length >= 30)
    assert.ok(scene.wave2Pillars.length >= 30)
    assert.ok(scene.accents.length >= 20)

    const wave1Span = scene.wave1Pillars[scene.wave1Pillars.length - 1].delay - scene.wave1Pillars[0].delay
    const wave2Span = scene.wave2Pillars[scene.wave2Pillars.length - 1].delay - scene.wave2Pillars[0].delay
    assert.ok(wave1Span >= WAVE1_STAGGER_MS * 0.85)
    assert.ok(wave2Span >= WAVE1_STAGGER_MS * 0.85)
    assert.ok(scene.wave2Pillars[0].delay >= WAVE2_START_MS)

    const allowedTints = new Set([MONOCHROME_COLORS.white, MONOCHROME_COLORS.pillarTint])
    for(const pillar of [...scene.wave1Pillars, ...scene.wave2Pillars]){
        assert.ok(pillar.headRadius > 0)
        assert.ok(allowedTints.has(pillar.shadeTint))
    }
})

test('stepMeteorBurstScene paints straight white tracks on wave 1 then carves back to original view on wave 2', () => {
    const scene = createMeteorBurstScene({ width: 1312, height: 792, seed: 7 })
    const mainCtx = createMockContext()
    const veilCtx = createMockContext()

    // Mid wave 1: staggered rounded-head white pillars paint straight tracks across the viewport.
    for(let elapsed = 16; elapsed <= 840; elapsed += 16){
        stepMeteorBurstScene(scene, elapsed, 16)
    }
    assert.ok(scene.wave1Coverage > 0.25 && scene.wave1Coverage < 0.85)
    assert.equal(scene.wave2Coverage, 0)
    assert.ok(scene.veilCoverage > 0.25)
    assert.ok(scene.droplets.length > 0)

    renderMeteorBurstFrame(mainCtx, scene, { veilCanvas: {}, veilCtx, puffSprite: null })
    assert.equal(veilCtx.lineCaps.has('round'), true, 'pillars must use rounded circular heads')
    assert.equal(mainCtx.compositeModes.has('lighter'), false, 'must not use additive neon glow')

    // Pause hold between wave 1 completion and wave 2 start: fully painted white while waiting.
    for(let elapsed = 856; elapsed <= WAVE2_START_MS - 40; elapsed += 16){
        stepMeteorBurstScene(scene, elapsed, 16)
    }
    assert.equal(scene.wave1Coverage, 1)
    assert.equal(scene.wave2Coverage, 0)
    assert.equal(scene.veilCoverage, 1)

    // Mid wave 2: second barrage carves tracks back out with destination-out.
    for(let elapsed = WAVE2_START_MS; elapsed <= WAVE2_START_MS + 880; elapsed += 16){
        stepMeteorBurstScene(scene, elapsed, 16)
    }
    assert.equal(scene.wave1Coverage, 1)
    assert.ok(scene.wave2Coverage > 0.2 && scene.wave2Coverage < 0.85)
    renderMeteorBurstFrame(mainCtx, scene, { veilCanvas: {}, veilCtx, puffSprite: null })
    assert.equal(veilCtx.compositeModes.has('destination-out'), true, 'wave 2 must carve back to reveal original UI')

    // After wave 2 completes: white paint is completely removed so original UI remains intact.
    stepMeteorBurstScene(scene, TRANSITION_TOTAL_MS, 16)
    assert.equal(scene.wave2Coverage, 1)
    assert.equal(scene.veilCoverage, 0)
    assert.equal(scene.done, true)
})

function openCanvas(t, html){
    const dom = new JSDOM(html)
    const scheduled = new Map()
    let nextRafId = 1
    let now = 100
    const mockCtx = createMockContext()
    const originalPerformance = globalThis.performance

    Object.assign(globalThis, {
        window: dom.window,
        document: dom.window.document,
        Node: dom.window.Node,
        performance: { now: () => now }
    })
    dom.window.requestAnimationFrame = callback => {
        const id = nextRafId
        nextRafId += 1
        scheduled.set(id, callback)
        return id
    }
    dom.window.cancelAnimationFrame = id => {
        scheduled.delete(id)
    }
    dom.window.matchMedia = () => ({ matches: false })
    dom.window.HTMLCanvasElement.prototype.getContext = function getContext(){
        return mockCtx
    }

    t.after(() => {
        dom.window.close()
        globalThis.performance = originalPerformance
        delete globalThis.Node
        delete globalThis.document
        delete globalThis.window
    })

    function advanceFrame(ms){
        now += ms
        for(const [id, draw] of [...scheduled]){
            scheduled.delete(id)
            draw(now)
        }
    }

    function play(ms){
        for(let left = ms; left > 0; left -= 16){
            advanceFrame(Math.min(16, left))
        }
    }

    return { scheduled, mockCtx, advanceFrame, play }
}

function setCanvasSize(transition){
    Object.defineProperty(transition, 'clientWidth', { value: 1312, configurable: true })
    Object.defineProperty(transition, 'clientHeight', { value: 792, configurable: true })
}

test('a launch keeps its buffers across renders, releases them on completion and recreates them on retry', t => {
    const { scheduled, mockCtx, play } = openCanvas(t, '<!doctype html>')
    const transition = buildLaunchTransition()
    document.body.append(transition)
    setCanvasSize(transition)
    const complete = t.mock.fn()

    assert.equal(transition.hidden, true)
    syncLaunchTransition(transition, 1, complete)
    assert.equal(transition.hidden, false)
    assert.equal(transition.dataset.launchTransition, 'active')
    assert.equal(scheduled.size, 1)
    assert.ok(mockCtx.calls.length > 0)
    const canvas = transition.querySelector('canvas')
    const veil = mockCtx.calls.find(([op, image]) => op === 'drawImage' && image.width === canvas.width)[1]
    assert.deepEqual([canvas.width, canvas.height, veil.width, veil.height], [1312, 792, 1312, 792])

    const rafIdBefore = [...scheduled.keys()][0]
    syncLaunchTransition(transition, 1, complete)
    assert.equal(scheduled.size, 1)
    assert.equal([...scheduled.keys()][0], rafIdBefore)

    play(TRANSITION_TOTAL_MS)
    assert.equal(scheduled.size, 0)
    assert.deepEqual([canvas.width, canvas.height, veil.width, veil.height], [0, 0, 0, 0])
    assert.equal(transition.hidden, true)
    assert.deepEqual(complete.mock.calls.map(call => call.arguments), [[1]])
    syncLaunchTransition(transition, 1, complete)
    assert.equal(scheduled.size, 0)

    syncLaunchTransition(transition, 2, complete)
    assert.equal(scheduled.size, 1)
    assert.deepEqual([canvas.width, canvas.height], [1312, 792])
    play(500)
    syncLaunchTransition(transition, 3, complete)
    assert.equal(scheduled.size, 1)
    assert.equal(complete.mock.callCount(), 1)
})

test('a long pause while minimized resumes the reveal where it stopped', t => {
    const { scheduled, advanceFrame, play } = openCanvas(t, '<!doctype html>')
    const transition = buildLaunchTransition()
    document.body.append(transition)
    setCanvasSize(transition)
    const complete = t.mock.fn()

    syncLaunchTransition(transition, 1, complete)
    play(WAVE2_START_MS + 300)
    advanceFrame(60_000)
    assert.equal(transition.hidden, false)
    assert.equal(scheduled.size, 1)
    play(TRANSITION_TOTAL_MS - WAVE2_START_MS - 500)
    assert.equal(transition.hidden, false)
    play(300)
    assert.equal(transition.hidden, true)
    assert.equal(complete.mock.callCount(), 1)
})

test('a failed launch releases the held screen and plays the whole reveal', t => {
    const { scheduled, play } = openCanvas(t, '<!doctype html>')
    const transition = buildLaunchTransition()
    document.body.append(transition)
    setCanvasSize(transition)

    syncLaunchTransition(transition, 1, null, { holdWave2: true })
    play(WAVE2_START_MS + 1000)
    assert.equal(scheduled.size, 0)
    syncLaunchTransition(transition, null)
    syncLaunchTransition(transition, null)
    assert.equal(scheduled.size, 1)
    play(TRANSITION_TOTAL_MS - WAVE2_START_MS - 100)
    assert.equal(transition.hidden, false)
    play(200)
    assert.equal(transition.hidden, true)
    syncLaunchTransition(transition, null)
    assert.equal(scheduled.size, 0)
})

test('syncLaunchTransition respects prefers-reduced-motion without starting canvas loops', t => {
    const { scheduled } = openCanvas(t, '<!doctype html>')
    window.matchMedia = () => ({ matches: true })
    let finishPulse
    t.mock.method(window, 'setTimeout', callback => {
        finishPulse = callback
        return 1
    })
    const transition = buildLaunchTransition()
    document.body.append(transition)

    syncLaunchTransition(transition, 1)
    assert.equal(transition.hidden, false)
    assert.equal(scheduled.size, 0)
    finishPulse()
    assert.equal(transition.hidden, true)
})

test('the launcher awaits listener registration and plays through a fast spawn and view changes', async t => {
    const html = await readFile(new URL('../src/landing.html', import.meta.url), 'utf8')
    const { scheduled, play } = openCanvas(t, html)
    const registered = Promise.withResolvers()
    const launchReply = Promise.withResolvers()
    const callbacks = []
    let launchEvent
    window.__TAURI_INTERNALS__ = {
        transformCallback(callback){
            return callbacks.push(callback) - 1
        },
        async invoke(command, args){
            switch(command){
            case 'get_bootstrap':
                return { serverManifest: { name: 'Test' }, authSummary: { signedIn: true }, preflight: { blockingCount: 0 } }
            case 'get_window_state': return { maximized: false }
            case 'get_minecraft_launch_state': return null
            case 'plugin:event|listen':
                if(args.event === 'launcher:launch-state-changed'){
                    launchEvent = callbacks[args.handler]
                    return registered.promise
                }
                return 1
            case 'launch': return launchReply.promise
            default: assert.fail(`Unexpected Tauri command: ${command}`)
            }
        }
    }
    await import('../src/app/main.js')
    assert.equal(document.getElementById('landing-login-button'), null)
    registered.resolve(2)
    await new Promise(resolve => setImmediate(resolve))

    const transition = document.getElementById('launch-transition')
    const progress = document.getElementById('launch-progress')
    setCanvasSize(transition)
    document.getElementById('landing-login-button').click()
    assert.equal(transition.hidden, false)
    play(479)
    const [frame] = scheduled.keys()
    const pending = { stage: 'game-window-pending', sequence: 1, processId: 42, label: '게임 창을 여는 중', progress: 0.96 }
    launchReply.resolve({ mode: 'launched', processId: 42, launchState: pending })
    await new Promise(resolve => setImmediate(resolve))
    assert.equal(transition.hidden, false)
    assert.equal(progress.hidden, false)
    assert.deepEqual([...scheduled.keys()], [frame])

    document.querySelector('[data-nav-target="developer"]').click()
    assert.equal(document.getElementById('launch-transition'), transition)
    assert.equal(transition.hidden, false)
    launchEvent({ payload: { stage: 'game-window-ready', sequence: 2, processId: 42 } })
    document.querySelector('.back-to-landing-button').click()
    assert.equal(progress.hidden, true)
    assert.equal(progress.textContent, '')
    assert.equal(document.getElementById('landing-login-button').getAttribute('aria-label'), '게임 종료')
    assert.deepEqual([...scheduled.keys()], [frame])

    play(TRANSITION_TOTAL_MS - 479)
    assert.equal(transition.hidden, true)
    assert.equal(scheduled.size, 0)
})

test('syncLaunchTransition holds wave 2 until mod initialization starts and resumes cleanly', t => {
    const { scheduled, play } = openCanvas(t, '<!doctype html>')
    const transition = buildLaunchTransition()
    document.body.append(transition)
    setCanvasSize(transition)
    const complete = t.mock.fn()

    assert.equal(shouldHoldLaunchTransitionWave2({ launchTransitionId: 1, pendingAction: 'launch' }), true)
    assert.equal(shouldHoldLaunchTransitionWave2({
        launchTransitionId: 1,
        pendingAction: null,
        launchProgress: { stage: 'game-window-pending', label: '게임 데이터 초기화 중', progress: 0.96 }
    }), true)
    assert.equal(shouldHoldLaunchTransitionWave2({
        launchTransitionId: 1,
        pendingAction: null,
        launchProgress: { stage: 'game-window-pending', label: '모드 초기화 중', progress: 0.98 }
    }), false)
    assert.equal(shouldHoldLaunchTransitionWave2({
        launchTransitionId: 1,
        pendingAction: null,
        launchProgress: null
    }), false)

    syncLaunchTransition(transition, 1, complete, { holdWave2: true })
    play(WAVE2_START_MS + 1000)
    play(1000)
    assert.equal(transition.hidden, false)
    assert.equal(transition.querySelector('canvas').width, 1312)
    assert.equal(complete.mock.callCount(), 0)
    assert.equal(scheduled.size, 0)

    syncLaunchTransition(transition, 1, complete, { holdWave2: false })
    assert.equal(scheduled.size, 1)
    play(TRANSITION_TOTAL_MS - WAVE2_START_MS + 100)
    assert.equal(transition.hidden, true)
    assert.equal(complete.mock.callCount(), 1)
})
