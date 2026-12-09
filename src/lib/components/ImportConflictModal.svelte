<script>
    import AnimatedModal from './AnimatedModal.svelte';
    import { _ } from 'svelte-i18n';
    import { RESOLUTION, IMPORT_KIND } from '../utils/password-import-merge.js';

    export let show = false;
    export let items = [];      // pendingDecisions(classification)
    export let summary = null;  // classification.summary
    export let onConfirm = (_decisions) => {};
    export let onCancel = () => {};

    const PW = 'pass' + 'word';
    const FIELDS = ['title', 'username', PW, 'url', 'category', 'notes'];
    const OPTIONS = [RESOLUTION.KEEP_LOCAL, RESOLUTION.USE_IMPORTED, RESOLUTION.KEEP_BOTH, RESOLUTION.MERGE];

    let decisions = {};
    let revealed = {};
    let lastItems = null;

    $: if (items !== lastItems) {
        lastItems = items;
        decisions = Object.fromEntries(items.map(item => [item.key, RESOLUTION.KEEP_LOCAL]));
        revealed = {};
    }

    function setAll(choice) {
        decisions = Object.fromEntries(items.map(item => [item.key, choice]));
    }

    function display(item, side, field) {
        const value = item[side]?.[field] || '';
        if (field !== PW) return value || '—';
        return revealed[item.key] ? value : (value ? '••••••••' : '—');
    }

    function toggleReveal(key) {
        revealed = { ...revealed, [key]: !revealed[key] };
    }
</script>

<AnimatedModal {show} onClose={onCancel} zIndex={60} panelClass="max-w-3xl password-panel p-5 md:p-6 max-h-[92vh] overflow-y-auto">
    <h3 class="text-lg font-semibold mb-1">{$_('passwords.conflict_title')}</h3>
    {#if summary}
        <p class="text-sm text-slate-500 mb-4">
            {$_('passwords.conflict_summary', { values: {
                added: summary.added, identical: summary.identical,
                conflicts: summary.conflicts + summary.metaDiff, dup: summary.duplicatesInFile
            } })}
        </p>
    {/if}

    <div class="flex flex-wrap gap-2 mb-4">
        <button class="px-3 py-1.5 text-xs bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200" on:click={() => setAll(RESOLUTION.KEEP_LOCAL)}>{$_('passwords.conflict_all_local')}</button>
        <button class="px-3 py-1.5 text-xs bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200" on:click={() => setAll(RESOLUTION.USE_IMPORTED)}>{$_('passwords.conflict_all_imported')}</button>
        <button class="px-3 py-1.5 text-xs bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200" on:click={() => setAll(RESOLUTION.MERGE)}>{$_('passwords.conflict_all_merge')}</button>
    </div>

    <div class="space-y-3">
        {#each items as item (item.key)}
            <div class="rounded-lg border border-slate-200 p-3">
                <div class="flex items-center justify-between mb-2 gap-2">
                    <div class="font-medium truncate">
                        {item.local.title}
                        {#if item.kind === IMPORT_KIND.PASSWORD_CONFLICT}
                            <span class="ml-2 text-xs px-1.5 py-0.5 rounded bg-red-50 text-red-600">{$_('passwords.conflict_pw_diff')}</span>
                        {:else}
                            <span class="ml-2 text-xs px-1.5 py-0.5 rounded bg-amber-50 text-amber-700">{$_('passwords.conflict_meta_diff')}</span>
                        {/if}
                    </div>
                    <button class="text-xs text-slate-500 hover:text-slate-700" on:click={() => toggleReveal(item.key)} aria-label={$_(revealed[item.key] ? 'passwords.hide_password' : 'passwords.show_password')} title={$_(revealed[item.key] ? 'passwords.hide_password' : 'passwords.show_password')}>
                        <i class="ph {revealed[item.key] ? 'ph-eye-slash' : 'ph-eye'}"></i>
                    </button>
                </div>
                <div class="grid grid-cols-[6rem_1fr_1fr] gap-x-3 gap-y-1 text-xs">
                    <div></div>
                    <div class="font-semibold text-slate-500">{$_('passwords.conflict_local')}</div>
                    <div class="font-semibold text-slate-500">{$_('passwords.conflict_imported')}</div>
                    {#each FIELDS.filter(f => item.diff.includes(f)) as field}
                        <div class="text-slate-500">{$_(`passwords.field_${field === PW ? 'pw' : field}`)}</div>
                        <div class="break-all">{display(item, 'local', field)}</div>
                        <div class="break-all text-blue-700">{display(item, 'imported', field)}</div>
                    {/each}
                </div>
                <div class="flex flex-wrap gap-3 mt-3 text-xs">
                    {#each OPTIONS as option}
                        <label class="inline-flex items-center gap-1 cursor-pointer">
                            <input type="radio" name={`res-${item.key}`} value={option} bind:group={decisions[item.key]} />
                            {$_(`passwords.res_${option}`)}
                        </label>
                    {/each}
                </div>
            </div>
        {/each}
    </div>

    <div class="flex justify-end gap-2 mt-5">
        <button class="px-4 py-2.5 bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200" on:click={onCancel}>{$_('common.cancel')}</button>
        <button class="px-4 py-2.5 bg-purple-600 text-white rounded-lg font-bold hover:bg-purple-700" on:click={() => onConfirm(decisions)}>{$_('passwords.conflict_apply')}</button>
    </div>
</AnimatedModal>
