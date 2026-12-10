export async function connectBackupOpens({ invoke, listen, modal, open, reportError }) {
    let visible = false;
    let draining = false;
    let requested = false;
    let stopped = false;
    let pending = '';

    async function drain() {
        requested = true;
        if (draining || visible || stopped) return;
        draining = true;
        try {
            while (requested && !visible && !stopped) {
                requested = false;
                pending ||= await invoke('take_pending_backup_open');
                if (pending && !visible && !stopped) {
                    const path = pending;
                    pending = '';
                    open('import', path);
                }
            }
        } catch (error) {
            if (!stopped) reportError(error);
        } finally {
            draining = false;
            if (stopped && pending) await invoke('revoke_opened_backup', { path: pending }).catch(() => {});
        }
    }

    const unlisten = await listen('backup-open-request', drain);
    const unsubscribe = modal.subscribe(state => {
        visible = state.show;
        if (!visible) void drain();
    });
    return () => {
        stopped = true;
        unlisten();
        unsubscribe();
        if (!draining && pending) void invoke('revoke_opened_backup', { path: pending }).catch(() => {});
    };
}
