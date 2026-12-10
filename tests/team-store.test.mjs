import { beforeAll, beforeEach, expect, mock, test } from 'bun:test';
import { get } from 'svelte/store';

const operations = [];
const inviteeUser = { id: 'member-2', email: 'member@example.test', user_metadata: {} };
let currentUser = { id: 'leader-1', email: 'leader@example.test', user_metadata: { display_name: 'Leader' } };
let rows = [];
let teams = [];
let tasks = [];
let transfers = [];
let invites = [];
let deferTasks;
const subscriptions = new Set();

function query(table) {
    const filters = {};
    const builder = {
        select() { return this; },
        eq(key, value) { filters[key] = value; return this; },
        is(key, value) { filters[key] = value; return this; },
        order() { return this; },
        limit() { return this; },
        then(resolve, reject) {
            let data = [];
            if (table === 'workplan_team_members') {
                data = filters.user_id ? rows.filter(row => row.user_id === filters.user_id) : rows.filter(row => row.team_id === filters.team_id);
            } else if (table === 'workplan_team_tasks') {
                data = tasks.filter(task => (!filters.team_id || task.team_id === filters.team_id) &&
                    (!filters.assigned_to || task.assigned_to === filters.assigned_to) && task.deleted_at === null);
                if (deferTasks && filters.team_id === 'team-1') return deferTasks(data, resolve);
            }
            else if (table === 'workplan_team_transfers') data = transfers.filter(item => item.team_id === filters.team_id && item.state === filters.state);
            else if (table === 'workplan_team_invites') data = invites.filter(item => item.team_id === filters.team_id);
            return Promise.resolve({ data, error: null }).then(resolve, reject);
        }
    };
    return builder;
}

const client = {
    auth: {
        async getSession() { return { data: { session: currentUser ? { user: currentUser } : null }, error: null }; },
        async getUser() { return { data: { user: currentUser }, error: null }; },
        onAuthStateChange(callback) {
            subscriptions.add(callback);
            return { data: { subscription: { unsubscribe: () => subscriptions.delete(callback) } } };
        },
        async signInWithPassword({ email }) {
            currentUser = email === inviteeUser.email ? inviteeUser : { ...currentUser, email };
            for (const callback of subscriptions) callback('SIGNED_IN', { user: currentUser });
            return { data: { user: currentUser, session: { user: currentUser } }, error: null };
        },
        async signOut() { currentUser = null; return { data: {}, error: null }; },
        async signUp({ email, options }) {
            currentUser = { id: 'new-user', email, user_metadata: options.data };
            return { data: { user: currentUser, session: { user: currentUser } }, error: null };
        }
    },
    from: query,
    async rpc(name, args) {
        operations.push({ name, args });
        if (name === 'workplan_team_create') {
            const team = { id: 'team-1', name: args.p_name, created_at: '2026-01-01', updated_at: '2026-01-01' };
            teams = [team];
            rows = [{ team_id: team.id, user_id: currentUser.id, role: 'leader', display_name: args.p_display_name, team }];
            return { data: team.id, error: null };
        }
        if (name === 'workplan_team_invite_create') {
            const invite = { code: 'a'.repeat(48), expires_at: '2026-01-08T00:00:00Z' };
            invites = [{ id: 'invite-1', team_id: args.p_team_id, invited_email: args.p_invitee_email, invited_display_name: args.p_display_name }];
            return { data: [invite], error: null };
        }
        if (name === 'workplan_team_invite_redeem') return { data: 'team-1', error: null };
        return { data: null, error: null };
    }
};

mock.module('../src/lib/stores/tasks.js', () => ({
    readDatabaseConfig: () => ({ enabled: true, url: 'https://team-project.supabase.co', apiKey: 'public-test-key', service: 'supabase' })
}));
mock.module('@supabase/supabase-js', () => ({ createClient: () => client }));

const storage = new Map();
globalThis.localStorage = {
    getItem: key => storage.get(key) ?? null,
    setItem: (key, value) => storage.set(key, String(value)),
    removeItem: key => storage.delete(key)
};

let teamsStore;
let teamState;
beforeAll(async () => {
    ({ teamsStore, teamState } = await import('../src/lib/stores/teams.js'));
});

beforeEach(() => {
    operations.length = 0;
    deferTasks = null;
    currentUser = { id: 'leader-1', email: 'leader@example.test', user_metadata: { display_name: 'Leader' } };
    rows = [];
    teams = [];
    tasks = [];
    transfers = [];
    invites = [];
    storage.clear();
    teamState.set({ loading: false, initialized: false, error: '', user: null, teams: [], activeTeamId: '', members: [], tasks: [], transfers: [], invites: [] });
});

test('team auth session, leader creation and one-time email-bound invites use the expected RPCs', async () => {
    await teamsStore.initialize();
    await teamsStore.signIn('leader@example.test', 'synthetic-password');
    expect(get(teamState).user.id).toBe('leader-1');

    const id = await teamsStore.createTeam('Planning', 'Leader');
    expect(id).toBe('team-1');
    expect(get(teamState).teams[0]).toMatchObject({ id: 'team-1', name: 'Planning', role: 'leader' });
    const invite = await teamsStore.createInvite(id, 'Member', 'member@example.test');
    expect(invite.code).toBe('a'.repeat(48));
    expect(operations.map(item => item.name)).toEqual(['workplan_team_create', 'workplan_team_invite_create']);
    expect(operations[1].args).toMatchObject({ p_team_id: id, p_display_name: 'Member', p_invitee_email: 'member@example.test' });
});

test('invite redemption uses the signed-in member display name and never an Access Key', async () => {
    await teamsStore.initialize();
    await teamsStore.signIn(inviteeUser.email, 'synthetic-password');
    await teamsStore.redeemInvite('one-time-invite-code', 'Member');
    expect(operations.at(-1)).toEqual({
        name: 'workplan_team_invite_redeem',
        args: { p_code: 'one-time-invite-code', p_display_name: 'Member' }
    });
    expect(operations.at(-1).args).not.toHaveProperty('access_key');
});

test('switching teams clears old rows immediately and ignores out-of-order responses', async () => {
    await teamsStore.initialize();
    tasks = ['team-1', 'team-2'].map(team_id => ({ team_id, id: team_id + '-task', deleted_at: null, assigned_to: currentUser.id }));
    teamState.update(state => ({ ...state, teams: tasks.map(task => ({ id: task.team_id, role: 'member' })), activeTeamId: 'team-1', tasks: [tasks[0]] }));
    let resume;
    const started = new Promise(ready => {
        deferTasks = (data, resolve) => { resume = () => resolve({ data }); ready(); };
    });
    const slow = teamsStore.refreshActiveTeam();
    await started;
    const switching = teamsStore.setActiveTeam('team-2');
    expect(get(teamState).tasks).toEqual([]);
    await switching;
    resume();
    await slow;
    expect(get(teamState).tasks).toEqual([tasks[1]]);
    await teamsStore.refreshBoard();
    expect(get(teamState).boardTasks).toEqual(tasks);
    await teamsStore.signOut();
    expect(get(teamState).boardTasks).toEqual([]);
});
