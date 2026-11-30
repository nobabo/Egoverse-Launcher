import assert from 'node:assert/strict'
import fs from 'node:fs'
import path from 'node:path'
import vm from 'node:vm'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'

const STARTUP_INTRO_SOURCE = fs.readFileSync(
    path.resolve('src/app/startup-intro.js'),
    'utf8'
)

function createMockContext(){
    const calls = []
    const gradient = { addColorStop(){} }
    return {
        calls,
        globalAlpha: 1,
        fillStyle: '#000',
        strokeStyle: '#000',
        lineWidth: 1,
        save(){},
        restore(){},
        translate(){},
        rotate(){},
        scale(){},
        setTransform(){},
        setLineDash(){},
        clip(){},
        clearRect(...args){
            calls.push(['clearRect', ...args])
        },
        fillRect(...args){
            calls.push(['fillRect', ...args])
        },
        strokeRect(...args){
            calls.push(['strokeRect', ...args])
        },
        drawImage(...args){
            calls.push(['drawImage', ...args])
        },
        fillText(...args){
            calls.push(['fillText', ...args])
        },
        measureText(text){
            return { width: String(text).length * 14 }
        },
        rect(){},
        beginPath(){},
        closePath(){},
        moveTo(){},
        lineTo(){},
        arc(){},
        fill(){
            calls.push(['fill'])
        },
        stroke(){
            calls.push(['stroke'])
        },
        createLinearGradient(){
            return gradient
        },
        createRadialGradient(){
            return gradient
        }
    }
}

async function bootStartupIntro(t, { reducedMotion = false, url = 'http://localhost/landing.html' } = {}){
    const dom = new JSDOM(`<!doctype html><html><head></head><body>
        <section class="startup-intro" id="startup-intro">
            <div class="startup-intro__scan"></div>
            <canvas class="startup-intro__blocks" id="startup-intro-blocks"></canvas>
            <div class="startup-intro__emblem">
                <img class="startup-intro__symbol" width="480" height="480" />
                <span class="startup-intro__name">EGOVERSE</span>
            </div>
        </section>
        <div class="page-shell" inert></div>
    </body></html>`, { url, runScripts: 'outside-only' })

    let now = 0
    let nextRafId = 1
    const rafQueue = new Map()
    const mockCtx = createMockContext()

    Object.defineProperty(dom.window, 'performance', {
        value: { now: () => now },
        configurable: true
    })
    dom.window.matchMedia = () => ({ matches: reducedMotion })
    dom.window.requestAnimationFrame = callback => {
        const id = nextRafId
        nextRafId += 1
        rafQueue.set(id, callback)
        return id
    }
    dom.window.cancelAnimationFrame = id => {
        rafQueue.delete(id)
    }
    dom.window.HTMLCanvasElement.prototype.getContext = function getContext(){
        return mockCtx
    }

    const intro = dom.window.document.getElementById('startup-intro')
    const symbol = dom.window.document.querySelector('.startup-intro__symbol')
    Object.defineProperty(intro, 'clientWidth', { value: 1380, configurable: true })
    Object.defineProperty(intro, 'clientHeight', { value: 860, configurable: true })
    intro.getBoundingClientRect = () => ({ left: 0, top: 0, width: 1380, height: 860 })
    symbol.getBoundingClientRect = () => ({ left: 480, top: 220, width: 420, height: 420 })

    new vm.Script(STARTUP_INTRO_SOURCE).runInContext(dom.getInternalVMContext())
    if(dom.window.document.readyState === 'loading'){
        await new Promise(resolve => dom.window.document.addEventListener('DOMContentLoaded', resolve, { once: true }))
    }

    t.after(() => {
        dom.window.close()
    })

    return {
        dom,
        root: dom.window.document.documentElement,
        api: dom.window.egoverseStartupIntro,
        rafQueue,
        mockCtx,
        advanceFrame(targetMs){
            now = targetMs
            const entries = [...rafQueue.entries()]
            rafQueue.clear()
            for(const [, callback] of entries){
                callback(now)
            }
        }
    }
}

test('startup intro block plan builds the 16x16 emblem with slow opening drops then rapid cascade', async t => {
    const { api } = await bootStartupIntro(t)
    const plan = api.createBlockPlan()

    assert.equal(plan.gridSize, 16)
    assert.equal(plan.blocks.length, 256)

    const cellMap = new Map()
    for(const block of plan.blocks){
        const key = `${block.col},${block.row}`
        assert.equal(cellMap.has(key), false, `duplicate cell ${key}`)
        cellMap.set(key, block)
    }

    // Verify facial features align with egoverse-emblem.svg (16x16 coordinates).
    const eyes = plan.blocks.filter(b => b.kind === 'eye-top' || b.kind === 'eye-bottom')
    const mouth = plan.blocks.filter(b => b.kind === 'mouth' || b.kind === 'mouth-notch')
    const cheeks = plan.blocks.filter(b => b.kind === 'cheek')
    assert.equal(eyes.length, 32)
    assert.equal(mouth.length, 24)
    assert.equal(cheeks.length, 14)

    // Verify bottom-up stacking per column: upper blocks never land before lower blocks.
    for(let col = 0; col < 16; col += 1){
        for(let row = 0; row < 15; row += 1){
            const upper = cellMap.get(`${col},${row}`)
            const lower = cellMap.get(`${col},${row + 1}`)
            assert.ok(upper.landAt > lower.landAt, `cell (${col},${row}) landed before (${col},${row + 1})`)
        }
    }

    // Verify pacing: opening drops land slowly one-by-one, then cascade pours rapidly.
    const opening = plan.blocks.filter(b => b.phase === 'opening')
    const cascade = plan.blocks.filter(b => b.phase === 'cascade')
    assert.ok(opening.length >= 6)
    assert.ok(cascade.length >= 200)
    assert.ok(opening[1].landAt - opening[0].landAt >= 180, 'opening blocks should fall slowly one by one')
    const cascadeSpan = cascade[cascade.length - 1].landAt - cascade[0].landAt
    const avgCascadeGap = cascadeSpan / cascade.length
    assert.ok(avgCascadeGap <= 4, `expected rapid cascade gap <= 4ms, got ${avgCascadeGap}`)
})

test('startup intro transitions from building to assembled emblem and stops rAF cleanly', async t => {
    const { root, api, rafQueue, mockCtx, advanceFrame } = await bootStartupIntro(t)
    const plan = api.createBlockPlan()

    assert.equal(root.classList.contains('startup-intro-building'), true)
    assert.equal(root.classList.contains('startup-intro-assembled'), false)
    assert.equal(rafQueue.size, 1)

    // Mid-drop frame paints blocks without prematurely assembling.
    advanceFrame(500)
    assert.ok(mockCtx.calls.some(([name]) => name === 'fillRect'))
    assert.equal(root.classList.contains('startup-intro-building'), true)
    assert.equal(root.classList.contains('startup-intro-assembled'), false)
    assert.equal(rafQueue.size, 1)

    // Assembly moment reveals the emblem SVG and stops building state.
    advanceFrame(plan.assembleAt + 10)
    assert.equal(root.classList.contains('startup-intro-building'), false)
    assert.equal(root.classList.contains('startup-intro-assembled'), true)

    // After morph & completion sheen, rAF terminates cleanly.
    advanceFrame(plan.doneAt + 20)
    assert.equal(rafQueue.size, 0)
})

test('startup intro respects prefers-reduced-motion without hiding emblem or starting canvas loop', async t => {
    const { root, rafQueue } = await bootStartupIntro(t, { reducedMotion: true })

    assert.equal(root.classList.contains('startup-intro-building'), false)
    assert.equal(rafQueue.size, 0)
})

test('startup intro shatter plan builds fracture cracks, glass shards, and splinters', async t => {
    const { api } = await bootStartupIntro(t)
    const shatter = api.createShatterPlan(1380, 860, 690, 410)

    assert.ok(shatter.cracks.length >= 90, `expected radial/ring cracks, got ${shatter.cracks.length}`)
    assert.ok(shatter.shards.length >= 70, `expected polygonal glass shards, got ${shatter.shards.length}`)
    assert.ok(shatter.splinters.length >= 40, `expected fine glass splinters, got ${shatter.splinters.length}`)

    for(const shard of shatter.shards){
        assert.ok(shard.points.length >= 3, 'every shard must be a valid polygon')
        assert.ok(shard.gravity > 0, 'shards must fall under gravity')
        assert.ok(shard.delay >= 0, 'shard release delay must be non-negative')
    }
})

test('startup intro exit plays crack then shatter phase before revealing main shell', async t => {
    const { dom, root, api, rafQueue, mockCtx, advanceFrame } = await bootStartupIntro(t)
    const scheduledTimeouts = []
    let nextTimerId = 1
    dom.window.setTimeout = (fn, delay) => {
        const id = nextTimerId
        nextTimerId += 1
        scheduledTimeouts.push({ id, fn, delay, cleared: false })
        return id
    }
    dom.window.clearTimeout = id => {
        const entry = scheduledTimeouts.find(item => item.id === id)
        if(entry){
            entry.cleared = true
        }
    }

    const revealPromise = api.revealMain()
    assert.equal(scheduledTimeouts.length, 1)

    // Trigger leaving phase (starts glass shatter rAF loop).
    scheduledTimeouts[0].fn()
    assert.equal(root.classList.contains('startup-intro-leaving'), true)
    assert.equal(root.classList.contains('startup-intro-shattering'), false)
    assert.equal(rafQueue.size, 1)

    // Early frame draws spreading glass cracks without hiding DOM backdrop yet.
    mockCtx.calls.length = 0
    advanceFrame(90)
    assert.ok(mockCtx.calls.some(([name]) => name === 'stroke'))
    assert.equal(root.classList.contains('startup-intro-shattering'), false)

    // Past crack duration, DOM hides so transparent gaps behind falling shards reveal main UI.
    mockCtx.calls.length = 0
    advanceFrame(320)
    assert.equal(root.classList.contains('startup-intro-shattering'), true)
    assert.ok(mockCtx.calls.some(([name]) => name === 'drawImage' || name === 'fillRect'))

    // Exit timer finishes reveal and unlocks main shell.
    assert.equal(scheduledTimeouts.length, 2)
    scheduledTimeouts[1].fn()
    await revealPromise

    assert.equal(root.classList.contains('startup-intro-skipped'), true)
    assert.equal(root.classList.contains('startup-intro-shattering'), false)
    assert.equal(root.classList.contains('startup-intro-leaving'), false)
    assert.equal(dom.window.document.querySelector('.page-shell').inert, false)
})
