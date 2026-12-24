export const DEFAULT_RAM_GB = 8
export const DEFAULT_GAME_RESOLUTION = 'default'

const MEMORY_SLIDER_MAX_GB = 32

export function parseArgumentLines(value){
    return String(value ?? '')
        .split(/\r?\n/)
        .map(argument => argument.trim())
        .filter(Boolean)
}

function joinArguments(values){
    return Array.isArray(values) ? values.join('\n') : ''
}

function toGigabytes(megabytes, fallbackGb, round = Math.round){
    return Number.isFinite(megabytes) ? Math.max(1, round(megabytes / 1024)) : fallbackGb
}

export function memoryLimits(bootstrap){
    const java = bootstrap?.serverManifest?.java
    return {
        minimum: toGigabytes(java?.minimumRamMb, 4, Math.ceil),
        recommended: toGigabytes(java?.recommendedRamMb, DEFAULT_RAM_GB)
    }
}

export function memorySliderRange(bootstrap, memoryAllocation){
    const { minimum, recommended } = memoryLimits(bootstrap)
    const maximum = Math.max(MEMORY_SLIDER_MAX_GB, recommended)
    const parsed = Number.parseInt(memoryAllocation, 10)
    const value = Math.min(maximum, Math.max(minimum, Number.isFinite(parsed) ? parsed : minimum))
    const position = gigabytes => (gigabytes - minimum) / (maximum - minimum)
    return { minimum, maximum, recommended, value, fill: position(value), recommendedOffset: position(recommended) }
}

// Form values stay as raw strings so an unfinished edit survives a re-render.
export function savedSettingsValues(state){
    const settings = state.bootstrap.userConfig.settings
    return {
        memoryAllocation: String(toGigabytes(settings.maxRamMb, DEFAULT_RAM_GB)),
        gameResolution: settings.gameResolution ?? DEFAULT_GAME_RESOLUTION,
        extraJvmArgs: joinArguments(settings.extraJvmArgs),
        extraGameArgs: joinArguments(settings.extraGameArgs)
    }
}

export function currentSettingsValues(state){
    return state.settingsDraft ?? savedSettingsValues(state)
}

export function hasUnsavedSettings(state){
    if(state.settingsDraft == null){
        return false
    }
    const normalize = values => JSON.stringify([
        values.memoryAllocation.trim(),
        values.gameResolution,
        parseArgumentLines(values.extraJvmArgs),
        parseArgumentLines(values.extraGameArgs)
    ])
    return normalize(state.settingsDraft) !== normalize(savedSettingsValues(state))
}
