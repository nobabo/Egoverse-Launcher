import { el, iconImage } from '../components/dom.js'
import { buildLaunchProgress } from '../components/launch-progress.js'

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

function orbit(name){
    return el('div', { className: `launcher-menu__orbit-drift launcher-menu__orbit-drift--${name}` },
        el('div', { className: `launcher-menu__orbit launcher-menu__orbit--${name}` },
            el('span', { className: 'launcher-menu__orbit-runner' })
        )
    )
}

export function renderLandingView(state){
    const { serverManifest, authSummary } = state.bootstrap
    const busy = state.pendingAction != null
    const running = state.minecraftProcessId != null
    const playLabel = running ? '게임 종료' : '플레이'
    const playTitle = running || authSummary.signedIn ? playLabel : 'Microsoft 계정을 연결하고 플레이'
    let status = state.launchProgress
    if(serverManifest == null){
        status = { label: '서버 정보를 불러오지 못했습니다.' }
    } else if(state.pendingAction === 'sign-in'){
        status = { label: 'Microsoft 계정 연결 중' }
    }

    return el('section', { className: 'launcher-menu', attrs: { 'aria-label': '에고버스 메인 메뉴' } },
        el('div', { className: 'launcher-menu__content' },
            el('div', { className: 'launcher-menu__heading' },
                el('p', { className: 'launcher-menu__eyebrow', text: 'EGOVERSE' }),
                el('h1', { className: 'launcher-menu__title', text: serverManifest?.name || '에고버스' })
            ),
            el('nav', { className: 'launcher-menu__actions', attrs: { 'aria-label': '게임 메뉴' } },
                menuButton('menu-button--play', playLabel, running ? 'stop' : 'play', {
                    id: 'landing-login-button', title: playTitle, disabled: busy || serverManifest == null
                }),
                el('div', { className: 'launcher-menu__secondary' },
                    menuButton('menu-button--secondary', '설정', 'settings', { navTarget: 'settings', disabled: busy }),
                    menuButton('menu-button--secondary', '종료', 'exit', { id: 'landing-exit-button', disabled: busy })
                )
            ),
            el('footer', { className: 'launcher-menu__footer' },
                el('nav', { className: 'launcher-menu__links', attrs: { 'aria-label': '서버 정보' } },
                    menuButton('menu-button--link', '공지사항', 'notice', { navTarget: 'notices', disabled: busy }),
                    menuButton('menu-button--link', '개발사', 'developer', { navTarget: 'developer', disabled: busy })
                )
            )
        ),
        el('div', { className: 'launcher-menu__art', attrs: { 'aria-hidden': 'true' } },
            el('div', { className: 'launcher-menu__scene' },
                orbit('outer'),
                orbit('tilted'),
                orbit('inner'),
                el('img', {
                    className: 'launcher-menu__monogram',
                    attrs: { src: './assets/egoverse-emblem.svg', alt: '', width: 480, height: 480, draggable: 'false' }
                }),
                orbit('front')
            )
        ),
        buildLaunchProgress(status)
    )
}
