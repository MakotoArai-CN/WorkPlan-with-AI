<script>
    import { onDestroy, onMount } from 'svelte';
    import { _ } from 'svelte-i18n';
    import SelectMenu from './SelectMenu.svelte';
    import { showConfirm, showToast } from '../stores/modal.js';
    import { teamsStore, teamTaskSelection } from '../stores/teams.js';

    let email = '';
    let password = '';
    let displayName = '';
    let signup = false;
    let teamName = '';
    let inviteDisplayName = '';
    let inviteEmail = '';
    let inviteCode = '';
    let newInviteCode = '';
    let taskTitle = '';
    let taskDescription = '';
    let taskDate = '';
    let taskDeadline = '';
    let parentTaskId = '';
    let commentBody = '';
    let selectedTaskId = '';
    let teamNameDraft = '';
    let history = [];
    let comments = [];
    let taskTitleDraft = '';
    let taskDescriptionDraft = '';
    let taskDateDraft = '';
    let taskDeadlineDraft = '';
    let busy = false;

    let refreshTimer;
    onMount(() => {
        void teamsStore.initialize();
        refreshTimer = setInterval(() => {
            if (document.visibilityState === 'visible' && $teamsStore.user) {
                void teamsStore.refreshActiveTeam().catch(() => {});
            }
        }, 15000);
    });
    onDestroy(() => { if (refreshTimer) clearInterval(refreshTimer); });

    $: activeTeam = $teamsStore.teams.find(team => team.id === $teamsStore.activeTeamId) || null;
    $: selectedTask = $teamsStore.tasks.find(task => task.id === selectedTaskId) || null;
    $: teamNameDraft = activeTeam?.name || '';
    $: if ($teamTaskSelection && $teamsStore.tasks.some(task => task.id === $teamTaskSelection)) {
        const selectedId = $teamTaskSelection;
        teamTaskSelection.set('');
        void selectTask($teamsStore.tasks.find(task => task.id === selectedId));
    }

    async function act(operation, successMessage = '') {
        busy = true;
        try {
            const result = await operation();
            if (successMessage) showToast({ message: successMessage, type: 'success' });
            return result;
        } catch (error) {
            showToast({ message: String(error?.message || error), type: 'error' });
            return null;
        } finally {
            busy = false;
        }
    }

    async function authenticate() {
        if (signup) {
            const result = await act(() => teamsStore.signUp(email, password, displayName));
            if (result?.user && !result.session) {
                showToast({ message: $_('teams.confirm_email'), type: 'info', duration: 7000 });
            }
        } else {
            await act(() => teamsStore.signIn(email, password));
        }
    }

    async function createTeam() {
        const id = await act(() => teamsStore.createTeam(teamName, displayName || $teamsStore.user?.user_metadata?.display_name || $teamsStore.user?.email?.split('@')[0] || 'Member'));
        if (id) {
            teamName = '';
            inviteDisplayName = '';
            await teamsStore.refresh();
        }
    }

    async function addInvite() {
        if (!activeTeam || !inviteDisplayName.trim() || !inviteEmail.trim()) return;
        const result = await act(() => teamsStore.createInvite(activeTeam.id, inviteDisplayName, inviteEmail));
        if (result?.code) {
            newInviteCode = result.code;
            inviteDisplayName = '';
            inviteEmail = '';
        }
    }

    async function redeemInvite() {
        if (!inviteCode.trim() || !displayName.trim()) return;
        const id = await act(() => teamsStore.redeemInvite(inviteCode, displayName));
        if (id) {
            inviteCode = '';
            await teamsStore.refresh();
        }
    }

    async function createTask() {
        if (!activeTeam || !taskTitle.trim()) return;
        const result = await act(() => teamsStore.createTask(activeTeam.id, {
            title: taskTitle.trim(),
            description: taskDescription.trim(),
            parent_id: parentTaskId || null,
            date: taskDate || '',
            deadline: taskDeadline || ''
        }), $_('teams.task_created'));
        if (result) {
            taskTitle = '';
            taskDescription = '';
            taskDate = '';
            taskDeadline = '';
            parentTaskId = '';
        }
    }

    async function selectTask(task) {
        selectedTaskId = task.id;
        history = [];
        comments = [];
        const userId = $teamsStore.user?.id;
        taskTitleDraft = task.title || '';
        taskDescriptionDraft = task.description || '';
        taskDateDraft = task.task_date || '';
        taskDeadlineDraft = toLocalDateTimeInput(task.deadline);
        const [nextHistory, nextComments] = await Promise.all([
            teamsStore.getTaskHistory(task.id).catch(() => []),
            teamsStore.getTaskComments(task.id).catch(() => [])
        ]);
        if (selectedTaskId !== task.id || $teamsStore.activeTeamId !== task.team_id || $teamsStore.user?.id !== userId) return;
        history = nextHistory || [];
        comments = nextComments || [];
    }

    async function updateStatus(task, status) {
        if (status === task.status) return;
        await act(() => teamsStore.updateTask({ id: task.id, version: task.version, changes: { status } }), $_('teams.task_updated'));
        const refreshed = $teamsStore.tasks.find(item => item.id === task.id);
        if (refreshed) await selectTask(refreshed);
    }

    async function changeAssignment(task, event) {
        const userId = event.currentTarget.value || null;
        await act(() => teamsStore.assignTask(task.id, userId), $_('teams.assignment_updated'));
    }

    async function requestTransfer(task, event) {
        const select = event.currentTarget;
        const userId = select.value;
        if (!userId) return;
        await act(() => teamsStore.requestTransfer(task.id, userId), $_('teams.transfer_requested'));
        select.value = '';
    }

    async function respondTransfer(transfer, accept) {
        await act(() => teamsStore.respondTransfer(transfer.id, accept), $_(accept ? 'teams.transfer_accepted' : 'teams.transfer_rejected'));
    }

    async function addComment() {
        if (!selectedTask || !commentBody.trim()) return;
        const result = await act(() => teamsStore.addComment(selectedTask.id, commentBody), $_('teams.comment_added'));
        if (result) {
            commentBody = '';
            await selectTask(selectedTask);
        }
    }

    async function saveTaskDetails() {
        if (!selectedTask || !canEditTask(selectedTask)) return;
        const changes = {};
        if (taskTitleDraft.trim() && taskTitleDraft.trim() !== selectedTask.title) changes.title = taskTitleDraft.trim();
        if (taskDescriptionDraft !== (selectedTask.description || '')) changes.description = taskDescriptionDraft;
        if (taskDateDraft !== (selectedTask.task_date || '')) changes.date = taskDateDraft;
        if (taskDeadlineDraft !== toLocalDateTimeInput(selectedTask.deadline)) {
            changes.deadline = taskDeadlineDraft ? new Date(taskDeadlineDraft).toISOString() : '';
        }
        if (!Object.keys(changes).length) return;
        const result = await act(() => teamsStore.updateTask({ id: selectedTask.id, version: selectedTask.version, changes }), $_('teams.task_updated'));
        if (result !== null) {
            const refreshed = $teamsStore.tasks.find(item => item.id === selectedTask.id);
            if (refreshed) await selectTask(refreshed);
        }
    }

    async function renameTeam() {
        if (!activeTeam || !teamNameDraft.trim() || teamNameDraft.trim() === activeTeam.name) return;
        await act(() => teamsStore.renameTeam(activeTeam.id, teamNameDraft.trim()), $_('teams.renamed'));
    }

    async function deleteTask(task) {
        const confirmed = await showConfirm({
            title: $_('teams.delete_task'),
            message: $_('teams.delete_task_confirm'),
            confirmText: $_('common.delete'),
            cancelText: $_('common.cancel'),
            variant: 'danger'
        });
        if (!confirmed) return;
        await act(() => teamsStore.deleteTask(task), $_('teams.task_deleted'));
        if (selectedTaskId === task.id) selectedTaskId = '';
    }

    async function removeMember(member) {
        const confirmed = await showConfirm({
            title: $_('teams.remove_member'),
            message: $_('teams.remove_member_confirm', { values: { name: member.display_name } }),
            confirmText: $_('teams.remove_member'),
            cancelText: $_('common.cancel'),
            variant: 'danger'
        });
        if (confirmed) await act(() => teamsStore.removeMember(activeTeam.id, member.user_id), $_('teams.member_removed'));
    }

    async function transferLeadership(member) {
        const confirmed = await showConfirm({
            title: $_('teams.transfer_leadership'),
            message: $_('teams.transfer_leadership_confirm', { values: { name: member.display_name } }),
            confirmText: $_('teams.transfer_leadership'),
            cancelText: $_('common.cancel'),
            variant: 'warning'
        });
        if (confirmed) await act(() => teamsStore.transferLeadership(activeTeam.id, member.user_id), $_('teams.leadership_transferred'));
    }

    async function deleteTeam() {
        const confirmed = await showConfirm({
            title: $_('teams.delete_team'),
            message: $_('teams.delete_team_confirm'),
            confirmText: $_('teams.delete_team'),
            cancelText: $_('common.cancel'),
            variant: 'danger'
        });
        if (confirmed) await act(() => teamsStore.deleteTeam(activeTeam.id), $_('teams.team_deleted'));
    }

    async function leaveTeam() {
        const confirmed = await showConfirm({
            title: $_('teams.leave_team'),
            message: $_('teams.leave_team_confirm'),
            confirmText: $_('teams.leave_team'),
            cancelText: $_('common.cancel'),
            variant: 'warning'
        });
        if (confirmed) await act(() => teamsStore.leaveTeam(activeTeam.id), $_('teams.team_left'));
    }

    async function revokeInvite(invite) {
        const confirmed = await showConfirm({
            title: $_('teams.revoke_invite'),
            message: $_('teams.revoke_invite_confirm'),
            confirmText: $_('teams.revoke_invite'),
            cancelText: $_('common.cancel'),
            variant: 'warning'
        });
        if (confirmed) await act(() => teamsStore.revokeInvite(invite.id), $_('teams.invite_revoked'));
    }

    async function copyInviteCode() {
        try {
            await navigator.clipboard.writeText(newInviteCode);
            showToast({ message: $_('common.copied'), type: 'success' });
        } catch {
            showToast({ message: newInviteCode, type: 'info', duration: 10000 });
        }
    }

    function memberName(userId) {
        return $teamsStore.members.find(member => member.user_id === userId)?.display_name || $_('teams.unknown_member');
    }

    function toLocalDateTimeInput(value) {
        if (!value) return '';
        const date = new Date(value);
        if (Number.isNaN(date.getTime())) return '';
        const local = new Date(date.getTime() - date.getTimezoneOffset() * 60000);
        return local.toISOString().slice(0, 16);
    }

    function canEditTask(task) {
        return activeTeam?.role === 'leader'
            || task.created_by === $teamsStore.user?.id
            || task.assigned_to === $teamsStore.user?.id;
    }
</script>

<div class="flex h-full min-h-0 flex-col overflow-hidden bg-slate-50 dark:bg-slate-900">
    <header class="flex h-14 shrink-0 items-center justify-between border-b border-slate-200 bg-white px-4 md:h-16 md:px-6 dark:border-slate-700 dark:bg-slate-800">
        <div>
            <h2 class="text-base font-bold text-slate-800 md:text-lg dark:text-slate-100">{$_('teams.title')}</h2>
            <p class="text-[10px] text-slate-500 md:text-xs dark:text-slate-400">{$_('teams.subtitle')}</p>
        </div>
        {#if $teamsStore.user}
            <button class="rounded-lg border border-slate-200 px-3 py-2 text-xs font-bold text-slate-600 dark:border-slate-600 dark:text-slate-300" on:click={() => act(() => teamsStore.signOut())} disabled={busy}>{$_('teams.sign_out')}</button>
        {/if}
    </header>

    <div class="flex-1 space-y-4 overflow-y-auto p-4 pb-28 md:p-6">
        {#if $teamsStore.error}
            <div role="alert" class="rounded-xl border border-amber-200 bg-amber-50 px-4 py-3 text-xs text-amber-800 dark:border-amber-900 dark:bg-amber-950/40 dark:text-amber-200">
                {$teamsStore.error}
                {#if $teamsStore.error.toLowerCase().includes('workplan_team_') || $teamsStore.error.toLowerCase().includes('schema cache')}
                    <p class="mt-1">{$_('teams.migration_hint')}</p>
                {/if}
            </div>
        {/if}

        {#if !$teamsStore.user}
            <section class="mx-auto max-w-xl rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-700 dark:bg-slate-800">
                <h3 class="font-bold text-slate-800 dark:text-slate-100">{$_(signup ? 'teams.create_account' : 'teams.sign_in')}</h3>
                <p class="mt-1 text-xs text-slate-500 dark:text-slate-400">{$_('teams.identity_hint')}</p>
                <div class="mt-4 space-y-3">
                    {#if signup}
                        <input bind:value={displayName} maxlength="80" autocomplete="nickname" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.display_name')} />
                    {/if}
                    <input bind:value={email} type="email" autocomplete="username" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.email')} />
                    <input bind:value={password} type="password" autocomplete={signup ? 'new-password' : 'current-password'} class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.password')} on:keydown={(event) => event.key === 'Enter' && authenticate()} />
                    <button class="w-full rounded-lg bg-blue-600 px-4 py-2.5 text-sm font-bold text-white disabled:opacity-50" disabled={busy || !email || password.length < 8 || (signup && !displayName.trim())} on:click={authenticate}>{$_(signup ? 'teams.create_account' : 'teams.sign_in')}</button>
                    <button class="w-full py-2 text-xs text-blue-600" on:click={() => signup = !signup}>{$_(signup ? 'teams.have_account' : 'teams.need_account')}</button>
                </div>
            </section>
        {:else}
            <details open={!$teamsStore.teams.length}>
            <summary class="cursor-pointer">{$_('teams.create_team')} / {$_('teams.join_team')}</summary>
            <div class="mx-auto grid max-w-4xl gap-4 md:grid-cols-2">
                <section class="rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-700 dark:bg-slate-800">
                    <h3 class="font-bold text-slate-800 dark:text-slate-100">{$_('teams.create_team')}</h3>
                    <div class="mt-3 space-y-3">
                        <input bind:value={teamName} maxlength="80" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.team_name')} />
                        <input bind:value={displayName} maxlength="80" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.display_name')} />
                        <button class="rounded-lg bg-blue-600 px-4 py-2 text-sm font-bold text-white disabled:opacity-50" disabled={busy || !teamName.trim() || !displayName.trim()} on:click={createTeam}>{$_('teams.create_team')}</button>
                    </div>
                </section>
                <section class="rounded-xl border border-slate-200 bg-white p-5 dark:border-slate-700 dark:bg-slate-800">
                    <h3 class="font-bold text-slate-800 dark:text-slate-100">{$_('teams.join_team')}</h3>
                    <div class="mt-3 space-y-3">
                        <input bind:value={inviteCode} autocomplete="off" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.invite_code')} />
                        <input bind:value={displayName} maxlength="80" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.display_name')} />
                        <button class="rounded-lg bg-emerald-600 px-4 py-2 text-sm font-bold text-white disabled:opacity-50" disabled={busy || !inviteCode.trim() || !displayName.trim()} on:click={redeemInvite}>{$_('teams.join_team')}</button>
                    </div>
                </section>
            </div>
            </details>
            {#if activeTeam}
            <div class="flex flex-wrap items-center gap-3 rounded-xl border border-slate-200 bg-white p-3 dark:border-slate-700 dark:bg-slate-800">
                <label class="min-w-48 flex-1">
                    <span class="mb-1 block text-[10px] font-bold uppercase tracking-wide text-slate-400">{$_('teams.team')}</span>
                    <SelectMenu value={activeTeam?.id || ''} options={$teamsStore.teams.map(team => ({ value: team.id, label: `${team.name}${team.role === 'leader' ? ` · ${$_('teams.leader')}` : ''}` }))} onchange={teamsStore.setActiveTeam} className="w-full" />
                </label>
                {#if activeTeam?.role === 'leader'}
                    <div class="flex min-w-56 flex-1 gap-2">
                        <input bind:value={teamNameDraft} maxlength="80" class="min-w-0 flex-1 rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" aria-label={$_('teams.team_name')} />
                        <button class="rounded-lg border border-slate-200 px-3 text-xs font-bold dark:border-slate-600" disabled={busy || !teamNameDraft.trim()} on:click={renameTeam}>{$_('teams.rename')}</button>
                    </div>
                    <button class="rounded-lg border border-red-200 px-3 py-2 text-xs font-bold text-red-600 dark:border-red-900 dark:text-red-300" disabled={busy} on:click={deleteTeam}>{$_('teams.delete_team')}</button>
                {:else if activeTeam}
                    <button class="rounded-lg border border-slate-200 px-3 py-2 text-xs font-bold dark:border-slate-600" disabled={busy} on:click={leaveTeam}>{$_('teams.leave_team')}</button>
                {/if}
            </div>

            {#if activeTeam?.role === 'leader'}
                <section class="rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-700 dark:bg-slate-800">
                    <h3 class="font-bold text-slate-800 dark:text-slate-100">{$_('teams.invite_members')}</h3>
                    <div class="mt-3 flex flex-wrap gap-2">
                        <input bind:value={inviteDisplayName} maxlength="80" class="min-w-48 flex-1 rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.invitee_display_name')} />
                        <input bind:value={inviteEmail} type="email" autocomplete="off" class="min-w-48 flex-1 rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.invitee_email')} />
                        <button class="rounded-lg bg-blue-600 px-4 py-2 text-xs font-bold text-white disabled:opacity-50" disabled={busy || !inviteDisplayName.trim() || !inviteEmail.trim()} on:click={addInvite}>{$_('teams.create_invite')}</button>
                    </div>
                    {#if newInviteCode}
                        <div class="mt-3 rounded-lg border border-blue-200 bg-blue-50 p-3 dark:border-blue-900 dark:bg-blue-950/30">
                            <div class="text-xs font-bold text-blue-800 dark:text-blue-200">{$_('teams.invite_once')}</div>
                            <div class="mt-2 flex flex-wrap items-center gap-2">
                                <code class="min-w-0 flex-1 break-all text-xs text-blue-900 dark:text-blue-100">{newInviteCode}</code>
                                <button class="rounded border border-blue-300 px-3 py-1.5 text-xs font-bold text-blue-700 dark:border-blue-800 dark:text-blue-200" on:click={copyInviteCode}>{$_('common.copy')}</button>
                            </div>
                        </div>
                    {/if}
                    {#if $teamsStore.invites.length}
                        <div class="mt-3 space-y-2">
                            {#each $teamsStore.invites as invite (invite.id)}
                                <div class="flex flex-wrap items-center justify-between gap-2 rounded-lg bg-slate-50 px-3 py-2 text-xs dark:bg-slate-900/50">
                                    <span class="text-slate-600 dark:text-slate-300">{invite.invited_display_name} ({invite.invited_email}) · {invite.redeemed_at ? $_('teams.invite_redeemed') : invite.revoked_at ? $_('teams.invite_revoked') : new Date(invite.expires_at) < new Date() ? $_('teams.invite_expired') : $_('teams.invite_pending')}</span>
                                    {#if !invite.redeemed_at && !invite.revoked_at && new Date(invite.expires_at) > new Date()}
                                        <button class="text-red-600 dark:text-red-300" disabled={busy} on:click={() => revokeInvite(invite)}>{$_('teams.revoke_invite')}</button>
                                    {/if}
                                </div>
                            {/each}
                        </div>
                    {/if}
                </section>
            {/if}

            <div class="grid gap-4 xl:grid-cols-[minmax(0,1fr)_minmax(18rem,0.8fr)]">
                <div class="space-y-4">
                    <section class="rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-700 dark:bg-slate-800">
                        <div class="flex flex-wrap items-start justify-between gap-2">
                            <div>
                                <h3 class="font-bold text-slate-800 dark:text-slate-100">{$_('teams.task_pool')}</h3>
                                <p class="mt-1 text-xs text-slate-500 dark:text-slate-400">{$_('teams.progress_visible')}</p>
                            </div>
                            <span class="rounded-full bg-cyan-50 px-2.5 py-1 text-[10px] font-bold text-cyan-700 dark:bg-cyan-950/50 dark:text-cyan-300">{$_('teams.team_badge')}</span>
                        </div>
                        <form class="mt-4 grid gap-2 sm:grid-cols-2" on:submit|preventDefault={createTask}>
                            <input bind:value={taskTitle} maxlength="500" class="rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600" placeholder={$_('teams.task_title')} />
                            <select bind:value={parentTaskId} class="rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm dark:border-slate-600">
                                <option value="">{$_('teams.top_level_task')}</option>
                                {#each $teamsStore.tasks.filter(task => !task.parent_id) as task}
                                    <option value={task.id}>{$_('teams.subtask_of', { values: { title: task.title } })}</option>
                                {/each}
                            </select>
                            <textarea bind:value={taskDescription} rows="2" class="rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-sm sm:col-span-2 dark:border-slate-600" placeholder={$_('teams.task_description')}></textarea>
                            <label class="text-xs text-slate-500">{$_('teams.task_date')}<input bind:value={taskDate} type="date" class="mt-1 w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-xs dark:border-slate-600" /></label>
                            <label class="text-xs text-slate-500">{$_('teams.task_deadline')}<input bind:value={taskDeadline} type="datetime-local" class="mt-1 w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-xs dark:border-slate-600" /></label>
                            <button class="rounded-lg bg-blue-600 px-4 py-2 text-sm font-bold text-white disabled:opacity-50 sm:col-span-2" disabled={busy || !taskTitle.trim()}>{$_('teams.add_task')}</button>
                        </form>
                    </section>

                    {#each $teamsStore.tasks.filter(task => !task.parent_id) as task (task.id)}
                        <section class={`rounded-xl border bg-white p-4 dark:bg-slate-800 ${selectedTaskId === task.id ? 'border-blue-400 dark:border-blue-700' : 'border-slate-200 dark:border-slate-700'}`}>
                            <div class="flex flex-wrap items-start gap-3">
                                <button class="min-w-0 flex-1 text-left" on:click={() => selectTask(task)}>
                                    <span class="block break-words font-bold text-slate-800 dark:text-slate-100">{task.title}</span>
                                    {#if task.description}<span class="mt-1 block whitespace-pre-wrap text-xs text-slate-500 dark:text-slate-400">{task.description}</span>{/if}
                                </button>
                                <select value={task.status} aria-label={$_('teams.task_status')} disabled={!canEditTask(task)} class="rounded-lg border border-slate-200 bg-transparent px-2 py-1.5 text-xs disabled:opacity-50 dark:border-slate-600" on:change={(event) => updateStatus(task, event.currentTarget.value)}>
                                    <option value="todo">{$_('task_status.todo')}</option><option value="doing">{$_('task_status.doing')}</option><option value="done">{$_('task_status.done')}</option>
                                </select>
                            </div>
                            <div class="mt-3 flex flex-wrap items-center gap-2 border-t border-slate-100 pt-3 text-xs dark:border-slate-700">
                                {#if task.assigned_to}
                                    <span class="text-slate-500 dark:text-slate-400">{$_('teams.assigned_to')}: <strong class="text-slate-700 dark:text-slate-200">{memberName(task.assigned_to)}</strong></span>
                                {:else}
                                    <span class="text-amber-700 dark:text-amber-300">{$_('teams.unassigned')}</span>
                                {/if}
                                {#if !task.assigned_to}
                                    <button class="rounded border border-emerald-200 px-2.5 py-1 font-bold text-emerald-700 dark:border-emerald-900 dark:text-emerald-300" disabled={busy} on:click={() => act(() => teamsStore.claimTask(task.id), $_('teams.task_claimed'))}>{$_('teams.claim')}</button>
                                {/if}
                                {#if activeTeam?.role === 'leader'}
                                    <select value={task.assigned_to || ''} aria-label={$_('teams.assign')} class="ml-auto rounded-lg border border-slate-200 bg-transparent px-2 py-1.5 text-xs dark:border-slate-600" on:change={(event) => changeAssignment(task, event)}>
                                        <option value="">{$_('teams.unassigned')}</option>
                                        {#each $teamsStore.members as member}
                                            <option value={member.user_id}>{member.display_name}</option>
                                        {/each}
                                    </select>
                                {/if}
                                {#if task.assigned_to === $teamsStore.user.id}
                                    <select value="" aria-label={$_('teams.request_transfer')} class="ml-auto rounded-lg border border-slate-200 bg-transparent px-2 py-1.5 text-xs dark:border-slate-600" on:change={(event) => requestTransfer(task, event)}>
                                        <option value="">{$_('teams.request_transfer')}</option>
                                        {#each $teamsStore.members.filter(member => member.user_id !== $teamsStore.user.id) as member}
                                            <option value={member.user_id}>{member.display_name}</option>
                                        {/each}
                                    </select>
                                {/if}
                                {#if activeTeam?.role === 'leader' || task.created_by === $teamsStore.user.id}
                                    <button class="rounded border border-red-200 px-2.5 py-1 font-bold text-red-600 dark:border-red-900 dark:text-red-300" disabled={busy} on:click={() => deleteTask(task)}>{$_('common.delete')}</button>
                                {/if}
                            </div>
                            {#each $teamsStore.tasks.filter(child => child.parent_id === task.id) as child (child.id)}
                                <div class="mt-2 flex flex-wrap items-center gap-2 rounded-lg bg-slate-50 px-3 py-2 text-xs dark:bg-slate-900/50">
                                    <button class="min-w-0 flex-1 truncate text-left" on:click={() => selectTask(child)}>↳ {child.title}</button>
                                    <select value={child.status} aria-label={$_('teams.task_status')} disabled={!canEditTask(child)} class="rounded border border-slate-200 bg-transparent px-1.5 py-1 text-[10px] disabled:opacity-50 dark:border-slate-600" on:change={(event) => updateStatus(child, event.currentTarget.value)}>
                                        <option value="todo">{$_('task_status.todo')}</option><option value="doing">{$_('task_status.doing')}</option><option value="done">{$_('task_status.done')}</option>
                                    </select>
                                    {#if child.assigned_to}
                                        <span class="text-[10px] text-slate-500">{memberName(child.assigned_to)}</span>
                                    {:else}
                                        <button class="rounded border border-emerald-200 px-2 py-1 text-[10px] font-bold text-emerald-700 dark:border-emerald-900 dark:text-emerald-300" disabled={busy} on:click={() => act(() => teamsStore.claimTask(child.id), $_('teams.task_claimed'))}>{$_('teams.claim')}</button>
                                    {/if}
                                    {#if activeTeam?.role === 'leader'}
                                        <select value={child.assigned_to || ''} aria-label={$_('teams.assign')} class="rounded border border-slate-200 bg-transparent px-1.5 py-1 text-[10px] dark:border-slate-600" on:change={(event) => changeAssignment(child, event)}>
                                            <option value="">{$_('teams.unassigned')}</option>
                                            {#each $teamsStore.members as member}
                                                <option value={member.user_id}>{member.display_name}</option>
                                            {/each}
                                        </select>
                                    {/if}
                                    {#if child.assigned_to === $teamsStore.user.id}
                                        <select value="" aria-label={$_('teams.request_transfer')} class="rounded border border-slate-200 bg-transparent px-1.5 py-1 text-[10px] dark:border-slate-600" on:change={(event) => requestTransfer(child, event)}>
                                            <option value="">{$_('teams.request_transfer')}</option>
                                            {#each $teamsStore.members.filter(member => member.user_id !== $teamsStore.user.id) as member}
                                                <option value={member.user_id}>{member.display_name}</option>
                                            {/each}
                                        </select>
                                    {/if}
                                </div>
                            {/each}
                        </section>
                    {:else}
                        <div class="rounded-xl border border-dashed border-slate-300 p-6 text-center text-sm text-slate-500 dark:border-slate-700">{$_('teams.no_tasks')}</div>
                    {/each}
                </div>

                <aside class="space-y-4">
                    <section class="rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-700 dark:bg-slate-800">
                        <h3 class="font-bold text-slate-800 dark:text-slate-100">{$_('teams.members_progress')}</h3>
                        <div class="mt-3 space-y-2">
                            {#each $teamsStore.members as member (member.user_id)}
                                {@const assigned = $teamsStore.tasks.filter(task => task.assigned_to === member.user_id)}
                                {@const finished = assigned.filter(task => task.status === 'done').length}
                                <div class="rounded-lg bg-slate-50 px-3 py-2.5 dark:bg-slate-900/50">
                                    <div class="flex items-center justify-between gap-2 text-xs">
                                        <span class="font-bold text-slate-700 dark:text-slate-200">{member.display_name}{member.role === 'leader' ? ` · ${$_('teams.leader')}` : ''}</span>
                                        <span class="text-slate-500 dark:text-slate-400">{finished}/{assigned.length} {$_('teams.completed')}</span>
                                    </div>
                                    <div class="mt-1 text-[10px] text-slate-500 dark:text-slate-400">{$_('teams.active_tasks')}: {assigned.filter(task => task.status !== 'done').length}</div>
                                {#if activeTeam?.role === 'leader' && member.user_id !== $teamsStore.user.id}
                                    <button class="mt-1 mr-2 text-[10px] font-bold text-blue-600 dark:text-blue-300" disabled={busy} on:click={() => transferLeadership(member)}>{$_('teams.transfer_leadership')}</button>
                                    <button class="mt-1 text-[10px] font-bold text-red-600 dark:text-red-300" disabled={busy} on:click={() => removeMember(member)}>{$_('teams.remove_member')}</button>
                                {/if}
                                </div>
                            {/each}
                        </div>
                    </section>

                    {#if $teamsStore.transfers.some(transfer => transfer.to_user === $teamsStore.user.id)}
                        <section class="rounded-xl border border-amber-200 bg-amber-50 p-4 dark:border-amber-900 dark:bg-amber-950/30">
                            <h3 class="font-bold text-amber-900 dark:text-amber-200">{$_('teams.transfers_to_accept')}</h3>
                            {#each $teamsStore.transfers.filter(transfer => transfer.to_user === $teamsStore.user.id) as transfer (transfer.id)}
                                {@const transferTask = $teamsStore.tasks.find(task => task.id === transfer.task_id)}
                                <div class="mt-3 rounded-lg bg-white p-3 dark:bg-slate-900/60">
                                    <div class="text-xs font-bold">{transferTask?.title || $_('teams.task')}</div>
                                    <div class="mt-1 text-[10px] text-slate-500">{$_('teams.transfer_from', { values: { name: memberName(transfer.from_user) } })}</div>
                                    <div class="mt-2 flex gap-2">
                                        <button class="rounded bg-emerald-600 px-3 py-1.5 text-xs font-bold text-white" disabled={busy} on:click={() => respondTransfer(transfer, true)}>{$_('teams.accept')}</button>
                                        <button class="rounded border border-slate-200 px-3 py-1.5 text-xs font-bold" disabled={busy} on:click={() => respondTransfer(transfer, false)}>{$_('teams.reject')}</button>
                                    </div>
                                </div>
                            {/each}
                        </section>
                    {/if}

                    {#if selectedTask}
                        <section class="rounded-xl border border-slate-200 bg-white p-4 dark:border-slate-700 dark:bg-slate-800">
                            <h3 class="break-words font-bold text-slate-800 dark:text-slate-100">{$_('teams.task_detail')}: {selectedTask.title}</h3>
                            {#each $teamsStore.transfers.filter(item => item.requested_by === $teamsStore.user.id && item.task_id === selectedTask.id) as transfer (transfer.id)}
                                <button disabled={busy} class="mt-2 rounded-lg border px-3 py-2 text-xs" on:click={() => act(() => teamsStore.cancelTransfer(transfer.id))}>
                                    {$_('teams.cancel_transfer')} · {memberName(transfer.to_user)}
                                </button>
                            {/each}
                            {#if canEditTask(selectedTask)}
                                <form class="mt-3 space-y-2" on:submit|preventDefault={saveTaskDetails}>
                                    <input bind:value={taskTitleDraft} maxlength="500" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-xs dark:border-slate-600" aria-label={$_('teams.task_title')} />
                                    <textarea bind:value={taskDescriptionDraft} rows="3" class="w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-xs dark:border-slate-600" aria-label={$_('teams.task_description')}></textarea>
                                    <label class="block text-xs text-slate-500">{$_('teams.task_date')}<input bind:value={taskDateDraft} type="date" class="mt-1 w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-xs dark:border-slate-600" /></label>
                                    <label class="block text-xs text-slate-500">{$_('teams.task_deadline')}<input bind:value={taskDeadlineDraft} type="datetime-local" class="mt-1 w-full rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-xs dark:border-slate-600" /></label>
                                    <button class="rounded-lg border border-slate-200 px-3 py-1.5 text-xs font-bold dark:border-slate-600" disabled={busy || !taskTitleDraft.trim()}>{$_('teams.save_task_details')}</button>
                                </form>
                            {/if}
                            <form class="mt-3 flex gap-2" on:submit|preventDefault={addComment}>
                                <input bind:value={commentBody} maxlength="8000" class="min-w-0 flex-1 rounded-lg border border-slate-200 bg-transparent px-3 py-2 text-xs dark:border-slate-600" placeholder={$_('teams.comment_placeholder')} />
                                <button class="rounded-lg bg-blue-600 px-3 py-2 text-xs font-bold text-white" disabled={busy || !commentBody.trim()}>{$_('common.send')}</button>
                            </form>
                            <h4 class="mt-4 text-[10px] font-bold uppercase tracking-wide text-slate-400">{$_('teams.comments')}</h4>
                            <div class="mt-2 space-y-2">
                                {#each comments as comment (comment.id)}
                                    <div class="rounded-lg bg-slate-50 p-2.5 dark:bg-slate-900/50">
                                        <div class="text-[10px] font-bold text-slate-600 dark:text-slate-300">{memberName(comment.author_id)} · {new Date(comment.created_at).toLocaleString()}</div>
                                        <p class="mt-1 whitespace-pre-wrap break-words text-xs text-slate-700 dark:text-slate-200">{comment.body}</p>
                                    </div>
                                {:else}
                                    <p class="text-xs text-slate-500">{$_('teams.no_comments')}</p>
                                {/each}
                            </div>
                            <h4 class="mt-4 text-[10px] font-bold uppercase tracking-wide text-slate-400">{$_('teams.activity')}</h4>
                            <div class="mt-2 space-y-2">
                                {#each history as item (item.id)}
                                    <div class="text-[10px] text-slate-500 dark:text-slate-400">{memberName(item.actor_id)} · {$_(`teams.activity_${item.kind}`)} · {new Date(item.created_at).toLocaleString()}</div>
                                {:else}
                                    <p class="text-xs text-slate-500">{$_('teams.no_activity')}</p>
                                {/each}
                            </div>
                        </section>
                    {/if}
                </aside>
            </div>
            {/if}
        {/if}
    </div>
</div>
