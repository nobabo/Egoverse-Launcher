(() => {
    // A crayon drawing of the studio name that sketches itself from the top left to the bottom right.
    // Each frame only adds the new part of every stroke, so the finished picture costs nothing to keep.
    const PAGE_WIDTH = 1380
    const PAGE_HEIGHT = 860
    const MAX_DPR = 1.5
    const FIRST_STROKE_MS = 150
    const SWEEP_MS = 4000
    const PEN_SPEED = 2.2
    const SHORTEST_ITEM_MS = 420
    const LONGEST_ITEM_MS = 1250

    const PAPER = '#fffaf0'
    const PENCIL = '#7d6558'
    const SUN = '#ffd97a'
    const PEACH = '#ffb48f'
    const PINK = '#ffa9b8'
    const LAVENDER = '#c3b1ee'
    const SKY = '#a9dcf3'
    const SEA = '#8fd3e0'
    const MINT = '#9fdcb0'
    const LEAF = '#6fbf8b'
    const SAND = '#fbe0ae'
    const TRUNK = '#dcb48c'
    const COCONUT = '#b98a68'
    const MILK = '#fffdf8'

    // Pen paths on a sheet 100 units high, in the order a hand would write them.
    const LETTERS = {
        K: { width: 78, paths: [[[11, 0], [8, 48], [12, 101]], [[70, 2], [42, 35], [18, 53], [11, 48], [22, 45], [47, 70], [79, 101]]] },
        O: { width: 86, paths: [[[50, 1], [16, 18], [4, 54], [20, 90], [51, 99], [79, 76], [84, 38], [64, 7], [34, 5]]] },
        N: { width: 78, paths: [[[10, 101], [12, 50], [9, 2]], [[9, 2], [40, 53], [71, 99]], [[71, 99], [73, 50], [76, 0]]] },
        U: { width: 78, paths: [[[8, 0], [7, 50], [18, 88], [42, 99], [65, 86], [74, 50], [75, 1]]] },
        T: { width: 82, paths: [[[1, 9], [40, 4], [81, 6]], [[42, 5], [40, 50], [43, 101]]] },
        S: { width: 70, paths: [[[66, 15], [43, 1], [15, 13], [14, 36], [40, 49], [66, 65], [63, 90], [35, 100], [4, 85]]] },
        D: { width: 80, paths: [[[11, 2], [9, 50], [12, 99]], [[3, 4], [48, 9], [78, 48], [55, 89], [5, 99]]] },
        I: { width: 22, paths: [[[11, 0], [9, 50], [12, 101]]] }
    }

    // The same wobble on every launch.
    function createRandom(){
        let state = 20261229
        return () => {
            state = (state * 1664525 + 1013904223) % 4294967296
            return state / 4294967296
        }
    }

    function buildDrawing(){
        const random = createRandom()
        const items = []
        const wobble = amount => (random() * 2 - 1) * amount

        // Cuts straight lines or a smooth curve through the points into short steps.
        function trace(points, { curved = true, shake = 0.8 } = {}){
            const path = []
            for(let i = 0; i < points.length - 1; i += 1){
                const [a, b, c, d] = [points[Math.max(0, i - 1)], points[i], points[i + 1], points[Math.min(points.length - 1, i + 2)]]
                const steps = Math.max(1, Math.round(Math.hypot(c[0] - b[0], c[1] - b[1]) / 7))
                for(let step = 0; step < steps; step += 1){
                    const t = step / steps
                    path.push([0, 1].map(axis => {
                        const straight = b[axis] + (c[axis] - b[axis]) * t
                        const bend = 0.5 * (2 * b[axis] + (c[axis] - a[axis]) * t
                            + (2 * a[axis] - 5 * b[axis] + 4 * c[axis] - d[axis]) * t * t
                            + (3 * b[axis] - a[axis] - 3 * c[axis] + d[axis]) * t * t * t)
                        return (curved ? bend : straight) + wobble(shake)
                    }))
                }
            }
            path.push(points.at(-1))
            return path
        }

        const line = (points, color, width, options) => ({ path: trace(points, options), color, width })
        // Two loose passes read as a quick sketch.
        const sketch = (points, width = 3, color = PENCIL) => [0, 1].map(() => line(points.map(([x, y]) => [x + wobble(2.2), y + wobble(2.2)]), color, width))

        // Colors a shape in with one zigzag, like a child holding a crayon on its side.
        function scribble(outline, color, width, gap, angle = -0.7){
            const [cos, sin] = [Math.cos(angle), Math.sin(angle)]
            const turned = trace(outline, { shake: 0 }).map(([x, y]) => [x * cos + y * sin, y * cos - x * sin])
            const rows = turned.map(point => point[1])
            const zigzag = []
            for(let row = Math.min(...rows) + gap / 2; row < Math.max(...rows); row += gap){
                const near = turned.filter(point => Math.abs(point[1] - row) <= Math.max(6, gap / 2)).map(point => point[0])
                if(near.length > 1){
                    const ends = [Math.min(...near) + width / 2, Math.max(...near) - width / 2]
                    zigzag.push(...(zigzag.length % 4 === 0 ? ends : ends.reverse()).map(x => [x + wobble(3), row + wobble(2)]))
                }
            }
            return line(zigzag.map(([x, y]) => [x * cos - y * sin, x * sin + y * cos]), color, width, { curved: false })
        }

        function round(x, y, radiusX, radiusY = radiusX, turns = 1.06, from = -2){
            const count = Math.round(turns * 12)
            return Array.from({ length: count + 1 }, (_, i) => {
                const angle = from + i / 12 * Math.PI * 2
                return [x + Math.cos(angle) * radiusX, y + Math.sin(angle) * radiusY]
            })
        }

        function add(x, y, strokes){
            const list = strokes.flat()
            const length = list.reduce((sum, stroke) => sum + stroke.path.length * 7, 0)
            const duration = Math.min(LONGEST_ITEM_MS, Math.max(SHORTEST_ITEM_MS, length / PEN_SPEED))
            const start = FIRST_STROKE_MS + (x * 0.55 + y) / (PAGE_WIDTH * 0.55 + PAGE_HEIGHT) * SWEEP_MS
            const steps = list.reduce((sum, stroke) => sum + stroke.path.length, 0)
            let done = 0
            for(const stroke of list){
                items.push({ ...stroke, start: start + done / steps * duration, duration: stroke.path.length / steps * duration })
                done += stroke.path.length
            }
        }

        // Each line is centered on the sheet.
        function write(text, y, height, colors){
            const scale = height / 100
            const gap = 25
            const width = Array.from(text).reduce((sum, name) => sum + LETTERS[name].width + gap, -gap)
            let left = (PAGE_WIDTH - width * scale) / 2
            Array.from(text).forEach((name, index) => {
                const { width, paths } = LETTERS[name]
                const tilt = wobble(0.05)
                const drop = wobble(8)
                const place = ([px, py]) => [left + (px - (py - 50) * tilt) * scale, y + drop + (py + px * tilt) * scale]
                add(left, y, paths.map(path => line(path.map(place), colors[index % colors.length], 19 * scale)))
                left += (width + gap) * scale
            })
        }

        function cloud(x, y, size){
            const outline = [[-70, 22], [-88, 2], [-66, -18], [-46, -16], [-30, -44], [6, -48], [26, -24], [54, -32], [78, -10], [80, 14], [60, 24], [0, 26], [-70, 22]]
                .map(([px, py]) => [x + px * size, y + py * size])
            add(x - 80 * size, y, [scribble(outline, SKY, 9, 13), sketch(outline)])
        }

        function palm(top, base, size, fronds){
            const bend = [top[0] * 0.75 + base[0] * 0.25 + 12 * size, (top[1] + base[1]) / 2]
            const side = (shift, spread) => [[top[0] + shift * 0.7, top[1]], [bend[0] + shift, bend[1]], [base[0] + shift * spread, base[1]]]
            const half = 13 * size
            const [left, right] = [trace(side(-half, 1.7), { shake: 0 }), trace(side(half, 1.7), { shake: 0 })]
            const bark = []
            const rings = []
            for(let i = 1; i < left.length - 1; i += 1){
                bark.push(i % 2 === 0 ? left[i] : right[i])
                if(i % 6 === 0){
                    rings.push(line([left[i], [(left[i][0] + right[i][0]) / 2, left[i][1] + 7 * size], right[i]], PENCIL, 2.5))
                }
            }
            add(top[0], top[1] + 60, [line(bark, TRUNK, 13 * size, { curved: false }), sketch(side(-half, 1.7)), sketch(side(half, 1.7)), rings])

            fronds.forEach(([angle, reach, droop], index) => {
                const spine = Array.from({ length: 13 }, (_, i) => {
                    const t = i / 12
                    return [top[0] + Math.cos(angle) * reach * size * t, top[1] + Math.sin(angle) * reach * size * t + droop * size * t * t]
                })
                const blades = spine.slice(1).flatMap(([x, y], i) => {
                    const [fromX, fromY] = spine[i]
                    const length = Math.hypot(x - fromX, y - fromY)
                    const spread = 25 * size * Math.sin(Math.PI * (0.12 + 0.86 * (i + 1) / 12)) ** 0.7
                    const [acrossX, acrossY] = [-(y - fromY) / length * spread, (x - fromX) / length * spread]
                    return [[x + acrossX, y + acrossY], [x - acrossX, y - acrossY]]
                })
                add(top[0] - 60 + index * 24, top[1] - 60, [line(blades, index % 2 === 0 ? MINT : '#b9e6ae', 9 * size, { curved: false }), line(spine, LEAF, 4.5)])
            })
            add(top[0] + 40, top[1] + 60, [[-20, 14], [18, 20], [0, 34]].map(([x, y]) => coconut(top[0] + x * size, top[1] + y * size, 16 * size)))
        }

        // Plain husk marks only: three dots on a coconut look like a face.
        function coconut(x, y, radius){
            return [
                scribble(round(x, y, radius), COCONUT, radius * 0.36, radius * 0.4),
                sketch(round(x, y, radius)),
                line([[x - radius * 0.5, y - radius * 0.2], [x - radius * 0.3, y - radius * 0.55], [x + radius * 0.05, y - radius * 0.68]], MILK, Math.max(3, radius * 0.13))
            ].flat()
        }

        const sun = [128, 118]
        add(40, 30, [
            line(Array.from({ length: 40 }, (_, i) => [sun[0] + Math.cos(i * 0.62) * (4 + i * 1.25), sun[1] + Math.sin(i * 0.62) * (4 + i * 1.25)]), SUN, 11),
            sketch(round(...sun, 57), 3, '#f0b85a'),
            Array.from({ length: 11 }, (_, i) => {
                const angle = -2.4 + i / 11 * Math.PI * 2
                return line([[74, 0], [i % 2 === 0 ? 104 : 94, 0]].map(([reach]) => [sun[0] + Math.cos(angle) * reach, sun[1] + Math.sin(angle) * reach]), PEACH, 8)
            })
        ])
        cloud(430, 105, 0.95)
        cloud(1130, 125, 1.15)
        for(const [x, y] of [[700, 96], [776, 126], [850, 82]]){
            add(x, y, [sketch([[x - 22, y - 6], [x - 10, y - 14], [x, y], [x + 11, y - 15], [x + 24, y - 8]])])
        }

        write('KOKONUT', 268, 110, [PEACH, SUN, MINT, PINK, SKY, LAVENDER, PEACH])
        write('STUDIO', 423, 110, [SKY, PINK, SUN, LAVENDER, MINT, PEACH])

        // The shore reaches past the sheet for windows wider than the drawing.
        const across = (y, height, length) => Array.from({ length: 22 }, (_, i) => [-150 + i * 80, y + (i % 2 === 0 ? -height : height) + wobble(length)])
        add(0, 600, [line(across(655, 9, 2), SKY, 10), line(across(684, 8, 2), SEA, 10)])
        add(0, 690, [line(Array.from({ length: 116 }, (_, i) => [-160 + i * 15 + (i % 2 === 0 ? 40 : 0), (i % 2 === 0 ? 734 : 880) + wobble(5)]), SAND, 19, { curved: false }), line(across(722, 5, 2), '#eec98d', 4)])

        palm([134, 372], [112, 770], 1, [[-2.75, 120, 90], [-2.2, 120, 60], [-1.5, 105, 10], [-0.85, 120, 55], [-0.35, 118, 95], [0.35, 80, 90], [2.8, 90, 90]])
        palm([1256, 474], [1276, 780], 0.86, [[-2.75, 130, 90], [-2.2, 125, 55], [-1.55, 110, 10], [-0.85, 125, 55], [-0.35, 125, 95], [0.3, 85, 90], [2.8, 90, 90]])

        add(330, 750, coconut(352, 768, 34))
        add(400, 770, coconut(420, 788, 27))
        const star = Array.from({ length: 11 }, (_, i) => {
            const reach = i % 2 === 0 ? 31 : 14
            return [612 + Math.cos(i * Math.PI / 5 - 1.45) * reach, 794 + Math.sin(i * Math.PI / 5 - 1.45) * reach]
        })
        add(590, 780, [scribble(star, PINK, 8, 9), line(star, PENCIL, 3, { curved: false })])

        // Half a coconut with a straw and a paper umbrella.
        const cup = [[772, 752], [780, 792], [812, 818], [848, 818], [880, 792], [888, 752]]
        const shade = [[868, 706], [880, 676], [914, 662], [946, 676], [954, 712]]
        add(780, 750, [
            scribble([...cup, cup[0]], COCONUT, 12, 13),
            sketch(cup),
            line(round(830, 752, 44, 9, 1.1), MILK, 16),
            sketch(round(830, 752, 58, 17)),
            line([[812, 752], [796, 690], [770, 678]], PINK, 9, { curved: false }),
            line([[858, 750], [908, 666]], PENCIL, 4),
            scribble([...shade, shade[0]], LAVENDER, 9, 10),
            sketch([...shade, [910, 700], shade[0]])
        ])
        for(const [x, y, color] of [[1010, 790, PEACH], [1070, 818, LAVENDER], [520, 822, SKY]]){
            add(x, y, [line(round(x, y, 13, 10, 1.6), color, 7)])
        }
        return items
    }

    // Crayon wax skips the hollows of the paper. A fixed grain keeps overlapping steps invisible.
    function createCrayon(context, color){
        const size = 160
        const tile = document.createElement('canvas')
        tile.width = size
        tile.height = size
        const paint = tile.getContext('2d')
        paint.fillStyle = color
        paint.fillRect(0, 0, size, size)
        const grain = paint.getImageData(0, 0, size, size)
        for(let i = 3; i < grain.data.length; i += 4){
            const wax = Math.random()
            grain.data[i] = wax < 0.13 ? 0 : wax < 0.3 ? 130 : 255
        }
        paint.putImageData(grain, 0, 0)
        return context.createPattern(tile, 'repeat')
    }

    // Returns a function that stops the drawing and frees it. A still scene shows the finished picture at once.
    function playScene(stage, startedAt, { still = false } = {}){
        const canvas = document.createElement('canvas')
        const context = canvas.getContext('2d', { alpha: false })
        if(context == null){
            return () => {}
        }
        stage.append(canvas)
        const dpr = Math.min(MAX_DPR, window.devicePixelRatio || 1)
        canvas.width = Math.round(canvas.clientWidth * dpr)
        canvas.height = Math.round(canvas.clientHeight * dpr)
        context.fillStyle = PAPER
        context.fillRect(0, 0, canvas.width, canvas.height)
        const scale = Math.min(canvas.width / PAGE_WIDTH, canvas.height / PAGE_HEIGHT)
        context.setTransform(scale, 0, 0, scale, (canvas.width - PAGE_WIDTH * scale) / 2, canvas.height - PAGE_HEIGHT * scale)
        context.lineCap = 'round'
        context.lineJoin = 'round'

        const crayons = new Map()
        let strokes = buildDrawing().map(stroke => ({ ...stroke, drawn: 0 }))
        let frame = null

        function draw(time){
            for(const stroke of strokes){
                const end = Math.floor(Math.min(1, (time - stroke.start) / stroke.duration) * (stroke.path.length - 1))
                if(end <= stroke.drawn){
                    continue
                }
                if(!crayons.has(stroke.color)){
                    crayons.set(stroke.color, createCrayon(context, stroke.color))
                }
                context.strokeStyle = crayons.get(stroke.color)
                context.lineWidth = stroke.width
                context.beginPath()
                context.moveTo(...stroke.path[stroke.drawn])
                for(let i = stroke.drawn + 1; i <= end; i += 1){
                    context.lineTo(...stroke.path[i])
                }
                context.stroke()
                stroke.drawn = end
            }
            strokes = strokes.filter(stroke => stroke.drawn < stroke.path.length - 1)
        }

        function step(now){
            draw(now - startedAt)
            frame = strokes.length > 0 ? window.requestAnimationFrame(step) : null
        }

        if(still){
            draw(Infinity)
        } else {
            frame = window.requestAnimationFrame(step)
        }

        return () => {
            window.cancelAnimationFrame(frame)
            // Frees the drawing now instead of at some later garbage collection.
            canvas.width = 0
            canvas.height = 0
            canvas.remove()
        }
    }

    window.egoverseStartupScene = Object.freeze({ buildDrawing, playScene })
})()
