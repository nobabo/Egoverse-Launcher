import { el } from './dom.js'

export const TRANSITION_TOTAL_MS = 4150
export const WAVE1_STAGGER_MS = 880
export const WAVE2_START_MS = 2100
const WAVE2_STAGGER_MS = 880

const REDUCED_TRANSITION_MS = 360
const SWEEP_ANGLE = (-32 * Math.PI) / 180
const MAX_DPR = 2
const MAX_FRAME_DT_MS = 40
const LANE_COUNT = 34
const ACCENT_PILLAR_COUNT = 18
const MAX_PUFF_DROPLETS = 420

// Pure monochrome tones: matte white pillars with subtle soft neutral edge shading.
export const MONOCHROME_COLORS = Object.freeze({
    ink: '#151515',
    edgeShadow: 'rgba(21, 21, 21, 0.16)',
    pillarTint: '#f4f5f7',
    white: '#ffffff'
})

const controllerState = new WeakMap()
let runSequence = 0
let cachedPuffSprite = null

function clamp(value, min, max){
    return Math.min(max, Math.max(min, value))
}

function easeOutCubic(t){
    return 1 - (1 - t) ** 3
}

function easeInOutCubic(t){
    return t < 0.5
        ? 4 * t ** 3
        : 1 - ((-2 * t + 2) ** 3) / 2
}

function createRng(seed = 1){
    let state = (seed >>> 0) || 1
    return () => {
        state = (state + 0x6d2b79f5) >>> 0
        let t = Math.imul(state ^ (state >>> 15), 1 | state)
        t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t
        return ((t ^ (t >>> 14)) >>> 0) / 4294967296
    }
}

function range(rng, min, max){
    return min + rng() * (max - min)
}

function createSweepGeometry(width, height){
    const dirX = Math.cos(SWEEP_ANGLE)
    const dirY = Math.sin(SWEEP_ANGLE)
    const perpX = -dirY
    const perpY = dirX

    const corners = [
        [0, 0],
        [width, 0],
        [0, height],
        [width, height]
    ]
    let sMin = Infinity
    let sMax = -Infinity
    let vMin = Infinity
    let vMax = -Infinity
    for(const [cx, cy] of corners){
        const s = cx * dirX + cy * dirY
        const v = cx * perpX + cy * perpY
        if(s < sMin){
            sMin = s
        }
        if(s > sMax){
            sMax = s
        }
        if(v < vMin){
            vMin = v
        }
        if(v > vMax){
            vMax = v
        }
    }

    return {
        dirX,
        dirY,
        perpX,
        perpY,
        sMin,
        sMax,
        vMin,
        vMax,
        vSpan: vMax - vMin
    }
}

function shuffleIndices(rng, count){
    const order = Array.from({ length: count }, (_, index) => index)
    for(let i = order.length - 1; i > 0; i -= 1){
        const j = Math.floor(rng() * (i + 1))
        const tmp = order[i]
        order[i] = order[j]
        order[j] = tmp
    }
    return order
}

// Partition the full perpendicular width into contiguous varied-width lanes with overlap so no 1px seams appear.
function createWavePillars(rng, wave, geometry, startOffsetMs, staggerSpanMs){
    const { vMin, vSpan, sMin, sMax } = geometry
    const padV = 24
    const totalV = vSpan + padV * 2
    const weights = Array.from({ length: LANE_COUNT }, () => range(rng, 0.58, 1.68))
    const weightSum = weights.reduce((sum, weight) => sum + weight, 0)
    const launchOrder = shuffleIndices(rng, LANE_COUNT)
    const rankByLane = new Array(LANE_COUNT)
    launchOrder.forEach((laneIndex, rank) => {
        rankByLane[laneIndex] = rank
    })

    const pillars = []
    let cursorV = vMin - padV
    for(let index = 0; index < LANE_COUNT; index += 1){
        const laneWidth = (weights[index] / weightSum) * totalV
        const vCenter = cursorV + laneWidth / 2
        cursorV += laneWidth

        // Slight overlap guarantees full white coverage on wave 1 and clean zero-residue erase on wave 2.
        const drawWidth = laneWidth + 3.5
        const headRadius = drawWidth / 2
        const rank = rankByLane[index]
        const norm = LANE_COUNT > 1 ? rank / (LANE_COUNT - 1) : 0
        // Staggered timing: opening pillars shoot up with visible gaps before the main barrage follows.
        const staggerCurve = 0.36 * (norm ** 0.76) + 0.64 * norm
        const jitter = rank === 0 ? 0 : range(rng, -12, 12)
        const delay = Math.max(startOffsetMs, startOffsetMs + staggerCurve * staggerSpanMs + jitter)
        const duration = range(rng, 680, 900)
        const sStart = sMin - headRadius - 36
        const sEnd = sMax + headRadius + 48

        pillars.push({
            wave,
            laneIndex: index,
            vCenter,
            width: drawWidth,
            headRadius,
            sStart,
            sEnd,
            currentS: sStart,
            prevS: sStart,
            delay,
            duration,
            progress: 0,
            active: false,
            completed: false,
            puffCarry: rng(),
            shadeTint: rng() < 0.45 ? MONOCHROME_COLORS.pillarTint : MONOCHROME_COLORS.white
        })
    }

    pillars.sort((left, right) => left.delay - right.delay)
    return pillars
}

// Slim decorative rounded-head streaks that fly alongside the main pillars for extra kinetic depth.
function createAccentPillars(rng, wave, geometry, startOffsetMs, staggerSpanMs){
    const { vMin, vSpan, sMin, sMax } = geometry
    const accents = []
    for(let index = 0; index < ACCENT_PILLAR_COUNT; index += 1){
        const norm = ACCENT_PILLAR_COUNT > 1 ? index / (ACCENT_PILLAR_COUNT - 1) : 0
        const delay = startOffsetMs + norm * (staggerSpanMs + 90) + range(rng, -10, 20)
        const width = range(rng, 4.5, 11.5)
        const length = range(rng, 110, 260)
        const sStart = sMin - length - 30
        const sEnd = sMax + length + 40
        accents.push({
            wave,
            vCenter: vMin + rng() * vSpan,
            width,
            length,
            sStart,
            sEnd,
            currentS: sStart,
            delay: Math.max(startOffsetMs, delay),
            duration: range(rng, 620, 840),
            progress: 0,
            active: false,
            finished: false
        })
    }
    return accents
}

export function createMeteorBurstScene({
    width = 1312,
    height = 792,
    seed = 1
} = {}){
    const safeWidth = Math.max(1, width)
    const safeHeight = Math.max(1, height)
    const diag = Math.hypot(safeWidth, safeHeight)
    const rng = createRng(seed)
    const geometry = createSweepGeometry(safeWidth, safeHeight)

    const wave1Pillars = createWavePillars(rng, 1, geometry, 0, WAVE1_STAGGER_MS)
    const wave2Pillars = createWavePillars(rng, 2, geometry, WAVE2_START_MS, WAVE2_STAGGER_MS)
    const accents = [
        ...createAccentPillars(rng, 1, geometry, 18, WAVE1_STAGGER_MS),
        ...createAccentPillars(rng, 2, geometry, WAVE2_START_MS + 18, WAVE2_STAGGER_MS)
    ]

    return {
        width: safeWidth,
        height: safeHeight,
        diag,
        geometry,
        rng,
        elapsedMs: 0,
        wave1Coverage: 0,
        wave2Coverage: 0,
        veilCoverage: 0,
        done: false,
        wave1Pillars,
        wave2Pillars,
        accents,
        droplets: []
    }
}

function spawnHeadDroplet(scene, pillar){
    if(scene.droplets.length >= MAX_PUFF_DROPLETS){
        return
    }
    const rng = scene.rng
    const { dirX, dirY, perpX, perpY } = scene.geometry
    const lateral = range(rng, -pillar.headRadius * 0.85, pillar.headRadius * 0.85)
    const back = range(rng, 0, pillar.headRadius * 1.1)
    const s = pillar.currentS - back
    const v = pillar.vCenter + lateral
    const driftV = range(rng, -55, 55)
    const driftS = range(rng, -120, 40)

    scene.droplets.push({
        wave: pillar.wave,
        x: dirX * s + perpX * v,
        y: dirY * s + perpY * v,
        vx: dirX * driftS + perpX * driftV,
        vy: dirY * driftS + perpY * driftV,
        age: 0,
        life: range(rng, 320, 600),
        startRadius: clamp(pillar.headRadius * range(rng, 0.24, 0.48), 4, 14),
        endRadius: clamp(pillar.headRadius * range(rng, 0.45, 0.85), 7, 22)
    })
}

function updatePillarWave(scene, pillars, elapsedMs, dtSec){
    let totalProgress = 0
    for(const pillar of pillars){
        const age = elapsedMs - pillar.delay
        if(age < 0){
            pillar.active = false
            pillar.completed = false
            pillar.progress = 0
            pillar.currentS = pillar.sStart
            pillar.prevS = pillar.sStart
            continue
        }

        const raw = clamp(age / pillar.duration, 0, 1)
        const eased = easeInOutCubic(raw)
        pillar.prevS = pillar.currentS
        pillar.progress = eased
        pillar.currentS = pillar.sStart + (pillar.sEnd - pillar.sStart) * eased
        pillar.active = raw < 1
        pillar.completed = raw >= 1
        totalProgress += eased

        if(dtSec > 0 && pillar.active && pillar.currentS >= scene.geometry.sMin && pillar.currentS <= scene.geometry.sMax){
            pillar.puffCarry += 18 * dtSec
            while(pillar.puffCarry >= 1){
                pillar.puffCarry -= 1
                spawnHeadDroplet(scene, pillar)
            }
        }
    }
    return pillars.length > 0 ? totalProgress / pillars.length : 0
}

export function stepMeteorBurstScene(scene, elapsedMs, dtMs){
    const dtSec = clamp(dtMs, 0, MAX_FRAME_DT_MS) / 1000
    scene.elapsedMs = Math.max(0, elapsedMs)

    scene.wave1Coverage = updatePillarWave(scene, scene.wave1Pillars, elapsedMs, dtSec)
    scene.wave2Coverage = updatePillarWave(scene, scene.wave2Pillars, elapsedMs, dtSec)
    scene.veilCoverage = clamp(scene.wave1Coverage - scene.wave2Coverage, 0, 1)

    for(const accent of scene.accents){
        const age = elapsedMs - accent.delay
        if(age < 0){
            accent.active = false
            accent.finished = false
            continue
        }
        const raw = clamp(age / accent.duration, 0, 1)
        accent.progress = easeInOutCubic(raw)
        accent.currentS = accent.sStart + (accent.sEnd - accent.sStart) * accent.progress
        accent.active = raw < 1
        accent.finished = raw >= 1
    }

    let writeIndex = 0
    for(let readIndex = 0; readIndex < scene.droplets.length; readIndex += 1){
        const drop = scene.droplets[readIndex]
        drop.age += Math.max(0, dtMs)
        if(drop.age >= drop.life){
            continue
        }
        if(dtSec > 0){
            const damping = Math.exp(-3.2 * dtSec)
            drop.vx *= damping
            drop.vy *= damping
            drop.x += drop.vx * dtSec
            drop.y += drop.vy * dtSec
        }
        scene.droplets[writeIndex] = drop
        writeIndex += 1
    }
    scene.droplets.length = writeIndex

    scene.done = elapsedMs >= TRANSITION_TOTAL_MS
    return scene
}

function getPuffSprite(){
    if(cachedPuffSprite != null){
        return cachedPuffSprite
    }
    const size = 64
    const canvas = document.createElement('canvas')
    canvas.width = size
    canvas.height = size
    const ctx = canvas.getContext('2d')
    if(ctx == null){
        return null
    }
    const half = size / 2

    // Soft monochrome contour shadow + matte white puff body.
    const shadow = ctx.createRadialGradient(half + 1, half + 1.5, half * 0.25, half + 1, half + 1.5, half * 0.96)
    shadow.addColorStop(0, 'rgba(21, 21, 21, 0.16)')
    shadow.addColorStop(0.72, 'rgba(21, 21, 21, 0.08)')
    shadow.addColorStop(1, 'rgba(21, 21, 21, 0)')
    ctx.fillStyle = shadow
    ctx.fillRect(0, 0, size, size)

    const body = ctx.createRadialGradient(half - 1.5, half - 1.5, 0, half, half, half * 0.84)
    body.addColorStop(0, 'rgba(255, 255, 255, 0.99)')
    body.addColorStop(0.58, 'rgba(252, 252, 253, 0.94)')
    body.addColorStop(0.84, 'rgba(236, 238, 242, 0.55)')
    body.addColorStop(1, 'rgba(255, 255, 255, 0)')
    ctx.fillStyle = body
    ctx.fillRect(0, 0, size, size)

    cachedPuffSprite = canvas
    return cachedPuffSprite
}

function strokePillarSegment(ctx, geometry, vCenter, sFrom, sTo, width, style){
    if(sTo <= sFrom){
        return
    }
    const { dirX, dirY, perpX, perpY } = geometry
    const x1 = dirX * sFrom + perpX * vCenter
    const y1 = dirY * sFrom + perpY * vCenter
    const x2 = dirX * sTo + perpX * vCenter
    const y2 = dirY * sTo + perpY * vCenter

    ctx.strokeStyle = style
    ctx.lineWidth = width
    ctx.lineCap = 'round'
    ctx.beginPath()
    ctx.moveTo(x1, y1)
    ctx.lineTo(x2, y2)
    ctx.stroke()
}

function drawVeilLayer(veilCtx, scene){
    veilCtx.clearRect(0, 0, scene.width, scene.height)
    if(scene.wave1Coverage <= 0.0001 || scene.wave2Coverage >= 0.9999){
        return
    }

    const { geometry } = scene

    // 1st barrage: paint straight white pillars with rounded circular heads along each lane.
    veilCtx.save()
    veilCtx.globalCompositeOperation = 'source-over'

    // Soft neutral edge shadow behind active rising wave 1 pillars so they read clearly over white UI.
    for(const pillar of scene.wave1Pillars){
        if(!pillar.active){
            continue
        }
        strokePillarSegment(
            veilCtx,
            geometry,
            pillar.vCenter,
            pillar.sStart,
            pillar.currentS,
            pillar.width + 6,
            MONOCHROME_COLORS.edgeShadow
        )
    }

    // Solid white painted tracks left behind by every wave 1 pillar.
    for(const pillar of scene.wave1Pillars){
        if(!pillar.active && !pillar.completed){
            continue
        }
        strokePillarSegment(
            veilCtx,
            geometry,
            pillar.vCenter,
            pillar.sStart,
            pillar.currentS,
            pillar.width,
            pillar.completed ? MONOCHROME_COLORS.white : pillar.shadeTint
        )
    }

    // 2nd barrage: carve straight rounded-head tracks back out to reveal the original launcher menu.
    veilCtx.globalCompositeOperation = 'destination-out'
    for(const pillar of scene.wave2Pillars){
        if(!pillar.active && !pillar.completed){
            continue
        }
        strokePillarSegment(
            veilCtx,
            geometry,
            pillar.vCenter,
            pillar.sStart,
            pillar.currentS,
            pillar.width + 2,
            '#000000'
        )
    }
    veilCtx.restore()
}

function drawRoundedPillarHeads(ctx, scene){
    const { dirX, dirY, perpX, perpY } = scene.geometry
    ctx.save()
    ctx.globalCompositeOperation = 'source-over'

    // Wave 1 pillars already render as seamless rounded-cap white columns in the veil layer.
    // For Wave 2, draw a single seamless rounded white head + fading collar with no border between head and body.
    for(const pillar of scene.wave2Pillars){
        if(!pillar.active){
            continue
        }
        const x = dirX * pillar.currentS + perpX * pillar.vCenter
        const y = dirY * pillar.currentS + perpY * pillar.vCenter
        if(x < -80 || x > scene.width + 80 || y < -80 || y > scene.height + 80){
            continue
        }

        const tailS = Math.max(pillar.sStart, pillar.currentS - pillar.headRadius * 2.4)
        const tx = dirX * tailS + perpX * pillar.vCenter
        const ty = dirY * tailS + perpY * pillar.vCenter
        const grad = ctx.createLinearGradient(tx, ty, x, y)
        grad.addColorStop(0, 'rgba(255, 255, 255, 0)')
        grad.addColorStop(0.5, 'rgba(250, 251, 252, 0.62)')
        grad.addColorStop(1, 'rgba(255, 255, 255, 0.98)')
        ctx.strokeStyle = grad
        ctx.lineWidth = pillar.width
        ctx.lineCap = 'round'
        ctx.beginPath()
        ctx.moveTo(tx, ty)
        ctx.lineTo(x, y)
        ctx.stroke()
    }

    ctx.restore()
}

function drawAccentPillars(ctx, scene){
    const { dirX, dirY, perpX, perpY } = scene.geometry
    ctx.save()
    ctx.globalCompositeOperation = 'source-over'

    for(const accent of scene.accents){
        if(!accent.active){
            continue
        }
        const headX = dirX * accent.currentS + perpX * accent.vCenter
        const headY = dirY * accent.currentS + perpY * accent.vCenter
        const tailS = accent.currentS - accent.length
        const tailX = dirX * tailS + perpX * accent.vCenter
        const tailY = dirY * tailS + perpY * accent.vCenter

        const edgeAlpha = Math.sin(accent.progress * Math.PI)
        if(edgeAlpha <= 0.02){
            continue
        }

        // Subtle dark outline behind slim white accent pillar.
        ctx.globalAlpha = edgeAlpha * 0.16
        ctx.strokeStyle = MONOCHROME_COLORS.ink
        ctx.lineWidth = accent.width + 3
        ctx.lineCap = 'round'
        ctx.beginPath()
        ctx.moveTo(tailX, tailY)
        ctx.lineTo(headX, headY)
        ctx.stroke()

        // Matte white rounded-head slim column.
        const grad = ctx.createLinearGradient(tailX, tailY, headX, headY)
        grad.addColorStop(0, 'rgba(255, 255, 255, 0)')
        grad.addColorStop(0.45, 'rgba(255, 255, 255, 0.72)')
        grad.addColorStop(1, 'rgba(255, 255, 255, 0.98)')
        ctx.globalAlpha = edgeAlpha * 0.94
        ctx.strokeStyle = grad
        ctx.lineWidth = accent.width
        ctx.beginPath()
        ctx.moveTo(tailX, tailY)
        ctx.lineTo(headX, headY)
        ctx.stroke()
    }

    ctx.restore()
}

function drawHeadDroplets(ctx, scene, puffSprite){
    if(scene.droplets.length === 0){
        return
    }
    ctx.save()
    ctx.globalCompositeOperation = 'source-over'

    for(const drop of scene.droplets){
        const progress = drop.age / drop.life
        const alpha = clamp(progress * 5, 0, 1) * (1 - easeOutCubic(progress)) * 0.86
        if(alpha <= 0.01){
            continue
        }
        const radius = drop.startRadius + (drop.endRadius - drop.startRadius) * easeOutCubic(progress)
        ctx.globalAlpha = alpha
        if(puffSprite != null){
            ctx.drawImage(puffSprite, drop.x - radius, drop.y - radius, radius * 2, radius * 2)
        } else {
            ctx.fillStyle = MONOCHROME_COLORS.white
            ctx.beginPath()
            ctx.arc(drop.x, drop.y, radius * 0.72, 0, Math.PI * 2)
            ctx.fill()
        }
    }

    ctx.restore()
}

export function renderMeteorBurstFrame(ctx, scene, { veilCanvas = null, veilCtx = null, puffSprite = getPuffSprite() } = {}){
    ctx.clearRect(0, 0, scene.width, scene.height)

    if(veilCanvas != null && veilCtx != null){
        drawVeilLayer(veilCtx, scene)
        ctx.drawImage(veilCanvas, 0, 0, scene.width, scene.height)
    } else {
        drawVeilLayer(ctx, scene)
    }

    drawAccentPillars(ctx, scene)
    drawHeadDroplets(ctx, scene, puffSprite)
    drawRoundedPillarHeads(ctx, scene)
}

function prefersReducedMotion(){
    return typeof window !== 'undefined'
        && typeof window.matchMedia === 'function'
        && window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

function stopTransitionLoop(container){
    const controller = controllerState.get(container)
    if(controller != null){
        if(controller.rafId != null){
            window.cancelAnimationFrame?.(controller.rafId)
        }
        window.clearTimeout(controller.reducedMotionTimer)
        // Drop both full-size buffers on completion or replacement, never during a held frame.
        for(const canvas of controller.canvases){
            canvas.width = 0
            canvas.height = 0
        }
        controller.canvases = []
        controller.rafId = null
        controller.reducedMotionTimer = null
        controller.resume = null
    }
    container.hidden = true
    container.dataset.launchTransition = 'idle'
}

function syncCanvasResolution(canvas, width, height){
    const dpr = clamp(typeof window !== 'undefined' ? (window.devicePixelRatio || 1) : 1, 1, MAX_DPR)
    const pixelWidth = Math.max(1, Math.round(width * dpr))
    const pixelHeight = Math.max(1, Math.round(height * dpr))
    if(canvas.width !== pixelWidth || canvas.height !== pixelHeight){
        canvas.width = pixelWidth
        canvas.height = pixelHeight
    }
    return dpr
}

function startTransitionLoop(container, controller, finish){
    if(prefersReducedMotion()){
        const scheduleReducedFinish = () => {
            if(controller.holdWave2){
                controller.resume = scheduleReducedFinish
                return
            }
            controller.resume = null
            controller.reducedMotionTimer = window.setTimeout(finish, REDUCED_TRANSITION_MS)
        }
        scheduleReducedFinish()
        return
    }

    const canvas = container.querySelector('.launch-transition__canvas')
    const width = container.clientWidth
    const height = container.clientHeight
    if(
        canvas == null
        || width <= 0
        || height <= 0
        || typeof window === 'undefined'
        || typeof window.requestAnimationFrame !== 'function'
    ){
        finish()
        return
    }

    const ctx = canvas.getContext?.('2d')
    if(ctx == null){
        finish()
        return
    }

    const veilCanvas = document.createElement('canvas')
    const veilCtx = veilCanvas.getContext?.('2d') ?? null

    runSequence += 1
    const seed = ((Date.now() & 0xffff) ^ Math.imul(runSequence, 0x9e3779b1)) >>> 0
    const scene = createMeteorBurstScene({ width, height, seed })
    const puffSprite = getPuffSprite()
    const clockNow = () => (typeof performance !== 'undefined' ? performance.now() : Date.now())
    const now = clockNow()
    let timelineMs = 0
    let lastTime = now
    controller.canvases = [canvas, veilCanvas]

    const drawAt = (frameNow, isInitial = false) => {
        controller.rafId = null
        if(!container.isConnected){
            finish()
            return
        }

        const currentWidth = container.clientWidth || scene.width
        const currentHeight = container.clientHeight || scene.height
        const dpr = syncCanvasResolution(canvas, currentWidth, currentHeight)
        if(veilCtx != null){
            syncCanvasResolution(veilCanvas, currentWidth, currentHeight)
            veilCtx.setTransform(dpr, 0, 0, dpr, 0, 0)
            if(currentWidth !== scene.width || currentHeight !== scene.height){
                veilCtx.scale(currentWidth / scene.width, currentHeight / scene.height)
            }
        }

        // Frames stop while the launcher is minimized behind the game. Continue from there instead of skipping ahead.
        const frameDtMs = isInitial ? 16 : clamp(frameNow - lastTime, 0, MAX_FRAME_DT_MS)
        lastTime = frameNow
        const nextTimelineMs = timelineMs + frameDtMs
        const holdingWave2 = controller.holdWave2 && nextTimelineMs >= WAVE2_START_MS
        timelineMs = holdingWave2 ? WAVE2_START_MS - 1 : nextTimelineMs

        stepMeteorBurstScene(scene, timelineMs, frameDtMs)

        ctx.save()
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
        if(currentWidth !== scene.width || currentHeight !== scene.height){
            ctx.scale(currentWidth / scene.width, currentHeight / scene.height)
        }
        renderMeteorBurstFrame(ctx, scene, {
            veilCanvas: veilCtx != null ? veilCanvas : null,
            veilCtx,
            puffSprite
        })
        ctx.restore()

        if(scene.done){
            finish()
            return
        }

        if(holdingWave2 && scene.wave1Coverage >= 0.9999 && scene.droplets.length === 0){
            controller.resume = () => {
                lastTime = clockNow()
                controller.rafId = window.requestAnimationFrame(nextNow => drawAt(nextNow, false))
            }
            return
        }

        controller.rafId = window.requestAnimationFrame(nextNow => drawAt(nextNow, false))
    }

    drawAt(now, true)
}

export function shouldHoldLaunchTransitionWave2(state){
    if(state?.launchTransitionId == null){
        return false
    }
    if(state.pendingAction === 'launch'){
        return true
    }
    const progress = state.launchProgress
    if(progress?.stage !== 'game-window-pending'){
        return false
    }
    if(progress.label === '모드 초기화 중'){
        return false
    }
    return typeof progress.progress !== 'number' || progress.progress < 0.98
}

export function syncLaunchTransition(container, transitionId, onComplete, { holdWave2 = false } = {}){
    const existing = controllerState.get(container)
    // A cleared ID (failed or ended launch) still reveals the original screen through wave 2.
    if(transitionId == null || existing?.transitionId === transitionId){
        if(existing != null){
            existing.holdWave2 = transitionId != null && holdWave2
            if(!existing.holdWave2 && typeof existing.resume === 'function'){
                const resume = existing.resume
                existing.resume = null
                resume()
            }
        }
        return
    }

    stopTransitionLoop(container)

    const controller = {
        transitionId,
        holdWave2,
        rafId: null,
        reducedMotionTimer: null,
        canvases: [],
        resume: null
    }
    controllerState.set(container, controller)
    container.hidden = false
    container.dataset.launchTransition = 'active'
    startTransitionLoop(container, controller, () => {
        stopTransitionLoop(container)
        onComplete?.(transitionId)
    })
}

export function buildLaunchTransition(){
    return el('div', {
        className: 'launch-transition',
        attrs: { id: 'launch-transition', 'aria-hidden': 'true' },
        dataset: { launchTransition: 'idle' },
        props: { hidden: true }
    },
        el('canvas', { className: 'launch-transition__canvas' }),
        el('div', { className: 'launch-transition__reduced-pulse' })
    )
}
