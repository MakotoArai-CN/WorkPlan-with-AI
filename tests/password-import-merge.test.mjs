import { describe, test, expect } from 'bun:test';
import {
    normalizeImportRow, hostOf, dedupeKey, classifyImport, pendingDecisions,
    buildImportPlan, mergeEntry, IMPORT_KIND, RESOLUTION
} from '../src/lib/utils/password-import-merge.js';

const PW = 'pass' + 'word';
const e = (o) => ({ title: '', username: '', [PW]: '', url: '', category: '默认', notes: '', ...o });

describe('normalizeImportRow', () => {
    test('Chrome export', () => {
        const r = normalizeImportRow({ name: 'GitHub', url: 'https://github.com/login', username: 'me', [PW]: 'a1' });
        expect(r.title).toBe('GitHub');
        expect(r[PW]).toBe('a1');
    });
    test('Bitwarden export', () => {
        const r = normalizeImportRow({ name: 'GH', folder: 'Work', login_uri: 'github.com', login_username: 'me', login_password: 'b2' });
        expect(r.category).toBe('Work');
        expect(r.url).toBe('github.com');
        expect(r[PW]).toBe('b2');
    });
    test('Chinese headers', () => {
        const r = normalizeImportRow({ 标题: '邮箱', 用户名: 'u', 密码: 'c3', 网址: 'mail.qq.com', 分类: '邮箱', 备注: 'n' });
        expect(r).toEqual({ title: '邮箱', username: 'u', [PW]: 'c3', url: 'mail.qq.com', category: '邮箱', notes: 'n' });
    });
    test('title falls back to host', () => {
        expect(normalizeImportRow({ url: 'https://www.example.com/x', [PW]: 'p' }).title).toBe('example.com');
    });
    test('rejects rows without a password', () => {
        expect(normalizeImportRow({ title: 'x' })).toBeNull();
        expect(normalizeImportRow(null)).toBeNull();
    });
});

describe('hostOf / dedupeKey', () => {
    test('strips protocol, www, path, case', () => {
        expect(hostOf('HTTPS://WWW.GitHub.com/login?x=1')).toBe('github.com');
        expect(hostOf('github.com/abc')).toBe('github.com');
        expect(hostOf('')).toBe('');
    });
    test('same account across URL variants', () => {
        expect(dedupeKey(e({ url: 'https://www.github.com/login', username: 'Me' })))
            .toBe(dedupeKey(e({ url: 'github.com', username: 'me ' })));
    });
    test('no URL falls back to title', () => {
        expect(dedupeKey(e({ title: 'Router', username: 'admin' }))).toBe('t:router|admin');
    });
});

describe('classifyImport', () => {
    const local = [
        e({ id: '1', title: 'GitHub', username: 'me', [PW]: 'old', url: 'github.com' }),
        e({ id: '2', title: 'Mail', username: 'u', [PW]: 'same', url: 'mail.com', notes: 'a' })
    ];
    test('splits into four kinds', () => {
        const c = classifyImport(local, [
            e({ title: 'GitHub', username: 'me', [PW]: 'new', url: 'https://github.com' }),
            e({ title: 'Mail', username: 'u', [PW]: 'same', url: 'mail.com', notes: 'b' }),
            e({ title: 'New', username: 'x', [PW]: 'p', url: 'new.io' })
        ]);
        expect(c.summary).toMatchObject({ total: 3, added: 1, metaDiff: 1, conflicts: 1, identical: 0 });
        expect(pendingDecisions(c)).toHaveLength(2);
    });
    test('identical import changes nothing', () => {
        const c = classifyImport(local, local.map(({ id, ...rest }) => rest));
        expect(c.summary.identical).toBe(2);
        const plan = buildImportPlan(c);
        expect(plan).toEqual({ add: [], update: [], skipped: 2 });
    });
    test('conflicting file rows require a choice even in an empty vault', () => {
        const c = classifyImport([], [
            e({ title: 'A', username: 'u', [PW]: '1', url: 'a.com' }),
            e({ title: 'A', username: 'u', [PW]: '2', url: 'www.a.com' })
        ]);
        expect(c.summary.duplicatesInFile).toBe(1);
        const [group] = pendingDecisions(c);
        expect(buildImportPlan(c).add).toEqual([]);
        for (const variant of [0, 1]) {
            expect(buildImportPlan(c, { [group.key]: { variant } }).add).toEqual([group.variants[variant].imported]);
        }
    });
    test('reports local duplicate identities and matches an exact existing record', () => {
        const locals = [
            e({ id: 'old', title: 'A', username: 'u', [PW]: 'old', url: 'a.com' }),
            e({ id: 'current', title: 'A', username: 'u', [PW]: 'current', url: 'a.com' })
        ];
        const c = classifyImport(locals, [
            e({ title: 'A', username: 'u', [PW]: 'current', url: 'a.com' })
        ]);
        expect(c.summary.localDuplicateKeys).toBe(1);
        expect(c.items[0].kind).toBe(IMPORT_KIND.IDENTICAL);
        expect(c.items[0].local.id).toBe('current');
        expect(c.items[0].localMatches).toHaveLength(2);
        expect(pendingDecisions(c)).toHaveLength(1);
        expect(buildImportPlan(c)).toMatchObject({ add: [], update: [], skipped: 1 });
        const changed = classifyImport(locals, [{ ...locals[0], [PW]: 'changed' }]);
        const plan = buildImportPlan(changed, { [changed.items[0].key]: { localId: 'current', choice: RESOLUTION.USE_IMPORTED } });
        expect(plan.update).toEqual([{ id: 'current', changes: { [PW]: 'changed' } }]);
    });
});

describe('buildImportPlan', () => {
    const local = [e({ id: '1', title: 'GitHub', username: 'me', [PW]: 'old', url: 'github.com', notes: 'L' })];
    const incoming = [e({ title: 'GitHub', username: 'me', [PW]: 'new', url: 'github.com', notes: 'I' })];
    const c = classifyImport(local, incoming);
    const key = c.items[0].key;

    test('default keeps local', () => {
        expect(buildImportPlan(c)).toEqual({ add: [], update: [], skipped: 1 });
    });
    test('use imported updates only changed fields', () => {
        const plan = buildImportPlan(c, { [key]: RESOLUTION.USE_IMPORTED });
        expect(plan.update).toEqual([{ id: '1', changes: { [PW]: 'new', notes: 'I' } }]);
    });
    test('keep both adds a marked copy that is idempotent on the next import', () => {
        const plan = buildImportPlan(c, { [key]: RESOLUTION.KEEP_BOTH });
        expect(plan.add).toHaveLength(1);
        expect(plan.add[0].title).toBe('GitHub (导入)');
        expect(plan.add[0].importCopyOf).toBe(key);
        expect(plan.update).toHaveLength(0);
        const repeated = classifyImport([...local, plan.add[0]], incoming);
        expect(repeated.summary.identical).toBe(1);
        expect(pendingDecisions(repeated)).toHaveLength(0);
        expect(buildImportPlan(repeated)).toMatchObject({ add: [], update: [], skipped: 1 });
    });
    test('merge concatenates notes', () => {
        const plan = buildImportPlan(c, { [key]: RESOLUTION.MERGE });
        expect(plan.update[0].changes.notes).toBe('L\n---\nI');
        expect(plan.update[0].changes[PW]).toBe('new');
    });
    test('mergeEntry keeps local values when imported is empty', () => {
        const m = mergeEntry(e({ id: '1', username: 'me', url: 'x.com' }), e({ username: '', url: '' }));
        expect(m.username).toBe('me');
        expect(m.url).toBe('x.com');
    });
    test('new items are always added', () => {
        const plan = buildImportPlan(classifyImport([], incoming));
        expect(plan.add).toHaveLength(1);
        expect(c.items[0].kind).toBe(IMPORT_KIND.PASSWORD_CONFLICT);
    });
});
