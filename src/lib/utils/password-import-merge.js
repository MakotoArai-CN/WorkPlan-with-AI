// Pure helpers for incremental password import.
// No store / crypto access here: callers pass already-decrypted local entries
// ({ id, title, username, password, url, category, notes }) so this stays testable.

const FIELD_ALIASES = {
    title: ['title', '标题', 'name', '名称', 'Title', 'Name', 'Account', 'login_name'],
    username: ['username', '用户名', 'login', 'login_username', 'Username', 'User Name', 'Login', 'email', 'Email', '账号'],
    password: ['password', '密码', 'login_password', 'Password'],
    url: ['url', '网址', 'login_uri', 'URL', 'Url', 'website', 'Website', 'origin_url', 'hostname'],
    category: ['category', '分类', 'folder', 'Folder', 'Group', 'group', 'Category', 'Type'],
    notes: ['notes', '备注', 'note', 'Notes', 'Note', 'extra', 'comments', 'Comments']
};

export const MERGE_FIELDS = ['title', 'username', 'password', 'url', 'category', 'notes'];

export const IMPORT_KIND = Object.freeze({
    NEW: 'new',
    IDENTICAL: 'identical',
    META_DIFF: 'meta_diff',
    PASSWORD_CONFLICT: 'password_conflict'
});

export const RESOLUTION = Object.freeze({
    KEEP_LOCAL: 'keep_local',
    USE_IMPORTED: 'use_imported',
    KEEP_BOTH: 'keep_both',
    MERGE: 'merge'
});

function pick(row, aliases) {
    for (const key of aliases) {
        const value = row?.[key];
        if (value !== undefined && value !== null && String(value).trim() !== '') return String(value);
    }
    return '';
}

/** Map one raw row (CSV/Excel/JSON from any supported manager) to a canonical entry. */
export function normalizeImportRow(row, defaultCategory = '默认') {
    if (!row || typeof row !== 'object') return null;
    const entry = {};
    for (const field of MERGE_FIELDS) entry[field] = pick(row, FIELD_ALIASES[field]);
    if (!entry.title) entry.title = hostOf(entry.url) || entry.username;
    if (!entry.title || !entry.password) return null;
    if (!entry.category) {
        entry.category = defaultCategory;
        // Non-enumerable: marks a filled-in default so it never counts as a diff.
        Object.defineProperty(entry, 'categoryDefaulted', { value: true, enumerable: false });
    }
    return entry;
}

export function hostOf(url) {
    const raw = String(url || '').trim();
    if (!raw) return '';
    try {
        const parsed = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(raw) ? raw : `https://${raw}`);
        return parsed.hostname.toLowerCase().replace(/^www\./, '').replace(/\.$/, '');
    } catch {
        return raw.toLowerCase().replace(/^www\./, '').split(/[/?#]/)[0];
    }
}

function norm(value) {
    return String(value || '').normalize('NFKC').trim().toLowerCase();
}

/** Identity of an account: site + login. Falls back to title when no URL. */
export function dedupeKey(entry) {
    const host = hostOf(entry?.url);
    const user = norm(entry?.username);
    if (!host) return `t:${norm(entry?.title)}|${user}`;
    return user ? `u:${host}|${user}` : `u:${host}|t:${norm(entry?.title)}`;
}

function normUrl(url) {
    const raw = String(url || '').trim();
    if (!raw) return '';
    try {
        const p = new URL(/^[a-z][a-z0-9+.-]*:\/\//i.test(raw) ? raw : `https://${raw}`);
        return `${hostOf(raw)}${p.port ? ':' + p.port : ''}${p.pathname.replace(/\/+$/, '')}${p.search}${p.hash}`;
    } catch {
        return norm(raw).replace(/^[a-z]+:\/\//, '').replace(/^www\./, '').replace(/\/+$/, '');
    }
}

/** Imported value carries no information for this field (empty / defaulted). */
function noInfo(imported, field) {
    if (field === 'password') return false;
    if (field === 'category' && imported?.categoryDefaulted) return true;
    return String(imported?.[field] ?? '').trim() === '';
}

function sameField(a, b, field) {
    if (field === 'url') return normUrl(a) === normUrl(b);
    if (field === 'password') return String(a || '') === String(b || '');
    return String(a || '').trim() === String(b || '').trim();
}

export function diffFields(local, imported) {
    return MERGE_FIELDS.filter(field => !noInfo(imported, field) && !sameField(local?.[field], imported?.[field], field));
}

/**
 * Classify incoming rows against local entries.
 * Identical rows collapse; conflicting variants remain available for explicit selection.
 */
export function classifyImport(localEntries = [], incoming = []) {
    const localByKey = new Map();
    const importedCopiesByKey = new Map();
    for (const entry of localEntries) {
        const key = dedupeKey(entry);
        const matches = localByKey.get(key) || [];
        matches.push(entry);
        localByKey.set(key, matches);
        if (entry.importCopyOf) {
            const copies = importedCopiesByKey.get(entry.importCopyOf) || [];
            copies.push(entry);
            importedCopiesByKey.set(entry.importCopyOf, copies);
        }
    }
    const seen = new Map();
    let duplicatesInFile = 0;
    for (const entry of incoming) {
        if (!entry) continue;
        const key = dedupeKey(entry);
        if (seen.has(key)) duplicatesInFile += 1;
        else seen.set(key, new Map());
        const signature = JSON.stringify([...MERGE_FIELDS.map(field =>
            field === 'url' ? normUrl(entry.url) : entry[field]), !!entry.categoryDefaulted]);
        seen.get(key).set(signature, entry);
    }
    const items = [];
    for (const [key, group] of seen) {
        const locals = localByKey.get(key) || [];
        const canonicalLocals = locals.filter(entry => entry.importCopyOf !== key);
        const localDuplicateCount = Math.max(0, canonicalLocals.length - 1);
        const importedCopies = importedCopiesByKey.get(key) || [];
        const variants = [...group.values()].map(imported => {
            const copy = importedCopies.find(candidate =>
                candidate.title === `${imported.title} (导入)` &&
                MERGE_FIELDS.every(field => field === 'title' || noInfo(imported, field) ||
                    sameField(candidate[field], imported[field], field)));
            if (copy) {
                return { key, kind: IMPORT_KIND.IDENTICAL, imported, local: copy, localMatches: [copy], localDuplicateCount: 0, diff: [] };
            }
            const candidates = canonicalLocals.length ? canonicalLocals : importedCopies;
            if (!candidates.length) {
                return { key, kind: IMPORT_KIND.NEW, imported, local: null, localMatches: [], localDuplicateCount: 0, diff: [] };
            }
            const local = candidates.find(candidate => diffFields(candidate, imported).length === 0) || candidates[0];
            const diff = diffFields(local, imported);
            const kind = !diff.length ? IMPORT_KIND.IDENTICAL : diff.includes('password') ? IMPORT_KIND.PASSWORD_CONFLICT : IMPORT_KIND.META_DIFF;
            return { key, kind, imported, local, localMatches: candidates, localDuplicateCount: Math.max(localDuplicateCount, candidates.length - 1), diff };
        });
        items.push({ ...variants[0], variants });
    }
    const count = kind => items.filter(item => item.kind === kind).length;
    const localDuplicateKeys = items.filter(item => item.localDuplicateCount > 0).length;
    return {
        items,
        summary: {
            total: items.length,
            added: count(IMPORT_KIND.NEW),
            identical: count(IMPORT_KIND.IDENTICAL),
            metaDiff: count(IMPORT_KIND.META_DIFF),
            conflicts: count(IMPORT_KIND.PASSWORD_CONFLICT),
            duplicatesInFile,
            choices: pendingDecisions({ items }).length,
            localDuplicateKeys
        }
    };
}

/** Items the user must decide on (identical rows and new rows need no decision). */
export function pendingDecisions(classification) {
    return classification.items.filter(item =>
        item.kind === IMPORT_KIND.META_DIFF || item.kind === IMPORT_KIND.PASSWORD_CONFLICT || item.localDuplicateCount > 0 || item.variants.length > 1);
}

export function importComparison(group, variant = 0, localId) {
    const item = group.variants[variant];
    if (!item || localId == null || item.local?.id === localId) return item;
    const local = item.localMatches.find(entry => entry.id === localId);
    if (!local) return null;
    const diff = diffFields(local, item.imported);
    const kind = !diff.length ? IMPORT_KIND.IDENTICAL : diff.includes('password') ? IMPORT_KIND.PASSWORD_CONFLICT : IMPORT_KIND.META_DIFF;
    return { ...item, local, kind, diff };
}

/** Field-level merge: imported non-empty values win, notes are concatenated. */
export function mergeEntry(local, imported) {
    const merged = { ...local };
    for (const field of MERGE_FIELDS) {
        const value = imported?.[field];
        if (field === 'notes') {
            const a = String(local?.notes || '').trim();
            const b = String(value || '').trim();
            merged.notes = a && b && a !== b ? `${a}\n---\n${b}` : (b || a);
        } else if (value !== undefined && !noInfo(imported, field)) {
            merged[field] = value;
        }
    }
    return merged;
}

/**
 * Turn classification + decisions ({ [key]: RESOLUTION }) into a write plan.
 * `defaultResolution` applies to undecided items. Returns plain entries; the
 * store encrypts them.
 */
export function buildImportPlan(classification, decisions = {}, defaultResolution = RESOLUTION.KEEP_LOCAL) {
    const add = [];
    const update = [];
    let skipped = 0;
    for (const group of classification.items) {
        const decision = decisions[group.key];
        if (group.variants.length > 1 && !Number.isInteger(decision?.variant)) { skipped += 1; continue; }
        const item = importComparison(group, decision?.variant ?? 0, decision?.localId);
        if (!item) { skipped += 1; continue; }
        if (item.kind === IMPORT_KIND.NEW) { add.push(item.imported); continue; }
        if (item.kind === IMPORT_KIND.IDENTICAL) { skipped += 1; continue; }
        const choice = decision?.choice || decision || defaultResolution;
        switch (choice) {
            case RESOLUTION.USE_IMPORTED:
                update.push({ id: item.local.id, changes: pickChanged(item.local, item.imported) });
                break;
            case RESOLUTION.KEEP_BOTH:
                add.push({ ...item.imported, title: `${item.imported.title} (导入)`, importCopyOf: item.key });
                break;
            case RESOLUTION.MERGE:
                update.push({ id: item.local.id, changes: pickChanged(item.local, mergeEntry(item.local, item.imported)) });
                break;
            default:
                skipped += 1;
        }
    }
    return { add, update: update.filter(u => Object.keys(u.changes).length), skipped };
}

function pickChanged(local, next) {
    const changes = {};
    for (const field of MERGE_FIELDS) {
        if (next[field] === undefined || noInfo(next, field)) continue;
        if (!sameField(local[field], next[field], field)) changes[field] = next[field];
    }
    return changes;
}
