<script>
    import { get } from 'svelte/store';
    import { _ } from 'svelte-i18n';
    import AnimatedModal from './AnimatedModal.svelte';
    import { showToast } from '../stores/modal.js';
    import { currentView, taskStore } from '../stores/tasks.js';
    import { teamsStore } from '../stores/teams.js';

    export let show = false;
    export let taskId = '';
    export let onClose = () => {};

    let teamName = '';
    let ownerName = '';
    let inviteeName = '';
    let inviteeEmail = '';
    let inviteCode = '';
    let busy = false;
    let error = '';
    let loadedTaskId = '';
    let taskSnapshot = '';

    $: task = get(taskStore).tasks.find(item => item.id === taskId) || null;
    $: if (show && taskId && loadedTaskId !== taskId) {
        loadedTaskId = taskId;
        teamName = task ? $_('teams.default_team_name', { values: { title: task.title } }) : '';
        inviteCode = '';
        error = '';
        taskSnapshot = task ? JSON.stringify({
            title: task.title, note: task.note, status: task.status, priority: task.priority,
            date: task.date, deadline: task.deadline, subtasks: task.subtasks || []
        }) : '';
        void teamsStore.initialize().then(() => {
            const user = get(teamsStore).user;
            if (!ownerName && user) ownerName = user.user_metadata?.display_name || user.email?.split('@')[0] || '';
        });
    }
    $: if (!show) loadedTaskId = '';

    async function share() {
        if (busy || !task || !$teamsStore.user || !teamName.trim() || !ownerName.trim() || !inviteeName.trim() || !inviteeEmail.trim()) return;
        if (inviteeEmail.trim().toLowerCase() === String($teamsStore.user.email || '').toLowerCase()) {
            error = $_('teams.invite_self_not_allowed');
            return;
        }
        busy = true;
        error = '';
        const personalAccount = get(taskStore).accessKey;
        const teamUser = $teamsStore.user.id;
        try {
            const currentTask = get(taskStore).tasks.find(item => item.id === task.id);
            const currentSnapshot = currentTask ? JSON.stringify({
                title: currentTask.title, note: currentTask.note, status: currentTask.status, priority: currentTask.priority,
                date: currentTask.date, deadline: currentTask.deadline, subtasks: currentTask.subtasks || []
            }) : '';
            if (!currentTask || currentSnapshot !== taskSnapshot) throw new Error($_('teams.task_changed_retry'));
            const result = await teamsStore.shareTask(teamName.trim(), ownerName.trim(), inviteeName.trim(), inviteeEmail.trim(), {
                title: task.title,
                description: task.note || '',
                status: task.status || 'todo',
                priority: ['normal', 'urgent', 'critical'].includes(task.priority) ? task.priority : 'normal',
                date: task.date || '',
                deadline: task.deadline || '',
                subtasks: Array.isArray(task.subtasks) ? task.subtasks : []
            });
            if (!result?.team_id || !result?.invite_code) throw new Error($_('teams.share_failed'));
            if (personalAccount !== get(taskStore).accessKey || teamUser !== $teamsStore.user?.id) return;
            inviteCode = result.invite_code;
            const latestTask = get(taskStore).tasks.find(item => item.id === task.id);
            const latestSnapshot = latestTask ? JSON.stringify({
                title: latestTask.title, note: latestTask.note, status: latestTask.status, priority: latestTask.priority,
                date: latestTask.date, deadline: latestTask.deadline, subtasks: latestTask.subtasks || []
            }) : '';
            if (latestSnapshot === taskSnapshot) {
                taskStore.deleteTask(task.id);
                showToast({ message: $_('teams.task_shared'), type: 'success' });
            } else {
                showToast({ message: $_('teams.task_shared_local_changed'), type: 'warning', duration: 7000 });
            }
        } catch (cause) {
            error = String(cause?.message || cause);
        } finally {
            busy = false;
        }
    }

    async function copyCode() {
        try {
            await navigator.clipboard.writeText(inviteCode);
            showToast({ message: $_('common.copied'), type: 'success' });
        } catch {
            showToast({ message: inviteCode, type: 'info', duration: 10000 });
        }
    }

    function openTeam() {
        onClose();
        currentView.set('teams');
    }
</script>

<AnimatedModal {show} dismissible={!busy} onClose={onClose} zIndex={75} panelClass="max-w-lg">
    <div class="p-5 md:p-6">
        <h3 class="text-lg font-bold text-slate-800 dark:text-slate-100">{$_('teams.share_task')}</h3>
        {#if task}
            <p class="mt-1 text-xs text-slate-500 dark:text-slate-400">{$_('teams.share_task_description', { values: { title: task.title } })}</p>
        {/if}

        {#if !$teamsStore.user}
            <div class="mt-4 rounded-lg border border-amber-200 bg-amber-50 p-3 text-xs text-amber-800 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-200">{$_('teams.share_requires_signin')}</div>
            <div class="mt-4 flex justify-end gap-2">
                <button class="rounded-lg border border-slate-200 px-4 py-2 text-xs font-bold dark:border-slate-600" on:click={onClose}>{$_('common.cancel')}</button>
                <button class="rounded-lg bg-blue-600 px-4 py-2 text-xs font-bold text-white" on:click={openTeam}>{$_('teams.open_team_signin')}</button>
            </div>
        {:else if inviteCode}
            <div class="mt-4 rounded-lg border border-emerald-200 bg-emerald-50 p-3 dark:border-emerald-900 dark:bg-emerald-950/30">
                <div class="text-sm font-bold text-emerald-800 dark:text-emerald-200">{$_('teams.task_shared')}</div>
                <p class="mt-1 text-xs text-emerald-700 dark:text-emerald-300">{$_('teams.invite_once')}</p>
                <code class="mt-2 block break-all rounded bg-white/70 p-2 text-xs text-emerald-900 dark:bg-slate-900/50 dark:text-emerald-100">{inviteCode}</code>
                <button class="mt-2 rounded border border-emerald-300 px-3 py-1.5 text-xs font-bold text-emerald-800 dark:border-emerald-800 dark:text-emerald-200" on:click={copyCode}>{$_('common.copy')}</button>
            </div>
            <div class="mt-4 flex justify-end gap-2">
                <button class="rounded-lg border border-slate-200 px-4 py-2 text-xs font-bold dark:border-slate-600" on:click={onClose}>{$_('common.close')}</button>
                <button class="rounded-lg bg-blue-600 px-4 py-2 text-xs font-bold text-white" on:click={openTeam}>{$_('teams.open_board')}</button>
            </div>
        {:else}
            <div class="mt-4 space-y-3">
                <label class="block">
                    <span class="mb-1 block text-xs font-bold text-slate-500">{$_('teams.team_name')}</span>
                    <input bind:value={teamName} maxlength="80" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" />
                </label>
                <label class="block">
                    <span class="mb-1 block text-xs font-bold text-slate-500">{$_('teams.your_display_name')}</span>
                    <input bind:value={ownerName} maxlength="80" autocomplete="nickname" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" />
                </label>
                <label class="block">
                    <span class="mb-1 block text-xs font-bold text-slate-500">{$_('teams.invitee_display_name')}</span>
                    <input bind:value={inviteeName} maxlength="80" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" />
                </label>
                <label class="block">
                    <span class="mb-1 block text-xs font-bold text-slate-500">{$_('teams.invitee_email')}</span>
                    <input bind:value={inviteeEmail} type="email" autocomplete="off" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" />
                </label>
                <p class="text-[11px] text-slate-500 dark:text-slate-400">{$_('teams.invite_identity_note')}</p>
                <p class="rounded-lg border border-amber-200 bg-amber-50 p-2 text-[11px] text-amber-800 dark:border-amber-900 dark:bg-amber-950/30 dark:text-amber-200">{$_('teams.share_details_warning')}</p>
                {#if error}<p role="alert" class="rounded-lg bg-red-50 p-2 text-xs text-red-700 dark:bg-red-950/30 dark:text-red-300">{error}</p>{/if}
            </div>
            <div class="mt-5 flex justify-end gap-2">
                <button class="rounded-lg border border-slate-200 px-4 py-2 text-xs font-bold dark:border-slate-600" on:click={onClose} disabled={busy}>{$_('common.cancel')}</button>
                <button class="rounded-lg bg-blue-600 px-4 py-2 text-xs font-bold text-white disabled:opacity-50" on:click={share} disabled={busy || !task || !teamName.trim() || !ownerName.trim() || !inviteeName.trim() || !inviteeEmail.trim()}>{busy ? $_('common.loading') : $_('teams.create_share_invite')}</button>
            </div>
        {/if}
    </div>
</AnimatedModal>
