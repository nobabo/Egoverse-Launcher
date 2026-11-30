export function requiredModPolicy(source, fallback = true) {
    if (source?.required === undefined) return fallback
    if (typeof source.required !== 'boolean') throw new Error('Mod required policy must be a boolean')
    return source.required
}

export function modManifestEntry(file) {
    return {
        path: file.targetPath,
        kind: file.kind,
        required: requiredModPolicy(file),
        size: file.size,
        sha256: file.sha256,
        title: file.title ?? file.slug ?? file.targetPath,
        projectUrl: file.sourceType === 'bundled' ? file.updateRepository
            : file.projectId ? `https://modrinth.com/mod/${encodeURIComponent(file.projectId)}` : null
    }
}
