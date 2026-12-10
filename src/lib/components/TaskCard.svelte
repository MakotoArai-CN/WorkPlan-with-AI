<script>
    import { taskStore, activeTask } from '../stores/tasks.js';
    import { showConfirm, showToast } from '../stores/modal.js';
    import { _ } from 'svelte-i18n';
    import { slide } from 'svelte/transition';
    import { get } from 'svelte/store';
    import { formatLocalDateTime } from '../utils/datetime.js';
    import SelectMenu from './SelectMenu.svelte';
    import { teamsStore } from '../stores/teams.js';

    export let task;
    export let openModal;
    export let onSelect;
    let cardEl;
    let deleting = false;
    let expanded = Boolean(task.expanded);
    let lastTaskId = task.id;

    $: if (task.id !== lastTaskId) {
        lastTaskId = task.id;
        expanded = Boolean(task.expanded);
    }
    $: if (!task.isTeamTask && Boolean(task.expanded) !== expanded) expanded = Boolean(task.expanded);

    $: isOverdue = task.deadline && task.deadline < formatLocalDateTime(new Date());
    $: statusOptions = [
        { value: 'todo', label: $_('task_status.todo') },
        { value: 'doing', label: $_('task_status.doing') },
        { value: 'done', label: $_('task_status.done') }
    ];
    $: priorityOptions = [
        { value: 'normal', label: $_('task_priority.normal'), icon: 'ph-fill ph-flag' },
        { value: 'urgent', label: $_('task_priority.urgent'), icon: 'ph-fill ph-flag' },
        { value: 'critical', label: $_('task_priority.critical'), icon: 'ph-fill ph-flag' }
    ];

    function getStatusStyle(status) {
        const styles = {
            todo: 'bg-slate-100 text-slate-500',
            doing: 'bg-blue-50 text-blue-600',
            done: 'bg-green-50 text-green-600'
        };
        return styles[status] || styles.todo;
    }

    function getPriorityStyle(priority) {
        const styles = {
            normal: 'text-blue-500',
            urgent: 'text-orange-500',
            critical: 'text-red-500'
        };
        return styles[priority] || styles.normal;
    }

    async function persistTaskChanges(changes) {
        if (!task.isTeamTask) return taskStore.updateTask(task.id, changes);
        try {
            return await teamsStore.updateTask({ id: task.id, version: task.version, changes });
        } catch (error) {
            showToast({ message: String(error?.message || error), type: 'error' });
            return null;
        }
    }

    function updateStatus(e) {
        const newStatus = e.target.value;
        if (task.isTeamTask) {
            void persistTaskChanges({ status: newStatus });
            return;
        }
        const now = formatLocalDateTime(new Date());
        const updates = { status: newStatus };
        if (newStatus === 'doing') {
            if (!task.startTime) updates.startTime = now;
            updates.completedDate = null;
        } else if (newStatus === 'done' && !task.isTeamTask) {
            updates.completedDate = now;
            updates.subtasks = task.subtasks?.map(s => ({ ...s, status: 'done' }));
        } else {
            updates.startTime = null;
            updates.completedDate = null;
        }
        void persistTaskChanges(updates);
    }

    function updatePriority(e) {
        void persistTaskChanges({ priority: e.target.value });
    }

    function expansionDuration() {
        if (typeof document !== 'undefined' && document.documentElement.classList.contains('reduce-animations')) return 0;
        if (typeof window !== 'undefined' && window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches) return 0;
        return 220;
    }

    function toggleExpanded() {
        expanded = !expanded;
        if (!task.isTeamTask) taskStore.updateTask(task.id, { expanded });
    }

    async function toggleSubtask(sub) {
        const newStatus = sub.status === 'done' ? 'todo' : 'done';
        if (task.isTeamTask && sub.teamTask) {
            try {
                await teamsStore.updateTask({ id: sub.id, version: sub.version, changes: { status: newStatus } });
                if (newStatus === 'done' && task.status === 'todo') {
                    const latestParent = get(teamsStore).tasks.find(item => item.id === task.id);
                    if (latestParent) await teamsStore.updateTask({ id: latestParent.id, version: latestParent.version, changes: { status: 'doing' } });
                }
            } catch (error) {
                showToast({ message: String(error?.message || error), type: 'error' });
            }
            return;
        }
        const subtasks = task.subtasks.map(s =>
            s.title === sub.title ? { ...s, status: newStatus } : s
        );
        const updates = { subtasks };
        if (newStatus === 'done' && task.status === 'todo') {
            updates.status = 'doing';
            const now = formatLocalDateTime(new Date());
            if (!task.startTime) updates.startTime = now;
        }
        void persistTaskChanges(updates);
    }

    async function addInlineSubtask(e) {
        if (e.key === 'Enter' && e.target.value.trim()) {
            if (task.isTeamTask) {
                try {
                    await teamsStore.createTask(task.teamId, {
                        title: e.target.value.trim(),
                        parent_id: task.id,
                        date: task.date || '',
                        priority: task.priority || 'normal'
                    });
                    e.target.value = '';
                } catch (error) {
                    showToast({ message: String(error?.message || error), type: 'error' });
                }
                return;
            }
            const subtasks = [...(task.subtasks || []), { title: e.target.value.trim(), status: 'todo' }];
            taskStore.updateTask(task.id, { subtasks });
            e.target.value = '';
        }
    }

    async function removeSubtask(index) {
        const subtask = task.subtasks[index];
        if (task.isTeamTask && subtask?.teamTask) {
            try {
                await teamsStore.deleteTask(subtask);
            } catch (error) {
                showToast({ message: String(error?.message || error), type: 'error' });
            }
            return;
        }
        const subtasks = task.subtasks.filter((_, i) => i !== index);
        taskStore.updateTask(task.id, { subtasks });
    }

    function canEditSubtask(subtask) {
        if (!task.isTeamTask || !subtask.teamTask) return true;
        const state = get(teamsStore);
        const role = state.teams.find(team => team.id === subtask.team_id)?.role;
        return role === 'leader' || subtask.created_by === state.user?.id || subtask.assigned_to === state.user?.id;
    }

    function canDeleteTask() {
        if (!task.isTeamTask) return true;
        const state = get(teamsStore);
        const role = state.teams.find(team => team.id === task.teamId)?.role;
        return role === 'leader' || task.created_by === state.user?.id;
    }

    async function claimSubtask(subtask) {
        try {
            await teamsStore.claimTask(subtask.id);
        } catch (error) {
            showToast({ message: String(error?.message || error), type: 'error' });
        }
    }

    function deleteMotionReduced() {
        if (typeof document === 'undefined') return true;
        return document.documentElement.classList.contains('reduce-animations')
            || window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches;
    }

    async function deleteTask() {
        const t = get(_);
        const confirmed = await showConfirm({
            title: t('task_detail.delete_title'),
            message: t('task.delete_confirm', { values: { title: task.title } }),
            confirmText: t('common.delete'),
            cancelText: t('common.cancel'),
            variant: 'danger'
        });
        if (!confirmed) return;

        if (cardEl && !deleteMotionReduced()) {
            cardEl.style.height = `${cardEl.offsetHeight}px`;
            await new Promise((resolve) => setTimeout(resolve, 20));
            deleting = true;
            await new Promise((resolve) => setTimeout(resolve, 280));
        }

        if (task.isTeamTask) {
            try {
                await teamsStore.deleteTask(task);
            } catch (error) {
                deleting = false;
                showToast({ message: String(error?.message || error), type: 'error' });
                return;
            }
        } else {
            taskStore.deleteTask(task.id);
        }
        if ($activeTask?.id === task.id) {
            activeTask.set(null);
        }
    }

    function formatTimeOnly(date) {
        return date && date.includes('T') ? date.split('T')[1] : '';
    }

    function getLatestNoteLine(note) {
        return note ? note.split('\n').filter(l => l.trim()).pop() : '';
    }

    function handleCardClick(event) {
        if (event.target instanceof Element && event.target.closest('[data-no-card-select="true"]')) {
            return;
        }
        onSelect();
    }

    function handleCardKeydown(event) {
        if (event.key === 'Enter' || event.key === ' ') {
            event.preventDefault();
            onSelect();
        }
    }
</script>

<div bind:this={cardEl} data-workplan-task-id={task.id} data-workplan-team-task={task.isTeamTask ? 'true' : undefined} on:click={handleCardClick}
    on:keydown={handleCardKeydown}
    role="button"
    tabindex="0"
    class="task-card bg-white rounded-xl shadow-sm border border-slate-200 relative overflow-hidden cursor-pointer group"
    class:active={$activeTask && $activeTask.id === task.id}
    class:deleting>
    {#if isOverdue}
        <div class="absolute top-0 left-0 right-0 h-1 bg-red-500 z-10"></div>
    {/if}

    <div class="p-3 flex items-center gap-2 md:gap-3 relative z-0 min-h-[4rem]">
        <button on:click|stopPropagation={toggleExpanded}
            class="shrink-0 text-slate-400 w-5 md:w-6 transition-transform duration-200"
            class:rotate-90={expanded}
            aria-label={expanded ? $_('dashboard.collapse') : $_('dashboard.expand')}>
            <i class="ph-bold ph-caret-right text-lg"></i>
        </button>

        <div class="w-14 md:w-24 shrink-0" on:click|stopPropagation role="presentation">
            <SelectMenu value={task.priority} options={priorityOptions}
                onchange={(value) => { void persistTaskChanges({ priority: value }); }}
                buttonClass={`w-full px-1 md:px-2 py-1.5 rounded-lg text-xs font-bold border bg-white dark:bg-slate-900 flex items-center justify-between gap-1 ${getPriorityStyle(task.priority)}`} />
        </div>

        <div class="w-16 md:w-28 shrink-0" on:click|stopPropagation role="presentation">
            <SelectMenu value={task.status} options={statusOptions}
                onchange={(value) => { void persistTaskChanges({ status: value }); }}
                buttonClass={`w-full px-1 md:px-2 py-1.5 rounded-lg text-xs font-bold border bg-white dark:bg-slate-900 flex items-center justify-between gap-1 ${getStatusStyle(task.status)}`} />
        </div>

        <div class="flex-1 w-0 min-w-0 font-bold text-slate-800 text-sm flex items-center gap-2">
            {#if task.isTeamTask}
                <span class="shrink-0 rounded bg-cyan-100 px-1.5 py-0.5 text-[9px] font-black text-cyan-800 dark:bg-cyan-950/60 dark:text-cyan-200">{$_('teams.team_badge')}</span>
            {/if}
            <span class="truncate block">{task.title}</span>
            <span class="text-[10px] font-normal text-slate-400 font-mono bg-slate-100 px-1 rounded hidden md:inline shrink-0">
                {formatTimeOnly(task.date)}
            </span>
        </div>

        <div class="flex-1 min-w-0 border-l border-slate-200 pl-3 ml-1 hidden md:block">
            {#if task.note}
                <div class="text-xs text-slate-400 truncate font-mono">{getLatestNoteLine(task.note)}</div>
            {/if}
        </div>

        <div class="flex items-center gap-1 shrink-0 ml-1">
            {#if !task.isTeamTask}
            <button on:click|stopPropagation={() => openModal(task)}
                class="p-1.5 text-slate-300 hover:text-blue-600 hover:bg-blue-50 rounded"
                aria-label={$_('task_detail.edit')}>
                <i class="ph ph-pencil-simple text-lg"></i>
            </button>
            {/if}
            {#if canDeleteTask()}
                <button on:click|stopPropagation={deleteTask}
                    class="p-1.5 text-slate-300 hover:text-red-600 hover:bg-red-50 rounded"
                    aria-label={$_('common.delete')}>
                    <i class="ph ph-trash text-lg"></i>
                </button>
            {/if}
        </div>
    </div>

    {#if expanded}
        <div
            class="bg-slate-50 border-t border-slate-100 px-4 py-3 ml-0 md:ml-14 overflow-hidden"
            data-no-card-select="true"
            transition:slide={{ duration: expansionDuration() }}
        >
            <div class="space-y-2">
                {#each task.subtasks || [] as sub, idx}
                    <div class="flex items-start gap-2">
                        <label class="flex items-center gap-2 cursor-pointer select-none flex-1">
                            <input type="checkbox" checked={sub.status === 'done'} disabled={!canEditSubtask(sub)} on:change={() => toggleSubtask(sub)}
                                class="w-4 h-4 rounded border-slate-300 text-blue-600 focus:ring-blue-500">
                            <span class="text-sm text-slate-700 transition-all"
                                class:line-through={sub.status === 'done'}
                                class:text-slate-400={sub.status === 'done'}>
                                {sub.title}
                            </span>
                        </label>
                        {#if task.isTeamTask && sub.teamTask && !sub.assigned_to}
                            <button on:click={() => claimSubtask(sub)} class="rounded border border-emerald-200 px-2 py-1 text-[10px] font-bold text-emerald-700" aria-label={$_('teams.claim_subtask')}>{$_('teams.claim')}</button>
                        {/if}
                        {#if canEditSubtask(sub)}
                            <button on:click={() => removeSubtask(idx)} class="text-slate-300 hover:text-red-500" aria-label={$_('common.delete')}>
                                <i class="ph ph-x"></i>
                            </button>
                        {/if}
                    </div>
                {/each}
                <div class="flex items-center gap-2 mt-2 pt-2 border-t border-slate-200 border-dashed">
                    <i class="ph ph-plus text-slate-400 text-xs"></i>
                    <input type="text" placeholder={$_('task_modal.subtask_ph')} on:keydown={addInlineSubtask}
                        class="bg-transparent text-xs w-full focus:outline-none text-slate-600 placeholder-slate-400">
                </div>
            </div>
        </div>
    {/if}
</div>

<style>
    .task-card {
        transition: all 0.2s ease;
        border-left-width: 4px;
        border-left-color: transparent;
    }
    .task-card.active {
        border-left-color: #2563eb;
        background-color: #eff6ff;
        border-color: #bfdbfe;
        transform: scale(1.005);
        box-shadow: 0 4px 6px -1px rgba(0, 0, 0, 0.1);
    }
    .task-card.deleting {
        height: 0 !important;
        opacity: 0;
        transform: translateY(-6px) scale(0.98);
        margin-top: 0;
        margin-bottom: 0;
        border-top-width: 0;
        border-bottom-width: 0;
        pointer-events: none;
        transition:
            height 0.28s cubic-bezier(0.4, 0, 0.2, 1),
            opacity 0.18s ease,
            transform 0.22s ease,
            border-width 0.22s ease,
            margin 0.28s ease;
    }
</style>
