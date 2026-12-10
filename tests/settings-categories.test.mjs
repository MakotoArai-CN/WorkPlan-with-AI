import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const settingsComponent = readFileSync(new URL('../src/lib/components/Settings.svelte', import.meta.url), 'utf8');
const categoryIds = ['appearance', 'productivity', 'collaboration', 'ai', 'data', 'app', 'about'];

test('settings category links keep their target sections in the mounted page', () => {
    for (const id of categoryIds) {
        expect(settingsComponent).toContain(`id="settings-${id}"`);
        expect(settingsComponent).toContain(`id: 'settings-${id}'`);
    }
    expect(settingsComponent).toContain("document.getElementById(id)?.scrollIntoView");
    expect(settingsComponent).toContain("$settingsFocusTarget === 'command-execution'");
    expect(settingsComponent).toContain("settingsFocusTarget.set(null)");
});

for (const locale of ['zh', 'en', 'ja']) {
    test(`settings categories and Team toggle are translated (${locale})`, () => {
        const messages = JSON.parse(readFileSync(new URL(`../src/lib/i18n/${locale}.json`, import.meta.url), 'utf8'));
        for (const id of categoryIds) expect(messages.settings[`category_${id}`]).toBeTruthy();
        expect(messages.settings.teams_enabled).toBeTruthy();
        expect(messages.settings.teams_enabled_desc).toBeTruthy();
    });
}

test('Team setting persists independently of existing personal settings', () => {
    const script = `
        import { get } from 'svelte/store';
        import assert from 'node:assert/strict';
        const values = new Map([['workplan_system_settings', JSON.stringify({ theme: 'frosted', enableTeams: false, syncNotes: true })]]);
        globalThis.window = {};
        globalThis.localStorage = { getItem: key => values.get(key) ?? null, setItem: (key, value) => values.set(key, String(value)) };
        const { settingsStore } = await import('./src/lib/stores/settings.js');
        assert.equal(get(settingsStore).enableTeams, false);
        settingsStore.setTeamsEnabled(true);
        assert.equal(get(settingsStore).enableTeams, true);
        let stored = JSON.parse(values.get('workplan_system_settings'));
        assert.equal(stored.enableTeams, true);
        assert.equal(stored.theme, 'frosted');
        assert.equal(stored.syncNotes, true);
        settingsStore.setTeamsEnabled(false);
        stored = JSON.parse(values.get('workplan_system_settings'));
        assert.equal(stored.enableTeams, false);
    `;
    const result = Bun.spawnSync([process.execPath, '--eval', script], {
        cwd: fileURLToPath(new URL('..', import.meta.url)), timeout: 15000
    });
    expect(result.stderr.toString()).toBe('');
    expect(result.exitCode).toBe(0);
});
