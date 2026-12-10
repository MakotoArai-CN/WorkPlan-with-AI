import { writable, get } from 'svelte/store';
import { readDatabaseConfig } from './tasks.js';
import { assertPublicDatabaseKey } from '../utils/database-security.js';

const ACTIVE_TEAM_KEY = 'workplan_active_team_id';
const emptyTeam = () => ({ members: [], tasks: [], transfers: [], invites: [] });
let rosterRequest = 0;
let detailRequest = 0;
let boardRequest = 0;
let identityGeneration = 0;

const initialState = () => ({
    loading: false,
    initialized: false,
    error: '',
    user: null,
    server: '',
    teams: [],
    activeTeamId: typeof localStorage !== 'undefined' ? localStorage.getItem(ACTIVE_TEAM_KEY) || '' : '',
    boardTasks: [],
    ...emptyTeam()
});

function resetIdentity(user) {
    identityGeneration++;
    rosterRequest++;
    detailRequest++;
    boardRequest++;
    teamState.set({ ...initialState(), server: get(teamState).server, user, initialized: true });
    teamTaskSelection.set('');
}

const supabaseClients = new Map();
const supabaseClientPromises = new Map();
let activeSupabaseConfigKey = '';

async function getClient() {
    const config = readDatabaseConfig();
    const key = config.enabled ? `${config.service}|${config.url}|${config.apiKey}` : '';
    if (activeSupabaseConfigKey !== key) {
        activeSupabaseConfigKey = key;
        resetIdentity(null);
    }
    if (!config.enabled || !config.url || !config.apiKey) {
        throw new Error('请先在设置中配置并启用 Supabase 数据库');
    }
    if (config.service !== 'supabase') throw new Error('团队协作目前只支持 Supabase Auth 和 PostgreSQL RLS');
    assertPublicDatabaseKey(config);
    const endpoint = new URL(config.url);
    const server = endpoint.origin + endpoint.pathname.replace(/\/+$/, '');
    if (get(teamState).server !== server) teamState.update(state => ({ ...state, server }));
    if (supabaseClients.has(key)) return supabaseClients.get(key);
    if (supabaseClientPromises.has(key)) return supabaseClientPromises.get(key);
    const pending = (async () => {
        const { createClient } = await import('@supabase/supabase-js');
        const client = createClient(config.url, config.apiKey, {
            auth: {
                persistSession: true,
                autoRefreshToken: true,
                detectSessionInUrl: true,
                storageKey: `workplan-team-auth:${encodeURIComponent(new URL(config.url).origin + new URL(config.url).pathname)}`
            }
        });
        supabaseClients.set(key, client);
        client.auth.onAuthStateChange((_event, session) => {
            if (activeSupabaseConfigKey !== key) return;
            const user = session?.user || null;
            if (get(teamState).user?.id !== user?.id) resetIdentity(user);
            if (user) setTimeout(() => {
                if (activeSupabaseConfigKey === key && get(teamState).user?.id === user.id) void refreshTeams().catch(() => {});
            }, 0);
        });
        return client;
    })();
    supabaseClientPromises.set(key, pending);
    try {
        const client = await pending;
        supabaseClientPromises.delete(key);
        return client;
    } catch (error) {
        supabaseClientPromises.delete(key);
        throw error;
    }
}

export const teamState = writable(initialState());
export const teamTaskSelection = writable('');

export function requestTeamTaskSelection(taskId) {
    teamTaskSelection.set(String(taskId || ''));
}

function setError(error) {
    const message = String(error?.message || error || 'Team operation failed');
    teamState.update(state => ({ ...state, error: message, loading: false }));
    throw new Error(message);
}

async function run(operation) {
    teamState.update(state => ({ ...state, loading: true, error: '' }));
    try {
        const client = await getClient();
        const result = await operation(client);
        if (result?.error) throw result.error;
        teamState.update(state => ({ ...state, loading: false }));
        return result?.data;
    } catch (error) {
        return setError(error);
    }
}

async function refreshTeams() {
    const client = await getClient();
    const request = ++rosterRequest;
    const { data: authData, error: authError } = await client.auth.getUser();
    if (request !== rosterRequest || client !== supabaseClients.get(activeSupabaseConfigKey)) return;
    if (authError) throw authError;
    const user = authData.user || null;
    if (!user) {
        resetIdentity(null);
        return;
    }
    const { data, error } = await client
        .from('workplan_team_members')
        .select('team_id,user_id,role,display_name,joined_at,team:workplan_teams(id,name,created_at,updated_at)')
        .eq('user_id', user.id)
        .order('joined_at', { ascending: true });
    if (request !== rosterRequest) return;
    if (error) throw error;
    const teams = (data || []).filter(row => row.team).map(row => ({ ...row.team, role: row.role, displayName: row.display_name }));
    const previousId = get(teamState).activeTeamId;
    const activeTeamId = teams.some(team => team.id === previousId) ? previousId : (teams[0]?.id || '');
    if (typeof localStorage !== 'undefined') {
        if (activeTeamId) localStorage.setItem(ACTIVE_TEAM_KEY, activeTeamId);
        else localStorage.removeItem(ACTIVE_TEAM_KEY);
    }
    teamState.update(state => ({ ...state, ...(state.activeTeamId !== activeTeamId ? emptyTeam() : {}),
        user, teams, activeTeamId, initialized: true, loading: false }));
    await refreshActiveTeam();
}

async function refreshActiveTeam() {
    const request = ++detailRequest;
    const { activeTeamId, user } = get(teamState);
    const current = () => request === detailRequest && activeTeamId === get(teamState).activeTeamId && user?.id === get(teamState).user?.id;
    if (!activeTeamId || !user) {
        teamState.update(state => ({ ...state, members: [], tasks: [], transfers: [], invites: [] }));
        return;
    }
    const client = await getClient();
    const [membersResult, tasksResult, transfersResult] = await Promise.all([
        client.from('workplan_team_members').select('team_id,user_id,role,display_name,joined_at').eq('team_id', activeTeamId).order('joined_at'),
        client.from('workplan_team_tasks').select('*').eq('team_id', activeTeamId).is('deleted_at', null).order('created_at'),
        client.from('workplan_team_transfers').select('*').eq('team_id', activeTeamId).eq('state', 'pending').order('created_at', { ascending: false })
    ]);
    const error = membersResult.error || tasksResult.error || transfersResult.error;
    if (!current()) return;
    if (error) throw error;
    let invites = [];
    if (get(teamState).teams.find(team => team.id === activeTeamId)?.role === 'leader') {
        const result = await client.from('workplan_team_invites')
            .select('id,team_id,invited_email,invited_display_name,expires_at,redeemed_at,revoked_at,created_at')
            .eq('team_id', activeTeamId).order('created_at', { ascending: false });
        if (!current()) return;
        if (result.error) throw result.error;
        invites = result.data || [];
    }
    teamState.update(state => ({ ...state, members: membersResult.data || [], tasks: tasksResult.data || [], transfers: transfersResult.data || [], invites }));
}

async function refreshAfterCommit(refresh) {
    try { await refresh(); }
    catch (error) { teamState.update(state => ({ ...state, error: String(error?.message || error) })); }
}

export const teamsStore = {
    subscribe: teamState.subscribe,
    refreshActiveTeam,
    async refreshBoard() {
        const userId = get(teamState).user?.id;
        if (!userId) return;
        const request = ++boardRequest;
        const client = await getClient();
        const { data, error } = await client.from('workplan_team_tasks').select('*')
            .eq('assigned_to', userId).is('deleted_at', null).order('created_at');
        if (request !== boardRequest || userId !== get(teamState).user?.id) return;
        if (error) throw error;
        teamState.update(state => ({ ...state, boardTasks: data || [] }));
    },
    async initialize() {
        try {
            const client = await getClient();
            const generation = identityGeneration;
            const { data, error } = await client.auth.getSession();
            if (generation !== identityGeneration || client !== supabaseClients.get(activeSupabaseConfigKey)) return;
            if (error) throw error;
            const user = data.session?.user || null;
            if (!user || get(teamState).user?.id !== user.id) resetIdentity(user);
            if (data.session?.user) await refreshTeams();
        } catch (error) {
            teamState.update(state => ({ ...state, initialized: true, loading: false, error: String(error?.message || error) }));
        }
    },
    refresh: refreshTeams,
    async signUp(email, password, displayName) {
        return run(async client => {
            const result = await client.auth.signUp({ email: email.trim(), password, options: { data: { display_name: displayName.trim() } } });
            if (result.error) throw result.error;
            if (result.data.user && !result.data.session) {
                teamState.update(state => ({ ...state, user: null, loading: false }));
                return result;
            }
            await refreshTeams();
            return result;
        });
    },
    async signIn(email, password) {
        return run(async client => {
            const result = await client.auth.signInWithPassword({ email: email.trim(), password });
            if (result.error) throw result.error;
            await refreshTeams();
            return result;
        });
    },
    async signOut() {
        return run(async client => {
            const result = await client.auth.signOut();
            if (result.error) throw result.error;
            resetIdentity(null);
            return result;
        });
    },
    async createTeam(name, displayName) {
        const data = await run(client => client.rpc('workplan_team_create', { p_name: name, p_display_name: displayName }));
        await refreshAfterCommit(refreshTeams);
        return data;
    },
    async renameTeam(teamId, name) {
        const data = await run(client => client.rpc('workplan_team_rename', { p_team_id: teamId, p_name: name }));
        await refreshAfterCommit(refreshTeams);
        return data;
    },
    async deleteTeam(teamId) {
        const data = await run(client => client.rpc('workplan_team_delete', { p_team_id: teamId }));
        await refreshAfterCommit(refreshTeams);
        return data;
    },
    async leaveTeam(teamId) {
        const data = await run(client => client.rpc('workplan_team_leave', { p_team_id: teamId }));
        await refreshAfterCommit(refreshTeams);
        return data;
    },
    async removeMember(teamId, userId) {
        const data = await run(client => client.rpc('workplan_team_member_remove', { p_team_id: teamId, p_user_id: userId }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async transferLeadership(teamId, userId) {
        const data = await run(client => client.rpc('workplan_team_leadership_transfer', { p_team_id: teamId, p_user_id: userId }));
        await refreshAfterCommit(refreshTeams);
        return data;
    },
    async createInvite(teamId, displayName, inviteeEmail, validHours = 168) {
        const data = await run(client => client.rpc('workplan_team_invite_create', {
            p_team_id: teamId, p_display_name: displayName, p_invitee_email: inviteeEmail, p_valid_hours: validHours
        }));
        await refreshAfterCommit(refreshActiveTeam);
        return data?.[0] || null;
    },
    async shareTask(teamName, ownerDisplayName, inviteeDisplayName, inviteeEmail, task) {
        const data = await run(client => client.rpc('workplan_team_share_task', {
            p_team_name: teamName,
            p_owner_display_name: ownerDisplayName,
            p_invitee_display_name: inviteeDisplayName,
            p_invitee_email: inviteeEmail,
            p_task: task
        }));
        await refreshAfterCommit(refreshTeams);
        return data?.[0] || null;
    },
    async redeemInvite(code, displayName) {
        const teamId = await run(client => client.rpc('workplan_team_invite_redeem', { p_code: code.trim(), p_display_name: displayName.trim() }));
        await refreshAfterCommit(refreshTeams);
        return teamId;
    },
    async revokeInvite(inviteId) {
        const data = await run(client => client.rpc('workplan_team_invite_revoke', { p_invite_id: inviteId }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async setActiveTeam(teamId) {
        if (!get(teamState).teams.some(team => team.id === teamId)) throw new Error('Team unavailable');
        if (typeof localStorage !== 'undefined') localStorage.setItem(ACTIVE_TEAM_KEY, teamId);
        teamState.update(state => ({ ...state, ...(teamId !== state.activeTeamId ? emptyTeam() : {}), activeTeamId: teamId }));
        await refreshActiveTeam();
    },
    async createTask(teamId, task) {
        const data = await run(client => client.rpc('workplan_team_task_create', { p_team_id: teamId, p_task: task }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async updateTask(task) {
        const changes = { ...task.changes };
        const data = await run(client => client.rpc('workplan_team_task_update', {
            p_task_id: task.id,
            p_changes: changes,
            p_expected_version: task.version
        }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async deleteTask(task) {
        const data = await run(client => client.rpc('workplan_team_task_delete', { p_task_id: task.id, p_expected_version: task.version }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async claimTask(taskId) {
        const data = await run(client => client.rpc('workplan_team_task_claim', { p_task_id: taskId }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async assignTask(taskId, userId) {
        const data = await run(client => client.rpc('workplan_team_task_assign', { p_task_id: taskId, p_user_id: userId }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async requestTransfer(taskId, userId) {
        const data = await run(client => client.rpc('workplan_team_transfer_request', { p_task_id: taskId, p_to_user: userId }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async respondTransfer(transferId, accept) {
        const data = await run(client => client.rpc('workplan_team_transfer_respond', { p_transfer_id: transferId, p_accept: accept }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async cancelTransfer(transferId) {
        await run(client => client.rpc('workplan_team_transfer_cancel', { p_transfer_id: transferId }));
        await refreshAfterCommit(refreshActiveTeam);
    },
    async addComment(taskId, body) {
        const data = await run(client => client.rpc('workplan_team_comment_add', { p_task_id: taskId, p_body: body }));
        await refreshAfterCommit(refreshActiveTeam);
        return data;
    },
    async getTaskHistory(taskId) {
        return run(client => client.from('workplan_team_activity').select('*').eq('task_id', taskId).order('created_at', { ascending: false }));
    },
    async getTeamActivity(teamId, limit = 100) {
        return run(client => client.from('workplan_team_activity').select('*').eq('team_id', teamId).order('created_at', { ascending: false }).limit(limit));
    },
    async getTeamComments(teamId, limit = 100) {
        return run(client => client.from('workplan_team_comments').select('*').eq('team_id', teamId).order('created_at', { ascending: false }).limit(limit));
    },
    async getTaskComments(taskId) {
        return run(client => client.from('workplan_team_comments').select('*').eq('task_id', taskId).order('created_at'));
    }
};
