import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
import { randomUUID } from 'node:crypto';

const requireEngine = createRequire(resolve(process.env.WORKPLAN_TEST_DEPS || '.', 'package.json'));
const { PGlite } = requireEngine('@electric-sql/pglite');
const database = new PGlite();
const migration = await readFile(new URL('../../docs/sql/team_collaboration.sql', import.meta.url), 'utf8');
const leader = randomUUID(), member = randomUUID(), outsider = randomUUID();

async function rows(sql, parameters = []) {
    return (await database.query(sql, parameters)).rows;
}

async function signIn(id) {
    await rows("select set_config('request.jwt.claims', $1, false)", [JSON.stringify({ sub: id, email: id + '@example.test' })]);
}

try {
    await database.exec(`
        create role anon;
        create role authenticated;
        alter default privileges in schema public grant all on tables to authenticated;
        create schema auth;
        create table auth.users(id uuid primary key, email_confirmed_at timestamptz);
        create function auth.jwt() returns jsonb language sql stable as
            $$ select current_setting('request.jwt.claims', true)::jsonb $$;
        create function auth.uid() returns uuid language sql stable as
            $$ select (auth.jwt()->>'sub')::uuid $$;
    `);
    for (const id of [leader, member, outsider]) await rows('insert into auth.users values ($1, now())', [id]);
    await database.exec(migration);
    await database.exec(migration);
    await database.exec('set role authenticated');
    await signIn(leader);
    const [share] = await rows('select * from workplan_team_share_task($1,$2,$3,$4,$5)', [
        'Planning', 'Lead', 'Peer', member + '@example.test', JSON.stringify({ title: 'Review', subtasks: [{ title: 'Draft' }] })
    ]);
    const [child] = await rows('select * from workplan_team_tasks where parent_id=$1', [share.task_id]);
    assert.equal(child.title, 'Draft');
    assert.equal((await rows("select has_table_privilege(current_user, 'workplan_team_tasks', 'truncate') as allowed"))[0].allowed, false);
    await rows('select workplan_team_rename($1,$2)', [share.team_id, 'Review team']);
    await signIn(outsider);
    assert.equal((await rows('select * from workplan_team_tasks')).length, 0);
    await assert.rejects(rows('select workplan_team_invite_redeem($1,$2)', [share.invite_code, 'Peer']), /another email/);
    await signIn(member);
    await rows('select workplan_team_invite_redeem($1,$2)', [share.invite_code, 'Chosen display name']);
    await assert.rejects(rows('select workplan_team_invite_redeem($1,$2)', [share.invite_code, 'Peer']), /already used/);
    await assert.rejects(rows('select workplan_team_task_assign($1,$2)', [child.id, member]), /leader permission/);
    await rows('select workplan_team_task_claim($1)', [child.id]);
    await assert.rejects(rows('select workplan_team_task_claim($1)', [child.id]), /already assigned/);
    await assert.rejects(rows("select workplan_team_task_update($1,'{}',null)", [child.id]), /task changed/);
    await rows('select workplan_team_comment_add($1,$2)', [child.id, 'Draft ready']);
    const transfer = () => rows('select workplan_team_transfer_request($1,$2) as id', [child.id, leader]);
    const [cancelled] = await transfer();
    await assert.rejects(transfer(), /unique/);
    await rows('select workplan_team_transfer_cancel($1)', [cancelled.id]);
    await signIn(leader);
    await assert.rejects(rows('select workplan_team_transfer_respond($1,true)', [cancelled.id]), /pending transfer/);
    await signIn(member);
    const [declined] = await transfer();
    await signIn(leader);
    await rows('select workplan_team_transfer_respond($1,false)', [declined.id]);
    await signIn(member);
    const [request] = await rows('select workplan_team_transfer_request($1,$2) as id', [child.id, leader]);
    await assert.rejects(rows('select workplan_team_transfer_respond($1,true)', [request.id]), /pending transfer/);
    assert.equal((await rows('select assigned_to from workplan_team_tasks where id=$1', [child.id]))[0].assigned_to, member);
    await signIn(leader);
    await rows('select workplan_team_transfer_respond($1,true)', [request.id]);
    assert.equal((await rows('select assigned_to from workplan_team_tasks where id=$1', [child.id]))[0].assigned_to, leader);
    assert.equal((await rows('select body from workplan_team_comments'))[0].body, 'Draft ready');
    const [revoked] = await rows('select * from workplan_team_invite_create($1,$2,$3)', [share.team_id, 'Guest', outsider + '@example.test']);
    await rows('select workplan_team_invite_revoke(id) from workplan_team_invites where team_id=$1 and redeemed_at is null', [share.team_id]);
    await signIn(outsider);
    await assert.rejects(rows('select workplan_team_invite_redeem($1,$2)', [revoked.code, 'Guest']), /invalid, expired/);
    await signIn(leader);
    await rows('select workplan_team_member_remove($1,$2)', [share.team_id, member]);
    await signIn(member);
    assert.equal((await rows('select * from workplan_team_activity')).length, 0);
    await database.exec('set role anon');
    await assert.rejects(rows('select * from workplan_teams'), /permission denied/);
    console.log('Isolated PostgreSQL team workflow passed');
} finally {
    await database.close();
}
