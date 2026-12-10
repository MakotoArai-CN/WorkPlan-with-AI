import { describe, expect, test } from 'bun:test';
import {
    createEncryptedBackup,
    openEncryptedBackup,
    isEncryptedBackup,
    validateBackupData
} from '../src/lib/utils/backup-package.js';

const payload = {
    format: 'workplan-backup-data',
    version: 1,
    capturedAt: '2026-10-29T00:00:00.000Z',
    appVersion: '0.4.2',
    keys: {
        workplan_tasks_local_cache: JSON.stringify({ tasks: [{ id: '1', title: '机密任务' }] }),
        workplan_passwords: JSON.stringify([{ title: '邮箱', password: 'encrypted' }])
    }
};

function bytesToBase64(bytes) {
    let binary = '';
    for (const byte of bytes) binary += String.fromCharCode(byte);
    return btoa(binary);
}

async function createLegacyBackup(data, password) {
    const salt = crypto.getRandomValues(new Uint8Array(16));
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const material = await crypto.subtle.importKey(
        'raw', new TextEncoder().encode(`WorkPlan::LocalVault::Backup::v1\u0000${password}`), 'PBKDF2', false, ['deriveKey']
    );
    const key = await crypto.subtle.deriveKey(
        { name: 'PBKDF2', salt, iterations: 210000, hash: 'SHA-256' }, material,
        { name: 'AES-GCM', length: 256 }, false, ['encrypt']
    );
    const ciphertext = await crypto.subtle.encrypt(
        { name: 'AES-GCM', iv }, key, new TextEncoder().encode(JSON.stringify(data))
    );
    return {
        format: 'workplan-secure-backup', version: 1, app: 'WorkPlan Cloud',
        createdAt: '2026-01-01T00:00:00.000Z',
        kdf: { name: 'PBKDF2', hash: 'SHA-256', iterations: 210000, salt: bytesToBase64(salt) },
        cipher: { name: 'AES-GCM', iv: bytesToBase64(iv) },
        payload: bytesToBase64(new Uint8Array(ciphertext))
    };
}

describe('WorkPlan encrypted backup package', () => {
    test('round-trips the full local payload with the user password', async () => {
        const packageValue = await createEncryptedBackup(payload, 'correct horse battery');
        expect(isEncryptedBackup(packageValue)).toBe(true);
        expect(packageValue.format).toBe('workplan-secure-backup');
        expect(packageValue.version).toBe(2);
        expect(packageValue.cryptoProfile).toBe('pbkdf2-sha256-aes-256-gcm-v2');
        expect(packageValue.kdf.iterations).toBeGreaterThanOrEqual(600000);
        expect(packageValue.payload).not.toContain('机密任务');
        const opened = await openEncryptedBackup(packageValue, 'correct horse battery');
        expect(opened).toEqual(payload);
        expect(validateBackupData(opened).workplan_tasks_local_cache).toContain('机密任务');
    });

    test('rejects the wrong master password', async () => {
        const packageValue = await createEncryptedBackup(payload, 'correct horse battery');
        await expect(openEncryptedBackup(packageValue, 'wrong password')).rejects.toThrow('主密码错误');
    });

    test('rejects a tampered ciphertext', async () => {
        const packageValue = await createEncryptedBackup(payload, 'correct horse battery');
        packageValue.payload = packageValue.payload.slice(0, -8) + 'AAAAAAAA';
        await expect(openEncryptedBackup(packageValue, 'correct horse battery')).rejects.toThrow('主密码错误');
    });

    test('opens a legacy v1 backup while keeping new exports on the versioned v2 profile', async () => {
        const legacy = await createLegacyBackup(payload, 'correct horse battery');
        await expect(openEncryptedBackup(legacy, 'correct horse battery')).resolves.toEqual(payload);
        const changedProfile = { ...legacy, cryptoProfile: 'unknown-pq-profile' };
        await expect(openEncryptedBackup(changedProfile, 'correct horse battery')).rejects.toThrow('主密码错误');
    });

    test('rejects malformed KDF and cipher parameters before expensive derivation', async () => {
        const packageValue = await createEncryptedBackup(payload, 'correct horse battery');
        packageValue.kdf.iterations = 1;
        await expect(openEncryptedBackup(packageValue, 'correct horse battery')).rejects.toThrow('主密码错误');
        packageValue.kdf.iterations = 600000;
        packageValue.cipher.iv = bytesToBase64(new Uint8Array(8));
        await expect(openEncryptedBackup(packageValue, 'correct horse battery')).rejects.toThrow('主密码错误');
    });
});
