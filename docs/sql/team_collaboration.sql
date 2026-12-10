-- Team collaboration for Supabase. Run as the project database owner.
-- Team identity is Supabase Auth; legacy x-workplan-key headers never grant team access.

begin;

create table if not exists public.workplan_teams (
    id uuid primary key default gen_random_uuid(),
    name text not null check (length(btrim(name)) between 1 and 80),
    created_by uuid not null references auth.users(id) on delete restrict,
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now()
);

create table if not exists public.workplan_team_members (
    team_id uuid not null references public.workplan_teams(id) on delete cascade,
    user_id uuid not null references auth.users(id) on delete cascade,
    role text not null check (role in ('leader', 'member')),
    display_name text not null check (length(btrim(display_name)) between 1 and 80),
    joined_at timestamptz not null default now(),
    primary key (team_id, user_id)
);

create table if not exists public.workplan_team_invites (
    id uuid primary key default gen_random_uuid(),
    team_id uuid not null references public.workplan_teams(id) on delete cascade,
    code_hash bytea not null unique,
    invited_email text not null,
    invited_display_name text,
    created_by uuid not null references auth.users(id) on delete restrict,
    expires_at timestamptz not null,
    redeemed_at timestamptz,
    redeemed_by uuid references auth.users(id) on delete set null,
    revoked_at timestamptz,
    created_at timestamptz not null default now()
);

create table if not exists public.workplan_team_tasks (
    id uuid primary key default gen_random_uuid(),
    team_id uuid not null references public.workplan_teams(id) on delete cascade,
    parent_id uuid references public.workplan_team_tasks(id) on delete set null,
    title text not null check (length(btrim(title)) between 1 and 500),
    description text not null default '',
    status text not null default 'todo' check (status in ('todo', 'doing', 'done')),
    priority text not null default 'normal' check (priority in ('normal', 'urgent', 'critical')),
    task_date date,
    deadline timestamptz,
    assigned_to uuid references auth.users(id) on delete set null,
    created_by uuid not null references auth.users(id) on delete restrict,
    version bigint not null default 1,
    created_at timestamptz not null default now(),
    updated_at timestamptz not null default now(),
    deleted_at timestamptz
);
alter table public.workplan_team_tasks add column if not exists task_date date;
alter table public.workplan_team_tasks add column if not exists deadline timestamptz;
create index if not exists idx_workplan_team_tasks_team_updated
    on public.workplan_team_tasks(team_id, updated_at desc) where deleted_at is null;
create index if not exists idx_workplan_team_tasks_assignee
    on public.workplan_team_tasks(team_id, assigned_to) where deleted_at is null;

create table if not exists public.workplan_team_comments (
    id uuid primary key default gen_random_uuid(),
    team_id uuid not null references public.workplan_teams(id) on delete cascade,
    task_id uuid not null references public.workplan_team_tasks(id) on delete cascade,
    author_id uuid not null references auth.users(id) on delete restrict,
    body text not null check (length(btrim(body)) between 1 and 8000),
    created_at timestamptz not null default now()
);

create table if not exists public.workplan_team_transfers (
    id uuid primary key default gen_random_uuid(),
    team_id uuid not null references public.workplan_teams(id) on delete cascade,
    task_id uuid not null references public.workplan_team_tasks(id) on delete cascade,
    from_user uuid not null references auth.users(id) on delete restrict,
    to_user uuid not null references auth.users(id) on delete restrict,
    requested_by uuid not null references auth.users(id) on delete restrict,
    state text not null default 'pending' check (state in ('pending', 'accepted', 'rejected', 'cancelled')),
    created_at timestamptz not null default now(),
    resolved_at timestamptz
);

create unique index if not exists idx_workplan_team_transfer_pending
    on public.workplan_team_transfers(task_id) where state = 'pending';

create table if not exists public.workplan_team_activity (
    id bigint generated always as identity primary key,
    team_id uuid not null references public.workplan_teams(id) on delete cascade,
    task_id uuid references public.workplan_team_tasks(id) on delete set null,
    actor_id uuid not null references auth.users(id) on delete restrict,
    kind text not null,
    detail jsonb not null default '{}'::jsonb,
    created_at timestamptz not null default now()
);
create index if not exists idx_workplan_team_activity_team_time
    on public.workplan_team_activity(team_id, created_at desc);

create or replace function public.workplan_is_verified_user()
returns boolean
language sql stable security definer set search_path = pg_catalog, pg_temp
as $$
    select exists (
        select 1 from auth.users u
        where u.id = (select auth.uid()) and u.email_confirmed_at is not null
    );
$$;

create or replace function public.workplan_is_team_member(p_team_id uuid)
returns boolean
language sql stable security definer set search_path = pg_catalog, pg_temp
as $$
    select public.workplan_is_verified_user() and exists (
        select 1 from public.workplan_team_members m
        where m.team_id = p_team_id and m.user_id = (select auth.uid())
    );
$$;

create or replace function public.workplan_is_team_leader(p_team_id uuid)
returns boolean
language sql stable security definer set search_path = pg_catalog, pg_temp
as $$
    select public.workplan_is_verified_user() and exists (
        select 1 from public.workplan_team_members m
        where m.team_id = p_team_id and m.user_id = (select auth.uid()) and m.role = 'leader'
    );
$$;

alter table public.workplan_teams enable row level security;
alter table public.workplan_teams force row level security;
alter table public.workplan_team_members enable row level security;
alter table public.workplan_team_members force row level security;
alter table public.workplan_team_invites enable row level security;
alter table public.workplan_team_invites force row level security;
alter table public.workplan_team_tasks enable row level security;
alter table public.workplan_team_tasks force row level security;
alter table public.workplan_team_comments enable row level security;
alter table public.workplan_team_comments force row level security;
alter table public.workplan_team_transfers enable row level security;
alter table public.workplan_team_transfers force row level security;
alter table public.workplan_team_activity enable row level security;
alter table public.workplan_team_activity force row level security;

drop policy if exists workplan_team_read on public.workplan_teams;
create policy workplan_team_read on public.workplan_teams for select to authenticated
    using (public.workplan_is_team_member(id));
drop policy if exists workplan_team_member_read on public.workplan_team_members;
create policy workplan_team_member_read on public.workplan_team_members for select to authenticated
    using (public.workplan_is_team_member(team_id));
drop policy if exists workplan_team_invite_read on public.workplan_team_invites;
create policy workplan_team_invite_read on public.workplan_team_invites for select to authenticated
    using (public.workplan_is_team_leader(team_id));
drop policy if exists workplan_team_task_read on public.workplan_team_tasks;
create policy workplan_team_task_read on public.workplan_team_tasks for select to authenticated
    using (public.workplan_is_team_member(team_id));
drop policy if exists workplan_team_comment_read on public.workplan_team_comments;
create policy workplan_team_comment_read on public.workplan_team_comments for select to authenticated
    using (public.workplan_is_team_member(team_id));
drop policy if exists workplan_team_transfer_read on public.workplan_team_transfers;
create policy workplan_team_transfer_read on public.workplan_team_transfers for select to authenticated
    using (public.workplan_is_team_member(team_id));
drop policy if exists workplan_team_activity_read on public.workplan_team_activity;
create policy workplan_team_activity_read on public.workplan_team_activity for select to authenticated
    using (public.workplan_is_team_member(team_id));

revoke all on public.workplan_teams, public.workplan_team_members, public.workplan_team_invites,
    public.workplan_team_tasks, public.workplan_team_comments, public.workplan_team_transfers,
    public.workplan_team_activity from public, anon, authenticated;
grant select on public.workplan_teams, public.workplan_team_members, public.workplan_team_tasks,
    public.workplan_team_invites, public.workplan_team_comments, public.workplan_team_transfers,
    public.workplan_team_activity to authenticated;
revoke all on function public.workplan_is_verified_user() from public, anon;
grant execute on function public.workplan_is_verified_user() to authenticated;
revoke all on function public.workplan_is_team_member(uuid) from public, anon;
revoke all on function public.workplan_is_team_leader(uuid) from public, anon;
grant execute on function public.workplan_is_team_member(uuid) to authenticated;
grant execute on function public.workplan_is_team_leader(uuid) to authenticated;

create or replace function public.workplan_team_create(p_name text, p_display_name text)
returns uuid language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_team_id uuid; v_user_id uuid := auth.uid();
begin
    if v_user_id is null or not public.workplan_is_verified_user() then raise exception 'verified email account required'; end if;
    if length(btrim(p_name)) not between 1 and 80 then raise exception 'invalid team name'; end if;
    if length(btrim(p_display_name)) not between 1 and 80 then raise exception 'invalid display name'; end if;
    insert into public.workplan_teams(name, created_by) values (btrim(p_name), v_user_id) returning id into v_team_id;
    insert into public.workplan_team_members(team_id, user_id, role, display_name)
        values (v_team_id, v_user_id, 'leader', btrim(p_display_name));
    insert into public.workplan_team_activity(team_id, actor_id, kind, detail)
        values (v_team_id, v_user_id, 'team_created', jsonb_build_object('name', btrim(p_name)));
    return v_team_id;
end;
$$;

create or replace function public.workplan_team_rename(p_team_id uuid, p_name text)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
begin
    if not public.workplan_is_team_leader(p_team_id) then raise exception 'leader permission required'; end if;
    if length(btrim(p_name)) not between 1 and 80 then raise exception 'invalid team name'; end if;
    update public.workplan_teams set name = btrim(p_name), updated_at = now() where id = p_team_id;
    insert into public.workplan_team_activity(team_id, actor_id, kind, detail)
        values (p_team_id, auth.uid(), 'team_renamed', jsonb_build_object('name', btrim(p_name)));
end;
$$;

create or replace function public.workplan_team_delete(p_team_id uuid)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
begin
    if not public.workplan_is_team_leader(p_team_id) then raise exception 'leader permission required'; end if;
    delete from public.workplan_teams where id = p_team_id;
end;
$$;

create or replace function public.workplan_team_leave(p_team_id uuid)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
begin
    if not public.workplan_is_team_member(p_team_id) then raise exception 'team membership required'; end if;
    if public.workplan_is_team_leader(p_team_id) then raise exception 'leader must transfer leadership before leaving'; end if;
    update public.workplan_team_tasks set assigned_to = null, version = version + 1, updated_at = now()
        where team_id = p_team_id and assigned_to = auth.uid() and deleted_at is null;
    update public.workplan_team_transfers set state = 'cancelled', resolved_at = now()
        where team_id = p_team_id and state = 'pending' and (from_user = auth.uid() or to_user = auth.uid());
    insert into public.workplan_team_activity(team_id, actor_id, kind)
        values (p_team_id, auth.uid(), 'member_left');
    delete from public.workplan_team_members where team_id = p_team_id and user_id = auth.uid();
end;
$$;

create or replace function public.workplan_team_member_remove(p_team_id uuid, p_user_id uuid)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
begin
    if not public.workplan_is_team_leader(p_team_id) then raise exception 'leader permission required'; end if;
    if p_user_id = auth.uid() then raise exception 'leader cannot remove themselves'; end if;
    if not exists (select 1 from public.workplan_team_members where team_id = p_team_id and user_id = p_user_id and role = 'member') then
        raise exception 'member not found';
    end if;
    update public.workplan_team_tasks set assigned_to = null, version = version + 1, updated_at = now()
        where team_id = p_team_id and assigned_to = p_user_id and deleted_at is null;
    update public.workplan_team_transfers set state = 'cancelled', resolved_at = now()
        where team_id = p_team_id and state = 'pending' and (from_user = p_user_id or to_user = p_user_id);
    insert into public.workplan_team_activity(team_id, actor_id, kind, detail)
        values (p_team_id, auth.uid(), 'member_removed', jsonb_build_object('user_id', p_user_id));
    delete from public.workplan_team_members where team_id = p_team_id and user_id = p_user_id;
end;
$$;

create or replace function public.workplan_team_leadership_transfer(p_team_id uuid, p_user_id uuid)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_old_leader uuid := auth.uid();
begin
    perform 1 from public.workplan_teams where id = p_team_id for update;
    if not found or not public.workplan_is_team_leader(p_team_id) then raise exception 'leader permission required'; end if;
    if not exists (select 1 from public.workplan_team_members where team_id = p_team_id and user_id = p_user_id and role = 'member') then
        raise exception 'new leader must be an existing team member';
    end if;
    update public.workplan_team_members set role = 'member' where team_id = p_team_id and user_id = v_old_leader;
    update public.workplan_team_members set role = 'leader' where team_id = p_team_id and user_id = p_user_id;
    insert into public.workplan_team_activity(team_id, actor_id, kind, detail)
        values (p_team_id, v_old_leader, 'leadership_transferred', jsonb_build_object('new_leader', p_user_id));
end;
$$;

create or replace function public.workplan_team_invite_create(p_team_id uuid, p_display_name text, p_invitee_email text, p_valid_hours integer default 168)
returns table(code text, expires_at timestamptz)
language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_code text := replace(gen_random_uuid()::text || gen_random_uuid()::text, '-', ''); v_exp timestamptz;
begin
    if not public.workplan_is_team_leader(p_team_id) then raise exception 'leader permission required'; end if;
    if p_valid_hours < 1 or p_valid_hours > 720 then raise exception 'invalid invite lifetime'; end if;
    if nullif(btrim(p_display_name), '') is null then raise exception 'display name required'; end if;
    if nullif(btrim(p_invitee_email), '') is null or position('@' in p_invitee_email) < 2 then raise exception 'valid invitee email required'; end if;
    if lower(btrim(p_invitee_email)) = lower(coalesce(auth.jwt() ->> 'email', '')) then raise exception 'cannot invite the current account'; end if;
    v_exp := now() + make_interval(hours => p_valid_hours);
    insert into public.workplan_team_invites(team_id, code_hash, invited_email, invited_display_name, created_by, expires_at)
        values (p_team_id, sha256(convert_to(v_code, 'UTF8')), lower(btrim(p_invitee_email)), btrim(p_display_name), auth.uid(), v_exp);
    return query select v_code, v_exp;
end;
$$;

create or replace function public.workplan_team_invite_redeem(p_code text, p_display_name text)
returns uuid language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_invite public.workplan_team_invites%rowtype; v_user_id uuid := auth.uid();
begin
    if v_user_id is null or not public.workplan_is_verified_user() then raise exception 'verified email account required'; end if;
    if length(coalesce(p_code, '')) < 32 or length(btrim(p_display_name)) not between 1 and 80 then raise exception 'invalid invite'; end if;
    select * into v_invite from public.workplan_team_invites
        where code_hash = sha256(convert_to(p_code, 'UTF8')) and redeemed_at is null and revoked_at is null and expires_at > now()
        for update;
    if not found then raise exception 'invite is invalid, expired, or already used'; end if;
    if lower(coalesce(auth.jwt() ->> 'email', '')) <> v_invite.invited_email then raise exception 'invite belongs to another email account'; end if;
    insert into public.workplan_team_members(team_id, user_id, role, display_name)
        values (v_invite.team_id, v_user_id, 'member', btrim(p_display_name))
        on conflict (team_id, user_id) do nothing;
    if not found then raise exception 'already a team member'; end if;
    update public.workplan_team_invites set redeemed_at = now(), redeemed_by = v_user_id where id = v_invite.id;
    insert into public.workplan_team_activity(team_id, actor_id, kind, detail)
        values (v_invite.team_id, v_user_id, 'member_joined', jsonb_build_object('display_name', btrim(p_display_name)));
    return v_invite.team_id;
end;
$$;

create or replace function public.workplan_team_invite_revoke(p_invite_id uuid)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_team_id uuid;
begin
    select team_id into v_team_id from public.workplan_team_invites where id = p_invite_id;
    if v_team_id is null or not public.workplan_is_team_leader(v_team_id) then raise exception 'leader permission required'; end if;
    update public.workplan_team_invites set revoked_at = now() where id = p_invite_id and redeemed_at is null;
end;
$$;

create or replace function public.workplan_team_invite_list(p_team_id uuid)
returns table(id uuid, invited_email text, invited_display_name text, expires_at timestamptz, redeemed_at timestamptz, revoked_at timestamptz, created_at timestamptz)
language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
begin
    if not public.workplan_is_team_leader(p_team_id) then raise exception 'leader permission required'; end if;
    return query select i.id, i.invited_email, i.invited_display_name, i.expires_at, i.redeemed_at, i.revoked_at, i.created_at
        from public.workplan_team_invites i where i.team_id = p_team_id order by i.created_at desc;
end;
$$;

create or replace function public.workplan_team_task_create(p_team_id uuid, p_task jsonb)
returns uuid language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_id uuid; v_parent uuid;
begin
    if not public.workplan_is_team_member(p_team_id) then raise exception 'team membership required'; end if;
    v_parent := nullif(p_task->>'parent_id', '')::uuid;
    if v_parent is not null and not exists (select 1 from public.workplan_team_tasks where id = v_parent and team_id = p_team_id and deleted_at is null) then
        raise exception 'parent task not found';
    end if;
    insert into public.workplan_team_tasks(team_id, parent_id, title, description, status, priority, task_date, deadline, created_by)
        values (p_team_id, v_parent, btrim(p_task->>'title'), coalesce(p_task->>'description', ''),
            coalesce(p_task->>'status', 'todo'), coalesce(p_task->>'priority', 'normal'),
            nullif(left(coalesce(p_task->>'date', p_task->>'task_date', ''), 10), '')::date,
            nullif(p_task->>'deadline', '')::timestamptz, auth.uid()) returning id into v_id;
    insert into public.workplan_team_activity(team_id, task_id, actor_id, kind, detail)
        values (p_team_id, v_id, auth.uid(), 'task_created', jsonb_build_object('title', btrim(p_task->>'title')));
    return v_id;
end;
$$;

create or replace function public.workplan_team_share_task(p_team_name text, p_owner_display_name text, p_invitee_display_name text, p_invitee_email text, p_task jsonb)
returns table(team_id uuid, task_id uuid, invite_code text, expires_at timestamptz)
language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_team uuid; v_task uuid; v_invite record; v_child jsonb;
begin
    if lower(btrim(p_invitee_email)) = lower(coalesce(auth.jwt() ->> 'email', '')) then
        raise exception 'cannot invite the current account';
    end if;
    v_team := public.workplan_team_create(p_team_name, p_owner_display_name);
    v_task := public.workplan_team_task_create(v_team, p_task);
    for v_child in select value from jsonb_array_elements(coalesce(p_task->'subtasks', '[]'::jsonb))
    loop
        perform public.workplan_team_task_create(v_team, jsonb_build_object(
            'parent_id', v_task,
            'title', v_child->>'title',
            'description', coalesce(v_child->>'description', ''),
            'status', case when v_child->>'status' = 'done' then 'done' else 'todo' end,
            'priority', coalesce(p_task->>'priority', 'normal'),
            'date', p_task->>'date',
            'deadline', p_task->>'deadline'
        ));
    end loop;
    select * into v_invite from public.workplan_team_invite_create(v_team, p_invitee_display_name, p_invitee_email, 168);
    return query select v_team, v_task, v_invite.code, v_invite.expires_at;
end;
$$;

create or replace function public.workplan_team_task_update(p_task_id uuid, p_changes jsonb, p_expected_version bigint)
returns bigint language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_task public.workplan_team_tasks%rowtype; v_version bigint;
begin
    select * into v_task from public.workplan_team_tasks where id = p_task_id and deleted_at is null for update;
    if not found or not public.workplan_is_team_member(v_task.team_id) then raise exception 'task not found'; end if;
    if v_task.version is distinct from p_expected_version then raise exception 'task changed; reload before editing'; end if;
    if not public.workplan_is_team_leader(v_task.team_id) and v_task.created_by <> auth.uid() and v_task.assigned_to is distinct from auth.uid() then
        raise exception 'task edit permission required';
    end if;
    update public.workplan_team_tasks set
        title = coalesce(nullif(btrim(p_changes->>'title'), ''), title),
        description = coalesce(p_changes->>'description', description),
        status = coalesce(p_changes->>'status', status),
        priority = coalesce(p_changes->>'priority', priority),
        task_date = case when p_changes ? 'date' or p_changes ? 'task_date'
            then nullif(left(coalesce(p_changes->>'date', p_changes->>'task_date', ''), 10), '')::date else task_date end,
        deadline = case when p_changes ? 'deadline'
            then nullif(p_changes->>'deadline', '')::timestamptz else deadline end,
        version = version + 1, updated_at = now()
    where id = p_task_id returning version into v_version;
    insert into public.workplan_team_activity(team_id, task_id, actor_id, kind, detail)
        values (v_task.team_id, p_task_id, auth.uid(), 'task_updated', p_changes);
    return v_version;
end;
$$;

create or replace function public.workplan_team_task_delete(p_task_id uuid, p_expected_version bigint)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_task public.workplan_team_tasks%rowtype;
begin
    select * into v_task from public.workplan_team_tasks where id = p_task_id and deleted_at is null for update;
    if not found or not public.workplan_is_team_member(v_task.team_id) then raise exception 'task not found'; end if;
    if v_task.version is distinct from p_expected_version then raise exception 'task changed; reload before deleting'; end if;
    if not public.workplan_is_team_leader(v_task.team_id) and v_task.created_by <> auth.uid() then raise exception 'task delete permission required'; end if;
    with recursive descendants(id) as (
        select p_task_id
        union all
        select child.id from public.workplan_team_tasks child
        join descendants parent on child.parent_id = parent.id
        where child.team_id = v_task.team_id and child.deleted_at is null
    )
    update public.workplan_team_tasks set deleted_at = now(), updated_at = now(), version = version + 1
        where id in (select id from descendants) and team_id = v_task.team_id and deleted_at is null;
    update public.workplan_team_transfers set state = 'cancelled', resolved_at = now()
        where team_id = v_task.team_id and state = 'pending' and task_id in (
            with recursive descendants(id) as (
                select p_task_id
                union all
                select child.id from public.workplan_team_tasks child
                join descendants parent on child.parent_id = parent.id
                where child.team_id = v_task.team_id
            ) select id from descendants
        );
    insert into public.workplan_team_activity(team_id, task_id, actor_id, kind)
        values (v_task.team_id, p_task_id, auth.uid(), 'task_deleted');
end;
$$;

create or replace function public.workplan_team_task_claim(p_task_id uuid)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_task public.workplan_team_tasks%rowtype;
begin
    select * into v_task from public.workplan_team_tasks where id = p_task_id and deleted_at is null for update;
    if not found or not public.workplan_is_team_member(v_task.team_id) then raise exception 'task not found'; end if;
    if v_task.assigned_to is not null then raise exception 'task already assigned'; end if;
    update public.workplan_team_tasks set assigned_to = auth.uid(), version = version + 1, updated_at = now() where id = p_task_id;
    insert into public.workplan_team_activity(team_id, task_id, actor_id, kind)
        values (v_task.team_id, p_task_id, auth.uid(), 'task_claimed');
end;
$$;

create or replace function public.workplan_team_task_assign(p_task_id uuid, p_user_id uuid)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_task public.workplan_team_tasks%rowtype;
begin
    select * into v_task from public.workplan_team_tasks where id = p_task_id and deleted_at is null for update;
    if not found or not public.workplan_is_team_leader(v_task.team_id) then raise exception 'leader permission required'; end if;
    if p_user_id is not null and not exists (select 1 from public.workplan_team_members where team_id = v_task.team_id and user_id = p_user_id) then
        raise exception 'assignee is not a team member';
    end if;
    update public.workplan_team_transfers set state = 'cancelled', resolved_at = now()
        where team_id = v_task.team_id and task_id = p_task_id and state = 'pending';
    update public.workplan_team_tasks set assigned_to = p_user_id, version = version + 1, updated_at = now() where id = p_task_id;
    insert into public.workplan_team_activity(team_id, task_id, actor_id, kind, detail)
        values (v_task.team_id, p_task_id, auth.uid(), 'task_assigned', jsonb_build_object('user_id', p_user_id));
end;
$$;

create or replace function public.workplan_team_transfer_request(p_task_id uuid, p_to_user uuid)
returns uuid language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_task public.workplan_team_tasks%rowtype; v_id uuid;
begin
    select * into v_task from public.workplan_team_tasks where id = p_task_id and deleted_at is null for update;
    if not found or not public.workplan_is_team_member(v_task.team_id) then raise exception 'task not found'; end if;
    if v_task.assigned_to is distinct from auth.uid() then raise exception 'only the current assignee can request transfer'; end if;
    if p_to_user = auth.uid() or not exists (select 1 from public.workplan_team_members where team_id = v_task.team_id and user_id = p_to_user) then
        raise exception 'recipient must be another team member';
    end if;
    insert into public.workplan_team_transfers(team_id, task_id, from_user, to_user, requested_by)
        values (v_task.team_id, p_task_id, auth.uid(), p_to_user, auth.uid()) returning id into v_id;
    insert into public.workplan_team_activity(team_id, task_id, actor_id, kind, detail)
        values (v_task.team_id, p_task_id, auth.uid(), 'transfer_requested', jsonb_build_object('to_user', p_to_user));
    return v_id;
end;
$$;

create or replace function public.workplan_team_transfer_respond(p_transfer_id uuid, p_accept boolean)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_transfer public.workplan_team_transfers%rowtype;
begin
    select * into v_transfer from public.workplan_team_transfers where id = p_transfer_id for update;
    if not found or not public.workplan_is_team_member(v_transfer.team_id) or v_transfer.to_user is distinct from auth.uid() or v_transfer.state <> 'pending' or p_accept is null then raise exception 'pending transfer for this user not found'; end if;
    update public.workplan_team_transfers set state = case when p_accept then 'accepted' else 'rejected' end, resolved_at = now() where id = p_transfer_id;
    if p_accept then
        update public.workplan_team_tasks set assigned_to = auth.uid(), version = version + 1, updated_at = now()
            where id = v_transfer.task_id and team_id = v_transfer.team_id and assigned_to = v_transfer.from_user and deleted_at is null;
        if not found then raise exception 'task assignment changed before transfer acceptance'; end if;
    end if;
    insert into public.workplan_team_activity(team_id, task_id, actor_id, kind, detail)
        values (v_transfer.team_id, v_transfer.task_id, auth.uid(), case when p_accept then 'transfer_accepted' else 'transfer_rejected' end, '{}'::jsonb);
end;
$$;

create or replace function public.workplan_team_transfer_cancel(p_transfer_id uuid)
returns void language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare cancelled public.workplan_team_transfers%rowtype;
begin
    update public.workplan_team_transfers set state = 'cancelled', resolved_at = now()
        where id = p_transfer_id and requested_by = auth.uid() and state = 'pending'
            and public.workplan_is_team_member(team_id)
        returning * into cancelled;
    if not found then raise exception 'pending transfer not found'; end if;
    insert into public.workplan_team_activity(team_id, task_id, actor_id, kind)
        values (cancelled.team_id, cancelled.task_id, auth.uid(), 'transfer_cancelled');
end;
$$;

create or replace function public.workplan_team_comment_add(p_task_id uuid, p_body text)
returns uuid language plpgsql security definer set search_path = pg_catalog, pg_temp
as $$
declare v_team_id uuid; v_id uuid;
begin
    select team_id into v_team_id from public.workplan_team_tasks where id = p_task_id and deleted_at is null;
    if v_team_id is null or not public.workplan_is_team_member(v_team_id) then raise exception 'task not found'; end if;
    if length(btrim(p_body)) not between 1 and 8000 then raise exception 'invalid comment'; end if;
    insert into public.workplan_team_comments(team_id, task_id, author_id, body)
        values (v_team_id, p_task_id, auth.uid(), btrim(p_body)) returning id into v_id;
    insert into public.workplan_team_activity(team_id, task_id, actor_id, kind, detail)
        values (v_team_id, p_task_id, auth.uid(), 'comment_added', jsonb_build_object('comment_id', v_id));
    return v_id;
end;
$$;

do $$
declare signature regprocedure;
begin
    foreach signature in array array[
        'public.workplan_team_create(text,text)',
        'public.workplan_team_rename(uuid,text)',
        'public.workplan_team_delete(uuid)',
        'public.workplan_team_leave(uuid)',
        'public.workplan_team_member_remove(uuid,uuid)',
        'public.workplan_team_leadership_transfer(uuid,uuid)',
        'public.workplan_team_invite_create(uuid,text,text,integer)',
        'public.workplan_team_invite_redeem(text,text)',
        'public.workplan_team_invite_revoke(uuid)',
        'public.workplan_team_invite_list(uuid)',
        'public.workplan_team_task_create(uuid,jsonb)',
        'public.workplan_team_share_task(text,text,text,text,jsonb)',
        'public.workplan_team_task_update(uuid,jsonb,bigint)',
        'public.workplan_team_task_delete(uuid,bigint)',
        'public.workplan_team_task_claim(uuid)',
        'public.workplan_team_task_assign(uuid,uuid)',
        'public.workplan_team_transfer_request(uuid,uuid)',
        'public.workplan_team_transfer_respond(uuid,boolean)',
        'public.workplan_team_transfer_cancel(uuid)',
        'public.workplan_team_comment_add(uuid,text)'
    ]::regprocedure[]
    loop
        execute format('revoke all on function %s from public, anon', signature);
        execute format('grant execute on function %s to authenticated', signature);
    end loop;
end;
$$;

notify pgrst, 'reload schema';
commit;
