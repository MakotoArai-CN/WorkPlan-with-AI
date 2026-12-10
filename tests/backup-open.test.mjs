import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { writable } from 'svelte/store';
import { connectBackupOpens } from '../src/lib/utils/backup-open.js';

const read = path => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');

test('desktop bundles register the .wpb association and a single-instance forwarder', () => {
    const config = JSON.parse(read('src-tauri/tauri.conf.json'));
    expect(config.bundle.fileAssociations).toContainEqual(expect.objectContaining({ ext: ['wpb'] }));
    const cargo = read('src-tauri/Cargo.toml');
    expect(cargo).toContain('tauri-plugin-single-instance');
    const rust = read('src-tauri/src/lib.rs');
    expect(rust).toContain('tauri_plugin_single_instance::init');
    expect(rust).toContain('RunEvent::Opened');
});

test('opened backup files are narrowly authorized and dispatched by content format', () => {
    const rust = read('src-tauri/src/lib.rs');
    expect(rust).toContain('normalize_opened_backup_path');
    expect(rust).toContain('is_opened_backup_granted');
    expect(rust).toContain('classify_opened_backup_bytes');
    expect(rust).toContain('workplan-secure-backup');
    expect(rust).toContain('workplan-local-db');
    const layout = read('src/routes/+layout.svelte');
    const modal = read('src/lib/components/BackupModal.svelte');
    expect(layout).toContain('await connectBackupOpens');
    expect(modal).toContain("invoke('read_opened_backup'");
    expect(modal).toContain('restoreLocalDatabase(localDatabaseBackupPath');
    expect(modal).toContain('(!packageValue && !localDatabaseBackupPath)');
    expect(modal).toContain("settings.local_backup_allow_key_recovery");
    expect(modal).toContain('restoreLocalDatabase(localDatabaseBackupPath, password, allowKeyRecovery)');
});

test('a second OS open cannot replace the backup awaiting confirmation', async () => {
    const paths = ['one.wpb', 'two.wpb'];
    const modal = writable({ show: true });
    const opened = [];
    let notify;
    const dispose = await connectBackupOpens({
        invoke: async () => paths.shift(),
        listen: async (_, callback) => { notify = callback; return () => {}; },
        modal, open: (_, path) => { opened.push(path); modal.set({ show: true }); },
        reportError: error => { throw error; }
    });
    await notify();
    expect(opened).toEqual([]);
    modal.set({ show: false });
    await notify();
    expect(opened).toEqual(['one.wpb']);
    modal.set({ show: false });
    await notify();
    expect(opened).toEqual(['one.wpb', 'two.wpb']);
    dispose();
});
