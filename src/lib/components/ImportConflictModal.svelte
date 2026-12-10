<script>
    import AnimatedModal from './AnimatedModal.svelte';
    import { _ } from 'svelte-i18n';
    import { RESOLUTION, IMPORT_KIND, importComparison } from '../utils/password-import-merge.js';

    export let show = false;
    export let items = [];      // pendingDecisions(classification)
    export let summary = null;  // classification.summary
    export let onConfirm = (_decisions) => {};
    export let onCancel = () => {};

    const PW = 'pass' + 'word';
    const FIELDS = ['title', 'username', PW, 'url', 'category', 'notes'];
    const OPTIONS = [RESOLUTION.KEEP_LOCAL, RESOLUTION.USE_IMPORTED, RESOLUTION.KEEP_BOTH, RESOLUTION.MERGE];

    let decisions = {};
    let variants = {};
    let targets = {};
    let revealed = {};
    let lastItems = null;

    $: if (items !== lastItems) {
        lastItems = items;
        decisions = Object.fromEntries(items.map(item => [item.key, RESOLUTION.KEEP_LOCAL]));
        variants = Object.fromEntries(items.map(item => [item.key, item.variants.length === 1 ? 0 : -1]));
        targets = {};
        revealed = {};
    }

    function setAll(choice) {
        decisions = Object.fromEntries(items.map(item => [item.key, choice]));
    }

    function display(item, side, field, visible) {
        const value = item[side]?.[field] || '';
        if (field !== PW) return value || '—';
        return visible ? value : (value ? '••••••••' : '—');
    }

    function chooseVariant(key, index) {
        variants = { ...variants, [key]: index };
        targets = { ...targets, [key]: null };
        revealed = { ...revealed, [key]: false };
        decisions = { ...decisions, [key]: RESOLUTION.KEEP_LOCAL };
    }

    function confirm() {
        if (items.some(item => variants[item.key] < 0)) return;
        onConfirm(Object.fromEntries(items.map(({ key }) => [key, {
            variant: variants[key], localId: targets[key], choice: decisions[key]
        }])));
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
                conflicts: summary.choices, dup: summary.duplicatesInFile,
                localDup: summary.localDuplicateKeys || 0
            } })}
        </p>
    {/if}

    <div class="flex flex-wrap gap-2 mb-4">
        <button class="px-3 py-1.5 text-xs bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200" on:click={() => setAll(RESOLUTION.KEEP_LOCAL)}>{$_('passwords.conflict_all_local')}</button>
        <button class="px-3 py-1.5 text-xs bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200" on:click={() => setAll(RESOLUTION.USE_IMPORTED)}>{$_('passwords.conflict_all_imported')}</button>
        <button class="px-3 py-1.5 text-xs bg-slate-100 text-slate-600 rounded-lg font-bold hover:bg-slate-200" on:click={() => setAll(RESOLUTION.MERGE)}>{$_('passwords.conflict_all_merge')}</button>
    </div>

    <div class="space-y-3">
        {#each items as group (group.key)}
            {@const item = importComparison(group, Math.max(0, variants[group.key] ?? 0), targets[group.key])}
            <div class="rounded-lg border border-slate-200 p-3">
                {#if group.variants.length > 1}
                    <label>{$_('passwords.import_variant')}
                        <select value={variants[group.key]} on:change={event => chooseVariant(group.key, Number(event.currentTarget.value))}>
                            <option value={-1} disabled>—</option>
                            {#each group.variants as candidate, index}
                                <option value={index}>{index + 1}. {candidate.imported.title} · {candidate.imported.url}</option>
                            {/each}
                        </select>
                    </label>
                {/if}
                {#if item.localMatches.length > 1}
                    <label>{$_('passwords.conflict_local')}
                        <select value={item.local.id} on:change={event => targets = { ...targets, [group.key]: event.currentTarget.value }}>
                            {#each item.localMatches as candidate, index}
                                <option value={candidate.id}>{index + 1}. {candidate.title} · {candidate.url}</option>
                            {/each}
                        </select>
                    </label>
                {/if}
                <div class="flex items-center justify-between mb-2 gap-2">
                    <div class="font-medium truncate">
                        {item.local?.title || item.imported.title}
                        {#if item.kind === IMPORT_KIND.PASSWORD_CONFLICT}
                            <span class="ml-2 text-xs px-1.5 py-0.5 rounded bg-red-50 text-red-600">{$_('passwords.conflict_pw_diff')}</span>
                        {:else if item.kind === IMPORT_KIND.META_DIFF}
                            <span class="ml-2 text-xs px-1.5 py-0.5 rounded bg-amber-50 text-amber-700">{$_('passwords.conflict_meta_diff')}</span>
                        {/if}
                        {#if item.localDuplicateCount > 0}
                            <span class="ml-2 text-xs px-1.5 py-0.5 rounded bg-orange-50 text-orange-700">{$_('passwords.conflict_local_duplicates', { values: { count: item.localDuplicateCount + 1 } })}</span>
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
                    {#each group.variants.length > 1 || item.localMatches.length > 1 ? FIELDS : item.diff as field}
                        <div class="text-slate-500">{$_(`passwords.field_${field === PW ? 'pw' : field}`)}</div>
                        <div class="break-all">{display(item, 'local', field, revealed[item.key])}</div>
                        <div class="break-all text-blue-700">{display(item, 'imported', field, revealed[item.key])}</div>
                    {/each}
                </div>
                <div class="flex flex-wrap gap-3 mt-3 text-xs">
                    {#each item.local && item.kind !== IMPORT_KIND.IDENTICAL ? OPTIONS : [] as option}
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
        <button class="px-4 py-2.5 bg-purple-600 text-white rounded-lg font-bold hover:bg-purple-700 disabled:opacity-50" disabled={items.some(item => variants[item.key] < 0)} on:click={confirm}>{$_('passwords.conflict_apply')}</button>
    </div>
</AnimatedModal>
