(() => {
    const STARTUP_INTRO_STORAGE_KEY = 'egoverse.startup-intro.last-boot-session'
    const STARTUP_INTRO_MIN_VISIBLE_MS = 3050
    const STARTUP_INTRO_EXIT_MS = 1280
    const SHATTER_CRACK_MS = 210
    const SHATTER_RAY_COUNT = 14
    const SHATTER_RING_FRACTIONS = [0.11, 0.25, 0.48, 0.78, 1.18]
    const FALLBACK_BOOT_SESSION_ID = 'legacy-session'

    // Exact 16x16 facial grid inside src/assets/egoverse-emblem.svg (viewBox 480x480, translate(22 24) scale(.93)).
    const SVG_VIEWBOX = 480
    const SVG_SCALE = 0.93
    const GRID_SIZE = 16
    const GRID_OFFSET_X = 22 + 96 * SVG_SCALE
    const GRID_OFFSET_Y = 24 + 88 * SVG_SCALE
    const GRID_CELL_SVG = 18 * SVG_SCALE
    const GRID_SPAN_SVG = 288 * SVG_SCALE
    const DIAL_CENTER_X = 22 + 240 * SVG_SCALE
    const DIAL_CENTER_Y = 24 + 240 * SVG_SCALE
    const DIAL_RADIUS = 160 * SVG_SCALE

    const MAX_DPR = 2
    const MAX_DUST_PARTICLES = 240
    const MORPH_DURATION_MS = 420
    const ANIMATION_END_PAD_MS = 500

    // Slow opening drops: one by one with wide intervals before accelerating into the cascade.
    const OPENING_DROPS = [
        { col: 7, row: 15, landAt: 340 },
        { col: 11, row: 15, landAt: 560 },
        { col: 3, row: 15, landAt: 750 },
        { col: 8, row: 15, landAt: 900 },
        { col: 14, row: 15, landAt: 1020 },
        { col: 1, row: 15, landAt: 1115 },
        { col: 7, row: 14, landAt: 1190 },
        { col: 5, row: 15, landAt: 1250 }
    ]

    const RAMP_INTERVALS_MS = [48, 42, 36, 30, 26, 22, 19, 16, 14, 12, 10, 9, 8, 7, 6, 5, 5, 4]
    const CASCADE_SPAN_MS = 455
    const KEYSTONE_COL = 8
    const KEYSTONE_ROW = 0

    const root = document.documentElement
    const startedAt = performance.now()
    const query = new URLSearchParams(window.location.search)
    const forcePreview = query.get('intro') === 'preview'
    const reducedMotion = window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches ?? false
    const startupContext = window.__EGOVERSE_STARTUP__ ?? {}
    const bootSessionId = typeof startupContext.bootSessionId === 'string' && startupContext.bootSessionId.length > 0
        ? startupContext.bootSessionId
        : FALLBACK_BOOT_SESSION_ID

    function hasSeenStartupIntro(){
        try {
            return window.localStorage.getItem(STARTUP_INTRO_STORAGE_KEY) === bootSessionId
        } catch {
            return false
        }
    }

    const shouldPlay = forcePreview || !hasSeenStartupIntro()
    root.classList.add('startup-intro-active')
    if(shouldPlay && !reducedMotion){
        root.classList.add('startup-intro-building')
    }

    let revealPromise = null
    let revealTimer = null
    let exitTimer = null
    let animationFrameId = null
    let animationCycleId = 0
    let activeCycleStartedAt = startedAt
    let cachedWallpaperUrl = null
    let cachedWallpaperImage = null

    function clamp(value, min, max){
        return Math.min(max, Math.max(min, value))
    }

    function easeOutCubic(t){
        return 1 - (1 - t) ** 3
    }

    function easeOutQuart(t){
        return 1 - (1 - t) ** 4
    }

    function hashUnit(a, b, salt = 0){
        let h = Math.imul(a + 1, 0x9e3779b1) ^ Math.imul(b + 1, 0x85ebca77) ^ Math.imul(salt + 1, 0xc2b2ae3d)
        h = Math.imul(h ^ (h >>> 15), 0x2c1b3c6d)
        h = Math.imul(h ^ (h >>> 12), 0x297a2d39)
        return ((h ^ (h >>> 15)) >>> 0) / 4294967296
    }

    function classifyLogoCell(col, row){
        const inLeftEye = col >= 2 && col <= 5 && row >= 3 && row <= 6
        const inRightEye = col >= 10 && col <= 13 && row >= 3 && row <= 6
        if(inLeftEye || inRightEye){
            return row <= 4 ? 'eye-top' : 'eye-bottom'
        }
        if(col >= 6 && col <= 9 && row >= 9 && row <= 14){
            if(col >= 8 && row >= 13){
                return 'mouth-notch'
            }
            return 'mouth'
        }
        const inLeftCheek = (col === 1 && row === 6) || (col >= 1 && col <= 3 && (row === 7 || row === 8))
        const inRightCheek = (col === 14 && row === 6) || (col >= 12 && col <= 14 && (row === 7 || row === 8))
        if(inLeftCheek || inRightCheek){
            return 'cheek'
        }
        if(col === 0 || col === GRID_SIZE - 1 || row === 0 || row === GRID_SIZE - 1){
            return 'border'
        }
        return 'face'
    }

    function cellGroup(kind){
        if(kind === 'eye-top' || kind === 'eye-bottom'){
            return 'eye'
        }
        if(kind === 'mouth' || kind === 'mouth-notch'){
            return 'mouth'
        }
        if(kind === 'cheek'){
            return 'cheek'
        }
        return 'face'
    }

    function buildContourEdges(col, row, kind){
        const group = cellGroup(kind)
        const sameGroup = (c, r) => {
            if(c < 0 || c >= GRID_SIZE || r < 0 || r >= GRID_SIZE){
                return false
            }
            return cellGroup(classifyLogoCell(c, r)) === group
        }

        const isFeature = group === 'eye' || group === 'mouth' || group === 'cheek'
        return {
            top: row === 0 || (isFeature && !sameGroup(col, row - 1)),
            bottom: row === GRID_SIZE - 1 || (isFeature && !sameGroup(col, row + 1)),
            left: col === 0 || (isFeature && !sameGroup(col - 1, row)),
            right: col === GRID_SIZE - 1 || (isFeature && !sameGroup(col + 1, row)),
            midHorizontal: kind === 'eye-bottom' && row === 5,
            notchTop: kind === 'mouth-notch' && row === 13,
            notchLeft: kind === 'mouth-notch' && col === 8
        }
    }

    function createBlockPlan(){
        const scheduled = new Map()
        const keyOf = (col, row) => `${col},${row}`
        const blocks = []

        for(const drop of OPENING_DROPS){
            scheduled.set(keyOf(drop.col, drop.row), {
                col: drop.col,
                row: drop.row,
                landAt: drop.landAt,
                phase: 'opening',
                fallDuration: 340 + hashUnit(drop.col, drop.row, 1) * 45
            })
        }

        // Gather remaining cells bottom-up with organic horizontal ordering per row.
        const remaining = []
        for(let row = GRID_SIZE - 1; row >= 0; row -= 1){
            const rowCols = []
            for(let col = 0; col < GRID_SIZE; col += 1){
                if(scheduled.has(keyOf(col, row)) || (col === KEYSTONE_COL && row === KEYSTONE_ROW)){
                    continue
                }
                rowCols.push(col)
            }
            rowCols.sort((left, right) => {
                const leftScore = hashUnit(left, row, 7) + Math.abs(left - 7.5) * 0.04
                const rightScore = hashUnit(right, row, 7) + Math.abs(right - 7.5) * 0.04
                return leftScore - rightScore
            })
            for(const col of rowCols){
                remaining.push({ col, row })
            }
        }

        let cursor = OPENING_DROPS[OPENING_DROPS.length - 1].landAt
        const rampCount = Math.min(RAMP_INTERVALS_MS.length, remaining.length)
        for(let index = 0; index < rampCount; index += 1){
            cursor += RAMP_INTERVALS_MS[index]
            const cell = remaining[index]
            scheduled.set(keyOf(cell.col, cell.row), {
                col: cell.col,
                row: cell.row,
                landAt: cursor,
                phase: 'ramp',
                fallDuration: 265 + hashUnit(cell.col, cell.row, 2) * 55
            })
        }

        const cascadeCells = remaining.slice(rampCount)
        const cascadeStart = cursor + 6
        for(let index = 0; index < cascadeCells.length; index += 1){
            const cell = cascadeCells[index]
            const u = cascadeCells.length > 1 ? index / (cascadeCells.length - 1) : 1
            // Slight ease so the middle-to-end cascade pours smoothly into the final frame.
            const t = 0.28 * (1 - (1 - u) ** 1.7) + 0.72 * u
            const jitter = (hashUnit(cell.col, cell.row, 3) - 0.5) * 14
            scheduled.set(keyOf(cell.col, cell.row), {
                col: cell.col,
                row: cell.row,
                landAt: cascadeStart + t * CASCADE_SPAN_MS + jitter,
                phase: 'cascade',
                fallDuration: 205 + hashUnit(cell.col, cell.row, 4) * 65
            })
        }

        const keystoneBase = cascadeStart + CASCADE_SPAN_MS + 24
        scheduled.set(keyOf(KEYSTONE_COL, KEYSTONE_ROW), {
            col: KEYSTONE_COL,
            row: KEYSTONE_ROW,
            landAt: keystoneBase,
            phase: 'keystone',
            fallDuration: 245
        })

        // Enforce bottom-up stacking per column so upper blocks never float before lower ones land.
        for(let col = 0; col < GRID_SIZE; col += 1){
            for(let row = GRID_SIZE - 2; row >= 0; row -= 1){
                const below = scheduled.get(keyOf(col, row + 1))
                const current = scheduled.get(keyOf(col, row))
                if(current.landAt < below.landAt + 9){
                    current.landAt = below.landAt + 9
                }
            }
        }

        let maxLandAt = 0
        for(let row = 0; row < GRID_SIZE; row += 1){
            for(let col = 0; col < GRID_SIZE; col += 1){
                const item = scheduled.get(keyOf(col, row))
                const kind = classifyLogoCell(col, row)
                if(item.landAt > maxLandAt){
                    maxLandAt = item.landAt
                }
                blocks.push({
                    col,
                    row,
                    kind,
                    edges: buildContourEdges(col, row, kind),
                    phase: item.phase,
                    landAt: item.landAt,
                    fallDuration: item.fallDuration,
                    startAt: item.landAt - item.fallDuration,
                    dropExtra: 70 + hashUnit(col, row, 9) * 150,
                    toneOffset: (hashUnit(col, row, 13) - 0.5) * 14,
                    landedEmitted: false
                })
            }
        }

        blocks.sort((left, right) => left.landAt - right.landAt)

        return {
            gridSize: GRID_SIZE,
            blocks,
            assembleAt: maxLandAt + 16,
            morphEndAt: maxLandAt + 16 + MORPH_DURATION_MS,
            doneAt: maxLandAt + 16 + ANIMATION_END_PAD_MS
        }
    }

    function resolveGridMetrics(intro, width, height){
        const introRect = intro.getBoundingClientRect?.()
        const symbol = intro.querySelector('.startup-intro__symbol')
        const symbolRect = symbol?.getBoundingClientRect?.()

        let svgLeft
        let svgTop
        let svgSize

        if(introRect != null && symbolRect != null && symbolRect.width > 0){
            svgSize = symbolRect.width
            svgLeft = symbolRect.left - introRect.left
            svgTop = symbolRect.top - introRect.top
        } else {
            svgSize = Math.min(500, width * 0.76) * 0.84
            svgLeft = (width - svgSize) / 2
            svgTop = (height - svgSize) / 2
        }

        const scale = svgSize / SVG_VIEWBOX
        return {
            svgLeft,
            svgTop,
            svgSize,
            scale,
            gridLeft: svgLeft + GRID_OFFSET_X * scale,
            gridTop: svgTop + GRID_OFFSET_Y * scale,
            cellSize: GRID_CELL_SVG * scale,
            gridSpan: GRID_SPAN_SVG * scale,
            dialCenterX: svgLeft + DIAL_CENTER_X * scale,
            dialCenterY: svgTop + DIAL_CENTER_Y * scale,
            dialRadius: DIAL_RADIUS * scale
        }
    }

    function drawBlueprintGuide(ctx, metrics, elapsed, assembleAt){
        const fadeIn = easeOutCubic(clamp(elapsed / 260, 0, 1))
        const fadeOut = elapsed > assembleAt
            ? 1 - easeOutCubic(clamp((elapsed - assembleAt) / 260, 0, 1))
            : 1
        const alpha = fadeIn * fadeOut
        if(alpha <= 0.01){
            return
        }

        const { gridLeft, gridTop, gridSpan, dialCenterX, dialCenterY, dialRadius } = metrics
        ctx.save()

        // Subtle circular dial blueprint behind the falling blocks.
        ctx.strokeStyle = `rgba(255, 255, 255, ${0.12 * alpha})`
        ctx.lineWidth = 1
        ctx.setLineDash([3, 7])
        ctx.beginPath()
        ctx.arc(dialCenterX, dialCenterY, dialRadius, 0, Math.PI * 2)
        ctx.stroke()
        ctx.setLineDash([])

        // Subtle landing floor baseline and corner registration brackets.
        const floorGradient = ctx.createLinearGradient(gridLeft - 24, 0, gridLeft + gridSpan + 24, 0)
        floorGradient.addColorStop(0, 'rgba(255, 255, 255, 0)')
        floorGradient.addColorStop(0.2, `rgba(255, 255, 255, ${0.26 * alpha})`)
        floorGradient.addColorStop(0.8, `rgba(255, 255, 255, ${0.26 * alpha})`)
        floorGradient.addColorStop(1, 'rgba(255, 255, 255, 0)')
        ctx.strokeStyle = floorGradient
        ctx.lineWidth = 1
        ctx.beginPath()
        ctx.moveTo(gridLeft - 24, gridTop + gridSpan + 0.5)
        ctx.lineTo(gridLeft + gridSpan + 24, gridTop + gridSpan + 0.5)
        ctx.stroke()

        const bracket = Math.max(10, gridSpan * 0.07)
        ctx.strokeStyle = `rgba(255, 255, 255, ${0.28 * alpha})`
        ctx.lineWidth = 1.2
        ctx.beginPath()
        // Top-left
        ctx.moveTo(gridLeft, gridTop + bracket)
        ctx.lineTo(gridLeft, gridTop)
        ctx.lineTo(gridLeft + bracket, gridTop)
        // Top-right
        ctx.moveTo(gridLeft + gridSpan - bracket, gridTop)
        ctx.lineTo(gridLeft + gridSpan, gridTop)
        ctx.lineTo(gridLeft + gridSpan, gridTop + bracket)
        // Bottom-left
        ctx.moveTo(gridLeft, gridTop + gridSpan - bracket)
        ctx.lineTo(gridLeft, gridTop + gridSpan)
        ctx.lineTo(gridLeft + bracket, gridTop + gridSpan)
        // Bottom-right
        ctx.moveTo(gridLeft + gridSpan - bracket, gridTop + gridSpan)
        ctx.lineTo(gridLeft + gridSpan, gridTop + gridSpan)
        ctx.lineTo(gridLeft + gridSpan, gridTop + gridSpan - bracket)
        ctx.stroke()

        ctx.restore()
    }

    function blockPalette(block){
        const t = block.toneOffset
        if(block.kind === 'eye-top'){
            return {
                fill: `rgb(${Math.round(13 + t * 0.25)} ${Math.round(15 + t * 0.25)} ${Math.round(21 + t * 0.25)} / 94%)`,
                bevelTop: 'rgb(255 255 255 / 14%)',
                bevelBottom: 'rgb(0 0 0 / 55%)',
                contour: 'rgb(245 248 255 / 92%)'
            }
        }
        if(block.kind === 'eye-bottom'){
            return {
                fill: `rgb(${Math.round(10 + t * 0.2)} ${Math.round(12 + t * 0.2)} ${Math.round(17 + t * 0.2)} / 96%)`,
                bevelTop: 'rgb(255 255 255 / 10%)',
                bevelBottom: 'rgb(0 0 0 / 60%)',
                contour: 'rgb(245 248 255 / 92%)'
            }
        }
        if(block.kind === 'mouth' || block.kind === 'mouth-notch'){
            const lift = block.kind === 'mouth-notch' ? 7 : 0
            return {
                fill: `rgb(${Math.round(11 + lift + t * 0.2)} ${Math.round(13 + lift + t * 0.2)} ${Math.round(18 + lift + t * 0.2)} / 95%)`,
                bevelTop: 'rgb(255 255 255 / 12%)',
                bevelBottom: 'rgb(0 0 0 / 58%)',
                contour: 'rgb(245 248 255 / 90%)'
            }
        }
        if(block.kind === 'cheek'){
            return {
                fill: `rgb(${Math.round(72 + t * 0.45)} ${Math.round(78 + t * 0.45)} ${Math.round(92 + t * 0.45)} / 88%)`,
                bevelTop: 'rgb(255 255 255 / 42%)',
                bevelBottom: 'rgb(0 0 0 / 34%)',
                contour: 'rgb(245 248 255 / 80%)'
            }
        }
        const diagGlow = (1 - (block.col + block.row) / 30) * 18
        const base = Math.round(36 + diagGlow + t * 0.5)
        return {
            fill: `rgb(${base} ${base + 3} ${base + 9} / 90%)`,
            bevelTop: 'rgb(255 255 255 / 28%)',
            bevelBottom: 'rgb(0 0 0 / 42%)',
            contour: 'rgb(248 250 255 / 96%)'
        }
    }

    function spawnLandingDust(dustList, block, targetX, targetY, cellSize){
        if(dustList.length >= MAX_DUST_PARTICLES){
            return
        }
        const count = block.phase === 'opening' ? 5 : block.phase === 'ramp' ? 3 : 1
        for(let i = 0; i < count; i += 1){
            if(dustList.length >= MAX_DUST_PARTICLES){
                break
            }
            const side = i % 2 === 0 ? -1 : 1
            const seed = hashUnit(block.col * 7 + i, block.row * 13 + i, 21)
            const speedX = side * (22 + seed * 68)
            const speedY = -(18 + hashUnit(block.col, block.row + i, 29) * 58)
            dustList.push({
                x: targetX + cellSize * (0.5 + side * 0.36),
                y: targetY + cellSize - 1,
                vx: speedX,
                vy: speedY,
                size: block.phase === 'opening' ? 2.4 + seed * 1.4 : 1.6 + seed * 1.1,
                age: 0,
                life: block.phase === 'opening' ? 360 + seed * 160 : 220 + seed * 120
            })
        }
    }

    function drawSingleBlock(ctx, block, x, y, size, { falling, fallProgress, postLandMs, globalAlpha }){
        const palette = blockPalette(block)
        const inset = falling ? 0.8 : 0.35
        const drawSize = Math.max(1, size - inset * 2)
        const bx = x + inset
        const by = y + inset

        // Motion trail streak above falling blocks so both slow drops and cascades read cleanly.
        if(falling && fallProgress > 0.02){
            const trailLen = size * (1.2 + fallProgress * (block.phase === 'cascade' ? 4.4 : 2.6))
            const trailGrad = ctx.createLinearGradient(0, by - trailLen, 0, by)
            trailGrad.addColorStop(0, 'rgba(255, 255, 255, 0)')
            trailGrad.addColorStop(1, `rgba(224, 236, 255, ${(block.phase === 'cascade' ? 0.24 : 0.16) * globalAlpha})`)
            ctx.fillStyle = trailGrad
            ctx.fillRect(bx + 1, by - trailLen, Math.max(1, drawSize - 2), trailLen)
        }

        ctx.save()
        ctx.globalAlpha = globalAlpha

        // Slight squash on impact, relaxing smoothly into exact grid cell.
        let scaleX = 1
        let scaleY = 1
        if(!falling && postLandMs >= 0 && postLandMs < 85){
            const bump = Math.sin((postLandMs / 85) * Math.PI) * (block.phase === 'opening' ? 0.13 : 0.07)
            scaleX = 1 + bump * 0.7
            scaleY = 1 - bump
        }

        const anchorX = bx + drawSize / 2
        const anchorY = by + drawSize
        if(scaleX !== 1 || scaleY !== 1){
            ctx.translate(anchorX, anchorY)
            ctx.scale(scaleX, scaleY)
            ctx.translate(-anchorX, -anchorY)
        }

        // Core cube body.
        ctx.fillStyle = palette.fill
        ctx.fillRect(bx, by, drawSize, drawSize)

        // Subtle pixel block bevels (top/left lit, bottom/right shaded).
        const bevel = Math.max(1, size * 0.1)
        ctx.fillStyle = palette.bevelTop
        ctx.fillRect(bx, by, drawSize, bevel)
        ctx.fillRect(bx, by, bevel, drawSize)
        ctx.fillStyle = palette.bevelBottom
        ctx.fillRect(bx, by + drawSize - bevel, drawSize, bevel)
        ctx.fillRect(bx + drawSize - bevel, by, bevel, drawSize)

        // Hairline grid seam so individual falling blocks feel tactile before merging into SVG.
        ctx.strokeStyle = falling ? 'rgba(255, 255, 255, 0.34)' : 'rgba(255, 255, 255, 0.14)'
        ctx.lineWidth = falling ? 0.9 : 0.75
        ctx.strokeRect(bx + 0.35, by + 0.35, drawSize - 0.7, drawSize - 0.7)

        // Logo contour edges matching egoverse-emblem.svg so the face emerges as blocks stack.
        const edges = block.edges
        ctx.strokeStyle = palette.contour
        ctx.lineWidth = Math.max(1.2, size * 0.12)
        ctx.beginPath()
        if(edges.top){
            ctx.moveTo(x, y + 0.6)
            ctx.lineTo(x + size, y + 0.6)
        }
        if(edges.bottom){
            ctx.moveTo(x, y + size - 0.6)
            ctx.lineTo(x + size, y + size - 0.6)
        }
        if(edges.left){
            ctx.moveTo(x + 0.6, y)
            ctx.lineTo(x + 0.6, y + size)
        }
        if(edges.right){
            ctx.moveTo(x + size - 0.6, y)
            ctx.lineTo(x + size - 0.6, y + size)
        }
        ctx.stroke()

        // Inner detail strokes (eye horizon & mouth notch) matching egoverse-emblem.svg.
        if(edges.midHorizontal || edges.notchTop || edges.notchLeft){
            ctx.strokeStyle = 'rgba(255, 255, 255, 0.28)'
            ctx.lineWidth = 1
            ctx.beginPath()
            if(edges.midHorizontal || edges.notchTop){
                ctx.moveTo(x, y + 0.5)
                ctx.lineTo(x + size, y + 0.5)
            }
            if(edges.notchLeft){
                ctx.moveTo(x + 0.5, y)
                ctx.lineTo(x + 0.5, y + size)
            }
            ctx.stroke()
        }

        // Crisp white rim flash at the moment of landing.
        if(!falling && postLandMs >= 0 && postLandMs < 150){
            const flash = 1 - easeOutCubic(postLandMs / 150)
            ctx.fillStyle = `rgba(255, 255, 255, ${flash * (block.phase === 'opening' ? 0.52 : 0.34)})`
            ctx.fillRect(bx, by, drawSize, drawSize)
        }

        ctx.restore()
    }

    function drawAssemblyEffects(ctx, metrics, elapsed, assembleAt){
        if(elapsed < assembleAt){
            return
        }
        const post = elapsed - assembleAt
        if(post > MORPH_DURATION_MS + 60){
            return
        }

        const { gridLeft, gridTop, gridSpan } = metrics
        ctx.save()

        // Diagonal specular sheen sweeping across the completed 16x16 emblem.
        const sweepProgress = clamp(post / 380, 0, 1)
        if(sweepProgress < 1){
            const eased = easeOutCubic(sweepProgress)
            ctx.save()
            ctx.beginPath()
            ctx.rect(gridLeft, gridTop, gridSpan, gridSpan)
            ctx.clip()

            const sweepPos = -gridSpan * 0.5 + eased * (gridSpan * 2.2)
            const bandWidth = gridSpan * 0.32
            const sheen = ctx.createLinearGradient(
                gridLeft + sweepPos - bandWidth,
                gridTop,
                gridLeft + sweepPos + bandWidth,
                gridTop + gridSpan
            )
            const intensity = Math.sin(sweepProgress * Math.PI) * 0.62
            sheen.addColorStop(0, 'rgba(255, 255, 255, 0)')
            sheen.addColorStop(0.5, `rgba(255, 255, 255, ${intensity})`)
            sheen.addColorStop(1, 'rgba(255, 255, 255, 0)')
            ctx.fillStyle = sheen
            ctx.fillRect(gridLeft, gridTop, gridSpan, gridSpan)
            ctx.restore()
        }

        // Expanding square completion echo frame.
        const ringProgress = clamp(post / 420, 0, 1)
        const expand = easeOutQuart(ringProgress) * gridSpan * 0.14
        const ringAlpha = (1 - easeOutCubic(ringProgress)) * 0.72
        ctx.strokeStyle = `rgba(240, 246, 255, ${ringAlpha})`
        ctx.lineWidth = Math.max(0.8, 2.4 * (1 - ringProgress))
        ctx.strokeRect(
            gridLeft - expand,
            gridTop - expand,
            gridSpan + expand * 2,
            gridSpan + expand * 2
        )

        ctx.restore()
    }

    function stopBlockAnimation(){
        animationCycleId += 1
        if(animationFrameId != null && typeof window.cancelAnimationFrame === 'function'){
            window.cancelAnimationFrame(animationFrameId)
            animationFrameId = null
        }
        const canvas = document.getElementById('startup-intro-blocks')
        if(canvas != null && canvas.width > 0 && canvas.height > 0){
            const ctx = canvas.getContext?.('2d')
            ctx?.clearRect(0, 0, canvas.width, canvas.height)
        }
    }

    function startBlockAnimation(cycleStartedAt){
        stopBlockAnimation()

        if(reducedMotion){
            root.classList.remove('startup-intro-building')
            return
        }

        const intro = document.getElementById('startup-intro')
        const canvas = document.getElementById('startup-intro-blocks')
        if(intro == null || canvas == null || typeof window.requestAnimationFrame !== 'function'){
            root.classList.remove('startup-intro-building')
            return
        }

        const ctx = canvas.getContext?.('2d')
        if(ctx == null){
            root.classList.remove('startup-intro-building')
            return
        }

        root.classList.add('startup-intro-building')
        root.classList.remove('startup-intro-assembled', 'startup-intro-shattering')
        preloadWallpaperImage()

        const cycleId = animationCycleId
        const plan = createBlockPlan()
        const dust = []
        let assembledApplied = false
        let lastFrameAt = cycleStartedAt

        const tick = frameNow => {
            if(cycleId !== animationCycleId || !intro.isConnected || root.classList.contains('startup-intro-skipped')){
                animationFrameId = null
                return
            }

            const width = intro.clientWidth || window.innerWidth || 1380
            const height = intro.clientHeight || window.innerHeight || 860
            const dpr = clamp(window.devicePixelRatio || 1, 1, MAX_DPR)
            const pixelWidth = Math.max(1, Math.round(width * dpr))
            const pixelHeight = Math.max(1, Math.round(height * dpr))
            if(canvas.width !== pixelWidth || canvas.height !== pixelHeight){
                canvas.width = pixelWidth
                canvas.height = pixelHeight
            }

            const elapsed = Math.max(0, frameNow - cycleStartedAt)
            const dtMs = clamp(frameNow - lastFrameAt, 0, 40)
            const dtSec = dtMs / 1000
            lastFrameAt = frameNow

            const metrics = resolveGridMetrics(intro, width, height)
            ctx.save()
            ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
            ctx.clearRect(0, 0, width, height)

            drawBlueprintGuide(ctx, metrics, elapsed, plan.assembleAt)

            const blockFadeAlpha = elapsed <= plan.assembleAt
                ? 1
                : 1 - easeOutCubic(clamp((elapsed - plan.assembleAt) / MORPH_DURATION_MS, 0, 1))

            if(blockFadeAlpha > 0.005){
                for(const block of plan.blocks){
                    if(elapsed < block.startAt){
                        continue
                    }

                    const targetX = metrics.gridLeft + block.col * metrics.cellSize
                    const targetY = metrics.gridTop + block.row * metrics.cellSize

                    if(elapsed < block.landAt){
                        const fallProgress = clamp((elapsed - block.startAt) / block.fallDuration, 0, 1)
                        const gravityEase = fallProgress * fallProgress * (0.22 + 0.78 * fallProgress)
                        const startY = -metrics.cellSize * 2 - block.dropExtra
                        const currentY = startY + (targetY - startY) * gravityEase
                        const fadeIn = clamp(fallProgress * 4.5, 0, 1)
                        drawSingleBlock(ctx, block, targetX, currentY, metrics.cellSize, {
                            falling: true,
                            fallProgress,
                            postLandMs: -1,
                            globalAlpha: fadeIn * blockFadeAlpha
                        })
                    } else {
                        if(!block.landedEmitted){
                            block.landedEmitted = true
                            spawnLandingDust(dust, block, targetX, targetY, metrics.cellSize)
                        }
                        drawSingleBlock(ctx, block, targetX, targetY, metrics.cellSize, {
                            falling: false,
                            fallProgress: 1,
                            postLandMs: elapsed - block.landAt,
                            globalAlpha: blockFadeAlpha
                        })
                    }
                }
            }

            // Update and draw tiny square pixel landing dust.
            let writeIdx = 0
            for(let readIdx = 0; readIdx < dust.length; readIdx += 1){
                const p = dust[readIdx]
                p.age += dtMs
                if(p.age >= p.life){
                    continue
                }
                p.vx *= Math.exp(-3.4 * dtSec)
                p.vy += 210 * dtSec
                p.x += p.vx * dtSec
                p.y += p.vy * dtSec
                const alpha = (1 - easeOutCubic(p.age / p.life)) * 0.78
                ctx.fillStyle = `rgba(236, 242, 255, ${alpha})`
                ctx.fillRect(p.x - p.size / 2, p.y - p.size / 2, p.size, p.size)
                dust[writeIdx] = p
                writeIdx += 1
            }
            dust.length = writeIdx

            if(!assembledApplied && elapsed >= plan.assembleAt){
                assembledApplied = true
                root.classList.remove('startup-intro-building')
                root.classList.add('startup-intro-assembled')
            }

            drawAssemblyEffects(ctx, metrics, elapsed, plan.assembleAt)
            ctx.restore()

            if(elapsed >= plan.doneAt){
                ctx.setTransform(1, 0, 0, 1, 0, 0)
                ctx.clearRect(0, 0, canvas.width, canvas.height)
                animationFrameId = null
                return
            }

            animationFrameId = window.requestAnimationFrame(tick)
        }

        animationFrameId = window.requestAnimationFrame(tick)
    }

    function extractCssUrl(rawValue){
        if(typeof rawValue !== 'string'){
            return null
        }
        const trimmed = rawValue.trim()
        if(trimmed.length === 0 || trimmed === 'none'){
            return null
        }
        const match = /^url\((['"]?)(.+?)\1\)$/i.exec(trimmed)
        return match ? match[2] : null
    }

    function preloadWallpaperImage(){
        if(typeof window.getComputedStyle !== 'function' || typeof window.Image !== 'function'){
            return
        }
        const raw = window.getComputedStyle(root).getPropertyValue('--launcher-background-image')
        const url = extractCssUrl(raw)
        if(url == null){
            cachedWallpaperUrl = null
            cachedWallpaperImage = null
            return
        }
        if(url === cachedWallpaperUrl && cachedWallpaperImage != null){
            return
        }
        cachedWallpaperUrl = url
        const img = new window.Image()
        img.decoding = 'async'
        img.src = url
        cachedWallpaperImage = img
    }

    function createShardFromPolygon(points, originX, originY, maxRadius, ringIndex, shardIndex){
        let sumX = 0
        let sumY = 0
        for(const pt of points){
            sumX += pt.x
            sumY += pt.y
        }
        const cx = sumX / points.length
        const cy = sumY / points.length
        const dx = cx - originX
        const dy = cy - originY
        const dist = Math.hypot(dx, dy)
        const distNorm = clamp(dist / Math.max(1, maxRadius), 0, 1)
        const dirAngle = dist > 0.001
            ? Math.atan2(dy, dx)
            : hashUnit(ringIndex, shardIndex, 51) * Math.PI * 2

        const r1 = hashUnit(ringIndex, shardIndex, 53)
        const r2 = hashUnit(ringIndex, shardIndex, 59)
        const r3 = hashUnit(ringIndex, shardIndex, 61)
        const r4 = hashUnit(ringIndex, shardIndex, 67)
        const r5 = hashUnit(ringIndex, shardIndex, 71)
        const r6 = hashUnit(ringIndex, shardIndex, 73)

        // Inner shards burst outward faster and release earlier; outer panes crack away with heavier drop.
        const burstSpeed = (1 - distNorm * 0.62) * (240 + r1 * 290) + 55
        const angleJitter = (r2 - 0.5) * 0.34
        const launchAngle = dirAngle + angleJitter
        const upwardKick = -(95 + (1 - distNorm) * 175 + r3 * 110)

        return {
            points,
            cx,
            cy,
            distNorm,
            delay: distNorm * 78 + r4 * 32,
            vx: Math.cos(launchAngle) * burstSpeed + (r5 - 0.5) * 90,
            vy: Math.sin(launchAngle) * burstSpeed * 0.72 + upwardKick,
            gravity: 1900 + r6 * 760,
            vRot: (r2 - 0.5) * 7.6,
            vTilt: 2.4 + r1 * 5.2,
            tiltPhase: r3 * Math.PI,
            popScale: 0.05 + (1 - distNorm) * 0.14 + r4 * 0.05,
            glintPhase: r5 * Math.PI * 2,
            edgeBright: 0.58 + r6 * 0.34
        }
    }

    function createShatterPlan(width, height, originX = width * 0.5, originY = height * 0.48){
        const maxRadius = Math.hypot(
            Math.max(originX, width - originX),
            Math.max(originY, height - originY)
        ) * 1.06

        const rayCount = SHATTER_RAY_COUNT
        const ringCount = SHATTER_RING_FRACTIONS.length
        const baseAngles = []
        for(let i = 0; i < rayCount; i += 1){
            const jitter = (hashUnit(i, 1, 31) - 0.5) * ((Math.PI * 2) / rayCount) * 0.44
            baseAngles.push((i / rayCount) * Math.PI * 2 + jitter)
        }

        // Build shared ring vertices so adjacent shards fit edge-to-edge with zero gaps at t = 0.
        const rings = []
        for(let r = 0; r < ringCount; r += 1){
            const baseFrac = SHATTER_RING_FRACTIONS[r]
            const ringPoints = []
            for(let i = 0; i < rayCount; i += 1){
                const radJitter = r === ringCount - 1
                    ? 1 + hashUnit(r, i, 37) * 0.12
                    : 0.84 + hashUnit(r, i, 37) * 0.32
                const angJitter = (hashUnit(r, i, 41) - 0.5) * 0.11
                const radius = maxRadius * baseFrac * radJitter
                const angle = baseAngles[i] + angJitter
                ringPoints.push({
                    x: originX + Math.cos(angle) * radius,
                    y: originY + Math.sin(angle) * radius,
                    dist: radius
                })
            }
            rings.push(ringPoints)
        }

        const originPt = { x: originX, y: originY, dist: 0 }
        const cracks = []

        // Radial main fracture lines from impact point outward.
        for(let i = 0; i < rayCount; i += 1){
            let prev = originPt
            for(let r = 0; r < ringCount; r += 1){
                const next = rings[r][i]
                cracks.push({
                    x1: prev.x,
                    y1: prev.y,
                    x2: next.x,
                    y2: next.y,
                    distStart: prev.dist,
                    distEnd: next.dist,
                    width: r <= 1 ? 2.1 : r === 2 ? 1.55 : 1.15,
                    kind: 'radial'
                })
                prev = next
            }
        }

        // Concentric fracture rings connecting radial cracks.
        for(let r = 0; r < ringCount - 1; r += 1){
            for(let i = 0; i < rayCount; i += 1){
                const a = rings[r][i]
                const b = rings[r][(i + 1) % rayCount]
                const avgDist = (a.dist + b.dist) * 0.5
                cracks.push({
                    x1: a.x,
                    y1: a.y,
                    x2: b.x,
                    y2: b.y,
                    distStart: avgDist * 0.92,
                    distEnd: Math.max(a.dist, b.dist) * 1.05,
                    width: r === 0 ? 1.7 : r === 1 ? 1.35 : 1.05,
                    kind: 'ring'
                })
            }
        }

        // Short hairline offshoot splinters near inner intersections.
        for(let r = 0; r < Math.min(3, ringCount - 1); r += 1){
            for(let i = 0; i < rayCount; i += 1){
                if(hashUnit(r, i, 43) < 0.35){
                    continue
                }
                const pt = rings[r][i]
                const branchAngle = baseAngles[i] + (hashUnit(r, i, 47) > 0.5 ? 1 : -1) * (0.42 + hashUnit(r, i, 49) * 0.45)
                const branchLen = maxRadius * (0.04 + hashUnit(r, i, 50) * 0.065)
                cracks.push({
                    x1: pt.x,
                    y1: pt.y,
                    x2: pt.x + Math.cos(branchAngle) * branchLen,
                    y2: pt.y + Math.sin(branchAngle) * branchLen,
                    distStart: pt.dist,
                    distEnd: pt.dist + branchLen,
                    width: 0.95,
                    kind: 'hairline'
                })
            }
        }

        // Build polygon shards covering the entire screen without gaps.
        const shards = []
        let shardCounter = 0

        // Inner ring: sharp triangular shards radiating from impact center.
        for(let i = 0; i < rayCount; i += 1){
            const a = rings[0][i]
            const b = rings[0][(i + 1) % rayCount]
            shards.push(createShardFromPolygon(
                [originPt, a, b],
                originX,
                originY,
                maxRadius,
                0,
                shardCounter
            ))
            shardCounter += 1
        }

        // Outer rings: split most quads diagonally into sharp glass triangles, keep some quads for variety.
        for(let r = 0; r < ringCount - 1; r += 1){
            for(let i = 0; i < rayCount; i += 1){
                const nextIdx = (i + 1) % rayCount
                const p00 = rings[r][i]
                const p01 = rings[r][nextIdx]
                const p11 = rings[r + 1][nextIdx]
                const p10 = rings[r + 1][i]

                const splitRoll = hashUnit(r, i, 79)
                if(splitRoll < 0.78){
                    if(splitRoll < 0.39){
                        shards.push(createShardFromPolygon([p00, p01, p11], originX, originY, maxRadius, r + 1, shardCounter))
                        shardCounter += 1
                        shards.push(createShardFromPolygon([p00, p11, p10], originX, originY, maxRadius, r + 1, shardCounter))
                        shardCounter += 1
                    } else {
                        shards.push(createShardFromPolygon([p00, p01, p10], originX, originY, maxRadius, r + 1, shardCounter))
                        shardCounter += 1
                        shards.push(createShardFromPolygon([p01, p11, p10], originX, originY, maxRadius, r + 1, shardCounter))
                        shardCounter += 1
                    }
                } else {
                    shards.push(createShardFromPolygon([p00, p01, p11, p10], originX, originY, maxRadius, r + 1, shardCounter))
                    shardCounter += 1
                }
            }
        }

        // Fine sparkling glass splinters ejected from the impact core and inner fracture rings.
        const splinters = []
        const splinterCount = 52
        for(let i = 0; i < splinterCount; i += 1){
            const angle = hashUnit(i, 3, 83) * Math.PI * 2
            const startDist = hashUnit(i, 5, 89) * maxRadius * 0.34
            const speed = 260 + hashUnit(i, 7, 97) * 620
            splinters.push({
                x: originX + Math.cos(angle) * startDist,
                y: originY + Math.sin(angle) * startDist,
                vx: Math.cos(angle) * speed,
                vy: Math.sin(angle) * speed - (110 + hashUnit(i, 11, 101) * 180),
                gravity: 1650 + hashUnit(i, 13, 103) * 700,
                size: 3 + hashUnit(i, 17, 107) * 8,
                rot: hashUnit(i, 19, 109) * Math.PI * 2,
                vRot: (hashUnit(i, 23, 113) - 0.5) * 18,
                life: 540 + hashUnit(i, 29, 127) * 440
            })
        }

        return {
            originX,
            originY,
            maxRadius,
            crackDurationMs: SHATTER_CRACK_MS,
            cracks,
            shards,
            splinters
        }
    }

    function drawSpacedCenteredText(ctx, text, centerX, centerY, letterSpacingPx){
        if(letterSpacingPx <= 0.1 || typeof ctx.measureText !== 'function'){
            ctx.fillText(text, centerX, centerY)
            return
        }
        const chars = [...text]
        let totalWidth = 0
        const widths = chars.map(ch => {
            const w = ctx.measureText(ch).width
            totalWidth += w
            return w
        })
        totalWidth += letterSpacingPx * Math.max(0, chars.length - 1)
        let cursorX = centerX - totalWidth / 2
        ctx.textAlign = 'left'
        for(let i = 0; i < chars.length; i += 1){
            ctx.fillText(chars[i], cursorX, centerY)
            cursorX += widths[i] + letterSpacingPx
        }
    }

    function captureIntroSnapshot(intro, width, height, dpr){
        const snapshot = document.createElement('canvas')
        snapshot.width = Math.max(1, Math.round(width * dpr))
        snapshot.height = Math.max(1, Math.round(height * dpr))
        const sctx = snapshot.getContext?.('2d')
        if(sctx == null){
            return null
        }

        sctx.save()
        sctx.setTransform(dpr, 0, 0, dpr, 0, 0)

        // Base dark surface matching .startup-intro.
        sctx.fillStyle = '#0b0b0b'
        sctx.fillRect(0, 0, width, height)

        // Blurred wallpaper matching .startup-intro__wallpaper when loaded.
        if(cachedWallpaperImage != null && cachedWallpaperImage.complete && cachedWallpaperImage.naturalWidth > 0){
            const iw = cachedWallpaperImage.naturalWidth
            const ih = cachedWallpaperImage.naturalHeight
            const coverScale = Math.max((width * 1.36) / iw, (height * 1.36) / ih)
            const drawW = iw * coverScale
            const drawH = ih * coverScale
            sctx.save()
            sctx.globalAlpha = 0.58
            if('filter' in sctx){
                sctx.filter = 'blur(26px)'
            }
            sctx.drawImage(
                cachedWallpaperImage,
                (width - drawW) / 2,
                (height - drawH) / 2,
                drawW,
                drawH
            )
            sctx.restore()
        }

        // Subtle glass sheen & grid lines matching .startup-intro__grid mood.
        const vignette = sctx.createLinearGradient(0, 0, width, height)
        vignette.addColorStop(0, 'rgba(255, 255, 255, 0.04)')
        vignette.addColorStop(0.5, 'rgba(180, 215, 255, 0.02)')
        vignette.addColorStop(1, 'rgba(0, 0, 0, 0.24)')
        sctx.fillStyle = vignette
        sctx.fillRect(0, 0, width, height)

        const introRect = intro.getBoundingClientRect?.()
        const symbol = intro.querySelector('.startup-intro__symbol')
        const symbolRect = symbol?.getBoundingClientRect?.()
        if(
            symbol != null
            && introRect != null
            && symbolRect != null
            && symbolRect.width > 0
            && symbol.complete
            && symbol.naturalWidth > 0
        ){
            sctx.drawImage(
                symbol,
                symbolRect.left - introRect.left,
                symbolRect.top - introRect.top,
                symbolRect.width,
                symbolRect.height
            )
        }

        const nameEl = intro.querySelector('.startup-intro__name')
        const nameRect = nameEl?.getBoundingClientRect?.()
        if(nameEl != null && introRect != null && nameRect != null && nameRect.width > 0 && typeof sctx.fillText === 'function'){
            const style = typeof window.getComputedStyle === 'function' ? window.getComputedStyle(nameEl) : null
            const fontSize = style?.fontSize || '30px'
            const fontWeight = style?.fontWeight || '700'
            const fontFamily = style?.fontFamily || 'sans-serif'
            const letterSpacing = Number.parseFloat(style?.letterSpacing || '0') || 0
            sctx.fillStyle = '#ffffff'
            sctx.font = `${fontWeight} ${fontSize} ${fontFamily}`
            sctx.textBaseline = 'middle'
            sctx.textAlign = 'center'
            drawSpacedCenteredText(
                sctx,
                nameEl.textContent?.trim() || 'EGOVERSE',
                nameRect.left - introRect.left + nameRect.width / 2,
                nameRect.top - introRect.top + nameRect.height / 2,
                letterSpacing
            )
        }

        sctx.restore()
        return snapshot
    }

    function drawCrackPhase(ctx, plan, elapsed){
        const progress = clamp(elapsed / plan.crackDurationMs, 0, 1)
        const revealRadius = easeOutQuart(progress) * plan.maxRadius * 1.16

        ctx.save()

        // Short impact micro-shake for physical glass strike feel.
        if(elapsed < 120){
            const shakeDecay = 1 - elapsed / 120
            const shakeX = Math.sin(elapsed * 0.72) * 4.5 * shakeDecay
            const shakeY = Math.cos(elapsed * 0.91) * 3.5 * shakeDecay
            ctx.translate(shakeX, shakeY)
        }

        // Impact shockwave flash centered on the fracture origin.
        const flashAlpha = (1 - easeOutCubic(clamp(elapsed / 180, 0, 1))) * 0.85
        if(flashAlpha > 0.01 && typeof ctx.createRadialGradient === 'function'){
            const flashRadius = 38 + easeOutQuart(progress) * plan.maxRadius * 0.42
            const flashGrad = ctx.createRadialGradient(
                plan.originX,
                plan.originY,
                0,
                plan.originX,
                plan.originY,
                flashRadius
            )
            flashGrad.addColorStop(0, `rgba(255, 255, 255, ${flashAlpha})`)
            flashGrad.addColorStop(0.28, `rgba(210, 238, 255, ${flashAlpha * 0.52})`)
            flashGrad.addColorStop(1, 'rgba(180, 224, 255, 0)')
            ctx.fillStyle = flashGrad
            ctx.beginPath()
            ctx.arc(plan.originX, plan.originY, flashRadius, 0, Math.PI * 2)
            ctx.fill()
        }

        // Draw spreading fracture lines: dark depth stroke + crisp bright glass refraction stroke.
        ctx.lineCap = 'round'
        for(const crack of plan.cracks){
            if(revealRadius <= crack.distStart){
                continue
            }
            const segSpan = Math.max(1, crack.distEnd - crack.distStart)
            const segT = clamp((revealRadius - crack.distStart) / segSpan, 0, 1)
            const endX = crack.x1 + (crack.x2 - crack.x1) * segT
            const endY = crack.y1 + (crack.y2 - crack.y1) * segT

            ctx.strokeStyle = 'rgba(0, 0, 0, 0.58)'
            ctx.lineWidth = crack.width + 1.4
            ctx.beginPath()
            ctx.moveTo(crack.x1 + 1, crack.y1 + 1)
            ctx.lineTo(endX + 1, endY + 1)
            ctx.stroke()

            const lineAlpha = crack.kind === 'radial' ? 0.94 : crack.kind === 'ring' ? 0.8 : 0.62
            ctx.strokeStyle = `rgba(228, 245, 255, ${lineAlpha})`
            ctx.lineWidth = crack.width
            ctx.beginPath()
            ctx.moveTo(crack.x1, crack.y1)
            ctx.lineTo(endX, endY)
            ctx.stroke()
        }

        // Bright fractured impact core star.
        ctx.fillStyle = `rgba(245, 252, 255, ${0.45 + 0.45 * (1 - progress)})`
        ctx.beginPath()
        ctx.arc(plan.originX, plan.originY, 4.5 + (1 - progress) * 5, 0, Math.PI * 2)
        ctx.fill()

        ctx.restore()
    }

    function tracePolygon(ctx, points){
        ctx.beginPath()
        ctx.moveTo(points[0].x, points[0].y)
        for(let i = 1; i < points.length; i += 1){
            ctx.lineTo(points[i].x, points[i].y)
        }
        ctx.closePath()
    }

    function drawShatterPhase(ctx, plan, snapshot, shatterElapsed, shatterDuration, width, height){
        const tailFade = shatterElapsed > shatterDuration - 240
            ? 1 - easeOutCubic(clamp((shatterElapsed - (shatterDuration - 240)) / 240, 0, 1))
            : 1

        for(const shard of plan.shards){
            const activeMs = Math.max(0, shatterElapsed - shard.delay)
            const tSec = activeMs / 1000
            const offsetX = shard.vx * tSec
            const offsetY = shard.vy * tSec + 0.5 * shard.gravity * tSec * tSec

            if(shard.cy + offsetY > height + 420){
                continue
            }

            const rot = shard.vRot * tSec
            const tiltCos = Math.cos(shard.tiltPhase + shard.vTilt * tSec)
            const scaleY = 0.24 + 0.76 * Math.abs(tiltCos)
            const popFactor = 1 + shard.popScale * Math.sin(clamp(tSec * 3.6, 0, Math.PI * 0.62))
            const shardAlpha = tailFade * clamp(1 - Math.max(0, (shard.cy + offsetY - height * 0.85) / 480), 0, 1)
            if(shardAlpha <= 0.01){
                continue
            }

            ctx.save()
            ctx.globalAlpha = shardAlpha
            ctx.translate(shard.cx + offsetX, shard.cy + offsetY)
            ctx.rotate(rot)
            ctx.scale(popFactor, popFactor * scaleY)
            ctx.translate(-shard.cx, -shard.cy)

            // Clip shard polygon and paint captured intro slice (or dark glass fallback).
            ctx.save()
            tracePolygon(ctx, shard.points)
            ctx.clip()

            if(snapshot != null && typeof ctx.drawImage === 'function'){
                ctx.drawImage(snapshot, 0, 0, width, height)
            } else {
                ctx.fillStyle = '#11141c'
                ctx.fillRect(0, 0, width, height)
            }

            // Specular glass glint flashing across the tumbling pane face.
            const glintStrength = Math.pow(Math.abs(Math.sin(shard.glintPhase + shard.vTilt * tSec * 1.25)), 4)
            if(glintStrength > 0.08){
                ctx.fillStyle = `rgba(220, 242, 255, ${glintStrength * 0.32})`
                ctx.fillRect(0, 0, width, height)
            }
            ctx.restore()

            // Crisp beveled glass fracture edge highlight.
            tracePolygon(ctx, shard.points)
            ctx.strokeStyle = `rgba(230, 245, 255, ${shard.edgeBright * (0.45 + 0.55 * Math.abs(tiltCos))})`
            ctx.lineWidth = 1.35
            ctx.stroke()

            ctx.restore()
        }

        // Draw fine sparkling glass splinters flying outward.
        for(const s of plan.splinters){
            if(shatterElapsed >= s.life){
                continue
            }
            const tSec = shatterElapsed / 1000
            const x = s.x + s.vx * tSec
            const y = s.y + s.vy * tSec + 0.5 * s.gravity * tSec * tSec
            const alpha = (1 - easeOutCubic(shatterElapsed / s.life)) * 0.9 * tailFade
            if(alpha <= 0.01){
                continue
            }

            ctx.save()
            ctx.globalAlpha = alpha
            ctx.translate(x, y)
            ctx.rotate(s.rot + s.vRot * tSec)
            ctx.fillStyle = 'rgba(235, 248, 255, 0.92)'
            ctx.beginPath()
            ctx.moveTo(0, -s.size)
            ctx.lineTo(s.size * 0.55, s.size * 0.7)
            ctx.lineTo(-s.size * 0.45, s.size * 0.35)
            ctx.closePath()
            ctx.fill()
            ctx.restore()
        }
    }

    function startShatterAnimation(shatterStartedAt){
        stopBlockAnimation()

        if(reducedMotion){
            return
        }

        const intro = document.getElementById('startup-intro')
        const canvas = document.getElementById('startup-intro-blocks')
        if(intro == null || canvas == null || typeof window.requestAnimationFrame !== 'function'){
            return
        }

        const ctx = canvas.getContext?.('2d')
        if(ctx == null){
            return
        }

        preloadWallpaperImage()

        const width = intro.clientWidth || window.innerWidth || 1380
        const height = intro.clientHeight || window.innerHeight || 860
        const dpr = clamp(window.devicePixelRatio || 1, 1, MAX_DPR)
        const pixelWidth = Math.max(1, Math.round(width * dpr))
        const pixelHeight = Math.max(1, Math.round(height * dpr))
        if(canvas.width !== pixelWidth || canvas.height !== pixelHeight){
            canvas.width = pixelWidth
            canvas.height = pixelHeight
        }

        const metrics = resolveGridMetrics(intro, width, height)
        const originX = metrics.dialCenterX + 8
        const originY = metrics.dialCenterY - 6
        const plan = createShatterPlan(width, height, originX, originY)
        const snapshot = captureIntroSnapshot(intro, width, height, dpr)
        const shatterDuration = Math.max(300, STARTUP_INTRO_EXIT_MS - plan.crackDurationMs)
        const cycleId = animationCycleId
        let shatteringApplied = false

        const tick = frameNow => {
            if(cycleId !== animationCycleId || !intro.isConnected || root.classList.contains('startup-intro-skipped')){
                animationFrameId = null
                return
            }

            const elapsed = Math.max(0, frameNow - shatterStartedAt)
            ctx.save()
            ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
            ctx.clearRect(0, 0, width, height)

            if(elapsed < plan.crackDurationMs){
                drawCrackPhase(ctx, plan, elapsed)
            } else {
                if(!shatteringApplied){
                    shatteringApplied = true
                    root.classList.add('startup-intro-shattering')
                }
                drawShatterPhase(ctx, plan, snapshot, elapsed - plan.crackDurationMs, shatterDuration, width, height)
            }

            ctx.restore()

            if(elapsed >= STARTUP_INTRO_EXIT_MS){
                ctx.setTransform(1, 0, 0, 1, 0, 0)
                ctx.clearRect(0, 0, canvas.width, canvas.height)
                animationFrameId = null
                return
            }

            animationFrameId = window.requestAnimationFrame(tick)
        }

        animationFrameId = window.requestAnimationFrame(tick)
    }

    function cancelRevealTimers(){
        if(revealTimer != null){
            window.clearTimeout(revealTimer)
            revealTimer = null
        }

        if(exitTimer != null){
            window.clearTimeout(exitTimer)
            exitTimer = null
        }
    }

    function rememberStartupIntro(){
        if(forcePreview){
            return
        }

        try {
            window.localStorage.setItem(STARTUP_INTRO_STORAGE_KEY, bootSessionId)
        } catch {
            // A disabled WebView storage keeps the intro available on the next launch.
        }
    }

    function resetIntroAnimation(cycleStartedAt){
        const intro = document.getElementById('startup-intro')

        if(intro == null){
            return
        }

        intro.querySelectorAll('.startup-intro__scan').forEach(element => {
            element.style.animation = 'none'
        })
        void intro.offsetWidth
        intro.querySelectorAll('.startup-intro__scan').forEach(element => {
            element.style.animation = ''
        })
        startBlockAnimation(cycleStartedAt)
    }

    function finishReveal(){
        stopBlockAnimation()
        root.classList.remove(
            'startup-intro-active',
            'startup-intro-leaving',
            'startup-intro-shattering',
            'startup-intro-building',
            'startup-intro-assembled'
        )
        root.classList.add('startup-intro-skipped')
        const shell = document.querySelector('.page-shell')
        if(shell != null){
            shell.inert = false
        }
    }

    function revealMain({ replay = false } = {}){
        if(!shouldPlay && !replay){
            finishReveal()
            return Promise.resolve()
        }
        if(forcePreview && !replay){
            return Promise.resolve()
        }

        const cycleStartedAt = replay ? performance.now() : activeCycleStartedAt
        if(replay){
            activeCycleStartedAt = cycleStartedAt
            const shell = document.querySelector('.page-shell')
            if(shell != null){
                shell.inert = true
            }
            cancelRevealTimers()
            revealPromise = null
            root.classList.remove('startup-intro-skipped', 'startup-intro-leaving', 'startup-intro-shattering', 'startup-intro-assembled')
            root.classList.add('startup-intro-active')
            resetIntroAnimation(cycleStartedAt)
        }

        if(revealPromise != null){
            return revealPromise
        }

        revealPromise = new Promise(resolve => {
            const minimumDuration = reducedMotion ? 120 : STARTUP_INTRO_MIN_VISIBLE_MS
            const remainingDuration = Math.max(0, minimumDuration - (performance.now() - cycleStartedAt))

            revealTimer = window.setTimeout(() => {
                revealTimer = null
                if(!replay){
                    rememberStartupIntro()
                }
                root.classList.add('startup-intro-leaving')
                startShatterAnimation(performance.now())

                exitTimer = window.setTimeout(() => {
                    exitTimer = null
                    finishReveal()
                    resolve()
                }, reducedMotion ? 160 : STARTUP_INTRO_EXIT_MS)
            }, remainingDuration)
        })

        return revealPromise
    }

    function replayMain(){
        return revealMain({ replay: true })
    }

    if(shouldPlay && !reducedMotion){
        const bootBlocks = () => {
            activeCycleStartedAt = performance.now()
            startBlockAnimation(activeCycleStartedAt)
        }
        if(document.readyState === 'loading'){
            document.addEventListener('DOMContentLoaded', bootBlocks, { once: true })
        } else {
            bootBlocks()
        }
    }

    window.egoverseStartupIntro = Object.freeze({ revealMain, replayMain, createBlockPlan, createShatterPlan })
})()
