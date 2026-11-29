begin;

create extension if not exists pgcrypto with schema extensions;
create extension if not exists pg_cron;

create table public.rooms (
  id uuid primary key default gen_random_uuid(),
  salt bytea not null check (octet_length(salt) = 16),
  host_pubkey text not null check (length(host_pubkey) = 44),
  verifier bytea not null check (octet_length(verifier) = 32),
  created_at timestamptz not null default now(),
  last_seen_at timestamptz not null default now()
);

create table public.pair_codes (
  code_hash text primary key check (code_hash ~ '^[0-9a-f]{64}$'),
  room_id uuid not null references public.rooms(id) on delete cascade,
  salt_code bytea not null check (octet_length(salt_code) = 16),
  payload bytea not null check (octet_length(payload) between 1 and 8192),
  attempts integer not null default 0 check (attempts between 0 and 20),
  expires_at timestamptz not null
);

create index pair_codes_room_id_idx on public.pair_codes(room_id);
create index pair_codes_expires_at_idx on public.pair_codes(expires_at);

create table public.room_configs (
  room_id uuid primary key references public.rooms(id) on delete cascade,
  revision bigint not null check (revision >= 0),
  nonce bytea not null check (octet_length(nonce) = 24),
  ciphertext bytea not null check (
    octet_length(ciphertext) between 16 and 1048576
  ),
  updated_at timestamptz not null default now()
);

create table public.rate_limits (
  key text primary key check (length(key) between 1 and 256),
  window_start timestamptz not null,
  count integer not null check (count >= 0)
);

alter table public.rooms enable row level security;
alter table public.pair_codes enable row level security;
alter table public.room_configs enable row level security;
alter table public.rate_limits enable row level security;

revoke all on public.rooms from anon, authenticated;
revoke all on public.pair_codes from anon, authenticated;
revoke all on public.room_configs from anon, authenticated;
revoke all on public.rate_limits from anon, authenticated;

create or replace function public.get_room(p_room_id uuid)
returns table (
  id uuid,
  salt bytea,
  host_pubkey text,
  verifier bytea
)
language sql
stable
security definer
set search_path = public, extensions
as $$
  select r.id, r.salt, r.host_pubkey, r.verifier
  from public.rooms as r
  where r.id = p_room_id;
$$;

create or replace function public.get_config(p_room_id uuid)
returns table (
  room_id uuid,
  revision bigint,
  nonce bytea,
  ciphertext bytea,
  updated_at timestamptz
)
language sql
stable
security definer
set search_path = public, extensions
as $$
  select c.room_id, c.revision, c.nonce, c.ciphertext, c.updated_at
  from public.room_configs as c
  where c.room_id = p_room_id;
$$;

create or replace function public.consume_rate_limit(
  p_key text,
  p_window_seconds integer,
  p_maximum integer
)
returns boolean
language plpgsql
security definer
set search_path = public, extensions
as $$
declare
  allowed boolean;
begin
  if p_window_seconds < 1 or p_maximum < 1 then
    raise exception 'invalid rate limit';
  end if;

  insert into public.rate_limits as r (key, window_start, count)
  values (p_key, now(), 1)
  on conflict (key) do update
  set
    window_start = case
      when r.window_start <= now() - make_interval(secs => p_window_seconds)
        then now()
      else r.window_start
    end,
    count = case
      when r.window_start <= now() - make_interval(secs => p_window_seconds)
        then 1
      else r.count + 1
    end
  returning count <= p_maximum into allowed;

  return allowed;
end;
$$;

create or replace function public.consume_pair_code(p_code_hash text)
returns table (salt_code bytea, payload bytea)
language sql
security definer
set search_path = public, extensions
as $$
  with consumed as (
    delete from public.pair_codes
    where code_hash = p_code_hash
      and expires_at > now()
      and attempts < 20
    returning pair_codes.salt_code, pair_codes.payload, pair_codes.room_id
  )
  select consumed.salt_code, consumed.payload
  from consumed;
$$;

create or replace function public.store_room_config(
  p_room_id uuid,
  p_revision bigint,
  p_nonce_base64 text,
  p_ciphertext_base64 text
)
returns boolean
language plpgsql
security definer
set search_path = public, extensions
as $$
declare
  stored boolean;
  decoded_nonce bytea := decode(p_nonce_base64, 'base64');
  decoded_ciphertext bytea := decode(p_ciphertext_base64, 'base64');
begin
  if octet_length(decoded_nonce) <> 24
    or octet_length(decoded_ciphertext) between 0 and 15
    or octet_length(decoded_ciphertext) > 1048576
  then
    return false;
  end if;

  insert into public.room_configs (
    room_id,
    revision,
    nonce,
    ciphertext,
    updated_at
  )
  values (
    p_room_id,
    p_revision,
    decoded_nonce,
    decoded_ciphertext,
    now()
  )
  on conflict (room_id) do update
  set
    revision = excluded.revision,
    nonce = excluded.nonce,
    ciphertext = excluded.ciphertext,
    updated_at = excluded.updated_at
  where room_configs.revision < excluded.revision
  returning true into stored;

  if coalesce(stored, false) then
    update public.rooms
    set last_seen_at = now()
    where id = p_room_id;
  end if;

  return coalesce(stored, false);
end;
$$;

create or replace function public.touch_room_after_pair()
returns trigger
language plpgsql
security definer
set search_path = public, extensions
as $$
begin
  update public.rooms
  set last_seen_at = now()
  where id = new.room_id;
  return new;
end;
$$;

drop trigger if exists pair_code_touches_room on public.pair_codes;
create trigger pair_code_touches_room
after insert on public.pair_codes
for each row
execute function public.touch_room_after_pair();

create or replace function public.wsd_cleanup()
returns void
language plpgsql
security definer
set search_path = public, extensions
as $$
begin
  delete from public.pair_codes where expires_at <= now();
  delete from public.rate_limits where window_start < now() - interval '1 day';
  delete from public.rooms where last_seen_at < now() - interval '90 days';
end;
$$;

revoke all on function public.get_room(uuid) from public, anon, authenticated;
revoke all on function public.get_config(uuid) from public, anon, authenticated;
revoke all on function public.consume_rate_limit(text, integer, integer) from public, anon, authenticated;
revoke all on function public.consume_pair_code(text) from public, anon, authenticated;
revoke all on function public.store_room_config(uuid, bigint, text, text) from public, anon, authenticated;
revoke all on function public.wsd_cleanup() from public, anon, authenticated;
revoke all on function public.touch_room_after_pair() from public, anon, authenticated;

grant execute on function public.get_room(uuid) to anon, authenticated, service_role;
grant execute on function public.get_config(uuid) to anon, authenticated, service_role;
grant execute on function public.consume_rate_limit(text, integer, integer) to service_role;
grant execute on function public.consume_pair_code(text) to service_role;
grant execute on function public.store_room_config(uuid, bigint, text, text) to service_role;
grant execute on function public.wsd_cleanup() to service_role;

select cron.schedule(
  'wireless-stream-deck-cleanup',
  '* * * * *',
  'select public.wsd_cleanup();'
)
where not exists (
  select 1
  from cron.job
  where jobname = 'wireless-stream-deck-cleanup'
);

commit;
