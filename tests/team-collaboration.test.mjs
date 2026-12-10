import { expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';

const read = path => readFileSync(new URL(`../${path}`, import.meta.url), 'utf8');
const sql = read('docs/sql/team_collaboration.sql');
const teamStore = read('src/lib/stores/teams.js');
const aiStore = read('src/lib/stores/ai.js');
const aiChat = read('src/lib/components/AiChat.svelte');
const sidebar = read('src/lib/components/Sidebar.svelte');
const moreMenu = read('src/lib/components/MoreMenu.svelte');
const dashboard = read('src/lib/components/Dashboard.svelte');

test('team tables require Auth and RLS; public clients have no direct write grant', () => {
    for (const table of ['workplan_teams', 'workplan_team_members', 'workplan_team_invites', 'workplan_team_tasks', 'workplan_team_comments', 'workplan_team_transfers', 'workplan_team_activity']) {
        expect(sql).toContain(`alter table public.${table} enable row level security`);
        expect(sql).toContain(`alter table public.${table} force row level security`);
    }
    expect(sql).toContain('auth.uid()');
    expect(sql).toContain('to authenticated');
    expect(sql).toContain('from public, anon');
    expect(sql).not.toContain('grant insert, update, delete on public.workplan_team_tasks');
});

test('invites are single-use, expiring, hashed, and require an authenticated redeemer', () => {
    expect(sql).toContain("sha256(convert_to(v_code, 'UTF8'))");
    expect(sql).toContain('redeemed_at is null');
    expect(sql).toContain('revoked_at is null');
    expect(sql).toContain('expires_at > now()');
    expect(sql).toContain('if v_user_id is null or not public.workplan_is_verified_user() then raise exception');
    expect(sql).toContain('invite belongs to another email account');
    expect(sql).toContain('for update');
});

test('claims serialize and task updates use optimistic versions', () => {
    expect(sql).toContain('workplan_team_task_claim');
    expect(sql).toContain('for update');
    expect(sql).toContain("if v_task.assigned_to is not null then raise exception 'task already assigned'");
    expect(sql).toContain('v_task.version is distinct from p_expected_version');
    expect(sql).toContain('workplan_team_task_assign');
});

test('a transfer changes assignment only after the addressed member accepts', () => {
    const transfer = sql.slice(sql.indexOf('create or replace function public.workplan_team_transfer_respond'));
    expect(transfer).toContain('v_transfer.to_user is distinct from auth.uid()');
    expect(transfer).toContain("v_transfer.state <> 'pending'");
    expect(transfer).toContain('if p_accept then');
    expect(transfer).toContain('assigned_to = auth.uid()');
    expect(teamStore).toContain("rpc('workplan_team_transfer_respond'");
});

test('UI entry is opt-in and assigned team tasks are included in the personal board', () => {
    expect(sidebar).toContain('$settingsStore.enableTeams ?');
    expect(moreMenu).toContain('{#if $settingsStore.enableTeams}');
    expect(dashboard).toContain('task.assigned_to === $teamsStore.user.id');
    expect(dashboard).toContain('isTeamTask: true');
    expect(aiStore).toContain("settings.enableTeams === true ? [TEAM_ACTIONS_TOOL]");
    expect(aiStore).toContain("type: 'team_action_confirm'");
    expect(aiChat).toContain('handleTeamActionConfirm(msg, index)');
    expect(aiChat).toContain('disabled={applyingTeamActionIndex === index}');
});
