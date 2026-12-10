<script>
    import { onDestroy } from 'svelte';
    import { _ } from 'svelte-i18n';
    import { passwordsStore } from '../stores/passwords.js';
    import { showToast } from '../stores/modal.js';
    import { normalizeImportRow, classifyImport, pendingDecisions, buildImportPlan } from '../utils/password-import-merge.js';
    import ImportConflictModal from './ImportConflictModal.svelte';

    let review = null;
    let destroyed = false;
    export function captureContext() {
        const baseline = $passwordsStore.passwords;
        return () => !destroyed && $passwordsStore.isUnlocked && baseline === $passwordsStore.passwords;
    }

    function cancel() {
        review?.resolve(null);
        review = null;
    }

    $: if (review && (!$passwordsStore.isUnlocked || $passwordsStore.passwords !== review.baseline)) cancel();
    onDestroy(() => { destroyed = true; cancel(); });

    export function start(rows, source) {
        cancel();
        if (!$passwordsStore.isUnlocked) return Promise.resolve(null);
        const incoming = rows.map(row => normalizeImportRow(row, $_('passwords.categories.default'))).filter(Boolean);
        if (!incoming.length) {
            showToast({ message: $_('passwords.import_empty'), type: 'warning' });
            return Promise.resolve(null);
        }
        const classification = classifyImport(passwordsStore.getDecryptedPasswords(), incoming);
        const items = pendingDecisions(classification);
        return new Promise(resolve => {
            review = { baseline: $passwordsStore.passwords, classification, items, source, resolve };
            if (!items.length) apply({});
        });
    }

    function apply(decisions) {
        if (!review || !$passwordsStore.isUnlocked || $passwordsStore.passwords !== review.baseline) return cancel();
        const { classification, source, resolve } = review;
        review = null;
        try {
            const result = passwordsStore.applyImportPlan({ ...buildImportPlan(classification, decisions), source });
            if (!result.success) throw new Error(result.error);
            showToast({ message: $_('passwords.import_result', { values: result }), type: 'success' });
            resolve(result);
        } catch (error) {
            showToast({ message: $_('passwords.import_failed', { values: { error: error.message } }), type: 'error' });
            resolve(null);
        }
    }
</script>

{#if review}
    <ImportConflictModal show={true} items={review.items} summary={review.classification.summary} onConfirm={apply} onCancel={cancel} />
{/if}
