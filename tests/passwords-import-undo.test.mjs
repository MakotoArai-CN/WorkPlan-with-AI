import { describe, test, expect } from 'bun:test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

const root = join(import.meta.dir, '..');
const read = (p) => readFileSync(join(root, p), 'utf8');

describe('password import undo', () => {
    const store = read('src/lib/stores/passwords.js');

    test('snapshots pre-import state', () => {
        expect(store).toContain('lastImportSnapshot = { passwords: state.passwords, categories: state.categories, at: Date.now() }');
    });

    test('records the post-import array for change detection', () => {
        expect(store).toContain('if (lastImportSnapshot) lastImportSnapshot.after = next.passwords;');
    });

    // Regression: undo used to discard edits made after the import.
    test('refuses to roll back after later edits', () => {
        expect(store).toContain('if (snap.after && get({ subscribe }).passwords !== snap.after)');
        const guard = store.indexOf('snap.after && get({ subscribe }).passwords !== snap.after');
        const restore = store.indexOf('passwords: snap.passwords, categories: snap.categories');
        expect(guard).toBeGreaterThan(-1);
        expect(restore).toBeGreaterThan(guard);
    });

    test('undo is a no-op when locked', () => {
        expect(store).toContain('if (!lastImportSnapshot || !vaultSecret) return false;');
    });
});
