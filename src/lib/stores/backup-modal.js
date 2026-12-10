import { writable, get } from 'svelte/store';

export const backupModal = writable({ show: false, mode: 'export', openPath: '' });

export function openBackupModal(mode = 'export', openPath = '') {
    backupModal.set({ show: true, mode, openPath });
}

export async function closeBackupModal() {
    const state = get(backupModal);
    if (state.openPath) {
        await import('@tauri-apps/api/core').then(({ invoke }) => invoke('revoke_opened_backup', { path: state.openPath })).catch(() => {});
    }
    if (state === get(backupModal)) backupModal.set({ show: false, mode: 'export', openPath: '' });
}
