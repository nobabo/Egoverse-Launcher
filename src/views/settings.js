import { el, iconImage } from '../components/dom.js'
import { viewHeader } from '../components/terminal.js'
import { currentSettingsValues, hasUnsavedSettings, memorySliderRange } from '../services/settings-form.js'

const GAME_RESOLUTION_OPTIONS = [
    { value: 'default', label: '기본값' },
    { value: '1280x720', label: '1280 x 720' },
    { value: '1366x768', label: '1366 x 768' },
    { value: '1600x900', label: '1600 x 900' },
    { value: '1920x1080', label: '1920 x 1080' },
    { value: '2560x1440', label: '2560 x 1440' }
]

function settingsSelect(id, name, value, options) {
    const selected = options.find((option) => option.value === value) ?? options[0]
    return el(
        'div',
        { className: 'custom-select' },
        el(
            'select',
            {
                className: 'custom-select__native',
                attrs: { id, name, tabindex: '-1', 'aria-hidden': 'true' }
            },
            options.map((option) =>
                el('option', {
                    text: option.label,
                    attrs: { value: option.value, selected: option === selected ? '' : null }
                })
            )
        ),
        el(
            'button',
            {
                className: 'custom-select__trigger',
                attrs: {
                    type: 'button',
                    'aria-label': '게임 화면 크기',
                    'aria-haspopup': 'listbox',
                    'aria-expanded': 'false',
                    'aria-controls': `${id}-options`
                }
            },
            el('span', { className: 'custom-select__value', text: selected?.label ?? '' }),
            el('span', { className: 'custom-select__caret', attrs: { 'aria-hidden': 'true' } })
        ),
        el(
            'div',
            {
                className: 'custom-select__menu',
                attrs: { id: `${id}-options`, role: 'listbox', 'aria-label': '게임 화면 크기', hidden: '' }
            },
            options.map((option) =>
                el('button', {
                    className: 'custom-select__option',
                    text: option.label,
                    attrs: { type: 'button', role: 'option', 'aria-selected': String(option === selected) },
                    dataset: { value: option.value }
                })
            )
        )
    )
}

function settingsSection(title, ...children) {
    return el(
        'section',
        { className: 'settings-section' },
        el('h3', { className: 'settings-section__title', text: title }),
        ...children
    )
}

function settingRow({ title, description, forId }, control) {
    return el(
        'div',
        { className: 'setting-row' },
        el(
            'div',
            { className: 'setting-row__copy' },
            el(forId ? 'label' : 'span', { className: 'setting-row__title', text: title, attrs: { for: forId } }),
            el('p', { className: 'settings-help', text: description })
        ),
        control
    )
}

function memoryStepButton(step, label, symbol) {
    return el('button', {
        className: 'memory-stepper__button',
        text: symbol,
        dataset: { memoryStep: step },
        attrs: { type: 'button', 'aria-label': label, title: label }
    })
}

function memorySetting(bootstrap, memoryAllocation) {
    const range = memorySliderRange(bootstrap, memoryAllocation)
    return el(
        'div',
        { className: 'setting-item' },
        settingRow(
            {
                title: '메모리 할당',
                description: '게임이 사용할 수 있는 최대 램 용량입니다.',
                forId: 'memory-allocation-input'
            },
            el(
                'div',
                { className: 'memory-stepper' },
                memoryStepButton(-1, '1GB 줄이기', '−'),
                el('input', {
                    className: 'memory-stepper__input',
                    attrs: {
                        id: 'memory-allocation-input',
                        name: 'memoryAllocation',
                        type: 'number',
                        min: range.minimum,
                        max: '128',
                        step: '1',
                        required: ''
                    },
                    props: { value: memoryAllocation }
                }),
                el('span', { className: 'memory-stepper__unit', text: 'GB', attrs: { 'aria-hidden': 'true' } }),
                memoryStepButton(1, '1GB 늘리기', '+')
            )
        ),
        el(
            'div',
            {
                className: 'memory-slider',
                style: { '--memory-fill': range.fill, '--memory-recommended': range.recommendedOffset }
            },
            el('input', {
                className: 'memory-slider__input',
                attrs: {
                    id: 'memory-allocation-slider',
                    type: 'range',
                    min: range.minimum,
                    max: range.maximum,
                    step: '1',
                    value: range.value,
                    'aria-label': '메모리 할당(GB)'
                }
            }),
            el(
                'div',
                { className: 'memory-slider__scale', attrs: { 'aria-hidden': 'true' } },
                el('span', { text: `${range.minimum}GB` }),
                el('span', { className: 'memory-slider__recommended', text: `권장 ${range.recommended}GB` }),
                el('span', { text: `${range.maximum}GB` })
            )
        )
    )
}

function folderButton(kind, title, description) {
    const label = `${title} 폴더 열기`
    return el(
        'button',
        {
            className: 'folder-button',
            dataset: { managedDirectory: kind },
            attrs: { type: 'button', 'aria-label': label, title: label }
        },
        iconImage('./assets/folder.svg'),
        el(
            'span',
            { className: 'folder-button__copy' },
            el('strong', { text: title }),
            el('span', { className: 'settings-help', text: description })
        )
    )
}

function argumentsField(id, name, title, value, example) {
    return el(
        'label',
        { className: 'field' },
        el('span', { className: 'field-label', text: title }),
        el('textarea', {
            attrs: { id, name, rows: '3', spellcheck: 'false', placeholder: example },
            props: { value }
        })
    )
}

export function renderSettingsView(state) {
    const values = currentSettingsValues(state)
    const dirty = hasUnsavedSettings(state)

    return el(
        'section',
        { className: 'terminal-view page-view settings-view' },
        viewHeader('환경설정', '// SETTINGS'),
        el(
            'form',
            { className: 'settings-form', attrs: { id: 'settings-form' } },
            settingsSection(
                '게임 실행',
                el(
                    'div',
                    { className: 'page-card' },
                    memorySetting(state.bootstrap, values.memoryAllocation),
                    el(
                        'div',
                        { className: 'setting-item' },
                        settingRow(
                            { title: '게임 화면 크기', description: '게임을 켤 때 적용할 창 크기입니다.' },
                            settingsSelect(
                                'game-resolution-select',
                                'gameResolution',
                                values.gameResolution,
                                GAME_RESOLUTION_OPTIONS
                            )
                        )
                    )
                )
            ),
            settingsSection(
                '폴더 열기',
                el(
                    'div',
                    { className: 'folder-buttons' },
                    folderButton('profile', '프로필', '게임 데이터와 설정'),
                    folderButton('logs', '로그', '런처 실행 기록'),
                    folderButton('screenshots', '스크린샷', '게임에서 찍은 사진')
                )
            ),
            el(
                'details',
                {
                    className: 'advanced-settings page-card',
                    attrs: { id: 'advanced-settings', open: state.settingsAdvancedOpen ? '' : null }
                },
                el(
                    'summary',
                    {},
                    el(
                        'span',
                        { className: 'setting-row__copy' },
                        el('span', { className: 'setting-row__title', text: '고급 설정' }),
                        el('span', { className: 'settings-help', text: '실행 인자를 직접 추가합니다.' })
                    )
                ),
                el(
                    'div',
                    { className: 'advanced-settings__body' },
                    argumentsField(
                        'extra-jvm-args-input',
                        'extraJvmArgs',
                        '추가 JVM 인자',
                        values.extraJvmArgs,
                        '-XX:MaxGCPauseMillis=200'
                    ),
                    argumentsField(
                        'extra-game-args-input',
                        'extraGameArgs',
                        '추가 게임 인자',
                        values.extraGameArgs,
                        '--fullscreen'
                    ),
                    el('p', { className: 'settings-help', text: '한 줄에 하나씩 입력하세요. JVM은 메모리·GC 설정만, 게임은 --fullscreen, --disableMultiplayer, --disableChat만 허용됩니다.' })
                )
            )
        ),
        el(
            'footer',
            { className: `settings-actions${dirty ? ' settings-actions--dirty' : ''}`, attrs: { id: 'settings-actions' } },
            el('p', {
                className: 'settings-actions__status',
                text: settingsStatusText(dirty),
                attrs: { id: 'settings-status', role: 'status' }
            }),
            el('button', {
                className: 'secondary-button settings-reset-button',
                text: '초기화',
                attrs: { id: 'settings-reset-button', type: 'button', title: '모든 설정을 기본값으로 되돌리기' }
            }),
            el('button', {
                className: 'primary-button',
                text: '저장',
                attrs: { id: 'settings-save-button', type: 'submit', form: 'settings-form', disabled: dirty ? null : '' }
            })
        )
    )
}

export function settingsStatusText(dirty) {
    return dirty ? '저장하지 않은 변경사항이 있습니다.' : '변경사항이 없습니다.'
}
