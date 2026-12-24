import { el } from '../components/dom.js'
import { viewHeader } from '../components/terminal.js'

function compatibleMinecraftVersion(value){
    return (typeof value === 'string' && value.trim()) || '26.3'
}

export function modrinthModsUrl(minecraftVersion){
    const url = new URL('https://modrinth.com/discover/mods')
    url.searchParams.set('v', compatibleMinecraftVersion(minecraftVersion))
    url.searchParams.set('g', 'categories:fabric')
    return url.toString()
}

function modRow(mod, state, index){
    const pending = state.modPendingFile === mod.fileName
    const locked = mod.required || !state.modsCanModify || state.minecraftProcessId != null
        || state.pendingAction != null || state.modsLoading
    const actionLabel = `${mod.name} ${mod.enabled ? '비활성화' : '활성화'}`
    const tooltipId = mod.required ? `mod-required-tooltip-${index}` : null
    const projectUrl = safeModProjectUrl(mod.projectUrl)
    const authors = Array.isArray(mod.authors) && mod.authors.length ? mod.authors.join(', ') : '개발자 정보 없음'
    const icon = typeof mod.icon === 'string' && /^data:image\/(png|jpeg|gif|webp);base64,[A-Za-z0-9+/=]+$/.test(mod.icon)
        ? mod.icon : './assets/mods.svg'
    const toggle = el('button', {
        className: 'mod-switch',
        dataset: { modFile: mod.fileName },
        attrs: {
            type: 'button', role: 'switch', title: mod.required ? null : actionLabel,
            'aria-label': mod.required ? `${mod.name} · 필수 모드, 비활성화 불가` : actionLabel,
            'aria-describedby': tooltipId,
            'aria-checked': String(mod.enabled), disabled: locked ? '' : null
        }
    },
        el('span', { className: 'mod-switch__track', attrs: { 'aria-hidden': 'true' } },
            el('span', { className: 'mod-switch__thumb' })
        ),
        el('span', { text: pending ? '변경 중' : mod.enabled ? '활성화' : '비활성화' })
    )
    return el('li', { className: `mod-row${mod.enabled ? '' : ' mod-row--disabled'}` },
        el(projectUrl ? 'button' : 'div', {
            className: `mod-row__details${projectUrl ? ' mod-row__link' : ''}`,
            dataset: { externalUrl: projectUrl },
            attrs: projectUrl ? { type: 'button', title: `${mod.name} 원본 모드 사이트 열기`, 'aria-label': `${mod.name} 원본 모드 사이트 열기` } : {}
        },
            el('img', { className: 'mod-row__icon', attrs: { src: icon, alt: '', width: 44, height: 44, loading: 'lazy', decoding: 'async' },
                props: { onerror(event){
                    if(event.currentTarget.getAttribute('src') !== './assets/mods.svg'){
                        event.currentTarget.src = './assets/mods.svg'
                    }
                } }
            }),
            el('span', { className: 'mod-row__copy' },
            el('span', { className: 'mod-row__heading' },
                el('strong', { className: 'mod-row__name', text: mod.name }),
                mod.required ? el('span', { className: 'mod-row__badge', text: '필수' }) : null,
                !mod.managed ? el('span', { className: 'mod-row__badge mod-row__badge--local', text: '직접 추가' }) : null
            ),
            el('span', { className: 'mod-row__file', text: `${mod.version ? `${mod.version} · ` : ''}${authors}` })
            )
        ),
        mod.required ? el('span', { className: 'mod-switch-wrap' },
            toggle,
            el('span', { className: 'mod-switch__tooltip', text: '필수 지정 모드입니다!', attrs: { id: tooltipId, role: 'tooltip' } })
        ) : toggle
    )
}

function safeModProjectUrl(value){
    try {
        const url = new URL(value)
        const trusted = ['modrinth.com', 'github.com'].some(host => url.hostname === host || url.hostname.endsWith(`.${host}`))
        return url.protocol === 'https:' && trusted && !url.username && !url.password && !url.port ? url.toString() : null
    } catch {
        return null
    }
}

export function renderModsView(state){
    const mods = state.mods ?? []
    const busy = state.pendingAction != null
    const running = state.minecraftProcessId != null || (state.mods != null && !state.modsCanModify && !state.modsError)
    const query = state.modSearch.trim().toLocaleLowerCase()
    const filtered = mods.filter(mod => `${mod.name} ${mod.fileName} ${mod.version ?? ''} ${(mod.authors ?? []).join(' ')}`.toLocaleLowerCase().includes(query))
    const enabledCount = mods.filter(mod => mod.enabled).length
    const version = compatibleMinecraftVersion(state.bootstrap.serverManifest?.minecraftVersion)
    let emptyMessage = '설치된 모드가 없습니다. 모드린스에서 모드를 찾아 추가할 수 있습니다.'
    if(state.modsLoading && state.mods == null){
        emptyMessage = '설치된 모드를 불러오는 중입니다.'
    } else if(state.modsError && state.mods == null){
        emptyMessage = '모드 목록을 불러오지 못했습니다. 새로고침을 눌러 다시 시도해 주세요.'
    } else if(query){
        emptyMessage = '검색 결과가 없습니다.'
    }

    return el('section', { className: 'terminal-view mods-view' },
        viewHeader('모드', '// MODS'),
        el('article', { className: 'mods-add' },
            el('div', { className: 'mods-add__copy' },
                el('h3', { text: '모드 추가' }),
                el('p', { text: `${version} 패브릭 모드만 적용 가능합니다!` }),
                el('p', { text: '모드린스에서 다운로드하면 게임 폴더에 자동으로 추가됩니다.' })
            ),
            el('div', { className: 'mods-actions' },
                el('button', {
                    className: 'primary-button', text: '모드 폴더 열기',
                    dataset: { managedDirectory: 'mods' }, attrs: { type: 'button', disabled: busy ? '' : null }
                }),
                el('button', {
                    className: 'secondary-button', text: '모드린스에서 찾기',
                    dataset: { modrinthUrl: modrinthModsUrl(version) },
                    attrs: { id: 'mods-modrinth-button', type: 'button', disabled: busy ? '' : null }
                })
            )
        ),
        el('div', { className: 'mods-toolbar' },
            el('div', { className: 'mods-summary', attrs: { 'aria-live': 'polite' } },
                el('strong', { text: `전체 ${mods.length}` }),
                el('span', { text: `활성화 ${enabledCount} · 비활성화 ${mods.length - enabledCount}` })
            ),
            el('button', {
                className: 'secondary-button', text: state.modsLoading ? '불러오는 중' : '새로고침',
                attrs: { id: 'mods-refresh-button', type: 'button', disabled: busy || state.modsLoading ? '' : null }
            })
        ),
        el('label', { className: 'mods-search' },
            el('span', { className: 'field-label', text: '모드 검색' }),
            el('input', {
                attrs: { id: 'mods-search-input', type: 'search', placeholder: '모드 또는 개발자 이름으로 검색', autocomplete: 'off' },
                props: { value: state.modSearch }
            })
        ),
        el('p', { className: 'mods-help', text: running
            ? '게임 실행 또는 준비 중에는 모드를 변경할 수 없습니다. 게임을 종료한 뒤 변경해 주세요.'
            : '필수 모드는 관리자가 지정하며 끌 수 없습니다. 모드를 끌 때는 함께 사용하는 모드의 의존성도 확인해 주세요.' }),
        el('p', { className: 'mods-feedback mods-feedback--error', text: state.modsError ?? '', attrs: { role: 'alert', hidden: state.modsError ? null : '' } }),
        el('p', { className: 'mods-feedback', text: state.modsNotice, attrs: { role: 'status' } }),
        el('p', {
            className: state.modrinthDownload?.status === 'error' ? 'mods-feedback mods-feedback--error' : 'mods-feedback',
            text: state.modrinthDownload?.message,
            attrs: { id: 'mods-download-status', role: 'status' }
        }),
        el('div', { attrs: { 'aria-busy': String(state.modsLoading), 'aria-label': '설치된 모드 목록' } },
            filtered.length > 0
                ? el('ul', { className: 'mods-list' }, filtered.map((mod, index) => modRow(mod, state, index)))
                : el('p', { className: 'mods-empty', text: emptyMessage, attrs: { role: 'status' } })
        )
    )
}
