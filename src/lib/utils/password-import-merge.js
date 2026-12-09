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
        return `${hostOf(raw)}${p.port ? ':' + p.port : ''}${p.pathname.replace(/\/+$/, '')}${p.search}`.toLowerCase();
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
 * Duplicates inside the import file itself are collapsed (last row wins) and counted.
 */
export function classifyImport(localEntries = [], incoming = []) {
    const localByKey = new Map();
    for (const entry of localEntries) {
        const key = dedupeKey(entry);
        if (!localByKey.has(key)) localByKey.set(key, entry);
    }
    const seen = new Map();
    let duplicatesInFile = 0;
    for (const entry of incoming) {
        if (!entry) continue;
        const key = dedupeKey(entry);
        if (seen.has(key)) duplicatesInFile += 1;
        seen.set(key, entry);
    }
    const items = [];
    for (const [key, imported] of seen) {
        const local = localByKey.get(key) || null;
        if (!local) {
            items.push({ key, kind: IMPORT_KIND.NEW, imported, local: null, diff: [] });
            continue;
        }
        const diff = diffFields(local, imported);
        const kind = diff.length === 0
            ? IMPORT_KIND.IDENTICAL
            : diff.includes('password') ? IMPORT_KIND.PASSWORD_CONFLICT : IMPORT_KIND.META_DIFF;
        items.push({ key, kind, imported, local, diff });
    }
    const count = kind => items.filter(item => item.kind === kind).length;
    return {
        items,
        summary: {
            total: items.length,
            added: count(IMPORT_KIND.NEW),
            identical: count(IMPORT_KIND.IDENTICAL),
            metaDiff: count(IMPORT_KIND.META_DIFF),
            conflicts: count(IMPORT_KIND.PASSWORD_CONFLICT),
            duplicatesInFile
        }
    };
}

/** Items the user must decide on (identical rows and new rows need no decision). */
export function pendingDecisions(classification) {
    return classification.items.filter(item =>
        item.kind === IMPORT_KIND.META_DIFF || item.kind === IMPORT_KIND.PASSWORD_CONFLICT);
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
        } else if (value !== undefined && String(value).trim() !== '') {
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
    for (const item of classification.items) {
        if (item.kind === IMPORT_KIND.NEW) { add.push(item.imported); continue; }
        if (item.kind === IMPORT_KIND.IDENTICAL) { skipped += 1; continue; }
        const choice = decisions[item.key] || defaultResolution;
        switch (choice) {
            case RESOLUTION.USE_IMPORTED:
                update.push({ id: item.local.id, changes: pickChanged(item.local, item.imported) });
                break;
            case RESOLUTION.KEEP_BOTH:
                add.push({ ...item.imported, title: `${item.imported.title} (导入)` });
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
