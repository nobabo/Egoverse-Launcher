import { el, iconImage } from '../components/dom.js'

const LAUNCHER_EDITION = 'EGOVERSE 26.3'
const PARTICLE_COUNT = 9

function menuButton(className, label, icon, { id, navTarget, disabled = false, title = label } = {}){
    return el('button', {
        className: `menu-button ${className}`,
        dataset: { navTarget },
        attrs: { id, type: 'button', title, 'aria-label': label, disabled: disabled ? '' : null }
    },
        iconImage(`./assets/${icon}.svg`),
        el('span', { text: label })
    )
}

function buildOrb(){
    const particles = Array.from({ length: PARTICLE_COUNT }, (_, index) =>
        el('span', { className: `launcher-menu__particle launcher-menu__particle--${index + 1}` })
    )

    return el('div', { className: 'launcher-menu__orb' },
        el('div', { className: 'launcher-menu__orb-grid' }),
        el('div', { className: 'launcher-menu__orb-ring' }),
        el('div', { className: 'launcher-menu__orb-ring launcher-menu__orb-ring--dashed' }),
        ...particles,
        el('div', { className: 'launcher-menu__block-stage' },
            el('div', { className: 'launcher-menu__block-glow' }),
            el('div', { className: 'launcher-menu__block-float' },
                el('img', {
                    className: 'launcher-menu__block',
                    attrs: { src: './assets/launcher-block.svg', alt: '', width: 240, height: 270, draggable: 'false' }
                })
            )
        )
    )
}

export function getLandingLaunchProgress(state){
    if(state.bootstrap.serverManifest == null){
        return { label: '서버 정보를 불러오지 못했습니다.' }
    }
    if(state.pendingAction === 'sign-in'){
        return { label: 'Microsoft 계정 연결 중' }
    }
    return state.launchProgress
}

export function renderLandingView(state){
    const { serverManifest, authSummary } = state.bootstrap
    const busy = state.pendingAction != null
    const running = state.minecraftProcessId != null
    const playLabel = running ? '게임 종료' : '플레이'
    const playTitle = running || authSummary.signedIn ? playLabel : 'Microsoft 계정을 연결하고 플레이'

    return el('section', { className: 'launcher-menu', attrs: { 'aria-label': '에고버스 메인 메뉴' } },
        el('div', { className: 'launcher-menu__art', attrs: { 'aria-hidden': 'true' } }, buildOrb()),
        el('div', { className: 'launcher-menu__content' },
            el('div', { className: 'launcher-menu__main' },
                el('div', { className: 'launcher-menu__heading' },
                    el('p', { className: 'launcher-menu__eyebrow', text: LAUNCHER_EDITION }),
                    el('h1', { className: 'launcher-menu__title', text: serverManifest?.name || '에고버스' })
                ),
                el('nav', { className: 'launcher-menu__actions', attrs: { 'aria-label': '게임 메뉴' } },
                    menuButton('menu-button--play', playLabel, running ? 'stop' : 'play', {
                        id: 'landing-login-button', title: playTitle, disabled: busy || serverManifest == null
                    }),
                    el('div', { className: 'launcher-menu__secondary' },
                        menuButton('menu-button--secondary', '설정', 'settings', { navTarget: 'settings', disabled: busy }),
                        menuButton('menu-button--secondary', '모드', 'mods', { id: 'landing-mods-button', navTarget: 'mods', disabled: busy })
                    )
                )
            ),
            el('footer', { className: 'launcher-menu__footer' },
                el('nav', { className: 'launcher-menu__links', attrs: { 'aria-label': '서버 정보' } },
                    menuButton('menu-button--link', '공지사항', 'notice', { navTarget: 'notices', disabled: busy }),
                    menuButton('menu-button--link', '개발사', 'developer', { navTarget: 'developer', disabled: busy })
                )
            )
        )
    )
}
