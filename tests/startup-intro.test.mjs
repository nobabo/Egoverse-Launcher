import assert from 'node:assert/strict'
import fs from 'node:fs'
import vm from 'node:vm'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'

const SOURCE = fs.readFileSync(new URL('../src/app/startup-intro.js', import.meta.url), 'utf8')
const STORAGE_KEY = 'egoverse.startup-intro.last-boot-session'

async function bootIntro(t, { reducedMotion = false, bootSession = 'windows-boot-1', seenSession = null, broken = false } = {}){
    const dom = new JSDOM('<!doctype html><body><div class="page-shell"></div></body>', {
        url: 'http://localhost/landing.html',
        runScripts: 'outside-only'
    })
    t.after(() => dom.window.close())
    const { window } = dom
    const timers = []
    const frames = []
    const shows = { started: 0, stopped: 0, still: null }
    Object.defineProperty(window, 'performance', { value: { now: () => 0 } })
    window.matchMedia = () => ({ matches: reducedMotion })
    window.setTimeout = (callback, delay) => timers.push({ callback, delay })
    window.requestAnimationFrame = callback => frames.push(callback)
    window.__EGOVERSE_STARTUP__ = { bootSessionId: bootSession }
    // jsdom does not reflect the inert attribute.
    const shell = window.document.querySelector('.page-shell')
    shell.inert = true
    if(seenSession != null){
        window.localStorage.setItem(STORAGE_KEY, seenSession)
    }
    window.egoverseStartupScene = {
        playScene(stage, startedAt, { still }){
            if(broken){
                throw new Error('no canvas')
            }
            shows.started += 1
            shows.still = still
            return () => {
                shows.stopped += 1
            }
        }
    }
    new vm.Script(SOURCE).runInContext(dom.getInternalVMContext())
    if(window.document.readyState === 'loading'){
        await new Promise(resolve => window.document.addEventListener('DOMContentLoaded', resolve, { once: true }))
    }
    const settle = () => new Promise(resolve => setImmediate(resolve))
    return { shows, frames, settle, api: window.egoverseStartupIntro, classes: window.document.documentElement.classList, shell, timers, window }
}

test('the drawing starts at the top left, ends at the bottom right, and finishes before the exit', () => {
    const context = vm.createContext({ window: {} })
    vm.runInContext(fs.readFileSync(new URL('../src/app/startup-scene.js', import.meta.url), 'utf8'), context)
    const strokes = context.window.egoverseStartupScene.buildDrawing()
    assert.ok(strokes.every(({ path, duration }) => path.length > 1 && duration > 0 && path.flat().every(Number.isFinite)))
    const byStart = strokes.toSorted((a, b) => a.start - b.start)
    const [firstX, firstY] = byStart[0].path[0]
    const [lastX, lastY] = byStart.at(-1).path[0]
    assert.ok(firstX < lastX && firstY < lastY)
    const visible = Number(/MIN_VISIBLE_MS = (\d+)/.exec(SOURCE)[1])
    assert.ok(Math.max(...strokes.map(({ start, duration }) => start + duration)) < visible - 300)
})

test('a computer without a record plays the opening once and unlocks the menu before the sheet is gone', async t => {
    const { api, classes, frames, settle, shell, shows, timers, window } = await bootIntro(t)
    assert.equal(window.localStorage.getItem(STORAGE_KEY), null)
    assert.deepEqual([...classes], ['startup-intro-active'])
    frames[0]()
    const revealed = api.revealMain()
    await settle()
    timers[0].callback()
    const [, input, exit] = timers
    assert.deepEqual([...classes], ['startup-intro-active', 'startup-intro-leaving'])
    assert.equal(shell.inert, true)
    assert.ok(input.delay < exit.delay)
    input.callback()
    assert.equal(shell.inert, false)
    exit.callback()
    await revealed
    assert.deepEqual([...classes], ['startup-intro-skipped'])
    assert.deepEqual(shows, { started: 1, stopped: 1, still: false })
    assert.equal(window.localStorage.getItem(STORAGE_KEY), 'windows-boot-1')
})

test('an opening waits for a visible window before it counts as seen', async t => {
    const { api, frames, settle, shows, timers, window } = await bootIntro(t)
    void api.revealMain()
    await settle()
    assert.equal(timers.length, 0)
    assert.equal(shows.started, 0)
    assert.equal(window.localStorage.getItem(STORAGE_KEY), null)
    frames[0]()
    await settle()
    assert.equal(shows.started, 1)
    assert.equal(timers.length, 1)
})

test('a drawing that fails still opens the menu', async t => {
    const { api, frames, settle, shell, timers } = await bootIntro(t, { broken: true })
    const revealed = api.revealMain()
    assert.throws(() => frames[0](), /no canvas/)
    await settle()
    timers[0].callback()
    timers.at(-1).callback()
    await revealed
    assert.equal(shell.inert, false)
})

test('reduced motion shows the finished drawing for a shorter time', async t => {
    const delays = []
    for(const reducedMotion of [false, true]){
        const { api, frames, settle, shows, timers } = await bootIntro(t, { reducedMotion })
        frames[0]()
        void api.revealMain()
        await settle()
        assert.equal(shows.still, reducedMotion)
        delays.push(timers[0].delay)
    }
    assert.ok(delays[1] < delays[0])
})

test('an opening already seen since Windows started stays hidden, and returns after a restart', async t => {
    const { api, classes, frames, shell, timers } = await bootIntro(t, { seenSession: 'windows-boot-1' })
    assert.deepEqual([...classes], ['startup-intro-skipped'])
    await api.revealMain()
    assert.equal(shell.inert, false)
    assert.equal(timers.length + frames.length, 0)

    const restarted = await bootIntro(t, { bootSession: 'windows-boot-2', seenSession: 'windows-boot-1' })
    assert.deepEqual([...restarted.classes], ['startup-intro-active'])
})
