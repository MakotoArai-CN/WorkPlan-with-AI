# Team collaboration setup

Team collaboration requires Supabase Auth and a PostgreSQL project with Row Level Security. Existing WorkPlan Access Keys continue to identify personal sync space only; they are not team identities and do not grant team access.

1. Configure a Supabase project in WorkPlan's database settings with a public/anon key. Never enter a `service_role` key in the client.
2. In Supabase Auth, enable email/password accounts and require email confirmation. Configure the Auth site's allowed redirect URLs for the WorkPlan clients you distribute.
3. As the database owner, run `docs/sql/team_collaboration.sql` in the project's SQL editor. The migration creates team tables, enables and forces RLS, and grants authenticated users read access only to their teams. Mutations go through permission-checked transaction RPCs.
4. Enable Team Collaboration under Settings → Tasks & collaboration. Each member signs in with their own verified email account; the team leader shares a one-time invitation code. Codes are stored as SHA-256 digests, expire after seven days by default, and can be revoked before redemption.

The existing individual-task cloud-sync adapter and custom non-Supabase PostgREST configurations do not implement team membership. Team task changes require an online Supabase Auth session; the personal board remains local-first and personal tasks remain in their existing store. Team reads refresh while the board is visible, and server version checks reject stale writes rather than overwriting concurrent work.

Task descriptions, comments, and progress metadata are currently stored as ordinary PostgreSQL values, not end-to-end encrypted. Do not put secrets or password-vault content in shared tasks or comments. AI team tools are exposed only when Team Collaboration and AI chat tools are enabled; proposals require explicit confirmation and the same server permission checks as the UI. Transfer acceptance always requires the recipient's action.

Before enabling this on a production Supabase project, test the migration and RLS using separate verified accounts, including unauthorized reads/writes, invite replay/expiry/revocation, concurrent claims, stale task versions, member removal, and transfer acceptance/rejection.

For a local SQL workflow check, install `@electric-sql/pglite@0.6.3` in a temporary directory, set `WORKPLAN_TEST_DEPS` to that directory, then run `node tests/integration/team-database.mjs` from the repository root. It runs the migration twice in memory and switches between database roles and synthetic identities. It does not use any configured server, issue real JWTs, send confirmation emails, or exercise concurrent PostgreSQL connections.
