CREATE TABLE users (
  id uuid PRIMARY KEY,
  email text NOT NULL,
  name text NOT NULL,
  password_hash text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_email_uq ON users (lower(email));

CREATE TABLE households (
  id uuid PRIMARY KEY,
  name text NOT NULL,
  band_comfort int NOT NULL DEFAULT 60,
  band_attention int NOT NULL DEFAULT 80,
  band_alert int NOT NULL DEFAULT 95,
  band_critical int NOT NULL DEFAULT 100,
  version bigint NOT NULL DEFAULT 1,
  created_at timestamptz NOT NULL DEFAULT now(),
  CHECK (band_comfort > 0 AND band_comfort < band_attention AND band_attention < band_alert AND band_alert < band_critical)
);

CREATE TABLE members (
  household_id uuid NOT NULL REFERENCES households(id),
  user_id uuid NOT NULL REFERENCES users(id),
  role text NOT NULL CHECK (role IN ('admin','member')),
  active boolean NOT NULL DEFAULT true,
  joined_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (household_id, user_id)
);
CREATE INDEX members_user_idx ON members (user_id) WHERE active;

CREATE TABLE invites (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  token_hash text NOT NULL UNIQUE,
  role text NOT NULL CHECK (role IN ('admin','member')),
  created_by uuid NOT NULL REFERENCES users(id),
  expires_at timestamptz NOT NULL,
  used_at timestamptz,
  used_by uuid REFERENCES users(id),
  revoked_at timestamptz,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE sessions (
  token_hash text PRIMARY KEY,
  user_id uuid NOT NULL REFERENCES users(id),
  household_id uuid REFERENCES households(id),
  expires_at timestamptz NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE login_attempts (
  id bigserial PRIMARY KEY,
  key text NOT NULL,
  at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX login_attempts_key_idx ON login_attempts (key, at);

CREATE TABLE wallets (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  kind text NOT NULL CHECK (kind IN ('cash','vr','va')),
  name text NOT NULL,
  opening_cents bigint NOT NULL DEFAULT 0,
  UNIQUE (household_id, name),
  UNIQUE (household_id, id)
);

CREATE TABLE categories (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  kind text NOT NULL CHECK (kind IN ('expense','income')),
  name text NOT NULL,
  archived boolean NOT NULL DEFAULT false,
  UNIQUE (household_id, id)
);
CREATE UNIQUE INDEX categories_name_uq ON categories (household_id, kind, lower(name));

CREATE TABLE synonyms (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  term text NOT NULL,
  category_id uuid NOT NULL,
  UNIQUE (household_id, term),
  FOREIGN KEY (household_id, category_id) REFERENCES categories(household_id, id)
);

CREATE TABLE cards (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  nickname text NOT NULL,
  closing_day int NOT NULL CHECK (closing_day BETWEEN 1 AND 31),
  due_day int NOT NULL CHECK (due_day BETWEEN 1 AND 31),
  archived boolean NOT NULL DEFAULT false,
  UNIQUE (household_id, nickname),
  UNIQUE (household_id, id)
);

CREATE TABLE invoices (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL,
  card_id uuid NOT NULL,
  competence date NOT NULL,
  closing_date date NOT NULL,
  due_date date NOT NULL,
  paid_on date,
  UNIQUE (card_id, competence),
  UNIQUE (household_id, id),
  FOREIGN KEY (household_id, card_id) REFERENCES cards(household_id, id)
);

CREATE TABLE recurrences (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  kind text NOT NULL CHECK (kind IN ('expense','income')),
  description text NOT NULL,
  amount_cents bigint NOT NULL CHECK (amount_cents > 0),
  category_id uuid NOT NULL,
  responsible_id uuid,
  payment_method text,
  wallet_id uuid NOT NULL,
  card_id uuid,
  FOREIGN KEY (household_id, card_id) REFERENCES cards(household_id, id),
  day int NOT NULL CHECK (day BETWEEN 1 AND 31),
  start_month date NOT NULL,
  end_month date,
  active boolean NOT NULL DEFAULT true,
  author_id uuid NOT NULL REFERENCES users(id),
  UNIQUE (household_id, id),
  FOREIGN KEY (household_id, category_id) REFERENCES categories(household_id, id),
  FOREIGN KEY (household_id, wallet_id) REFERENCES wallets(household_id, id),
  FOREIGN KEY (household_id, responsible_id) REFERENCES members(household_id, user_id)
);

CREATE TABLE transactions (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  kind text NOT NULL CHECK (kind IN ('income','expense','transfer')),
  description text NOT NULL,
  amount_cents bigint NOT NULL CHECK (amount_cents > 0 AND amount_cents <= 100000000000),
  category_id uuid,
  responsible_id uuid,
  ref_date date NOT NULL,
  due_date date,
  settled_on date,
  status text NOT NULL CHECK (status IN ('planned','settled','cancelled')),
  payment_method text CHECK (payment_method IN ('credito','debito','voucher','pix','dinheiro','boleto','transferencia')),
  wallet_id uuid NOT NULL,
  to_wallet_id uuid,
  card_id uuid,
  invoice_id uuid,
  purchase_id uuid,
  installment_no int,
  installment_count int,
  recurrence_id uuid,
  competence date,
  author_id uuid NOT NULL REFERENCES users(id),
  channel text NOT NULL CHECK (channel IN ('web','whatsapp','system')),
  note text NOT NULL DEFAULT '',
  origin_key text,
  version int NOT NULL DEFAULT 1,
  deleted_at timestamptz,
  created_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now(),
  CHECK ((status = 'settled') = (settled_on IS NOT NULL)),
  CHECK (kind = 'transfer' OR category_id IS NOT NULL),
  CHECK (kind <> 'expense' OR payment_method IS NOT NULL),
  CHECK ((kind = 'transfer') = (to_wallet_id IS NOT NULL)),
  FOREIGN KEY (household_id, category_id) REFERENCES categories(household_id, id),
  FOREIGN KEY (household_id, wallet_id) REFERENCES wallets(household_id, id),
  FOREIGN KEY (household_id, to_wallet_id) REFERENCES wallets(household_id, id),
  FOREIGN KEY (household_id, card_id) REFERENCES cards(household_id, id),
  FOREIGN KEY (household_id, invoice_id) REFERENCES invoices(household_id, id),
  FOREIGN KEY (household_id, recurrence_id) REFERENCES recurrences(household_id, id),
  FOREIGN KEY (household_id, responsible_id) REFERENCES members(household_id, user_id)
);
CREATE UNIQUE INDEX tx_origin_uq ON transactions (household_id, origin_key);
CREATE UNIQUE INDEX tx_recurrence_uq ON transactions (recurrence_id, competence);
CREATE INDEX tx_house_ref_idx ON transactions (household_id, ref_date);
CREATE INDEX tx_house_due_idx ON transactions (household_id, due_date) WHERE status = 'planned';
CREATE INDEX tx_house_settled_idx ON transactions (household_id, settled_on) WHERE status = 'settled';

CREATE TABLE budgets (
  household_id uuid NOT NULL REFERENCES households(id),
  category_id uuid NOT NULL,
  limit_cents bigint NOT NULL CHECK (limit_cents > 0),
  PRIMARY KEY (household_id, category_id),
  FOREIGN KEY (household_id, category_id) REFERENCES categories(household_id, id)
);

CREATE TABLE goals (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  name text NOT NULL,
  target_cents bigint NOT NULL CHECK (target_cents > 0),
  saved_cents bigint NOT NULL DEFAULT 0 CHECK (saved_cents >= 0),
  deadline date
);

CREATE TABLE preferences (
  household_id uuid NOT NULL,
  user_id uuid NOT NULL,
  notify_limit boolean NOT NULL DEFAULT false,
  notify_due boolean NOT NULL DEFAULT false,
  notify_overdue boolean NOT NULL DEFAULT false,
  notify_deficit boolean NOT NULL DEFAULT false,
  weekly boolean NOT NULL DEFAULT false,
  monthly boolean NOT NULL DEFAULT false,
  quiet_start int NOT NULL DEFAULT 22 CHECK (quiet_start BETWEEN 0 AND 23),
  quiet_end int NOT NULL DEFAULT 7 CHECK (quiet_end BETWEEN 0 AND 23),
  PRIMARY KEY (household_id, user_id),
  FOREIGN KEY (household_id, user_id) REFERENCES members(household_id, user_id)
);

CREATE TABLE notifications (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  user_id uuid NOT NULL REFERENCES users(id),
  dedupe_key text NOT NULL UNIQUE,
  message text NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE phone_links (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL,
  user_id uuid NOT NULL,
  instance text NOT NULL,
  phone text NOT NULL,
  verified_at timestamptz NOT NULL DEFAULT now(),
  revoked_at timestamptz,
  FOREIGN KEY (household_id, user_id) REFERENCES members(household_id, user_id)
);
CREATE UNIQUE INDEX phone_links_active_uq ON phone_links (household_id, instance, phone) WHERE revoked_at IS NULL;

CREATE TABLE phone_challenges (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL,
  user_id uuid NOT NULL,
  instance text NOT NULL,
  phone text NOT NULL,
  code_hash text NOT NULL,
  expires_at timestamptz NOT NULL,
  attempts int NOT NULL DEFAULT 0,
  used_at timestamptz,
  created_at timestamptz NOT NULL DEFAULT now(),
  FOREIGN KEY (household_id, user_id) REFERENCES members(household_id, user_id)
);

CREATE TABLE chat_contacts (
  instance text NOT NULL,
  phone text NOT NULL,
  household_id uuid REFERENCES households(id),
  pending_text text,
  updated_at timestamptz NOT NULL DEFAULT now(),
  PRIMARY KEY (instance, phone)
);

CREATE TABLE inbound_events (
  id bigserial PRIMARY KEY,
  instance text NOT NULL,
  chat_id text NOT NULL,
  external_id text NOT NULL,
  phone text NOT NULL,
  kind text NOT NULL CHECK (kind IN ('text','audio')),
  body text,
  media jsonb,
  status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','done','failed')),
  attempts int NOT NULL DEFAULT 0,
  next_attempt_at timestamptz NOT NULL DEFAULT now(),
  last_error text,
  created_at timestamptz NOT NULL DEFAULT now(),
  UNIQUE (instance, chat_id, external_id)
);
CREATE INDEX inbound_pending_idx ON inbound_events (id) WHERE status = 'pending';

CREATE TABLE drafts (
  id uuid PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  user_id uuid NOT NULL REFERENCES users(id),
  instance text NOT NULL,
  phone text NOT NULL,
  state text NOT NULL CHECK (state IN ('collecting','awaiting','correcting','confirmed','cancelled','expired')),
  data jsonb NOT NULL,
  expires_at timestamptz NOT NULL,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX drafts_open_uq ON drafts (household_id, instance, phone) WHERE state IN ('collecting','awaiting','correcting');

CREATE TABLE outbox (
  id bigserial PRIMARY KEY,
  instance text NOT NULL,
  phone text NOT NULL,
  body text NOT NULL,
  dedupe_key text UNIQUE,
  status text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending','sent','failed')),
  attempts int NOT NULL DEFAULT 0,
  next_attempt_at timestamptz NOT NULL DEFAULT now(),
  last_error text,
  created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX outbox_pending_idx ON outbox (id) WHERE status = 'pending';

CREATE TABLE audit_log (
  id bigserial PRIMARY KEY,
  household_id uuid NOT NULL REFERENCES households(id),
  user_id uuid NOT NULL REFERENCES users(id),
  entity text NOT NULL,
  entity_id uuid,
  action text NOT NULL,
  detail jsonb NOT NULL DEFAULT '{}',
  at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX audit_entity_idx ON audit_log (household_id, entity_id, at);
