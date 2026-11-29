import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { expect, test } from "vitest";

const migrationUrl = new URL(
  "../../supabase/migrations/0001_init.sql",
  import.meta.url,
);

test("the Supabase migration protects all service tables with RLS", async () => {
  const sql = await readFile(fileURLToPath(migrationUrl), "utf8");
  for (const table of ["rooms", "pair_codes", "room_configs", "rate_limits"]) {
    expect(sql).toContain(`alter table public.${table} enable row level security`);
    expect(sql).toContain(`revoke all on public.${table} from anon, authenticated`);
  }
});

test("the migration exposes only encrypted read and service RPC functions", async () => {
  const sql = await readFile(fileURLToPath(migrationUrl), "utf8");
  expect(sql).toContain("grant execute on function public.get_room(uuid) to anon, authenticated");
  expect(sql).toContain("grant execute on function public.get_config(uuid) to anon, authenticated");
  expect(sql).toContain("to service_role");
  expect(sql).toContain("delete from public.pair_codes");
  expect(sql).toContain("where room_configs.revision < excluded.revision");
  expect(sql).not.toContain("SUPABASE_SERVICE_ROLE_KEY");
});
