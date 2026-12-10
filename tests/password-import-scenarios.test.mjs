import { describe, test, expect } from 'bun:test';
import {
    normalizeImportRow, classifyImport, buildImportPlan, pendingDecisions, RESOLUTION, IMPORT_KIND
} from '../src/lib/utils/password-import-merge.js';

const PW = 'pass' + 'word';
const e = (o) => ({ title: '', username: '', [PW]: '', url: '', category: '默认', notes: '', ...o });
const chrome = (o) => normalizeImportRow(o, '默认');

describe('normal daily use', () => {
    test('first import into empty vault adds everything', () => {
        const rows = [
            chrome({ name: 'GitHub', url: 'https://github.com/', username: 'me', [PW]: 'a' }),
            chrome({ name: 'QQ', url: 'https://mail.qq.com', username: 'q', [PW]: 'b' })
        ];
        const plan = buildImportPlan(classifyImport([], rows));
        expect(plan.add).toHaveLength(2);
    });
    test('re-importing the same file is a no-op with no prompts', () => {
        const rows = [chrome({ name: 'GitHub', url: 'https://github.com/', username: 'me', [PW]: 'a' })];
        const local = [{ id: '1', ...rows[0] }];
        const c = classifyImport(local, rows);
        expect(pendingDecisions(c)).toHaveLength(0);
        expect(buildImportPlan(c)).toEqual({ add: [], update: [], skipped: 1 });
    });
    test('password changed in browser -> one conflict, use imported updates only password', () => {
        const local = [e({ id: '1', title: 'GitHub', username: 'me', [PW]: 'old', url: 'https://github.com/', notes: 'keep' })];
        const rows = [chrome({ name: 'GitHub', url: 'https://github.com/', username: 'me', [PW]: 'new' })];
        const c = classifyImport(local, rows);
        expect(c.items[0].kind).toBe(IMPORT_KIND.PASSWORD_CONFLICT);
        const plan = buildImportPlan(c, { [c.items[0].key]: RESOLUTION.USE_IMPORTED });
        expect(plan.update[0].changes).toEqual({ [PW]: 'new' });
    });
});

describe('tricky cases', () => {
    test('URL written differently but same site is not a diff', () => {
        const local = [e({ id: '1', title: 'GitHub', username: 'me', [PW]: 'a', url: 'github.com' })];
        const rows = [e({ title: 'GitHub', username: 'me', [PW]: 'a', url: 'https://www.github.com/' })];
        expect(pendingDecisions(classifyImport(local, rows))).toHaveLength(0);
    });
    test('import without category does not flag or overwrite custom category', () => {
        const local = [e({ id: '1', title: 'GitHub', username: 'me', [PW]: 'old', url: 'github.com', category: 'Work' })];
        const rows = [chrome({ name: 'GitHub', url: 'github.com', username: 'me', [PW]: 'new' })];
        const c = classifyImport(local, rows);
        expect(c.items[0].diff).not.toContain('category');
        const plan = buildImportPlan(c, { [c.items[0].key]: RESOLUTION.USE_IMPORTED });
        expect(plan.update[0].changes.category).toBeUndefined();
    });
    test('empty imported notes never wipe local notes', () => {
        const local = [e({ id: '1', title: 'GitHub', username: 'me', [PW]: 'old', url: 'github.com', notes: 'recovery codes' })];
        const rows = [chrome({ name: 'GitHub', url: 'github.com', username: 'me', [PW]: 'new' })];
        const c = classifyImport(local, rows);
        const plan = buildImportPlan(c, { [c.items[0].key]: RESOLUTION.USE_IMPORTED });
        expect(plan.update[0].changes.notes).toBeUndefined();
    });
    test('two accounts on same site without username are not collapsed', () => {
        const rows = [
            e({ title: 'Router A', [PW]: '1', url: '192.168.1.1' }),
            e({ title: 'Router B', [PW]: '2', url: '192.168.1.1' })
        ];
        const c = classifyImport([], rows);
        expect(buildImportPlan(c).add).toHaveLength(2);
    });
    test('weird rows do not throw', () => {
        const rows = [null, 42, 'x', {}, { [PW]: ' ' }, { url: '::::', [PW]: 'p' }, { title: '😀', [PW]: 'p', url: 'http://[bad' }];
        expect(() => classifyImport([], rows.map(r => normalizeImportRow(r)))).not.toThrow();
    });
    test('fullwidth / case usernames match the same account', () => {
        const local = [e({ id: '1', title: 'A', username: 'ＭＥ', [PW]: 'a', url: 'a.com' })];
        const rows = [e({ title: 'A', username: 'me', [PW]: 'a', url: 'a.com' })];
        expect(classifyImport(local, rows).summary.added).toBe(0);
    });
    test('large import stays fast', () => {
        const local = Array.from({ length: 5000 }, (_, i) => e({ id: String(i), title: 't' + i, username: 'u', [PW]: 'p', url: `s${i}.com` }));
        const rows = Array.from({ length: 5000 }, (_, i) => e({ title: 't' + i, username: 'u', [PW]: i % 2 ? 'p' : 'q', url: `https://s${i}.com` }));
        const t0 = performance.now();
        classifyImport(local, rows);
        expect(performance.now() - t0).toBeLessThan(1000);
    });
});
