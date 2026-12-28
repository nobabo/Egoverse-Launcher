(() => {
    const STORAGE_KEY = 'egoverse.startup-intro.last-boot-session'
    const FALLBACK_BOOT_SESSION_ID = 'legacy-session'
    const MIN_VISIBLE_MS = 5500
    const EXIT_MS = 1350
    const EXIT_INPUT_MS = 900

    const root = document.documentElement
    const forcePreview = new URLSearchParams(window.location.search).get('intro') === 'preview'
    const reducedMotion = window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches ?? false
    const startupSessionId = window.__EGOVERSE_STARTUP__?.bootSessionId
    const bootSessionId = typeof startupSessionId === 'string' && startupSessionId.length > 0
        ? startupSessionId
        : FALLBACK_BOOT_SESSION_ID

    let revealPromise = null
    let stopScene = null
    let startedAt = 0

    function hasSeenIntro(){
        try {
            return window.localStorage.getItem(STORAGE_KEY) === bootSessionId
        } catch {
            return false
        }
    }

    function rememberIntro(){
        try {
            window.localStorage.setItem(STORAGE_KEY, bootSessionId)
        } catch {
            // A disabled WebView storage keeps the intro available on the next launch.
        }
    }

    const shouldPlay = forcePreview || !hasSeenIntro()
    root.classList.add(shouldPlay ? 'startup-intro-active' : 'startup-intro-skipped')

    function setShellInert(inert){
        const shell = document.querySelector('.page-shell')
        if(shell != null){
            shell.inert = inert
        }
    }

    // Animation frames wait for a visible window, so an opening nobody could see is never marked as seen.
    const showStarted = !shouldPlay ? null : new Promise(resolve => {
        document.addEventListener('DOMContentLoaded', () => window.requestAnimationFrame(() => {
            startedAt = performance.now()
            // Resolved first: a drawing that fails must not keep the menu locked.
            resolve()
            stopScene = window.egoverseStartupScene.playScene(document.getElementById('startup-intro'), startedAt, { still: reducedMotion })
        }), { once: true })
    })

    function finishReveal(){
        stopScene?.()
        stopScene = null
        root.classList.remove('startup-intro-active', 'startup-intro-leaving')
        root.classList.add('startup-intro-skipped')
        setShellInert(false)
    }

    function leave(resolve){
        rememberIntro()
        root.classList.add('startup-intro-leaving')
        // The falling sheet has uncovered most of the menu by then, so its buttons work before it ends.
        window.setTimeout(() => setShellInert(false), reducedMotion ? 0 : EXIT_INPUT_MS)
        window.setTimeout(() => {
            finishReveal()
            resolve()
        }, reducedMotion ? 160 : EXIT_MS)
    }

    function revealMain(){
        if(!shouldPlay){
            finishReveal()
            return Promise.resolve()
        }
        if(forcePreview){
            return Promise.resolve()
        }
        revealPromise ??= showStarted.then(() => new Promise(resolve => {
            const minimum = reducedMotion ? 600 : MIN_VISIBLE_MS
            window.setTimeout(() => leave(resolve), Math.max(0, minimum - (performance.now() - startedAt)))
        }))
        return revealPromise
    }

    window.egoverseStartupIntro = Object.freeze({ revealMain })
})()
